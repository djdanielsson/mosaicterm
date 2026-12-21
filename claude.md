# MosaicTerm — AI Agent Reference

## Project Overview

MosaicTerm is a Rust GUI terminal emulator inspired by Warp. Commands and their outputs are grouped into discrete, scrollable "blocks" with a permanently pinned input prompt at the bottom. It runs zsh (with Oh My Zsh, plugins, themes, completions, fzf, etc.) inside a PTY and renders the UI with egui/eframe.

- **Language**: Rust (stable, 1.95+)
- **Version**: 0.5.1
- **License**: MIT
- **Platforms**: macOS (primary), Linux, Windows

## Constitution (Non-Negotiable Principles)

1. **TDD Methodology** — Tests written FIRST, Red-Green-Refactor cycle, minimum 80% coverage.
2. **Integration-First** — Don't reinvent the wheel. Integrate with zsh, fzf, bat, rg, fd, eza, jq, Oh My Zsh. PTY must be transparent to the underlying shell.
3. **Block-Based UI** — Commands and outputs grouped into discrete, scrollable blocks. Pinned input prompt at bottom. Native feel with proper fonts, ANSI colors, and escape codes.
4. **Cross-Platform Foundation** — Abstract PTY handling into platform modules. macOS is the MVP target.
5. **Latest Versions Policy** — Use latest stable crate versions. Immediate security updates. Full test suite must pass after updates.

## Architecture

```
src/
├── app/              # Application logic, UI rendering, input handling
│   ├── mod.rs        # Core app struct, update loop, rendering, native menu bar,
│   │                 # system font loading, notifications, icon discovery
│   ├── input.rs      # Keyboard shortcuts, pane management
│   ├── prompt.rs     # Prompt building (segments with colors), bounded layout
│   ├── context.rs    # Git status + environment context detection
│   ├── commands.rs   # Command classification (cd, ssh, tui, nested shells, etc.)
│   ├── pane_tree.rs  # Split pane tree data structure + saved layout
│   ├── persistent.rs # Sessions dialog, layout restore, attach/end workflows
│   ├── ssh.rs        # SSH/nested session handling and remote prompt parsing
│   └── async_ops.rs  # Async operation helpers
├── config/
│   ├── mod.rs        # Runtime Config struct, loading, merging, themes
│   ├── prompt.rs     # PromptFormatter, segment rendering, style dispatch
│   ├── theme.rs      # ThemeManager, built-in themes, color presets
│   ├── shell.rs      # Shell detection and configuration
│   ├── loader.rs     # Config file discovery and loading
│   └── watcher.rs    # Config file watching for hot-reload
├── session/
│   ├── mod.rs        # Session module entry
│   ├── persistent.rs # tmux session persistence/control-mode attach
│   └── tmux_backend.rs  # TmuxSessionManager (CLI interaction)
├── pty/
│   ├── mod.rs        # PTY module, PtyHandle
│   ├── manager.rs    # PtyManager (async read/write, lifecycle)
│   ├── process.rs    # PTY process spawning
│   ├── streams.rs    # PtyStreams, async I/O abstraction
│   ├── events.rs     # PTY event types
│   ├── operations.rs # PTY operations
│   ├── process_tree.rs # Process tree management
│   └── signals.rs    # Signal handling
├── terminal/
│   ├── mod.rs        # Terminal struct (state, working dir, PTY handle)
│   ├── ansi_parser.rs # ANSI escape code parser
│   ├── osc.rs        # OSC 7/133/7501 event parser
│   ├── program_status.rs # OSC 7501 program activity records
│   ├── input.rs      # Terminal input handling
│   ├── output.rs     # Terminal output processing
│   ├── prompt.rs     # Terminal prompt detection
│   └── state.rs      # Terminal state management
├── ui/
│   ├── mod.rs        # LayoutManager, breakpoints
│   ├── colors.rs     # UiColors (egui color provider from theme)
│   ├── text.rs       # AnsiTextRenderer
│   ├── input.rs      # InputPrompt, InputConfig
│   ├── blocks.rs     # CommandBlocks component
│   ├── completion_popup.rs # Tab completion popup
│   ├── scroll.rs     # Scrollable history
│   ├── metrics.rs    # Performance metrics (render_with_ctx)
│   ├── ssh_prompt_overlay.rs
│   ├── tui_overlay.rs   # Fullscreen TUI overlay (grace period, alt screen tracking)
│   ├── ghostty_overlay.rs # Optional libghostty-vt engine binding
│   └── viewport.rs   # Viewport management
├── models/
│   ├── mod.rs
│   ├── config.rs     # Serde config structs (PromptStyle, PromptConfig, etc.)
│   ├── command_block.rs  # CommandBlock, ExecutionStatus
│   ├── output_line.rs    # OutputLine struct
│   ├── pty_process.rs    # PTY process model
│   ├── shell_type.rs     # Shell type enum
│   └── terminal_session.rs # TerminalSession model
├── ansi.rs           # ANSI escape code types
├── commands.rs       # Command parsing utilities
├── completion.rs     # CompletionProvider (fzf integration)
├── context.rs        # ContextDetector (env detection: venv, nvm, rust, etc.)
├── lib.rs            # Public API, module declarations, init functions
├── main.rs           # Entry point
├── error.rs          # Error types
├── state_manager.rs  # Global state (sessions, history, contexts)
├── execution/        # DirectExecutor
│   └── mod.rs
├── history.rs        # Persistent command history
├── security_audit.rs # Security event logging
└── platform/         # Platform-specific utilities
    ├── mod.rs
    ├── traits.rs     # Cross-platform trait definitions
    ├── unix/         # Unix/macOS implementations
    └── windows/      # Windows implementations
```

