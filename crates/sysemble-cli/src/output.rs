//! Formatting shared by the commands.
//!
//! Everything here is pure: the functions return strings and never touch the
//! process streams, so the output formats can be unit-tested.

use sysemble_core::{Diagnostic, Plan, SpecError};
use sysemble_env::EnvRecord;

/// Which env command produced a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvAction {
    Up,
    Status,
    Down,
}

/// Human-readable diagnostic line: `error[code] /path: message`.
pub fn diagnostic_line(diagnostic: &Diagnostic) -> String {
    format!(
        "{}[{}] {}: {}",
        diagnostic.severity.as_str(),
        diagnostic.code,
        diagnostic.path,
        diagnostic.message
    )
}

/// One-line summary printed to stderr after a successful plan.
pub fn plan_summary(plan: &Plan) -> String {
    format!(
        "plan: {} packages, {} MB",
        plan.packages.len(),
        plan.estimates.image_mb
    )
}

/// Pretty JSON array of diagnostics, as emitted by `validate --json`.
pub fn diagnostics_json(diagnostics: &[Diagnostic]) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(diagnostics)
}

/// Pretty JSON plan document, as emitted by `plan`.
pub fn plan_json(plan: &Plan) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(plan)
}

/// Pretty JSON env record, as emitted by `env up|status|down --json`.
///
/// The `env up` and `env status` bodies are the same document shape; `state`
/// reflects the live state for status.
pub fn env_json(record: &EnvRecord) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(record)
}

/// Human-readable lines for an env command.
pub fn env_human(record: &EnvRecord, action: EnvAction, reused: bool) -> Vec<String> {
    let mut lines = Vec::new();
    match action {
        EnvAction::Up if reused => {
            lines.push(format!("env {} is already running", record.name));
        }
        EnvAction::Up => lines.push(format!("env {} is running", record.name)),
        EnvAction::Status => lines.push(format!("env {} is {}", record.name, record.state)),
        EnvAction::Down if record.state != "stopped" => lines.push(format!(
            "env {} is {}; the recorded helper was not signalled",
            record.name, record.state
        )),
        EnvAction::Down => lines.push(format!("env {} is stopped", record.name)),
    }
    lines.push(format!("  id:        {}", record.id));
    lines.push(format!("  state dir: {}", record.state_dir));

    match action {
        EnvAction::Down => {
            lines.push(format!(
                "  disk kept: {}",
                std::path::Path::new(&record.state_dir)
                    .join("vm-disk.img")
                    .display()
            ));
            lines.push(format!("  ssh key kept: {}", record.ssh.key));
        }
        EnvAction::Up | EnvAction::Status
            if record.state == "stopped" || record.state == "stale" || record.state == "failed" =>
        {
            if record.state == "stale" {
                lines.push(
                    "  note: the helper process is gone but env.json still said running"
                        .to_string(),
                );
            }
            lines.push(format!("  next: sysemble env up --env {}", record.env_file));
        }
        EnvAction::Up | EnvAction::Status => {
            if let Some(spec) = &record.spec {
                lines.push(format!("  spec:      {spec}"));
            }
            lines.push(format!(
                "  image:     {} ({})",
                record.image, record.image_dir
            ));
            lines.push(format!("  base:      {}", record.base.disk_sha256));
            lines.push(format!("  mac:       {}", record.mac));
            lines.push(format!(
                "  repo:      {} -> {} ({})",
                record.repo.host, record.repo.guest, record.repo.access
            ));
            if !record.ssh.host.is_empty() {
                lines.push(format!("  ssh:       {}", record.ssh.command));
            }
            if let Some(pid) = record.helper_pid {
                lines.push(format!("  helper:    pid {pid}"));
            }
            if let Some(started_at) = &record.started_at {
                lines.push(format!("  started:   {started_at}"));
            }
        }
    }
    lines
}

