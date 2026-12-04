//! Boot-stage rules: what they look like and what makes a set of them
//! acceptable (design 0010 §2).
//!
//! The rules are data, in `engine/rules/boot/*.yaml`, and are built into the
//! runtime. Nothing here reads a file at run time and nothing a user writes
//! is ever taken as a rule.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use sysemble_api::Stage;

/// The only version of the rule files there is.
pub const RULES_API_VERSION: &str = "sysemble.dev/boot-rules/v1";

/// Most characters of a `literal`.
pub const LITERAL_MAX_CHARACTERS: usize = 200;

/// Most characters of a `regex`, as written.
pub const REGEX_MAX_CHARACTERS: usize = 500;

/// Most characters of an `id`.
const ID_MAX_CHARACTERS: usize = 48;

/// Where a rule looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleSource {
    /// The serial log, line by line.
    Serial,
    /// The lines read off the screen: the text buffer, or text recognition.
    Screen,
}

/// The bootloaders a rule can be for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bootloader {
    #[serde(rename = "grub")]
    Grub,
    #[serde(rename = "systemd-boot")]
    SystemdBoot,
    #[serde(rename = "u-boot")]
    UBoot,
    #[serde(rename = "isolinux")]
    Isolinux,
}

/// The init systems a rule can be for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Init {
    #[serde(rename = "systemd")]
    Systemd,
    #[serde(rename = "openrc")]
    Openrc,
    #[serde(rename = "busybox")]
    Busybox,
}

/// What a rule `applies_to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Bootloader(Bootloader),
    Init(Init),
}

impl Family {
    /// The family a name of the rule files stands for.
    pub fn named(name: &str) -> Option<Family> {
        Some(match name {
            "grub" => Family::Bootloader(Bootloader::Grub),
            "systemd-boot" => Family::Bootloader(Bootloader::SystemdBoot),
            "u-boot" => Family::Bootloader(Bootloader::UBoot),
            "isolinux" => Family::Bootloader(Bootloader::Isolinux),
            "systemd" => Family::Init(Init::Systemd),
            "openrc" => Family::Init(Init::Openrc),
            "busybox" => Family::Init(Init::Busybox),
            _ => return None,
        })
    }

    /// Whether a rule of this family may point at `stage`: a bootloader's
    /// words say "bootloader", an init system's say "init" or "login".
    fn may_point_at(self, stage: Stage) -> bool {
        match self {
            Family::Bootloader(_) => stage == Stage::Bootloader,
            Family::Init(_) => matches!(stage, Stage::Init | Stage::Login),
        }
    }
}

#[derive(Debug, Clone)]
enum Matcher {
    /// The substring, and the same with every run of blanks as one.
    Literal {
        exact: String,
        squeezed: String,
    },
    Regex(Regex),
}

/// One rule, ready to be tried on a line.
#[derive(Debug, Clone)]
pub struct Rule {
    pub id: String,
    pub stage: Stage,
    pub source: RuleSource,
    pub family: Option<Family>,
    matcher: Matcher,
}

/// Runs of blanks become one blank, and blanks at the ends go.
pub fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Rule {
    /// Whether `line` is one this rule is about. `spacing_kept` is false for
    /// text read off a picture, whose spacing is not the screen's: `line`
    /// must then already be squeezed, and a literal is compared squeezed too.
    pub fn matches(&self, line: &str, spacing_kept: bool) -> bool {
        match &self.matcher {
            Matcher::Literal { exact, .. } if spacing_kept => line.contains(exact.as_str()),
            Matcher::Literal { squeezed, .. } => line.contains(squeezed.as_str()),
            Matcher::Regex(regex) => regex.is_match(line),
        }
    }
}

/// A set of rules that passed every check, in the order they are tried.
#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    #[serde(rename = "apiVersion")]
    api_version: String,
    rules: Vec<RawRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    id: String,
    stage: Stage,
    source: RuleSource,
    #[serde(default)]
    literal: Option<String>,
    #[serde(default)]
    regex: Option<String>,
    #[serde(default)]
    applies_to: Option<String>,
}

