//! Command editing, completion and history search.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::executor;
use mosaicterm::completion::{
    CompletionItem, CompletionItemType, CompletionProvider, CompletionResult, CompletionType,
};
use mosaicterm::models::config::Theme;
use rune::text::Span;
use rune::{
    col, row, text, text_input, Align, Color, El, Key, KeyEvent, Latest, ScrollSpec, Side,
    TextEdit, TextStyle, Tx, Waker,
};

use super::blocks::color;
use super::MosaicTermApp;

pub(super) const COMMAND_INPUT: &str = "command-input";
const HISTORY_INPUT: &str = "history-query";

pub(super) struct CommandInput {
    edit: TextEdit,
    history: VecDeque<String>,
    position: Option<usize>,
    draft: String,
}

impl Default for CommandInput {
    fn default() -> Self {
        let mut edit = TextEdit::default();
        edit.set_single_line(true);
        edit.set_max_len(Some(64 * 1024));
        Self {
            edit,
            history: VecDeque::new(),
            position: None,
            draft: String::new(),
        }
    }
}

impl CommandInput {
    pub(super) fn text(&self) -> &str {
        &self.edit.text
    }

    fn replace(&mut self, text: String) {
        let len = text.len();
        self.edit.amend_text(text);
        self.edit.set_caret(len);
    }

    fn record(&mut self, command: String) {
        self.history.retain(|old| old != &command);
        self.history.push_back(command);
        if self.history.len() > 1000 {
            self.history.pop_front();
        }
    }

    fn navigate(&mut self, previous: bool) {
        if previous {
            let index = match self.position {
                Some(index) => index.saturating_sub(1),
                None if !self.history.is_empty() => {
                    self.draft = self.edit.text.clone();
                    self.history.len() - 1
                }
                None => return,
            };
            self.position = Some(index);
            self.replace(self.history[index].clone());
        } else if let Some(index) = self.position {
            if let Some(next) = self.history.get(index + 1) {
                self.position = Some(index + 1);
                self.replace(next.clone());
            } else {
                self.position = None;
                let draft = std::mem::take(&mut self.draft);
                self.replace(draft);
            }
        }
    }

    fn stop_navigation(&mut self) {
        self.position = None;
        self.draft.clear();
    }
}

pub(super) struct Suggestions {
    provider: Arc<Mutex<CompletionProvider>>,
    reply: Latest<Option<CompletionResult>>,
    result: Option<CompletionResult>,
    ghost: Option<String>,
    popup: bool,
    open_on_reply: bool,
    selected: usize,
    last_tab: Option<f64>,
}

impl Default for Suggestions {
    fn default() -> Self {
        Self {
            provider: Arc::new(Mutex::new(CompletionProvider::new())),
            reply: Latest::default().debounce(Duration::from_millis(35)),
            result: None,
            ghost: None,
            popup: false,
            open_on_reply: false,
            selected: 0,
            last_tab: None,
        }
    }
}

impl Suggestions {
    fn dismiss(&mut self) {
        self.reply.cancel();
        self.result = None;
        self.ghost = None;
        self.popup = false;
        self.open_on_reply = false;
        self.last_tab = None;
    }

    fn query(&mut self, input: String, cwd: PathBuf) {
        self.result = None;
        self.ghost = None;
        self.selected = 0;
        let provider = Arc::clone(&self.provider);
        self.reply.request((input, cwd), move |(input, cwd)| {
            provider.lock().ok()?.get_completions(&input, &cwd).ok()
        });
    }
}

#[derive(Default)]
pub(super) struct HistorySearch {
    pub(super) open: bool,
    query: TextEdit,
    matches: Vec<String>,
    reply: Latest<Vec<String>>,
    selected: usize,
}

impl MosaicTermApp {
    pub(super) fn input_has_selection(&self) -> bool {
        !self.pane.input.edit.selected().is_empty()
    }

    pub(super) fn selected_command_text(&self) -> Option<String> {
        let selected = self.pane.input.edit.selected();
        (!selected.is_empty()).then(|| selected.to_owned())
    }

    pub(super) fn paste_command(&mut self, text: &str, tx: &mut Tx) {
        self.pane.input.edit.insert(text);
        self.pane.input.stop_navigation();
        self.query_completions();
        tx.focus_when_shown(COMMAND_INPUT, false);
    }

    pub(super) fn setup_input(&mut self, waker: Waker) {
        self.suggestions.reply.set_waker(waker.clone());
        self.history_search.reply.set_waker(waker);
    }

    pub(super) fn close_input_popups(&mut self) {
        self.suggestions.dismiss();
        self.history_search.reply.cancel();
        self.history_search.open = false;
    }

