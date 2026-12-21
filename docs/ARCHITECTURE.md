# MosaicTerm Architecture

**Version:** 0.5.1
**Last Updated:** December 21, 2026

---

## Overview

MosaicTerm is a Rust-based GUI terminal emulator that groups commands and their outputs into discrete, scrollable "blocks" with a permanently pinned input block. It runs your shell inside a PTY and renders the UI with egui/eframe. Bash and Zsh sessions receive private shell integration hooks that report command boundaries, exit status, and working directory changes through OSC escape sequences. Optional tmux persistence keeps local and SSH shells alive across app restarts, and an optional libghostty-vt engine can back the fullscreen TUI overlay.

### Key Technologies

| Crate | Purpose |
|-------|---------|
| `eframe` 0.38 / `egui` | GUI framework (immediate mode; glow + clipboard features) |
| `portable-pty` 0.9 | Cross-platform pseudoterminal |
| `vte` 0.15 | ANSI escape sequence parsing |
| `tokio` 1.51 | Async runtime and channels |
| `serde` + `toml` / `serde_json` | Configuration and session layout serialization |
| `git2` 0.21 | Git status detection |
| `libloading` 0.8 | Runtime loading of optional libghostty-vt |
| `base64` / `percent-encoding` | OSC 7501 text and OSC 7 path decoding |
| `cocoa` 0.27 / `objc` 0.2 | macOS native menu bar (macOS only) |
| `tracing` | Structured logging |

### Design Goals

1. **Simplicity** -- Clean, understandable codebase
2. **Performance** -- <16ms frames, <100ms command latency, <200MB memory
3. **Reliability** -- Graceful error handling, no panics in production
4. **Extensibility** -- Modular design for future enhancements

---

## Module Structure

