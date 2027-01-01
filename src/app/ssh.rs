//! SSH Session Handling
//!
//! This module handles SSH session detection, remote prompt parsing,
//! and session lifecycle management.

use tracing::info;

use super::MosaicTermApp;
use mosaicterm::security_audit;

impl MosaicTermApp {
    /// Check if a command is an SSH command
    pub(super) fn is_ssh_command(&self, command: &str) -> bool {
        let cmd_name = self.get_command_name(command);
        cmd_name.rsplit('/').next() == Some("ssh")
    }

    /// Check if a command opens an interactive shell (SSH, container exec, su, etc.)
    pub(super) fn is_remote_session_command(&self, command: &str) -> bool {
        self.is_ssh_command(command) || super::commands::is_nested_shell_command(command)
    }

    /// Extract the host from an SSH command (e.g., "ssh user@host" -> "user@host")
    pub(super) fn extract_ssh_host(&self, command: &str) -> String {
        let parts: Vec<&str> = command.split_whitespace().collect();
        // Find the first argument that looks like a host (contains @ or doesn't start with -)
        for part in parts.iter().skip(1) {
            if !part.starts_with('-') {
                return part.to_string();
            }
        }
        "remote".to_string()
    }

    /// End the SSH session and restore local mode
    pub(super) fn end_ssh_session(&mut self) {
        if self.pane.ssh_session_active {
            info!("Ending SSH session - performing full cleanup");

            // Log session end (non-sensitive)
            security_audit::log_security_event(
                security_audit::SecurityEvent::SshSessionEnd,
                Some("reason=user_exit"),
            );

            self.pane.ssh_session_active = false;
            self.pane.ssh_session_command = None;
            self.pane.ssh_remote_prompt = None;
            self.pane.ssh_prompt_buffer.clear();

            // Restore local prompt
            self.update_prompt();
            self.set_status_message(Some("Disconnected from remote host".to_string()));
        }
    }

    /// Detect if SSH session has ended based on output (static version for borrow-safe use)
    pub(super) fn detect_ssh_session_end_static(output: &str) -> bool {
        let output_lower = output.to_lowercase();

        // Common SSH connection closed messages - be specific to avoid false positives
        // Messages like "Connection to host closed." from SSH itself
        if (output_lower.contains("connection to") && output_lower.contains("closed"))
            || output_lower.contains("connection closed by")
            || output_lower.contains("connection reset by peer")
            || output_lower.contains("connection timed out")
            || output_lower.contains("broken pipe")
            // "Connection to X closed." is the standard SSH exit message
            || (output_lower.contains("closed.") && output_lower.contains("connection"))
        {
            return true;
        }

        // Check if any line is exactly "logout" (the remote shell logout message)
        for line in output_lower.lines() {
            if line.trim() == "logout" {
                return true;
            }
        }

        false
    }

    /// Check if prompt looks like local prompt (not SSH remote prompt)
    /// Used to detect when SSH session has ended and we're back to local shell
    /// Static version for borrow-safe use
    pub(super) fn is_local_prompt_static(remote_prompt: Option<&String>, prompt: &str) -> bool {
        if let Some(remote_prompt) = remote_prompt {
            // If we have a remote prompt captured, check if this prompt is different
            let remote_cleaned = remote_prompt.trim();
            let prompt_cleaned = prompt.trim();

            // Extract user@host portion from both prompts
            let extract_user_host = |p: &str| -> Option<String> {
                if let Some(at_pos) = p.find('@') {
                    // Find where user@host ends (usually at : or space or $)
                    let start = p[..at_pos]
                        .char_indices()
                        .rev()
                        .find(|(_, c)| !c.is_alphanumeric() && *c != '_' && *c != '-')
                        .map(|(i, c)| i + c.len_utf8())
                        .unwrap_or(0);
                    let end = p[at_pos..]
                        .find([':', ' ', '$', '%', '>'])
                        .map(|i| at_pos + i)
                        .unwrap_or(p.len());
                    Some(p[start..end].to_string())
                } else {
                    None
                }
            };

            let remote_user_host = extract_user_host(remote_cleaned);
            let current_user_host = extract_user_host(prompt_cleaned);

            // If both have user@host and they're different, we're probably back to local
            if let (Some(remote), Some(current)) = (remote_user_host, current_user_host) {
                if remote != current {
                    info!(
                        "Prompt changed from '{}' to '{}' - session likely ended",
                        remote, current
                    );
                    return true;
                }
            }
        }
        false
    }

