//! Live configuration and font registration for the Rune host.

use std::sync::mpsc::{self, Receiver};

use mosaicterm::config::{prompt::PromptFormatter, watcher::ConfigWatcher, Config};
use rune::{Latest, TextStyle, Tx, Waker};

use super::blocks::mono;
use super::{find_system_font, send_system_notification, MosaicTermApp};

#[derive(Default)]
pub(super) struct Settings {
    updates: Option<Receiver<Config>>,
    font: Latest<(String, Option<Vec<u8>>)>,
}

impl MosaicTermApp {
    pub(super) fn terminal_font(&self) -> TextStyle {
        mono(self.runtime_config.config().ui.font_size as f32)
    }

    pub(super) fn setup_settings(&mut self, waker: Waker) {
        self.settings.font.set_waker(waker.clone());
        self.request_font();
        let Some(path) = self
            .runtime_config
            .config_path()
            .map(std::path::Path::to_path_buf)
        else {
            return;
        };
        let config = self.runtime_config.config().clone();
        let (send, receive) = mpsc::channel();
        self.settings.updates = Some(receive);
        self.runtime.spawn(async move {
            let path = path.canonicalize().unwrap_or(path);
            if let Err(error) = ConfigWatcher::start_background_watch(path, config, move |config| {
                if send.send(config).is_ok() {
                    waker();
                }
            }) {
                tracing::warn!("Could not watch configuration: {error}");
            }
        });
    }

    fn request_font(&self) {
        self.settings.font.request(
            self.runtime_config.config().ui.font_family.clone(),
            |family| {
                let data = find_system_font(&family);
                (family, data)
            },
        );
    }

    pub(super) fn poll_settings(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(next) = self
            .settings
            .updates
            .as_ref()
            .and_then(|updates| updates.try_iter().last())
        {
            let old_font = self.runtime_config.config().ui.font_family.clone();
            match self.runtime_config.set_config(next) {
                Ok(()) => {
                    let config = self.runtime_config.config();
                    self.prompt_formatter =
                        PromptFormatter::new(config.terminal.prompt_format.clone())
                            .with_style(config.prompt.style.clone())
                            .with_custom_segments(config.prompt.segments.clone());
                    if config.ui.font_family != old_font {
                        self.request_font();
                    }
                    self.theme_revision = self.theme_revision.wrapping_add(1);
                    self.update_prompt();
                    self.set_status_message(Some("Configuration reloaded".into()));
                }
                Err(error) => {
                    self.set_status_message(Some(format!("Configuration reload failed: {error}")))
                }
            }
            changed = true;
        }

        if let Some((name, data)) = self.settings.font.take() {
            let family = data.and_then(|bytes| tx.add_font(bytes).into_iter().next());
            if let Some(family) = family {
                self.startup_messages.push(format!("Loaded font {family}"));
                tx.set_font_families("Inter", family);
            } else {
                let message = format!("Font {name} unavailable. Using system monospace");
                send_system_notification("MosaicTerm", &message);
                self.startup_messages.push(message);
                tx.set_font_families("Inter", "ui-monospace");
            }
            self.theme_revision = self.theme_revision.wrapping_add(1);
            changed = true;
        }

        changed
    }
}
