//! The declaration of a system (`sysemble.dev/system/v1`): what its maker
//! says it is made of and what it is meant to allow.
//!
//! A distribution has a package database that says where every file came from;
//! a system under construction has not. The declaration takes its place, and
//! more: **what it does not name is a finding**, so an empty list means none.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub const SYSTEM_API_VERSION: &str = "sysemble.dev/system/v1";

/// No list of a declaration is longer.
pub const LIST_MAX: usize = 4096;

/// What a system is said to be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SystemDeclaration {
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    /// 系统的名字，给人看。
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 程序该是哪种体系结构：`aarch64`、`x86_64`、`armv7`、`riscv64`。不写时以盘上多数程序的为准。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<Arch>,
    /// 根文件系统在第几个分区；不写时自己找。没有分区表的盘不写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_partition: Option<u32>,
    /// 系统由哪些部件组成，各自放了哪些文件。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Component>,
    /// 有哪些账户，各自能不能登录。没有写的账户都算问题。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub accounts: BTreeMap<String, Account>,
    /// 该开着的 TCP 端口。没有写的都不该开。
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub ports: BTreeSet<u16>,
    /// 以文件所有者或所属组的身份、或带着额外能力运行的程序（setuid、setgid、文件能力），写绝对路径。
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub privileged: BTreeSet<String>,
    /// 谁都可以往里写的目录，写绝对路径。
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub shared_directories: BTreeSet<String>,
    /// 本来就该在盘上的私钥、口令一类的文件，写绝对路径。
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub secrets: BTreeSet<String>,
    /// 看过、决定接受的问题，每一条要写理由。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept: Vec<Accepted>,
}

/// One thing the system is made of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// 源码从哪里来：网址，或仓库里的路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// 它放在系统里的文件：绝对路径；`/usr/share/zoneinfo/` 这样以 `/` 结尾的是整个目录；路径的一段里可以有 `*`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub uid: u32,
    #[serde(default)]
    pub login: Login,
}

/// How one may log in as an account.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Login {
    /// 不能登录。
    #[default]
    None,
    /// 只能用钥匙。
    Key,
    /// 可以用口令。
    Password,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Arch {
    #[serde(rename = "aarch64")]
    Aarch64,
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(rename = "armv7")]
    Armv7,
    #[serde(rename = "riscv64")]
    Riscv64,
}

/// A finding somebody has looked at and accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Accepted {
    /// 哪一条规则（`sysemble audit --rules` 列出全部）。
    pub rule: String,
    /// 只接受这一处：结果里 `what` 的原文。不写就是这条规则的全部。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    /// 为什么可以接受。会写进证据。
    pub because: String,
}

