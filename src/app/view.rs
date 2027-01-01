//! Rune window lifecycle, pane tree, terminal chrome and keyboard routing.

use mosaicterm::config::RuntimeConfig;
use mosaicterm::models::config::Theme;
use mosaicterm::state_manager::ManagedSessionState;
use rune::{col, row, text, AppSpec, Color, Cx, El, Key, KeyEvent, TextStyle, Tx, Waker};

use super::auth::AUTH_INPUT;
use super::blocks::{color, history, mono};
use super::command_input::{popups, prompt, COMMAND_INPUT};
use super::fullscreen::{self, cell_size};
use super::pane_tree::{Direction, PaneNode, SplitAxis};
use super::settings::{Shortcut, FALLBACK_MONO, MONO_FONT};
use super::{MosaicTermApp, PaneSession};

pub(super) fn view(app: &MosaicTermApp, _: &mut Cx<MosaicTermApp>) -> El {
    let config = app.runtime_config.config();
    let theme = &config.ui.theme;
    let font = app.terminal_font();
    let mut root = col()
        .key("terminal")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(color(&theme.background))
        .on_window_focus(|app: &mut MosaicTermApp, focused, _| app.window_has_focus = focused);

    if app.fullscreen() {
        root = root.child(fullscreen::view(app, theme, font));
    } else {
        let mut toolbar = row()
            .key("terminal-toolbar")
            .w_full()
            .gap(5.0)
            .padding(4.0)
            .items_center()
            .fill(color(&theme.status_bar.background))
            .child(button(
                "search-history",
                "History",
                theme,
                MosaicTermApp::toggle_history,
            ))
            .child(button("split-right", "Split right", theme, |app, _| {
                app.handle_split_right()
            }))
            .child(button("split-down", "Split down", theme, |app, _| {
                app.handle_split_down()
            }));
        if app.pane_tree.pane_count() > 1 {
            toolbar = toolbar.child(button("close-pane", "Close pane", theme, |app, _| {
                app.handle_close_pane()
            }));
        }
        if config.session.persistence {
            toolbar = toolbar.child(button("open-sessions", "Sessions", theme, |app, tx| {
                app.open_sessions();
                tx.focus_when_shown("session-host", false);
            }));
        }
        root = root.child(toolbar).child(
            pane_tree(app, app.pane_tree.root(), theme, font)
                .grow(1.0)
                .w_full(),
        );
        if let Some(popup) = popups(app, theme, font) {
            root = root.child(popup);
        }
        if let Some(menu) = super::blocks::context_menu(app, theme) {
            root = root.child(menu);
        }
    }

    if let Some(auth) = &app.pane.auth_prompt {
        root = root.child(app.auth_dialog(auth, theme));
    } else if let Some(error) = app.state_manager.error_dialog() {
        root = root.child(dialog(
            "error-dialog",
            &error.title,
            text(error.message.as_str())
                .color(color(&theme.foreground))
                .wrap(),
            theme,
            |app, tx| {
                app.state_manager.clear_error();
                tx.focus_when_shown(COMMAND_INPUT, false);
            },
        ));
    } else if app.sessions.open {
        root = root.child(app.session_dialog());
    } else if let Some(panel) = information_panel(app, theme) {
        root = root.child(panel);
    }

    root
}

