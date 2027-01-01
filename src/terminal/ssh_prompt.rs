//! Detection of interactive SSH authentication prompts in terminal output.

/// Types of SSH prompts we can detect and handle
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SshPromptType {
    /// Host key verification (yes/no/fingerprint)
    HostKeyVerification,
    /// SSH key passphrase entry
    Passphrase,
    /// Password authentication
    Password,
    /// Generic interactive prompt
    Generic,
}

impl SshPromptType {
    /// Get a user-friendly title for the prompt type
    pub fn title(&self) -> &'static str {
        match self {
            SshPromptType::HostKeyVerification => "SSH Host Verification",
            SshPromptType::Passphrase => "SSH Key Passphrase",
            SshPromptType::Password => "SSH Password",
            SshPromptType::Generic => "SSH Authentication",
        }
    }

    /// Check if input should be hidden (passwords/passphrases)
    pub fn is_secret(&self) -> bool {
        matches!(self, SshPromptType::Passphrase | SshPromptType::Password)
    }
}

impl SshPromptType {
    /// Detect SSH prompts in output text and return the prompt type if found
    pub fn detect(text: &str) -> Option<(SshPromptType, String)> {
        let text_lower = text.to_lowercase();

        // Host key verification patterns
        if text_lower.contains("the authenticity of host")
            || text_lower.contains("are you sure you want to continue connecting")
            || (text_lower.contains("(yes/no")
                && (text_lower.contains("fingerprint") || text_lower.contains("?")))
        {
            // Extract the relevant message
            let message = Self::extract_prompt_message(text);
            return Some((SshPromptType::HostKeyVerification, message));
        }

        // SSH key passphrase patterns
        if text_lower.contains("enter passphrase for key") || text_lower.contains("passphrase for")
        {
            let message = Self::extract_prompt_message(text);
            return Some((SshPromptType::Passphrase, message));
        }

        // Password authentication patterns
        // Be careful to only match actual password prompts, not just any line containing "password"
        let password_patterns = ["password:", "password for", "'s password:"];

        for pattern in &password_patterns {
            if text_lower.contains(pattern) {
                // Make sure this looks like an actual prompt (ends with : or is at end of text)
                if text.trim().ends_with(':') || text.trim().ends_with("? ") {
                    let message = Self::extract_prompt_message(text);
                    return Some((SshPromptType::Password, message));
                }
            }
        }

        None
    }

    /// Extract a clean prompt message from raw terminal output
    fn extract_prompt_message(text: &str) -> String {
        // Clean up ANSI codes and extra whitespace
        let cleaned = strip_ansi_codes(text);

        // Take the last few lines that contain the actual prompt
        let lines: Vec<&str> = cleaned.lines().filter(|l| !l.trim().is_empty()).collect();

        if lines.len() <= 5 {
            lines.join("\n")
        } else {
            // Take last 5 lines for long messages
            lines[lines.len() - 5..].join("\n")
        }
    }
}

