//! What OpenSCAP found, out of its result data stream (ARF), and which of it
//! is an answer about a disk.
//!
//! The system that is looked at is not running, and some rules ask for what
//! only a running one has: a process, a kernel setting in force, the state of
//! a service. OpenSCAP finds nothing there, and "nothing found" is a pass for
//! one rule and a failure for the next. So every definition is worked out
//! again here with such tests left open: a rule's result stands only when it
//! does not hang on one of them. Otherwise it is `not_answered`.

use std::collections::{HashMap, HashSet};

use sysemble_audit::report::{Exam, Outcome, ScapResult};

use super::xml::{Piece, Pieces, Tag};

/// What every rule of the SCAP Security Guide begins with.
pub const RULE_PREFIX: &str = "xccdf_org.ssgproject.content_rule_";
pub const PROFILE_PREFIX: &str = "xccdf_org.ssgproject.content_profile_";

/// References of one rule that are kept, at most.
const REFERENCES_MAX: usize = 5;
/// Definitions that refer to one another are followed this deep.
const DEPTH_MAX: u32 = 64;

/// Tests of what only a running system has.
const RUNNING: &[&str] = &[
    "dnscache",
    "environmentvariable",
    "environmentvariable58",
    "fwupdsecattr",
    "iflisteners",
    "inetlisteningservers",
    "interface",
    "process",
    "process58",
    "routingtable",
    "runlevel",
    "selinuxboolean",
    "sysctl",
    "systemdunitdependency",
    "systemdunitproperty",
    "uname",
];
/// Directories that are filled when a system starts.
const FILLED_AT_START: &[&str] = &["/dev", "/proc", "/run", "/sys", "/var/run"];

/// A test, object, state or variable of a definition.
#[derive(Debug, Default)]
struct Part {
    /// It asks for something only a running system has.
    running: bool,
    /// The parts it is made of.
    refs: Vec<String>,
}