fn pane_tree(app: &MosaicTermApp, node: &PaneNode, theme: &Theme, font: TextStyle) -> El {
    match node {
        PaneNode::Branch { axis, children } => {
            let mut split = match axis {
                SplitAxis::Horizontal => row(),
                SplitAxis::Vertical => col(),
            }
            .min_w(0.0)
            .min_h(0.0)
            .gap(2.0);
            for (weight, child) in children {
                split = split.child(pane_tree(app, child, theme, font).grow(*weight));
            }
            split
        }
        PaneNode::Leaf(pane) => {
            let active = pane.id == app.pane_tree.active_id();
            let state = if active { &app.pane } else { &pane.session };
            let model = app
                .state_manager
                .get_session(&pane.session_id)
                .expect("pane session");
            let label =
                super::prompt::label(&state.prompt_segments, &state.prompt_text, font, theme);
            let editor = if active {
                prompt(app, label, font, theme)
            } else {
                let pane_id = pane.id.clone();
                row()
                    .key(format!("activate-{}", pane.id))
                    .role("button")
                    .label("Activate pane")
                    .focusable(true)
                    .w_full()
                    .padding(8.0)
                    .gap(6.0)
                    .items_center()
                    .fill(color(&theme.input.background))
                    .border(1.0, color(&theme.input.border))
                    .child(label.max_w_frac(0.55))
                    .child(
                        text(state.input.text())
                            .font(font)
                            .color(color(&theme.input.text))
                            .truncate(),
                    )
                    .on_press(move |app: &mut MosaicTermApp| app.activate_pane(&pane_id))
            };
            let pane_id = pane.id.clone();
            col()
                .key(format!("pane-{}", pane.id))
                .on_press_within(move |app: &mut MosaicTermApp| app.activate_pane(&pane_id))
                .min_h(0.0)
                .min_w(0.0)
                .border(
                    1.0,
                    color(if active {
                        &theme.input.focused_border
                    } else {
                        &theme.input.border
                    }),
                )
                .child(status_bar(state, model, theme))
                .child(history(app, &pane.id, &model.command_history))
                .child(editor)
        }
    }
}

fn status_bar(pane: &PaneSession, model: &ManagedSessionState, theme: &Theme) -> El {
    let colors = &theme.status_bar;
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
    let label = |value: &str, color| text(value).font(mono(11.0)).color(color).truncate();
    let mut bar = row()
        .w_full()
        .padding(6.0)
        .gap(8.0)
        .items_center()
        .fill(color(&colors.background))
        .child(label(
            status,
            color(if pane.ssh_session_active {
                &colors.ssh_indicator
            } else {
                &colors.text
            }),
        ));
    if let Some((program, details)) = pane.program_statuses.display() {
        bar = bar
            .child(label(program.as_ref(), color(&theme.accent)).help(details.unwrap_or_default()));
    }
    let path = model.working_directory.to_string_lossy();
    bar = bar.child(label(&path, color(&colors.path)).grow(1.0));
    if let Some(git) = &model.git_context {
        bar = bar.child(label(git, color(&colors.branch)));
    }
    if !model.active_contexts.is_empty() {
        bar = bar.child(label(
            &model.active_contexts.join(" "),
            color(&colors.environment),
        ));
    }
    bar.child(label(
        &format!("{} commands", model.command_history.len()),
        color(&colors.text),
    ))
}

pub(super) fn button(
    key: impl Into<String>,
    label: &str,
    theme: &Theme,
    action: impl Fn(&mut MosaicTermApp, &mut Tx) + 'static,
) -> El {
    row()
        .key(key.into())
        .role("button")
        .label(label)
        .focusable(true)
        .items_center()
        .padding(6.0)
        .radius(4.0)
        .fill(color(&theme.input.background))
        .hover(color(&theme.selection))
        .child(
            text(label)
                .font(TextStyle::new(12.0, 500.0))
                .color(color(&theme.foreground)),
        )
        .on_press(action)
}

pub(super) fn dialog(
    key: &str,
    title: &str,
    body: El,
    theme: &Theme,
    close: fn(&mut MosaicTermApp, &mut Tx),
) -> El {
    col()
        .key(format!("{key}-backdrop"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::srgba_u8(0, 0, 0, 140))
        .child(
            col()
                .key(key)
                .role("dialog")
                .label(title)
                .modal_tx(false, close)
                .w(570.0)
                .max_w_frac(0.92)
                .max_h_frac(0.92)
                .padding(16.0)
                .gap(12.0)
                .radius(8.0)
                .border(1.0, color(&theme.accent))
                .fill(color(&theme.status_bar.background))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .items_center()
                        .child(
                            text(title)
                                .font(TextStyle::new(17.0, 600.0))
                                .color(color(&theme.foreground))
                                .grow(1.0),
                        )
                        .child(button(format!("close-{key}"), "Close", theme, close)),
                )
                .child(body),
        )
}

