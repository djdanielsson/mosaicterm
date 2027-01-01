//! Headless tests of the actual Rune tree and input path.

use std::time::Duration;

use mosaicterm::config::RuntimeConfig;
use mosaicterm::history::HistoryManager;
use mosaicterm::models::{CommandBlock, ExecutionStatus, OutputLine};
use rune::{AppSpec, Env, Key, KeyEvent, Mods, Runtime};

use super::command_input::COMMAND_INPUT;
use super::{auth, view, MosaicTermApp};

const SIZE: (f32, f32) = (880.0, 580.0);

fn fixture() -> (tempfile::TempDir, MosaicTermApp) {
    let root = tempfile::tempdir().unwrap();
    let mut config = RuntimeConfig::new_minimal();
    config.config_mut().terminal.working_directory = Some(root.path().into());
    config.config_mut().terminal.shell_path = "bash".into();
    let mut app = MosaicTermApp::with_config(config);
    app.history_manager = HistoryManager::with_path(root.path().join("history")).unwrap();
    (root, app)
}

fn runtime(app: MosaicTermApp) -> Runtime<MosaicTermApp> {
    AppSpec {
        poll: Some(view::poll),
        families: ("Inter", super::settings::FALLBACK_MONO),
        setup: Some(MosaicTermApp::setup_input),
        ..AppSpec::without_init("MosaicTerm", SIZE, view::view)
    }
    .with_state(app)
    .add_static_font_with(super::settings::MONO_FONT, rune::FontFace::default())
    .on_key_capture(view::key)
    .headless_runtime(SIZE, Env::new(true, 1.0))
}

fn type_text(rt: &mut Runtime<MosaicTermApp>, text: &str) {
    rt.key(KeyEvent::from(Key::Text(text.into())));
    rt.frame(0.016);
}

fn wait_for(rt: &mut Runtime<MosaicTermApp>, condition: impl Fn(&MosaicTermApp) -> bool) {
    let start = std::time::Instant::now();
    while !condition(&rt.state) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
        rt.frame(0.016);
    }
    assert!(condition(&rt.state), "terminal state timed out");
}

#[test]
fn history_layout_keeps_the_prompt_below_output_and_redacts_ssh_secrets() {
    let (root, mut app) = fixture();
    app.state_manager.set_initialization_attempted(true);
    let mut block = CommandBlock::new("printf test".into(), root.path().into());
    block.mark_completed(Duration::ZERO);
    for _ in 0..100 {
        block.add_output_line(OutputLine::new("\x1b[31mcolored output\x1b[0m"));
    }
    let output_key = format!("output-{}", block.id);
    app.state_manager.add_command_block(block);
    let mut rt = runtime(app);
    rt.frame(0.0);
    let history = rt.presented("history-pane-0").unwrap().0;
    let input = rt.presented(COMMAND_INPUT).unwrap().0;
    assert!(history[3] > 0.0);
    assert!(history[1] + history[3] <= input[1]);
    assert!(rt.presented(&output_key).is_some());

    rt.update(|app, tx| {
        app.pane.auth_prompt = Some(auth::AuthPrompt::new(
            mosaicterm::terminal::ssh_prompt::SshPromptType::Password,
            "Password:",
        ));
        tx.focus_when_shown(auth::AUTH_INPUT, false);
    });
    rt.frame(0.016);
    type_text(&mut rt, "headless-secret-test");
    assert!(rt.presented("ssh-auth").is_some());
    let tree = format!("{:?}", rt.accessibility_json());
    assert!(!tree.contains("headless-secret-test"));
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.016);
    assert!(rt.state.pane.auth_prompt.is_none());
}

#[cfg(unix)]
#[test]
fn rune_keys_submit_commands_open_history_and_drive_alternate_screen() {
    if !super::command_exists("bash") {
        return;
    }
    let (_root, app) = fixture();
    let mut rt = runtime(app);
    rt.frame(0.0);
    wait_for(&mut rt, MosaicTermApp::can_submit_command);
    rt.update(|_, tx| tx.focus(COMMAND_INPUT, false));
    type_text(&mut rt, "printf '\\033[31mred\\033[0m\\n'");
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    wait_for(&mut rt, |app| {
        app.state_manager
            .get_command_history()
            .last()
            .is_some_and(|block| block.status == ExecutionStatus::Completed)
    });
    let block = &rt.state.state_manager.get_command_history()[0];
    assert_eq!(block.get_plain_output().trim(), "red");
    assert!(rt.presented(&format!("output-{}", block.id)).is_some());

    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    rt.key(KeyEvent {
        key: Key::Command('r'),
        mods: ctrl,
    });
    rt.frame(0.016);
    assert!(rt.presented("history-search").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(0.016);
    assert!(!rt.state.history_search.open);

    type_text(
        &mut rt,
        "printf '\\033[?1049h\\033[2J\\033[Hfullscreen'; read -rsn 1; printf '\\033[?1049l\\n'",
    );
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    wait_for(&mut rt, MosaicTermApp::fullscreen);
    assert!(rt.presented("terminal-grid").is_some());
    type_text(&mut rt, "q");
    wait_for(&mut rt, |app| !app.fullscreen() && app.can_submit_command());
    assert!(rt.presented(COMMAND_INPUT).is_some());

    rt.key(KeyEvent {
        key: Key::Command('d'),
        mods: Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    });
    rt.frame(0.016);
    let first = rt.presented("pane-pane-0").unwrap().0;
    let second_key = format!("pane-{}", rt.state.pane_tree.active_id());
    let second = rt.presented(&second_key).unwrap().0;
    assert!(first[0] + first[2] <= second[0]);
    rt.state.shutdown();
}

#[test]
fn native_window_icon_fits_the_x11_request_budget() {
    #[cfg(any(target_os = "linux", windows))]
    assert!(view::window_icon().is_some());
}