```
src/
├── main.rs              # Entry point, CLI args, icon loading, config override
├── lib.rs               # Library exports and module declarations
├── error.rs             # Error types and Result aliases
├── state_manager.rs     # Sessions, command history, contexts, statistics
│
├── app/                 # Main application
│   ├── mod.rs           # Core app struct, update loop, rendering, menus,
│   │                    # notifications, font loading, PTY polling
│   ├── input.rs         # Keyboard shortcuts, pane management, EOF/Ctrl+C
│   ├── prompt.rs        # Prompt building (Vec<PromptSegment>), remote labels
│   ├── context.rs       # Git status + environment context detection
│   ├── commands.rs      # Command classification (TUI, nested shell, etc.)
│   ├── pane_tree.rs     # Split pane tree + saved layout serialization
│   ├── persistent.rs    # Sessions dialog, restore/attach/end workflows
│   ├── ssh.rs           # SSH/nested-session detection and prompt parsing
│   └── async_ops.rs     # Background shell start/attach/session operations
│
├── config/              # Configuration management
│   ├── mod.rs           # RuntimeConfig, runtime Config struct, merging
│   ├── prompt.rs        # PromptFormatter, 6 render styles, variable substitution
│   ├── theme.rs         # ThemeManager, 3 built-in themes, 5 ANSI presets
│   ├── shell.rs         # Shell detection and configuration
│   ├── loader.rs        # Config file discovery, validation, save/load
│   └── watcher.rs       # Config file watching (not yet wired to live reload)
│
├── session/             # Session persistence
│   ├── mod.rs           # Session module
│   ├── persistent.rs    # tmux session creation, attach, capture, control mode
│   └── tmux_backend.rs  # Legacy tmux CLI helper
│
├── pty/                 # PTY management
│   ├── mod.rs           # PtyHandle, module exports
│   ├── manager.rs       # PtyManager, per-terminal locks, lifecycle
│   ├── process.rs       # PTY process spawning/validation
│   ├── streams.rs       # Native PTY and tmux control-mode streams
│   ├── events.rs        # PTY event bus
│   ├── operations.rs    # PTY operations
│   ├── process_tree.rs  # Process tree management
│   ├── signals.rs       # Signal handling
│   └── shell_state.rs   # OS-level cwd/children/env, Bash/Zsh startup hooks
│
├── terminal/            # Terminal emulation
│   ├── mod.rs           # Terminal struct, session, working directory
│   ├── ansi_parser.rs   # ANSI escape code parser
│   ├── osc.rs           # OSC 7/133/7501 event parser
│   ├── program_status.rs # Bounded OSC 7501 activity records
│   ├── input.rs         # Terminal input handling
│   ├── output.rs        # Output processing, ANSI/OSC state machine, partial lines
│   ├── prompt.rs        # Fallback prompt detection
│   └── state.rs         # Terminal state management
│
├── models/              # Data models
│   ├── mod.rs           # Model exports
│   ├── config.rs        # Serde config structs (Theme, PromptConfig, etc.)
│   ├── command_block.rs # CommandBlock, ExecutionStatus
│   ├── output_line.rs   # OutputLine struct
│   ├── pty_process.rs   # PTY process model
│   ├── shell_type.rs    # Shell type enum
│   └── terminal_session.rs # TerminalSession model
│
├── ui/                  # UI components
│   ├── mod.rs           # LayoutManager, breakpoints
│   ├── colors.rs        # UiColors (egui color provider from theme)
│   ├── text.rs          # AnsiTextRenderer, output LayoutJob builder
│   ├── input.rs         # InputPrompt state/widget helpers
│   ├── blocks.rs        # Reusable CommandBlocks component
│   ├── completion_popup.rs # Completion popup
│   ├── scroll.rs        # Scrollable history
│   ├── metrics.rs       # Performance metrics panel
│   ├── ssh_prompt_overlay.rs # SSH password/passphrase prompts
│   ├── tui_overlay.rs   # Fullscreen TUI overlay (vim, top, etc.)
│   ├── ghostty_overlay.rs # Optional libghostty-vt engine binding
│   └── viewport.rs      # Viewport management
│
├── ansi.rs              # ANSI escape code types
├── commands.rs          # Command parsing utilities
├── completion.rs        # CompletionProvider (PATH + fzf integration)
├── context.rs           # ContextDetector (20+ environments)
├── history.rs           # Persistent command history
├── security_audit.rs    # Security event logging
├── execution/           # DirectExecutor (for tests)
│   └── mod.rs
│
└── platform/            # Platform-specific utilities
    ├── mod.rs           # Platform trait exports
    ├── traits.rs        # Cross-platform trait definitions
    ├── unix/            # Unix/macOS implementations
    └── windows/         # Windows implementations
```

---

## Data Flow

### Command Execution

```
User types in pinned input block → Enter
    │
    ▼
MosaicTermApp handles Enter → handle_command_input()
    │
    ▼
PtyManager::send_input() → PTY writer channel → PTY master → shell
    │
    ▼
Shell executes command, produces output
    │
    ▼
PTY master → reader thread → tokio channel → poll_panes() on UI thread
    │
    ▼
TerminalEventParser sees OSC 133/7/7501 events in order
    │
    ▼
OutputProcessor parses ANSI/OSC → ready lines + partial line
    │
    ▼
CommandBlock updated (live partial line replaced as output arrives)
    │
    ▼
egui renders blocks in scrollable history; status bar shows program activity
    │
    ▼
OSC 133 D mark reports exit status → finish block + sync cwd/context
```

Bash and Zsh integration is installed via private startup files in a per-session temp directory. The hook emits OSC 133 prompt/command-done marks with a session token, OSC 7 directory updates, and snapshots shell state to a private file. Shells without integration fall back to prompt detection and process-state checks.

### Remote and Nested Sessions

`app/ssh.rs` and `app/commands.rs` classify commands that open another interactive shell (`ssh`, container `exec`/`run`/`attach`, `su`, `sudo -i`, etc.). While waiting for the nested prompt, output is accumulated in a bounded buffer and scanned for common single-line and multi-line prompts (with ANSI/OSC stripping). When detected, the pending block completes and the pinned prompt switches to the nested prompt. Commands then run in the same PTY until the nested shell exits (including via Ctrl+D), at which point the local prompt is restored.

