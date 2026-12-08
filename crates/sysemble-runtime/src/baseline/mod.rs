//! Baselines (M4 contract Q8, revision 3; design 0019): reading the files
//! shipped with the app, making a baseline check into a check definition
//! for one verdict, the deviations of a judged check, the waivers of a job,
//! and the overall result.
//!
//! In M4a a baseline is a file in the app bundle like any other and nothing
//! here checks that it was not changed (Q8 item 7).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sysemble_api::{
    overall_of, ApiError, BaselineCheckOutcome, BaselineCheckText, BaselineDeviation,
    BaselineDeviationNow, BaselineResultResult, BaselineRun, BaselineShowResult, BaselineSummary,
    BaselineWaiver, CheckDefinition, CheckResult, ErrorCode, Reason, Verdict, BASELINE_API_VERSION,
    CHECK_API_VERSION_V2,
};

use crate::supervisor::{write_json_atomic, Supervisor};

/// A name as workspace names are: lower-case letter first, then lower-case
/// letters, digits and `-`, 32 at most.
pub fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BaselineFile {
    #[serde(rename = "apiVersion")]
    api_version: String,
    name: String,
    description: String,
    checks: Vec<String>,
}

/// One check of a baseline: its text, and the names of the targets it
/// uses.
#[derive(Debug, Clone)]
pub struct BaselineCheck {
    pub name: String,
    pub text: String,
    pub sha256: String,
    pub targets: Vec<String>,
    value: serde_yaml::Value,
}

/// A baseline, read and checked.
#[derive(Debug, Clone)]
pub struct Baseline {
    pub name: String,
    pub description: String,
    pub checks: Vec<BaselineCheck>,
}

impl Baseline {
    pub fn summary(&self) -> BaselineSummary {
        BaselineSummary {
            name: self.name.clone(),
            description: self.description.clone(),
            checks: self.checks.iter().map(|check| check.name.clone()).collect(),
        }
    }

    pub fn show(&self) -> BaselineShowResult {
        BaselineShowResult {
            name: self.name.clone(),
            description: self.description.clone(),
            checks: self
                .checks
                .iter()
                .map(|check| BaselineCheckText {
                    name: check.name.clone(),
                    sha256: check.sha256.clone(),
                    text: check.text.clone(),
                })
                .collect(),
        }
    }
}

fn damaged(name: &str, what: impl std::fmt::Display) -> ApiError {
    ApiError::internal(format!("baseline `{name}` is damaged: {what}"))
}

/// The baseline `name` under `root` (the app's `baselines/`).
pub fn load(root: Option<&Path>, name: &str) -> Result<Baseline, ApiError> {
    let not_found = || {
        ApiError::new(
            ErrorCode::SysembleNotFound,
            format!("there is no baseline `{name}`"),
        )
        .with_next("sysemble baseline list")
    };
    if !is_name(name) {
        return Err(not_found());
    }
    let Some(root) = root else {
        return Err(not_found());
    };
    let dir = root.join(name);
    let Ok(text) = fs::read_to_string(dir.join("baseline.yaml")) else {
        return Err(not_found());
    };
    let file: BaselineFile = serde_yaml::from_str(&text).map_err(|error| damaged(name, error))?;
    if file.api_version != BASELINE_API_VERSION {
        return Err(damaged(
            name,
            format!(
                "apiVersion is `{}`, not `{BASELINE_API_VERSION}`",
                file.api_version
            ),
        ));
    }
    if file.name != name {
        return Err(damaged(name, format!("it calls itself `{}`", file.name)));
    }
    if file.checks.is_empty() {
        return Err(damaged(name, "it has no checks"));
    }
    let mut checks: Vec<BaselineCheck> = Vec::new();
    for check in &file.checks {
        if !is_name(check) {
            return Err(damaged(name, format!("`{check}` is not a check name")));
        }
        if checks.iter().any(|seen| &seen.name == check) {
            return Err(damaged(name, format!("check `{check}` is listed twice")));
        }
        let text = fs::read_to_string(dir.join("checks").join(format!("{check}.yaml")))
            .map_err(|error| damaged(name, format!("checks/{check}.yaml: {error}")))?;
        let value: serde_yaml::Value = serde_yaml::from_str(&text)
            .map_err(|error| damaged(name, format!("checks/{check}.yaml: {error}")))?;
        if value.get("apiVersion").and_then(serde_yaml::Value::as_str) != Some(CHECK_API_VERSION_V2)
        {
            return Err(damaged(
                name,
                format!("checks/{check}.yaml is not a `{CHECK_API_VERSION_V2}` definition"),
            ));
        }
        if value.get("matrix").is_some() {
            return Err(damaged(
                name,
                format!("checks/{check}.yaml has a matrix; a baseline check is one verdict"),
            ));
        }
        let targets: Vec<String> = value
            .get("targets")
            .and_then(serde_yaml::Value::as_sequence)
            .ok_or_else(|| {
                damaged(
                    name,
                    format!("checks/{check}.yaml: `targets` is not a list of target names"),
                )
            })?
            .iter()
            .map(|target| target.as_str().map(str::to_string))
            .collect::<Option<Vec<String>>>()
            .filter(|targets| !targets.is_empty() && targets.iter().all(|t| is_name(t)))
            .ok_or_else(|| {
                damaged(
                    name,
                    format!("checks/{check}.yaml: `targets` is not a list of target names"),
                )
            })?;
        checks.push(BaselineCheck {
            name: check.clone(),
            sha256: Sha256::digest(text.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            text,
            targets,
            value,
        });
    }
    // Every check must make a definition once given paths for its targets.
    for check in &checks {
        let paths: BTreeMap<String, String> = check
            .targets
            .iter()
            .map(|target| (target.clone(), format!("{target}.yaml")))
            .collect();
        match instantiate(check, &paths) {
            Ok((_, definition)) => {
                if let Some(other) = definition
                    .steps
                    .iter()
                    .filter_map(|step| step.target())
                    .find(|target| !check.targets.iter().any(|name| name == target))
                {
                    return Err(damaged(
                        name,
                        format!(
                            "checks/{}.yaml: a step names target `{other}`, which is not in `targets`",
                            check.name
                        ),
                    ));
                }
            }
            Err(Instantiation::Broken(why)) => {
                return Err(damaged(name, format!("checks/{}.yaml: {why}", check.name)))
            }
            Err(Instantiation::Missing(_)) => unreachable!("every name was given"),
            Err(Instantiation::Conflict(_)) => unreachable!("no networks were given"),
        }
    }
    Ok(Baseline {
        name: file.name,
        description: file.description,
        checks,
    })
}

/// Every baseline under `root` that reads, by name.
pub fn list(root: Option<&Path>) -> Vec<BaselineSummary> {
    let Some(root) = root else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| is_name(name))
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|name| load(Some(root), name).ok())
        .map(|baseline| baseline.summary())
        .collect()
}

