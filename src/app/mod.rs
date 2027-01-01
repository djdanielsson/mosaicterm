//! Main application structure and state management
//!
//! This module contains the core `MosaicTermApp` struct that implements the `eframe::App` trait,
//! providing the main GUI application logic. It handles:
//!
//! - **UI Rendering:** Command history blocks, input prompt, status bar
//! - **PTY Management:** Creating and managing pseudoterminal processes
//! - **Output Processing:** Reading PTY output, parsing ANSI codes, updating command blocks
//! - **User Input:** Keyboard events, command submission, tab completion
//! - **State Management:** Terminal state, command history, configuration
//!
//! ## Architecture
//!
//! The app runs in a single-threaded event loop managed by `egui`, with background threads
//! for PTY I/O. Communication happens via async channels.
//!
//! ## Module Organization
//!
//! - `mod.rs` - Core application struct, eframe::App impl, UI rendering, PTY polling
//! - `async_ops.rs` - Background async task loop for terminal init, direct execution
//! - `commands.rs` - Command detection and classification (TUI, cd, interactive, exit)
//! - `context.rs` - Environment context detection (venv, conda, nvm) and git info
//! - `input.rs` - Keyboard shortcuts and input handling
//! - `prompt.rs` - Prompt building with contexts and SSH support
//! - `ssh.rs` - SSH session detection, remote prompt parsing, session lifecycle
//!
//! ### Main Components
//!
//! - `MosaicTermApp`: Core application state and lifecycle
//! - `poll_panes()`: Processes PTY output in the update loop
//! - `poll_async_results()`: Receives results from background async tasks
//! - `render_*()`: UI rendering methods for input, history, popups
//!
//! ### UI Layout
//!
//! ```text
//! ┌─────────────────────────────────────────┐
//! │ Top Panel (Status Bar)                  │
//! ├─────────────────────────────────────────┤
//! │                                         │
//! │ Central Panel (Command History)         │
//! │ - Scrollable command blocks             │
//! │ - ANSI-formatted output                 │
//! │                                         │
//! ├─────────────────────────────────────────┤
//! │ Bottom Panel (Input Prompt)             │
//! │ - Always visible and pinned             │
//! └─────────────────────────────────────────┘
//! ```
//!
//! ## Performance Considerations
//!
//! - **Conditional Repaints:** Only repaints when needed (running command, pending output)
//! - **Output Batching:** Processes multiple lines at once to reduce UI updates
//! - **Size Limits:** Enforces max lines per command (10K) and chars per line (10K)
//! - **Async I/O:** Background task handles terminal lifecycle requests

// Submodules
mod async_ops;
mod blocks;
mod view;

pub(super) use view::launch;
mod commands;
mod context;
mod input;
#[allow(dead_code)]
pub mod pane_tree;
mod persistent;
mod prompt;
mod ssh;

use eframe::egui;
use futures::executor;
use mosaicterm::completion::CompletionProvider;
use mosaicterm::config::{prompt::PromptFormatter, RuntimeConfig, TerminalConfig};
use mosaicterm::context::ContextDetector;
use mosaicterm::error::Result;
use mosaicterm::models::{CommandBlock, ExecutionStatus};
use mosaicterm::pty::{PtyHandle, PtyManager};
use mosaicterm::session::persistent::{PersistentSession, SessionHost, SessionSnapshot};
use mosaicterm::state_manager::StateManager;
use mosaicterm::terminal::{
    osc::{ShellMark, ShellMarkKind, TerminalEvent, TerminalEventParser},
    program_status::{ProgramEvent, ProgramStatuses, FEATURE_REPLY},
    Terminal, TerminalFactory,
};
use mosaicterm::ui::{CompletionPopup, InputPrompt};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

// Output size limits to prevent memory leaks
const MAX_OUTPUT_LINES_PER_COMMAND: usize = 10_000;
const MAX_LINE_LENGTH: usize = 10_000;

fn trim_output_tail(buffer: &mut String) {
    const MAX_PROMPT_BYTES: usize = 2048;
    let start = buffer.ceil_char_boundary(buffer.len().saturating_sub(MAX_PROMPT_BYTES));
    buffer.drain(..start);
}

fn truncate_output_line(line: &mut String) {
    if line.len() > MAX_LINE_LENGTH {
        line.truncate(line.floor_char_boundary(MAX_LINE_LENGTH));
        line.push_str("... [truncated]");
    }
}

/// Operations on a specific pane's terminal.
pub(crate) enum AsyncRequest {
    StartShell {
        pane_id: String,
        config: Box<TerminalConfig>,
        working_dir: PathBuf,
        launch: ShellLaunch,
    },
    ListSessions(SessionHost),
    EndSession(PersistentSession),
    CloseTerminal(Box<Terminal>),
    SendInterrupt {
        pane_id: String,
        handle: PtyHandle,
    },
}

pub(super) enum ShellLaunch {
    Native,
    Persistent {
        session: PersistentSession,
        create: bool,
    },
}

pub(super) struct StartedShell {
    terminal: Box<Terminal>,
    snapshot: Option<SessionSnapshot>,
}

pub(crate) enum AsyncResult {
    ShellStarted {
        pane_id: String,
        result: Result<StartedShell>,
    },
    SessionsListed(Result<Vec<PersistentSession>>),
    SessionEnded {
        session: PersistentSession,
        result: Result<()>,
    },
    InterruptSent {
        pane_id: String,
        result: Result<()>,
    },
}

#[derive(Default)]
struct PaneSession {
    terminal: Option<Box<Terminal>>,
    initializing: bool,
    persistent: Option<PersistentSession>,
    status_message: Option<String>,
    input_prompt: InputPrompt,
    editor: rune::TextEdit,
    prompt_segments: Vec<mosaicterm::config::prompt::PromptSegment>,
    pending_block: Option<String>,
    expect_command_echo: bool,
    interrupted: bool,
    clear_pending_block: bool,
    shell_had_children: bool,
    shell_markers_ready: bool,
    shell_startup_deadline: Option<std::time::Instant>,
    reported_cwd: Option<PathBuf>,
    terminal_events: TerminalEventParser,
    program_statuses: ProgramStatuses,
    pty_size: Option<(u16, u16)>,
    /// Text of the currently displayed, not-yet-newline-terminated output line.
    /// It is kept as the last line of the pending block and replaced as more
    /// output arrives or when the line completes.
    live_partial_line: Option<String>,
    tui_overlay: mosaicterm::ui::TuiOverlay,
    ssh_prompt_overlay: mosaicterm::ui::SshPromptOverlay,
    ssh_prompt_buffer: String,
    ssh_session_active: bool,
    ssh_session_command: Option<String>,
    ssh_remote_prompt: Option<String>,
}

impl PaneSession {
    fn awaiting_shell_prompt(&self) -> bool {
        self.shell_startup_deadline
            .is_some_and(|deadline| std::time::Instant::now() < deadline)
    }
}

/// Main MosaicTerm application
pub struct MosaicTermApp {
    /// Centralized state manager - single source of truth
    state_manager: StateManager,
    pane: PaneSession,
    pane_tree: pane_tree::PaneTree,
    pane_focus_requested: bool,
    /// PTY manager for process management (with per-terminal locking)
    pty_manager: Arc<PtyManager>,
    /// UI components
    completion_popup: CompletionPopup,
    show_metrics: bool,
    /// Runtime configuration
    runtime_config: RuntimeConfig,
    /// Completion provider
    completion_provider: CompletionProvider,
    /// History manager for persistent command history
    history_manager: mosaicterm::history::HistoryManager,
    /// Ghost completion text (shown dimmed after cursor, accepted with Tab or Right arrow)
    ghost_completion: Option<String>,
    /// Whether custom fonts have been loaded
    fonts_loaded: bool,
    /// Whether to show the About dialog
    show_about_dialog: bool,
    /// Whether to show the Dev panel
    show_dev_panel: bool,
    /// Startup messages (info/warnings collected during init)
    startup_messages: Vec<String>,
    /// Whether the application window currently has OS focus
    window_has_focus: bool,
    /// Flag to show history search popup
    history_search_active: bool,
    /// Current history search query
    history_search_query: String,
    /// Flag to request focus on history search input (set when popup opens)
    history_search_needs_focus: bool,
    /// Prompt formatter for custom prompts
    prompt_formatter: PromptFormatter,
    /// Context detector for environment tracking (venv, nvm, conda, etc.)
    context_detector: ContextDetector,
    /// Tokio runtime for async operations
    #[allow(dead_code)]
    runtime: tokio::runtime::Runtime,
    /// Channel for sending async requests from UI to background
    async_tx: mpsc::UnboundedSender<AsyncRequest>,
    /// Channel for receiving async results from background to UI
    async_rx: mpsc::UnboundedReceiver<AsyncResult>,
    /// UI color theme (cached egui colors from config)
    ui_colors: mosaicterm::ui::UiColors,
    /// Tool availability detection (Phase 5)
    tool_availability: ToolAvailability,
    sessions: persistent::SessionPanel,
    /// Request scrolling the command history to the newest block.
    scroll_history_to_bottom: bool,
    viewport: [f32; 2],
    next_tick: f64,
}

/// Detected tool availability on the system
#[derive(Debug, Clone)]
pub struct ToolAvailability {
    pub fzf: bool,
    pub zoxide: bool,
    pub tmux: bool,
    pub fd: bool,
    pub bat: bool,
    pub eza: bool,
}

impl ToolAvailability {
    pub fn detect() -> Self {
        Self {
            fzf: command_exists("fzf"),
            zoxide: command_exists("zoxide"),
            tmux: command_exists("tmux"),
            fd: command_exists("fd"),
            bat: command_exists("bat"),
            eza: command_exists("eza"),
        }
    }
}

