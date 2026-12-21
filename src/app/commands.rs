//! Command Detection and Classification
//!
//! Provides utilities for detecting and classifying different types of commands:
//! - TUI commands (fullscreen interactive apps like vim, htop, top)
//! - Directory change commands (cd, pushd, popd)
//! - Interactive commands (REPLs like python, node)
//! - Exit commands (exit, logout, quit)

use mosaicterm::config::Config;

/// Extract the command name from a command line
///
/// Returns the first word of the command, which is typically the program name.
/// Strips shell prefix builtins like `builtin` and `command`.
pub fn get_command_name(command: &str) -> String {
    let mut parts = command.split_whitespace();
    match parts.next() {
        Some("builtin" | "command") => parts.next().unwrap_or("").to_string(),
        Some(cmd) => cmd.to_string(),
        None => String::new(),
    }
}

/// Check if a command is a TUI app that should open in fullscreen overlay
///
/// TUI apps are interactive terminal applications that need full screen control
/// (vim, htop, top, less, etc.)
pub fn is_tui_command(command: &str, config: &Config) -> bool {
    let cmd_name = get_command_name(command);
    config
        .tui_apps
        .fullscreen_commands
        .iter()
        .any(|prog| prog == &cmd_name)
}

/// Check if command is a directory change command
///
/// These commands modify the current working directory and require
/// special handling to keep the terminal state in sync.
#[allow(dead_code)]
pub fn is_cd_command(command: &str) -> bool {
    let cmd_name = get_command_name(command);
    cmd_name == "cd" || cmd_name == "pushd" || cmd_name == "popd"
}

/// Check if command is an interactive nested shell (container exec/run, su, sudo -i, etc.)
///
/// These commands keep the PTY occupied by another shell, so their prompt should
/// replace the local prompt just like an SSH session.
pub fn is_nested_shell_command(command: &str) -> bool {
    let parts: Vec<&str> = command.split_whitespace().collect();
    let Some(raw_program) = parts.first() else {
        return false;
    };
    let program = raw_program.rsplit('/').next().unwrap_or(raw_program);
    let args = &parts[1..];

    match program {
        "toolbox" | "distrobox" => args.first().is_some_and(|arg| *arg == "enter"),
        "machinectl" => args.first().is_some_and(|arg| *arg == "shell"),
        "su" => !args
            .iter()
            .any(|arg| *arg == "-c" || *arg == "--command" || arg.starts_with("--command=")),
        "sudo" | "doas" => {
            has_short_flag(args, 'i') || has_short_flag(args, 's') || has_shell_arg(args)
        }
        "podman" | "docker" | "nerdctl" | "kubectl" | "oc" | "ctr" | "podman-compose"
        | "docker-compose" => {
            let Some(subcommand_index) = args
                .iter()
                .position(|arg| matches!(*arg, "exec" | "attach" | "run" | "start"))
            else {
                return false;
            };
            let rest = &args[subcommand_index + 1..];
            let positionals = container_positionals(rest);
            // The first positional is the container/pod; the rest is the command.
            let command = positionals.get(1..).unwrap_or(&[]);
            if let Some(first) = command.first() {
                is_shell_name(first)
            } else {
                has_interactive_tty(rest)
            }
        }
        _ => false,
    }
}

fn has_interactive_tty(args: &[&str]) -> bool {
    let mut interactive = false;
    let mut tty = false;
    for arg in args {
        if *arg == "--" {
            break;
        }
        if *arg == "--interactive" {
            interactive = true;
        } else if *arg == "--tty" {
            tty = true;
        } else if arg.starts_with('-') && !arg.starts_with("--") {
            for flag in arg[1..].chars() {
                match flag {
                    'i' => interactive = true,
                    't' => tty = true,
                    _ => {}
                }
            }
        }
    }
    interactive && tty
}

fn has_short_flag(args: &[&str], wanted: char) -> bool {
    args.iter().any(|arg| {
        arg.starts_with('-')
            && !arg.starts_with("--")
            && arg.len() > 1
            && arg[1..].chars().any(|flag| flag == wanted)
    })
}

fn is_shell_name(arg: &str) -> bool {
    const SHELLS: &[&str] = &[
        "sh",
        "bash",
        "zsh",
        "fish",
        "ash",
        "dash",
        "ksh",
        "csh",
        "tcsh",
        "busybox",
        "nu",
        "elvish",
        "xonsh",
        "pwsh",
        "powershell",
    ];
    let name = arg.rsplit('/').next().unwrap_or(arg);
    SHELLS.contains(&name)
}

fn has_shell_arg(args: &[&str]) -> bool {
    args.iter().any(|arg| is_shell_name(arg))
}

