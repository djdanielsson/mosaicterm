//! MosaicTerm - A Rust GUI terminal emulator inspired by Warp
//!
//! This application provides a modern terminal experience with block-based
//! command history and a permanently pinned input prompt.

mod app;

use std::env;
use std::path::PathBuf;
use std::process;

use tracing::{debug, error, info, warn};

// Import from the library
use mosaicterm::config::RuntimeConfig;
use mosaicterm::error::Result;

// Import app from the local module (binary-specific)

/// Application configuration
#[derive(Debug, Default)]
struct AppArgs {
    /// Configuration file path
    config_path: Option<PathBuf>,
    /// Enable debug mode
    debug: bool,
    /// Window width
    width: Option<f32>,
    /// Window height
    height: Option<f32>,
    /// Initial theme
    theme: Option<String>,
    rune_args: Vec<String>,
}

impl AppArgs {
    /// Parse command line arguments
    fn parse() -> Result<Self> {
        let args: Vec<String> = env::args().collect();
        let mut app_args = AppArgs::default();

        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "--config" | "-c" => {
                    if i + 1 < args.len() {
                        app_args.config_path = Some(PathBuf::from(&args[i + 1]));
                        i += 1;
                    } else {
                        return Err("Missing config file path".into());
                    }
                }
                "--debug" | "-d" => {
                    app_args.debug = true;
                }
                "--width" | "-w" => {
                    if i + 1 < args.len() {
                        app_args.width = args[i + 1].parse().ok();
                        i += 1;
                    }
                }
                "--height" | "-H" => {
                    if i + 1 < args.len() {
                        app_args.height = args[i + 1].parse().ok();
                        i += 1;
                    }
                }
                "--theme" | "-t" => {
                    if i + 1 < args.len() {
                        app_args.theme = Some(args[i + 1].clone());
                        i += 1;
                    } else {
                        return Err("Missing theme name".into());
                    }
                }
                "--help" | "-h" | "-?" => {
                    print_help();
                    process::exit(0);
                }
                "--version" | "-v" => {
                    println!("MosaicTerm v{}", env!("CARGO_PKG_VERSION"));
                    process::exit(0);
                }
                "--" => {
                    app_args.rune_args.extend_from_slice(&args[i + 1..]);
                    break;
                }
                _ => app_args.rune_args.push(args[i].clone()),
            }
            i += 1;
        }

        Ok(app_args)
    }
}

/// Print help information
fn print_help() {
    println!("MosaicTerm - A Rust GUI terminal emulator inspired by Warp");
    println!();
    println!("USAGE:");
    println!("    mosaicterm [OPTIONS]");
    println!();
    println!("OPTIONS:");
    println!("    -c, --config <PATH>    Path to configuration file");
    println!("    -d, --debug            Enable debug mode");
    println!("    -w, --width <WIDTH>    Initial window width");
    println!("    -H, --height <HEIGHT>  Initial window height");
    println!("    -t, --theme <THEME>    Initial theme (dark, light, high-contrast)");
    println!("    -h, -?, --help         Print this help message");
    println!("    -v, --version          Print version information");
    println!("    --snap, --tree, --script  Rune headless rendering and input");
    println!();
    println!("CONFIGURATION:");
    println!("    MosaicTerm looks for configuration files in the following order:");
    println!("    1. Path specified with --config");
    println!("    2. $XDG_CONFIG_HOME/mosaicterm/config.toml");
    println!("    3. ~/.config/mosaicterm/config.toml");
    println!("    4. ~/.mosaicterm/config.toml");
    println!("    5. Built-in defaults");
    println!();
    println!("ENVIRONMENT:");
    println!("    MOSAICTERM_CONFIG     Path to configuration file");
    println!("    MOSAICTERM_DEBUG       Enable debug mode (1 or true)");
    println!("    RUST_LOG               Set logging level (error, warn, info, debug, trace)");
}

fn main() -> Result<()> {
    // Parse command line arguments first
    let args = AppArgs::parse().unwrap_or_else(|e| {
        error!("Failed to parse arguments: {}", e);
        print_help();
        process::exit(1);
    });

    // Initialize logging based on debug flag
    let log_level = if args.debug
        || env::var("MOSAICTERM_DEBUG").is_ok_and(|v| v == "1" || v.to_lowercase() == "true")
    {
        "debug"
    } else {
        "info"
    };

    let env_filter = env::var("RUST_LOG").unwrap_or_else(|_| log_level.to_string());
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from(env_filter))
        .with_target(false)
        .with_thread_ids(false)
        .with_file(false)
        .with_line_number(false)
        .compact()
        .init();

    info!("🚀 Starting MosaicTerm v{}", env!("CARGO_PKG_VERSION"));
    debug!("Debug mode enabled");

    // Load configuration
    let runtime_config = load_configuration(&args)?;

    let size = (args.width.unwrap_or(800.0), args.height.unwrap_or(600.0));
    app::launch(runtime_config, size, args.rune_args);
    info!("👋 MosaicTerm shutdown complete");
    Ok(())
}

/// Load configuration from file or use defaults
fn load_configuration(args: &AppArgs) -> Result<RuntimeConfig> {
    info!("⚙️  Loading configuration...");

    let config_path = args
        .config_path
        .clone()
        .or_else(|| env::var("MOSAICTERM_CONFIG").ok().map(PathBuf::from));

    let mut runtime_config = if let Some(path) = &config_path {
        debug!("Loading config from: {}", path.display());
        match RuntimeConfig::load_from_file(path) {
            Ok(config) => {
                info!("✅ Configuration loaded from: {}", path.display());
                config
            }
            Err(e) => {
                warn!("Failed to load config from {}: {}", path.display(), e);
                info!("🔄 Falling back to default configuration");
                RuntimeConfig::new().map_err(|e| {
                    error!("Failed to create default configuration: {}", e);
                    e
                })?
            }
        }
    } else {
        debug!("Using default configuration");
        RuntimeConfig::new().map_err(|e| {
            error!("Failed to create default configuration: {}", e);
            e
        })?
    };

    // Apply command-line theme override
    if let Some(theme_name) = &args.theme {
        debug!("Applying theme override: {}", theme_name);
        if let Err(e) = runtime_config.override_theme(theme_name) {
            warn!("Failed to apply theme '{}': {}", theme_name, e);
        }
    }

    debug!("Configuration loaded successfully");
    Ok(runtime_config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn test_app_args_default() {
        let args = AppArgs::default();
        assert!(args.config_path.is_none());
        assert!(!args.debug);
        assert!(args.width.is_none());
        assert!(args.height.is_none());
        assert!(args.theme.is_none());
    }

    #[test]
    fn test_app_args_parsing() {
        // Test basic parsing
        let original_args: Vec<String> = env::args().collect();

        // We can't easily test argument parsing in unit tests
        // without mocking env::args(), so we'll just test the structure
        let args = AppArgs {
            config_path: Some(PathBuf::from("/test/config.toml")),
            debug: true,
            width: Some(800.0),
            height: Some(600.0),
            theme: Some("dark".to_string()),
            ..Default::default()
        };

        assert_eq!(args.config_path, Some(PathBuf::from("/test/config.toml")));
        assert!(args.debug);
        assert_eq!(args.width, Some(800.0));
        assert_eq!(args.height, Some(600.0));
        assert_eq!(args.theme, Some("dark".to_string()));

        // Restore original args (not really necessary for this test)
        drop(original_args);
    }

    #[test]
    fn test_command_exists() {
        // Test that system_info returns something valid
        let sys_info = mosaicterm::system_info();
        // Just verify the call works - always passes
        let _ = sys_info.os;
    }
}
