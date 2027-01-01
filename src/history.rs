//! Persistent command history management
//!
//! This module handles saving and loading command history from a file,
//! and provides search functionality (fuzzy or regex-based).

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::error::Result;

/// Default history file name
const DEFAULT_HISTORY_FILE: &str = ".mosaicterm_history";

/// Maximum number of history entries to keep
const MAX_HISTORY_ENTRIES: usize = 10000;

/// Persistent command history manager
pub struct HistoryManager {
    /// Path to the history file
    history_file: PathBuf,
    /// In-memory history cache
    history: VecDeque<String>,
    /// Maximum history size
    max_size: usize,
}

impl HistoryManager {
    /// Create a new history manager
    pub fn new() -> Result<Self> {
        let history_file = Self::default_history_path()?;
        let mut manager = Self {
            history_file,
            history: VecDeque::new(),
            max_size: MAX_HISTORY_ENTRIES,
        };
        manager.load()?;
        Ok(manager)
    }

    /// Create with custom history file path
    pub fn with_path(path: PathBuf) -> Result<Self> {
        let mut manager = Self {
            history_file: path,
            history: VecDeque::new(),
            max_size: MAX_HISTORY_ENTRIES,
        };
        manager.load()?;
        Ok(manager)
    }

    /// Get the default history file path
    fn default_history_path() -> Result<PathBuf> {
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .map_err(|_| crate::error::Error::Other("Could not find home directory".to_string()))?;
        Ok(PathBuf::from(home).join(DEFAULT_HISTORY_FILE))
    }

    /// Load history from file
    ///
    /// Each line is a JSON-encoded string, which keeps embedded newlines and
    /// other control characters in a single record. Plain line-based files
    /// written by older versions are still accepted as a fallback.
    pub fn load(&mut self) -> Result<()> {
        match std::fs::symlink_metadata(&self.history_file) {
            Ok(metadata) => {
                Self::reject_symlink(&self.history_file, &metadata)?;
                // Tighten permissions on pre-existing files before reading.
                Self::set_secure_permissions(&self.history_file)?;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                // Create the history file atomically with owner-only permissions.
                Self::create_secure_file(&self.history_file)?;
                return Ok(());
            }
            Err(err) => return Err(err.into()),
        }

        // Read and parse into a fresh collection so a load error leaves the
        // in-memory history untouched.
        let contents = std::fs::read_to_string(&self.history_file)?;
        let mut entries = VecDeque::new();
        for line in contents.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let entry = serde_json::from_str::<String>(line).unwrap_or_else(|_| line.to_string());
            if !entry.trim().is_empty() {
                entries.push_back(entry);
            }
        }

        // Trim to max size
        while entries.len() > self.max_size {
            entries.pop_front();
        }