fn information_panel(app: &MosaicTermApp, theme: &Theme) -> Option<El> {
    let (title, details) = if app.show_metrics {
        let s = app.state_manager.statistics();
        ("Performance", format!(
            "Commands {}\nSucceeded {}\nFailed {}\nCancelled {}\nOutput lines {}\nMemory {:.1} MiB\nPeak memory {:.1} MiB",
            s.total_commands, s.successful_commands, s.failed_commands, s.cancelled_commands,
            s.total_output_lines, s.current_memory_bytes as f64 / 1048576.0, s.peak_memory_bytes as f64 / 1048576.0,
        ))
    } else if app.show_dev_panel {
        let ui = &app.runtime_config.config().ui;
        (
            "Developer information",
            format!(
                "Theme {}\nFont {} {} pt\nPanes {}\nPTY size {:?}\nConfiguration {}\n{}",
                ui.theme_name,
                ui.font_family,
                ui.font_size,
                app.pane_tree.pane_count(),
                app.pane.pty_size,
                app.runtime_config.config_path().map_or_else(
                    || "Built-in defaults".into(),
                    |path| path.display().to_string()
                ),
                app.startup_messages.join("\n"),
            ),
        )
    } else if app.show_about_dialog {
        let tools = &app.tool_availability;
        let available = [
            ("fzf", tools.fzf),
            ("zoxide", tools.zoxide),
            ("tmux", tools.tmux),
            ("fd", tools.fd),
            ("bat", tools.bat),
            ("eza", tools.eza),
        ]
        .into_iter()
        .filter_map(|(name, found)| found.then_some(name))
        .collect::<Vec<_>>();
        (
            "About MosaicTerm",
            format!(
                "MosaicTerm {}\nA block-based terminal emulator\nIntegrations {}\n{}",
                mosaicterm::VERSION,
                available.join(", "),
                env!("CARGO_PKG_REPOSITORY"),
            ),
        )
    } else {
        return None;
    };
    let body = text(details)
        .font(app.terminal_font())
        .color(color(&theme.foreground))
        .wrap();
    Some(dialog(
        "information-panel",
        title,
        body,
        theme,
        |app, tx| {
            app.show_metrics = false;
            app.show_dev_panel = false;
            app.show_about_dialog = false;
            tx.focus_when_shown(COMMAND_INPUT, false);
        },
    ))
}

pub(crate) fn launch(config: RuntimeConfig, size: (f32, f32), args: Vec<String>) {
    let app = AppSpec {
        min_size: Some((400.0, 300.0)),
        families: ("Inter", FALLBACK_MONO),
        poll: Some(poll),
        setup: Some(setup),
        scenes: &[
            ("preview", super::preview::command_window),
            ("fullscreen-preview", super::preview::fullscreen),
        ],
        ..AppSpec::without_init("MosaicTerm", size, view)
    }
    .with_init(move || MosaicTermApp::with_config(config))
    .add_static_font_with(MONO_FONT, rune::FontFace::default())
    .app_id("mosaicterm")
    .on_key_capture(key)
    .args(args)
    .on_quit(|app, _| app.shutdown());

    #[cfg(target_os = "macos")]
    let app = app
        .menu_item(rune::MenuItem::about(
            "About MosaicTerm",
            |app: &mut MosaicTermApp, _| {
                app.show_about_dialog = true;
            },
        ))
        .menu_item(
            rune::MenuItem::new("Performance Metrics", |app: &mut MosaicTermApp, _| {
                app.show_metrics = true;
            })
            .menu("Dev"),
        )
        .menu_item(
            rune::MenuItem::new("Developer Information", |app: &mut MosaicTermApp, _| {
                app.show_dev_panel = true;
            })
            .menu("Dev"),
        );

    #[cfg(any(target_os = "linux", windows))]
    let app = app.on_window(|handle| {
        if let Some(window) = handle.native_window() {
            window.set_window_icon(window_icon());
        }
    });

    app.run();
}