fn id_is_well_formed(id: &str) -> bool {
    let mut characters = id.chars();
    characters.next().is_some_and(|c| c.is_ascii_lowercase())
        && id.len() <= ID_MAX_CHARACTERS
        && characters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn matcher_of(raw: &RawRule) -> Result<Matcher, String> {
    match (&raw.literal, &raw.regex) {
        (Some(literal), None) => {
            if literal.is_empty() || literal.chars().count() > LITERAL_MAX_CHARACTERS {
                return Err(format!(
                    "`literal` must have 1 to {LITERAL_MAX_CHARACTERS} characters"
                ));
            }
            if literal.contains(['\n', '\r']) {
                return Err("`literal` must not contain a line break".to_string());
            }
            let squeezed = squeezed(literal);
            if squeezed.is_empty() {
                return Err("`literal` must not be blanks only".to_string());
            }
            Ok(Matcher::Literal {
                exact: literal.clone(),
                squeezed,
            })
        }
        (None, Some(pattern)) => {
            if pattern.chars().count() > REGEX_MAX_CHARACTERS {
                return Err(format!(
                    "`regex` must have at most {REGEX_MAX_CHARACTERS} characters"
                ));
            }
            let regex = Regex::new(pattern)
                .map_err(|error| format!("`regex` does not compile: {error}"))?;
            if regex.is_match("") {
                return Err("`regex` must not match an empty line".to_string());
            }
            Ok(Matcher::Regex(regex))
        }
        _ => Err("exactly one of `literal` and `regex` must be given".to_string()),
    }
}

impl RuleSet {
    /// The rules of `files` (name, YAML text), files in the order of their
    /// names. The first thing wrong with any of them refuses the whole set.
    pub fn parse(files: &[(&str, &str)]) -> Result<RuleSet, String> {
        let mut files: Vec<&(&str, &str)> = files.iter().collect();
        files.sort_by_key(|(name, _)| *name);
        let mut seen = BTreeSet::new();
        let mut rules = Vec::new();
        for (name, text) in files {
            let file: RuleFile =
                serde_yaml::from_str(text).map_err(|error| format!("{name}: {error}"))?;
            if file.api_version != RULES_API_VERSION {
                return Err(format!(
                    "{name}: apiVersion: expected `{RULES_API_VERSION}`"
                ));
            }
            if file.rules.is_empty() {
                // A file that lost its rules would otherwise go unnoticed.
                return Err(format!("{name}: `rules` is empty"));
            }
            for (index, raw) in file.rules.iter().enumerate() {
                let wrong = |what: String| {
                    let which = if id_is_well_formed(&raw.id) {
                        format!("rule `{}`", raw.id)
                    } else {
                        format!("rule {}", index + 1)
                    };
                    format!("{name}: {which}: {what}")
                };
                if !id_is_well_formed(&raw.id) {
                    return Err(wrong(
                        "`id` must be a lower-case letter followed by at most 47 lower-case letters, digits or `-`".to_string(),
                    ));
                }
                if !seen.insert(raw.id.clone()) {
                    return Err(wrong("this `id` is used twice".to_string()));
                }
                let family = match raw.applies_to.as_deref() {
                    None => None,
                    Some(named) => Some(
                        Family::named(named)
                            .ok_or_else(|| wrong(format!("`applies_to: {named}` is not known")))?,
                    ),
                };
                if let Some(family) = family {
                    if !family.may_point_at(raw.stage) {
                        return Err(wrong(format!(
                            "a rule for `{}` cannot point at the stage `{}`",
                            raw.applies_to.as_deref().unwrap_or(""),
                            raw.stage.as_str()
                        )));
                    }
                }
                rules.push(Rule {
                    id: raw.id.clone(),
                    stage: raw.stage,
                    source: raw.source,
                    family,
                    matcher: matcher_of(raw).map_err(wrong)?,
                });
            }
        }
        Ok(RuleSet { rules })
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// The rule with this `id`.
    pub fn rule(&self, id: &str) -> Option<&Rule> {
        self.rules.iter().find(|rule| rule.id == id)
    }
}

macro_rules! rule_file {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../engine/rules/boot/",
                $name
            )),
        )
    };
}