### Session Persistence

With `[session] persistence = true`, each pane is backed by a tmux session on a dedicated tmux server (`-L mosaicterm`). `app/persistent.rs` manages the Sessions dialog, layout save/restore, and attach/end requests. `session/persistent.rs` creates/detaches sessions and attaches a disposable control-mode client (`tmux -C`) that streams pane output through `PtyStreams`, handles input/resize commands, and captures bounded recent output and pane metadata. `PaneTree` serializes split layouts with tmux session identifiers so they can be restored on startup or from the Sessions dialog.

### Configuration Loading

```
main() → parse CLI args
    │
    ├─ Config path: --config → $MOSAICTERM_CONFIG → search paths
    │
    ├─ Create RuntimeConfig:
    │   ├─ Load Config (TOML/JSON, merged with defaults)
    │   ├─ Initialize ThemeManager (3 built-in themes)
    │   ├─ Initialize ShellManager (detect current shell)
    │   └─ Validate config
    │
    └─ Pass to MosaicTermApp::with_config()
        ├─ Build PromptFormatter from prompt config
        ├─ Build UiColors from [ui.theme]
        └─ Apply font settings
```

The current working directory is intentionally excluded from config search paths to prevent untrusted project directories from injecting configuration.

---

## Threading Model

MosaicTerm uses a **hybrid threading model**:

```
┌──────────────────────────────────────────────────┐
│                  Main Thread                      │
│  egui UI loop (~60 FPS when active)              │
│  - Render UI                                     │
│  - Handle keyboard/mouse events                  │
│  - Poll async results and PTY output channels    │
│  - Parse ANSI/OSC output and update blocks       │
│  - Request repaints (immediate or 100ms delayed) │
└──────────────┬───────────────────────────────────┘
               │ tokio / std channels
    ┌──────────┴──────────┐
    │                     │
    ▼                     ▼
┌──────────────┐  ┌──────────────┐
│ PTY Reader   │  │ PTY Writer   │
│ Thread       │  │ Thread       │
│              │  │              │
│ Blocking     │  │ recv() +     │
│ read() loop  │  │ write() loop │
│ → channel    │  │              │
└──────┬───────┘  └──────┬───────┘
       │                 │
       └────────┬────────┘
                │ OS file descriptors / tmux control pipe
                ▼
       ┌─────────────────┐
       │ PTY Master or   │
       │ tmux control    │
       └────────┬────────┘
                │
                ▼
       ┌─────────────────┐
       │ Shell / TUI app │
       └─────────────────┘
```

Additional threads:
- **Tokio runtime** (`mosaicterm-async`): background shell start, tmux session list/end, and interrupt requests.
- **Notification threads**: Background desktop notifications (`terminal-notifier`/`osascript` on macOS, `notify-send` on Linux).
- **Background tasks**: Environment queries, `zoxide add`, tmux control-mode reader/writer threads.

### Synchronization

- `PtyManager` stores a map of `Arc<RwLock<PtyEntry>>` under a tokio `RwLock`, giving each terminal independent read/write locking. The master PTY handle is guarded by a `Mutex`; tmux-backed entries have no master and route resize through control commands.
- Unbounded tokio channels carry shell output; tmux control output uses a bounded channel with blocking send.
- `AtomicBool` flags for native macOS menu actions are polled by the main thread in `update()`.

---

## UI Update Cycle

MosaicTerm uses **on-demand rendering**:

```rust
if has_running_command || has_pending_output || completion_popup_visible
    || tui_overlay_active || ssh_prompt_active {
    ctx.request_repaint();
} else {
    ctx.request_repaint_after(Duration::from_millis(100));
}
```

TUI overlays and SSH prompt overlays request ~60 FPS repaints while active.

### Layout

