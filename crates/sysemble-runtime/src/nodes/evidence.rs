//! Which nodes the registered evidence refers to.
//!
//! Evidence is what the operation log has a registration of (contract L10,
//! amendment 10): a directory `evidence/<id>/` nobody registered is not
//! evidence and keeps nothing. Which ids are registered is the caller's to
//! say — see [`Registered`] — because reading the log is its business, and
//! because "the log could not be read" must not be taken for "nothing is
//! registered".
//!
//! Each verdict has a directory `evidence/<id>/` with a `manifest.json`
//! (contract L10). Only three things in it matter here: the id, the overall
//! verdict, and `origin`, the workspace and checkpoint the verdict was asked
//! from. The manifest is read loosely on purpose — fields this code does not
//! know are ignored — so that a newer runtime's evidence is still understood.
//!
//! A manifest that cannot be read is not skipped silently: the caller is
//! told, because then it is not known what that evidence refers to.

use std::fs;
use std::path::Path;

use serde::Deserialize;
use sysemble_api::{
    is_checkpoint_id, is_env_name, is_evidence_id, NodeRef, Verdict, EVIDENCE_MANIFEST_FILE,
};

use super::EvidenceLink;

/// A manifest larger than this is not a manifest.
const MANIFEST_MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Deserialize)]
struct ManifestOrigin {
    workspace: String,
    #[serde(default)]
    checkpoint: Option<String>,
}

#[derive(Deserialize)]
struct ManifestLinks {
    id: String,
    verdict: Verdict,
    #[serde(default)]
    origin: Option<ManifestOrigin>,
}

/// What the evidence directory says about nodes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvidenceLinks {
    /// One entry per verdict that names a checkpoint, in registration order
    /// (the numeric order of the ids).
    pub links: Vec<EvidenceLink>,
    /// What could not be read: the ids of evidence directories whose
    /// manifest could not be read or understood, and `"."` when the evidence
    /// directory itself, or one of its entries, could not be listed. Not
    /// empty means: what the evidence refers to is not fully known.
    pub unreadable: Vec<String>,
}

/// The entry in [`EvidenceLinks::unreadable`] that stands for the evidence
/// directory itself.
pub const UNREADABLE_DIRECTORY: &str = ".";

/// Which evidence counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registered<'a> {
    /// These ids, in the order they were registered. One whose directory is
    /// not there refers to nothing that can be read and links nothing
    /// (contract L12: a reference is evidence that is registered **and**
    /// there); one whose directory is there and cannot be understood is
    /// reported as unreadable.
    Known(&'a [String]),
    /// The operation log could not be read through, so it is not known what
    /// is registered. Every directory that looks like evidence is read, and
    /// the answer is marked as not fully known.
    Unknown,
    /// There is no operation log to ask (a supervisor on its own, `gc`
    /// without a runtime): every directory that looks like evidence counts,
    /// which can only keep more.
    NotAsked,
}

/// Read the manifests of the evidence that counts below `evidence_dir`.
///
/// With [`Registered::Known`], only those. Otherwise every
/// `evidence/<id>/manifest.json`: a directory that does not exist is an
/// empty answer; one that exists but cannot be listed is **not** — the
/// evidence is there and unread — and neither is an entry that fails while
/// listing; both are reported in `unreadable`. Entries that are not
/// evidence ids (temporary directories, stray files) are ignored.
pub fn read_links(evidence_dir: &Path, registered: Registered<'_>) -> EvidenceLinks {
    let mut result = EvidenceLinks::default();
    let ids: Vec<String> = match registered {
        Registered::Known(ids) => {
            let mut seen = std::collections::BTreeSet::new();
            ids.iter()
                .filter(|id| is_evidence_id(id) && seen.insert(id.as_str()))
                // Registered and gone: nothing there to refer to anything.
                .filter(|id| evidence_dir.join(id).is_dir())
                .cloned()
                .collect()
        }
        Registered::Unknown | Registered::NotAsked => {
            if registered == Registered::Unknown {
                mark_directory_unreadable(&mut result);
            }
            listed(evidence_dir, &mut result)
        }
    };
    for id in ids {
        match read_one(&evidence_dir.join(&id).join(EVIDENCE_MANIFEST_FILE), &id) {
            Ok(Some(link)) => result.links.push(link),
            Ok(None) => {}
            Err(()) => result.unreadable.push(id),
        }
    }
    result
}

