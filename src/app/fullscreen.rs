//! Full-window Rune grid for terminal programs.

use std::rc::Rc;

use futures::executor;
use mosaicterm::models::config::Theme;
use mosaicterm::terminal::tui::{Cell, CellStyle, ScreenColor};
use rune::text::Span;
use rune::{col, grid, row, text, Color, El, GridRow, Key, KeyEvent, TextStyle, Tx};

use super::blocks::{color, indexed, palette};
use super::view::button;
use super::MosaicTermApp;

pub(super) fn cell_size(font: TextStyle) -> (f32, f32) {
    let width = rune::text::advance("0", font);
    let width = if width.is_finite() && width > 0.0 {
        width
    } else {
        font.size * 0.6
    };
    (width, font.line_px())
}

pub(super) fn view(app: &MosaicTermApp, theme: &Theme, font: TextStyle) -> El {
    let screen = &app.pane.tui_overlay;
    let (_, cols) = screen.buffer_size();
    let (cell_w, cell_h) = cell_size(font);
    let ansi = palette(&theme.ansi);
    let rows = screen
        .rows()
        .map(|cells| Rc::new(grid_row(cells, font, theme, &ansi)))
        .collect();
    let mut contents = grid(cols as u16, cell_w, cell_h, rows)
        .key("terminal-grid")
        .label("Fullscreen terminal");
    if let Some((x, y)) = screen.cursor() {
        contents = contents
            .grid_caret(x, y)
            .grid_caret_color(color(&theme.input.cursor));
    }

    col()
        .key("fullscreen")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(color(&theme.background))
        .on_paste(|app: &mut MosaicTermApp, text, _| app.paste_fullscreen(text))
        .child(
            row()
                .key("fullscreen-toolbar")
                .w_full()
                .items_center()
                .gap(10.0)
                .padding(8.0)
                .fill(color(&theme.status_bar.background))
                .child(
                    text(screen.command().unwrap_or("Fullscreen terminal"))
                        .font(font)
                        .color(color(&theme.foreground))
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    text("Esc twice to close")
                        .font(font)
                        .color(color(&theme.status_bar.text)),
                )
                .child(button("exit-fullscreen", "Exit", theme, |app, _| {
                    app.exit_fullscreen()
                })),
        )
        .child(
            col()
                .key("fullscreen-viewport")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .clip_soft(0.0)
                .on_layout(|app: &mut MosaicTermApp, [_, _, w, h]| app.tui_viewport = [w, h])
                .child(contents),
        )
}

fn grid_row(cells: &[Cell], font: TextStyle, theme: &Theme, ansi: &[Color; 16]) -> GridRow {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut fills = Vec::new();
    let mut start_col = 0;
    while start_col < cells.len() {
        let style = cells[start_col].style;
        let end_col = start_col
            + cells[start_col..]
                .iter()
                .take_while(|cell| cell.style == style)
                .count();
        let start_byte = text.len();
        text.extend(cells[start_col..end_col].iter().map(|cell| cell.ch));
        let (fg, bg) = colors(style, theme, ansi);
        spans.push(Span {
            color: Some(fg),
            italic: style.italic,
            weight: style.bold.then_some(700.0),
            underline: style.underline.then_some(fg),
            ..Span::new(start_byte, text.len())
        });
        if style.bg != ScreenColor::Default || style.reverse {
            fills.push((start_col as u16, end_col as u16, bg));
        }
        start_col = end_col;
    }
    let mut row = GridRow::new(text, spans, font);
    for (start, end, bg) in fills {
        row = row.fill(start, end, bg);
    }
    row
}

fn colors(style: CellStyle, theme: &Theme, ansi: &[Color; 16]) -> (Color, Color) {
    let resolve = |value, default| match value {
        ScreenColor::Default => color(default),
        ScreenColor::Indexed(n) => indexed(n, ansi),
        ScreenColor::Rgb(r, g, b) => Color::srgb_u8(r, g, b),
    };
    let mut fg = resolve(style.fg, &theme.foreground);
    let mut bg = resolve(style.bg, &theme.background);
    if style.reverse {
        std::mem::swap(&mut fg, &mut bg);
    }
    if style.dim {
        fg.a *= 0.65;
    }
    (fg, bg)
}

impl MosaicTermApp {
    pub(super) fn fullscreen(&self) -> bool {
        self.pane.tui_overlay.is_active() && !self.pane.tui_overlay.has_exited()
    }