#[derive(Debug)]
enum Node {
    Group {
        operator: String,
        negate: bool,
        of: Vec<Node>,
    },
    Test {
        id: String,
        negate: bool,
        result: Truth,
    },
    Definition {
        id: String,
        negate: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Truth {
    Yes,
    No,
    /// Nobody knows.
    Open,
    /// It has no part in the answer.
    Silent,
}

#[derive(Debug, Default)]
struct Rule {
    title: String,
    references: Vec<String>,
}

#[derive(Debug, Default)]
struct RuleResult {
    id: String,
    severity: String,
    result: String,
    definition: Option<String>,
}

#[derive(Debug, Default)]
struct Arf {
    rules: HashMap<String, Rule>,
    parts: HashMap<String, Part>,
    definitions: HashMap<String, Node>,
    results: Vec<RuleResult>,
}

/// The results of the selected rules, in the order of the file.
pub fn read(text: &str) -> Result<Vec<ScapResult>, String> {
    let arf = Arf::parse(text)?;
    if arf.results.is_empty() {
        return Err("it holds no results".to_string());
    }
    Ok(arf
        .results
        .iter()
        .filter(|result| result.result != "notselected")
        .map(|result| {
            let rule = arf.rules.get(&result.id);
            ScapResult {
                id: short(&result.id).to_string(),
                title: rule.map(|rule| rule.title.clone()).unwrap_or_default(),
                severity: match result.severity.as_str() {
                    known @ ("low" | "medium" | "high") => known.to_string(),
                    _ => "unknown".to_string(),
                },
                outcome: arf.outcome(result),
                exam: Exam::NotExamined,
                references: rule.map(|rule| rule.references.clone()).unwrap_or_default(),
            }
        })
        .collect())
}

pub fn short(id: &str) -> &str {
    id.strip_prefix(RULE_PREFIX).unwrap_or(id)
}

// ---- working it out ----------------------------------------------------------

impl Arf {
    fn outcome(&self, result: &RuleResult) -> Outcome {
        let definition = result.definition.as_deref();
        let truth = definition.and_then(|id| Some(self.truth(self.definitions.get(id)?, 0)));
        match (result.result.as_str(), truth) {
            ("pass" | "fail", Some(Truth::Open | Truth::Silent)) => Outcome::NotAnswered,
            ("pass", _) => Outcome::Pass,
            ("fail", _) => Outcome::Fail,
            // Its platform says that the rule is not for this system. With a
            // definition behind it, it is the check that had nothing to say.
            ("notapplicable", _) if definition.is_none() => Outcome::NotApplicable,
            _ => Outcome::NotAnswered,
        }
    }

    fn truth(&self, node: &Node, depth: u32) -> Truth {
        let (truth, negate) = match node {
            Node::Test { id, negate, result } => {
                let open = self.needs_running(id, &mut HashSet::new());
                (if open { Truth::Open } else { *result }, *negate)
            }
            Node::Definition { id, negate } => {
                let truth = match self.definitions.get(id) {
                    Some(tree) if depth < DEPTH_MAX => self.truth(tree, depth + 1),
                    _ => Truth::Open,
                };
                (truth, *negate)
            }
            Node::Group {
                operator,
                negate,
                of,
            } => {
                let all: Vec<Truth> = of.iter().map(|node| self.truth(node, depth)).collect();
                (together(operator, &all), *negate)
            }
        };
        match (truth, negate) {
            (Truth::Yes, true) => Truth::No,
            (Truth::No, true) => Truth::Yes,
            _ => truth,
        }
    }

    /// Whether a test, or anything it is made of, asks a running system: the
    /// directories of a `PATH` come out of a process, too.
    fn needs_running<'a>(&'a self, id: &'a str, seen: &mut HashSet<&'a str>) -> bool {
        if !seen.insert(id) {
            return false;
        }
        self.parts.get(id).is_some_and(|part| {
            part.running || part.refs.iter().any(|id| self.needs_running(id, seen))
        })
    }
}

/// The operators of OVAL, by the tables of its specification.
fn together(operator: &str, all: &[Truth]) -> Truth {
    let count = |truth| all.iter().filter(|one| **one == truth).count();
    let (yes, no, open) = (count(Truth::Yes), count(Truth::No), count(Truth::Open));
    if yes + no + open == 0 {
        return Truth::Silent;
    }
    let (decided, otherwise) = match operator {
        "OR" => (yes > 0, Truth::No),
        "ONE" if yes > 1 => return Truth::No,
        "ONE" => (false, if yes == 1 { Truth::Yes } else { Truth::No }),
        "XOR" => (false, if yes % 2 == 1 { Truth::Yes } else { Truth::No }),
        _ if no > 0 => return Truth::No,
        _ => (false, Truth::Yes),
    };
    match (decided, open) {
        (true, _) => Truth::Yes,
        (false, 0) => otherwise,
        _ => Truth::Open,
    }
}

// ---- reading it ----------------------------------------------------------------

impl Arf {
    fn parse(text: &str) -> Result<Arf, String> {
        let mut arf = Arf::default();
        let mut pieces = Pieces::of(text);
        let mut rule: Option<(String, Rule)> = None;
        let mut result: Option<RuleResult> = None;
        let mut part: Option<(String, String, Part)> = None;
        // The definition whose result is being read, and its open groups.
        let mut tree: Option<(String, Vec<Node>)> = None;
        // Text that is wanted, and what for.
        let mut text = String::new();
        let mut wanted: Option<(String, Option<String>)> = None;
        let mut depth = 0i64;

        while let Some(piece) = pieces.next()? {
            depth += match piece {
                Piece::Open(_) => 1,
                Piece::Close(_) => -1,
                Piece::Text(_) => 0,
            };
            match piece {
                Piece::Text(more) => {
                    if wanted.is_some() {
                        text.push_str(&more);
                    }
                }
                Piece::Open(tag) => {
                    text.clear();
                    wanted = None;
                    if let Some((_, kind, part)) = &mut part {
                        wanted = part.add(kind, &tag);
                    } else if let Some((_, groups)) = &mut tree {
                        grow(groups, &tag);
                    } else if let Some(result) = &mut result {
                        match tag.name {
                            "result" => wanted = Some(("result".to_string(), None)),
                            "check-content-ref" => {
                                result.definition = tag.attribute("name").map(|name| name.into());
                            }
                            _ => {}
                        }
                    } else if let Some((_, rule)) = &rule {
                        if tag.name == "title" && rule.title.is_empty() {
                            wanted = Some(("title".to_string(), None));
                        } else if tag.name == "reference" {
                            let href = tag.attribute("href").and_then(|href| standard(&href));
                            wanted = href.map(|name| ("reference".to_string(), Some(name)));
                        }
                    } else {
                        let named = |name| tag.attribute(name).map(|value| value.to_string());
                        match (tag.name, named("id")) {
                            ("Rule", Some(id)) => rule = Some((id, Rule::default())),
                            ("rule-result", _) => {
                                result = Some(RuleResult {
                                    id: named("idref").unwrap_or_default(),
                                    severity: named("severity").unwrap_or_default(),
                                    ..RuleResult::default()
                                });
                            }
                            ("definition", _) => {
                                tree = named("definition_id").map(|id| (id, Vec::new()));
                            }
                            (name, Some(id)) => {
                                part = Part::begin(name)
                                    .map(|(kind, part)| (id, kind.to_string(), part));
                            }
                            _ => {}
                        }
                    }
                }
                Piece::Close(name) => {
                    if let Some((what, more)) = wanted.take() {
                        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                        if let Some((_, _, part)) = &mut part {
                            part.told(&what, text);
                        } else if let Some(result) = &mut result {
                            result.result = text;
                        } else if let Some((_, rule)) = &mut rule {
                            match more {
                                None => {
                                    rule.title =
                                        text.chars().take(sysemble_audit::TEXT_MAX).collect();
                                }
                                Some(standard) if rule.references.len() < REFERENCES_MAX => {
                                    rule.references.push(format!("{standard}: {text}"));
                                }
                                Some(_) => {}
                            }
                        }
                    }
                    match name {
                        "Rule" => arf.rules.extend(rule.take()),
                        "rule-result" => arf.results.extend(result.take()),
                        "criteria" => {
                            if let Some((_, groups)) = &mut tree {
                                close(groups);
                            }
                        }
                        "definition" => {
                            if let Some((id, mut groups)) = tree.take() {
                                if let Some(node) = groups.pop() {
                                    arf.definitions.entry(id).or_insert(node);
                                }
                            }
                        }
                        _ => {
                            if let Some((id, _, done)) = part.take_if(|(_, kind, _)| kind == name) {
                                arf.parts.entry(id).or_insert(done);
                            }
                        }
                    }
                }
            }
        }
        match depth {
            0 => Ok(arf),
            _ => Err("it ends in the middle".to_string()),
        }
    }
}

/// The published requirements a reference may name, by where it points. Those
/// whose version it does not say are left out.
fn standard(href: &str) -> Option<String> {
    [
        ("NIST.SP.800-53", "NIST SP 800-53"),
        ("NIST.SP.800-171r3", "NIST SP 800-171r3"),
        ("PCI-DSS-v4_0", "PCI DSS v4.0"),
    ]
    .iter()
    .find(|(mark, _)| href.contains(mark))
    .map(|(_, name)| name.to_string())
}

impl Part {
    /// A part that starts with the element `name`, and that name.
    fn begin(name: &str) -> Option<(&str, Part)> {
        let kind = ["_test", "_object", "_state"]
            .iter()
            .find_map(|end| name.strip_suffix(end));
        if kind.is_none() && !name.ends_with("_variable") {
            return None;
        }
        Some((
            name,
            Part {
                running: kind.is_some_and(|kind| RUNNING.contains(&kind)),
                ..Part::default()
            },
        ))
    }

