//! Rune window lifecycle and terminal layout.

use mosaicterm::config::RuntimeConfig;
use rune::{col, row, text, AppSpec, Cx, El, Key, KeyEvent, Tx};

use super::blocks::{color, history, mono};
use super::command_input::{popups, prompt, COMMAND_INPUT};
use super::{MosaicTermApp, PaneSession};

pub(in crate::app) fn view(app: &MosaicTermApp, _: &mut Cx<MosaicTermApp>) -> El {
    let ui = &app.runtime_config.config().ui;
    let theme = &ui.theme;
    let active_id = app.pane_tree.active_id();
    let session = app.state_manager.active_session().expect("active session");
    let font = mono(ui.font_size as f32);

    let label = text(app.pane.prompt_text.as_str())
        .font(font)
        .color(color(&theme.input.prompt))
        .truncate();
    let prompt = prompt(app, label, font, theme);

    let mut root = col()
        .key("terminal")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(color(&theme.background))
        .on_layout(|app: &mut MosaicTermApp, [_, _, w, h]| app.viewport = [w, h])
        .on_window_focus(|app: &mut MosaicTermApp, focused, _| app.window_has_focus = focused)
        .child(status_bar(app, &app.pane, session.command_history.len()))
        .child(history(app, active_id, &session.command_history))
        .child(prompt);
    if let Some(popup) = popups(app, theme, font) {
        root = root.child(popup);
    }
    root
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
        setup: Some(MosaicTermApp::setup_input),
        ..AppSpec::without_init("MosaicTerm", size, view)
    }
    .with_init(move || MosaicTermApp::with_config(config))
    .app_id("mosaicterm")
    .on_key_capture(key)
    .args(args)
    .on_quit(|app, _| app.shutdown())
    .run();
}

fn poll(app: &mut MosaicTermApp, now: f64, tx: &mut Tx) -> bool {
    let mut changed = app.poll_input(tx);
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
        tx.focus_when_shown(COMMAND_INPUT, false);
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
            Some('d') if app.pane.input.text().is_empty() && !app.history_search.open => {
                app.handle_exit();
                return true;
            }
            Some('r') => {
                app.toggle_history(tx);
                return true;
            }
            Some('l') => {
                app.handle_clear_screen();
                return true;
            }
            _ => {}
        }
    }
    if event.key == Key::Enter && event.mods.alt && tx.focused() == Some(COMMAND_INPUT) {
        app.submit(true);
        return true;
    }
    let history = format!("history-{}", app.pane_tree.active_id());
    match event.key {
        Key::PageUp | Key::PageDown if !app.history_search.open => {
            let direction = if event.key == Key::PageUp { -1.0 } else { 1.0 };
            tx.read_scroll_offset(history.clone(), move |_: &mut MosaicTermApp, offset, tx| {
                if let Some(offset) = offset {
                    tx.scroll_to_y(
                        history,
                        offset.offset[1] + direction * offset.viewport[1] * 0.9,
                    );
                }
            });
            true
        }
        Key::Home if event.mods.ctrl => {
            tx.scroll_to_y(history, 0.0);
            true
        }
        Key::End if event.mods.ctrl => {
            tx.scroll_to_bottom(history);
            true
        }
        _ => app.input_key(event, tx),
    }
}
