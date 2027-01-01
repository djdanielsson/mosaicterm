//! Named Rune snapshots with sample terminal data and no live PTY.

use std::path::PathBuf;
use std::time::Duration;

use mosaicterm::models::{CommandBlock, OutputLine};

use super::MosaicTermApp;

pub(super) fn command_window(app: &mut MosaicTermApp) {
    app.state_manager.set_initialization_attempted(true);
    let directory = PathBuf::from("/projects/mosaicterm");
    if let Some(session) = app.state_manager.active_session_mut() {
        session.working_directory = directory.clone();
        session.git_context = Some("main".into());
    }
    app.pane.status_message = Some("Preview".into());
    app.pane.prompt_text = "mosaicterm $".into();
    for (command, code, lines) in [
        (
            "ls",
            0,
            vec![
                "\x1b[34mcrates/   docs/   examples/\x1b[0m",
                "Cargo.toml   README.md",
            ],
        ),
        (
            "cargo test --quiet",
            0,
            vec![
                "running 5 tests",
                "\x1b[32mtest result: ok. 5 passed; 0 failed\x1b[0m",
            ],
        ),
        (
            "cat local.toml",
            1,
            vec!["\x1b[31mcat: local.toml: No such file or directory\x1b[0m"],
        ),
    ] {
        let mut block = CommandBlock::new(command.into(), directory.clone());
        block.add_output_lines(lines.into_iter().map(OutputLine::new).collect());
        block.mark_completed_with_code(Duration::from_millis(100), code);
        app.state_manager.add_command_block(block);
    }
}

pub(super) fn fullscreen(app: &mut MosaicTermApp) {
    command_window(app);
    app.pane
        .tui_overlay
        .start("Fullscreen terminal preview".into());
    app.pane.tui_overlay.add_raw_output(
        b"\x1b[1;36mMosaicTerm terminal grid\x1b[0m\r\n\r\n\x1b[7m MODE     STATUS  \x1b[0m\r\n Cursor   active\r\n Colors   \x1b[31mred\x1b[0m  \x1b[32mgreen\x1b[0m  \x1b[34mblue\x1b[0m\r\n\r\nReady.",
    );
}