## Core Dependencies

| Crate | Purpose |
|-------|---------|
| `eframe` 0.38 | GUI framework (re-exports `egui`, glow + clipboard) |
| `portable-pty` 0.9 | Cross-platform PTY |
| `vte` 0.15 | Terminal escape code parsing |
| `tokio` 1.51 | Async runtime |
| `serde` + `toml` | Configuration (TOML/JSON) |
| `git2` 0.21 | Git status detection |
| `libloading` 0.8 | Optional libghostty-vt loading |
| `chrono` | Timestamps |
| `tracing` | Structured logging |
| `notify` | File watching |
| `cocoa` 0.27 | macOS native menu bar (macOS only) |
| `objc` 0.2 | Objective-C FFI for macOS APIs (macOS only) |

## Key Concepts

### Command Blocks
Each command execution creates a `CommandBlock` containing the command text, output lines (with ANSI codes), timestamp, status (`Pending` → `Running` → `Completed`/`Failed`), and working directory.

### PTY Management
`PtyManager` (async, `Arc`-wrapped) manages PTY processes. Each terminal gets a `PtyHandle`. Reader/writer threads communicate via `tokio::mpsc` channels. Output is polled in the UI update loop.

### Prompt System
Six configurable styles: Classic, Minimal, Powerline, Starship, OhMyZsh, Custom. Entry point: `build_prompt_segments()` in `src/app/prompt.rs` returns `Vec<PromptSegment>` with per-segment fg/bg/bold colors. Style dispatch happens in `PromptFormatter::render_segments()` in `src/config/prompt.rs`. Template variables: `$USER`, `$HOSTNAME`, `$PWD`, `$GIT_BRANCH`, `$GIT_STATUS`, `$VENV`, `$NODE_VERSION`, `$RUBY_VERSION`, `$DOCKER`, `$KUBE`.

### Environment Context Detection
`ContextDetector` identifies active environments from env vars and project marker files. Detected contexts: Python venv/conda, Node.js nvm, Ruby rbenv/rvm, Go, Rust, Java, Docker, Kubernetes, AWS, Terraform, mise/asdf. Rust/Go/Java are project-aware (only shown when `Cargo.toml`/`go.mod`/`pom.xml` exist in the directory tree).

### TUI Overlay
Interactive terminal apps (vim, top, htop, etc.) run in a fullscreen overlay using a `ScreenBuffer` with VTE parser. Supports alternate screen buffer detection, Ctrl key combinations, and double-Escape to close. An 800ms grace period (`in_grace_period()`) after activation prevents shell startup noise from triggering false exits. The overlay tracks `saw_alt_screen_enter` so exit sequences are only processed if an enter sequence was observed first.

