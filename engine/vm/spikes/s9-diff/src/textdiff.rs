//! Bounded line diff for text configuration files.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::model::TextDiff;

pub const DEFAULT_CONTENT_MAX_BYTES: u64 = 64 * 1024;
const LCS_CELL_LIMIT: usize = 4_000_000;

fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let mut buf = Vec::new();
    f.by_ref().take(max + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max {
        return None;
    }
    Some(buf)
}

fn looks_text(data: &[u8]) -> bool {
    let probe = &data[..data.len().min(4096)];
    !probe.contains(&0) && std::str::from_utf8(data).is_ok()
}

fn split_lines(data: &str) -> Vec<&str> {
    let mut v: Vec<&str> = data.split('\n').collect();
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// `before`/`after` are `None` for an added/removed file.
pub fn make_diff(
    before: Option<&Path>,
    after: Option<&Path>,
    max_bytes: u64,
    max_lines: usize,
) -> Option<TextDiff> {
    let old_data = match before {
        Some(p) => read_capped(p, max_bytes)?,
        None => Vec::new(),
    };
    let new_data = match after {
        Some(p) => read_capped(p, max_bytes)?,
        None => Vec::new(),
    };
    if before.is_some() && !looks_text(&old_data) {
        return None;
    }
    if after.is_some() && !looks_text(&new_data) {
        return None;
    }
    let old_s = String::from_utf8(old_data).ok()?;
    let new_s = String::from_utf8(new_data).ok()?;
    let a = split_lines(&old_s);
    let b = split_lines(&new_s);
    if a.is_empty() && b.is_empty() {
        return None;
    }
    if a.len().saturating_mul(b.len()) > LCS_CELL_LIMIT {
        return Some(TextDiff {
            lines: vec![(
                '~',
                format!(
                    "file too large for line diff ({} lines before, {} after); sha256 above is authoritative",
                    a.len(),
                    b.len()
                ),
            )],
            omitted_lines: 0,
            truncated: true,
        });
    }
    let ops = lcs(&a, &b);
    let mut window = trim_context(&ops);
    let mut omitted = window.omitted;
    let lines = std::mem::take(&mut window.lines);
    // Collapse very long unchanged runs inside the window.
    let mut collapsed: Vec<(char, String)> = Vec::new();
    let mut idx = 0;
    while idx < lines.len() {
        if lines[idx].0 != ' ' {
            collapsed.push(lines[idx].clone());
            idx += 1;
            continue;
        }
        let mut end = idx;
        while end < lines.len() && lines[end].0 == ' ' {
            end += 1;
        }
        let run = end - idx;
        if run > 6 {
            for l in &lines[idx..idx + 2] {
                collapsed.push(l.clone());
            }
            omitted += run - 4;
            collapsed.push(('~', format!("... {} unchanged lines ...", run - 4)));
            for l in &lines[end - 2..end] {
                collapsed.push(l.clone());
            }
        } else {
            for l in &lines[idx..end] {
                collapsed.push(l.clone());
            }
        }
        idx = end;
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

fn trim_context(ops: &[(char, String)]) -> Window {
    let changes: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, (op, _))| *op != ' ')
        .map(|(i, _)| i)
        .collect();
    if changes.is_empty() {
        return Window {
            lines: Vec::new(),
            omitted: 0,
        };
    }
    let start = changes[0].saturating_sub(2);
    let end = (changes[changes.len() - 1] + 3).min(ops.len());
    Window {
        lines: ops[start..end].to_vec(),
        omitted: start + (ops.len() - end),
    }
}

fn lcs(a: &[&str], b: &[&str]) -> Vec<(char, String)> {
    let n = a.len();
    let m = b.len();
    let w = m + 1;
    let mut dp = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * w + j] = if a[i] == b[j] {
                dp[(i + 1) * w + j + 1] + 1
            } else {
                dp[(i + 1) * w + j].max(dp[i * w + j + 1])
            };
        }
    }
    let mut ops = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            ops.push((' ', a[i].to_string()));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * w + j] >= dp[i * w + j + 1] {
            ops.push(('-', a[i].to_string()));
            i += 1;
        } else {
            ops.push(('+', b[j].to_string()));
            j += 1;
        }
    }
    while i < n {
        ops.push(('-', a[i].to_string()));
        i += 1;
    }
    while j < m {
        ops.push(('+', b[j].to_string()));
        j += 1;
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_small() {
        let a = ["a", "b", "c"];
        let b = ["a", "x", "c", "d"];
        let ops = lcs(&a, &b);
        assert!(ops.contains(&('-', "b".to_string())));
        assert!(ops.contains(&('+', "x".to_string())));
        assert!(ops.contains(&('+', "d".to_string())));
    }
}