```
┌─────────────────────────────────────────────────┐
│  Central Panel (Scrollable Command History)      │
│  Status bar: Ready / Running / program activity  │
│  ┌────────────────────────────────────────────┐ │
│  │ echo "hello"                     ok 12:00  │ │
│  │ hello                                      │ │
│  └────────────────────────────────────────────┘ │
│  ┌────────────────────────────────────────────┐ │
│  │ ls -la                           running   │ │
│  │ [... output ...]                           │ │
│  └────────────────────────────────────────────┘ │
├─────────────────────────────────────────────────┤
│  Pinned prompt block (always visible)            │
│  user@host:~/project$ [main] █                   │
└─────────────────────────────────────────────────┘
```

---

## Key Subsystems

### Command Blocks

Each command execution creates a `CommandBlock` containing command text, output lines (with ANSI codes preserved), timestamp, status (`Pending` → `Running` → `Completed` / `Failed` / `Cancelled` / `TuiMode`), working directory, execution time, and exit code. Blocks render in a scrollable history with a block-styled prompt, right-click context menu (copy selection/command/output, rerun, kill), selectable output, and live partial-line updates. Output limits are 10,000 lines per block and 10,000 characters per line.

### PTY Management

`PtyManager` coordinates PTY lifecycle:
1. **Create**: Spawn shell in PTY via `portable-pty`, start reader/writer threads
2. **Attach**: Attach a tmux control-mode client for persistent sessions
3. **Communicate**: `send_input()` / `try_read_output_now()` via channels
4. **Monitor**: `is_alive()`, process info, process tree
5. **Resize**: Native PTY resize or tmux `resize-window` control command
6. **Terminate**: Remove entry and drop streams; signals handled separately

### Prompt System

Six styles rendered by `PromptFormatter::render_segments()` → `Vec<PromptSegment>`. Each segment has text, fg/bg colors, bold flag, and optional separator. Entry point: `build_prompt_segments()` in `app/prompt.rs`. Classic/Minimal use `terminal.prompt_format`; other styles use formatter segments. The pinned prompt is laid out as a bounded single line and painted on the same baseline as the input text. Variable substitution supports `$USER`, `$HOSTNAME`, `$PWD`, `$HOME`, `$SHELL`, `$GIT_BRANCH`, `$GIT_STATUS`, `$VENV`, `$NODE_VERSION`, `$RUBY_VERSION`, `$DOCKER`, `$KUBE`.

### OSC Events and Program Status

`terminal/osc.rs` parses OSC 7 (working directory), OSC 133 (shell marks A/B/C/D), and OSC 7501 (program activity) across PTY reads while preserving byte order. `terminal/program_status.rs` keeps up to 64 bounded activity records with validated ids/text and displays the most relevant state/message in the status bar. `OutputProcessor` strips OSC/CSI/DCS metadata from display text, including oversized or cancelled sequences.

### Theme System

`ThemeManager` in `config/theme.rs` provides 3 built-in themes (`default-dark`, `default-light`, `high-contrast`), 5 ANSI color presets (Monokai, Solarized Dark/Light, Dracula, Nord), JSON import/export, and contrast utilities. The active app palette is built by `UiColors::from_theme()` from `[ui.theme]` overrides in the config file.

### Completion System

`CompletionProvider` provides tab completion:
- Command completion (scans `$PATH`, refreshes every 5 minutes)
- File/directory completion
- **fzf backend**: If installed, used for fuzzy matching and Ctrl+R history search
- **Ghost completion**: Inline dimmed suggestions, accepted with Tab or Right arrow
- Completion popup navigates with Tab/arrows and applies with Enter

### TUI Overlay

Interactive apps listed in `TuiAppConfig::fullscreen_commands` run in a fullscreen overlay with an internal screen buffer. Features:
- Alternate screen buffer tracking
- 800 ms grace period to prevent false exits
- Ctrl key combinations forwarded to the PTY
- Double-Escape to close
- Optional libghostty-vt 1.x engine loaded from `MOSAICTERM_GHOSTTY_VT` for VT parsing, replies, and snapshots