    fn query_completions(&mut self) {
        if self.is_persistent_remote() || self.pane.ssh_session_active {
            self.suggestions.dismiss();
            return;
        }
        let cwd = self
            .state_manager
            .active_session()
            .expect("active session")
            .working_directory
            .clone();
        self.suggestions
            .query(self.pane.input.text().to_owned(), cwd);
    }

    pub(super) fn poll_input(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(result) = self.suggestions.reply.take() {
            let input = self.pane.input.text();
            self.suggestions.ghost =
                result
                    .as_ref()
                    .filter(|_| !input.is_empty())
                    .and_then(|result| {
                        result.suggestions.iter().find_map(|item| {
                            let candidate = completed_input(input, result, item, false);
                            (candidate.starts_with(input) && candidate.len() > input.len())
                                .then_some(candidate)
                        })
                    });
            self.suggestions.result = result;
            if std::mem::take(&mut self.suggestions.open_on_reply) {
                self.open_suggestions();
            } else if self
                .suggestions
                .result
                .as_ref()
                .is_none_or(CompletionResult::is_empty)
            {
                self.suggestions.popup = false;
            }
            changed = true;
        }
        if let Some(matches) = self.history_search.reply.take() {
            self.history_search.matches = matches;
            self.history_search.selected = 0;
            tx.scroll_to_instant("history-matches", 0.0, 0.0);
            changed = true;
        }
        changed
    }

    fn open_suggestions(&mut self) {
        match self
            .suggestions
            .result
            .as_ref()
            .map_or(0, CompletionResult::len)
        {
            0 => self.suggestions.popup = false,
            1 => self.accept_completion(0),
            _ => self.suggestions.popup = true,
        }
    }

    fn accept_completion(&mut self, index: usize) {
        let Some(result) = &self.suggestions.result else {
            return;
        };
        let Some(item) = result.suggestions.get(index) else {
            return;
        };
        let input = completed_input(self.pane.input.text(), result, item, true);
        self.pane.input.replace(input);
        self.pane.input.stop_navigation();
        self.suggestions.dismiss();
    }

    fn query_history(&mut self) {
        let input = self.history_search.query.text.clone();
        let entries: Vec<_> = self
            .history_manager
            .entries()
            .iter()
            .rev()
            .cloned()
            .collect();
        let provider = Arc::clone(&self.suggestions.provider);
        self.history_search
            .reply
            .request((entries, input), move |(entries, input)| {
                provider.lock().map_or_else(
                    |_| Vec::new(),
                    |provider| provider.fzf_filter_history(&entries, &input),
                )
            });
    }

    pub(super) fn toggle_history(&mut self, tx: &mut Tx) {
        if self.history_search.open {
            self.close_input_popups();
            tx.focus_when_shown(COMMAND_INPUT, false);
        } else {
            self.suggestions.dismiss();
            self.history_search.open = true;
            self.history_search.query = TextEdit::default();
            self.history_search.matches.clear();
            self.history_search.selected = 0;
            self.query_history();
            tx.focus_when_shown(HISTORY_INPUT, false);
        }
    }

    fn accept_history(&mut self, index: usize, tx: &mut Tx) {
        if let Some(command) = self.history_search.matches.get(index) {
            self.pane.input.replace(command.clone());
            self.pane.input.stop_navigation();
            self.close_input_popups();
            tx.focus_when_shown(COMMAND_INPUT, false);
        }
    }

    pub(super) fn input_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.history_search.open {
            match event.key {
                Key::Escape => self.toggle_history(tx),
                Key::Enter => self.accept_history(self.history_search.selected, tx),
                Key::Up | Key::Down if !event.mods.shift && !event.mods.ctrl && !event.mods.alt => {
                    self.history_search.selected = next_index(
                        self.history_search.selected,
                        self.history_search.matches.len(),
                        event.key == Key::Down,
                    );
                    tx.scroll_into_view(format!("history-match-{}", self.history_search.selected));
                }
                _ => return false,
            }
            return true;
        }

        if event.key == Key::Escape {
            self.suggestions.dismiss();
            tx.focus_when_shown(COMMAND_INPUT, false);
            return true;
        }

        if tx.focused() != Some(COMMAND_INPUT) {
            if let Key::Text(input) = &event.key {
                if !event.mods.ctrl && !event.mods.cmd && !event.mods.alt && !tx.text_focused() {
                    self.pane.input.edit.insert(input);
                    self.query_completions();
                    tx.focus_when_shown(COMMAND_INPUT, false);
                    return true;
                }
            }
            return false;
        }