    /// Take in an element inside it; what its text is wanted for.
    fn add(&mut self, kind: &str, tag: &Tag) -> Option<(String, Option<String>)> {
        for name in ["object_ref", "state_ref", "var_ref"] {
            self.refs
                .extend(tag.attribute(name).map(|id| id.into_owned()));
        }
        let wanted = match tag.name {
            "filter" | "object_reference" => "part",
            "filepath" | "path" | "mount_point" if kind.ends_with("_object") => "place",
            _ => return None,
        };
        Some((wanted.to_string(), None))
    }

    fn told(&mut self, what: &str, text: String) {
        if what == "part" {
            self.refs.push(text);
            return;
        }
        // Also as a pattern: `^/proc/cmdline$`.
        let place = text.trim_start_matches('^').replace('\\', "");
        self.running |= FILLED_AT_START.iter().any(|start| {
            place
                .strip_prefix(start)
                .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
        });
    }
}

fn grow(groups: &mut Vec<Node>, tag: &Tag) {
    let text = |name| tag.attribute(name).unwrap_or_default().into_owned();
    let negate = text("negate") == "true";
    let leaf = match tag.name {
        "criteria" => {
            groups.push(Node::Group {
                operator: text("operator"),
                negate,
                of: Vec::new(),
            });
            return;
        }
        "criterion" => Node::Test {
            id: text("test_ref"),
            negate,
            // What is written there has the negation in it already.
            result: match (text("result").as_str(), negate) {
                ("true", false) | ("false", true) => Truth::Yes,
                ("true", true) | ("false", false) => Truth::No,
                ("not applicable", _) => Truth::Silent,
                _ => Truth::Open,
            },
        },
        "extend_definition" => Node::Definition {
            id: text("definition_ref"),
            negate,
        },
        _ => return,
    };
    if let Some(Node::Group { of, .. }) = groups.last_mut() {
        of.push(leaf);
    }
}

/// Put the last group into the one around it; the outermost stays.
fn close(groups: &mut Vec<Node>) {
    if groups.len() < 2 {
        return;
    }
    let done = groups.pop();
    if let (Some(Node::Group { of, .. }), Some(done)) = (groups.last_mut(), done) {
        of.push(done);
    }
}

#[cfg(test)]
mod tests;
