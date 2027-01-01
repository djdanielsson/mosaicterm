//! Input and Keyboard Handling
//!
//! This module handles keyboard shortcuts, navigation, scroll handling,
//! and focus management for the terminal application.
//!
//! ## Keyboard Shortcuts
//!
//! | Shortcut | Action | Works When Focused |
//! |----------|--------|-------------------|
//! | Ctrl+C | Interrupt running command | Always |
//! | Ctrl+L | Clear screen | Always |
//! | Ctrl+R | Toggle history search | Always |
//! | Ctrl+Q | Quit application | No focus |
//! | Ctrl+D | Send EOF | Always |
//! | Page Up | Scroll up | Always |
//! | Page Down | Scroll down | Always |
//! | Ctrl+Home | Scroll to top | Always |
//! | Ctrl+End | Scroll to bottom | Always |
//! | Ctrl+Tab | Focus next element | Always |
//! | Ctrl+Shift+Tab | Focus previous element | Always |
//!
//! ## Focus Management
//!
//! Some shortcuts (like Ctrl+Q) only work when no text input is focused,
//! to avoid interfering with text editing. Others (like Ctrl+C for interrupt)
//! work regardless of focus state because they are critical operations.

use futures::executor;
use tracing::{info, warn};

use super::{AsyncRequest, MosaicTermApp};

impl MosaicTermApp {
    pub(super) fn handle_interrupt_command(&mut self) {
        let Some(block_id) = self.pane.pending_block.clone() else {
            return;
        };
        self.handle_interrupt_specific_command(block_id);
    }

    pub(super) fn handle_interrupt_specific_command(&mut self, block_id: String) {
        if self.pane.pending_block.as_deref() != Some(&block_id) {
            return;
        }
        let Some(handle) = self
            .pane
            .terminal
            .as_ref()
            .and_then(|terminal| terminal.pty_handle())
            .cloned()
        else {
            return;
        };
        if self.interrupt_pty(handle) {
            self.pane.interrupted = true;
            self.set_status_message(Some("Interrupting command…".to_string()));
        }
    }

    pub(super) fn interrupt_pty(&self, handle: mosaicterm::pty::PtyHandle) -> bool {
        let pane_id = self.pane_tree.active_id().to_string();
        self.async_tx
            .send(AsyncRequest::SendInterrupt { pane_id, handle })
            .is_ok()
    }

    /// Handle screen clearing (Ctrl+L)
    pub(super) fn handle_clear_screen(&mut self) {
        // Clear command history (visual blocks) but preserve input history for arrow keys
        self.state_manager.clear_command_history();

        info!("Clear screen requested (Ctrl+L)");
        self.set_status_message(Some("Screen cleared".to_string()));
    }

    /// Handle exit (Ctrl+D)
    pub(super) fn handle_exit(&mut self) {
        // Send EOF to the shell/session currently attached to the PTY.
        let Some(handle) = self
            .pane
            .terminal
            .as_ref()
            .and_then(|terminal| terminal.pty_handle())
            .cloned()
        else {
            return;
        };
        match executor::block_on(self.pty_manager.send_input(&handle, &[4])) {
            Ok(()) => info!("Exit requested (Ctrl+D)"),
            Err(error) => warn!("Failed to send EOF (Ctrl+D): {error}"),
        }
    }

    pub(super) fn handle_focus_next(&mut self) {
        // Cycle focus to next UI element
        // This would cycle between input field, command history, etc.
        info!("Focus next requested (Ctrl+Tab)");
        self.set_status_message(Some("Focus cycled to next element".to_string()));
    }

    /// Handle focus previous (Ctrl+Shift+Tab)
    pub(super) fn handle_focus_previous(&mut self) {
        info!("Focus previous requested (Ctrl+Shift+Tab)");
        self.set_status_message(Some("Focus cycled to previous element".to_string()));
    }

    /// Split active pane to the right
    pub(super) fn handle_split_right(&mut self) {
        self.split_active_pane(super::pane_tree::SplitAxis::Horizontal);
    }

    /// Split active pane downward
    pub(super) fn handle_split_down(&mut self) {
        self.split_active_pane(super::pane_tree::SplitAxis::Vertical);
    }

    fn split_active_pane(&mut self, axis: super::pane_tree::SplitAxis) {
        let config = &self.runtime_config.config().terminal;
        let host = self
            .pane
            .persistent
            .as_ref()
            .map(|session| session.host.clone());
        let working_dir = self
            .pane
            .terminal
            .as_ref()
            .map(|terminal| terminal.get_working_directory())
            .filter(|dir| dir.is_dir() && !self.is_persistent_remote())
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| Self::initial_working_dir(config));
        if self.add_split(axis, working_dir.clone()) {
            if let Some(host) = host {
                let session = mosaicterm::session::persistent::PersistentSession::new(host);
                self.launch_shell(
                    working_dir,
                    super::ShellLaunch::Persistent {
                        session,
                        create: true,
                    },
                );
            } else {
                self.request_shell(working_dir);
            }
        }
    }

    pub(super) fn add_split(
        &mut self,
        axis: super::pane_tree::SplitAxis,
        working_dir: std::path::PathBuf,
    ) -> bool {
        let previous_id = self.pane_tree.active_id().to_string();
        let (_, shell_type) = self.runtime_config.config().terminal.shell();
        let session_id = self.state_manager.create_session(working_dir, shell_type);
        if self
            .pane_tree
            .split(&previous_id, axis, session_id.clone())
            .is_some()
        {
            self.switch_pane_session(&previous_id);
            true
        } else {
            self.state_manager.remove_session(&session_id);
            self.switch_pane_session(&previous_id);
            false
        }
    }

    pub(super) fn handle_close_pane(&mut self) {
        let id = self.pane_tree.active_id().to_string();
        if self.pane_tree.pane_count() <= 1 {
            return;
        }
        let session_id = self
            .pane_tree
            .active_pane()
            .expect("active pane")
            .session_id
            .clone();
        if self.pane_tree.close(&id) {
            if let Some(terminal) = self.pane.terminal.take() {
                self.close_terminal(terminal);
            }
            self.state_manager.remove_session(&session_id);
            self.pane = super::PaneSession::default();
            self.switch_pane_session(&id);
            self.save_session_layout();
        }
    }

    pub(super) fn handle_navigate_pane(&mut self, direction: super::pane_tree::Direction) {
        let previous = self.pane_tree.active_id().to_string();
        self.pane_tree.navigate(direction);
        if previous != self.pane_tree.active_id() {
            self.switch_pane_session(&previous);
        }
    }
}