        if event.mods.ctrl || event.mods.logo || event.mods.alt || event.mods.shift {
            return false;
        }
        if self.suggestions.popup {
            match event.key {
                Key::Enter => self.accept_completion(self.suggestions.selected),
                Key::Tab | Key::Down | Key::Up => {
                    let count = self
                        .suggestions
                        .result
                        .as_ref()
                        .map_or(0, CompletionResult::len);
                    self.suggestions.selected =
                        next_index(self.suggestions.selected, count, event.key != Key::Up);
                    tx.scroll_into_view(format!("completion-{}", self.suggestions.selected));
                }
                _ => return false,
            }
            return true;
        }
        match event.key {
            Key::Tab | Key::Right
                if self.pane.input.edit.focus == self.pane.input.edit.text.len()
                    && self.pane.input.edit.selected().is_empty()
                    && self.suggestions.ghost.is_some() =>
            {
                let suggestion = self.suggestions.ghost.take().expect("checked above");
                self.pane.input.replace(suggestion);
                self.pane.input.stop_navigation();
                self.suggestions.dismiss();
            }
            Key::Tab => {
                let now = tx.clock();
                let double = self
                    .suggestions
                    .last_tab
                    .replace(now)
                    .is_some_and(|then| now - then < 0.5);
                if double {
                    if self.suggestions.result.is_some() {
                        self.open_suggestions();
                    } else {
                        self.query_completions();
                        self.suggestions.open_on_reply = true;
                    }
                }
            }
            Key::Up | Key::Down => {
                self.pane.input.navigate(event.key == Key::Up);
                self.suggestions.dismiss();
            }
            _ => return false,
        }
        true
    }

    pub(super) fn run_command_again(&mut self, command: String) {
        self.pane.input.replace(command);
        self.submit(false);
    }

    pub(super) fn submit(&mut self, plain: bool) {
        let input = self.pane.input.text().to_owned();
        let result = if plain && self.pane.pending_block.is_some() {
            executor::block_on(self.send_plain_input(&input))
        } else if !input.trim().is_empty() && self.can_submit_command() {
            executor::block_on(self.handle_command_input(input.clone())).map(|()| {
                self.pane.input.record(input);
            })
        } else {
            return;
        };
        match result {
            Ok(()) => {
                self.pane.input.replace(String::new());
                self.pane.input.stop_navigation();
                self.suggestions.dismiss();
                self.next_tick = 0.0;
            }
            Err(error) => self.set_status_message(Some(self.user_friendly_error(&error))),
        }
    }
}

fn next_index(current: usize, count: usize, forward: bool) -> usize {
    if count == 0 {
        0
    } else if forward {
        (current + 1) % count
    } else {
        (current + count - 1) % count
    }
}

fn completed_input(
    input: &str,
    result: &CompletionResult,
    item: &CompletionItem,
    accept: bool,
) -> String {
    let head = input.strip_suffix(&result.prefix).unwrap_or(input);
    let mut text = format!("{head}{}", item.text);
    if item.item_type == CompletionItemType::Directory && !text.ends_with('/') {
        text.push('/');
    } else if accept && result.completion_type == CompletionType::Command {
        text.push(' ');
    }
    text
}

pub(super) fn prompt(app: &MosaicTermApp, label: El, font: TextStyle, theme: &Theme) -> El {
    let editor = &app.pane.input.edit;
    let mut field = row().grow(1.0).min_w(0.0).clip_x().child(
        text_input(editor, font)
            .key(COMMAND_INPUT)
            .label("Command input")
            .single_line()
            .w_full()
            .color(color(&theme.input.text))
            .caret_color(color(&theme.input.cursor))
            .selection_color(color(&theme.selection))
            .on_edit(|app: &mut MosaicTermApp| &mut app.pane.input.edit)
            .on_input_change(|app: &mut MosaicTermApp, _| {
                app.pane.input.stop_navigation();
                app.suggestions.last_tab = None;
                app.query_completions();
            })
            .on_submit(|app: &mut MosaicTermApp, _| app.submit(false)),
    );
    if let Some(ghost) = &app.suggestions.ghost {
        if !app.suggestions.popup
            && editor.focus == editor.text.len()
            && editor.selected().is_empty()
        {
            field = field.child(
                text(ghost.as_str())
                    .key("ghost-completion")
                    .absolute(0.0, 0.0)
                    .font(font)
                    .single_line()
                    .color(Color::TRANSPARENT)
                    .spans(vec![Span::new(editor.text.len(), ghost.len())
                        .color(color(&theme.input.placeholder))])
                    .inert(),
            );
        }
    }
    row()
        .key("prompt")
        .w_full()
        .items_center()
        .gap(6.0)
        .padding(8.0)
        .fill(color(&theme.input.background))
        .border(1.0, color(&theme.input.focused_border))
        .radius(5.0)
        .child(label.max_w_frac(0.55))
        .child(field)
}