/// Why a baseline check could not be made into a definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Instantiation {
    /// The agent's check has no target of this name.
    Missing(String),
    /// The result is not a valid definition (a damaged baseline).
    Broken(String),
    /// The baseline check declares a network a borrowed target is on, with
    /// another subnet than the agent's check gives it.
    Conflict(String),
}

/// The baseline check as a `check/v2` definition: its target names mapped
/// to the paths of the agent's targets of those names (design 0019 §2).
/// The text is what the verdict's evidence keeps.
pub fn instantiate(
    check: &BaselineCheck,
    agent_paths: &BTreeMap<String, String>,
) -> Result<(Vec<u8>, CheckDefinition), Instantiation> {
    instantiate_with(check, agent_paths, &BTreeMap::new())
}

/// [`instantiate`], with the networks the borrowed targets are on: a
/// target's definition names the networks it is on, and the agent's check
/// declares them; the baseline cannot know their names, so the declarations
/// come with the targets (design 0019 §2). A network the baseline check
/// declares itself must be declared the same: the borrowed target was made
/// for the agent's, so another subnet is refused, not chosen.
pub fn instantiate_with(
    check: &BaselineCheck,
    agent_paths: &BTreeMap<String, String>,
    networks: &BTreeMap<String, sysemble_api::NetworkSpec>,
) -> Result<(Vec<u8>, CheckDefinition), Instantiation> {
    let mut targets = serde_yaml::Mapping::new();
    for name in &check.targets {
        let path = agent_paths
            .get(name)
            .ok_or_else(|| Instantiation::Missing(name.clone()))?;
        targets.insert(
            serde_yaml::Value::String(name.clone()),
            serde_yaml::Value::String(path.clone()),
        );
    }
    let mut value = check.value.clone();
    if let Some(mapping) = value.as_mapping_mut() {
        mapping.insert(
            serde_yaml::Value::String("targets".to_string()),
            serde_yaml::Value::Mapping(targets),
        );
        if !networks.is_empty() {
            let key = serde_yaml::Value::String("networks".to_string());
            let mut declared = match mapping.get(&key) {
                Some(serde_yaml::Value::Mapping(own)) => own.clone(),
                _ => serde_yaml::Mapping::new(),
            };
            for (name, spec) in networks {
                let key = serde_yaml::Value::String(name.clone());
                let value = serde_yaml::to_value(spec)
                    .map_err(|error| Instantiation::Broken(error.to_string()))?;
                match declared.get(&key) {
                    None => {
                        declared.insert(key, value);
                    }
                    Some(own) if *own == value => {}
                    Some(own) => {
                        let own = own
                            .get("subnet")
                            .and_then(serde_yaml::Value::as_str)
                            .unwrap_or("?");
                        return Err(Instantiation::Conflict(format!(
                            "networks.{name}: the baseline declares subnet {own}, the agent's check {}",
                            spec.subnet
                        )));
                    }
                }
            }
            mapping.insert(key, serde_yaml::Value::Mapping(declared));
        }
    }
    let text = serde_yaml::to_string(&value)
        .map_err(|error| Instantiation::Broken(error.to_string()))?
        .into_bytes();
    let definition = Supervisor::parse_check_definition(&text)
        .map_err(|error| Instantiation::Broken(error.message))?;
    Ok((text, definition))
}