#[cfg(any(target_os = "linux", windows))]
pub(super) fn window_icon() -> Option<rune_window::window::Icon> {
    use rune::image::{raster_rgba_contain, ImageLimits};
    let png = include_bytes!("../../icon.png");
    let (width, height, rgba) = raster_rgba_contain(png, 128, 128, ImageLimits::default()).ok()?;
    rune_window::window::Icon::from_rgba(rgba, width, height).ok()
}

fn setup(app: &mut MosaicTermApp, waker: Waker) {
    app.setup_input(waker.clone());
    app.setup_settings(waker);
}

pub(super) fn poll(app: &mut MosaicTermApp, now: f64, tx: &mut Tx) -> bool {
    let mut changed = app.poll_input(tx) | app.poll_settings(tx);
    let had_auth = app.pane.auth_prompt.is_some();
    let was_fullscreen = app.fullscreen();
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
        let interval = if app.pane_tree.active_pane().is_some()
            && (app.pane.pending_block.is_some() || app.pane.initializing || app.fullscreen())
        {
            0.016
        } else {
            0.1
        };
        app.next_tick = now + interval;
    }
    tx.wake_at(app.next_tick);
    if app.pane.auth_prompt.is_some() {
        if !had_auth || tx.focused().is_none() {
            tx.focus_when_shown(AUTH_INPUT, false);
        }
    } else if app.sessions.open {
        if tx.focused().is_none() {
            tx.focus_when_shown("session-host", false);
        }
    } else if !app.fullscreen()
        && (std::mem::take(&mut app.pane_focus_requested) || was_fullscreen || had_auth)
    {
        tx.focus_when_shown(COMMAND_INPUT, false);
    }
    if std::mem::take(&mut app.scroll_history_to_bottom) {
        tx.scroll_to_bottom_instant(format!("history-{}", app.pane_tree.active_id()));
    }
    if app.fullscreen() {
        changed |= app.resize_fullscreen(tx.scale());
    } else {
        let (cell_w, cell_h) = cell_size(app.terminal_font());
        for pane_id in app.pane_tree.all_pane_ids() {
            let [w, h] = app
                .pane_session(&pane_id)
                .map_or([0.0; 2], |pane| pane.viewport);
            if w > 0.0 && h > 0.0 {
                let rows = ((h - 20.0) / cell_h).max(1.0) as u16;
                let cols = ((w - 20.0) / cell_w).max(1.0) as u16;
                app.resize_pane(&pane_id, (rows, cols));
            }
        }
    }
    if app.show_metrics && now >= app.next_stats {
        app.next_stats = now + 1.0;
        app.state_manager.update_memory_stats();
        changed = true;
    }
    if changed {
        if let Some(active) = app.state_manager.active_session() {
            let path = active
                .working_directory
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("~");
            tx.set_title(format!("MosaicTerm — {path}"));
        }
    }
    changed
}