pub(super) fn popups(app: &MosaicTermApp, theme: &Theme, font: TextStyle) -> Option<El> {
    if app.history_search.open {
        let mut results = col()
            .key("history-matches")
            .w_full()
            .max_h(220.0)
            .scroll(ScrollSpec::default());
        for (index, command) in app.history_search.matches.iter().enumerate() {
            results = results.child(
                option_row(
                    format!("history-match-{index}"),
                    command,
                    index == app.history_search.selected,
                    theme,
                    font,
                )
                .on_press(move |app: &mut MosaicTermApp, tx: &mut Tx| {
                    app.accept_history(index, tx)
                }),
            );
        }
        if app.history_search.matches.is_empty() {
            results = results.child(
                text("No matching commands")
                    .font(font)
                    .color(color(&theme.foreground)),
            );
        }
        Some(
            popup("history-search", "prompt", 520.0, theme)
                .child(
                    text("Search command history")
                        .font(font)
                        .color(color(&theme.foreground)),
                )
                .child(
                    text_input(&app.history_search.query, font)
                        .key(HISTORY_INPUT)
                        .label("Search command history")
                        .w_full()
                        .single_line()
                        .padding(6.0)
                        .fill(color(&theme.input.background))
                        .color(color(&theme.input.text))
                        .on_edit(|app: &mut MosaicTermApp| &mut app.history_search.query)
                        .on_input_change(|app: &mut MosaicTermApp, _| app.query_history())
                        .on_submit(|app: &mut MosaicTermApp, tx| {
                            app.accept_history(app.history_search.selected, tx)
                        }),
                )
                .child(results),
        )
    } else if app.suggestions.popup {
        let mut result = popup("completion-popup", COMMAND_INPUT, 360.0, theme)
            .role("listbox")
            .label("Completions")
            .max_h(220.0)
            .scroll(ScrollSpec::default());
        if let Some(completions) = &app.suggestions.result {
            for (index, item) in completions.suggestions.iter().enumerate() {
                result = result.child(
                    option_row(
                        format!("completion-{index}"),
                        &item.label,
                        index == app.suggestions.selected,
                        theme,
                        font,
                    )
                    .on_press(move |app: &mut MosaicTermApp, tx: &mut Tx| {
                        app.accept_completion(index);
                        tx.focus_when_shown(COMMAND_INPUT, false);
                    }),
                );
            }
        }
        Some(result)
    } else {
        None
    }
}

fn popup(key: &str, anchor: &str, width: f32, theme: &Theme) -> El {
    col()
        .key(key)
        .w(width)
        .padding(8.0)
        .gap(5.0)
        .radius(6.0)
        .fill(color(&theme.status_bar.background))
        .border(1.0, color(&theme.accent))
        .anchored_fit(anchor, Side::Top, Align::Start, 6.0)
}

fn option_row(key: String, label: &str, selected: bool, theme: &Theme, font: TextStyle) -> El {
    row()
        .key(key)
        .role("option")
        .a11y_selected(selected)
        .w_full()
        .padding(5.0)
        .radius(3.0)
        .fill(if selected {
            color(&theme.selection)
        } else {
            Color::TRANSPARENT
        })
        .hover(color(&theme.input.background))
        .child(
            text(label)
                .font(font)
                .color(color(&theme.foreground))
                .truncate(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_navigation_restores_the_draft() {
        let mut input = CommandInput::default();
        input.record("echo old".into());
        input.record("echo recent".into());
        input.replace("draft".into());
        input.navigate(true);
        assert_eq!(input.text(), "echo recent");
        input.navigate(true);
        assert_eq!(input.text(), "echo old");
        input.navigate(false);
        input.navigate(false);
        assert_eq!(input.text(), "draft");
    }

    #[test]
    fn path_completion_preserves_spacing_and_directory_prefix() {
        let result = CompletionResult {
            suggestions: Vec::new(),
            prefix: "ré".into(),
            completion_type: CompletionType::Path,
        };
        let item = CompletionItem {
            text: "résumé".into(),
            label: "résumé/".into(),
            item_type: CompletionItemType::Directory,
            description: None,
        };
        assert_eq!(
            completed_input("cd   docs/ré", &result, &item, true),
            "cd   docs/résumé/"
        );
        let result = CompletionResult {
            prefix: String::new(),
            ..result
        };
        assert_eq!(completed_input("cd ", &result, &item, true), "cd résumé/");
    }
}
