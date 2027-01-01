//! Masked SSH authentication backed by Rune's dedicated secret editor.

use mosaicterm::models::config::Theme;
use mosaicterm::security_audit;
use mosaicterm::terminal::ssh_prompt::SshPromptType;
use rune::{col, row, secret_input, text, text_input, El, SecretInput, TextEdit, Tx};
use zeroize::Zeroizing;

use super::blocks::color;
use super::command_input::COMMAND_INPUT;
use super::view::{button, dialog};
use super::MosaicTermApp;

pub(super) const AUTH_INPUT: &str = "ssh-response";

pub(super) struct AuthPrompt {
    kind: SshPromptType,
    message: String,
    secret: SecretInput,
    response: TextEdit,
}

impl AuthPrompt {
    pub(super) fn new(kind: SshPromptType, message: &str) -> Self {
        security_audit::log_auth_prompt(match kind {
            SshPromptType::HostKeyVerification => "host_key",
            SshPromptType::Passphrase => "passphrase",
            SshPromptType::Password => "password",
            SshPromptType::Generic => "generic",
        });
        Self {
            kind,
            message: message
                .chars()
                .filter(|c| !c.is_control() || *c == '\n')
                .take(500)
                .collect(),
            secret: SecretInput::default(),
            response: TextEdit::default(),
        }
    }
}

impl MosaicTermApp {
    pub(super) fn auth_dialog(&self, prompt: &AuthPrompt, theme: &Theme) -> El {
        let font = self.terminal_font();
        let input = if prompt.kind.is_secret() {
            secret_input(&prompt.secret, font).on_secret_edit_opt(|app: &mut MosaicTermApp| {
                app.pane
                    .auth_prompt
                    .as_mut()
                    .map(|prompt| &mut prompt.secret)
            })
        } else {
            text_input(&prompt.response, font)
                .single_line()
                .on_edit_opt(|app: &mut MosaicTermApp| {
                    app.pane
                        .auth_prompt
                        .as_mut()
                        .map(|prompt| &mut prompt.response)
                })
        };
        let hint = match prompt.kind {
            SshPromptType::HostKeyVerification => {
                "Type yes to accept the host key, or no to decline"
            }
            SshPromptType::Passphrase => "SSH key passphrase",
            SshPromptType::Password => "SSH password",
            SshPromptType::Generic => "SSH response",
        };
        let body = col()
            .w_full()
            .gap(10.0)
            .child(
                text(prompt.message.as_str())
                    .font(font)
                    .color(color(&theme.foreground))
                    .wrap(),
            )
            .child(
                input
                    .key(AUTH_INPUT)
                    .label(hint)
                    .placeholder(hint, color(&theme.input.placeholder))
                    .w_full()
                    .padding(8.0)
                    .fill(color(&theme.input.background))
                    .color(color(&theme.input.text))
                    .border(1.0, color(&theme.input.border))
                    .on_submit(Self::submit_auth),
            )
            .child(
                row()
                    .gap(8.0)
                    .child(button("auth-submit", "Submit", theme, Self::submit_auth))
                    .child(button("auth-cancel", "Cancel", theme, Self::cancel_auth)),
            );
        dialog(
            "ssh-auth",
            prompt.kind.title(),
            body,
            theme,
            Self::cancel_auth,
        )
    }

    fn cancel_auth(&mut self, tx: &mut Tx) {
        self.pane.auth_prompt = None;
        self.pane.ssh_prompt_buffer.clear();
        self.send_terminal_bytes(b"\x03");
        tx.focus_when_shown(COMMAND_INPUT, false);
    }

    fn submit_auth(&mut self, tx: &mut Tx) {
        let Some(prompt) = self.pane.auth_prompt.take() else {
            return;
        };
        let send = |text: &str| {
            let mut bytes = Zeroizing::new(Vec::with_capacity(text.len() + 1));
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(b'\n');
            self.send_terminal_bytes(&bytes)
        };
        let sent = if prompt.kind.is_secret() {
            prompt.secret.expose_secret(send)
        } else {
            send(&prompt.response.text)
        };
        if sent && !self.pane.ssh_session_active {
            if let Some(command) = &self.pane.ssh_session_command {
                let host = self.extract_ssh_host(command);
                self.pane.ssh_session_active = true;
                self.pane.ssh_prompt_buffer.clear();
                security_audit::log_ssh_session_start(&host);
                self.set_status_message(Some(format!("Connected to {host}")));
                self.update_prompt();
            }
        }
        tx.focus_when_shown(COMMAND_INPUT, false);
    }
}
