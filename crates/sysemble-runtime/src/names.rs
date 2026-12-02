//! Workspace-name normalisation for `env up` without `--name`.

use std::path::Path;

/// Derive a workspace name from a repository directory.
///
/// Rule (reported in M1-4-5-6): take the last path component, lowercase it,
/// map every character outside `[a-z0-9-]` to `-`, collapse runs of `-`, trim
/// leading/trailing `-`, prefix `env-` when it does not start with a lowercase
/// letter, and truncate to 32 characters (trimming a trailing `-` again).
/// Empty input becomes `env`.
pub fn normalize_workspace_name(path: &Path) -> String {
    let raw = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut name = String::with_capacity(raw.len());
    for character in raw.chars() {
        if character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-' {
            name.push(character);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    while name.starts_with('-') {
        name.remove(0);
    }
    while name.ends_with('-') {
        name.pop();
    }
    if name.is_empty() {
        name.push_str("env");
    }
    if !name.starts_with(|character: char| character.is_ascii_lowercase()) {
        name.insert_str(0, "env-");
    }
    if name.len() > 32 {
        name.truncate(32);
        while name.ends_with('-') {
            name.pop();
        }
    }
    if name.is_empty() {
        "env".to_string()
    } else {
        name
    }
}

/// Resolve an optional explicit name, or derive one from the repository path.
pub fn resolve_name(explicit: Option<&str>, repo: &Path) -> String {
    match explicit {
        Some(name) => name.to_string(),
        None => normalize_workspace_name(repo),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_repository_directory_names() {
        assert_eq!(
            normalize_workspace_name(Path::new("/tmp/My Project!")),
            "my-project"
        );
        assert_eq!(normalize_workspace_name(Path::new("/tmp/---x---")), "x");
        assert_eq!(normalize_workspace_name(Path::new("/tmp/2fa")), "env-2fa");
        assert_eq!(normalize_workspace_name(Path::new("/")), "env");
        let long = "a".repeat(40);
        assert_eq!(normalize_workspace_name(Path::new(&long)).len(), 32);
    }
}
