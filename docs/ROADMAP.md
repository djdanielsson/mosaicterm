# MosaicTerm Roadmap

Current version: **0.5.1**

---

## Release History

### v0.1.0 — Foundation

The initial release establishing the core terminal emulator.

- Block-based command history UI
- Pinned input prompt at bottom
- PTY process management (spawn shell, read/write)
- ANSI color and escape code rendering
- Basic tab completion
- macOS app bundle release
- Cross-platform CI (macOS, Linux, Windows)

### v0.1.1 — Polish

- macOS `.app` bundle in releases
- Shell echo fix
- Additional tests
- Lint and formatting cleanup

### v0.1.2 — Interactivity

- Persistent command history across sessions
- Ctrl+R history search
- Up-arrow command history navigation
- TUI overlay (initial -- vim, top, htop in fullscreen)
- Click-to-kill running commands
- Bug fixes for command status tracking

### v0.2.0 — Dependency Modernization

- Updated to `portable-pty` 0.9, `vte` 0.15, `git2` 0.20, `notify` 8.2
- Ctrl+R auto-focus improvement
- Cross-platform release fixes (Windows)

### v0.2.1 — SSH & Theming

- SSH session support with interactive prompt overlay (password/passphrase)
- Comprehensive theme color configuration via config file
- UI components use theme colors from config
- Hex color support in TOML config (`"#RRGGBB"`)

### v0.3.0 — Architecture & Quality

- Major code architecture refactoring
- Security hardening (config injection prevention, input validation)
- Local system timestamps (replaced UTC)
- 50+ bug fixes across all modules
- Comprehensive code review

### v0.4.0 — Features & Stability

- **6 prompt styles**: Classic, Minimal, Powerline, Starship, OhMyZsh, Custom
- **Split panes**: `Ctrl+Shift+D/E/W` with keyboard navigation
- **fzf integration**: Fuzzy tab completion and history search
- **zoxide integration**: Smart `z`/`zi` directory jumping
- **Ghost completion**: Inline dimmed suggestions (Tab/Right to accept)
- **Native macOS menu bar**: About dialog, Dev menu (Performance Metrics, Startup Log)
- **Desktop notifications**: Long-running commands (>10s) notify when window unfocused
- **System font loading**: Search OS font directories, `fc-list` fallback on Linux
- **Environment detection**: 20+ contexts (Python, Node, Rust, Go, Docker, K8s, AWS, etc.)
- **Performance metrics panel**: Live frame time, FPS, memory stats
- **TUI overlay improvements**: 800ms grace period, stable exit detection, alt screen tracking
- **3 built-in themes**: Default Dark, Default Light, High Contrast
- **5 ANSI color presets**: Monokai, Solarized Dark/Light, Dracula, Nord
- **Clipboard support**: Copy from command blocks via context menu
- **Mouse scrolling**: Scroll wheel and drag support in history
- **Configurable TUI app list**: Add custom apps to fullscreen detection

### v0.4.1 — Code Quality & Maintenance

- Three rounds of code review fixes across correctness, performance, and stability
- Security hardening and tighter audit logging
- Dependency updates and Dependabot automation
- Pre-commit hooks (fmt, clippy, secret scanning, markdownlint)
- Documentation overhaul and stale spec cleanup

### v0.5.0 — Terminal Integration

- OSC 133 command-boundary and OSC 7 directory integration for Bash/Zsh
- Accurate exit status and working-directory tracking through shell integration
- OSC 7501 program activity reporting in the status bar
- Split-pane PTY resize propagation
- Nested-shell prompt switching for SSH and container exec/run sessions
- `Alt+Enter` plain input for running programs

### v0.5.1 — Persistence, Backends & Usability

- Opt-in tmux session persistence for local and SSH shells
- Restore split layouts, working directories, and bounded recent output
- Sessions dialog with attach, list, end, and reconnect actions
- Optional libghostty-vt fullscreen overlay engine
- Rex backend evaluation probe and terminal backend notes
- Redesigned block context menu with copy-selection support
- Prompt area rendered as a focused block
- History search arrow-key navigation with auto-scroll
- Live partial output while commands are running
- Improved prompt/ghost completion alignment, selection highlighting, and Escape-sequence handling
- Fixes for tmux metadata parsing, Ctrl+D EOF handling, and nested prompt context

### Unreleased — Rune UI

- Rune renders the command blocks, pinned prompt, split panes and fullscreen terminal grid.
- Live config reload applies theme, font and prompt changes in the open window.
- Headless captures and input scripts exercise the desktop view without a display server.

---

## Planned

### Near-term

| Feature | Description | Complexity |
|---------|-------------|------------|
| **Block collapse** | Allow collapsing command block output. | Low |
| **Draggable pane dividers** | Allow mouse-dragging to resize split panes. Currently fixed-width dividers. | Medium |

### Medium-term

| Feature | Description | Complexity |
|---------|-------------|------------|
| **Inline search in output** | Search/filter within command block output (Ctrl+F). | Medium |
| **Virtual scrolling** | Virtualized row rendering for blocks with very large output (100K+ lines). Currently all visible lines are rendered. | High |
| **Multi-tab interface** | Multiple terminal sessions in tabs within a single window. | High |

### Long-term

| Feature | Description | Complexity |
|---------|-------------|------------|
| **Plugin system** | External plugins for custom commands, themes, and completion providers. | High |
| **Workspace/project support** | Named workspaces with project-specific configurations and saved layouts. | High |
| **Block actions** | Additional block operations: export to markdown, share, pin, bookmark. | Medium |
| **Image rendering** | Inline image display in terminal output (iTerm2/Kitty protocol). | High |
| **Ligature support** | Font ligature rendering for coding fonts like Fira Code. | Medium |

---

## Contributing

Want to work on one of these? Check the [contributing guide](https://github.com/djdanielsson/mosaicterm#contributing) and open an issue to discuss your approach before starting.
