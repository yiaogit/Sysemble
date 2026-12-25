//! The software inventory in an export (design 0036): what the report and
//! `verdict.json` say of it, and how it differs from the one of the other
//! verdict of a before/after pair.

use serde_json::{json, Value};
use sysemble_api::{
    EvidenceManifest, EvidenceSbomDiffParams, EvidenceSbomDiffResult, SbomRecord, SbomVia,
};
use sysemble_verify as bundle;

use super::report::{code, Page};
use super::Sources;
use crate::inventory::diff;

/// The report shows at most this many packages that differ; the whole list
/// is in `verdict.json`.
const SHOWN_MAX: usize = 500;

/// One target's inventories, before and after.
pub(crate) struct Change {
    target: String,
    /// `None` when not both verdicts have one that can be read.
    difference: Option<EvidenceSbomDiffResult>,
}

pub(crate) struct Inventories {
    /// By target.
    taken: Vec<(String, SbomRecord)>,
    /// Empty without a pair.
    changes: Vec<Change>,
}

impl Inventories {
    pub(super) fn gather(
        sources: &Sources<'_>,
        manifest: &EvidenceManifest,
        pair: Option<&Value>,
    ) -> Inventories {
        let taken = diff::inventories(manifest);
        let side = |name: &str| pair.and_then(|pair| pair[name]["evidence"].as_str());
        let (Some(base), Some(head)) = (side("base"), side("head")) else {
            return Inventories {
                taken,
                changes: Vec::new(),
            };
        };
        let other = if base == manifest.id { head } else { base };
        let mut targets: Vec<String> = taken.iter().map(|(name, _)| name.clone()).collect();
        if let Some(other) = sources.store.manifest_of(other) {
            for (name, _) in diff::inventories(&other) {
                if !targets.contains(&name) {
                    targets.push(name);
                }
            }
        }
        let changes = targets
            .into_iter()
            .map(|target| Change {
                difference: diff::sbom_diff(
                    sources.store,
                    sources.oplog,
                    &EvidenceSbomDiffParams {
                        base: base.to_string(),
                        head: head.to_string(),
                        target: Some(target.clone()),
                    },
                )
                .ok(),
                target,
            })
            .collect();
        Inventories { taken, changes }
    }

    /// `sbom_diff` of `verdict.json`: `null` without a pair, or when neither
    /// side has an inventory.
    pub(super) fn difference(&self) -> Value {
        if self.changes.is_empty() {
            return Value::Null;
        }
        self.changes
            .iter()
            .map(|change| json!({"target": change.target, "difference": change.difference}))
            .collect()
    }

    /// Of which system; nothing when there is only one.
    fn whose(&self, page: &Page, target: &str) -> String {
        if self.taken.len().max(self.changes.len()) > 1 {
            format!("{} ", page.say("step.on", &[("target", code(target))]))
        } else {
            String::new()
        }
    }

    /// The section on the inventories; none when there is none.
    pub(super) fn write(&self, page: &mut Page) {
        if self.taken.is_empty() {
            return;
        }
        page.heading("sbom.title");
        let about = page.word("sbom.about");
        page.paragraph(&about);
        for (target, record) in &self.taken {
            let whose = self.whose(page, target);
            if !whose.is_empty() {
                page.paragraph(&whose);
            }
            let from: Vec<String> = record
                .sources
                .iter()
                .map(|source| {
                    page.say(
                        "sbom.source",
                        &[
                            ("name", code(&source.name)),
                            ("packages", source.packages.to_string()),
                            ("left_out", source.left_out.to_string()),
                            ("query", code(&source.query)),
                        ],
                    )
                })
                .collect();
            let file = record.file.as_deref().unwrap_or("?");
            let rows = [
                (
                    "sbom.system",
                    match &record.os {
                        Some(os) => code(os),
                        None => page.word("none"),
                    },
                ),
                ("sbom.count", record.components.to_string()),
                ("sbom.from", from.join("<br>")),
                (
                    "sbom.via",
                    page.word(match record.via {
                        SbomVia::Guest => "sbom.via.guest",
                        SbomVia::Checker => "sbom.via.checker",
                    }),
                ),
                (
                    "sbom.file",
                    format!(
                        "{}<br>SHA-256 {}",
                        code(&format!("{}/{file}", bundle::EVIDENCE_DIR)),
                        code(&record.sha256)
                    ),
                ),
            ];
            page.list(&rows);
        }
    }

