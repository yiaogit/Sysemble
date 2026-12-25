//! Reading an exported evidence bundle, and comparing a verdict run again
//! with the one in it (design 0034 §4). The bundle's layout is that of
//! design 0032 (`sysemble.dev/evidence-bundle/v1`), and whether one holds is
//! decided by the verifier a reviewer uses, `sysemble-verify`.
//!
//! A bundle comes from someone else. Every byte used of it is read through
//! [`Bundle::read`], which checks it against the bundle's manifest, held in
//! memory since the start: what is verified is what is used.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};
use sysemble_api::{ApiError, CheckResult, ErrorCode, ReplayDifference, ReplaySignature};

use crate::archive::{hex, is_digest, is_plain};
use crate::artifacts::open_plain;

pub const BUNDLE_FORMAT: &str = sysemble_verify::FORMAT;
const MANIFEST: &str = sysemble_verify::MANIFEST_FILE;
/// The files used whole are no longer than this.
const FILE_MAX_BYTES: u64 = 64 * 1024 * 1024;

fn broken(what: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleIntegrity,
        format!("the evidence bundle does not hold: {what}; nothing was run"),
    )
}

/// A bundle, its manifest read.
#[derive(Debug)]
pub struct Bundle {
    dir: PathBuf,
    manifest: Vec<u8>,
    /// Digest by path.
    listed: BTreeMap<String, String>,
    /// `verdict.json`.
    pub verdict: Value,
}

fn read_plain(dir: &Path, path: &str) -> Result<Vec<u8>, ApiError> {
    let file = open_plain(dir, path).map_err(|error| broken(format!("`{path}`: {error}")))?;
    let mut bytes = Vec::new();
    file.take(FILE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| broken(format!("`{path}` cannot be read: {error}")))?;
    if bytes.len() as u64 > FILE_MAX_BYTES {
        return Err(broken(format!("`{path}` is too long")));
    }
    Ok(bytes)
}

impl Bundle {
    pub fn open(dir: &Path) -> Result<Self, ApiError> {
        if !dir.join(MANIFEST).is_file() {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("{} is not an exported evidence bundle", dir.display()),
            )
            .with_next("give the directory `sysemble evidence export` wrote"));
        }
        let manifest = read_plain(dir, MANIFEST)?;
        let mut listed = BTreeMap::new();
        for line in String::from_utf8_lossy(&manifest).lines() {
            let entry = line
                .split_once("  ")
                .filter(|(digest, path)| is_digest(digest) && is_plain(path));
            let Some((digest, path)) = entry else {
                return Err(broken(format!("`{MANIFEST}` has a line that is not one")));
            };
            if listed
                .insert(path.to_string(), digest.to_string())
                .is_some()
            {
                return Err(broken(format!("`{path}` is listed twice")));
            }
        }
        let mut bundle = Self {
            dir: dir.to_path_buf(),
            manifest,
            listed,
            verdict: Value::Null,
        };
        bundle.verdict = bundle.json("verdict.json")?;
        let format = bundle.verdict["format"].as_str().unwrap_or("no format");
        if format != BUNDLE_FORMAT {
            return Err(ApiError::invalid(format!(
                "the evidence bundle is `{format}`, and only `{BUNDLE_FORMAT}` is known here"
            )));
        }
        Ok(bundle)
    }

    /// A file of the bundle, checked against the manifest.
    pub fn read(&self, path: &str) -> Result<Vec<u8>, ApiError> {
        let Some(expected) = self.listed.get(path) else {
            return Err(broken(format!("`{path}` is not in `{MANIFEST}`")));
        };
        let bytes = read_plain(&self.dir, path)?;
        if hex(Sha256::digest(&bytes)) != *expected {
            return Err(broken(format!(
                "`{path}` does not have the digest `{MANIFEST}` says"
            )));
        }
        Ok(bytes)
    }

    pub fn json(&self, path: &str) -> Result<Value, ApiError> {
        serde_json::from_slice(&self.read(path)?)
            .map_err(|error| broken(format!("`{path}` does not parse: {error}")))
    }

    pub fn manifest_sha256(&self) -> String {
        hex(Sha256::digest(&self.manifest))
    }

    /// A text of `verdict.json`, by JSON pointer.
    pub fn text(&self, pointer: &str) -> Option<&str> {
        self.verdict.pointer(pointer).and_then(Value::as_str)
    }
}