/// Every entry of `evidence_dir` that is named like evidence, in the
/// numeric order of the ids.
fn listed(evidence_dir: &Path, result: &mut EvidenceLinks) -> Vec<String> {
    let mut ids: Vec<(u64, String)> = Vec::new();
    match fs::read_dir(evidence_dir) {
        Ok(entries) => {
            for entry in entries {
                let Ok(entry) = entry else {
                    mark_directory_unreadable(result);
                    continue;
                };
                let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                if !is_evidence_id(&name) {
                    continue;
                }
                let number = name[1..].parse::<u64>().unwrap_or(u64::MAX);
                ids.push((number, name));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => mark_directory_unreadable(result),
    }
    ids.sort();
    ids.into_iter().map(|(_, id)| id).collect()
}

fn mark_directory_unreadable(result: &mut EvidenceLinks) {
    if !result
        .unreadable
        .iter()
        .any(|id| id == UNREADABLE_DIRECTORY)
    {
        result.unreadable.push(UNREADABLE_DIRECTORY.to_string());
    }
}

/// `Ok(None)`: a sound manifest that names no checkpoint.
fn read_one(path: &Path, id: &str) -> Result<Option<EvidenceLink>, ()> {
    let metadata = fs::metadata(path).map_err(|_| ())?;
    if !metadata.is_file() || metadata.len() > MANIFEST_MAX_BYTES {
        return Err(());
    }
    let bytes = fs::read(path).map_err(|_| ())?;
    let manifest: ManifestLinks = serde_json::from_slice(&bytes).map_err(|_| ())?;
    // A manifest that claims to be another evidence is damaged.
    if manifest.id != id {
        return Err(());
    }
    let Some(origin) = manifest.origin else {
        return Ok(None);
    };
    let Some(checkpoint) = origin.checkpoint else {
        // The verdict came from a workspace, but no save point could be
        // taken before it (design 0006 rule 3): there is no node to keep.
        return Ok(None);
    };
    if !is_env_name(&origin.workspace) || !is_checkpoint_id(&checkpoint) {
        return Err(());
    }
    Ok(Some(EvidenceLink {
        id: id.to_string(),
        verdict: manifest.verdict,
        node: NodeRef::new(origin.workspace, checkpoint),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!(
                "sysemble-nodes-evidence-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        fn manifest(&self, id: &str, text: &str) {
            let dir = self.0.join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(EVIDENCE_MANIFEST_FILE), text).unwrap();
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn no_directory_is_no_evidence() {
        let dir = Dir::new("none");
        assert_eq!(
            read_links(&dir.0.join("evidence"), Registered::NotAsked),
            EvidenceLinks::default()
        );
        assert_eq!(
            read_links(&dir.0, Registered::NotAsked),
            EvidenceLinks::default()
        );
    }

    #[test]
    fn links_come_in_numeric_order_and_unknown_fields_are_ignored() {
        let dir = Dir::new("order");
        dir.manifest(
            "e10",
            r#"{"id":"e10","verdict":"pass","origin":{"workspace":"dev","checkpoint":"c3","stage":null},"future":1}"#,
        );
        dir.manifest(
            "e2",
            r#"{"id":"e2","verdict":"fail","origin":{"workspace":"dev","checkpoint":"c3","stage":"kernel"}}"#,
        );
        dir.manifest(
            "e9",
            r#"{"id":"e9","verdict":"inconclusive","origin":{"workspace":"exp","checkpoint":"c1"}}"#,
        );
        let found = read_links(&dir.0, Registered::NotAsked);
        assert!(found.unreadable.is_empty());
        let got: Vec<(&str, Verdict, String)> = found
            .links
            .iter()
            .map(|link| (link.id.as_str(), link.verdict, link.node.id()))
            .collect();
        assert_eq!(
            got,
            [
                ("e2", Verdict::Fail, "dev:c3".to_string()),
                ("e9", Verdict::Inconclusive, "exp:c1".to_string()),
                ("e10", Verdict::Pass, "dev:c3".to_string()),
            ]
        );
    }

    #[test]
    fn evidence_without_a_node_is_sound_and_links_nothing() {
        let dir = Dir::new("nonode");
        // An image from outside: no origin at all.
        dir.manifest("e1", r#"{"id":"e1","verdict":"pass","origin":null}"#);
        dir.manifest("e2", r#"{"id":"e2","verdict":"pass"}"#);
        // From a workspace, but the save point could not be taken.
        dir.manifest(
            "e3",
            r#"{"id":"e3","verdict":"fail","origin":{"workspace":"dev","checkpoint":null}}"#,
        );
        assert_eq!(
            read_links(&dir.0, Registered::NotAsked),
            EvidenceLinks::default()
        );
    }

    #[test]
    fn damaged_manifests_are_reported_not_skipped() {
        let dir = Dir::new("damaged");
        dir.manifest("e1", "{ not json");
        // Says it is another evidence.
        dir.manifest("e2", r#"{"id":"e7","verdict":"pass"}"#);
        // No verdict.
        dir.manifest("e3", r#"{"id":"e3"}"#);
        // An origin that is not a node.
        dir.manifest(
            "e4",
            r#"{"id":"e4","verdict":"pass","origin":{"workspace":"../x","checkpoint":"c1"}}"#,
        );
        dir.manifest(
            "e5",
            r#"{"id":"e5","verdict":"pass","origin":{"workspace":"dev","checkpoint":"1"}}"#,
        );
        // The directory is there, the manifest is not.
        fs::create_dir_all(dir.0.join("e6")).unwrap();
        // The manifest is a directory.
        fs::create_dir_all(dir.0.join("e8").join(EVIDENCE_MANIFEST_FILE)).unwrap();
        // One sound entry among them still comes through.
        dir.manifest(
            "e7",
            r#"{"id":"e7","verdict":"pass","origin":{"workspace":"dev","checkpoint":"c1"}}"#,
        );
        let found = read_links(&dir.0, Registered::NotAsked);
        assert_eq!(found.unreadable, ["e1", "e2", "e3", "e4", "e5", "e6", "e8"]);
        assert_eq!(found.links.len(), 1);
        assert_eq!(found.links[0].id, "e7");
    }

    #[test]
    fn a_directory_that_cannot_be_listed_is_unknown_not_empty() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new("unlistable");
        dir.manifest(
            "e1",
            r#"{"id":"e1","verdict":"pass","origin":{"workspace":"dev","checkpoint":"c1"}}"#,
        );
        // Something that is not a directory where the evidence should be.
        let file = dir.0.join("not-a-directory");
        fs::write(&file, "x").unwrap();
        assert_eq!(
            read_links(&file, Registered::NotAsked).unreadable,
            [UNREADABLE_DIRECTORY]
        );
        // A directory without permission to list it. (A process that may
        // read anything, as some test runners are, lists it all the same;
        // then there is nothing to check here.)
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o000)).unwrap();
        let listable = fs::read_dir(&dir.0).is_ok();
        let found = read_links(&dir.0, Registered::NotAsked);
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o700)).unwrap();
        if !listable {
            assert_eq!(found.unreadable, [UNREADABLE_DIRECTORY]);
            assert!(found.links.is_empty());
        }
    }

    #[test]
    fn things_that_are_not_evidence_are_ignored() {
        let dir = Dir::new("stray");
        fs::create_dir_all(dir.0.join(".tmp-e3-123")).unwrap();
        fs::create_dir_all(dir.0.join("notes")).unwrap();
        fs::create_dir_all(dir.0.join("e0")).unwrap();
        fs::write(dir.0.join("README"), "x").unwrap();
        assert_eq!(
            read_links(&dir.0, Registered::NotAsked),
            EvidenceLinks::default()
        );
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn only_what_is_registered_counts_in_the_order_it_was_registered() {
        let dir = Dir::new("registered");
        for (id, node) in [("e1", "c1"), ("e2", "c2"), ("e3", "c3"), ("e4", "c4")] {
            dir.manifest(
                id,
                &format!(
                    r#"{{"id":"{id}","verdict":"pass","origin":{{"workspace":"dev","checkpoint":"{node}"}}}}"#
                ),
            );
        }
        // e4 is a directory nobody registered; e9 is registered and gone.
        let registered = ids(&["e3", "e1", "e9", "e2", "e3"]);
        let found = read_links(&dir.0, Registered::Known(&registered));
        assert!(found.unreadable.is_empty(), "{:?}", found.unreadable);
        assert_eq!(
            found
                .links
                .iter()
                .map(|link| (link.id.as_str(), link.node.id()))
                .collect::<Vec<_>>(),
            [
                ("e3", "dev:c3".to_string()),
                ("e1", "dev:c1".to_string()),
                ("e2", "dev:c2".to_string()),
            ]
        );
        // Nothing registered: nothing counts, whatever lies there.
        assert_eq!(
            read_links(&dir.0, Registered::Known(&[])),
            EvidenceLinks::default()
        );
    }

    #[test]
    fn registered_evidence_that_cannot_be_understood_is_reported() {
        let dir = Dir::new("registered-damaged");
        dir.manifest("e1", "{ not json");
        // The directory is there, the manifest is not.
        fs::create_dir_all(dir.0.join("e2")).unwrap();
        // Unregistered and damaged: not evidence, so not a doubt either.
        dir.manifest("e3", "{ not json");
        let registered = ids(&["e1", "e2"]);
        let found = read_links(&dir.0, Registered::Known(&registered));
        assert_eq!(found.unreadable, ["e1", "e2"]);
        assert!(found.links.is_empty());
    }

    #[test]
    fn when_it_is_not_known_what_is_registered_everything_is_read_and_doubted() {
        let dir = Dir::new("unknown");
        dir.manifest(
            "e1",
            r#"{"id":"e1","verdict":"pass","origin":{"workspace":"dev","checkpoint":"c1"}}"#,
        );
        let found = read_links(&dir.0, Registered::Unknown);
        assert_eq!(found.unreadable, [UNREADABLE_DIRECTORY]);
        assert_eq!(found.links.len(), 1);
        // Even with no evidence directory at all.
        let nothing = read_links(&dir.0.join("none"), Registered::Unknown);
        assert_eq!(nothing.unreadable, [UNREADABLE_DIRECTORY]);
    }
}