/// Search system font directories for a font matching `family_name`.
/// Returns the raw TTF/OTF bytes if found, None otherwise.
fn find_system_font(family_name: &str) -> Option<Vec<u8>> {
    let search_dirs: Vec<std::path::PathBuf> = {
        let mut dirs = Vec::new();

        #[cfg(target_os = "macos")]
        {
            if let Some(home) = dirs::home_dir() {
                dirs.push(home.join("Library/Fonts"));
            }
            dirs.push(std::path::PathBuf::from("/Library/Fonts"));
            dirs.push(std::path::PathBuf::from("/System/Library/Fonts"));
            dirs.push(std::path::PathBuf::from(
                "/System/Library/Fonts/Supplemental",
            ));
        }

        #[cfg(target_os = "linux")]
        {
            if let Some(home) = dirs::home_dir() {
                dirs.push(home.join(".local/share/fonts"));
                dirs.push(home.join(".fonts"));
            }
            dirs.push(std::path::PathBuf::from("/usr/share/fonts"));
            dirs.push(std::path::PathBuf::from("/usr/local/share/fonts"));
        }

        #[cfg(target_os = "windows")]
        {
            if let Some(windir) = std::env::var_os("WINDIR") {
                dirs.push(std::path::PathBuf::from(windir).join("Fonts"));
            }
            if let Some(local) = dirs::data_local_dir() {
                dirs.push(local.join("Microsoft\\Windows\\Fonts"));
            }
        }

        dirs
    };

    // Try fc-list first (Linux, some macOS with fontconfig)
    if let Some(path) = find_font_via_fc_list(family_name) {
        info!("Found font via fc-list: {}", path.display());
        return std::fs::read(&path).ok();
    }

    // Normalize the family name for matching: lowercase, strip spaces/hyphens
    let normalized = family_name.to_lowercase().replace([' ', '-'], "");

    let mut best_match: Option<std::path::PathBuf> = None;

    for dir in &search_dirs {
        if !dir.is_dir() {
            continue;
        }
        // Deep walk (Nix, Homebrew, etc. nest fonts deeply)
        if let Ok(entries) = walk_font_dir(dir) {
            for path in entries {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if ext != "ttf" && ext != "otf" {
                    continue;
                }

                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase()
                    .replace([' ', '-'], "");

                if !stem.contains(&normalized) {
                    continue;
                }

                let is_regular = stem.ends_with("regular")
                    || stem == normalized
                    || stem.ends_with("nerdfontmono")
                    || stem.ends_with("nerdfontmonoregular")
                    || stem.ends_with("nerdfontregular");
                let is_bold = stem.contains("bold");
                let is_italic = stem.contains("italic") || stem.contains("oblique");
                let is_thin =
                    stem.contains("thin") || stem.contains("extralight") || stem.contains("light");

                if is_regular && !is_bold && !is_italic && !is_thin {
                    best_match = Some(path);
                    break;
                } else if best_match.is_none() && !is_bold && !is_italic && !is_thin {
                    best_match = Some(path);
                }
            }
        }
        if best_match.is_some() {
            break;
        }
    }

    if let Some(path) = &best_match {
        info!("Found font file: {}", path.display());
        std::fs::read(path).ok()
    } else {
        None
    }
}

/// Try to find a font file path using fc-list (fontconfig)
fn find_font_via_fc_list(family_name: &str) -> Option<std::path::PathBuf> {
    let output = std::process::Command::new("fc-list")
        .arg(format!("{}:style=Regular", family_name))
        .arg("--format=%{file}")
        .output()
        .ok()?;

    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }

    let path_str = String::from_utf8_lossy(&output.stdout);
    let path = std::path::PathBuf::from(path_str.trim());
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

/// Recursively walk a directory collecting font file paths
fn walk_font_dir(dir: &std::path::Path) -> std::io::Result<Vec<std::path::PathBuf>> {
    let mut files = Vec::new();
    walk_font_dir_inner(dir, 0, &mut files)?;
    Ok(files)
}