    /// Below the pair: how the installed software differs.
    pub(super) fn write_changes(&self, page: &mut Page, this: &str) {
        if self.changes.is_empty() {
            return;
        }
        page.small_heading("sbom.change.title");
        for change in &self.changes {
            let whose = self.whose(page, &change.target);
            let Some(difference) = &change.difference else {
                let missing = page.word("sbom.change.missing");
                page.paragraph(&format!("{whose}{missing}"));
                continue;
            };
            let same = ("same", difference.same.to_string());
            let apart =
                difference.added.len() + difference.removed.len() + difference.changed.len();
            let counted = if apart == 0 {
                page.say("sbom.change.none", &[same])
            } else {
                page.say(
                    "sbom.change.count",
                    &[
                        ("added", difference.added.len().to_string()),
                        ("removed", difference.removed.len().to_string()),
                        ("changed", difference.changed.len().to_string()),
                        same,
                    ],
                )
            };
            page.paragraph(&format!("{whose}{counted}"));
            if apart > 0 {
                self.table(page, difference, apart);
            }
            let other = if difference.base.evidence == this {
                &difference.head
            } else {
                &difference.base
            };
            let said = page.say(
                "sbom.change.other",
                &[
                    ("evidence", code(&other.evidence)),
                    ("sha256", code(&other.sha256)),
                ],
            );
            page.quiet(&said);
        }
        let about = page.word("sbom.about");
        page.quiet(&about);
    }

    fn table(&self, page: &mut Page, difference: &EvidenceSbomDiffResult, apart: usize) {
        let none = "–".to_string();
        let changed = difference.changed.iter().map(|one| {
            let name = match &one.arch {
                Some(arch) => format!("{} ({arch})", one.name),
                None => one.name.clone(),
            };
            (name, code(&one.from), code(&one.to))
        });
        let removed = difference
            .removed
            .iter()
            .map(|one| (one.name.clone(), code(&one.version), none.clone()));
        let added = difference
            .added
            .iter()
            .map(|one| (one.name.clone(), none.clone(), code(&one.version)));
        let rows: String = changed
            .chain(removed)
            .chain(added)
            .take(SHOWN_MAX)
            .map(|(name, before, after)| {
                format!(
                    "<tr><td>{}</td><td>{before}</td><td>{after}</td></tr>\n",
                    code(&name)
                )
            })
            .collect();
        let heads: String = ["sbom.change.package", "pair.base", "pair.head"]
            .map(|key| format!("<th>{}</th>", page.word(key)))
            .concat();
        page.raw(&format!(
            "<table>\n<thead><tr>{heads}</tr></thead>\n<tbody>\n{rows}</tbody>\n</table>\n"
        ));
        if apart > SHOWN_MAX {
            let more = page.say(
                "sbom.change.more",
                &[("count", (apart - SHOWN_MAX).to_string())],
            );
            page.paragraph(&more);
        }
    }
}

/// The step in plain words.
pub(super) fn step(page: &Page, params: &Value) -> String {
    let mut said = vec![page.word("step.sbom")];
    for name in ["absent", "present"] {
        let names: Vec<String> = params["expect"][name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(code)
            .collect();
        if !names.is_empty() {
            said.push(page.say(&format!("step.sbom.{name}"), &[("names", names.join(", "))]));
        }
    }
    said.join(" ")
}