    pub(super) fn resize_fullscreen(&mut self, scale: f32) -> bool {
        let [w, h] = self.tui_viewport;
        if w <= 0.0 || h <= 0.0 || !self.fullscreen() {
            return false;
        }
        let (cell_w, cell_h) = cell_size(self.terminal_font());
        let cols = (w / cell_w).clamp(1.0, 1024.0) as u16;
        let rows = (h / cell_h).clamp(1.0, 512.0) as u16;
        let changed = self.pane.tui_overlay.buffer_size() != (rows.into(), cols.into());
        self.pane.tui_overlay.resize(
            rows,
            cols,
            (cell_w * scale).round() as u32,
            (cell_h * scale).round() as u32,
        );
        self.pane.tui_overlay.refresh_ghostty_screen();
        Self::resize_session(&self.pty_manager, &mut self.pane, (rows, cols));
        changed
    }

    pub(super) fn exit_fullscreen(&mut self) {
        self.handle_interrupt_command();
        self.pane.tui_overlay.stop();
        self.pane_focus_requested = true;
        self.last_tui_escape = None;
    }

    pub(super) fn send_terminal_bytes(&self, bytes: &[u8]) -> bool {
        let Some(handle) = self
            .pane
            .terminal
            .as_ref()
            .and_then(|terminal| terminal.pty_handle())
        else {
            return false;
        };
        match executor::block_on(self.pty_manager.send_input(handle, bytes)) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!("Failed to send terminal input: {error}");
                false
            }
        }
    }

    fn paste_fullscreen(&self, text: &str) {
        if self.pane.tui_overlay.bracketed_paste() {
            self.send_terminal_bytes(format!("\x1b[200~{text}\x1b[201~").as_bytes());
        } else {
            self.send_terminal_bytes(text.as_bytes());
        }
    }

    pub(super) fn fullscreen_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if event.key == Key::Escape {
            let now = tx.clock();
            if self
                .last_tui_escape
                .replace(now)
                .is_some_and(|last| now - last < 0.4)
            {
                self.exit_fullscreen();
                return true;
            }
        }

        let paste = event.is_command('v') && (event.mods.logo || event.mods.shift);
        if paste {
            tx.read_clipboard(|app: &mut MosaicTermApp, result, _| {
                if app.fullscreen() {
                    app.paste_fullscreen(result.text());
                }
            });
            return true;
        }
        let bytes = terminal_sequence(
            event,
            tx.key_base(),
            self.pane.tui_overlay.application_cursor(),
        );
        if !bytes.is_empty() {
            self.send_terminal_bytes(&bytes);
        }
        true
    }
}

fn terminal_sequence(event: &KeyEvent, base: Option<char>, application_cursor: bool) -> Vec<u8> {
    let sequence: &[u8] = match &event.key {
        Key::Enter => b"\r",
        Key::Backspace => b"\x7f",
        Key::Tab if event.mods.shift => b"\x1b[Z",
        Key::Tab => b"\t",
        Key::Escape => b"\x1b",
        Key::Up if application_cursor => b"\x1bOA",
        Key::Down if application_cursor => b"\x1bOB",
        Key::Right if application_cursor => b"\x1bOC",
        Key::Left if application_cursor => b"\x1bOD",
        Key::Up => b"\x1b[A",
        Key::Down => b"\x1b[B",
        Key::Right => b"\x1b[C",
        Key::Left => b"\x1b[D",
        Key::Home => b"\x1b[H",
        Key::End => b"\x1b[F",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        Key::Delete => b"\x1b[3~",
        Key::Insert => b"\x1b[2~",
        Key::Function(n @ 1..=12) => [
            b"\x1bOP".as_slice(),
            b"\x1bOQ",
            b"\x1bOR",
            b"\x1bOS",
            b"\x1b[15~",
            b"\x1b[17~",
            b"\x1b[18~",
            b"\x1b[19~",
            b"\x1b[20~",
            b"\x1b[21~",
            b"\x1b[23~",
            b"\x1b[24~",
        ][usize::from(*n - 1)],
        _ if event.mods.ctrl && !event.mods.logo && !event.mods.alt => {
            let letter = base.or(match &event.key {
                Key::Command(c) => Some(*c),
                Key::Text(text) if text.len() == 1 => text.chars().next(),
                _ => None,
            });
            return letter
                .filter(char::is_ascii_alphabetic)
                .map(|c| vec![(c.to_ascii_lowercase() as u8) - b'a' + 1])
                .unwrap_or_default();
        }
        Key::Text(text) if !event.mods.logo => {
            if event.mods.alt && !event.mods.ctrl && !cfg!(target_os = "macos") {
                return [b"\x1b", text.as_bytes()].concat();
            }
            return text.as_bytes().to_vec();
        }
        _ => b"",
    };
    sequence.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn terminal_keys_use_application_cursor_and_control_bytes() {
        let up = KeyEvent {
            key: Key::Up,
            mods: Mods::default(),
        };
        assert_eq!(terminal_sequence(&up, None, true), b"\x1bOA");
        assert_eq!(terminal_sequence(&up, None, false), b"\x1b[A");
        let ctrl_c = KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        };
        assert_eq!(terminal_sequence(&ctrl_c, None, false), [3]);
    }
}
