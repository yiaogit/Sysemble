//! The default exclusion list is a data file compiled into the binary.
//! `--exclude-file <FILE>` replaces the built-in list as a whole.

use std::collections::HashSet;
use std::path::Path;

use crate::util::glob_match;

pub const DEFAULT_EXCLUDES: &str = include_str!("../../excludes/default.txt");

pub struct Exclusions {
    exact: HashSet<Vec<u8>>,
    prefixes: Vec<Vec<u8>>,
    globs: Vec<Vec<u8>>,
    pub source: String,
    pub rules: usize,
}

impl Exclusions {
    pub fn default_list() -> Self {
        Self::from_str(DEFAULT_EXCLUDES, "<built-in default>")
    }

    pub fn from_file(path: &Path) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Ok(Self::from_str(&text, &path.display().to_string()))
    }

    pub fn from_str(text: &str, source: &str) -> Self {
        let mut exact = HashSet::new();
        let mut prefixes = Vec::new();
        let mut globs = Vec::new();
        let mut rules = 0usize;
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            rules += 1;
            let mut pattern = line.as_bytes().to_vec();
            if pattern.ends_with(b"/**") {
                pattern.truncate(pattern.len() - 3);
                while pattern.len() > 1 && pattern.ends_with(b"/") {
                    pattern.pop();
                }
                if pattern
                    .iter()
                    .any(|byte| matches!(byte, b'*' | b'?' | b'['))
                {
                    // A wildcard prefix cannot be matched byte-for-byte:
                    // keep both "the directory itself" and "everything below".
                    let mut children = pattern.clone();
                    children.extend_from_slice(b"/**");
                    globs.push(pattern);
                    globs.push(children);
                } else {
                    prefixes.push(pattern);
                }
            } else if pattern
                .iter()
                .any(|byte| matches!(byte, b'*' | b'?' | b'['))
            {
                globs.push(pattern);
            } else {
                exact.insert(pattern);
            }
        }
        Exclusions {
            exact,
            prefixes,
            globs,
            source: source.to_string(),
            rules,
        }
    }

    pub fn is_excluded(&self, path: &[u8]) -> bool {
        if self.exact.contains(path) {
            return true;
        }
        for prefix in &self.prefixes {
            if path == prefix.as_slice()
                || (path.len() > prefix.len()
                    && path.starts_with(prefix)
                    && path[prefix.len()] == b'/')
            {
                return true;
            }
        }
        for glob in &self.globs {
            if glob_match(glob, path) {
                return true;
            }
        }
        false
    }

    pub fn rule_count(&self) -> usize {
        self.rules
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_list_parses_and_matches() {
        let ex = Exclusions::default_list();
        assert_eq!(ex.rules, 37, "the documented default list has 37 rules");
        assert!(ex.is_excluded(b"/var/log/syslog"));
        assert!(ex.is_excluded(b"/var/log"));
        assert!(ex.is_excluded(b"/var/log/journal/x"));
        assert!(ex.is_excluded(b"/tmp/foo"));
        assert!(ex.is_excluded(b"/etc/ld.so.cache"));
        assert!(ex.is_excluded(b"/var/lib/systemd/timers/stamp-x"));
        assert!(!ex.is_excluded(b"/var/lib/systemd/other"));
        assert!(ex.is_excluded(b"/home/alice/.cache/x"));
        assert!(ex.is_excluded(b"/home/alice/.cache"));
        assert!(!ex.is_excluded(b"/home/alice/.config/x"));
        assert!(!ex.is_excluded(b"/var/lib/dpkg/status"));
        assert!(!ex.is_excluded(b"/etc/passwd"));
        assert!(ex.is_excluded(b"/root/.bash_history"));
        assert!(ex.is_excluded(b"/etc/ssh/sshd_config.d/sysemble.conf"));
        assert!(ex.is_excluded(b"/etc/sudoers.d/90-sysemble"));
        assert!(ex.is_excluded(b"/home/dev/.ssh/authorized_keys"));
    }

    #[test]
    fn exact_glob_and_prefix_rules() {
        let ex = Exclusions::from_str(
            "# comment\n\n/tmp/*\n/var/log/**\n/etc/hostname\n",
            "<test>",
        );
        assert_eq!(ex.rules, 3);
        assert!(ex.is_excluded(b"/tmp/a"));
        assert!(!ex.is_excluded(b"/tmp/a/b"));
        assert!(ex.is_excluded(b"/var/log/x"));
        assert!(ex.is_excluded(b"/var/log"));
        assert!(ex.is_excluded(b"/etc/hostname"));
        assert!(!ex.is_excluded(b"/etc/hostname2"));
    }
}
