//! Rune command history and ANSI span construction.

use mosaicterm::models::config::{AnsiColors, Color as ConfigColor, Theme};
use mosaicterm::models::{CommandBlock, ExecutionStatus, OutputLine};
use rune::text::Span;
use rune::{col, row, text, Color, El, Family, ScrollSpec, TextStyle};

use super::MosaicTermApp;

pub(super) fn color(value: &ConfigColor) -> Color {
    let (r, g, b, a) = value.to_rgba8();
    Color::srgba_u8(r, g, b, a)
}

pub(super) fn mono(size: f32) -> TextStyle {
    TextStyle {
        family: Family::Mono,
        ..TextStyle::new(size, 400.0)
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Sgr {
    foreground: Option<Color>,
    background: Option<Color>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    inverse: bool,
}

impl Sgr {
    fn apply(&mut self, raw: &str, palette: &[Color; 16]) {
        let Some(params) = raw.strip_prefix("\x1b[").and_then(|s| s.strip_suffix('m')) else {
            return;
        };
        let mut params = params.split(';').map(|p| {
            if p.is_empty() {
                Some(0)
            } else {
                p.parse::<u8>().ok()
            }
        });
        while let Some(param) = params.next() {
            match param {
                Some(0) => *self = Self::default(),
                Some(1) => self.bold = true,
                Some(2) => self.dim = true,
                Some(3) => self.italic = true,
                Some(4) => self.underline = true,
                Some(7) => self.inverse = true,
                Some(22) => {
                    self.bold = false;
                    self.dim = false;
                }
                Some(23) => self.italic = false,
                Some(24) => self.underline = false,
                Some(27) => self.inverse = false,
                Some(n @ 30..=37) => self.foreground = Some(palette[usize::from(n - 30)]),
                Some(n @ 40..=47) => self.background = Some(palette[usize::from(n - 40)]),
                Some(n @ 90..=97) => self.foreground = Some(palette[usize::from(n - 82)]),
                Some(n @ 100..=107) => self.background = Some(palette[usize::from(n - 92)]),
                Some(39) => self.foreground = None,
                Some(49) => self.background = None,
                Some(n @ (38 | 48)) => {
                    let extended = match params.next().flatten() {
                        Some(5) => params.next().flatten().map(|i| indexed(i, palette)),
                        Some(2) => match (params.next(), params.next(), params.next()) {
                            (Some(Some(r)), Some(Some(g)), Some(Some(b))) => {
                                Some(Color::srgb_u8(r, g, b))
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(extended) = extended {
                        if n == 38 {
                            self.foreground = Some(extended);
                        } else {
                            self.background = Some(extended);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn span(self, start: usize, end: usize, fg: Color, bg: Color) -> Span {
        let fg = self.foreground.unwrap_or(fg);
        let (mut ink, background) = if self.inverse {
            (self.background.unwrap_or(bg), Some(fg))
        } else {
            (fg, self.background)
        };
        if self.dim {
            ink.a *= 0.65;
        }
        Span {
            color: Some(ink),
            bg: background,
            weight: self.bold.then_some(700.0),
            italic: self.italic,
            underline: self.underline.then_some(ink),
            ..Span::new(start, end)
        }
    }
}

fn indexed(index: u8, palette: &[Color; 16]) -> Color {
    match index {
        0..=15 => palette[usize::from(index)],
        16..=231 => {
            let cube = index - 16;
            let level = |component| match component {
                0 => 0,
                n => 55 + n * 40,
            };
            Color::srgb_u8(level(cube / 36), level(cube / 6 % 6), level(cube % 6))
        }
        _ => {
            let gray = 8 + (index - 232) * 10;
            Color::srgb_u8(gray, gray, gray)
        }
    }
}

pub(super) fn palette(ansi: &AnsiColors) -> [Color; 16] {
    [
        &ansi.black,
        &ansi.red,
        &ansi.green,
        &ansi.yellow,
        &ansi.blue,
        &ansi.magenta,
        &ansi.cyan,
        &ansi.white,
        &ansi.bright_black,
        &ansi.bright_red,
        &ansi.bright_green,
        &ansi.bright_yellow,
        &ansi.bright_blue,
        &ansi.bright_magenta,
        &ansi.bright_cyan,
        &ansi.bright_white,
    ]
    .map(color)
}

fn output_text(lines: &[OutputLine], theme: &Theme) -> (String, Vec<Span>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut sgr = Sgr::default();
    let ansi = palette(&theme.ansi);
    let fg = color(&theme.blocks.output_text);
    let bg = color(&theme.blocks.background);
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        let line_text = if line.might_have_ansi() {
            line.get_plain_text()
        } else {
            &line.text
        };
        let codes = if line.ansi_codes.is_empty() && line.might_have_ansi() {
            line.get_ansi_codes()
        } else {
            &line.ansi_codes
        };
        let mut offset = 0;
        for code in codes {
            let end = line_text
                .floor_char_boundary(code.position.min(line_text.len()))
                .max(offset);
            append_run(&mut text, &mut spans, &line_text[offset..end], sgr, fg, bg);
            sgr.apply(&code.code, &ansi);
            offset = end;
        }
        append_run(&mut text, &mut spans, &line_text[offset..], sgr, fg, bg);
    }
    (text, spans)
}

fn append_run(
    text: &mut String,
    spans: &mut Vec<Span>,
    run: &str,
    style: Sgr,
    fg: Color,
    bg: Color,
) {
    let start = text.len();
    text.push_str(run);
    if start < text.len() && style != Sgr::default() {
        spans.push(style.span(start, text.len(), fg, bg));
    }
}

pub(super) fn history(app: &MosaicTermApp, pane_id: &str, blocks: &[CommandBlock]) -> El {
    let config = &app.runtime_config.config().ui;
    let theme = &config.theme;
    let mut history = col()
        .key(format!("history-{pane_id}"))
        .role("region")
        .label("Command history")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(10.0)
        .gap(8.0)
        .scroll(ScrollSpec::stick_bottom());

    if blocks.is_empty() {
        history = history.child(
            text("Type a command below to get started")
                .font(mono(config.font_size as f32))
                .color(color(&theme.foreground)),
        );
    }

    for block in blocks {
        history = history.child(command_block(block, theme, config.font_size as f32));
    }
    history
}

fn command_block(block: &CommandBlock, theme: &Theme, size: f32) -> El {
    let colors = &theme.blocks;
    let (status, tint) = match block.status {
        ExecutionStatus::Pending => ("Pending".into(), &colors.status_pending),
        ExecutionStatus::Running => ("Running".into(), &colors.status_running),
        ExecutionStatus::Completed => ("Exit 0".into(), &colors.status_completed),
        ExecutionStatus::Failed => (
            block
                .exit_code
                .map_or_else(|| "Failed".into(), |code| format!("Exit {code}")),
            &colors.status_failed,
        ),
        ExecutionStatus::Cancelled => ("Cancelled".into(), &colors.status_cancelled),
        ExecutionStatus::TuiMode => ("Fullscreen".into(), &colors.status_tui),
    };
    let header = row()
        .w_full()
        .gap(10.0)
        .padding(8.0)
        .fill(color(&colors.header_background))
        .child(text("$").font(mono(size)).color(color(&colors.prompt)))
        .child(
            text(block.command.as_str())
                .font(mono(size))
                .color(color(&colors.command_text))
                .grow(1.0)
                .truncate()
                .selectable(true),
        )
        .child(text(status).font(mono(11.0)).color(color(tint)))
        .child(
            text(block.timestamp.format("%H:%M:%S").to_string())
                .font(mono(11.0))
                .color(color(&colors.timestamp)),
        );
    let mut view = col()
        .key(format!("block-{}", block.id))
        .w_full()
        .radius(5.0)
        .border(1.0, color(&colors.border))
        .fill(color(&colors.background))
        .child(header);

    if !block.output.is_empty() {
        let (output, spans) = output_text(&block.output, theme);
        view = view.child(
            text(output)
                .key(format!("output-{}", block.id))
                .w_full()
                .font(mono(size))
                .wrap()
                .spans(spans)
                .color(color(&colors.output_text))
                .selection_color(color(&theme.selection))
                .selectable(true)
                .padding(8.0),
        );
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_carries_ansi_across_lines_and_uses_configured_palette() {
        let theme = Theme::default();
        let lines = [
            OutputLine::new("\x1b[31mé"),
            OutputLine::new("界\x1b[0m normal"),
        ];
        let (plain, spans) = output_text(&lines, &theme);
        assert_eq!(plain, "é\n界 normal");
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[1].color, Some(color(&theme.ansi.red)));
        assert_eq!(&plain[spans[1].start as usize..spans[1].end as usize], "界");
    }

    #[test]
    fn output_consumes_extended_color_parameters_as_a_unit() {
        let lines = [OutputLine::new("\x1b[38;2;3;4;91mRGB\x1b[48;5;232m gray")];
        let (_, spans) = output_text(&lines, &Theme::default());
        assert_eq!(spans[0].color, Some(Color::srgb_u8(3, 4, 91)));
        assert!(!spans[0].italic);
        assert!(spans[0].underline.is_none());
        assert_eq!(spans[1].bg, Some(Color::srgb_u8(8, 8, 8)));
    }
}