/// Whether the bundle holds and who signed it, by the standalone verifier's
/// own rules (`sysemble-verify`): every file, the excerpt of the history's
/// hash chain, `verdict.json` against both, the signature.
pub fn verify_bundle(
    bundle: &Bundle,
    signers: Option<&Path>,
    keep_going: &dyn Fn() -> bool,
) -> Result<ReplaySignature, ApiError> {
    let report = sysemble_verify::check(&bundle.dir, signers);
    if !keep_going() {
        return Err(ApiError::new(
            ErrorCode::SysembleCancelled,
            "cancelled while the evidence bundle was checked; nothing was run",
        ));
    }
    if report.problems().contains(&"signature.no_tool") {
        return Err(ApiError::new(
            ErrorCode::SysembleHostUnsupported,
            "ssh-keygen was not found, and the bundle's signature cannot be checked without it",
        ));
    }
    if !report.holds() {
        let why: Vec<String> = report
            .findings
            .iter()
            .flat_map(|finding| &finding.problems)
            .take(5)
            .map(|said| said.text(sysemble_verify::Lang::En))
            .collect();
        // Names come from the bundle.
        return Err(broken(why.join("; ").replace(char::is_control, "\u{fffd}")));
    }
    // What was just verified is what was read before.
    if read_plain(&bundle.dir, MANIFEST)? != bundle.manifest {
        return Err(broken(format!("`{MANIFEST}` changed while it was checked")));
    }
    let signer = report
        .findings
        .iter()
        .flat_map(|finding| &finding.notes)
        .find(|said| said.key == "signature.good")
        .and_then(|said| said.vars.iter().find(|(name, _)| *name == "who"))
        .map(|(_, who)| who.clone());
    let list = if signers.is_some() { "given" } else { "bundle" };
    Ok(ReplaySignature {
        signed: signer.is_some(),
        signers: signer.is_some().then(|| list.to_string()),
        signer,
    })
}

/// Where the verdict run again first came out otherwise than the one in
/// `verdict.json`; `None` when it nowhere did.
pub fn first_difference(original: &Value, replayed: &CheckResult) -> Option<ReplayDifference> {
    let replayed = serde_json::to_value(replayed).unwrap_or(Value::Null);
    let none = Vec::new();
    let list = |value: &Value| value.as_array().unwrap_or(&none).clone();
    let (before, after) = (list(&original["runs"]), list(&replayed["runs"]));
    for (at, (before, after)) in before.iter().zip(&after).enumerate() {
        let run = Some(at as u32 + 1);
        let (old_steps, new_steps) = (list(&before["steps"]), list(&after["steps"]));
        for (index, (old, new)) in old_steps.iter().zip(&new_steps).enumerate() {
            for field in ["kind", "verdict", "reason", "exit_code"] {
                if old[field] != new[field] {
                    let kind = new["kind"].as_str().map(str::to_string);
                    return Some(ReplayDifference {
                        run,
                        step: Some(index as u32 + 1),
                        may_vary: kind
                            .as_deref()
                            .and_then(|kind| may_vary(kind, new))
                            .map(str::to_string),
                        kind,
                        field: field.to_string(),
                        original: old[field].clone(),
                        replayed: new[field].clone(),
                    });
                }
            }
        }
        if old_steps.len() != new_steps.len() {
            return whole(run, "steps", old_steps.len().into(), new_steps.len().into());
        }
        for field in ["verdict", "reason"] {
            if before[field] != after[field] {
                return whole(run, field, before[field].clone(), after[field].clone());
            }
        }
    }
    if before.len() != after.len() {
        return whole(None, "runs", before.len().into(), after.len().into());
    }
    ["verdict", "reason"]
        .iter()
        .find(|field| original[**field] != replayed[**field])
        .and_then(|field| {
            whole(
                None,
                field,
                original[*field].clone(),
                replayed[*field].clone(),
            )
        })
}

fn whole(
    run: Option<u32>,
    field: &str,
    original: Value,
    replayed: Value,
) -> Option<ReplayDifference> {
    Some(ReplayDifference {
        run,
        step: None,
        kind: None,
        field: field.to_string(),
        original,
        replayed,
        may_vary: None,
    })
}

/// What a step of this kind rests on besides the state and the check.
fn may_vary(kind: &str, step: &Value) -> Option<&'static str> {
    let params = &step["params"];
    let names = |key: &str| {
        params
            .pointer(&format!("/{key}"))
            .is_some_and(|value| !value.is_null())
    };
    match kind {
        "assert" if names("text") => Some("hardware"),
        "assert" if names("exec") => Some("command"),
        "assert" if names("file_sha256") => None,
        "boot" | "wait" | "input" | "copy" | "fault" | "assert" => Some("time"),
        _ => None,
    }
}

