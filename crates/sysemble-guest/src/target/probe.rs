//! Read-only description of paths under a target's work root.
//!
//! The work root is writable by the target side, so the host does not inspect
//! it directly.  This command resolves symlinks and answers only about paths
//! whose real location stays below the canonical work root.

use std::fs::{self, File};
use std::path::Path;

use serde_json::{json, Value};

use crate::target::error::Failure;

const MAX_FILES: usize = 64;
const MAX_PATH_BYTES: usize = 4096;

pub fn run(work_root: &Path, files: &[String]) -> Result<Value, Failure> {
    if files.is_empty() {
        return Err(Failure::usage("at least one --file is required"));
    }
    if files.len() > MAX_FILES {
        return Err(Failure::usage(format!(
            "at most {MAX_FILES} --file options are allowed (got {})",
            files.len()
        )));
    }
    if !work_root.is_absolute() {
        return Err(Failure::usage("--work-root must be an absolute path"));
    }
    let root = fs::canonicalize(work_root).map_err(|_| {
        Failure::usage(format!(
            "--work-root is not an existing directory: {}",
            work_root.display()
        ))
    })?;
    let metadata = fs::metadata(&root).map_err(|_| {
        Failure::usage(format!(
            "--work-root is not an existing directory: {}",
            work_root.display()
        ))
    })?;
    if !metadata.is_dir() {
        return Err(Failure::usage(format!(
            "--work-root is not an existing directory: {}",
            work_root.display()
        )));
    }
    for (index, file) in files.iter().enumerate() {
        if let Some(reason) = invalid_file(file) {
            return Err(Failure::usage(format!(
                "--file {} is invalid: {reason}",
                index + 1
            )));
        }
    }
    let mut answers = Vec::with_capacity(files.len());
    for file in files {
        answers.push(probe_one(&root, file));
    }
    Ok(json!({ "files": answers }))
}

fn invalid_file(file: &str) -> Option<String> {
    if file.is_empty() {
        return Some("the path must not be empty".to_string());
    }
    if file.starts_with('/') {
        return Some("the path must not start with `/`".to_string());
    }
    if file.as_bytes().contains(&0) {
        return Some("the path must not contain a NUL byte".to_string());
    }
    if file.len() > MAX_PATH_BYTES {
        return Some(format!("the path must be at most {MAX_PATH_BYTES} bytes"));
    }
    for component in file.split('/') {
        if component.is_empty() {
            return Some("the path must not contain an empty component".to_string());
        }
        if component == "." || component == ".." {
            return Some("the path must not contain `.` or `..` components".to_string());
        }
    }
    None
}

fn probe_one(root: &Path, relative: &str) -> Value {
    let mut current = root.to_path_buf();
    let components: Vec<&str> = relative.split('/').collect();
    for (index, component) in components.iter().enumerate() {
        let last = index + 1 == components.len();
        let candidate = current.join(component);
        let metadata = match fs::symlink_metadata(&candidate) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return answer(relative, "missing", None, None);
            }
            Err(_) => return answer(relative, "other", None, None),
        };
        if metadata.file_type().is_symlink() {
            let real = match fs::canonicalize(&candidate) {
                Ok(real) => real,
                Err(_) => return answer(relative, "other", None, None),
            };
            if !under(root, &real) {
                return answer(relative, "other", None, None);
            }
            if last {
                return classify(relative, &real);
            }
            current = real;
            continue;
        }
        if last {
            return classify(relative, &candidate);
        }
        if !metadata.is_dir() {
            return answer(relative, "other", None, None);
        }
        current = candidate;
    }
    // The validation above rejects empty paths, so this is unreachable.
    answer(relative, "missing", None, None)
}

fn under(root: &Path, real: &Path) -> bool {
    real == root || real.starts_with(root)
}

fn classify(relative: &str, real: &Path) -> Value {
    let metadata = match fs::metadata(real) {
        Ok(metadata) => metadata,
        Err(_) => return answer(relative, "other", None, None),
    };
    let kind = metadata.file_type();
    if kind.is_file() {
        let readable = File::open(real).is_ok();
        answer(relative, "file", Some(metadata.len()), Some(readable))
    } else if kind.is_dir() {
        answer(relative, "dir", None, None)
    } else {
        answer(relative, "other", None, None)
    }
}

fn answer(relative: &str, kind: &str, bytes: Option<u64>, readable: Option<bool>) -> Value {
    let mut value = json!({"path": relative, "kind": kind});
    if let Some(bytes) = bytes {
        value["bytes"] = json!(bytes);
    }
    if let Some(readable) = readable {
        value["readable"] = json!(readable);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::invalid_file;

    #[test]
    fn a_nul_byte_is_rejected_by_the_shared_validator() {
        assert!(invalid_file("a\0b").is_some());
    }
}
