//! Rune window lifecycle and terminal layout.

use futures::executor;
use mosaicterm::config::RuntimeConfig;
use rune::{col, row, text, text_input, AppSpec, Cx, El, Key, KeyEvent, Tx};

use super::blocks::{color, history, mono};
use super::{MosaicTermApp, PaneSession};

pub(in crate::app) fn view(app: &MosaicTermApp, _: &mut Cx<MosaicTermApp>) -> El {
    let ui = &app.runtime_config.config().ui;
    let theme = &ui.theme;
    let active_id = app.pane_tree.active_id();
    let session = app.state_manager.active_session().expect("active session");
    let font = mono(ui.font_size as f32);

    let prompt = row()
        .key("prompt")
        .w_full()
        .gap(6.0)
        .padding(8.0)
        .fill(color(&theme.input.background))
        .border(1.0, color(&theme.input.focused_border))
        .radius(5.0)
        .child(
            text(app.pane.input_prompt.prompt_text())
                .font(font)
                .color(color(&theme.input.prompt))
                .truncate(),
        )
        .child(
            text_input(&app.pane.editor, font)
                .key("command-input")
                .label("Command input")
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .color(color(&theme.input.text))
                .caret_color(color(&theme.input.cursor))
                .selection_color(color(&theme.selection))
                .on_edit(|app: &mut MosaicTermApp| &mut app.pane.editor)
                .on_submit(|app: &mut MosaicTermApp, _| app.submit(false)),
        );

    col()
        .key("terminal")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(color(&theme.background))
        .on_layout(|app: &mut MosaicTermApp, [_, _, w, h]| app.viewport = [w, h])
        .on_window_focus(|app: &mut MosaicTermApp, focused, _| app.window_has_focus = focused)
        .on_key_preview(key)
        .child(status_bar(app, &app.pane, session.command_history.len()))
        .child(history(app, active_id, &session.command_history))
        .child(prompt)
}

fn status_bar(app: &MosaicTermApp, pane: &PaneSession, count: usize) -> El {
    let colors = &app.runtime_config.config().ui.theme.status_bar;
    let status = if let Some(message) = &pane.status_message {
        message
    } else if pane.initializing || pane.awaiting_shell_prompt() {
        "Starting shell…"
    } else if pane.terminal.is_none() {
        "Shell closed"
    } else if pane.pending_block.is_some() {
        "Running"
    } else {
        "Ready"
    };
    row()
        .key("status-bar")
        .w_full()
        .padding(6.0)
        .gap(8.0)
        .fill(color(&colors.background))
        .child(
            text(status)
                .font(mono(11.0))
                .color(color(&colors.text))
                .grow(1.0)
                .truncate(),
        )
        .child(
            text(format!("{count} commands"))
                .font(mono(11.0))
                .color(color(&colors.text)),
        )
}

pub(crate) fn launch(config: RuntimeConfig, size: (f32, f32), args: Vec<String>) {
    AppSpec {
        min_size: Some((400.0, 300.0)),
        poll: Some(poll),
        on_key: Some(key),
        ..AppSpec::without_init("MosaicTerm", size, view)
    }
    .with_init(move || MosaicTermApp::with_config(config))
    .app_id("mosaicterm")
    .args(args)
    .on_quit(|app, _| app.shutdown())
    .run();
}

fn poll(app: &mut MosaicTermApp, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if !app.state_manager.is_initialization_attempted() {
        app.state_manager.set_initialization_attempted(true);
        if app.pane.terminal.is_none() && !app.pane.initializing {
            app.initialize_session_layout();
        }
        changed = true;
    }
    if now >= app.next_tick {
        changed |= app.poll_async_results() | app.poll_panes();
        app.update_state();
        let interval = if app.pane.pending_block.is_some() || app.pane.initializing {
            0.016
        } else {
            0.1
        };
        app.next_tick = now + interval;
    }
    tx.wake_at(app.next_tick);
    if std::mem::take(&mut app.pane_focus_requested) {
        tx.focus_when_shown("command-input", false);
    }
    if std::mem::take(&mut app.scroll_history_to_bottom) {
        tx.scroll_to_bottom_instant(format!("history-{}", app.pane_tree.active_id()));
    }
    let [w, h] = app.viewport;
    if w > 0.0 && h > 0.0 {
        let size = app.runtime_config.config().ui.font_size as f32;
        let rows = ((h - 56.0) / mono(size).line_px()).max(1.0) as u16;
        let cols = ((w - 20.0) / (size * 0.6)).max(1.0) as u16;
        let pane = app.pane_tree.active_id().to_owned();
        app.resize_pane(&pane, (rows, cols));
    }
    changed
}

fn key(app: &mut MosaicTermApp, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods.ctrl && !event.mods.shift && !event.mods.alt {
        let letter = match &event.key {
            Key::Command(c) => Some(*c),
            Key::Text(s) if s.len() == 1 => s.chars().next(),
            _ => None,
        };
        match letter {
            Some('c') if app.pane.pending_block.is_some() && tx.text_selection().is_none() => {
                app.handle_interrupt_command();
                return true;
            }
            Some('d') if app.pane.editor.text.is_empty() => {
                app.handle_exit();
                return true;
            }
            Some('l') => {
                app.handle_clear_screen();
                return true;
            }
            _ => {}
        }
    }
    if event.key == Key::Enter && event.mods.alt {
        app.submit(true);
        return true;
    }
    false
}

impl MosaicTermApp {
    fn submit(&mut self, plain: bool) {
        let input = self.pane.editor.text.clone();
        let result = if plain && self.pane.pending_block.is_some() {
            executor::block_on(self.send_plain_input(&input))
        } else if !input.trim().is_empty() && self.can_submit_command() {
            executor::block_on(self.handle_command_input(input.clone())).map(|()| {
                self.pane.input_prompt.add_to_history(input);
            })
        } else {
            return;
        };
        match result {
            Ok(()) => {
                self.pane.editor = rune::TextEdit::default();
                self.pane.input_prompt.clear_input();
                self.ghost_completion = None;
                self.next_tick = 0.0;
            }
            Err(error) => self.set_status_message(Some(self.user_friendly_error(&error))),
        }
    }
}
