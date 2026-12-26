//! Which files a declaration's components claim.

use std::collections::HashSet;

use crate::system::Component;
use crate::text::{fits, meant};
use crate::tree::{join, split, Tree};

/// What the components say is theirs, by where it really is.
#[derive(Debug, Default)]
pub(crate) struct Claims {
    files: HashSet<Vec<u8>>,
    /// Whole directories, with everything below them.
    directories: HashSet<Vec<u8>>,
    /// Paths with a `*`, part by part; `true` for a whole directory.
    patterns: Vec<(Vec<Vec<u8>>, bool)>,
}

fn parts(path: &[u8]) -> Vec<&[u8]> {
    path.split(|b| *b == b'/')
        .filter(|p| !p.is_empty())
        .collect()
}

/// Only `*` means something in a declaration; `/usr/bin/[` is a program.
fn only_stars(part: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(part.len());
    for byte in part {
        if matches!(byte, b'?' | b'[' | b'\\') {
            out.push(b'\\');
        }
        out.push(*byte);
    }
    out
}

impl Claims {
    pub fn read(tree: &Tree, components: &[Component]) -> Claims {
        let mut claims = Claims::default();
        for file in components.iter().flat_map(|component| &component.files) {
            let (path, whole) = match file.strip_suffix('/') {
                Some(path) => (meant(path), true),
                None => (meant(file), false),
            };
            let path = &path[..];
            if !path.contains(&b'*') {
                if whole {
                    claims
                        .directories
                        .insert(tree.directory(path).unwrap_or_else(|| path.to_vec()));
                } else {
                    claims
                        .files
                        .insert(tree.placed(path).unwrap_or_else(|| path.to_vec()));
                }
                continue;
            }
            // Follow the links in front of the first `*`.
            let star = path.iter().position(|b| *b == b'*').unwrap_or(0);
            let (plain, _) = split(&path[..star + 1]);
            let behind = path[plain.len()..].to_vec();
            let plain = tree.directory(plain).unwrap_or_else(|| plain.to_vec());
            let real = join(&plain, behind.strip_prefix(b"/").unwrap_or(&behind));
            claims
                .patterns
                .push((parts(&real).into_iter().map(only_stars).collect(), whole));
        }
        claims
    }

    /// Whether a component has this file.
    pub fn has(&self, path: &[u8]) -> bool {
        if self.files.contains(path) {
            return true;
        }
        let mut above = split(path).0;
        while above.len() > 1 {
            if self.directories.contains(above) {
                return true;
            }
            above = split(above).0;
        }
        if self.patterns.is_empty() {
            return false;
        }
        let parts = parts(path);
        self.patterns.iter().any(|(pattern, whole)| {
            let length = if *whole {
                parts.len() > pattern.len()
            } else {
                parts.len() == pattern.len()
            };
            length && pattern.iter().zip(&parts).all(|(p, part)| fits(p, part))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    fn claims(little: &Little, files: &[&str]) -> Claims {
        let component = Component {
            name: "x".to_string(),
            version: "1".to_string(),
            license: None,
            source: None,
            files: files.iter().map(|file| file.to_string()).collect(),
        };
        Claims::read(&little.tree, &[component])
    }

    #[test]
    fn files_directories_and_patterns_are_claimed() {
        let little = Little::new();
        little.dir("/usr/bin", 0o755).link("/bin", "usr/bin");
        let claims = claims(
            &little,
            &[
                "/bin/",
                "/init",
                "/usr/lib/libssl.so*",
                "/opt/*/lib/",
                "/usr/bin2/[",
            ],
        );
        for path in [
            "/usr/bin/su",
            "/usr/bin/deep/er",
            "/init",
            "/usr/lib/libssl.so.3",
            "/opt/a/lib/x",
            "/opt/a/lib/x/y",
            "/usr/bin2/[",
        ] {
            assert!(claims.has(path.as_bytes()), "{path}");
        }
        for path in [
            "/usr/lib/libssl.so/x",
            "/usr/lib/.libssl.so",
            "/opt/.a/lib/x",
            "/opt/a/lib",
            "/opt/a/bin/x",
            "/init/x",
            "/usr/bin2/a",
        ] {
            assert!(!claims.has(path.as_bytes()), "{path}");
        }
    }
}