        self.history = entries;
        Ok(())
    }

    /// Save history to file atomically
    pub fn save(&self) -> Result<()> {
        self.write_entries(self.history.iter())
    }

    /// Write entries to a private temporary file in the same directory and
    /// atomically rename it over the history file, so a crash mid-save cannot
    /// truncate or corrupt the previous history. Entries are JSON-encoded so
    /// embedded newlines and control characters survive a round trip.
    fn write_entries<'a, I>(&self, entries: I) -> Result<()>
    where
        I: IntoIterator<Item = &'a String>,
    {
        // Reject symlinks before replacing the file.
        match std::fs::symlink_metadata(&self.history_file) {
            Ok(metadata) => Self::reject_symlink(&self.history_file, &metadata)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }

        let parent = self
            .history_file
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        // Write to a private temporary file in the same directory, then
        // atomically rename it into place so the history file is never
        // observable with permissive permissions or partial contents.
        let temp_file = tempfile::Builder::new()
            .prefix(".mosaicterm_history.")
            .tempfile_in(parent)?;
        Self::set_secure_permissions(temp_file.path())?;
        {
            let mut writer = BufWriter::new(temp_file.as_file());
            for entry in entries {
                serde_json::to_writer(&mut writer, entry)?;
                writer.write_all(b"\n")?;
            }
            writer.flush()?;
        }
        temp_file.as_file().sync_all()?;
        temp_file
            .persist(&self.history_file)
            .map_err(|error| error.error)?;

        // Best-effort fsync of the parent directory so the rename is durable.
        #[cfg(unix)]
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }

        Ok(())
    }

    /// Add a command to history
    pub fn add(&mut self, command: String) -> Result<()> {
        if command.trim().is_empty() {
            return Ok(());
        }

        // Remove duplicates - keep only the most recent occurrence
        self.history.retain(|c| c != &command);

        // Add to end
        self.history.push_back(command.clone());

        // Trim to max size
        while self.history.len() > self.max_size {
            self.history.pop_front();
        }

        // Rewrite the full deduplicated history to keep file and memory in sync
        self.save()?;

        Ok(())
    }

    /// Get all history entries
    pub fn entries(&self) -> &VecDeque<String> {
        &self.history
    }

    /// Search history with fuzzy matching
    pub fn search(&self, query: &str) -> Vec<String> {
        if query.is_empty() {
            return self.history.iter().rev().cloned().collect();
        }

        let query_lower = query.to_lowercase();

        // Try fuzzy matching first
        let mut results: Vec<(usize, String)> = self
            .history
            .iter()
            .filter_map(|entry| {
                let entry_lower = entry.to_lowercase();

                // Simple fuzzy matching: check if all query chars appear in order
                let score = fuzzy_score(&query_lower, &entry_lower);
                if score > 0 {
                    Some((score, entry.clone()))
                } else {
                    None
                }
            })
            .collect();

        // Sort by score (descending) and recency (later entries are better)
        results.sort_by_key(|b| std::cmp::Reverse(b.0));

        // Remove duplicates while preserving order
        let mut seen = std::collections::HashSet::new();
        results
            .into_iter()
            .filter_map(|(_, entry)| {
                if seen.insert(entry.clone()) {
                    Some(entry)
                } else {
                    None
                }
            })
            .collect()
    }

    /// Search history with regex (pattern size is limited to prevent ReDoS)
    pub fn search_regex(&self, pattern: &str) -> Result<Vec<String>> {
        if pattern.len() > 1024 {
            return Err(anyhow::anyhow!("Regex pattern too long (max 1024 chars)").into());
        }
        let re = regex::Regex::new(pattern)?;

        let mut results: Vec<String> = self
            .history
            .iter()
            .filter(|entry| re.is_match(entry))
            .cloned()
            .collect();

        // Reverse to show most recent first
        results.reverse();

        // Remove duplicates
        let mut seen = std::collections::HashSet::new();
        Ok(results
            .into_iter()
            .filter(|entry| seen.insert(entry.clone()))
            .collect())
    }

    /// Clear all history
    pub fn clear(&mut self) -> Result<()> {
        self.history.clear();
        self.save()?;
        Ok(())
    }

    /// Get history file path
    pub fn history_file(&self) -> &Path {
        &self.history_file
    }

    /// Reject symlinks at the history file path.
    fn reject_symlink(path: &Path, metadata: &std::fs::Metadata) -> Result<()> {
        if metadata.file_type().is_symlink() {
            return Err(anyhow::anyhow!(
                "Refusing to use symlinked history file: {}",
                path.display()
            )
            .into());
        }
        Ok(())
    }

    /// Create an empty history file with owner-only permissions from creation.
    fn create_secure_file(path: &Path) -> Result<()> {
        #[cfg(unix)]
        {
            use std::io::ErrorKind;
            use std::os::unix::fs::OpenOptionsExt;

            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
            {
                Ok(_) => {}
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    // Another writer won the race; verify it and tighten it.
                    let metadata = std::fs::symlink_metadata(path)?;
                    Self::reject_symlink(path, &metadata)?;
                }
                Err(err) => return Err(err.into()),
            }
            Self::set_secure_permissions(path)?;
            Ok(())
        }
        #[cfg(not(unix))]
        {
            File::create(path)?;
            Ok(())
        }
    }

    /// Set secure file permissions (Unix: 0600, owner read/write only)
    /// On Windows, this is a no-op as Windows uses a different permission system
    fn set_secure_permissions(path: &Path) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(path)?.permissions();
            perms.set_mode(0o600); // Owner read/write only
            std::fs::set_permissions(path, perms)?;
        }
        #[cfg(not(unix))]
        {
            // Windows: File permissions are handled by NTFS ACLs
            // The file is created in the user's home directory which is already protected
            let _ = path; // Suppress unused variable warning
        }
        Ok(())
    }
}

impl Default for HistoryManager {
    fn default() -> Self {
        Self::new().unwrap_or_else(|_| {
            let fallback_path = if cfg!(windows) {
                PathBuf::from("NUL")
            } else {
                PathBuf::from("/dev/null")
            };
            Self {
                history_file: fallback_path,
                history: VecDeque::new(),
                max_size: MAX_HISTORY_ENTRIES,
            }
        })
    }
}