fn walk_font_dir_inner(
    dir: &std::path::Path,
    depth: usize,
    files: &mut Vec<std::path::PathBuf>,
) -> std::io::Result<()> {
    if depth > 10 {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            walk_font_dir_inner(&path, depth + 1, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

/// Send a system notification (macOS: osascript, Linux: notify-send)
fn send_system_notification(title: &str, message: &str) {
    let title = title.to_string();
    let message = message.to_string();

    // Run in background thread to avoid blocking the UI
    std::thread::spawn(move || {
        send_system_notification_sync(&title, &message);
    });
}

fn send_system_notification_sync(title: &str, message: &str) {
    #[cfg(target_os = "macos")]
    {
        let icon_path = find_app_icon_path();

        // Try terminal-notifier first (supports custom app icons)
        if let Some(icon) = &icon_path {
            if let Ok(status) = std::process::Command::new("terminal-notifier")
                .arg("-title")
                .arg(title)
                .arg("-message")
                .arg(message)
                .arg("-appIcon")
                .arg(icon)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
            {
                if status.success() {
                    return;
                }
            }
        }

        // Fallback: osascript (works on all macOS, but icon is Script Editor's)
        let escaped_title = title.replace('\\', "\\\\").replace('"', "\\\"");
        let escaped_msg = message.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            escaped_msg, escaped_title
        );

        let _ = std::process::Command::new("osascript")
            .arg("-e")
            .arg(&script)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    #[cfg(target_os = "linux")]
    {
        let icon_path = find_app_icon_path();
        let mut cmd = std::process::Command::new("notify-send");
        if let Some(icon) = &icon_path {
            cmd.arg("--icon").arg(icon);
        }
        let _ = cmd
            .arg(title)
            .arg(message)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    #[cfg(target_os = "windows")]
    {
        let _ = (title, message);
    }
}

/// Embedded icon bytes (same as main.rs) for notification use.
const EMBEDDED_ICON_PNG: &[u8] = include_bytes!("../../icon.png");

/// Return a path to the app icon suitable for system notification commands.
///
/// First checks well-known installed locations, then extracts the embedded
/// icon to a cache directory so it is available even for standalone binaries.
fn find_app_icon_path() -> Option<String> {
    let installed_candidates = [
        "/usr/share/icons/hicolor/256x256/apps/mosaicterm.png",
        "/usr/share/pixmaps/mosaicterm.png",
    ];

    for path in &installed_candidates {
        if std::path::Path::new(path).exists() {
            return Some(path.to_string());
        }
    }

    // Check next to the executable
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let exe_icon = dir.join("icon.png");
            if exe_icon.exists() {
                return exe_icon.to_str().map(|s| s.to_string());
            }
        }
    }

    // Extract the embedded icon to a cache directory
    if let Some(cache_dir) = dirs::cache_dir() {
        let cache_icon = cache_dir.join("mosaicterm").join("icon.png");
        if cache_icon.exists() {
            return cache_icon.to_str().map(|s| s.to_string());
        }
        if let Some(parent) = cache_icon.parent() {
            if std::fs::create_dir_all(parent).is_ok()
                && std::fs::write(&cache_icon, EMBEDDED_ICON_PNG).is_ok()
            {
                return cache_icon.to_str().map(|s| s.to_string());
            }
        }
    }

    None
}

/// Set up the native macOS menu bar with About and Dev menu items.
/// This adds items to the existing native app menu that macOS provides.
fn command_exists(cmd: &str) -> bool {
    #[cfg(unix)]
    {
        std::process::Command::new("which")
            .arg(cmd)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        std::process::Command::new("where")
            .arg(cmd)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

impl Default for MosaicTermApp {
    fn default() -> Self {
        Self::new()
    }
}

impl MosaicTermApp {
    /// Create a new MosaicTerm application instance
    pub fn new() -> Self {
        info!("Initializing MosaicTerm application");

        // Create PTY manager (with per-terminal locking for better concurrency)
        let pty_manager = Arc::new(PtyManager::new());

        // Create terminal factory
        let terminal_factory = TerminalFactory::new(pty_manager.clone());

        // Create UI components
        let completion_popup = CompletionPopup::new();

        let runtime_config = RuntimeConfig::new().unwrap_or_else(|e| {
            error!("Failed to create runtime config: {}", e);
            warn!("Using minimal default configuration to continue");

            // Create a minimal working config instead of panicking
            RuntimeConfig::new_minimal()
        });

        // Create prompt formatter from config with style and custom segments
        let prompt_format = runtime_config.config().terminal.prompt_format.clone();
        let prompt_style = runtime_config.config().prompt.style.clone();
        let prompt_segments = runtime_config.config().prompt.segments.clone();
        info!(
            "Loading prompt format from config: '{}', style: {:?}",
            prompt_format, prompt_style
        );
        let prompt_formatter = PromptFormatter::new(prompt_format)
            .with_style(prompt_style)
            .with_custom_segments(prompt_segments);

        // Create input prompt with initial prompt rendering
        let mut input_prompt = InputPrompt::new();
        let working_dir = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"));
        let initial_prompt = prompt_formatter.render(&working_dir);
        info!("Initial prompt rendered as: '{}'", initial_prompt);
        input_prompt.set_prompt(&initial_prompt);

        // Create Tokio runtime for async operations
        // Try multi-threaded first, fallback to single-threaded if that fails
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2) // Minimal threads for our needs
            .thread_name("mosaicterm-async")
            .enable_all()
            .build()
            .or_else(|e| {
                warn!("Failed to create multi-threaded runtime: {}, trying single-threaded", e);
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
            })
            .unwrap_or_else(|e| {
                error!("Failed to create any Tokio runtime: {}", e);
                panic!("Critical: Cannot initialize MosaicTerm without Tokio runtime. This is a system configuration issue.");
            });

        // Create channels for async communication
        let (request_tx, mut request_rx) = mpsc::unbounded_channel();
        let (result_tx, result_rx) = mpsc::unbounded_channel();

        // Clone handles for background task
        let pty_manager_clone = pty_manager.clone();

        // Spawn background task to handle async operations
        runtime.spawn(async move {
            async_ops::async_operation_loop(
                &mut request_rx,
                result_tx,
                pty_manager_clone,
                terminal_factory,
            )
            .await;
        });

        // Initialize StateManager
        let state_manager = StateManager::new();
        let session_id = state_manager
            .active_session()
            .expect("default session")
            .id
            .clone();
        let pane_tree = pane_tree::PaneTree::new(pane_tree::Pane::new("pane-0".into(), session_id));

        // Create UI colors from theme before moving runtime_config
        let theme = &runtime_config.config().ui.theme;
        info!(
            "🎨 Theme colors loaded - background: {:?}, foreground: {:?}",
            theme.background, theme.foreground
        );
        info!(
            "🎨 Block colors - status_running: {:?}, status_completed: {:?}",
            theme.blocks.status_running, theme.blocks.status_completed
        );
        let ui_colors = mosaicterm::ui::UiColors::from_theme(theme);

        let tool_availability = ToolAvailability::detect();
        info!(
            "Detected tools: fzf={}, zoxide={}, tmux={}, fd={}, bat={}, eza={}",
            tool_availability.fzf,
            tool_availability.zoxide,
            tool_availability.tmux,
            tool_availability.fd,
            tool_availability.bat,
            tool_availability.eza
        );

        Self {
            state_manager,
            pane: PaneSession {
                input_prompt,
                ..Default::default()
            },
            pane_tree,
            pane_focus_requested: true,
            pty_manager,
            completion_popup,
            show_metrics: false,
            runtime_config,
            completion_provider: CompletionProvider::new(),
            history_manager: mosaicterm::history::HistoryManager::new().unwrap_or_else(|e| {
                error!("Failed to create history manager: {}", e);
                mosaicterm::history::HistoryManager::default()
            }),
            ghost_completion: None,
            fonts_loaded: false,
            show_about_dialog: false,
            show_dev_panel: false,
            startup_messages: Vec::new(),
            window_has_focus: true,
            history_search_active: false,
            history_search_query: String::new(),
            history_search_needs_focus: false,
            prompt_formatter,
            context_detector: ContextDetector::new(),
            runtime,
            async_tx: request_tx,
            async_rx: result_rx,
            ui_colors,
            tool_availability,
            sessions: persistent::SessionPanel::default(),
            scroll_history_to_bottom: false,
            viewport: [0.0; 2],
            next_tick: 0.0,
        }
    }

    /// Create application with runtime configuration
    pub fn with_config(runtime_config: RuntimeConfig) -> Self {
        let mut app = Self::new();
        app.prompt_formatter =
            PromptFormatter::new(runtime_config.config().terminal.prompt_format.clone())
                .with_style(runtime_config.config().prompt.style.clone())
                .with_custom_segments(runtime_config.config().prompt.segments.clone());
        app.ui_colors = mosaicterm::ui::UiColors::from_theme(&runtime_config.config().ui.theme);
        app.runtime_config = runtime_config;
        app
    }

    fn initial_working_dir(config: &TerminalConfig) -> PathBuf {
        config
            .working_directory
            .as_ref()
            .filter(|dir| dir.is_dir())
            .cloned()
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .filter(|dir| dir != std::path::Path::new("/"))
            })
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn request_shell(&mut self, working_dir: PathBuf) {
        let launch = match &self.pane.persistent {
            Some(session) => ShellLaunch::Persistent {
                session: session.clone(),
                create: false,
            },
            None if self.runtime_config.config().session.persistence => ShellLaunch::Persistent {
                session: PersistentSession::new(self.configured_host()),
                create: true,
            },
            None => ShellLaunch::Native,
        };
        self.launch_shell(working_dir, launch);
    }

    fn launch_shell(&mut self, working_dir: PathBuf, launch: ShellLaunch) {
        let pane_id = self.pane_tree.active_id().to_string();
        let config = Box::new(self.runtime_config.config().terminal.clone());
        if let ShellLaunch::Persistent { session, .. } = &launch {
            self.pane.persistent = Some(session.clone());
        }
        let request = AsyncRequest::StartShell {
            pane_id,
            config,
            working_dir,
            launch,
        };
        if self.async_tx.send(request).is_ok() {
            self.pane.initializing = true;
            self.start_loading("Starting shell...");
        } else {
            self.set_status_message(Some("Could not start shell".into()));
        }
    }

    fn can_submit_command(&self) -> bool {
        self.pane.terminal.is_some()
            && !self.pane.initializing
            && !self.pane.awaiting_shell_prompt()
            && self.pane.pending_block.is_none()
    }

    async fn send_shell_line(&self, handle: &PtyHandle, input: &str) -> Result<()> {
        let enter = if cfg!(windows) { "\r" } else { "\n" };
        self.pty_manager
            .send_input(handle, format!("{input}{enter}").as_bytes())
            .await
    }

    /// Send an interactive response without adding it to command history.
    async fn send_plain_input(&self, input: &str) -> Result<()> {
        let handle = self
            .pane
            .terminal
            .as_ref()
            .and_then(|terminal| terminal.pty_handle())
            .ok_or(mosaicterm::error::Error::NoPtyHandleAvailable)?;
        self.send_shell_line(handle, input).await
    }

    /// Submit the original command to the shell that owns this pane.
    pub async fn handle_command_input(&mut self, command: String) -> Result<()> {
        if command.trim().is_empty() || !self.can_submit_command() {
            return Ok(());
        }

        let Some(terminal) = self.pane.terminal.as_mut() else {
            return Ok(());
        };
        let Some(handle) = terminal.pty_handle().cloned() else {
            return Ok(());
        };
        let working_dir = terminal.get_working_directory().to_path_buf();
        terminal.clear_pending_output();

        let mut command_block = CommandBlock::new(command.clone(), working_dir);
        let is_tui = !self.pane.ssh_session_active && self.is_tui_command(&command);
        if is_tui {
            command_block.mark_tui_mode();
        } else {
            command_block.mark_running();
        }

        let enter = if cfg!(windows) { "\r" } else { "\n" };
        let input = format!("{command}{enter}");
        self.pty_manager
            .send_input(&handle, input.as_bytes())
            .await?;

        if let Err(error) = self.history_manager.add(command.clone()) {
            warn!("Failed to add command to history: {error}");
        }

        if !self.pane.ssh_session_active && self.is_remote_session_command(&command) {
            if self.is_ssh_command(&command) {
                mosaicterm::security_audit::log_ssh_connection(&self.extract_ssh_host(&command));
            }
            self.pane.ssh_session_command = Some(command.clone());
            self.pane.ssh_prompt_buffer.clear();
        }

        self.pane.pending_block = Some(command_block.id.clone());
        self.pane.expect_command_echo = true;
        self.pane.shell_had_children = false;
        self.pane.live_partial_line = None;
        self.state_manager.add_command_block(command_block);
        self.state_manager.set_last_command_time();
        self.set_status_message(None);
        self.scroll_history_to_bottom = true;

        if is_tui {
            self.pane.tui_overlay.start(command, handle.id);
        }
        Ok(())
    }

    #[allow(dead_code)]
    fn is_cd_command(&self, command: &str) -> bool {
        commands::is_cd_command(command)
    }

    /// Update the prompt display based on current working directory
    fn update_prompt(&mut self) {
        self.pane.prompt_segments = prompt::build_prompt_segments(
            self.pane.terminal.as_deref(),
            &self.state_manager,
            &self.prompt_formatter,
            self.pane.ssh_session_active,
            self.pane.ssh_remote_prompt.as_deref(),
            self.pane.ssh_session_command.as_deref(),
        );
        let prompt_str: String = self
            .pane
            .prompt_segments
            .iter()
            .map(|s| s.text.clone())
            .collect();
        self.pane.input_prompt.set_prompt(&prompt_str);
    }

    /// Update active environment contexts based on current shell environment
    /// Note: This only updates git context for now. Full env querying happens
    /// asynchronously after command completion to avoid blocking.
    fn update_contexts(&mut self) {
        // For now, just update git context (synchronous filesystem check)
        // Environment variable detection happens after command completion
        self.update_git_context();
    }

    /// Update just the git context (synchronous filesystem check)
    fn update_git_context(&mut self) {
        let git_context = if self.is_persistent_remote() {
            None
        } else {
            context::detect_git_context(self.pane.terminal.as_deref())
        };
        context::update_state_git_context(&mut self.state_manager, git_context);
    }

    /// Parse environment output and update contexts
    fn parse_env_output(&mut self, output: &str) {
        let working_dir = self
            .pane
            .terminal
            .as_ref()
            .map(|t| t.get_working_directory().to_path_buf());
        let env_context_strings = context::parse_env_and_detect_contexts(
            output,
            &self.context_detector,
            working_dir.as_deref(),
        );
        context::update_state_env_contexts(&mut self.state_manager, env_context_strings);
        info!("Updated contexts from shell environment");
    }

    /// Sync shell state (CWD, environment) directly from the OS after a command completes.
    fn sync_shell_state(&mut self) {
        let Some(terminal) = self.pane.terminal.as_mut() else {
            return;
        };
        let pid = terminal.pty_handle().and_then(|handle| handle.pid);
        let snapshot = terminal
            .shell_integration()
            .and_then(|integration| integration.read_state());
        let cwd = self
            .pane
            .reported_cwd
            .take()
            .or_else(|| snapshot.as_ref().map(|(cwd, _)| cwd.clone()))
            .or_else(|| pid.and_then(mosaicterm::pty::shell_state::read_cwd));

        if let Some(cwd) = cwd {
            let previous = terminal.get_working_directory().to_path_buf();
            if cwd != previous {
                terminal.set_working_directory(cwd.clone());
                self.state_manager.set_previous_directory(Some(previous));
                if let Some(session) = self.state_manager.active_session_mut() {
                    session.working_directory = cwd.clone();
                }

                if self.tool_availability.zoxide && !self.is_persistent_remote() {
                    Self::zoxide_add_background(&cwd);
                }
            }
        }
        if !self.is_persistent_remote() {
            self.update_contexts();
        }
        if let Some((_, environment)) = snapshot {
            self.parse_env_output(&environment);
        }
        self.update_prompt();
    }

    fn zoxide_add_background(dir: &std::path::Path) {
        let dir_str = dir.display().to_string();
        std::thread::spawn(move || {
            let _ = std::process::Command::new("zoxide")
                .args(["add", &dir_str])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
    }

    fn is_tui_command(&self, command: &str) -> bool {
        commands::is_tui_command(command, self.runtime_config.config())
    }

    fn is_interactive_command(&self, command: &str) -> bool {
        commands::is_interactive_command(command)
    }

    /// Extract the command name from a command line
    fn get_command_name(&self, command: &str) -> String {
        commands::get_command_name(command)
    }

    /// Update application state
    pub fn update_state(&mut self) {
        let terminal_ready = self.pane.terminal.is_some();
        self.state_manager.set_terminal_ready(terminal_ready);

        // Update UI components if needed
        self.update_ui_components();
    }

    /// Update UI components with latest data
    fn update_ui_components(&mut self) {
        // Update command blocks with current history
        // This would be called when command history changes
        debug!("UI components updated");
    }

    /// Set status message
    pub fn set_status_message(&mut self, message: Option<String>) {
        self.pane.status_message = message.clone();
        self.state_manager.set_status_message(message);
    }

    /// Start loading indicator with message
    pub fn start_loading(&mut self, message: impl Into<String>) {
        let msg_string = message.into();
        self.state_manager
            .set_loading(true, Some(msg_string.clone()));
        self.state_manager.app_state_mut().loading_frame = 0;
    }

    /// Stop loading indicator
    pub fn stop_loading(&mut self) {
        self.state_manager.set_loading(false, None);
    }

    /// Get loading spinner character for current frame
    fn loading_spinner(&self) -> &'static str {
        const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        SPINNER_FRAMES[self.state_manager.loading_frame() % SPINNER_FRAMES.len()]
    }

    /// Convert technical error to user-friendly message
    ///
    /// Translates internal errors into actionable messages for end users.
    fn user_friendly_error(&self, error: &mosaicterm::error::Error) -> String {
        use mosaicterm::error::Error;

        match error {
            // PTY errors
            Error::PtyCreationFailed { .. } => {
                "Could not create terminal session. Please check your system configuration."
                    .to_string()
            }
            Error::CommandSpawnFailed { .. } => {
                "Could not start shell. Please verify your shell path in settings.".to_string()
            }
            Error::PtyHandleNotFound { .. }
            | Error::PtyStreamsNotFound { .. }
            | Error::InvalidPtyHandle => {
                "Terminal session error. Try restarting the application.".to_string()
            }
            Error::PtyReaderCloneFailed { .. } | Error::PtyWriterTakeFailed { .. } => {
                "Terminal I/O setup failed. Try restarting the application.".to_string()
            }
            Error::PtyInputSendFailed { .. }
            | Error::PtyReadFailed { .. }
            | Error::PtyStreamDisconnected => {
                "Failed to communicate with terminal. Try restarting.".to_string()
            }

            // Signal errors
            Error::SignalSendFailed { .. } | Error::SignalNotSupported { .. } => {
                "Could not send signal to process.".to_string()
            }
            Error::ProcessNotRegistered { .. } | Error::NoPidAvailable { .. } => {
                "Process not found. It may have already terminated.".to_string()
            }

            // Command errors
            Error::CommandNotFound { command } => {
                format!(
                    "Command '{}' not found. Please check if it's installed and in PATH.",
                    command
                )
            }
            Error::CommandValidationFailed { reason, .. } => {
                format!("Command blocked: {}", reason)
            }
            Error::CommandTimeout { .. } => {
                "Command timed out. You can adjust timeout settings in configuration.".to_string()
            }
            Error::EmptyCommand => "Command cannot be empty.".to_string(),
            Error::NoPreviousCommand => "No previous command in history.".to_string(),

            // Configuration errors
            Error::ConfigLoadFailed { .. }
            | Error::ConfigSaveFailed { .. }
            | Error::ConfigWatchFailed { .. }
            | Error::ConfigNotFound
            | Error::ConfigValidationFailed { .. }
            | Error::ConfigSerializationFailed { .. }
            | Error::ConfigParseFailed { .. } => {
                format!("Configuration issue: {}. Using default settings.", error)
            }
            Error::ShellConfigNotFound { .. } => {
                "Shell configuration not found. Using defaults.".to_string()
            }
            Error::ThemeNotFound { theme_name } => {
                format!("Theme '{}' not found. Using default theme.", theme_name)
            }
            Error::ThemeAlreadyExists { .. } => "Theme already exists.".to_string(),
            Error::CannotRemoveBuiltInTheme { .. } => "Cannot remove built-in theme.".to_string(),
            Error::ThemeExportFailed { .. } | Error::ThemeImportFailed { .. } => {
                "Theme operation failed.".to_string()
            }
            Error::UnknownComponent { .. } | Error::UnknownColorScheme { .. } => {
                "Invalid theme component or scheme.".to_string()
            }

            // Terminal errors
            Error::NoPtyHandleAvailable => {
                "No terminal session available. Try restarting.".to_string()
            }
            Error::OutputBufferFull { .. } => {
                "Output buffer full. Command output was truncated.".to_string()
            }
            Error::Toml(e) => {
                format!("Configuration file error: {}. Using default settings.", e)
            }
            Error::Serde(e) => {
                format!("Data format error: {}. Please check your configuration.", e)
            }
            Error::Regex(e) => {
                format!("Pattern error: {}. Please check your syntax.", e)
            }
            Error::Io(e) => {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    "Permission denied. Please check file permissions.".to_string()
                } else if e.kind() == std::io::ErrorKind::NotFound {
                    "File or command not found. Please check the path.".to_string()
                } else {
                    format!("I/O error: {}. Please try again.", e)
                }
            }
            Error::Other(msg) => {
                // Try to make generic errors more helpful
                if msg.contains("not found") {
                    format!("Not found: {}. Please check your input.", msg)
                } else if msg.contains("parse") || msg.contains("syntax") {
                    format!("Syntax error: {}. Please check your command.", msg)
                } else {
                    format!("Error: {}. If this persists, please report it.", msg)
                }
            }
        }
    }

    pub(super) fn shutdown(&mut self) {
        info!("MosaicTerm application shutting down");
        self.save_session_layout();
        if let Some(terminal) = self.pane.terminal.take() {
            executor::block_on(terminal.close());
        }
        self.pane_tree.for_each_pane_mut(|pane| {
            if let Some(terminal) = pane.session.terminal.take() {
                executor::block_on(terminal.close());
            }
        });
    }
}

impl MosaicTermApp {
    /// Compute a ghost completion suggestion for the current input.
    /// Returns the full suggested text (including what's already typed).
    fn compute_ghost_completion(&mut self, input: &str) -> Option<String> {
        if self.is_persistent_remote() {
            return None;
        }

        if input.is_empty() {
            return None;
        }

        let working_dir = self
            .pane
            .terminal
            .as_ref()
            .map(|t| t.get_working_directory().to_path_buf())
            .unwrap_or_else(|| {
                std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"))
            });

        if let Ok(result) = self
            .completion_provider
            .get_completions(input, &working_dir)
        {
            if let Some(first) = result.suggestions.first() {
                let parts: Vec<&str> = input.rsplitn(2, char::is_whitespace).collect();
                if parts.len() == 2 {
                    let prefix = parts[1];
                    let suggested = format!("{} {}", prefix, first.text);
                    if suggested != input && suggested.starts_with(input) {
                        return Some(suggested);
                    }
                } else if first.text.starts_with(input) && first.text != input {
                    return Some(first.text.clone());
                }
            }
        }
        None
    }

    /// Handle tab key press for completions
    fn handle_tab_completion(&mut self, input: &str, input_rect: egui::Rect) {
        if self.is_persistent_remote() {
            return;
        }

        let now = std::time::Instant::now();

        // Check if this is a double-tab (within 500ms)
        let is_double_tab = self
            .state_manager
            .last_tab_press()
            .map(|last| now.duration_since(last).as_millis() < 500)
            .unwrap_or(false);

        debug!(
            "Tab pressed! Input: '{}', Double-tab: {}",
            input, is_double_tab
        );

        self.state_manager.set_last_tab_press(Some(now));

        // Show completions on double-tab
        if is_double_tab {
            let working_dir = self
                .pane
                .terminal
                .as_ref()
                .map(|t| t.get_working_directory().to_path_buf())
                .unwrap_or_else(|| {
                    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"))
                });

            debug!("Getting completions for '{}' in {:?}", input, working_dir);

            // Get completions
            if let Ok(result) = self
                .completion_provider
                .get_completions(input, &working_dir)
            {
                debug!("Got {} completions", result.len());
                if result.len() == 1 {
                    // Only one match - auto-complete it
                    let completion = &result.suggestions[0];
                    self.apply_completion(&completion.text);
                    self.state_manager.set_completion_just_applied(true);
                    debug!("Auto-completed single match: {}", completion.text);
                } else if !result.is_empty() {
                    // Multiple matches - show popup
                    let popup_pos = egui::pos2(input_rect.left(), input_rect.bottom() + 5.0);
                    self.completion_popup.show(result, popup_pos);
                    debug!("Showing completion popup at {:?}", popup_pos);
                } else {
                    debug!("No completions found");
                }
            } else {
                warn!("Failed to get completions");
            }
        }
        // First tab does nothing - wait for double-tab
    }

    /// Apply a completion to the input
    fn apply_completion(&mut self, completion: &str) {
        let current_input = self.pane.input_prompt.current_input();
        let parts: Vec<&str> = current_input.split_whitespace().collect();

        let new_input = if parts.len() <= 1 {
            // Completing command - add space after
            format!("{} ", completion)
        } else {
            // Completing argument (path) - append to existing path
            let last_part = parts.last().unwrap_or(&"");

            // Find where the last path component starts
            // Handle cases like "cd Desktop/Do" -> "cd Desktop/Documents/"
            let last_slash_pos = last_part.rfind('/');
            let prefix = if let Some(pos) = last_slash_pos {
                &last_part[..=pos]
            } else {
                ""
            };

            // Build the new last part by combining prefix and completion
            let new_last_part = if prefix.is_empty() {
                completion.to_string()
            } else {
                format!("{}{}", prefix, completion)
            };

            // Replace the last part with the completed version
            let mut new_parts = parts[..parts.len() - 1].to_vec();
            new_parts.push(&new_last_part);

            // Don't add space after directories to allow continuing to tab through subdirs
            new_parts.join(" ")
        };

        self.pane.input_prompt.set_input(new_input);
    }

    fn activate_pane(&mut self, id: &str) {
        let previous = self.pane_tree.active_id().to_string();
        if id != previous {
            self.pane_tree.set_active(id);
            self.switch_pane_session(&previous);
        }
    }

    fn switch_pane_session(&mut self, previous: &str) {
        if let Some(pane) = self.pane_tree.find_pane_mut(previous) {
            pane.session = std::mem::take(&mut self.pane);
        }
        let active = self.pane_tree.active_pane_mut().expect("active pane");
        self.pane = std::mem::take(&mut active.session);
        self.state_manager
            .set_active_session(active.session_id.clone());
        self.state_manager
            .set_terminal_ready(self.pane.terminal.is_some());
        self.state_manager
            .set_status_message(self.pane.status_message.clone());
        if self.pane.initializing {
            self.start_loading("Starting shell...");
        } else {
            self.stop_loading();
        }
        self.update_prompt();
        self.pane_focus_requested = true;
        self.ghost_completion = None;
        self.completion_popup.hide();
        self.history_search_active = false;
    }

    fn resize_session(pty_manager: &PtyManager, session: &mut PaneSession, size: (u16, u16)) {
        if session.pty_size == Some(size) {
            return;
        }
        let Some(terminal) = session.terminal.as_mut() else {
            return;
        };
        let Some(handle) = terminal.pty_handle() else {
            return;
        };
        let (rows, cols) = size;
        match executor::block_on(pty_manager.resize_pty(handle, rows, cols)) {
            Ok(()) => {
                session.pty_size = Some(size);
                terminal.resize(usize::from(rows), usize::from(cols));
            }
            Err(error) => warn!("Failed to resize PTY: {error}"),
        }
    }

    fn resize_pane(&mut self, pane_id: &str, size: (u16, u16)) {
        let session = if self.pane_tree.active_id() == pane_id {
            &mut self.pane
        } else if let Some(pane) = self.pane_tree.find_pane_mut(pane_id) {
            &mut pane.session
        } else {
            return;
        };
        if !session.tui_overlay.is_active() {
            Self::resize_session(&self.pty_manager, session, size);
        }
    }

    fn close_terminal(&self, terminal: Box<Terminal>) {
        if let Err(error) = self.async_tx.send(AsyncRequest::CloseTerminal(terminal)) {
            if let AsyncRequest::CloseTerminal(terminal) = error.0 {
                executor::block_on(terminal.close());
            }
        }
    }

    /// Install the completed launch in the pane that requested it.
    fn poll_async_results(&mut self) -> bool {
        let mut changed = false;
        while let Ok(result) = self.async_rx.try_recv() {
            changed = true;
            match result {
                AsyncResult::ShellStarted { pane_id, result } => {
                    let active = pane_id == self.pane_tree.active_id();
                    let Some(pane) = self.pane_tree.find_pane_mut(&pane_id) else {
                        if let Ok(started) = result {
                            self.close_terminal(started.terminal);
                        }
                        continue;
                    };
                    let session = if active {
                        &mut self.pane
                    } else {
                        &mut pane.session
                    };
                    session.initializing = false;
                    let mut snapshot = None;
                    let old_terminal = match result {
                        Ok(started) => {
                            let terminal = started.terminal;
                            snapshot = started.snapshot;
                            if let Some(state) =
                                self.state_manager.get_session_mut(&pane.session_id)
                            {
                                state.working_directory =
                                    terminal.get_working_directory().to_path_buf();
                                state.shell_type = terminal.detected_shell();
                                state.pty_handle_id =
                                    terminal.pty_handle().map(|handle| handle.id.clone());
                            }
                            session.status_message = None;
                            session.pty_size = None;
                            session.shell_markers_ready = false;
                            // Wait for the first real prompt before recording command output.
                            // A shell that bypasses its startup hook can still use prompt detection.
                            session.shell_startup_deadline =
                                terminal.shell_integration().map(|_| {
                                    std::time::Instant::now() + std::time::Duration::from_secs(5)
                                });
                            session.reported_cwd = None;
                            session.terminal_events = TerminalEventParser::default();
                            session.program_statuses.clear();
                            session.terminal.replace(terminal)
                        }
                        Err(error) => {
                            session.status_message =
                                Some(format!("Failed to start shell: {error}"));
                            None
                        }
                    };
                    if let Some(terminal) = old_terminal {
                        self.close_terminal(terminal);
                    }
                    if let Some(snapshot) = snapshot {
                        self.apply_session_snapshot(&pane_id, snapshot);
                        self.save_session_layout();
                    }
                    if active {
                        self.stop_loading();
                        self.state_manager
                            .set_terminal_ready(self.pane.terminal.is_some());
                        self.state_manager
                            .set_status_message(self.pane.status_message.clone());
                        self.update_contexts();
                        self.update_prompt();
                    }
                }
                AsyncResult::SessionsListed(result) => self.finish_session_listing(result),
                AsyncResult::SessionEnded { session, result } => {
                    self.finish_session_end(&session, result)
                }
                AsyncResult::InterruptSent {
                    pane_id,
                    result: Err(error),
                } => {
                    let message = Some(format!("Failed to interrupt command: {error}"));
                    if pane_id == self.pane_tree.active_id() {
                        self.set_status_message(message);
                    } else if let Some(pane) = self.pane_tree.find_pane_mut(&pane_id) {
                        pane.session.status_message = message;
                    }
                }
                AsyncResult::InterruptSent { result: Ok(()), .. } => {}
            }
        }
        changed
    }

    fn poll_panes(&mut self) -> bool {
        let mut changed = self.poll_pane();
        let active_id = self.pane_tree.active_id().to_string();
        let active_session_id = self
            .pane_tree
            .active_pane()
            .expect("active pane")
            .session_id
            .clone();
        for id in self.pane_tree.all_pane_ids() {
            if id == active_id {
                continue;
            }
            let pane = self.pane_tree.find_pane_mut(&id).expect("pane in tree");
            if pane.session.terminal.is_none() {
                continue;
            }
            self.state_manager
                .set_active_session(pane.session_id.clone());
            std::mem::swap(&mut self.pane, &mut pane.session);
            changed |= self.poll_pane();
            let pane = self.pane_tree.find_pane_mut(&id).expect("pane in tree");
            std::mem::swap(&mut self.pane, &mut pane.session);
        }
        self.state_manager.set_active_session(active_session_id);
        self.state_manager
            .set_status_message(self.pane.status_message.clone());
        changed
    }

    fn poll_pane(&mut self) -> bool {
        let Some(handle) = self
            .pane
            .terminal
            .as_ref()
            .and_then(|terminal| terminal.pty_handle())
            .cloned()
        else {
            return false;
        };

        let mut changed = false;
        let before_command = self.pane.pending_block.is_some();
        let before_prompt = self.pane.awaiting_shell_prompt();
        // Bound per-frame work so a noisy process cannot starve other panes or the UI.
        for _ in 0..64 {
            match executor::block_on(self.pty_manager.try_read_output_now(&handle)) {
                Ok(data) if data.is_empty() => break,
                Ok(data) => {
                    self.process_pane_output(data);
                    changed = true;
                }
                Err(
                    mosaicterm::error::Error::PtyStreamDisconnected
                    | mosaicterm::error::Error::PtyStreamsNotFound { .. },
                ) => {
                    let persistent = self.pane.persistent.is_some();
                    self.flush_pane_output();
                    if !persistent {
                        let exit_code = executor::block_on(self.pty_manager.exit_code(&handle));
                        self.finish_pending_block(exit_code, true);
                    }
                    self.end_ssh_session();
                    self.pane.program_statuses.clear();
                    if self.pane.tui_overlay.is_active() {
                        self.pane.tui_overlay.mark_exited();
                    }
                    if let Some(terminal) = self.pane.terminal.take() {
                        self.close_terminal(terminal);
                    }
                    if let Some(session) = self.state_manager.active_session_mut() {
                        session.pty_handle_id = None;
                    }
                    self.set_status_message(Some(if persistent {
                        "Disconnected. Reconnect from Sessions".to_string()
                    } else {
                        "Shell closed".to_string()
                    }));
                    return true;
                }
                Err(error) => {
                    warn!("Could not read pane output: {error}");
                    return changed;
                }
            }
        }

        if self.pane.pending_block.is_some()
            && !self.integrated_shell_ready()
            && !self.pane.ssh_session_active
        {
            if let Some(pid) = handle.pid {
                let busy = mosaicterm::pty::shell_state::has_foreground_children(pid);
                if std::mem::replace(&mut self.pane.shell_had_children, busy) && !busy {
                    self.flush_pane_output();
                    let exit_code = self.fallback_exit_code();
                    self.finish_pending_block(exit_code, false);
                    self.sync_shell_state();
                }
            }
        }

        self.check_command_timeout(&handle);
        changed
            || before_command != self.pane.pending_block.is_some()
            || before_prompt != self.pane.awaiting_shell_prompt()
    }

    fn integrated_shell_ready(&self) -> bool {
        self.pane.shell_markers_ready
    }

    fn accepts_shell_mark(&self, mark: &ShellMark) -> bool {
        match self
            .pane
            .terminal
            .as_ref()
            .and_then(|terminal| terminal.shell_integration())
        {
            Some(integration) => mark.token.as_deref() == Some(integration.token()),
            None => self.pane.ssh_session_command.is_none(),
        }
    }

    fn process_pane_output(&mut self, data: Vec<u8>) {
        let marks = self.pane.terminal_events.observe(&data);
        if marks.is_empty() {
            self.process_pane_output_chunk(data, false);
            return;
        }

        let mut start = 0;
        for (end, event) in marks {
            let completes_command = matches!(&event, TerminalEvent::Shell(mark)
                if matches!(mark.kind, ShellMarkKind::Finished(_)) && self.accepts_shell_mark(mark));
            self.process_pane_output_chunk(data[start..end].to_vec(), completes_command);
            self.apply_terminal_event(event);
            start = end;
        }
        if start < data.len() {
            self.process_pane_output_chunk(data[start..].to_vec(), false);
        }
    }

    fn apply_terminal_event(&mut self, event: TerminalEvent) {
        match event {
            TerminalEvent::Reset => self.pane.program_statuses.clear(),
            TerminalEvent::Program(ProgramEvent::Query) => {
                if let Some(handle) = self
                    .pane
                    .terminal
                    .as_ref()
                    .and_then(|terminal| terminal.pty_handle())
                {
                    let _ = executor::block_on(self.pty_manager.send_input(handle, FEATURE_REPLY));
                }
            }
            TerminalEvent::Program(event) => self.pane.program_statuses.apply(event),
            TerminalEvent::Directory(path) => {
                if self.pane.ssh_session_command.is_none() {
                    self.pane.reported_cwd = Some(path);
                    if self.pane.pending_block.is_none() {
                        self.sync_shell_state();
                    }
                }
            }
            TerminalEvent::Shell(mark) => {
                if matches!(mark.kind, ShellMarkKind::Prompt) {
                    self.pane.program_statuses.prompt_started();
                }
                if !self.accepts_shell_mark(&mark) {
                    return;
                }
                let first_marker = !self.pane.shell_markers_ready;
                self.pane.shell_markers_ready = true;
                self.pane.shell_startup_deadline = None;
                match mark.kind {
                    ShellMarkKind::Finished(code) => {
                        self.finish_pending_block(code, false);
                        self.end_ssh_session();
                        self.pane.ssh_session_command = None;
                        self.sync_shell_state();
                    }
                    ShellMarkKind::Prompt if first_marker => self.sync_shell_state(),
                    _ => {}
                }
            }
        }
    }

    fn process_pane_output_chunk(&mut self, data: Vec<u8>, completed: bool) {
        if self.pane.terminal.is_none() {
            return;
        }

        if self.pane.tui_overlay.is_active() {
            self.pane.tui_overlay.add_raw_output(&data);
            let reply = self.pane.tui_overlay.take_pty_replies();
            if !reply.is_empty() {
                if let Some(handle) = self
                    .pane
                    .terminal
                    .as_ref()
                    .and_then(|terminal| terminal.pty_handle())
                {
                    let _ = executor::block_on(self.pty_manager.send_input(handle, &reply));
                }
            }
            if completed {
                self.pane.tui_overlay.mark_exited();
                // Preserve whatever was drawn on screen (for example the error
                // from a TUI command that isn't installed, or the final frame
                // of a short-lived fullscreen app).
                let screen = self.pane.tui_overlay.screen_text();
                self.remove_live_partial_line();
                if !screen.is_empty() {
                    let lines = screen
                        .lines()
                        .map(|line| mosaicterm::models::OutputLine::new(line.to_string()))
                        .collect();
                    self.append_output_lines(lines);
                }
            } else if !self.integrated_shell_ready() {
                if data.windows(8).any(|window| window == b"\x1b[?1049h")
                    || data.windows(6).any(|window| window == b"\x1b[?47h")
                {
                    self.pane.tui_overlay.note_alt_screen_enter();
                }
                if !self.pane.tui_overlay.in_grace_period()
                    && self.pane.tui_overlay.saw_alt_screen()
                    && (data.windows(8).any(|window| window == b"\x1b[?1049l")
                        || data.windows(6).any(|window| window == b"\x1b[?47l"))
                {
                    self.finish_pending_block(None, false);
                    self.pane.tui_overlay.mark_exited();
                }
            }
        } else {
            let text = String::from_utf8_lossy(&data);
            if !completed && self.handle_ssh_authentication(&text) {
                return;
            }
            let remote_prompt = if completed || self.pane.ssh_session_command.is_none() {
                None
            } else {
                // Detect from the accumulated buffer so prompts split across
                // PTY reads (common with ssh and container exec) are still seen.
                Self::detect_remote_prompt_static(&self.pane.ssh_prompt_buffer)
            };
            let remote_closed = self.pane.ssh_session_active
                && (Self::detect_ssh_session_end_static(&text)
                    || remote_prompt.as_ref().is_some_and(|prompt| {
                        Self::is_local_prompt_static(self.pane.ssh_remote_prompt.as_ref(), prompt)
                    }));
            if text.contains("\x1b[2J") {
                let pending = self.pane.pending_block.as_deref();
                if let Some(history) = self.state_manager.command_history_mut() {
                    history.retain(|block| Some(block.id.as_str()) == pending);
                    self.pane.clear_pending_block = history
                        .last()
                        .is_some_and(|block| block.command.trim() == "clear");
                }
            }

            let fallback = !self.integrated_shell_ready();
            let terminal = self
                .pane
                .terminal
                .as_mut()
                .expect("output belongs to a terminal");
            let mut lines = terminal
                .process_block_output(data, completed)
                .unwrap_or_default();
            let mut saw_prompt = false;
            let is_prompt = |text: &str| {
                let trimmed = text.trim();
                let remote_match = !trimmed.is_empty()
                    && remote_prompt.as_ref().is_some_and(|prompt| {
                        let prompt = prompt.trim();
                        let alnum_count = trimmed.chars().filter(|c| c.is_alphanumeric()).count();
                        trimmed == prompt
                            // Any part of a multi-line prompt (context, path, glyph).
                            || prompt.split_whitespace().any(|part| part == trimmed)
                            // Multi-line prompt context line (e.g. user@host:~/dir).
                            || (prompt.starts_with(trimmed)
                                && trimmed.contains('@')
                                && (trimmed.contains(':') || trimmed.contains('/')))
                            // Final prompt glyph/line (e.g. ❯ or $).
                            || (prompt.ends_with(trimmed) && alnum_count <= 2)
                    });
                remote_match || fallback && terminal.is_shell_prompt(text)
            };
            while lines.last().is_some_and(|line| is_prompt(&line.text)) {
                lines.pop();
                saw_prompt = true;
            }
            if terminal.peek_partial_line().is_some_and(is_prompt) {
                terminal.clear_pending_output();
                saw_prompt = true;
            }
            self.remove_live_partial_line();
            self.append_output_lines(lines);

            if remote_closed {
                // Integrated shells will report the local ssh command's status.
                self.end_ssh_session();
            } else if let Some(prompt) = remote_prompt {
                self.pane.ssh_session_active = true;
                self.pane.ssh_remote_prompt = Some(prompt);
                self.pane.ssh_prompt_buffer.clear();
                self.finish_pending_block(None, false);
                self.update_prompt();
            } else if saw_prompt {
                let exit_code = self.fallback_exit_code();
                self.finish_pending_block(exit_code, false);
                self.sync_shell_state();
            }

            // Show output that hasn't been terminated by a newline yet while
            // the command is still running (progress meters, interactive
            // prompts, slow printers, etc.).
            if !completed && !self.pane.ssh_session_active && self.pane.pending_block.is_some() {
                let partial = self
                    .pane
                    .terminal
                    .as_ref()
                    .and_then(|terminal| terminal.peek_partial_line())
                    .map(str::to_owned);
                if let Some(partial) = partial {
                    self.append_live_partial_line(partial);
                }
            }
        }
    }

    /// Returns true when the output was consumed by the authentication overlay.
    fn handle_ssh_authentication(&mut self, text: &str) -> bool {
        if self.pane.ssh_session_command.is_none() {
            return false;
        }

        self.pane.ssh_prompt_buffer.push_str(text);
        trim_output_tail(&mut self.pane.ssh_prompt_buffer);
        if !self.pane.ssh_prompt_overlay.is_active() {
            if let Some((prompt_type, message)) =
                mosaicterm::ui::SshPromptOverlay::detect_ssh_prompt(&self.pane.ssh_prompt_buffer)
            {
                self.pane.ssh_prompt_overlay.show(prompt_type, message);
                self.pane.ssh_prompt_buffer.clear();
                return true;
            }
        }

        false
    }

    fn flush_pane_output(&mut self) {
        if let Some(terminal) = self.pane.terminal.as_mut() {
            let lines = terminal.flush_output();
            self.remove_live_partial_line();
            self.append_output_lines(lines);
        }
    }

    /// Remove the temporary live partial output line from the pending block.
    fn remove_live_partial_line(&mut self) {
        let Some(partial) = self.pane.live_partial_line.take() else {
            return;
        };
        let Some(pending) = self.pane.pending_block.as_deref() else {
            return;
        };
        if let Some(block) = self
            .state_manager
            .command_history_mut()
            .and_then(|history| history.iter_mut().rev().find(|block| block.id == pending))
        {
            if block.output.last().is_some_and(|line| line.text == partial) {
                block.output.pop();
                let stats = self.state_manager.statistics_mut();
                stats.total_output_lines = stats.total_output_lines.saturating_sub(1);
            }
        }
    }

    /// Append (or replace) the currently displayed partial output line.
    fn append_live_partial_line(&mut self, mut text: String) {
        let Some(pending) = self.pane.pending_block.clone() else {
            return;
        };
        truncate_output_line(&mut text);
        let Some(block) = self
            .state_manager
            .command_history_mut()
            .and_then(|history| history.iter_mut().rev().find(|block| block.id == pending))
        else {
            return;
        };
        block.add_output_line(mosaicterm::models::OutputLine::new(text.clone()));
        self.state_manager.statistics_mut().total_output_lines += 1;
        self.pane.live_partial_line = Some(text);
    }

    fn append_output_lines(&mut self, mut lines: Vec<mosaicterm::models::OutputLine>) {
        let Some(pending) = self.pane.pending_block.as_deref() else {
            return;
        };
        let block = self
            .state_manager
            .command_history_mut()
            .and_then(|history| history.iter_mut().rev().find(|block| block.id == pending));
        let Some(block) = block else {
            return;
        };

        if !lines.is_empty()
            && std::mem::take(&mut self.pane.expect_command_echo)
            && lines[0].text.trim() == block.command.trim()
        {
            lines.remove(0);
        }
        for line in &mut lines {
            truncate_output_line(&mut line.text);
        }
        let count = lines.len();
        block.add_output_lines(lines);
        if block.output.len() > MAX_OUTPUT_LINES_PER_COMMAND {
            let removed = block.output.len() - MAX_OUTPUT_LINES_PER_COMMAND + 1000;
            block.output.drain(0..removed);
            block.output.insert(
                0,
                mosaicterm::models::OutputLine::new(format!(
                    "... [truncated {removed} lines due to size limit] ..."
                )),
            );
        }
        self.state_manager.statistics_mut().total_output_lines += count;
    }

    fn fallback_exit_code(&self) -> Option<i32> {
        let pending = self.pane.pending_block.as_deref()?;
        let block = self
            .state_manager
            .get_command_history()
            .iter()
            .rev()
            .find(|block| block.id == pending)?;
        block.output.iter().find_map(|line| {
            let text = line.text.to_ascii_lowercase();
            if text.contains("command not found")
                || text.contains("no such file or directory")
                || text.contains("is not recognized")
            {
                Some(127)
            } else if text.contains("permission denied") || text.ends_with("is a directory") {
                Some(126)
            } else if text.contains("syntax error") {
                Some(2)
            } else {
                None
            }
        })
    }

    fn finish_pending_block(&mut self, exit_code: Option<i32>, shell_closed: bool) {
        let Some(id) = self.pane.pending_block.take() else {
            return;
        };
        let elapsed = self
            .state_manager
            .last_command_time()
            .map(|time| time.elapsed())
            .unwrap_or_default();
        self.state_manager.clear_last_command_time();
        self.pane.expect_command_echo = false;
        self.pane.shell_had_children = false;
        self.pane.live_partial_line = None;
        let interrupted = std::mem::take(&mut self.pane.interrupted);
        self.set_status_message(None);

        if let Some(history) = self.state_manager.command_history_mut() {
            if std::mem::take(&mut self.pane.clear_pending_block) {
                history.retain(|block| block.id != id);
            }
            if let Some(block) = history.iter_mut().rev().find(|block| block.id == id) {
                if !matches!(
                    block.status,
                    ExecutionStatus::Running | ExecutionStatus::TuiMode
                ) {
                    block.exit_code = exit_code;
                    return;
                }
                if interrupted && matches!(exit_code, None | Some(130)) {
                    block.mark_cancelled();
                    block.exit_code = exit_code;
                    block.execution_time = Some(elapsed);
                } else if let Some(code) = exit_code {
                    block.mark_completed_with_code(elapsed, code);
                } else {
                    block.status = if shell_closed {
                        ExecutionStatus::Failed
                    } else {
                        ExecutionStatus::Completed
                    };
                    block.execution_time = Some(elapsed);
                }
                if !self.window_has_focus && elapsed.as_secs() >= 10 {
                    let command = &block.command;
                    let short = command.floor_char_boundary(40);
                    let suffix = if short < command.len() { "..." } else { "" };
                    let status = if block.status == ExecutionStatus::Completed {
                        "completed"
                    } else {
                        "failed"
                    };
                    send_system_notification(
                        "MosaicTerm",
                        &format!(
                            "Command {status} ({}s): {}{suffix}",
                            elapsed.as_secs(),
                            &command[..short]
                        ),
                    );
                }
            }
        }
    }

    fn check_command_timeout(&mut self, handle: &PtyHandle) {
        let Some(elapsed) = self
            .state_manager
            .last_command_time()
            .map(|time| time.elapsed())
        else {
            return;
        };
        let Some(id) = self.pane.pending_block.as_deref() else {
            return;
        };
        let config = &self.runtime_config.config().terminal.timeout;
        let Some(block) = self
            .state_manager
            .get_command_history()
            .iter()
            .rev()
            .find(|block| block.id == id)
        else {
            return;
        };
        let interactive = self.is_interactive_command(&block.command)
            || self.is_ssh_command(&block.command)
            || block.status == ExecutionStatus::TuiMode
            || [" | ", " > ", " >> "]
                .iter()
                .any(|separator| block.command.contains(separator));
        let seconds = if interactive {
            config.interactive_command_timeout_secs
        } else {
            config.regular_command_timeout_secs
        };
        if seconds == 0 || elapsed.as_secs() < seconds {
            return;
        }
        let kill_on_timeout = config.kill_on_timeout && !self.pane.ssh_session_active;
        let id = id.to_string();
        self.state_manager.clear_last_command_time();
        self.state_manager.add_output_line(
            &id,
            mosaicterm::models::OutputLine::new(format!(
                "[Timeout: Command exceeded {seconds}s limit]"
            )),
        );
        self.state_manager
            .update_command_block_status(&id, ExecutionStatus::Failed);
        if kill_on_timeout {
            let _ = executor::block_on(self.pty_manager.send_input(handle, &[3]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_creation() {
        let app = MosaicTermApp::new();
        assert!(app.pane.terminal.is_none()); // Terminal starts as None
        assert!(!app.state_manager.is_terminal_ready());
        assert!(app.state_manager.get_command_history().is_empty());
    }

    #[test]
    fn test_app_state() {
        // AppState is deprecated - state is now managed through StateManager
        let app = MosaicTermApp::new();
        assert_eq!(app.state_manager.app_state().status_message, None);
    }

    #[test]
    fn test_status_message() {
        let mut app = MosaicTermApp::new();
        app.set_status_message(Some("Test message".to_string()));
        assert_eq!(
            app.state_manager.app_state().status_message,
            Some("Test message".to_string())
        );

        app.set_status_message(None);
        assert!(app.state_manager.app_state().status_message.is_none());
    }
    #[test]
    fn output_caps_keep_utf8_character_boundaries() {
        let mut prompt = format!("é{}", "x".repeat(2047));
        trim_output_tail(&mut prompt);
        assert_eq!(prompt, "x".repeat(2047));

        let mut line = format!("{}éending", "x".repeat(MAX_LINE_LENGTH - 1));
        truncate_output_line(&mut line);
        assert_eq!(
            line,
            format!("{}... [truncated]", "x".repeat(MAX_LINE_LENGTH - 1))
        );
    }

    #[cfg(unix)]
    fn poll_until(app: &mut MosaicTermApp, mut done: impl FnMut(&mut MosaicTermApp) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !done(&mut *app) {
            app.poll_async_results();
            app.poll_panes();
            assert!(
                std::time::Instant::now() < deadline,
                "timed out: {:?}",
                app.pane.status_message
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[cfg(unix)]
    fn run_command(app: &mut MosaicTermApp, command: &str) {
        assert!(app.can_submit_command());
        executor::block_on(app.handle_command_input(command.to_string())).unwrap();
        poll_until(app, |app| app.pane.pending_block.is_none());
    }

    /// Output lines the shell printed for `command`, ignoring the echoed command and the
    /// "default interactive shell is now zsh" notice macOS bash prints on startup.
    #[cfg(unix)]
    fn command_output(lines: &[mosaicterm::models::OutputLine], command: &str) -> Vec<String> {
        const BANNER: [&str; 2] = [
            "The default interactive shell is now zsh",
            "To update your account to use zsh",
        ];
        lines
            .iter()
            .map(|line| line.text.trim().to_string())
            .filter(|text| {
                !text.is_empty()
                    && text != command
                    && !text.contains("support.apple.com/kb/HT208050")
                    && !BANNER.iter().any(|banner| text.starts_with(banner))
            })
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn partial_output_is_visible_while_command_runs() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = MosaicTermApp::new();
        app.history_manager =
            mosaicterm::history::HistoryManager::with_path(dir.path().join("history")).unwrap();
        let config = &mut app.runtime_config.config_mut().terminal;
        config.shell_path = PathBuf::from("bash");
        config.shell_args = vec!["--noprofile".into(), "--noediting".into()];
        app.request_shell(dir.path().to_path_buf());
        poll_until(&mut app, |app| {
            app.can_submit_command() && app.integrated_shell_ready()
        });

        let command = "printf 'partial'; sleep 0.5";
        executor::block_on(app.handle_command_input(command.into())).unwrap();
        poll_until(&mut app, |app| {
            app.state_manager
                .get_command_history()
                .last()
                .is_some_and(|block| block.output.iter().any(|line| line.text == "partial"))
        });
        assert!(
            app.pane.pending_block.is_some(),
            "partial output should be visible before the command completes"
        );

        poll_until(&mut app, |app| app.pane.pending_block.is_none());
        let block = app.state_manager.get_command_history().last().unwrap();
        assert_eq!(command_output(&block.output, command), ["partial"]);
        executor::block_on(app.pane.terminal.take().unwrap().close());
    }

    #[cfg(unix)]
    #[test]
    fn failed_tui_command_keeps_error_output() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = MosaicTermApp::new();
        app.history_manager =
            mosaicterm::history::HistoryManager::with_path(dir.path().join("history")).unwrap();
        {
            let config = &mut app.runtime_config.config_mut().terminal;
            config.shell_path = PathBuf::from("bash");
            config.shell_args = vec!["--noprofile".into(), "--noediting".into()];
        }
        app.runtime_config
            .config_mut()
            .tui_apps
            .fullscreen_commands
            .push("mosaicterm_missing_tui".into());
        app.request_shell(dir.path().to_path_buf());
        poll_until(&mut app, |app| {
            app.can_submit_command() && app.integrated_shell_ready()
        });

        run_command(&mut app, "mosaicterm_missing_tui");
        let block = app.state_manager.get_command_history().last().unwrap();
        assert_eq!(block.status, ExecutionStatus::Failed);
        assert!(
            !block.output.is_empty(),
            "error output from a failed TUI command should be preserved"
        );
        executor::block_on(app.pane.terminal.take().unwrap().close());
    }

    #[cfg(unix)]
    #[test]
    fn prompt_commands_keep_shell_syntax_and_panes_keep_separate_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let subdir = dir.path().join("name with space");
        std::fs::create_dir(&subdir).unwrap();
        let mut app = MosaicTermApp::new();
        app.history_manager =
            mosaicterm::history::HistoryManager::with_path(dir.path().join("history")).unwrap();
        let config = &mut app.runtime_config.config_mut().terminal;
        config.shell_path = PathBuf::from("bash");
        config.shell_args = vec!["--noprofile".into(), "--noediting".into()];
        app.request_shell(dir.path().to_path_buf());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.pane.terminal.is_none() {
            app.poll_async_results();
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                app.pane.status_message
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        app.process_pane_output(b"startup output ending with a prompt-like $ ".to_vec());
        assert!(
            !app.can_submit_command(),
            "the shell has not sent its first prompt marker"
        );
        poll_until(&mut app, |app| app.can_submit_command());
        assert!(app.pane.shell_markers_ready);

        run_command(&mut app, "echo 'a b' | wc -w");
        let block = app.state_manager.get_command_history().last().unwrap();
        assert_eq!(block.exit_code, Some(0));
        assert_eq!(command_output(&block.output, "echo 'a b' | wc -w"), ["2"]);
        run_command(&mut app, "cd 'name with space'");
        let cwd = app.pane.terminal.as_ref().unwrap().get_working_directory();
        assert_eq!(cwd.canonicalize().unwrap(), subdir.canonicalize().unwrap());
        run_command(&mut app, "false");
        assert_eq!(
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .exit_code,
            Some(1)
        );
        run_command(
            &mut app,
            "alias echo='printf \"alias:%s\"'; LOCAL_VALUE=kept",
        );
        run_command(&mut app, "echo \"$LOCAL_VALUE\" > redirected");
        assert_eq!(
            std::fs::read_to_string(subdir.join("redirected")).unwrap(),
            "alias:kept"
        );
        run_command(&mut app, "printf 'command not found\\n'");
        assert_eq!(
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .exit_code,
            Some(0)
        );

        executor::block_on(app.handle_command_input("printf 'started\\n'; sleep 30".into()))
            .unwrap();
        poll_until(&mut app, |app| {
            let block = app.state_manager.get_command_history().last().unwrap();
            block.output.iter().any(|line| line.text == "started")
        });
        app.handle_interrupt_command();
        poll_until(&mut app, |app| app.can_submit_command());
        assert_eq!(
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .status,
            ExecutionStatus::Cancelled
        );

        let first_pane = app.pane_tree.active_id().to_owned();
        let first_session = app.pane_tree.active_pane().unwrap().session_id.clone();
        let first_handle = app
            .pane
            .terminal
            .as_ref()
            .unwrap()
            .pty_handle()
            .unwrap()
            .id
            .clone();
        executor::block_on(app.handle_command_input(
            "printf '\\033]7501;state=working:app=build\\a'; read -r reply; printf original".into(),
        ))
        .unwrap();
        poll_until(&mut app, |app| {
            app.pane.program_statuses.display().is_some()
        });
        app.handle_split_right();
        poll_until(&mut app, |app| app.can_submit_command());
        assert_ne!(
            app.pane.terminal.as_ref().unwrap().pty_handle().unwrap().id,
            first_handle
        );
        assert!(app.state_manager.get_command_history().is_empty());
        run_command(&mut app, "printf '%s' \"$LOCAL_VALUE\"");
        let output = &app
            .state_manager
            .get_command_history()
            .last()
            .unwrap()
            .output;
        assert!(command_output(output, "printf '%s' \"$LOCAL_VALUE\"").is_empty());
        let second_pane = app.pane_tree.active_id().to_owned();
        app.resize_pane(&first_pane, (23, 68));
        app.resize_pane(&second_pane, (37, 106));
        run_command(&mut app, "stty size");
        assert_eq!(
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .output[0]
                .text,
            "37 106"
        );

        run_command(
            &mut app,
            "printf '\\033]133;D;77\\a\\033]7501;state=error:app=task\\a'; true",
        );
        assert_eq!(
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .exit_code,
            Some(0)
        );
        assert_eq!(
            app.pane.program_statuses.display().unwrap().0,
            "task · Failed"
        );
        assert_eq!(
            app.pane_tree
                .find_pane(&first_pane)
                .unwrap()
                .session
                .program_statuses
                .display()
                .unwrap()
                .0,
            "build · Working"
        );

        app.activate_pane(&first_pane);
        executor::block_on(app.send_plain_input("continue")).unwrap();
        app.activate_pane(&second_pane);
        poll_until(&mut app, |app| {
            app.state_manager
                .get_session(&first_session)
                .unwrap()
                .command_history
                .last()
                .unwrap()
                .exit_code
                .is_some()
        });
        let background = app
            .state_manager
            .get_session(&first_session)
            .unwrap()
            .command_history
            .last()
            .unwrap();
        assert!(background.output.iter().any(|line| line.text == "original"));
        assert!(app
            .pane_tree
            .find_pane(&first_pane)
            .unwrap()
            .session
            .program_statuses
            .display()
            .is_none());
        app.handle_close_pane();
        assert_eq!(app.pane_tree.active_id(), first_pane);
        assert_eq!(
            app.pane.terminal.as_ref().unwrap().pty_handle().unwrap().id,
            first_handle
        );
        run_command(&mut app, "stty size");
        assert_eq!(
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .output[0]
                .text,
            "23 68"
        );
        poll_until(&mut app, |app| {
            executor::block_on(app.pty_manager.active_count()) == 1
        });
        executor::block_on(app.pane.terminal.take().unwrap().close());
    }
    #[cfg(unix)]
    #[test]
    fn persistent_layout_reattaches_two_live_shells_without_restarting_them() {
        if std::env::var_os("MOSAICTERM_TEST_PERSISTENCE").is_none() {
            return;
        }

        let root = tempfile::tempdir().unwrap();
        let layout_path = root.path().join("pane-layout.json");
        let mut app = MosaicTermApp::new();
        app.sessions.layout_path = Some(layout_path.clone());
        app.history_manager =
            mosaicterm::history::HistoryManager::with_path(root.path().join("history")).unwrap();
        let config = app.runtime_config.config_mut();
        config.session.persistence = true;
        config.session.auto_restore = true;
        config.terminal.shell_path = PathBuf::from("bash");
        config.terminal.shell_args.clear();
        config.terminal.working_directory = Some(root.path().to_path_buf());

        app.initialize_session_layout();
        poll_until(&mut app, |app| app.can_submit_command());
        run_command(
            &mut app,
            "mkdir pane-one; cd pane-one; printf 'one:%s\\n' \"$$\"",
        );
        let first_id = app.pane.persistent.clone().unwrap();
        let first_output = app
            .state_manager
            .get_command_history()
            .last()
            .unwrap()
            .output[0]
            .text
            .clone();
        executor::block_on(app.handle_command_input(
            "printf 'started\\n'; sleep 0.4; printf 'offline-output\\n'".into(),
        ))
        .unwrap();
        poll_until(&mut app, |app| {
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .output
                .iter()
                .any(|line| line.text == "started")
        });

        app.handle_split_right();
        poll_until(&mut app, |app| app.can_submit_command());
        run_command(
            &mut app,
            "mkdir ../pane-two; cd ../pane-two; printf 'two:%s\\n' \"$$\"",
        );
        let second_id = app.pane.persistent.clone().unwrap();
        let second_output = app
            .state_manager
            .get_command_history()
            .last()
            .unwrap()
            .output[0]
            .text
            .clone();
        app.shutdown();
        drop(app);

        let mut restored = MosaicTermApp::new();
        restored.sessions.layout_path = Some(layout_path);
        restored.history_manager =
            mosaicterm::history::HistoryManager::with_path(root.path().join("history")).unwrap();
        let config = restored.runtime_config.config_mut();
        config.session.persistence = true;
        config.session.auto_restore = true;
        config.terminal.shell_path = PathBuf::from("bash");
        config.terminal.shell_args.clear();
        std::thread::sleep(std::time::Duration::from_millis(500));
        restored.initialize_session_layout();
        poll_until(&mut restored, |app| app.can_submit_command());
        assert_eq!(restored.pane_tree.pane_count(), 2);
        assert_eq!(restored.pane.persistent.as_ref(), Some(&second_id));
        assert_eq!(
            restored
                .pane
                .terminal
                .as_ref()
                .unwrap()
                .get_working_directory(),
            root.path().join("pane-two")
        );
        run_command(&mut restored, "printf 'two:%s\\n' \"$$\"");
        assert_eq!(
            restored
                .state_manager
                .get_command_history()
                .last()
                .unwrap()
                .output[0]
                .text,
            second_output
        );

        restored.handle_navigate_pane(pane_tree::Direction::Left);
        poll_until(&mut restored, |app| app.can_submit_command());
        assert_eq!(restored.pane.persistent.as_ref(), Some(&first_id));
        assert_eq!(
            restored
                .pane
                .terminal
                .as_ref()
                .unwrap()
                .get_working_directory(),
            root.path().join("pane-one")
        );
        assert!(restored
            .state_manager
            .get_command_history()
            .iter()
            .flat_map(|block| block.output.iter())
            .any(|line| line.text == "offline-output"));
        run_command(&mut restored, "printf 'one:%s\\n' \"$$\"");
        assert_eq!(
            restored
                .state_manager
                .get_command_history()
                .last()
                .unwrap()
                .output[0]
                .text,
            first_output
        );
        restored.shutdown();
        first_id.end().unwrap();
        second_id.end().unwrap();
        let sessions = SessionHost::default().list().unwrap();
        assert!(!sessions.contains(&first_id) && !sessions.contains(&second_id));
    }
    #[cfg(unix)]
    #[test]
    fn ssh_reconnect_keeps_the_shell_and_recovers_the_exit_status() {
        let Some(host) = std::env::var_os("MOSAICTERM_TEST_SSH_HOST") else {
            return;
        };
        let drop_file = std::env::var_os("MOSAICTERM_TEST_SSH_DROP").unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut app = MosaicTermApp::new();
        app.history_manager =
            mosaicterm::history::HistoryManager::with_path(root.path().join("history")).unwrap();
        app.runtime_config.config_mut().session.persistence = true;
        let session = PersistentSession::new(SessionHost {
            ssh: Some(host.into_string().unwrap()),
        });
        app.launch_shell(
            root.path().to_path_buf(),
            ShellLaunch::Persistent {
                session: session.clone(),
                create: true,
            },
        );
        poll_until(&mut app, |app| app.can_submit_command());
        assert!(session.host.list().unwrap().contains(&session));

        run_command(
            &mut app,
            "mkdir -p mosaicterm-fixture; cd mosaicterm-fixture; printf 'shell:%s\\n' \"$$\"",
        );
        let pid = app
            .state_manager
            .get_command_history()
            .last()
            .unwrap()
            .output[0]
            .text
            .clone();
        executor::block_on(app.handle_command_input(
            "printf 'starting\\n'; sleep 0.6; printf 'finished offline\\n'; false".into(),
        ))
        .unwrap();
        poll_until(&mut app, |app| {
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .output
                .iter()
                .any(|line| line.text == "starting")
        });
        std::fs::write(&drop_file, b"disconnect").unwrap();
        poll_until(&mut app, |app| app.pane.terminal.is_none());
        assert!(app
            .pane
            .status_message
            .as_deref()
            .unwrap()
            .starts_with("Disconnected"));
        std::thread::sleep(std::time::Duration::from_millis(700));
        app.request_shell(root.path().to_path_buf());
        poll_until(&mut app, |app| !app.pane.initializing);
        assert!(
            app.can_submit_command(),
            "reconnect: {:?}, pending: {:?}, last blocks: {:?}",
            app.pane.status_message,
            app.pane.pending_block,
            app.state_manager
                .get_command_history()
                .iter()
                .rev()
                .take(3)
                .map(|block| (&block.command, block.exit_code))
                .collect::<Vec<_>>()
        );
        assert!(app
            .pane
            .terminal
            .as_ref()
            .unwrap()
            .get_working_directory()
            .ends_with("mosaicterm-fixture"));
        let history = app.state_manager.get_command_history();
        assert!(history
            .iter()
            .any(|block| block.exit_code == Some(1) && block.command.ends_with("false")));
        assert!(history
            .iter()
            .flat_map(|block| block.output.iter())
            .any(|line| line.text == "finished offline"));
        run_command(&mut app, "printf 'shell:%s\\n' \"$$\"");
        assert_eq!(
            app.state_manager
                .get_command_history()
                .last()
                .unwrap()
                .output[0]
                .text,
            pid
        );

        session.end().unwrap();
        poll_until(&mut app, |app| app.pane.terminal.is_none());
        app.request_shell(root.path().to_path_buf());
        poll_until(&mut app, |app| !app.pane.initializing);
        assert!(app.pane.terminal.is_none());
        assert!(
            app.pane
                .status_message
                .as_deref()
                .unwrap()
                .contains("Session ended"),
            "{:?}",
            app.pane.status_message
        );
    }
    #[cfg(unix)]
    #[test]
    fn ghostty_overlay_resizes_vim_and_returns_to_the_same_history() {
        if std::env::var_os("MOSAICTERM_GHOSTTY_VT").is_none() || !command_exists("vim") {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("sample.txt");
        let ready = root.path().join("ready");
        let size = root.path().join("size");
        std::fs::write(&source, "Unicode: 界 e\u{301}\n").unwrap();
        let mut app = MosaicTermApp::new();
        app.history_manager =
            mosaicterm::history::HistoryManager::with_path(root.path().join("history")).unwrap();
        let config = app.runtime_config.config_mut();
        config.terminal.shell_path = PathBuf::from("bash");
        config.terminal.shell_args.clear();
        config.tui_apps.fullscreen_commands.push("vim".into());
        app.request_shell(root.path().to_path_buf());
        poll_until(&mut app, |app| app.can_submit_command());
        run_command(&mut app, "printf 'history anchor\\n'");
        let anchor = app
            .state_manager
            .get_command_history()
            .last()
            .unwrap()
            .id
            .clone();
        executor::block_on(app.handle_command_input(format!(
            "vim -Nu NONE -i NONE -n -c \"call writefile(['ready'], '{}')\" '{}'",
            ready.display(),
            source.display()
        )))
        .unwrap();
        poll_until(&mut app, |_| ready.exists());
        assert!(app.pane.tui_overlay.is_active());

        let ctx = egui::Context::default();
        for area in [egui::vec2(640.0, 420.0), egui::vec2(900.0, 660.0)] {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, area)),
                    ..Default::default()
                },
                |ui| {
                    let ctx = ui.ctx().clone();
                    app.pane.tui_overlay.render(&ctx, ui);
                },
            );
            let new_size = app.pane.tui_overlay.take_pending_resize().unwrap();
            MosaicTermApp::resize_session(&app.pty_manager, &mut app.pane, new_size);
        }
        let (rows, cols) = app.pane.pty_size.unwrap();
        let handle = app
            .pane
            .terminal
            .as_ref()
            .unwrap()
            .pty_handle()
            .unwrap()
            .clone();
        executor::block_on(
            app.pty_manager.send_input(
                &handle,
                format!(
                    ":call writefile([&lines . 'x' . &columns], '{}')\r",
                    size.display()
                )
                .as_bytes(),
            ),
        )
        .unwrap();
        poll_until(&mut app, |_| {
            std::fs::read_to_string(&size).is_ok_and(|text| text.trim() == format!("{rows}x{cols}"))
        });
        executor::block_on(app.pty_manager.send_input(&handle, b":q!\r")).unwrap();
        poll_until(&mut app, |app| app.pane.pending_block.is_none());
        assert!(app.pane.tui_overlay.has_exited());
        let history = app.state_manager.get_command_history();
        assert_eq!(history[history.len() - 2].id, anchor);
        assert_eq!(history.last().unwrap().exit_code, Some(0));
        executor::block_on(app.pane.terminal.take().unwrap().close());
    }
}