/// An absolute path without `.`, `..`, empty segments or a trailing slash.
fn plain_path(path: &str) -> bool {
    path.len() > 1
        && path.len() <= 4096
        && path.starts_with('/')
        && !path.contains('\0')
        && path[1..]
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

impl SystemDeclaration {
    /// Everything wrong with it, by field; empty when it can be used.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.api_version != SYSTEM_API_VERSION {
            problems.push(format!(
                "apiVersion: `{}` is not `{SYSTEM_API_VERSION}`",
                self.api_version
            ));
        }
        if self.name.trim().is_empty() {
            problems.push("name: must not be empty".to_string());
        }
        for (field, length) in [
            ("components", self.components.len()),
            ("accounts", self.accounts.len()),
            ("ports", self.ports.len()),
            ("privileged", self.privileged.len()),
            ("shared_directories", self.shared_directories.len()),
            ("secrets", self.secrets.len()),
            ("accept", self.accept.len()),
        ] {
            if length > LIST_MAX {
                problems.push(format!("{field}: {length} entries; at most {LIST_MAX}"));
            }
        }
        if self.root_partition == Some(0) {
            problems.push("root_partition: partitions are counted from 1".to_string());
        }
        if self.ports.contains(&0) {
            problems.push("ports: 0 is not a port".to_string());
        }
        for (field, paths) in [
            ("privileged", &self.privileged),
            ("shared_directories", &self.shared_directories),
            ("secrets", &self.secrets),
        ] {
            for path in paths {
                if !plain_path(path) {
                    problems.push(format!(
                        "{field}: `{path}` is not an absolute path (no `.`, `..` or `/` at its end)"
                    ));
                }
            }
        }
        let mut names = BTreeSet::new();
        for (index, component) in self.components.iter().enumerate() {
            let field = format!("components[{index}]");
            if component.name.trim().is_empty() || component.version.trim().is_empty() {
                problems.push(format!("{field}: `name` and `version` must not be empty"));
            }
            if !names.insert((&component.name, &component.version)) {
                problems.push(format!(
                    "{field}: `{} {}` is written twice",
                    component.name, component.version
                ));
            }
            if component.files.len() > LIST_MAX {
                problems.push(format!(
                    "{field}.files: {} entries; at most {LIST_MAX}: name directories",
                    component.files.len()
                ));
            }
            for file in &component.files {
                let path = file.strip_suffix('/').unwrap_or(file);
                if !plain_path(path) {
                    problems.push(format!(
                        "{field}.files: `{file}` is not an absolute path; end it with `/` for a whole directory"
                    ));
                }
            }
        }
        for name in self.accounts.keys() {
            let plain = !name.is_empty()
                && name.len() <= 32
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'$'));
            if !plain {
                problems.push(format!("accounts: `{name}` is not the name of an account"));
            }
        }
        for (index, accepted) in self.accept.iter().enumerate() {
            let field = format!("accept[{index}]");
            if crate::catalogue::find(&accepted.rule).is_none() {
                problems.push(format!(
                    "{field}.rule: there is no rule `{}`",
                    accepted.rule
                ));
            }
            if accepted.because.trim().is_empty() {
                problems.push(format!("{field}.because: say why it can be accepted"));
            }
        }
        problems
    }

    /// Why the finding `what` of `rule` is accepted, when it is.
    pub fn accepted(&self, rule: &str, what: &str) -> Option<&str> {
        self.accept
            .iter()
            .find(|accepted| {
                accepted.rule == rule && accepted.what.as_deref().is_none_or(|only| only == what)
            })
            .map(|accepted| accepted.because.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(value: serde_json::Value) -> SystemDeclaration {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn the_smallest_one_allows_nothing() {
        let system = read(json!({"apiVersion": SYSTEM_API_VERSION, "name": "Fieldbox"}));
        assert_eq!(system.problems(), Vec::<String>::new());
        assert!(system.accounts.is_empty() && system.privileged.is_empty());
        // What was left out is left out again.
        assert_eq!(
            serde_json::to_value(&system).unwrap(),
            json!({"apiVersion": SYSTEM_API_VERSION, "name": "Fieldbox"})
        );
    }

    #[test]
    fn what_is_wrong_is_named_by_its_field() {
        let system = read(json!({
            "apiVersion": "sysemble.dev/system/v2",
            "name": " ",
            "root_partition": 0,
            "ports": [0, 22],
            "privileged": ["bin/su", "/usr/../bin/su"],
            "shared_directories": ["/tmp/"],
            "components": [
                {"name": "busybox", "version": "1.36.1", "files": ["/bin/", "/etc/*.conf"]},
                {"name": "busybox", "version": "1.36.1", "files": ["bin"]},
                {"name": "", "version": "1"}
            ],
            "accounts": {"a b": {"uid": 1}},
            "accept": [{"rule": "no-such-rule", "because": ""}]
        }));
        let problems = system.problems();
        for field in [
            "apiVersion:",
            "name:",
            "root_partition:",
            "ports:",
            "privileged: `bin/su`",
            "privileged: `/usr/../bin/su`",
            "shared_directories:",
            "components[1]: `busybox 1.36.1`",
            "components[1].files: `bin`",
            "components[2]:",
            "accounts: `a b`",
            "accept[0].rule:",
            "accept[0].because:",
        ] {
            assert!(
                problems.iter().any(|p| p.starts_with(field)),
                "{field}: {problems:?}"
            );
        }
        assert!(
            !problems.iter().any(|p| p.starts_with("components[0]")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_word_it_does_not_know_is_refused() {
        let error = serde_json::from_value::<SystemDeclaration>(
            json!({"apiVersion": SYSTEM_API_VERSION, "name": "x", "prots": [22]}),
        )
        .unwrap_err();
        assert!(error.to_string().contains("prots"), "{error}");
    }

    #[test]
    fn one_place_or_the_whole_rule_is_accepted() {
        let system = read(json!({
            "apiVersion": SYSTEM_API_VERSION, "name": "x",
            "accept": [
                {"rule": "programs-hardened", "what": "/bin/old", "because": "goes away in 0.4"},
                {"rule": "no-secrets-on-disk", "because": "test image"}
            ]
        }));
        assert_eq!(system.problems(), Vec::<String>::new());
        assert_eq!(
            system.accepted("programs-hardened", "/bin/old"),
            Some("goes away in 0.4")
        );
        assert_eq!(system.accepted("programs-hardened", "/bin/new"), None);
        assert_eq!(
            system.accepted("no-secrets-on-disk", "/root/id"),
            Some("test image")
        );
    }
}