    /// Try to detect a shell prompt from SSH or nested-shell output.
    /// Returns the prompt string if found.
    pub(super) fn detect_remote_prompt_static(output: &str) -> Option<String> {
        // Strip ANSI/OSC control sequences first.
        let cleaned = Self::strip_ansi_codes_static(output);

        // Look for common prompt patterns from the end of the output. Split on
        // carriage returns too, since programs and some prompts redraw lines.
        let lines: Vec<&str> = cleaned
            .rsplit(['\n', '\r'])
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();

        for (index, trimmed) in lines.iter().enumerate() {
            // Common patterns: user@host:path$, [user@host path]#, container:/#,
            // bash-5.2$, and modern arrow/chevron prompts.
            let ends_like_prompt = [
                "$ ", "$", "% ", "%", "> ", ">", "# ", "#", "❯ ", "❯", "➜ ", "➜", "› ", "›", "» ",
                "»", "λ ", "λ",
            ]
            .iter()
            .any(|ending| trimmed.ends_with(ending));
            let is_prompt = ends_like_prompt
                && (trimmed.contains('@') || trimmed.contains(':') || trimmed.len() < 50);

            if !is_prompt {
                continue;
            }

            // Two-line prompts (Agnoster, Powerlevel10k, Starship, etc.) often
            // put user@host on the first line and the path/glyph on the final
            // line. Walk back a few lines to keep that context when the final
            // line is clearly a continuation.
            let alnum_count = trimmed.chars().filter(|c| c.is_alphanumeric()).count();
            let is_continuation = !trimmed.contains('@')
                && (alnum_count <= 2
                    || trimmed.starts_with('~')
                    || trimmed.starts_with('/')
                    || trimmed.contains("git:(")
                    || trimmed.starts_with(['❯', '➜', '›', '»', 'λ'])
                    || trimmed.ends_with(['❯', '➜', '›', '»', 'λ']));
            let context_start = if is_continuation {
                lines
                    .iter()
                    .enumerate()
                    .skip(index + 1)
                    .take(3)
                    .find(|(_, line)| line.contains('@'))
                    .map(|(context_index, _)| context_index)
                    .unwrap_or(index)
            } else {
                index
            };

            let mut prompt = (index..=context_start)
                .rev()
                .map(|line_index| lines[line_index])
                .collect::<Vec<_>>()
                .join(" ");
            if !prompt.ends_with(' ') {
                prompt.push(' ');
            }
            return Some(prompt);
        }

        // Some configured prompts (e.g. `user@host:path`) do not end with a
        // traditional prompt glyph. Accept a trailing user@host:path line.
        if let Some(last) = lines.first() {
            if last.contains('@') && last.contains(':') && last.len() <= 160 {
                return Some(format!("{last} "));
            }
        }

        None
    }

    /// Strip ANSI CSI/OSC and related terminal escape sequences.
    pub(super) fn strip_ansi_codes_static(text: &str) -> String {
        let mut result = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();

        while let Some(ch) = chars.next() {
            if ch != '\x1b' {
                result.push(ch);
                continue;
            }

            match chars.peek().copied() {
                Some('[') => {
                    // CSI: ESC [ ... final byte 0x40..=0x7e
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    // OSC: ESC ] ... BEL or ST (ESC \)
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('P' | 'X' | '^' | '_') => {
                    // DCS/APC/PM/SOS strings terminated by ST.
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('(' | ')' | '*' | '+' | '#' | '%') => {
                    // Charset designation: ESC ( B, ESC ) 0, etc.
                    chars.next();
                    chars.next();
                }
                Some(_) => {
                    // Two-character escape sequence.
                    chars.next();
                }
                None => {}
            }
        }

        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_ssh_session_end_connection_closed() {
        assert!(MosaicTermApp::detect_ssh_session_end_static(
            "Connection to example.com closed."
        ));
        assert!(MosaicTermApp::detect_ssh_session_end_static(
            "Connection to 192.168.1.1 closed."
        ));
    }

    #[test]
    fn test_detect_ssh_session_end_logout() {
        assert!(MosaicTermApp::detect_ssh_session_end_static("logout\n"));
        assert!(MosaicTermApp::detect_ssh_session_end_static(
            "some output\nlogout\n"
        ));
    }

    #[test]
    fn test_detect_ssh_session_end_connection_reset() {
        assert!(MosaicTermApp::detect_ssh_session_end_static(
            "Connection reset by peer"
        ));
        assert!(MosaicTermApp::detect_ssh_session_end_static(
            "Read from remote host: Connection reset by peer"
        ));
    }

    #[test]
    fn test_detect_ssh_session_end_false_positives() {
        // These should NOT trigger end detection
        assert!(!MosaicTermApp::detect_ssh_session_end_static(
            "Connecting to server..."
        ));
        assert!(!MosaicTermApp::detect_ssh_session_end_static(
            "user@remote:~$ ls"
        ));
        assert!(!MosaicTermApp::detect_ssh_session_end_static(
            "file.log\ndir/"
        ));
        // "logging out" is different from "logout"
        assert!(!MosaicTermApp::detect_ssh_session_end_static(
            "logging out..."
        ));
    }

    #[test]
    fn test_detect_remote_prompt_bash() {
        let output = "Welcome to Ubuntu\nuser@server:~$ ";
        let prompt = MosaicTermApp::detect_remote_prompt_static(output);
        assert!(prompt.is_some());
        assert!(prompt.unwrap().contains("user@server"));
    }

    #[test]
    fn test_detect_remote_prompt_zsh() {
        let output = "Last login: Mon Jan 1\nuser@host % ";
        let prompt = MosaicTermApp::detect_remote_prompt_static(output);
        assert!(prompt.is_some());
    }

    #[test]
    fn test_detect_remote_prompt_root() {
        let output = "root@server:~# ";
        let prompt = MosaicTermApp::detect_remote_prompt_static(output);
        assert!(prompt.is_some());
    }

    #[test]
    fn test_detect_remote_prompt_with_output() {
        let output = "file1.txt\nfile2.txt\nuser@host:~$ ";
        let prompt = MosaicTermApp::detect_remote_prompt_static(output);
        assert!(prompt.is_some());
    }

    #[test]
    fn test_detect_remote_prompt_no_match() {
        let output = "Just some regular output\nwithout any prompts";
        let prompt = MosaicTermApp::detect_remote_prompt_static(output);
        assert!(prompt.is_none());
    }

    #[test]
    fn test_detect_remote_prompt_container_and_modern_prompts() {
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static("root@container:/# "),
            Some("root@container:/# ".to_string())
        );
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static("bash-5.2# "),
            Some("bash-5.2# ".to_string())
        );
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static("dev@box:~/app ❯ "),
            Some("dev@box:~/app ❯ ".to_string())
        );
    }

