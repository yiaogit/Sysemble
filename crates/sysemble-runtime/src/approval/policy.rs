//! The rules of the approval points: `policy.json` and its check against the
//! operation record (M4 contract Q4 items 1–3, design 0017 §6).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;
use sysemble_api::{
    ApiError, Auth, GateSetParams, GateState, GateSwitches, PolicySource,
    DEFAULT_APPROVAL_TIMEOUT_S, MAX_APPROVAL_TIMEOUT_S, MIN_APPROVAL_TIMEOUT_S,
};

use crate::oplog::{sha256_hex, Oplog, QueryFilters};

/// The rules in force and where they came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyState {
    pub gates: GateSwitches,
    pub approval_timeout_s: u64,
    pub source: PolicySource,
    pub saved_with: Option<Auth>,
}

impl PolicyState {
    fn defaults() -> Self {
        PolicyState {
            gates: GateSwitches::default(),
            approval_timeout_s: DEFAULT_APPROVAL_TIMEOUT_S,
            source: PolicySource::Defaults,
            saved_with: None,
        }
    }

    fn changed_outside() -> Self {
        PolicyState {
            gates: GateSwitches::all_on(),
            approval_timeout_s: DEFAULT_APPROVAL_TIMEOUT_S,
            source: PolicySource::ChangedOutside,
            saved_with: None,
        }
    }

    pub fn view(&self) -> GateState {
        GateState {
            gates: self.gates.into(),
            approval_timeout_s: self.approval_timeout_s,
            source: self.source,
            saved_with: self.saved_with,
        }
    }

    /// Whether `next` turns any gate off or makes the wait longer than the
    /// rules in force (Q4 item 2). When the rules were changed outside the
    /// app, every gate is on and the wait is the default: saving compares
    /// with that.
    pub fn loosened_by(&self, next: &GateSetParams) -> bool {
        let now = self.gates;
        let then = next.gates;
        (now.rm && !then.rm)
            || (now.network && !then.network)
            || (now.credential && !then.credential)
            || (now.forward && !then.forward)
            || next.approval_timeout_s > self.approval_timeout_s
    }
}

/// The rules, kept in memory and in `<home>/policy.json`.
pub struct PolicyStore {
    path: PathBuf,
    state: Mutex<PolicyState>,
}

impl PolicyStore {
    /// Read the file and check it against the last `gate.set` in the record
    /// (Q4 item 3). Anything that does not match is `changed_outside`.
    pub fn load(home: &Path, oplog: &Oplog) -> Self {
        let path = home.join("policy.json");
        let last = oplog
            .query(&QueryFilters {
                method: Some("gate.set".to_string()),
                result: Some(true),
                limit: 1,
                ..QueryFilters::default()
            })
            .ok()
            .and_then(|outcome| outcome.records.last().cloned());
        let file = fs::read(&path);
        let state = match (file, last) {
            (Err(error), None) if error.kind() == std::io::ErrorKind::NotFound => {
                PolicyState::defaults()
            }
            (Ok(bytes), Some(record)) if sha256_hex(&bytes) == record.params_sha256 => {
                match serde_json::from_slice::<GateSetParams>(&bytes) {
                    Ok(params) if valid_timeout(params.approval_timeout_s) => PolicyState {
                        gates: params.gates,
                        approval_timeout_s: params.approval_timeout_s,
                        source: PolicySource::Ok,
                        saved_with: params.auth,
                    },
                    _ => PolicyState::changed_outside(),
                }
            }
            _ => PolicyState::changed_outside(),
        };
        PolicyStore {
            path,
            state: Mutex::new(state),
        }
    }