/// The paths of the agent's targets by name: `check/v1`'s one is `main`.
pub fn agent_paths(definition: &CheckDefinition) -> BTreeMap<String, String> {
    match definition.v1_target() {
        Some(path) => BTreeMap::from([("main".to_string(), path.to_string())]),
        None => definition.targets.clone(),
    }
}

/// The deviations of a judged baseline check (Q8 item 3, revision 3): each
/// step that was neither `pass` nor `not_run`, once however many runs it
/// failed in, at its worst; a check that did not pass and has no such step
/// is one deviation, step 0.
pub fn deviations(check: &str, result: &CheckResult) -> Vec<BaselineDeviation> {
    let mut worst: BTreeMap<u32, (Verdict, Option<Reason>)> = BTreeMap::new();
    for run in &result.runs {
        for step in &run.steps {
            if step.verdict == Verdict::Pass || step.reason == Some(Reason::NotRun) {
                continue;
            }
            let entry = worst
                .entry(step.index)
                .or_insert((step.verdict, step.reason));
            if step.verdict == Verdict::Fail && entry.0 != Verdict::Fail {
                *entry = (step.verdict, step.reason);
            }
        }
    }
    let mut found: Vec<BaselineDeviation> = worst
        .into_iter()
        .map(|(step, (verdict, reason))| deviation(check, step, verdict, reason))
        .collect();
    if found.is_empty() && result.verdict != Verdict::Pass {
        found.push(deviation(check, 0, Verdict::Inconclusive, result.reason));
    }
    found
}

/// A baseline check that was not judged: its outcome and its deviation.
pub fn not_judged(check: &str, reason: Reason) -> (BaselineCheckOutcome, BaselineDeviation) {
    (
        BaselineCheckOutcome {
            name: check.to_string(),
            verdict: Verdict::Inconclusive,
            reason: Some(reason),
            evidence: None,
        },
        deviation(check, 0, Verdict::Inconclusive, Some(reason)),
    )
}

fn deviation(
    check: &str,
    step: u32,
    verdict: Verdict,
    reason: Option<Reason>,
) -> BaselineDeviation {
    BaselineDeviation {
        id: format!("{check}:{step}"),
        check: check.to_string(),
        step,
        verdict,
        reason,
    }
}

/// An approved waiver, as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaiverRecord {
    pub reason: String,
    #[serde(default)]
    pub note: Option<String>,
    pub approved_at: String,
    /// The job that waited for the approval.
    pub approval: String,
}

/// The waivers of every job: `<home>/baselines/waivers/<job>.json`.
pub struct Waivers {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl Waivers {
    pub fn new(home: &Path) -> Self {
        Waivers {
            dir: home.join("baselines").join("waivers"),
            lock: Mutex::new(()),
        }
    }

    /// The waivers of `job`, by deviation.
    pub fn of(&self, job: &str) -> BTreeMap<String, WaiverRecord> {
        fs::read(self.dir.join(format!("{job}.json")))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Record an approved waiver. One already there stays as it was.
    pub fn add(&self, job: &str, deviation: &str, record: WaiverRecord) -> Result<(), ApiError> {
        let _guard = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut all = self.of(job);
        all.entry(deviation.to_string()).or_insert(record);
        fs::create_dir_all(&self.dir).map_err(|error| {
            ApiError::internal(format!("cannot create {}: {error}", self.dir.display()))
        })?;
        let path = self.dir.join(format!("{job}.json"));
        write_json_atomic(&path, &all).map_err(|error| {
            ApiError::internal(format!("cannot write {}: {error}", path.display()))
        })
    }
}

/// `baseline.result`: the job's result as written, with its waivers now.
pub fn result_now(
    job: &str,
    own: Verdict,
    run: &BaselineRun,
    waivers: &BTreeMap<String, WaiverRecord>,
) -> BaselineResultResult {
    let deviations: Vec<BaselineDeviationNow> = run
        .deviations
        .iter()
        .map(|deviation| BaselineDeviationNow {
            id: deviation.id.clone(),
            check: deviation.check.clone(),
            step: deviation.step,
            verdict: deviation.verdict,
            reason: deviation.reason,
            waiver: waivers.get(&deviation.id).map(|waiver| BaselineWaiver {
                reason: waiver.reason.clone(),
                note: waiver.note.clone(),
                approved_at: waiver.approved_at.clone(),
            }),
        })
        .collect();
    BaselineResultResult {
        job: job.to_string(),
        own_verdict: own,
        checks: run.checks.clone(),
        overall: overall_of(own, &deviations),
        deviations,
    }
}

mod ops;

#[cfg(test)]
mod tests;