/// Wrap a document-level load failure as a diagnostic.
///
/// [`sysemble_core`] returns [`SpecError`] rather than a [`Diagnostic`] when a
/// spec cannot be read or parsed, because there is no spec document to point
/// into. The CLI wraps it so `validate --json` always emits the same array
/// shape. `spec.read` and `spec.parse` are CLI-level codes; they are not part
/// of the core's stable validation code set.
pub fn spec_error_diagnostic(error: &SpecError) -> Diagnostic {
    let code = match error {
        SpecError::Read { .. } => "spec.read",
        SpecError::Parse { .. } => "spec.parse",
    };
    Diagnostic::error(code, "/", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_diagnostics_one_per_line() {
        let error = Diagnostic::error("spec.meta.name.invalid", "/meta/name", "bad name");
        assert_eq!(
            diagnostic_line(&error),
            "error[spec.meta.name.invalid] /meta/name: bad name"
        );

        let warning = Diagnostic::warning(
            "spec.target.base.release.missing",
            "/target/base/release",
            "no release",
        );
        assert_eq!(
            diagnostic_line(&warning),
            "warning[spec.target.base.release.missing] /target/base/release: no release"
        );
    }

    #[test]
    fn diagnostic_json_is_a_pretty_array() {
        let json = diagnostics_json(&[Diagnostic::error("x", "/x", "boom")])
            .expect("diagnostics must serialize");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("must be valid JSON");
        assert!(parsed.is_array());
        assert_eq!(parsed[0]["severity"], "error");
        assert_eq!(parsed[0]["code"], "x");
        assert!(json.contains('\n'), "expected pretty output, got {json}");
    }

    #[test]
    fn wraps_spec_errors_as_diagnostics() {
        let error = SpecError::Read {
            path: std::path::PathBuf::from("missing.yaml"),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "missing"),
        };
        let diagnostic = spec_error_diagnostic(&error);
        assert_eq!(diagnostic.code, "spec.read");
        assert_eq!(diagnostic.path, "/");
        assert!(diagnostic.message.contains("missing.yaml"));
    }

    fn record(state: &str) -> EnvRecord {
        EnvRecord {
            api_version: "sysemble/env/v1".to_string(),
            name: "dev".to_string(),
            id: "dev-1a2b3c".to_string(),
            state: state.to_string(),
            runtime: "vm".to_string(),
            spec: Some("/repo/buildspec.yaml".to_string()),
            spec_sha256: Some("a".repeat(64)),
            env_file: "/repo/env.yaml".to_string(),
            env_sha256: "b".repeat(64),
            repo: sysemble_env::RepoRecord {
                host: "/repo".to_string(),
                guest: "/work".to_string(),
                access: "rw".to_string(),
                host_uid: 501,
                host_gid: 20,
            },
            image: "sysemble-vm:0.3.0".to_string(),
            image_dir: "/images/0.3.0".to_string(),
            mac: "02:11:22:33:44:55".to_string(),
            base: sysemble_env::BaseRecord {
                image_ref: "sysemble-vm:0.3.0".to_string(),
                disk_sha256: "c".repeat(64),
            },
            ssh: sysemble_env::SshRecord {
                host: "192.168.64.5".to_string(),
                port: 22,
                user: "dev".to_string(),
                key: "/state/dev/ssh/id_ed25519".to_string(),
                known_hosts: "/state/dev/known_hosts".to_string(),
                command: "ssh -i '/state/dev/ssh/id_ed25519' -o IdentitiesOnly=yes \
                          -o UserKnownHostsFile='/state/dev/known_hosts' \
                          -o StrictHostKeyChecking=yes -p 22 dev@192.168.64.5"
                    .to_string(),
            },
            helper_pid: Some(12345),
            boot_id: Some("boot-1".to_string()),
            started_at: Some("2026-11-30T00:00:00Z".to_string()),
            state_dir: "/state/dev".to_string(),
            warnings: vec!["disk warning".to_string()],
        }
    }

    #[test]
    fn env_json_matches_the_frozen_shape() {
        let json = env_json(&record("running")).expect("env record must serialize");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["apiVersion"], "sysemble/env/v1");
        assert_eq!(value["name"], "dev");
        assert_eq!(value["id"], "dev-1a2b3c");
        assert_eq!(value["state"], "running");
        assert_eq!(value["runtime"], "vm");
        assert_eq!(value["repo"]["guest"], "/work");
        assert_eq!(value["repo"]["host_uid"], 501);
        assert_eq!(value["image"], "sysemble-vm:0.3.0");
        assert_eq!(value["mac"], "02:11:22:33:44:55");
        assert_eq!(value["base"]["ref"], "sysemble-vm:0.3.0");
        assert!(value.get("ports").is_none());
        assert!(value.get("profile").is_none());
        assert!(value["ssh"]["command"]
            .as_str()
            .unwrap()
            .starts_with("ssh -i '"));
        assert_eq!(value["helper_pid"], 12345);
        assert_eq!(value["warnings"][0], "disk warning");
    }

    #[test]
    fn env_human_shows_the_ssh_command_for_a_running_env() {
        let lines = env_human(&record("running"), EnvAction::Up, false);
        let text = lines.join("\n");
        assert!(text.starts_with("env dev is running"), "{text}");
        assert!(
            text.contains("ssh -i '/state/dev/ssh/id_ed25519'"),
            "{text}"
        );
        assert!(text.contains("02:11:22:33:44:55"), "{text}");
        assert!(text.contains("/repo -> /work (rw)"), "{text}");
        assert!(!text.contains("ports"), "{text}");

        let reused = env_human(&record("running"), EnvAction::Up, true);
        assert!(reused[0].contains("already running"), "{:?}", reused[0]);

        let stopped = env_human(&record("stopped"), EnvAction::Status, false);
        assert!(stopped[0].contains("stopped"));
        assert!(stopped.join("\n").contains("next: sysemble env up"));

        let down = env_human(&record("stopped"), EnvAction::Down, false);
        assert!(down
            .join("\n")
            .contains("disk kept: /state/dev/vm-disk.img"));
    }
}