    pub fn state(&self) -> PolicyState {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// `gate.set`: check, write the parameters exactly as the record will
    /// hash them, and put them in force. `params` is the normalised object
    /// from the request; the dispatch writes the record afterwards.
    pub fn set(&self, params: &Value) -> Result<GateState, ApiError> {
        let typed: GateSetParams = serde_json::from_value(params.clone())
            .map_err(|error| ApiError::invalid(format!("gate.set: {error}")))?;
        if !valid_timeout(typed.approval_timeout_s) {
            return Err(ApiError::invalid(format!(
                "approval_timeout_s must be between {MIN_APPROVAL_TIMEOUT_S} and {MAX_APPROVAL_TIMEOUT_S}"
            )));
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.loosened_by(&typed) && typed.auth != Some(Auth::DeviceOwner) {
            return Err(ApiError::invalid(
                "turning a gate off or making the wait longer needs the device owner's verification (auth: device_owner)",
            ));
        }
        let bytes = serde_json::to_string(params)
            .map_err(|error| ApiError::internal(format!("cannot encode the rules: {error}")))?;
        write_atomically(&self.path, bytes.as_bytes())
            .map_err(|error| ApiError::internal(format!("cannot write the rules: {error}")))?;
        *state = PolicyState {
            gates: typed.gates,
            approval_timeout_s: typed.approval_timeout_s,
            source: PolicySource::Ok,
            saved_with: typed.auth,
        };
        Ok(state.view())
    }
}

fn valid_timeout(seconds: u64) -> bool {
    (MIN_APPROVAL_TIMEOUT_S..=MAX_APPROVAL_TIMEOUT_S).contains(&seconds)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let temp = path.with_extension("json.tmp");
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written?;
    if let Some(dir) = path.parent() {
        if let Ok(dir) = fs::File::open(dir) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oplog::{params_sha256, OplogEntry};
    use serde_json::json;
    use sysemble_api::Actor;

    struct Home(PathBuf);
    impl Home {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "sysemble-policy-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Home(path)
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn record(oplog: &Oplog, params: &Value) {
        oplog
            .append(OplogEntry {
                session: "app".to_string(),
                actor: Actor::User,
                method: "gate.set".to_string(),
                target: String::new(),
                params_sha256: params_sha256(params),
                summary: String::new(),
                result: "ok".to_string(),
                duration_ms: 1,
                job: None,
            })
            .unwrap();
    }

    fn tight() -> Value {
        json!({"gates": {"rm": true, "network": true, "credential": true}, "approval_timeout_s": 3600, "auth": null})
    }

    #[test]
    fn neither_file_nor_record_gives_the_defaults() {
        let home = Home::new("defaults");
        let oplog = Oplog::open(home.0.join("oplog")).unwrap();
        let state = PolicyStore::load(&home.0, &oplog).state();
        assert_eq!(state.source, PolicySource::Defaults);
        assert_eq!(state.gates, GateSwitches::default());
    }

    #[test]
    fn a_saved_rule_matches_its_record_after_a_restart() {
        let home = Home::new("saved");
        let oplog = Oplog::open(home.0.join("oplog")).unwrap();
        let store = PolicyStore::load(&home.0, &oplog);
        let params = tight();
        store.set(&params).unwrap();
        record(&oplog, &params);
        // The file is the parameters exactly as the record hashes them.
        let bytes = fs::read(home.0.join("policy.json")).unwrap();
        assert_eq!(sha256_hex(&bytes), params_sha256(&params));
        let again = PolicyStore::load(&home.0, &oplog).state();
        assert_eq!(again.source, PolicySource::Ok);
        assert_eq!(again.approval_timeout_s, 3600);
        assert!(again.gates.rm && again.gates.network);
    }

    #[test]
    fn a_file_changed_removed_or_broken_outside_puts_every_gate_on() {
        for change in ["byte", "remove", "broken", "unrecorded"] {
            let home = Home::new(change);
            let oplog = Oplog::open(home.0.join("oplog")).unwrap();
            let store = PolicyStore::load(&home.0, &oplog);
            let loose = json!({"gates": {"rm": false, "network": false, "credential": false}, "approval_timeout_s": 86400, "auth": "device_owner"});
            store.set(&loose).unwrap();
            if change != "unrecorded" {
                record(&oplog, &loose);
            }
            let path = home.0.join("policy.json");
            match change {
                "byte" => {
                    let mut bytes = fs::read(&path).unwrap();
                    bytes.push(b' ');
                    fs::write(&path, bytes).unwrap();
                }
                "remove" => fs::remove_file(&path).unwrap(),
                "broken" => fs::write(&path, b"{").unwrap(),
                _ => {}
            }
            let state = PolicyStore::load(&home.0, &oplog).state();
            assert_eq!(state.source, PolicySource::ChangedOutside, "{change}");
            assert_eq!(state.gates, GateSwitches::all_on(), "{change}");
        }
    }

    #[test]
    fn loosening_needs_the_device_owner_and_tightening_does_not() {
        let home = Home::new("loosen");
        let oplog = Oplog::open(home.0.join("oplog")).unwrap();
        let store = PolicyStore::load(&home.0, &oplog);
        // From the defaults: turning `credential` off is loosening.
        let off = json!({"gates": {"rm": false, "network": false, "credential": false}, "approval_timeout_s": 86400});
        assert!(store.set(&off).is_err());
        // Turning `rm` on and shortening the wait is tightening.
        let on = json!({"gates": {"rm": true, "network": false, "credential": true}, "approval_timeout_s": 3600});
        store.set(&on).unwrap();
        // A longer wait is loosening.
        let longer = json!({"gates": {"rm": true, "network": false, "credential": true}, "approval_timeout_s": 7200});
        assert!(store.set(&longer).is_err());
        let longer = json!({"gates": {"rm": true, "network": false, "credential": true}, "approval_timeout_s": 7200, "auth": "device_owner"});
        assert_eq!(store.set(&longer).unwrap().approval_timeout_s, 7200);
        // Out of range.
        let short = json!({"gates": {"rm": true, "network": true, "credential": true}, "approval_timeout_s": 60});
        assert!(store.set(&short).is_err());
    }

    #[test]
    fn a_failed_policy_write_leaves_no_temporary_file() {
        let home = Home::new("write-temp");
        let path = home.0.join("policy.json");
        fs::create_dir(&path).unwrap();
        assert!(write_atomically(&path, b"not in place").is_err());
        let names: Vec<String> = fs::read_dir(&home.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp"))
            .collect();
        assert!(names.is_empty(), "temporary files left: {names:?}");

        fs::remove_dir(&path).unwrap();
        write_atomically(&path, b"in place").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"in place");
        assert!(fs::read_dir(&home.0)
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().contains(".tmp")));
    }
}
