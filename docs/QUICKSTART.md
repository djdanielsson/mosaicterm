# Quick Start Guide

Get MosaicTerm running in minutes.

---

## Install

### Pre-built Release (Recommended)

Download the latest release for your platform from the [Releases](https://github.com/djdanielsson/mosaicterm/releases) page.

**macOS:**

```bash
tar xzf MosaicTerm-macos-*.app.tar.gz
xattr -d com.apple.quarantine MosaicTerm.app
mv MosaicTerm.app /Applications/
```

**Linux:**

```bash
tar xzf mosaicterm-linux-*.tar.gz
sudo mv mosaicterm /usr/local/bin/
mosaicterm
```

**Windows:**

```powershell
Expand-Archive mosaicterm-windows-*.zip
# Run mosaicterm.exe directly or add to PATH
```

### Build from Source

Requires Rust 1.99 or newer. Rune loads Linux desktop libraries at runtime, so a headless build does not need X11 or Wayland headers.

```bash
git clone https://github.com/djdanielsson/mosaicterm.git
cd mosaicterm
cargo run --release
```

## First Launch

![MosaicTerm main window](assets/screenshots/main.png)

MosaicTerm starts your default shell automatically. The interface has two areas:

- **Top**: Scrollable command history -- each command and its output is a separate "block"
- **Bottom**: Pinned prompt block that's always visible

Type a command and press Enter. Output appears in a new block above. Right-click any block to copy its command, output, selected text, or to rerun it.

## Optional Tools

These are detected automatically if installed -- no configuration needed:

| Tool | What it enables |
|------|----------------|
| **fzf** | Fuzzy matching for tab completion and Ctrl+R history search |
| **zoxide** | Smart `z` / `zi` directory jumping |
| **tmux** | Opt-in session persistence across restarts (`[session] persistence = true`) |

## Remote and Container Shells

Commands that open an interactive shell in another environment are treated as a nested session:

- `ssh user@host`
- `podman exec -it <container> bash`
- `docker exec -it <container> sh`
- `kubectl exec -it <pod> -- bash`
- `su`, `sudo -i`, `sudo -s`

The prompt switches to the nested shell's prompt (including multi-line prompt context such as `user@host:path`), commands run in that shell, and `Ctrl+D` exits back to the local prompt.

## Basic Configuration

Create `~/.config/mosaicterm/config.toml`:

```toml
[ui]
font_family = "JetBrains Mono"
font_size = 12
theme_name = "default-dark"  # default-dark | default-light | high-contrast

[terminal]
shell_path = "/bin/bash"
prompt_format = "$USER@$HOSTNAME:$PWD$ "

[prompt]
style = "minimal"  # classic | minimal | powerline | starship | ohmyzsh | custom

[session]
# Opt-in tmux-backed persistence (requires tmux)
persistence = false
auto_restore = false
```

See the [Configuration Reference](CONFIGURATION.md) for all options and [Terminal Backends](TERMINAL_BACKENDS.md) for persistence details.

## Key Shortcuts

| Shortcut | Action |
|----------|--------|
| `Enter` | Run command |
| `Alt+Enter` | Send input to a running program without adding a block |
| `Ctrl+C` | Interrupt current command |
| `Ctrl+D` | Send EOF / exit nested session when input is empty |
| `Ctrl+L` | Clear command history |
| `Ctrl+R` | Fuzzy history search (uses fzf if installed) |
| `Tab` (2x) | Open completion popup |
| `Tab` / `Right` | Accept ghost completion |
| `Up` / `Down` | Navigate command history |
| `Page Up` / `Page Down` | Scroll history |
| `Ctrl+Home` / `Ctrl+End` | Scroll to top/bottom |
| `Ctrl+Shift+D` | Split pane right |
| `Ctrl+Shift+E` | Split pane down |
| `Ctrl+Shift+W` | Close pane |
| `Ctrl+Shift+Arrows` | Navigate panes |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Focus the next or previous pane |
| `Double-Escape` | Exit TUI overlay (vim, top, etc.) |

## TUI Apps

Run `vim`, `htop`, `top`, `nano`, and other interactive terminal apps -- they open in a fullscreen overlay. Use the app's normal exit command or double-press Escape. Set `MOSAICTERM_GHOSTTY_VT` to an absolute libghostty-vt 1.x library path to use the experimental Ghostty VT engine for the overlay; see [Terminal Backends](TERMINAL_BACKENDS.md).

## Environment Detection

MosaicTerm auto-detects active development contexts (Python venv, nvm, Docker, Kubernetes, Rust, Go, Java, Ruby, AWS, Terraform, and more) and shows them in your prompt. Project-specific contexts only appear inside relevant project directories.

## Next Steps

- [Documentation Site](https://djdanielsson.github.io/mosaicterm/) -- hosted documentation
- [Custom Prompt Guide](CUSTOM_PROMPT.md) -- configure prompt styles and segments
- [Theming Guide](THEMING.md) -- customize colors and create themes
- [Configuration Reference](CONFIGURATION.md) -- every config option explained
- [Terminal Backends](TERMINAL_BACKENDS.md) -- persistence and experimental backends
- [Architecture](ARCHITECTURE.md) -- how MosaicTerm works internally
