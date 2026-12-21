# MosaicTerm

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](https://github.com/djdanielsson/mosaicterm/blob/main/LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.95%2B-orange.svg)](https://www.rust-lang.org/)
[![CI](https://github.com/djdanielsson/mosaicterm/actions/workflows/ci.yml/badge.svg)](https://github.com/djdanielsson/mosaicterm/actions/workflows/ci.yml)

A modern terminal emulator that groups commands and their outputs into discrete, scrollable blocks. Built in Rust with [egui](https://github.com/emilk/egui).

![MosaicTerm](docs/assets/screenshots/main.png)

## Why MosaicTerm?

- **Block-based history** -- Each command and its output is a separate, scrollable block with status indicators, right-click actions, and selectable output
- **Pinned prompt block** -- Input stays in a focused block at the bottom, with ghost completion and history search
- **Shell integration** -- OSC 133/7 integration reports command boundaries, exit codes, and working directories for Bash and Zsh
- **Remote and container shells** -- SSH, `podman`/`docker`/`kubectl exec` and `run`, `su`, and `sudo -i` sessions switch the prompt to the nested shell and support Ctrl+D to return
- **Program activity** -- Optional OSC 7501 status reports show working/blocked/done/error state in the status bar
- **Session persistence** -- Opt-in tmux-backed sessions for local and SSH shells, including split layouts and recent output restore
- **TUI app support** -- Run vim, htop, top, nano, and other fullscreen apps in an overlay, optionally backed by libghostty-vt
- **Split panes** -- Native multi-pane support with PTY resize propagation
- **Configurable prompts** -- 6 built-in styles (Classic, Minimal, Powerline, Starship, OhMyZsh, Custom) with color control
- **Tool integrations** -- fzf (fuzzy completion/history search), zoxide (smart `z`/`zi`), and tmux detected automatically
- **Cross-platform** -- macOS, Linux, and Windows

## Quick Start

**Download** the latest release from [Releases](https://github.com/djdanielsson/mosaicterm/releases), or build from source:

```bash
git clone https://github.com/djdanielsson/mosaicterm.git
cd mosaicterm
cargo run --release
```

Requires Rust 1.95+. See the [Quick Start Guide](docs/QUICKSTART.md) for platform-specific install instructions, or browse the [documentation site](https://djdanielsson.github.io/mosaicterm/).

## Configuration

Create `~/.config/mosaicterm/config.toml` (or `$XDG_CONFIG_HOME/mosaicterm/config.toml`):

```toml
[ui]
font_family = "JetBrains Mono"
font_size = 12
theme_name = "default-dark"

[prompt]
style = "minimal"

[session]
persistence = false
auto_restore = false
```

See the [Configuration Reference](docs/CONFIGURATION.md) for every option, and [Terminal Backends](docs/TERMINAL_BACKENDS.md) for tmux persistence and experimental backends.

## Keyboard Shortcuts

| Shortcut | Action |
|----------|--------|
| `Enter` | Run command |
| `Alt+Enter` | Send input to a running program without adding a block |
| `Ctrl+C` | Interrupt running command |
| `Ctrl+D` | Send EOF (exit a nested shell/session when input is empty) |
| `Ctrl+L` | Clear command history |
| `Ctrl+R` | History search (fuzzy with fzf) |
| `Tab` (2x) | Completion popup |
| `Tab` / `Right` | Accept ghost completion |
| `Up` / `Down` | Navigate command history |
| `Page Up` / `Page Down` | Scroll history |
| `Ctrl+Home` / `Ctrl+End` | Scroll to top/bottom |
| `Ctrl+Shift+D` | Split pane right |
| `Ctrl+Shift+E` | Split pane down |
| `Ctrl+Shift+W` | Close pane |
| `Ctrl+Shift+Arrows` | Navigate panes |
| `Double-Escape` | Exit TUI overlay |
| Right-click block | Copy selection/command/output or rerun command |

## Documentation

| Guide | Description |
|-------|-------------|
| [Documentation Site](https://djdanielsson.github.io/mosaicterm/) | Hosted documentation |
| [Quick Start](docs/QUICKSTART.md) | Install and get running in minutes |
| [Configuration](docs/CONFIGURATION.md) | Every config option with defaults |
| [Custom Prompts](docs/CUSTOM_PROMPT.md) | Prompt styles, segments, and variables |
| [Theming](docs/THEMING.md) | Colors, built-in themes, custom themes |
| [Terminal Backends](docs/TERMINAL_BACKENDS.md) | tmux persistence, libghostty-vt, and Rex prototype notes |
| [Architecture](docs/ARCHITECTURE.md) | How MosaicTerm works internally |
| [Roadmap](docs/ROADMAP.md) | Release history and planned features |

## Linux Notes

- Uses XDG Base Directory for config (`~/.config/mosaicterm/config.toml`)
- Works with X11 and Wayland. If you hit buffer size errors on Wayland with fractional scaling, run with `WINIT_UNIX_BACKEND=x11 mosaicterm` or `MOSAICTERM_FORCE_X11=1`
- Build dependencies: `sudo apt-get install build-essential libssl-dev pkg-config libx11-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libgtk-3-dev`

## Development

```bash
cargo build              # Debug build
cargo test               # Run tests
cargo clippy             # Lint
cargo fmt                # Format
cargo run --release      # Release build + run
```

Documentation is built with MkDocs Material:

```bash
python3 -m venv .venv
. .venv/bin/activate
pip install -r requirements-docs.txt
mkdocs serve
```

## Contributing

1. Fork and clone
2. `cargo test` to verify
3. Create a feature branch
4. Make changes with tests
5. Submit a pull request

## License

MIT -- see [LICENSE](LICENSE).

## Acknowledgments

Inspired by [Warp](https://warp.dev). Built with [egui](https://github.com/emilk/egui), [portable-pty](https://github.com/wez/wezterm/tree/main/crates/portable-pty), and [vte](https://github.com/alacritty/vte).