fn option_takes_value(arg: &str) -> bool {
    if arg.contains('=') {
        return false;
    }
    matches!(
        arg,
        "-u" | "--user"
            | "-w"
            | "--workdir"
            | "-e"
            | "--env"
            | "--env-file"
            | "--detach-keys"
            | "--preserve-fds"
            | "--cap-add"
            | "--cap-drop"
            | "--security-opt"
            | "--device"
            | "--network"
            | "--name"
            | "--label"
            | "-l"
            | "--publish"
            | "-p"
            | "--volume"
            | "-v"
            | "-n"
            | "--namespace"
            | "--context"
            | "--container"
            | "-c"
            | "--pod"
            | "--selector"
            | "--restart"
            | "--entrypoint"
            | "--mount"
            | "--add-host"
            | "--dns"
            | "--dns-search"
            | "--dns-option"
            | "--ip"
            | "--mac-address"
            | "--hostname"
            | "-h"
            | "--pid"
            | "--uts"
            | "--ipc"
            | "--userns"
            | "--cgroupns"
            | "--platform"
            | "--arch"
            | "--os"
            | "--log-driver"
            | "--log-opt"
    )
}

fn container_positionals<'a>(args: &'a [&'a str]) -> Vec<&'a str> {
    let mut positionals = Vec::new();
    let mut skip_next = false;
    let mut after_separator = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if !after_separator {
            if *arg == "--" {
                after_separator = true;
                continue;
            }
            if arg.starts_with('-') {
                if option_takes_value(arg) {
                    skip_next = true;
                }
                continue;
            }
        }
        positionals.push(*arg);
    }
    positionals
}

/// Check if a command is an interactive (TUI-based) and may not work well in block mode
///
/// These are REPL-style programs that expect continuous input.
/// Note: SSH is handled separately in the SSH module.
pub fn is_interactive_command(command: &str) -> bool {
    let cmd_name = get_command_name(command);

    // List of known interactive TUI programs (not handled by TUI overlay)
    let interactive_programs = [
        "python", "python3", "node", "irb", "ruby", // REPLs (SSH handled separately)
    ];

    interactive_programs.iter().any(|&prog| cmd_name == prog)
}

