# MosaicTerm

![MosaicTerm](assets/screenshots/main.png)

A modern terminal emulator that groups commands and their outputs into discrete, scrollable blocks. Built in Rust with [egui](https://github.com/emilk/egui).

## Highlights

- **Block-based history** -- Every command and its output is its own block with status, right-click actions, and selectable output.
- **Pinned prompt block** -- The input prompt stays visible at the bottom with ghost completion, history search, and selection highlighting.
- **Shell integration** -- OSC 133/7 hooks for Bash and Zsh report exit status, command boundaries, and working directories.
- **Remote and container shells** -- `ssh`, `podman`/`docker`/`kubectl exec` and `run`, `su`, and `sudo -i` sessions switch the prompt to the nested shell. `Ctrl+D` returns to the local prompt.
- **Session persistence** -- Opt-in tmux-backed local and SSH sessions restore split layouts, working directories, and recent output.
- **TUI overlay** -- Run vim, top, htop, nano, and other fullscreen apps in an overlay, optionally using libghostty-vt.
- **Configurable prompts and themes** -- Six prompt styles, environment context detection, and theme color overrides.

## Quick Start

Download the latest release from [Releases](https://github.com/djdanielsson/mosaicterm/releases), or build from source:

```bash
git clone https://github.com/djdanielsson/mosaicterm.git
cd mosaicterm
cargo run --release
```

Requires Rust 1.95+.

## Documentation

- [Quick Start](QUICKSTART.md) -- install and run MosaicTerm
- [Configuration Reference](CONFIGURATION.md) -- every config option and default
- [Custom Prompts](CUSTOM_PROMPT.md) -- prompt styles, variables, and custom segments
- [Theming](THEMING.md) -- colors, built-in themes, and custom themes
- [Terminal Backends](TERMINAL_BACKENDS.md) -- tmux persistence, libghostty-vt, and Rex prototype notes
- [Architecture](ARCHITECTURE.md) -- how MosaicTerm works internally
- [Roadmap](ROADMAP.md) -- release history and planned features

## Screenshots

### Block history and pinned prompt

![Main terminal view with command blocks and pinned prompt](assets/screenshots/main.png)

### Block context menu

![Right-click context menu on a command block](assets/screenshots/context-menu.png)

### History search

![Ctrl+R history search popup](assets/screenshots/history-search.png)

### Fullscreen TUI overlay

![Top running in the fullscreen TUI overlay](assets/screenshots/tui-overlay.png)

## Source

[github.com/djdanielsson/mosaicterm](https://github.com/djdanielsson/mosaicterm)

This site is rebuilt from the `docs/` directory by GitHub Actions on each release.