### Tool Integrations
- **fzf**: If installed, used as backend for tab completion and Ctrl+R history search via `fzf --filter`.
- **zoxide**: If installed, `z`/`zi` commands are intercepted and resolved. `zoxide add` is called silently after `cd`.
- **tmux**: Optional session persistence via `TmuxSessionManager` CLI wrapper.

### Ghost Completion
Inline dimmed suggestion appears after cursor as you type. Press Tab or Right arrow (at end of input) to accept.

### Native macOS Menu Bar
On macOS, `setup_native_menu_bar()` uses `cocoa`/`objc` to add items to the native app menu: "About MosaicTerm" and a "Dev" menu with "Performance Metrics" and "Startup Log". Menu actions set `AtomicBool` flags (`NATIVE_MENU_ABOUT`, `NATIVE_MENU_DEV`, `NATIVE_MENU_PERF`) which are polled in the egui `update()` loop. On non-macOS platforms, keyboard shortcuts provide fallbacks (Ctrl+Shift+A, Ctrl+Shift+D).

### System Notifications
`send_system_notification` spawns a background thread calling `send_system_notification_sync`. On macOS: tries `terminal-notifier` with the app icon first, falls back to `osascript`. On Linux: `notify-send`. `find_app_icon_path` resolves `icon.png` relative to the executable (up to 3 parent directories). Notifications are sent for: font-not-found warnings at startup, and long-running commands (≥10s) completing while the window is unfocused.

### Font Loading
`find_system_font` searches OS font directories (macOS: `~/Library/Fonts`, `/Library/Fonts`, `/System/Library/Fonts`; Linux: `~/.local/share/fonts`, `/usr/share/fonts`; Windows: `%WINDIR%\Fonts`). Falls back to `fc-list` on Linux. Walks directories recursively (depth limit 10). Default font family: **JetBrains Mono**.

### Split Panes
`PaneTree` with `PaneNode` (Leaf/Branch) for native multi-pane support. Shortcuts: Ctrl+Shift+D (split right), Ctrl+Shift+E (split down), Ctrl+Shift+W (close), Ctrl+Shift+Arrows (navigate).

## Configuration

Config file: `~/.config/mosaicterm/config.toml` (or `$XDG_CONFIG_HOME/mosaicterm/config.toml`)

```toml
[ui]
font_family = "JetBrains Mono"
font_size = 12
theme_name = "default-dark"  # default-dark | default-light | high-contrast

[terminal]
shell_type = "Zsh"         # Bash | Zsh | Fish | PowerShell | Cmd
shell_path = "/bin/zsh"
prompt_format = "$USER@$HOSTNAME:$PWD$ "

[pty]
buffer_size = 262144       # 256KB

[prompt]
style = "minimal"          # classic | minimal | powerline | starship | ohmyzsh | custom
show_git = true
show_env = true

[session]
persistence = false
auto_restore = false
```

Env vars: `MOSAICTERM_CONFIG` (config path override), `MOSAICTERM_DEBUG`, `RUST_LOG` (log level), `MOSAICTERM_FORCE_X11`, `MOSAICTERM_GHOSTTY_VT`.

See `docs/CONFIGURATION.md` for the complete reference with all options.

## Build & Test

```bash
cargo build                    # Dev build
cargo run --release            # Release build + run
cargo test                     # All tests
cargo clippy --all-targets     # Lint
cargo fmt --check              # Format check
cargo bench                    # Benchmarks
```

## Testing Structure

```
tests/
├── integration/     # Full workflow tests
├── contract/        # Interface contract tests
├── unit/            # Component unit tests
├── security/        # Security-specific tests
├── proptest/        # Property-based tests
└── test_utils/      # Mock PTY, terminal, fixtures
```

## Threading Model

- **Main thread**: egui rendering loop (~60 FPS), input handling, state updates, polls AtomicBool flags from native menu
- **PTY reader thread**: Reads PTY output via tokio channel, sends to main thread
- **PTY writer thread**: Receives input from main thread, writes to PTY stdin
- **Notification threads**: Background threads for system notifications (spawned per notification, non-blocking)
- **Background tasks**: Environment queries, zoxide add, tmux operations

## Data Flow

