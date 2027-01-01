//! Live configuration and font registration for the Rune host.

use std::sync::mpsc::{self, Receiver};

use mosaicterm::config::{prompt::PromptFormatter, watcher::ConfigWatcher, Config, KeyBindings};
use rune::{Chord, KeyEvent, Latest, TextStyle, Tx, Waker};

use super::blocks::mono;
use super::{find_system_font, send_system_notification, MosaicTermApp};

pub(super) const FALLBACK_MONO: &str = "IBM Plex Mono";
pub(super) const MONO_FONT: &[u8] = include_bytes!("../../assets/fonts/IBMPlexMono-Regular.ttf");

#[derive(Default)]
pub(super) struct Settings {
    updates: Option<Receiver<Config>>,
    font: Latest<(String, Option<Vec<u8>>)>,
    shortcuts: Vec<(Shortcut, Chord)>,
}

#[derive(Clone, Copy)]
pub(super) enum Shortcut {
    Interrupt,
    Copy,
    Paste,
    Split,
    Close,
    Next,
    Previous,
    Clear,
    Quit,
}

impl Settings {
    pub(super) fn set_shortcuts(&mut self, config: &KeyBindings) {
        self.shortcuts = [
            ("interrupt", Shortcut::Interrupt),
            ("copy", Shortcut::Copy),
            ("paste", Shortcut::Paste),
            ("new_tab", Shortcut::Split),
            ("close_tab", Shortcut::Close),
            ("next_tab", Shortcut::Next),
            ("prev_tab", Shortcut::Previous),
            ("clear", Shortcut::Clear),
            ("quit", Shortcut::Quit),
        ]
        .into_iter()
        .filter_map(|(name, action)| {
            let binding = config
                .bindings
                .get(name)
                .filter(|binding| binding.enabled)?;
            match Chord::parse(&binding.key) {
                Ok(chord) => Some((action, chord)),
                Err(error) => {
                    tracing::warn!("Invalid key binding {name}: {error}");
                    None
                }
            }
        })
        .collect();
    }

    pub(super) fn shortcut(&self, event: &KeyEvent, tx: &Tx) -> Option<Shortcut> {
        self.shortcuts
            .iter()
            .find_map(|(action, chord)| chord.matches_tx(event, tx).then_some(*action))
    }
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
                    self.settings.set_shortcuts(&config.key_bindings);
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
                tx.set_font_families("Inter", format!("{family}, {FALLBACK_MONO}"));
            } else {
                let message = format!("Font {name} unavailable. Using {FALLBACK_MONO}");
                send_system_notification("MosaicTerm", &message);
                self.startup_messages.push(message);
                tx.set_font_families("Inter", FALLBACK_MONO);
            }
            self.theme_revision = self.theme_revision.wrapping_add(1);
            changed = true;
        }

        changed
    }
}