/// Strip ANSI escape codes from text
fn strip_ansi_codes(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            // Skip ANSI sequence
            if chars.peek() == Some(&'[') {
                chars.next();
                // Skip until we hit a letter
                while let Some(&c) = chars.peek() {
                    chars.next();
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else if chars.peek() == Some(&']') {
                // OSC sequence - skip until BEL or ST
                chars.next();
                while let Some(&c) = chars.peek() {
                    chars.next();
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
        } else {
            result.push(ch);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_host_key_verification() {
        let output = "The authenticity of host 'example.com (1.2.3.4)' can't be established.\nRSA key fingerprint is SHA256:abc123.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        let result = SshPromptType::detect(output);
        assert!(result.is_some());
        let (prompt_type, _) = result.unwrap();
        assert_eq!(prompt_type, SshPromptType::HostKeyVerification);
    }

    #[test]
    fn test_detect_passphrase() {
        let output = "Enter passphrase for key '/home/user/.ssh/id_rsa': ";
        let result = SshPromptType::detect(output);
        assert!(result.is_some());
        let (prompt_type, _) = result.unwrap();
        assert_eq!(prompt_type, SshPromptType::Passphrase);
    }

    #[test]
    fn test_detect_password() {
        let output = "user@example.com's password: ";
        let result = SshPromptType::detect(output);
        assert!(result.is_some());
        let (prompt_type, _) = result.unwrap();
        assert_eq!(prompt_type, SshPromptType::Password);
    }

    #[test]
    fn test_detect_password_with_colon() {
        let output = "Password: ";
        let result = SshPromptType::detect(output);
        assert!(result.is_some());
        let (prompt_type, _) = result.unwrap();
        assert_eq!(prompt_type, SshPromptType::Password);
    }

    #[test]
    fn test_no_false_positive() {
        // This should NOT be detected as an SSH prompt
        let output = "The password was changed successfully.";
        let result = SshPromptType::detect(output);
        assert!(result.is_none());
    }

    #[test]
    fn test_prompt_type_is_secret() {
        assert!(!SshPromptType::HostKeyVerification.is_secret());
        assert!(SshPromptType::Passphrase.is_secret());
        assert!(SshPromptType::Password.is_secret());
        assert!(!SshPromptType::Generic.is_secret());
    }

    #[test]
    fn test_strip_ansi_codes() {
        let input = "\x1b[32mGreen text\x1b[0m normal";
        let result = strip_ansi_codes(input);
        assert_eq!(result, "Green text normal");
    }

    #[test]
    fn test_strip_ansi_codes_complex() {
        let input = "\x1b[1;31mBold red\x1b[0m \x1b[4mUnderline\x1b[0m";
        let result = strip_ansi_codes(input);
        assert_eq!(result, "Bold red Underline");
    }

    #[test]
    fn test_strip_ansi_codes_osc_sequence() {
        // OSC sequence with BEL terminator
        let input = "\x1b]0;window title\x07normal text";
        let result = strip_ansi_codes(input);
        assert_eq!(result, "normal text");
    }

    #[test]
    fn test_ssh_prompt_type_title() {
        assert_eq!(
            SshPromptType::HostKeyVerification.title(),
            "SSH Host Verification"
        );
        assert_eq!(SshPromptType::Passphrase.title(), "SSH Key Passphrase");
        assert_eq!(SshPromptType::Password.title(), "SSH Password");
        assert_eq!(SshPromptType::Generic.title(), "SSH Authentication");
    }

    #[test]
    fn test_detect_password_variations() {
        // Various password prompt formats
        let prompts = [
            "Password:",
            "password:",
            "user@host's password:",
            "Enter password for user:",
        ];

        for prompt in &prompts {
            let result = SshPromptType::detect(prompt);
            assert!(
                result.is_some(),
                "Should detect password prompt: {}",
                prompt
            );
            let (prompt_type, _) = result.unwrap();
            assert_eq!(prompt_type, SshPromptType::Password);
        }
    }

    #[test]
    fn test_detect_passphrase_variations() {
        let prompts = [
            "Enter passphrase for key '/home/user/.ssh/id_ed25519':",
            "Enter passphrase for /root/.ssh/id_rsa:",
            "Passphrase for key:",
        ];

        for prompt in &prompts {
            let result = SshPromptType::detect(prompt);
            assert!(
                result.is_some(),
                "Should detect passphrase prompt: {}",
                prompt
            );
            let (prompt_type, _) = result.unwrap();
            assert_eq!(prompt_type, SshPromptType::Passphrase);
        }
    }

    #[test]
    fn test_detect_host_key_verification_variations() {
        let prompts = [
            "The authenticity of host 'example.com (1.2.3.4)' can't be established.\nECDSA key fingerprint is SHA256:xxx.\nAre you sure you want to continue connecting (yes/no)?",
            "Are you sure you want to continue connecting (yes/no/[fingerprint])?",
        ];

        for prompt in &prompts {
            let result = SshPromptType::detect(prompt);
            assert!(
                result.is_some(),
                "Should detect host key prompt: {}",
                prompt
            );
            let (prompt_type, _) = result.unwrap();
            assert_eq!(prompt_type, SshPromptType::HostKeyVerification);
        }
    }

    #[test]
    fn test_no_false_positive_password_in_output() {
        // Should NOT detect password prompts in regular output
        let non_prompts = [
            "Your password has been changed.",
            "Password authentication is disabled.",
            "bad password attempt",
            "Passwords must be at least 8 characters",
        ];

        for text in &non_prompts {
            let result = SshPromptType::detect(text);
            assert!(result.is_none(), "Should NOT detect as prompt: {}", text);
        }
    }
}