/// In what the machines of two pieces of evidence differ, from their
/// manifests (`evidence/manifest.json`), one line each.
pub fn environment_differences(original: &Value, replayed: &Value) -> Vec<String> {
    [
        ("runtime version", "/inputs/runtime_version"),
        ("base image", "/inputs/base_image"),
        ("base image digest", "/inputs/base_image_sha256"),
        ("emulator version", "/inputs/emulator/version"),
        ("emulated machine", "/inputs/emulator/machine"),
        ("emulator acceleration", "/inputs/emulator/accel"),
        ("architecture", "/machine/arch"),
        ("host system version", "/machine/host/version"),
        ("host system build", "/machine/host/build"),
        ("helper digest", "/machine/helper/sha256"),
    ]
    .iter()
    .filter_map(|(what, pointer)| {
        let text = |value: &Value| match value.pointer(pointer) {
            Some(Value::String(text)) => text.clone(),
            None | Some(Value::Null) => "none".to_string(),
            Some(other) => other.to_string(),
        };
        let (before, after) = (text(original), text(replayed));
        (before != after).then(|| format!("{what}: {before} there, {after} here"))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn result(steps: Value) -> CheckResult {
        let steps: Vec<Value> = steps
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(at, step)| {
                let mut whole = json!({
                    "index": at + 1, "params": {}, "reason": null, "detail": null,
                    "started_at": null, "finished_at": null, "source": null, "frames": [],
                    "serial_range": null, "exit_code": null,
                });
                for (key, value) in step.as_object().unwrap() {
                    whole[key] = value.clone();
                }
                whole
            })
            .collect();
        let failed = steps.iter().any(|step| step["verdict"] == "fail");
        let verdict = if failed { "fail" } else { "pass" };
        serde_json::from_value(json!({
            "protection": "sealed", "verdict": verdict, "reason": null,
            "tally": {"pass": u32::from(!failed), "fail": u32::from(failed), "inconclusive": 0},
            "runs": [{"run": 1, "verdict": verdict, "reason": null, "steps": steps}],
            "evidence": "e2", "limitations": [],
        }))
        .unwrap()
    }

    fn two() -> Value {
        json!([
            {"kind": "boot", "verdict": "pass"},
            {"kind": "assert", "params": {"exec": "id"}, "verdict": "pass", "exit_code": 0},
        ])
    }

    fn original() -> Value {
        json!({"verdict": "pass", "reason": null, "runs": [
            {"run": 1, "verdict": "pass", "reason": null, "steps": [
                {"index": 1, "kind": "boot", "verdict": "pass", "reason": null, "exit_code": null},
                {"index": 2, "kind": "assert", "verdict": "pass", "reason": null, "exit_code": 0},
            ]},
        ]})
    }

    #[test]
    fn the_same_outcomes_step_by_step_differ_nowhere() {
        assert_eq!(first_difference(&original(), &result(two())), None);
    }

    #[test]
    fn the_first_step_that_differs_is_named_with_what_it_rests_on() {
        let mut steps = two();
        steps[1]["verdict"] = json!("fail");
        steps[1]["exit_code"] = json!(1);
        let found = first_difference(&original(), &result(steps)).unwrap();
        assert_eq!((found.run, found.step), (Some(1), Some(2)));
        assert_eq!(found.field, "verdict");
        assert_eq!(found.may_vary.as_deref(), Some("command"));

        // The same verdict with another exit code is another outcome.
        let mut steps = two();
        steps[1]["exit_code"] = json!(3);
        let found = first_difference(&original(), &result(steps)).unwrap();
        assert_eq!(
            (found.field.as_str(), found.original, found.replayed),
            ("exit_code", json!(0), json!(3))
        );
    }

    #[test]
    fn executions_and_steps_that_are_missing_are_differences() {
        let mut short = two();
        short.as_array_mut().unwrap().pop();
        assert_eq!(
            first_difference(&original(), &result(short)).unwrap().field,
            "steps"
        );
        let mut twice = original();
        let run = twice["runs"][0].clone();
        twice["runs"].as_array_mut().unwrap().push(run);
        assert_eq!(
            first_difference(&twice, &result(two())).unwrap().field,
            "runs"
        );
    }

    #[test]
    fn what_differs_between_the_machines_is_said_line_by_line() {
        let one =
            json!({"inputs": {"runtime_version": "1"}, "machine": {"host": {"version": "15"}}});
        let other = json!({"inputs": {"runtime_version": "2"}});
        assert_eq!(environment_differences(&one, &one), Vec::<String>::new());
        assert_eq!(
            environment_differences(&one, &other),
            [
                "runtime version: 1 there, 2 here",
                "host system version: 15 there, none here"
            ]
        );
    }
}