/// Check if a command is an exit/logout command
///
/// These commands terminate the current shell session.
#[cfg(test)]
pub fn is_exit_command(command: &str) -> bool {
    let trimmed = command.trim();
    trimmed == "exit" || trimmed == "logout" || trimmed == "quit"
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- get_command_name tests ----

    #[test]
    fn test_get_command_name_simple() {
        assert_eq!(get_command_name("ls -la"), "ls");
        assert_eq!(get_command_name("vim file.txt"), "vim");
        assert_eq!(get_command_name("cd /home/user"), "cd");
    }

    #[test]
    fn test_get_command_name_empty() {
        assert_eq!(get_command_name(""), "");
    }

    #[test]
    fn test_get_command_name_whitespace() {
        assert_eq!(get_command_name("   top   "), "top");
        assert_eq!(get_command_name("\t\thtop"), "htop");
    }

    #[test]
    fn test_get_command_name_path() {
        assert_eq!(
            get_command_name("/usr/bin/python3 script.py"),
            "/usr/bin/python3"
        );
        assert_eq!(get_command_name("./script.sh"), "./script.sh");
    }

    #[test]
    fn test_get_command_name_with_env_var() {
        assert_eq!(get_command_name("VAR=value mycommand"), "VAR=value");
    }

    #[test]
    fn test_get_command_name_strips_builtin_prefix() {
        assert_eq!(get_command_name("builtin cd /home"), "cd");
        assert_eq!(get_command_name("command ls -la"), "ls");
        assert_eq!(get_command_name("builtin"), "");
    }

    // ---- is_cd_command tests ----

    #[test]
    fn test_is_cd_command_basic() {
        assert!(is_cd_command("cd /home"));
        assert!(is_cd_command("cd"));
        assert!(is_cd_command("cd ~"));
        assert!(is_cd_command("cd .."));
        assert!(is_cd_command("cd -"));
    }

    #[test]
    fn test_is_cd_command_pushd_popd() {
        assert!(is_cd_command("pushd /tmp"));
        assert!(is_cd_command("popd"));
        assert!(is_cd_command("pushd +1"));
    }

    #[test]
    fn test_is_cd_command_false_positives() {
        assert!(!is_cd_command("ls"));
        assert!(!is_cd_command("echo cd"));
        assert!(!is_cd_command("cdd"));
        assert!(!is_cd_command("cdrom"));
    }

    #[test]
    fn test_is_cd_command_with_whitespace() {
        assert!(is_cd_command("  cd /home  "));
        assert!(is_cd_command("\tcd\t"));
    }

    #[test]
    fn test_is_nested_shell_command_containers() {
        assert!(is_nested_shell_command("podman exec -it web bash"));
        assert!(is_nested_shell_command("podman exec -it web"));
        assert!(is_nested_shell_command("docker exec -it web /bin/sh"));
        assert!(is_nested_shell_command("podman exec web bash"));
        assert!(is_nested_shell_command("kubectl exec -it pod -- bash"));
        assert!(is_nested_shell_command(
            "kubectl exec -it pod -- sh -c true"
        ));
        assert!(is_nested_shell_command("podman run --rm -it alpine sh"));
        assert!(is_nested_shell_command("/usr/bin/docker exec -it web bash"));
        assert!(is_nested_shell_command("podman exec -u root -it web bash"));
    }

    #[test]
    fn test_is_nested_shell_command_not_containers() {
        assert!(!is_nested_shell_command("podman exec web ls -la"));
        assert!(!is_nested_shell_command("podman exec -it web ls -la"));
        assert!(!is_nested_shell_command("podman ps"));
        assert!(!is_nested_shell_command("docker run --rm alpine echo hi"));
        assert!(!is_nested_shell_command("echo podman exec -it web bash"));
    }

    #[test]
    fn test_is_nested_shell_command_local_shells() {
        assert!(is_nested_shell_command("su"));
        assert!(is_nested_shell_command("su - root"));
        assert!(!is_nested_shell_command("su -c id"));
        assert!(is_nested_shell_command("sudo -i"));
        assert!(is_nested_shell_command("sudo -s"));
        assert!(is_nested_shell_command("sudo bash"));
        assert!(!is_nested_shell_command("sudo ls"));
        assert!(is_nested_shell_command("toolbox enter"));
        assert!(is_nested_shell_command("distrobox enter dev"));
    }

    // ---- is_interactive_command tests ----

    #[test]
    fn test_is_interactive_command_python() {
        assert!(is_interactive_command("python"));
        assert!(is_interactive_command("python3"));
        assert!(is_interactive_command("python -i script.py"));
    }

    #[test]
    fn test_is_interactive_command_other_repls() {
        assert!(is_interactive_command("node"));
        assert!(is_interactive_command("irb"));
        assert!(is_interactive_command("ruby"));
    }

    #[test]
    fn test_is_interactive_command_not_interactive() {
        assert!(!is_interactive_command("ls"));
        assert!(!is_interactive_command("cat file.py"));
        assert!(!is_interactive_command("npm install"));
        // Note: "python3 script.py" is detected as interactive since we check the command name
        // This is intentional - the command name "python3" matches interactive programs
    }

    // ---- is_exit_command tests ----

    #[test]
    fn test_is_exit_command_basic() {
        assert!(is_exit_command("exit"));
        assert!(is_exit_command("logout"));
        assert!(is_exit_command("quit"));
    }

    #[test]
    fn test_is_exit_command_with_whitespace() {
        assert!(is_exit_command("  exit  "));
        assert!(is_exit_command("\tlogout\t"));
    }

    #[test]
    fn test_is_exit_command_not_exit() {
        assert!(!is_exit_command("exit 0"));
        assert!(!is_exit_command("exit 1"));
        assert!(!is_exit_command("echo exit"));
        assert!(!is_exit_command("exitcode"));
    }

    // ---- is_tui_command tests ----

    #[test]
    fn test_is_tui_command_default_apps() {
        let config = Config::default();
        // Default config should include vim, htop, top, less, etc.
        assert!(is_tui_command("vim file.txt", &config));
        assert!(is_tui_command("htop", &config));
        assert!(is_tui_command("top", &config));
        assert!(is_tui_command("less file.txt", &config));
        assert!(is_tui_command("nano file.txt", &config));
    }

    #[test]
    fn test_is_tui_command_not_tui() {
        let config = Config::default();
        assert!(!is_tui_command("ls -la", &config));
        assert!(!is_tui_command("echo hello", &config));
        assert!(!is_tui_command("cat file.txt", &config));
        assert!(!is_tui_command("grep pattern file", &config));
    }

    #[test]
    fn test_is_tui_command_with_args() {
        let config = Config::default();
        assert!(is_tui_command("vim -R readonly.txt", &config));
        assert!(is_tui_command("top -d 1", &config));
    }

    #[test]
    fn test_is_tui_command_empty() {
        let config = Config::default();
        assert!(!is_tui_command("", &config));
        assert!(!is_tui_command("   ", &config));
    }
}
