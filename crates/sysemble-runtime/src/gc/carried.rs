//! What came from elsewhere to be judged again (design 0034 §3): the states
//! in `replay-states/` and the records in `replays/`. `gc` removes neither;
//! it says that they are there, how large and how old they are, and how a
//! state is removed.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::SystemTime;

use super::{GcOptions, Plan};
use crate::i18n::fill;

/// A replay state as its directory shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) id: String,
    /// What it takes, holes left out.
    pub(crate) on_disk: u64,
    pub(crate) imported: Option<SystemTime>,
}

pub(super) fn on_disk(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.is_dir() {
        return fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| on_disk(&entry.path()))
            .sum();
    }
    if metadata.is_file() {
        metadata.blocks().saturating_mul(512)
    } else {
        0
    }
}

/// Every replay state, by id, whether or not it can be read. A state that
/// is being imported has another name until it is whole.
pub(crate) fn states(home: &Path) -> Vec<Kept> {
    let mut found: Vec<Kept> = fs::read_dir(home.join("replay-states"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            let whole = entry.file_type().is_ok_and(|kind| kind.is_dir());
            (whole && sysemble_api::is_state_id(&id)).then(|| Kept {
                on_disk: on_disk(&entry.path()),
                // Written once, when it was imported.
                imported: fs::metadata(entry.path().join("state.json"))
                    .and_then(|metadata| metadata.modified())
                    .ok(),
                id,
            })
        })
        .collect();
    found.sort_by(|one, other| one.id.cmp(&other.id));
    found
}

pub(super) fn plan(home: &Path, options: &GcOptions, plan: &mut Plan) {
    for state in states(home) {
        let days = state
            .imported
            .and_then(|imported| options.now.duration_since(imported).ok())
            .map_or(0, |age| age.as_secs() / 86_400);
        plan.skip(
            state.id.clone(),
            fill(
                "保留：导入的重放状态，占用磁盘 {bytes} 字节，{days} 天前导入；不自动回收。不要了就删：sysemble state rm {id}",
                &[("bytes", &state.on_disk), ("days", &days), ("id", &state.id)],
            ),
        );
    }
    let records: Vec<u64> = fs::read_dir(home.join("replays"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".json"))
        .filter_map(|entry| entry.metadata().ok())
        .map(|metadata| metadata.len())
        .collect();
    if !records.is_empty() {
        plan.skip(
            "replays",
            fill(
                "保留：重放的记录 {count} 份，共 {bytes} 字节；它们的摘要在操作记录里，不回收",
                &[
                    ("count", &records.len()),
                    ("bytes", &records.iter().sum::<u64>()),
                ],
            ),
        );
    }
}

/// For `doctor`, where there is a state at all.
pub(crate) fn doctor_line(states: &[Kept]) -> Option<String> {
    let bytes: u64 = states.iter().map(|state| state.on_disk).sum();
    let ids: Vec<&str> = states.iter().map(|state| state.id.as_str()).collect();
    (!states.is_empty()).then(|| {
        format!(
            "{} replay state(s), {bytes} bytes on disk; kept until removed: sysemble state rm <id> ({})",
            states.len(),
            ids.join(", ")
        )
    })
}