1. User types in pinned input → Enter pressed
2. Command sent to PTY via `PtyManager::send_input`
3. PTY reader thread captures output chunks
4. Main thread polls output, creates `CommandBlock`
5. Block rendered in scrollable history area
6. Prompt updated with new working directory and context

## Performance Targets

- Frame time: <16ms (60 FPS)
- Command latency: <100ms input to display
- Memory: <200MB typical usage
- Startup: <2s to first prompt

## Key Design Decisions

- **egui immediate mode** — No retained state for UI widgets; re-render every frame
- **Block-on for async** — Uses `futures::executor::block_on` in the UI thread for PTY operations (acceptable because reads are non-blocking `try_read`)
- **Two Config structs** — `src/models/config.rs` (serde serialization) and `src/config/mod.rs` (runtime with theme application). Both must stay in sync.
- **System font loading** — `find_system_font` recursively searches OS font directories and tries `fc-list` on Linux. Default font: **JetBrains Mono**. Falls back to egui's built-in monospace if not found. For Powerline/Nerd Font glyphs, users should install and configure a Nerd Font.
- **Native macOS menu** — `setup_native_menu_bar()` uses `cocoa`/`objc` FFI. Action handlers set `AtomicBool` flags polled by the main thread in `update()`. This avoids cross-thread UI mutation.
- **Icon resolution** — `find_icon_path` (main.rs) and `find_app_icon_path` (app/mod.rs) search relative to the executable (up to 3 parent dirs) plus standard paths.
- **Platform abstraction** — PTY code uses `portable-pty` for cross-platform support; platform-specific code isolated in `src/platform/`

## Common Patterns

### Adding a new prompt style
1. Add variant to `PromptStyle` enum in `src/models/config.rs`
2. Add `render_<style>()` method in `src/config/prompt.rs`
3. Add dispatch in `render_segments()` match
4. Update README and CUSTOM_PROMPT.md

### Adding environment detection
1. Add variant to `ContextType` in `src/context.rs`
2. Add detection logic in `ContextDetector::detect_contexts_with_dir`
3. Add env var to query in `src/app/mod.rs` `handle_post_command_tasks`
4. Add parsing in `parse_env_and_detect_contexts`

### Adding a keyboard shortcut
1. Add handler in `src/app/input.rs`
2. Wire to app state in `MosaicTermApp`
3. Update README keyboard shortcuts table

## Two Config Systems

MosaicTerm has two separate `Config` structs that serve different purposes:

1. **`src/models/config.rs`** — Serde model for the user-facing config file. Contains `Config` with `UiConfig`, `TerminalConfig`, `PromptConfig`, `SessionConfig`, `KeyBindingsConfig`, and full `Theme` struct with `AnsiColors`, `BlockColors`, `InputColors`, `StatusBarColors`. Colors support hex strings (`"#RRGGBB"`) or `{r, g, b, a}` structs.

2. **`src/config/mod.rs`** — Runtime config loaded by the app. Contains its own `Config` with `UiConfig` (has `theme_name` for preset selection AND nested `models::Theme` for overrides), `TerminalConfig`, `PtyConfig`, `KeyBindings`, `TuiAppConfig`, plus `PromptConfig`/`SessionConfig` imported from models. `RuntimeConfig` wraps this with `ThemeManager` and `ShellManager`.

When adding config options, both may need updating. The runtime config (`config/mod.rs`) is what the app actually uses.

## Theme System

Three built-in themes in `ThemeManager` (`src/config/theme.rs`): `default-dark`, `default-light`, `high-contrast`. Five ANSI color scheme presets: `monokai`, `solarized_dark`, `solarized_light`, `dracula`, `nord`. Themes have: `ColorPalette` (background, text, accent, status, ANSI), `Typography` (fonts, sizes, line height), `UiStyles` (border radius, padding, spacing, shadow). Themes can be exported/imported as JSON.

## File References

| Document | Path |
|----------|------|
| Architecture | `docs/ARCHITECTURE.md` |
| Custom Prompts | `docs/CUSTOM_PROMPT.md` |
| Theming Guide | `docs/THEMING.md` |
| Configuration Reference | `docs/CONFIGURATION.md` |
| Roadmap | `docs/ROADMAP.md` |
| Quick Start | `docs/QUICKSTART.md` |