/// Simple fuzzy scoring algorithm
/// Returns a score based on how well the query matches the target
fn fuzzy_score(query: &str, target: &str) -> usize {
    let query_chars: Vec<char> = query.chars().collect();
    let target_chars: Vec<char> = target.chars().collect();

    let mut query_idx = 0;
    let mut target_idx = 0;
    let mut score = 0;
    let mut consecutive = 0;

    while query_idx < query_chars.len() && target_idx < target_chars.len() {
        if query_chars[query_idx] == target_chars[target_idx] {
            score += 1 + consecutive * 5; // Bonus for consecutive matches
            consecutive += 1;
            query_idx += 1;
        } else {
            consecutive = 0;
        }
        target_idx += 1;
    }

    // Only count as a match if all query characters were found
    if query_idx == query_chars.len() {
        score
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fuzzy_score() {
        assert!(fuzzy_score("ls", "ls -la") > 0);
        assert!(fuzzy_score("gst", "git status") > 0);
        assert!(fuzzy_score("gco", "git checkout") > 0);
        assert_eq!(fuzzy_score("xyz", "abc"), 0);
    }

    #[test]
    fn test_fuzzy_score_consecutive() {
        // Consecutive matches should score higher
        let score1 = fuzzy_score("test", "test_file.rs");
        let score2 = fuzzy_score("test", "t_e_s_t.rs");
        assert!(score1 > score2);
    }

    #[test]
    fn test_search_empty_query() {
        // Create manager with temp file to avoid loading existing history
        let temp_file = std::env::temp_dir().join("test_history_empty.txt");
        let mut manager =
            HistoryManager::with_path(temp_file.clone()).unwrap_or_else(|_| HistoryManager {
                history_file: temp_file,
                history: VecDeque::new(),
                max_size: MAX_HISTORY_ENTRIES,
            });
        manager.history.clear(); // Ensure empty
        manager.history.push_back("ls".to_string());
        manager.history.push_back("pwd".to_string());

        let results = manager.search("");
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn test_search_fuzzy() {
        // Create manager with temp file to avoid loading existing history
        let temp_file = std::env::temp_dir().join("test_history_fuzzy.txt");
        let mut manager =
            HistoryManager::with_path(temp_file.clone()).unwrap_or_else(|_| HistoryManager {
                history_file: temp_file,
                history: VecDeque::new(),
                max_size: MAX_HISTORY_ENTRIES,
            });
        manager.history.clear(); // Ensure empty
        manager.history.push_back("git status".to_string());
        manager.history.push_back("git commit".to_string());
        manager.history.push_back("ls -la".to_string());

        let results = manager.search("gst");
        assert!(results.iter().any(|r| r.contains("git status")));
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn test_new_history_file_is_created_with_secure_permissions() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let history_path = temp_dir.path().join("new_history.txt");

        let _manager = HistoryManager::with_path(history_path.clone()).unwrap();

        assert!(history_path.exists());
        assert_eq!(
            mode_of(&history_path),
            0o600,
            "Newly created history file must have 0600 permissions from creation"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_existing_permissive_history_file_is_tightened_on_load() {
        use std::io::Write as _;
        use std::os::unix::fs::PermissionsExt;

        let temp_dir = tempfile::TempDir::new().unwrap();
        let history_path = temp_dir.path().join("existing_history.txt");
        {
            let mut file = File::create(&history_path).unwrap();
            writeln!(file, "ls -la").unwrap();
        }
        std::fs::set_permissions(&history_path, std::fs::Permissions::from_mode(0o644)).unwrap();

        let manager = HistoryManager::with_path(history_path.clone()).unwrap();

        assert_eq!(
            mode_of(&history_path),
            0o600,
            "Pre-existing history file must be tightened to 0600 on load"
        );
        assert_eq!(manager.entries().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn test_save_tightens_existing_permissive_file_and_replaces_atomically() {
        use std::os::unix::fs::PermissionsExt;

        let temp_dir = tempfile::TempDir::new().unwrap();
        let history_path = temp_dir.path().join("save_history.txt");
        let mut manager = HistoryManager::with_path(history_path.clone()).unwrap();
        manager.history.push_back("pwd".to_string());

        std::fs::set_permissions(&history_path, std::fs::Permissions::from_mode(0o666)).unwrap();
        manager.save().unwrap();

        assert_eq!(
            mode_of(&history_path),
            0o600,
            "Save must not preserve permissive mode on an existing history file"
        );
        // Entries are JSON-encoded lines (issue #163) while the atomic
        // save keeps the tightened permissions (issue #162).
        assert_eq!(std::fs::read_to_string(&history_path).unwrap(), "\"pwd\"\n");
        let reloaded = HistoryManager::with_path(history_path.clone()).unwrap();
        assert_eq!(
            reloaded.entries().iter().cloned().collect::<Vec<_>>(),
            vec!["pwd".to_string()]
        );
        // No temporary files should be left behind.
        let leftovers: Vec<_> = std::fs::read_dir(temp_dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .filter(|name| name != "save_history.txt")
            .collect();
        assert!(leftovers.is_empty(), "Leftover temp files: {:?}", leftovers);
    }

    #[cfg(unix)]
    #[test]
    fn test_clear_tightens_permissive_file() {
        use std::os::unix::fs::PermissionsExt;

        let temp_dir = tempfile::TempDir::new().unwrap();
        let history_path = temp_dir.path().join("clear_history.txt");
        let mut manager = HistoryManager::with_path(history_path.clone()).unwrap();
        manager.add("ls".to_string()).unwrap();

        std::fs::set_permissions(&history_path, std::fs::Permissions::from_mode(0o666)).unwrap();
        manager.clear().unwrap();

        assert_eq!(
            mode_of(&history_path),
            0o600,
            "Clear must not leave a permissive history file"
        );
        assert_eq!(std::fs::read_to_string(&history_path).unwrap(), "");
    }

    #[cfg(unix)]
    #[test]
    fn test_symlink_history_file_is_rejected() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let target = temp_dir.path().join("target.txt");
        std::fs::write(&target, "secret\n").unwrap();
        let link = temp_dir.path().join("history_link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        assert!(
            HistoryManager::with_path(link).is_err(),
            "Symlinked history files must not be followed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_save_rejects_symlinked_history_file() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let target = temp_dir.path().join("target.txt");
        std::fs::write(&target, "secret\n").unwrap();
        let path = temp_dir.path().join("history.txt");
        let mut manager = HistoryManager::with_path(path.clone()).unwrap();
        manager.add("ls -la".to_string()).unwrap();

        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();

        assert!(
            manager.save().is_err(),
            "Saving over a symlinked history file must be rejected"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "secret\n");
    }

    #[test]
    fn test_add_removes_duplicates() {
        // Create manager with temp file to avoid loading existing history
        let temp_file = std::env::temp_dir().join("test_history_dupes.txt");
        let mut manager =
            HistoryManager::with_path(temp_file.clone()).unwrap_or_else(|_| HistoryManager {
                history_file: temp_file,
                history: VecDeque::new(),
                max_size: MAX_HISTORY_ENTRIES,
            });
        manager.history.clear(); // Ensure empty
        manager.add("ls".to_string()).unwrap();
        manager.add("pwd".to_string()).unwrap();
        manager.add("ls".to_string()).unwrap();

        // Should only have 2 entries, with "ls" at the end
        assert_eq!(manager.history.len(), 2);
        assert_eq!(manager.history.back().unwrap(), "ls");
    }

    #[test]
    fn test_multiline_commands_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let multiline = "for x in a b; do\n  echo \"$x\"\ndone";
        let mut manager = HistoryManager::with_path(path.clone()).unwrap();
        manager.add(multiline.to_string()).unwrap();
        manager.add("ls -la".to_string()).unwrap();

        let reloaded = HistoryManager::with_path(path).unwrap();
        let entries: Vec<String> = reloaded.entries().iter().cloned().collect();
        assert_eq!(entries, vec![multiline.to_string(), "ls -la".to_string()]);
    }

    #[test]
    fn test_loads_legacy_line_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        std::fs::write(&path, "ls -la\npwd\n").unwrap();

        let manager = HistoryManager::with_path(path).unwrap();
        let entries: Vec<String> = manager.entries().iter().cloned().collect();
        assert_eq!(entries, vec!["ls -la".to_string(), "pwd".to_string()]);
    }

    #[test]
    fn test_load_error_keeps_existing_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut manager = HistoryManager::with_path(path.clone()).unwrap();
        manager.add("ls -la".to_string()).unwrap();
        let before: Vec<String> = manager.entries().iter().cloned().collect();

        // Corrupt the file with invalid UTF-8 so loading fails.
        std::fs::write(&path, [0xff, 0xfe, b'\n']).unwrap();
        assert!(manager.load().is_err());

        let after: Vec<String> = manager.entries().iter().cloned().collect();
        assert_eq!(after, before, "failed load must not discard prior entries");
    }

    #[cfg(unix)]
    #[test]
    fn test_failed_save_preserves_existing_history_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut manager = HistoryManager::with_path(path.clone()).unwrap();
        manager.add("first".to_string()).unwrap();
        let original = std::fs::read_to_string(&path).unwrap();

        // A read-only directory prevents creating the same-directory temp file,
        // while the existing history file itself is still writable.
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        let enforced = std::fs::write(dir.path().join("probe"), b"x").is_err();
        let result = manager.add("second".to_string());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();

        if !enforced {
            // Running with privileges that bypass directory permissions.
            return;
        }

        assert!(
            result.is_err(),
            "save should fail when the temp file cannot be created"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn test_save_leaves_no_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut manager = HistoryManager::with_path(path.clone()).unwrap();
        manager.add("ls -la".to_string()).unwrap();
        manager.save().unwrap();

        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("history")]);
    }
}
