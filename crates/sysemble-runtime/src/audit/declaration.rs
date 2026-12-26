//! The declaration of a system (`sysemble.dev/system/v1`) as a file: read
//! with everything wrong in it told by its field, and a draft written so
//! that a person sees at once what it is.

use sysemble_audit::system::{SystemDeclaration, SYSTEM_API_VERSION};

/// A declaration may name thousands of files; more than this is not one.
pub const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// What is wrong with a declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrong {
    /// It does not parse: where and why.
    Unparsable(String),
    /// Each by its field: `ports: 0 is not a port`.
    Fields(Vec<String>),
}

impl std::fmt::Display for Wrong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wrong::Unparsable(why) => write!(f, "{why}"),
            Wrong::Fields(problems) => write!(f, "{}", problems.join("; ")),
        }
    }
}

/// Read a declaration from its text.
pub fn read(text: &[u8]) -> Result<SystemDeclaration, Wrong> {
    let system: SystemDeclaration =
        serde_yaml::from_slice(text).map_err(|error| Wrong::Unparsable(error.to_string()))?;
    match system.problems() {
        problems if problems.is_empty() => Ok(system),
        problems => Err(Wrong::Fields(problems)),
    }
}

/// Whether `text` says that it is a declaration: by its `apiVersion`, right
/// or wrong in everything else.
pub fn claims_to_be_one(text: &str) -> bool {
    let family = |version: &str| {
        version
            .rsplit_once('/')
            .map(|(family, _)| family.to_string())
    };
    serde_yaml::from_str::<serde_yaml::Value>(text)
        .ok()
        .and_then(|value| family(value.get("apiVersion")?.as_str()?))
        .is_some_and(|named| Some(named) == family(SYSTEM_API_VERSION))
}

/// The text of a draft, with `heading` as the comment above it.
pub fn draft_text(draft: &SystemDeclaration, heading: &str) -> Result<String, String> {
    let body = serde_yaml::to_string(draft).map_err(|error| error.to_string())?;
    let mut text = String::new();
    for line in heading.lines() {
        text.push_str(&format!("# {line}\n"));
    }
    text.push_str(&body);
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "apiVersion: sysemble.dev/system/v1
name: Fieldbox
version: \"0.3\"
components:
  - {name: busybox, version: 1.36.1, license: GPL-2.0-only, files: [/bin/, /sbin/]}
accounts:
  root: {uid: 0, login: none}
ports: [8080]
privileged: []
shared_directories: [/tmp]
";

    #[test]
    fn the_example_of_the_contract_is_one() {
        let system = read(GOOD.as_bytes()).unwrap();
        assert_eq!(system.name, "Fieldbox");
        assert!(system.ports.contains(&8080));
        assert!(claims_to_be_one(GOOD));
        assert!(claims_to_be_one("apiVersion: sysemble.dev/system/v2\n"));
        for other in ["apiVersion: sysemble.dev/check/v1\n", "name: x\n", "{", ""] {
            assert!(!claims_to_be_one(other), "{other:?}");
        }
    }

    #[test]
    fn what_is_wrong_is_told_by_its_place() {
        let Wrong::Unparsable(why) =
            read(b"apiVersion: sysemble.dev/system/v1\nname: x\nprots: [1]\n").unwrap_err()
        else {
            panic!("it parsed");
        };
        assert!(why.contains("prots") && why.contains("line 3"), "{why}");
        let Wrong::Fields(problems) =
            read(b"apiVersion: sysemble.dev/system/v1\nname: \"\"\nports: [0]\n").unwrap_err()
        else {
            panic!("it did not parse");
        };
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("name:"), "{problems:?}");
    }

    #[test]
    fn a_draft_is_a_declaration_with_a_comment_above_it() {
        let system = read(GOOD.as_bytes()).unwrap();
        let text = draft_text(&system, "Drafted from a disk.\nRead it.").unwrap();
        assert!(
            text.starts_with("# Drafted from a disk.\n# Read it.\napiVersion:"),
            "{text}"
        );
        assert_eq!(read(text.as_bytes()).unwrap(), system);
    }
}
