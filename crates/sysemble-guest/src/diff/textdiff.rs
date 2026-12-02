//! Bounded line diff for text configuration files.
//!
//! Only files under `/etc`, `/usr/local/etc` and `/boot` are considered, only
//! if they are at most 64 KiB and look like text. The line diff has a window
//! and a hard line cap, so a huge file cannot make the report explode.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::diff::model::TextDiff;

pub const CONTENT_MAX_BYTES: u64 = 64 * 1024;
const LCS_CELL_LIMIT: usize = 4_000_000;

fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let mut buffer = Vec::new();
    file.by_ref().take(max + 1).read_to_end(&mut buffer).ok()?;
    if buffer.len() as u64 > max {
        return None;
    }
    Some(buffer)
}

fn looks_text(data: &[u8]) -> bool {
    let probe = &data[..data.len().min(4096)];
    !probe.contains(&0) && std::str::from_utf8(data).is_ok()
}

fn split_lines(data: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = data.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// `before`/`after` are `None` for an added or removed file.
pub fn diff_files(
    before: Option<&Path>,
    after: Option<&Path>,
    max_bytes: u64,
    max_lines: usize,
) -> Option<TextDiff> {
    let old_data = match before {
        Some(path) => read_capped(path, max_bytes)?,
        None => Vec::new(),
    };
    let new_data = match after {
        Some(path) => read_capped(path, max_bytes)?,
        None => Vec::new(),
    };
    if before.is_some() && !looks_text(&old_data) {
        return None;
    }
    if after.is_some() && !looks_text(&new_data) {
        return None;
    }
    let old_text = String::from_utf8(old_data).ok()?;
    let new_text = String::from_utf8(new_data).ok()?;
    let old_lines = split_lines(&old_text);
    let new_lines = split_lines(&new_text);
    if old_lines.is_empty() && new_lines.is_empty() {
        return None;
    }
    if old_lines.len().saturating_mul(new_lines.len()) > LCS_CELL_LIMIT {
        return Some(TextDiff {
            lines: vec![(
                '~',
                format!(
                    "file too large for a line diff ({} lines before, {} after); the sha256 fields are authoritative",
                    old_lines.len(),
                    new_lines.len()
                ),
            )],
            omitted_lines: 0,
            truncated: true,
        });
    }
    let operations = lcs(&old_lines, &new_lines);
    let mut window = trim_context(&operations);
    let mut omitted = window.omitted;
    let lines = std::mem::take(&mut window.lines);
    // Collapse very long unchanged runs inside the window.
    let mut collapsed: Vec<(char, String)> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if lines[index].0 != ' ' {
            collapsed.push(lines[index].clone());
            index += 1;
            continue;
        }
        let mut end = index;
        while end < lines.len() && lines[end].0 == ' ' {
            end += 1;
        }
        let run = end - index;
        if run > 6 {
            for line in &lines[index..index + 2] {
                collapsed.push(line.clone());
            }
            omitted += run - 4;
            collapsed.push(('~', format!("... {} unchanged lines ...", run - 4)));
            for line in &lines[end - 2..end] {
                collapsed.push(line.clone());
            }
        } else {
            for line in &lines[index..end] {
                collapsed.push(line.clone());
            }
        }
        index = end;
    }
    let mut truncated = omitted > 0;
    if collapsed.len() > max_lines {
        omitted += collapsed.len() - max_lines;
        collapsed.truncate(max_lines);
        truncated = true;
    }
    Some(TextDiff {
        lines: collapsed,
        omitted_lines: omitted,
        truncated,
    })
}

struct Window {
    lines: Vec<(char, String)>,
    omitted: usize,
}

fn trim_context(operations: &[(char, String)]) -> Window {
    let changes: Vec<usize> = operations
        .iter()
        .enumerate()
        .filter(|(_, (op, _))| *op != ' ')
        .map(|(index, _)| index)
        .collect();
    if changes.is_empty() {
        return Window {
            lines: Vec::new(),
            omitted: 0,
        };
    }
    let start = changes[0].saturating_sub(2);
    let end = (changes[changes.len() - 1] + 3).min(operations.len());
    Window {
        lines: operations[start..end].to_vec(),
        omitted: start + (operations.len() - end),
    }
}

fn lcs(old_lines: &[&str], new_lines: &[&str]) -> Vec<(char, String)> {
    let n = old_lines.len();
    let m = new_lines.len();
    let width = m + 1;
    let mut table = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i * width + j] = if old_lines[i] == new_lines[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let mut operations = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if old_lines[i] == new_lines[j] {
            operations.push((' ', old_lines[i].to_string()));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            operations.push(('-', old_lines[i].to_string()));
            i += 1;
        } else {
            operations.push(('+', new_lines[j].to_string()));
            j += 1;
        }
    }
    while i < n {
        operations.push(('-', old_lines[i].to_string()));
        i += 1;
    }
    while j < m {
        operations.push(('+', new_lines[j].to_string()));
        j += 1;
    }
    operations
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_diff_marks_additions_and_removals() {
        let old = ["a", "b", "c"];
        let new = ["a", "x", "c", "d"];
        let operations = lcs(&old, &new);
        assert!(operations.contains(&('-', "b".to_string())));
        assert!(operations.contains(&('+', "x".to_string())));
        assert!(operations.contains(&('+', "d".to_string())));
    }

    #[test]
    fn diff_is_bounded() {
        let dir =
            std::env::temp_dir().join(format!("sysemble-guest-textdiff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old_path = dir.join("old");
        let new_path = dir.join("new");
        let mut old = String::new();
        let mut new = String::new();
        for i in 0..1000 {
            old.push_str(&format!("line {i}\n"));
            new.push_str(&format!(
                "line {}\n",
                if i == 500 { "changed" } else { "same" }
            ));
        }
        std::fs::write(&old_path, &old).unwrap();
        std::fs::write(&new_path, &new).unwrap();
        let diff = diff_files(Some(&old_path), Some(&new_path), CONTENT_MAX_BYTES, 20).unwrap();
        assert!(diff.truncated);
        assert!(diff.omitted_lines > 0);
        assert!(diff.lines.len() <= 20);
        let _ = std::fs::remove_dir_all(dir);
    }
}
