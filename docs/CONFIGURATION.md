# Configuration Reference

Complete reference for all MosaicTerm configuration options.

---

## Config File Location

MosaicTerm searches for configuration files in this order:

1. `--config <PATH>` command-line option
2. `$MOSAICTERM_CONFIG` environment variable
3. Platform config directory, typically:
   - Linux: `$XDG_CONFIG_HOME/mosaicterm/config.toml` (or `~/.config/mosaicterm/config.toml`)
   - macOS: `~/Library/Application Support/mosaicterm/config.toml`
   - Windows: `%APPDATA%\mosaicterm\config.toml`
4. `~/.mosaicterm/config.toml`
5. `~/.config/mosaicterm/config.toml`

Both `.toml` and `.json` files are supported. The current working directory is intentionally not searched, to prevent untrusted project directories from injecting configuration.

## Command-Line Options

| Option | Description |
|--------|-------------|
| `-c, --config <PATH>` | Load configuration from a specific file |
| `-d, --debug` | Enable debug logging |
| `-w, --width <WIDTH>` | Initial window width |
| `-H, --height <HEIGHT>` | Initial window height |
| `-t, --theme <THEME>` | Override theme (`default-dark`, `default-light`, `high-contrast`) |
| `-h, --help` | Show help |
| `-v, --version` | Show version |

## Environment Variables

| Variable | Description |
|----------|-------------|
| `MOSAICTERM_CONFIG` | Override config file path |
| `MOSAICTERM_DEBUG` | Enable debug mode (`1` or `true`) |
| `RUST_LOG` | Logging filter, e.g. `error`, `warn`, `info`, `debug`, `trace` |
| `RUNE_UNIX_BACKEND=x11` | Select Rune's X11 backend on Linux |
| `MOSAICTERM_GHOSTTY_VT` | Absolute path to a libghostty-vt 1.x shared library for the TUI overlay |

---

## Live Reload

MosaicTerm watches the configuration file it loaded at startup, including saves that replace the file. Theme, font and prompt changes apply to the running UI. New shells use the updated shell settings. A malformed edit leaves the last valid configuration active. A command-line theme override applies to reloads too.

## Full Example Config

Below is a config file showing the available options with their defaults.