    #[test]
    fn test_detect_remote_prompt_strips_osc_and_colors() {
        let output = "\x1b]0;title\x07\x1b[32mroot@container\x1b[0m:/# ";
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static(output),
            Some("root@container:/# ".to_string())
        );
    }

    #[test]
    fn test_detect_remote_prompt_handles_two_line_prompts_and_carriage_returns() {
        let output = "user@container:~/app\r\n❯ ";
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static(output),
            Some("user@container:~/app ❯ ".to_string())
        );
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static("user@container\n~/app ❯ "),
            Some("user@container ~/app ❯ ".to_string())
        );
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static("user@container\n~/app\n❯ "),
            Some("user@container ~/app ❯ ".to_string())
        );
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static("warning\rroot@container:/# "),
            Some("root@container:/# ".to_string())
        );
        assert_eq!(
            MosaicTermApp::detect_remote_prompt_static("user@container:~/app"),
            Some("user@container:~/app ".to_string())
        );
    }

    #[test]
    fn test_is_local_prompt_different_hosts() {
        let remote = Some("user@remote:~$ ".to_string());
        assert!(MosaicTermApp::is_local_prompt_static(
            remote.as_ref(),
            "user@local:~$ "
        ));
    }

    #[test]
    fn test_is_local_prompt_same_host() {
        let remote = Some("user@remote:~$ ".to_string());
        assert!(!MosaicTermApp::is_local_prompt_static(
            remote.as_ref(),
            "user@remote:/tmp$ "
        ));
    }

    #[test]
    fn test_is_local_prompt_no_remote() {
        assert!(!MosaicTermApp::is_local_prompt_static(
            None,
            "user@local:~$ "
        ));
    }

    #[test]
    fn test_is_local_prompt_multibyte_character_before_at() {
        let remote = Some("🔥@remote:~$ ".to_string());
        assert!(MosaicTermApp::is_local_prompt_static(
            remote.as_ref(),
            "🔥@local:~$ "
        ));
        assert!(!MosaicTermApp::is_local_prompt_static(
            remote.as_ref(),
            "🔥@remote:/tmp$ "
        ));
    }

    #[test]
    fn test_is_local_prompt_multibyte_prefix_before_user() {
        let remote = Some("🔥user@remote:~$ ".to_string());
        assert!(MosaicTermApp::is_local_prompt_static(
            remote.as_ref(),
            "🔥user@local:~$ "
        ));
        assert!(!MosaicTermApp::is_local_prompt_static(
            remote.as_ref(),
            "🔥user@remote:/tmp$ "
        ));
    }

    #[test]
    fn test_strip_ansi_codes_static() {
        let input = "\x1b[32mgreen\x1b[0m text";
        let output = MosaicTermApp::strip_ansi_codes_static(input);
        assert_eq!(output, "green text");
    }

    #[test]
    fn test_strip_ansi_codes_static_cursor_movement() {
        let input = "\x1b[2Jcleared\x1b[H";
        let output = MosaicTermApp::strip_ansi_codes_static(input);
        assert_eq!(output, "cleared");
    }

    #[test]
    fn test_strip_ansi_codes_static_no_codes() {
        let input = "plain text";
        let output = MosaicTermApp::strip_ansi_codes_static(input);
        assert_eq!(output, "plain text");
    }
}
