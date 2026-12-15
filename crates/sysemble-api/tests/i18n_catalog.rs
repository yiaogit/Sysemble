//! The English catalog covers every text people and agents are shown.
//!
//! The source is written in Chinese and that text is the key (see
//! `sysemble_api::i18n`). These tests read the non-test source of the three
//! crates that write such text and require an English entry for every
//! Chinese string literal, so that a new or changed sentence cannot ship
//! without its translation; and they render the guide in English and require
//! that not one Chinese character is left.

use std::path::{Path, PathBuf};

use sysemble_api::i18n::{has, has_chinese, tr, Lang};

/// Texts written per language in the code rather than through the catalog.
fn written_per_language(text: &str) -> bool {
    // The guide's yes and no (`guide::yes_no`), and the command line's
    // hand-written guide sections, which have English constants of their own.
    text == "是"
        || text == "否"
        || text.starts_with("## 什么时候用 Sysemble\n")
        || text.starts_with("## 使用约定\n")
}

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .to_path_buf()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read source directory") {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "bin") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && !path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with("_tests.rs"))
        {
            out.push(path);
        }
    }
}

/// The string literals of `text` (comments skipped), with escapes and line
/// continuations resolved.
fn string_literals(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let at = |i: usize, s: &str| -> bool {
        s.chars()
            .enumerate()
            .all(|(k, c)| chars.get(i + k) == Some(&c))
    };
    while i < chars.len() {
        if at(i, "//") {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if at(i, "/*") {
            while i < chars.len() && !at(i, "*/") {
                i += 1;
            }
            i += 2;
            continue;
        }
        let boundary = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if chars[i] == 'r' && boundary {
            let mut j = i + 1;
            let mut hashes = 0;
            while chars.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) == Some(&'"') {
                let close: String = std::iter::once('"')
                    .chain(std::iter::repeat_n('#', hashes))
                    .collect();
                let start = j + 1;
                let mut end = start;
                while end < chars.len() && !at(end, &close) {
                    end += 1;
                }
                out.push(chars[start..end].iter().collect());
                i = end + close.chars().count();
                continue;
            }
        }
        if chars[i] == '\'' {
            // A character literal ('x', '\n', '\u{..}') or a lifetime.
            if chars.get(i + 1) == Some(&'\\') {
                let mut j = i + 2;
                while j < chars.len() && chars[j] != '\'' {
                    j += 1;
                }
                i = j + 1;
            } else if chars.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }
        if chars[i] == '"' {
            let mut j = i + 1;
            let mut buf = String::new();
            while j < chars.len() && chars[j] != '"' {
                if chars[j] == '\\' {
                    let next = chars[j + 1];
                    match next {
                        '\n' => {
                            j += 2;
                            while j < chars.len() && chars[j].is_whitespace() {
                                j += 1;
                            }
                            continue;
                        }
                        'n' => buf.push('\n'),
                        't' => buf.push('\t'),
                        'r' => buf.push('\r'),
                        '0' => buf.push('\0'),
                        'u' => {
                            let close = (j..chars.len()).find(|&k| chars[k] == '}').unwrap();
                            let hex: String = chars[j + 3..close].iter().collect();
                            buf.push(
                                char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap(),
                            );
                            j = close + 1;
                            continue;
                        }
                        'x' => {
                            let hex: String = chars[j + 2..j + 4].iter().collect();
                            buf.push(char::from(u8::from_str_radix(&hex, 16).unwrap()));
                            j += 4;
                            continue;
                        }
                        other => buf.push(other),
                    }
                    j += 2;
                    continue;
                }
                buf.push(chars[j]);
                j += 1;
            }
            out.push(buf);
            i = j + 1;
            continue;
        }
        i += 1;
    }
    out
}

#[test]
fn every_chinese_string_in_the_source_has_an_english_entry() {
    let mut missing = Vec::new();
    let mut seen = 0;
    for krate in ["sysemble-api", "sysemble-cli", "sysemble-runtime"] {
        let mut files = Vec::new();
        rust_files(&crates_dir().join(krate).join("src"), &mut files);
        files.sort();
        for file in files {
            let text = std::fs::read_to_string(&file).expect("read source");
            let body = text.split("#[cfg(test)]").next().unwrap_or("");
            for literal in string_literals(body) {
                if !has_chinese(&literal) || written_per_language(&literal) {
                    continue;
                }
                seen += 1;
                if !has(Lang::En, &literal) {
                    missing.push(format!(
                        "{}: {:?}",
                        file.strip_prefix(crates_dir()).unwrap().display(),
                        literal
                    ));
                }
            }
        }
    }
    assert!(
        seen > 100,
        "the scan found only {seen} texts; is it reading the source?"
    );
    assert!(
        missing.is_empty(),
        "{} texts have no English entry in crates/sysemble-api/i18n/en/*.json:\n{}",
        missing.len(),
        missing.join("\n")
    );
}

#[test]
fn the_english_guide_has_no_chinese_left() {
    let text = sysemble_api::guide::render(Lang::En);
    let left: Vec<&str> = text.lines().filter(|line| has_chinese(line)).collect();
    assert!(
        left.is_empty(),
        "{} lines of the English guide still have Chinese:\n{}",
        left.len(),
        left.join("\n")
    );
    // Codes, names and fields are the same in both languages.
    let chinese = sysemble_api::guide::render(Lang::Zh);
    for spec in sysemble_api::METHODS {
        let heading = format!("## `{}`", spec.name);
        assert!(text.contains(&heading) && chinese.contains(&heading));
    }
    for code in sysemble_api::ErrorCode::ALL {
        assert_eq!(
            text.contains(code.as_str()),
            chinese.contains(code.as_str()),
            "{code:?} appears in one language only"
        );
    }
}

#[test]
fn every_error_description_and_registry_text_reads_in_english() {
    for code in sysemble_api::ErrorCode::ALL {
        assert!(!has_chinese(code.description_in(Lang::En)), "{code:?}");
        assert_eq!(code.description_in(Lang::Zh), code.description());
    }
    for spec in sysemble_api::METHODS {
        for text in [spec.summary, spec.description] {
            assert!(!has_chinese(tr(Lang::En, text)), "{}: {text}", spec.name);
        }
        for arg in spec.cli_args {
            assert!(
                !has_chinese(tr(Lang::En, arg.help)),
                "{}: {}",
                spec.name,
                arg.help
            );
            if let Some(value) = arg.value_name {
                assert!(!has_chinese(tr(Lang::En, value)), "{}: {value}", spec.name);
            }
        }
    }
}

#[test]
fn the_literal_scanner_reads_escapes_continuations_and_skips_comments() {
    let source = r#"
        // "注释" is skipped
        let a = "一\"二\\三";
        let b = "前\
                 后";
        let c = r"原样\n";
        let d = '"';
        /* "块注释" */
        let e = "{n} 条";
    "#;
    assert_eq!(
        string_literals(source),
        vec!["一\"二\\三", "前后", "原样\\n", "{n} 条"]
    );
}