```toml
# ─── UI Settings ─────────────────────────────────────────────

[ui]
# Font family for terminal text. MosaicTerm searches OS font directories
# and registers the font with Rune. If missing, Rune uses the bundled IBM Plex Mono font.
font_family = "JetBrains Mono"

# Font size in points
font_size = 12

# Maximum lines kept in scrollback history
scrollback_lines = 100000

# Built-in theme palette. Override specific entries under [ui.theme].
theme_name = "default-dark"

# Optional ANSI palette. Values: monokai, solarized_dark, solarized_light, dracula, nord.
# ansi_preset = "nord"

# Enable smooth scrolling
smooth_scrolling = true

# Animation duration in milliseconds
animation_duration_ms = 200

# Show line numbers in output
show_line_numbers = false

# Wrap long lines
word_wrap = true

# Custom theme color overrides (see THEMING.md for all options)
# [ui.theme]
# background = "#1A1A25"
# foreground = "#E5E5E5"
# accent = "#6496FF"

# ─── Terminal Settings ───────────────────────────────────────

[terminal]
# Shell type: "Bash" | "Zsh" | "Fish" | "Ksh" | "Csh" | "Tcsh" | "Dash"
#             | "PowerShell" | "Cmd" | "Other"
# "Other" auto-detects the platform default shell.
shell_type = "Other"

# Optional shell executable override (empty = auto-detect from $SHELL)
shell_path = ""

# Extra arguments passed to the shell on startup
shell_args = []

# Starting working directory (defaults to $HOME / current directory)
# working_directory = "/path/to/dir"

# Terminal dimensions (columns, rows)
dimensions = [120, 30]

# Enable mouse support
mouse_support = true

# Scrollback buffer size (in lines)
scrollback_buffer = 1000000

# Bell style: "None" | "Sound" | "Visual"
bell_style = "Sound"

# Prompt format string for Classic/Minimal styles.
# Variables: $USER, $HOSTNAME, $PWD, $HOME, $SHELL
prompt_format = "$USER@$HOSTNAME:$PWD$ "

# ─── Command Timeout ────────────────────────────────────────

[terminal.timeout]
# Timeout for regular commands in seconds (0 = disabled)
regular_command_timeout_secs = 0

# Timeout for interactive commands in seconds (0 = disabled)
interactive_command_timeout_secs = 0

# Kill commands that exceed timeout (false = just mark failed)
kill_on_timeout = false

# Grace period in seconds before force-kill (only if kill_on_timeout = true)
kill_grace_period_secs = 5

# ─── PTY Settings ────────────────────────────────────────────

[pty]
# Additional environment variables for the PTY process
# [pty.environment]
# MY_VAR = "my_value"

# Inherit environment variables from parent process
inherit_env = true

# PTY I/O buffer size in bytes
buffer_size = 262144  # 256KB

# Enable raw mode for PTY
raw_mode = true

# Timeout for PTY operations in milliseconds
timeout_ms = 10

# ─── Prompt Settings ────────────────────────────────────────

[prompt]
# Prompt style: "classic" | "minimal" | "powerline" | "starship" | "ohmyzsh" | "custom"
style = "minimal"

# Legacy/reserved field. Classic and Minimal styles use [terminal].prompt_format.
format = "$PWD > "

# Accepted for compatibility; git/environment contexts are shown when available
show_git = true
show_env = true

# Custom prompt segments (only used when style = "custom")
# See CUSTOM_PROMPT.md for details.
#
# [[prompt.segments]]
# content = "$USER@$HOSTNAME"
# fg = "#00D2D2"
# bold = true
#
# [[prompt.segments]]
# content = "$PWD"
# fg = "#50B4FF"
# bold = true
#
# [[prompt.segments]]
# content = "($GIT_BRANCH)"
# fg = "#C8C8FF"
# condition = "git"
#
# [[prompt.segments]]
# content = "> "
# fg = "#64DC64"
# bold = true

# ─── Session Persistence ────────────────────────────────────

[session]
# Enable tmux-backed session persistence (requires tmux installed)
persistence = false

# Automatically restore the previous split layout on startup
auto_restore = false

# Optional SSH destination or OpenSSH configuration alias for persistent shells
# ssh_host = "build-host"

# ─── Key Bindings ────────────────────────────────────────────
# new_tab, close_tab, next_tab and prev_tab act on panes.

[key_bindings.bindings.interrupt]
key = "Ctrl+C"
enabled = true

[key_bindings.bindings.copy]
key = "Ctrl+Shift+C"
enabled = true

[key_bindings.bindings.paste]
key = "Ctrl+V"
enabled = true

[key_bindings.bindings.new_tab]
key = "Ctrl+T"
enabled = true

[key_bindings.bindings.close_tab]
key = "Ctrl+W"
enabled = true

[key_bindings.bindings.next_tab]
key = "Ctrl+Tab"
enabled = true

[key_bindings.bindings.prev_tab]
key = "Ctrl+Shift+Tab"
enabled = true

[key_bindings.bindings.clear]
key = "Ctrl+L"
enabled = true

[key_bindings.bindings.quit]
key = "Ctrl+Q"
enabled = true

# ─── TUI App Detection ──────────────────────────────────────

[tui_apps]
# Commands that open in fullscreen TUI overlay.
# Defaults include: vim, nvim, vi, nano, emacs, helix, micro,
# top, htop, btop, gotop, ytop, atop, less, more, man, tmux,
# screen, ranger, nnn, mc, vifm, ncdu, cmus, weechat, irssi,
# mutt, ncmpcpp.
#
# Add your own TUI apps (these are MERGED with defaults, not replacing):
# fullscreen_commands = ["my-tui-app", "another-app"]

# ─── Theme Color Overrides ──────────────────────────────────
# See THEMING.md for complete color customization.
#
# [ui.theme.ansi]
# black = "#000000"
# red = "#CD3131"
# ...
#
# [ui.theme.blocks]
# background = "#191923B4"
# border = "#2D2D41"
# ...
#
# [ui.theme.input]
# background = "#191923"
# text = "#FFFFFF"
# ...
#
# [ui.theme.status_bar]
# background = "#23232D"
# text = "#C8C8C8"
# ...
```

## Prompt Template Variables

Available in `terminal.prompt_format` and custom segment `content` fields:

| Variable | Description | Example |
|----------|-------------|---------|
| `$USER` | Current username | `ddaniels` |
| `$HOSTNAME` | System hostname | `macbook-pro` |
| `$PWD` | Current directory (with `~` for home) | `~/workspace` |
| `$HOME` | Home directory path | `/Users/ddaniels` |
| `$SHELL` | Current shell path | `/bin/zsh` |
| `$GIT_BRANCH` | Git branch name | `main` |
| `$GIT_STATUS` | Git status summary | `main +2 !3 ?1` |
| `$VENV` | Python venv/conda name | `myproject` |
| `$NODE_VERSION` | Node.js version (nvm) | `18.20.0` |
| `$RUBY_VERSION` | Ruby version (rbenv/rvm) | `3.2.0` |
| `$DOCKER` | Docker context | `default` |
| `$KUBE` | Kubernetes context | `production` |

Use `$$` to escape the basic variables (e.g., `$$USER` renders as literal `$USER`).

## Custom Segment Conditions

When using `style = "custom"`, segments support a `condition` field:

| Condition | Shown when |
|-----------|------------|
| `"git"` | Inside a git repository |
| `"venv"` | Python venv is active |
| `"conda"` | Conda env is active |
| `"node"` | nvm Node.js is active |
| `"docker"` | Docker context is set |

## Related Documentation

- [Theming Guide](THEMING.md) -- detailed color customization
- [Custom Prompt Guide](CUSTOM_PROMPT.md) -- prompt styles and segments
- [Terminal Backends](TERMINAL_BACKENDS.md) -- persistence and optional backends
- [Quick Start](QUICKSTART.md) -- getting started