/// Every file of `engine/rules/boot/`. A test holds this list to the
/// directory.
pub const BUILT_IN_FILES: &[(&str, &str)] = &[
    rule_file!("firmware.yaml"),
    rule_file!("grub.yaml"),
    rule_file!("linux.yaml"),
    rule_file!("systemd.yaml"),
];

/// The rules this build carries, or what is wrong with them. A test keeps
/// the second from happening.
pub fn built_in() -> Result<&'static RuleSet, &'static str> {
    static RULES: OnceLock<Result<RuleSet, String>> = OnceLock::new();
    RULES
        .get_or_init(|| RuleSet::parse(BUILT_IN_FILES))
        .as_ref()
        .map_err(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rules: &str) -> String {
        format!("apiVersion: {RULES_API_VERSION}\nrules:\n{rules}")
    }

    fn refused(rules: &str) -> String {
        RuleSet::parse(&[("a.yaml", &file(rules))]).unwrap_err()
    }

    #[test]
    fn the_rules_in_the_repository_are_acceptable_and_all_of_them_are_built_in() {
        let set = built_in().unwrap();
        assert!(!set.rules().is_empty());
        let directory =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/rules/boot");
        let mut on_disk: Vec<String> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        on_disk.sort();
        let built_in: Vec<&str> = BUILT_IN_FILES.iter().map(|(name, _)| *name).collect();
        assert_eq!(on_disk, built_in);
    }

    #[test]
    fn a_rule_reads_as_written() {
        let set = RuleSet::parse(&[(
            "a.yaml",
            &file(
                "  - id: grub-title\n    stage: bootloader\n    source: screen\n    literal: \"GNU GRUB  version\"\n    applies_to: grub\n  - id: target\n    stage: init\n    source: serial\n    regex: \"^\\\\[ +OK +\\\\] Reached target \"\n    applies_to: systemd\n",
            ),
        )])
        .unwrap();
        let grub = set.rule("grub-title").unwrap();
        assert_eq!(
            (grub.stage, grub.source, grub.family),
            (
                Stage::Bootloader,
                RuleSource::Screen,
                Some(Family::Bootloader(Bootloader::Grub))
            )
        );
        // The spacing of a text screen counts; text read off a picture is
        // compared with every run of blanks as one.
        assert!(grub.matches("   GNU GRUB  version 2.06", true));
        assert!(!grub.matches("GNU GRUB version 2.06", true));
        assert!(grub.matches("GNU GRUB version 2.06", false));
        let target = set.rule("target").unwrap();
        assert!(target.matches("[  OK  ] Reached target Basic System.", true));
        assert!(!target.matches("x [  OK  ] Reached target Basic System.", true));
        assert_eq!(target.family, Some(Family::Init(Init::Systemd)));
        assert!(set.rule("nothing").is_none());
    }

    #[test]
    fn files_are_taken_in_the_order_of_their_names() {
        let first = file("  - id: b\n    stage: kernel\n    source: serial\n    literal: x\n");
        let second = file("  - id: a\n    stage: kernel\n    source: serial\n    literal: y\n");
        let set = RuleSet::parse(&[("2.yaml", &second), ("1.yaml", &first)]).unwrap();
        let ids: Vec<&str> = set.rules().iter().map(|rule| rule.id.as_str()).collect();
        assert_eq!(ids, ["b", "a"]);
    }

    #[test]
    fn everything_wrong_with_a_file_refuses_it_and_says_where() {
        let ok = "    stage: kernel\n    source: serial\n";
        for (rules, said) in [
            (format!("  - id: Kernel\n{ok}    literal: x\n"), "`id` must be"),
            (format!("  - id: \"\"\n{ok}    literal: x\n"), "rule 1: `id` must be"),
            (
                format!("  - id: {}\n{ok}    literal: x\n", "a".repeat(49)),
                "`id` must be",
            ),
            (
                format!("  - id: a\n{ok}    literal: x\n  - id: a\n{ok}    literal: y\n"),
                "rule `a`: this `id` is used twice",
            ),
            (
                "  - id: a\n    stage: desktop\n    source: serial\n    literal: x\n".to_string(),
                "a.yaml",
            ),
            (
                "  - id: a\n    stage: kernel\n    source: ocr\n    literal: x\n".to_string(),
                "a.yaml",
            ),
            (format!("  - id: a\n{ok}"), "exactly one of"),
            (
                format!("  - id: a\n{ok}    literal: x\n    regex: y\n"),
                "exactly one of",
            ),
            (format!("  - id: a\n{ok}    literal: \"\"\n"), "1 to 200"),
            (
                format!("  - id: a\n{ok}    literal: \"{}\"\n", "x".repeat(201)),
                "1 to 200",
            ),
            (format!("  - id: a\n{ok}    literal: \"a\\nb\"\n"), "line break"),
            (format!("  - id: a\n{ok}    literal: \"  \"\n"), "blanks only"),
            (format!("  - id: a\n{ok}    regex: \"(\"\n"), "does not compile"),
            (format!("  - id: a\n{ok}    regex: \"x*\"\n"), "empty line"),
            (
                format!("  - id: a\n{ok}    regex: \"{}\"\n", "x".repeat(501)),
                "at most 500",
            ),
            (
                format!("  - id: a\n{ok}    literal: x\n    applies_to: lilo\n"),
                "`applies_to: lilo` is not known",
            ),
            (
                format!("  - id: a\n{ok}    literal: x\n    applies_to: grub\n"),
                "a rule for `grub` cannot point at the stage `kernel`",
            ),
            (
                "  - id: a\n    stage: bootloader\n    source: serial\n    literal: x\n    applies_to: systemd\n".to_string(),
                "a rule for `systemd` cannot point at the stage `bootloader`",
            ),
            (format!("  - id: a\n{ok}    literal: x\n    note: y\n"), "a.yaml"),
        ] {
            let error = refused(&rules);
            assert!(error.contains(said), "{rules:?}: {error}");
            assert!(error.starts_with("a.yaml: "), "{error}");
        }
        assert_eq!(
            RuleSet::parse(&[("a.yaml", &file(" []\n").replace("rules:\n", "rules:"))])
                .unwrap_err(),
            "a.yaml: `rules` is empty"
        );
        for text in [
            "apiVersion: sysemble.dev/boot-rules/v2\nrules: []\n".to_string(),
            format!("apiVersion: {RULES_API_VERSION}\nrules: []\nextra: 1\n"),
            format!("apiVersion: {RULES_API_VERSION}\n"),
            "rules: []\n".to_string(),
        ] {
            assert!(RuleSet::parse(&[("a.yaml", &text)]).is_err(), "{text:?}");
        }
        // The same `id` in two files is the same mistake.
        let one = file("  - id: a\n    stage: kernel\n    source: serial\n    literal: x\n");
        assert!(RuleSet::parse(&[("a.yaml", &one), ("b.yaml", &one)])
            .unwrap_err()
            .starts_with("b.yaml: rule `a`: this `id` is used twice"));
    }

    #[test]
    fn an_init_rule_may_point_at_init_or_login_only() {
        for (stage, fine) in [
            ("firmware", false),
            ("bootloader", false),
            ("kernel", false),
            ("initrd", false),
            ("init", true),
            ("login", true),
        ] {
            let rules = format!(
                "  - id: a\n    stage: {stage}\n    source: serial\n    literal: x\n    applies_to: openrc\n"
            );
            assert_eq!(
                RuleSet::parse(&[("a.yaml", &file(&rules))]).is_ok(),
                fine,
                "{stage}"
            );
        }
    }
}
