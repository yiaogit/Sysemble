//! Default exclusion list: data, not code. The same text is compiled in as a
//! fallback so the checker binary is usable without the repository.

use std::collections::HashSet;
use std::path::Path;

use crate::util::glob_match;

pub const DEFAULT_EXCLUDES: &str = include_str!("../excludes/default.txt");

pub struct Exclusions {
    exact: HashSet<Vec<u8>>,
    prefixes: Vec<Vec<u8>>,
    globs: Vec<Vec<u8>>,
    pub source: String,
    pub rules: usize,
}

impl Exclusions {
    pub fn from_default() -> Self {
        Self::from_str(DEFAULT_EXCLUDES, "<builtin default>")
    }

    pub fn from_file(path: &Path) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Ok(Self::from_str(&text, &path.display().to_string()))
    }

    pub fn from_str(text: &str, source: &str) -> Self {
        let mut exact = HashSet::new();
        let mut prefixes = Vec::new();
        let mut globs = Vec::new();
        let mut rules = 0;
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            rules += 1;
            let mut pat = line.as_bytes().to_vec();
            if pat.ends_with(b"/**") {
                pat.truncate(pat.len() - 3);
                while pat.len() > 1 && pat.ends_with(b"/") {
                    pat.pop();
                }
                prefixes.push(pat);
            } else if pat.iter().any(|b| matches!(b, b'*' | b'?' | b'[')) {
                globs.push(pat);
            } else {
                exact.insert(pat);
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
        for p in &self.prefixes {
            if path == p.as_slice()
                || (path.len() > p.len()
                    && path.starts_with(p)
                    && path[p.len()] == b'/')
            {
                return true;
            }
        }
        for g in &self.globs {
            if glob_match(g, path) {
                return true;
            }
        }
        false
    }

    pub fn rule_count(&self) -> usize {
        self.rules
    }
}