pub(super) fn key(app: &mut MosaicTermApp, event: &KeyEvent, tx: &mut Tx) -> bool {
    if app.pane.auth_prompt.is_some()
        || app.sessions.open
        || app.state_manager.error_dialog().is_some()
    {
        return false;
    }
    if app.fullscreen() {
        return app.fullscreen_key(event, tx);
    }
    if !app.history_search.open
        && app.block_menu.is_none()
        && !app.show_about_dialog
        && !app.show_dev_panel
        && !app.show_metrics
    {
        if let Some(action) = app.settings.shortcut(event, tx) {
            if shortcut(app, action, event, tx) {
                return true;
            }
        }
    }
    let ctrl = event.mods.ctrl && !event.mods.logo;
    let letter = tx
        .key_base()
        .or(match &event.key {
            Key::Command(c) => Some(*c),
            Key::Text(s) if s.len() == 1 => s.chars().next(),
            _ => None,
        })
        .map(|c| c.to_ascii_lowercase());
    if ctrl && event.mods.shift {
        match (letter, &event.key, event.mods.alt) {
            (Some('a'), _, false) => app.show_about_dialog = !app.show_about_dialog,
            (Some('d'), _, true) => app.show_dev_panel = !app.show_dev_panel,
            (Some('p'), _, false) => app.show_metrics = !app.show_metrics,
            (Some('d'), _, false) => app.handle_split_right(),
            (Some('e'), _, false) => app.handle_split_down(),
            (Some('w'), _, false) => app.handle_close_pane(),
            (_, Key::Right, false) => app.handle_navigate_pane(Direction::Right),
            (_, Key::Left, false) => app.handle_navigate_pane(Direction::Left),
            (_, Key::Up, false) => app.handle_navigate_pane(Direction::Up),
            (_, Key::Down, false) => app.handle_navigate_pane(Direction::Down),
            _ => return false,
        }
        return true;
    }
    if app.show_about_dialog || app.show_dev_panel || app.show_metrics {
        return false;
    }
    if ctrl && !event.mods.alt {
        match (letter, &event.key) {
            (Some('d'), _) if app.pane.input.text().is_empty() && !app.history_search.open => {
                app.handle_exit()
            }
            (Some('r'), _) => app.toggle_history(tx),
            _ => return scroll_or_input(app, event, tx),
        }
        return true;
    }
    if event.key == Key::Enter && event.mods.alt && tx.focused() == Some(COMMAND_INPUT) {
        app.submit(true);
        return true;
    }
    scroll_or_input(app, event, tx)
}

fn shortcut(app: &mut MosaicTermApp, action: Shortcut, event: &KeyEvent, tx: &mut Tx) -> bool {
    match action {
        Shortcut::Interrupt
            if app.pane.pending_block.is_some()
                && tx.text_selection().is_none()
                && !app.input_has_selection() =>
        {
            app.handle_interrupt_command()
        }
        Shortcut::Copy => {
            if let Some(selection) = tx.text_selection() {
                tx.copy(selection.text.clone());
            } else if let Some(selection) = app.selected_command_text() {
                tx.copy(selection);
            } else {
                return false;
            }
        }
        Shortcut::Paste if !event.is_command('v') || tx.focused() != Some(COMMAND_INPUT) => {
            tx.read_clipboard(|app: &mut MosaicTermApp, content, tx| {
                if app.pane.auth_prompt.is_none()
                    && !app.fullscreen()
                    && !app.sessions.open
                    && !app.history_search.open
                {
                    app.paste_command(content.text(), tx);
                }
            });
        }
        Shortcut::Split => app.handle_split_right(),
        Shortcut::Close if app.pane_tree.pane_count() > 1 => app.handle_close_pane(),
        Shortcut::Next => app.handle_focus_next(),
        Shortcut::Previous => app.handle_focus_previous(),
        Shortcut::Clear => app.handle_clear_screen(),
        Shortcut::Quit => tx.quit(),
        _ => return false,
    }
    true
}

fn scroll_or_input(app: &mut MosaicTermApp, event: &KeyEvent, tx: &mut Tx) -> bool {
    if app.block_menu.is_some() {
        return false;
    }
    if app.history_search.open {
        return app.input_key(event, tx);
    }
    let history = format!("history-{}", app.pane_tree.active_id());
    match event.key {
        Key::PageUp | Key::PageDown => {
            let direction = if event.key == Key::PageUp { -1.0 } else { 1.0 };
            tx.read_scroll_offset(
                history.clone(),
                move |app: &mut MosaicTermApp, offset, tx| {
                    if let Some(offset) = offset {
                        let y = offset.offset[1] + direction * offset.viewport[1] * 0.9;
                        if app.runtime_config.config().ui.smooth_scrolling {
                            tx.scroll_to_y(history, y);
                        } else {
                            tx.scroll_to_instant(history, 0.0, y);
                        }
                    }
                },
            );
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