### Remote / Nested Shells

SSH and container/shell commands are detected by `app/commands.rs` and `app/ssh.rs`. The prompt parser handles ANSI/OSC stripping, carriage-return redraws, common single-line prompts, modern arrow/chevron prompts, and multi-line prompts with `user@host` + path context. Ctrl+D sends EOF to the PTY when the input is empty.

### Environment Context Detection

`ContextDetector` identifies 20+ development environments:
- Python venv/conda, Node.js nvm, Ruby rbenv/rvm
- Rust, Go, Java (project-aware: only shown near `Cargo.toml`/`go.mod`/`pom.xml`)
- Docker, Kubernetes, AWS, Terraform, mise/asdf

### Split Panes

`PaneTree` with `PaneNode` (Leaf/Branch) for native multi-pane support:
- `Ctrl+Shift+D`: Split right
- `Ctrl+Shift+E`: Split down
- `Ctrl+Shift+W`: Close pane
- `Ctrl+Shift+Arrows`: Navigate
- Pane dimensions are measured and propagated to each pane's PTY; saved layouts can restore persistent panes.

### Desktop Notifications

`send_system_notification` spawns background threads. On macOS: tries `terminal-notifier` first, falls back to `osascript`. On Linux: `notify-send`. Sent when long-running commands (≥10s) complete while the window is unfocused.

### Native macOS Menu Bar

`setup_native_menu_bar()` uses `cocoa`/`objc` FFI. Menu actions set `AtomicBool` flags polled by the main thread in `update()`, avoiding cross-thread UI mutation. Includes About dialog and Dev menu (Performance Metrics, Startup Log).

---

## Performance

### Targets

| Metric | Target |
|--------|--------|
| Frame time | <16ms (60 FPS) |
| Command latency | <100ms input to display |
| Memory | <200MB typical usage |
| Startup | <2s to first prompt |

### Optimizations

- **Output batching**: Lines processed in batch with bounded per-frame PTY reads
- **Conditional repaints**: Immediate when active, 100 ms polling when idle
- **Size limits**: 10,000 lines/block, 10,000 chars/line, 64 program status records, 128 KB tmux capture
- **Lazy ANSI parsing**: Parsed on demand during rendering
- **Completion cache**: Refreshed every 5 minutes, not every frame
- **Buffered I/O**: 128 KB PTY reads

---

## Design Decisions

| Decision | Rationale |
|----------|-----------|
| egui immediate mode | No retained widget state; re-render every frame. Simple and fast. |
| `block_on` for async in UI | Acceptable because PTY reads are non-blocking `try_read` and sends are channel writes |
| Two Config structs | `models/config.rs` (serde theme/prompt/session models) and `config/mod.rs` (runtime config). Both must stay in sync. |
| Unbounded output channels | Prevents data loss; bounded would require backpressure. |
| OSC 133/7/7501 events | Works with real shells and external tools without injecting commands into the PTY stream |
| tmux control mode | Persistent shells with separate disposable clients; bounded capture on reattach |
| `AtomicBool` for menu actions | Avoids cross-thread UI mutation on macOS |
| `portable-pty` | Cross-platform PTY abstraction; platform code in `src/platform/` |
| System font search | Recursive OS directory search + `fc-list` fallback on Linux. Default: JetBrains Mono. |

---

## Error Handling

All fallible operations return `Result<T, Error>`. No panics in production.

Patterns:
- **Fallback to defaults**: `Config::load().unwrap_or_default()`
- **Log and continue**: Debug/warn log failures, don't crash
- **User feedback**: Status messages for visible errors

---

## Related Documentation

- [Quick Start](QUICKSTART.md)
- [Configuration Reference](CONFIGURATION.md)
- [Custom Prompt Guide](CUSTOM_PROMPT.md)
- [Theming Guide](THEMING.md)
- [Terminal Backends](TERMINAL_BACKENDS.md)
- [Roadmap](ROADMAP.md)
