//! `env.inspect`: the shipped shell collector and its line parser.
//!
//! Output protocol: one TAB-separated record per line. Required records are
//! `os`, `kernel`, `arch`, `hostname`, `uptime_s`, `mem`; `collected_at` is
//! added by the collector. Optional records (`unit`, `port`, `disk`) may be
//! absent or empty. A missing/malformed required record is an internal error
//! (the product contract has no partial-result mode for inspect).

use std::net::Ipv4Addr;

use sysemble_api::{
    ApiError, EnvInspectResult, InspectAssertion, InspectDisk, InspectMemory, InspectPort,
    InspectSystem, InspectTarget,
};

/// The collector. It depends only on POSIX shell, coreutils, `/proc`, `ss` and
/// `systemctl` when present; no Python and no preinstalled Sysemble files.
pub const COLLECTOR: &str = r#"#!/bin/sh
line() { printf '%s\t%s\n' "$1" "$2"; }
if [ -r /etc/os-release ]; then
    . /etc/os-release
fi
line os "${PRETTY_NAME:-unknown}"
line kernel "$(uname -r 2>/dev/null || echo unknown)"
line arch "$(uname -m 2>/dev/null || echo unknown)"
line hostname "$(uname -n 2>/dev/null || echo unknown)"
if [ -r /proc/uptime ]; then
    line uptime_s "$(cut -d. -f1 /proc/uptime)"
else
    line uptime_s 0
fi
if [ -r /proc/meminfo ]; then
    awk '/^MemTotal:/{t=$2} /^MemAvailable:/{a=$2} END{printf "mem\t%d\t%d\n", t/1024, a/1024}' /proc/meminfo
else
    printf 'mem\t0\t0\n'
fi
if command -v systemctl >/dev/null 2>&1; then
    systemctl --failed --no-legend --plain 2>/dev/null | while IFS= read -r unit; do
        set -- $unit
        [ -n "${1:-}" ] && printf 'unit\t%s\n' "$1"
    done
fi
if command -v ss >/dev/null 2>&1; then
    ss -H -ltn 2>/dev/null | awk '{print $4}' | while IFS= read -r address; do
        host=${address%:*}
        port=${address##*:}
        [ -n "$host" ] && printf 'port\t%s\t%s\t\n' "$host" "$port"
    done
fi
if command -v df >/dev/null 2>&1; then
    df -PB1 / /work 2>/dev/null | awk 'NR>1 {print "disk\t" $6 "\t" $2 "\t" $4}' | sort -u
fi
line collected_at "$(date -u +%Y-%m-%dT%H:%M:%S.000Z)"
"#;

pub fn parse(output: &str) -> Result<EnvInspectResult, ApiError> {
    let mut os = None;
    let mut kernel = None;
    let mut arch = None;
    let mut hostname = None;
    let mut uptime_s = None;
    let mut memory = None;
    let mut collected_at = None;
    let mut failed_units = Vec::new();
    let mut listening = Vec::new();
    let mut disks = Vec::new();

    for (index, line) in output.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        let key = fields.first().copied().unwrap_or("");
        let missing = || {
            ApiError::internal(format!(
                "inspect collector output line {} is malformed: {line:?}",
                index + 1
            ))
        };
        match key {
            "os" => os = Some(fields.get(1).copied().ok_or_else(missing)?.to_string()),
            "kernel" => kernel = Some(fields.get(1).copied().ok_or_else(missing)?.to_string()),
            "arch" => arch = Some(fields.get(1).copied().ok_or_else(missing)?.to_string()),
            "hostname" => hostname = Some(fields.get(1).copied().ok_or_else(missing)?.to_string()),
            "uptime_s" => {
                uptime_s = Some(
                    fields
                        .get(1)
                        .ok_or_else(missing)?
                        .parse::<u64>()
                        .map_err(|_| missing())?,
                )
            }
            "mem" => {
                let total = fields
                    .get(1)
                    .ok_or_else(missing)?
                    .parse::<u64>()
                    .map_err(|_| missing())?;
                let available = fields
                    .get(2)
                    .ok_or_else(missing)?
                    .parse::<u64>()
                    .map_err(|_| missing())?;
                memory = Some(InspectMemory {
                    total_mb: total,
                    available_mb: available,
                });
            }
            "unit" => {
                if let Some(unit) = fields.get(1).filter(|unit| !unit.is_empty()) {
                    failed_units.push((*unit).to_string());
                }
            }
            "port" => {
                let host = fields.get(1).copied().unwrap_or("");
                let port = fields
                    .get(2)
                    .and_then(|port| port.parse::<u16>().ok())
                    .ok_or_else(missing)?;
                listening.push(InspectPort {
                    address: host.to_string(),
                    port,
                    process: fields
                        .get(3)
                        .filter(|p| !p.is_empty())
                        .map(|p| (*p).to_string()),
                });
            }
            "disk" => {
                let mount = fields.get(1).copied().unwrap_or("").to_string();
                let total = fields
                    .get(2)
                    .and_then(|value| value.parse::<u64>().ok())
                    .ok_or_else(missing)?;
                let available = fields
                    .get(3)
                    .and_then(|value| value.parse::<u64>().ok())
                    .ok_or_else(missing)?;
                if !disks.iter().any(|disk: &InspectDisk| disk.mount == mount) {
                    disks.push(InspectDisk {
                        mount,
                        total_bytes: total,
                        available_bytes: available,
                    });
                }
            }
            "collected_at" => {
                collected_at = Some(fields.get(1).copied().ok_or_else(missing)?.to_string())
            }
            "" => {}
            other => {
                return Err(ApiError::internal(format!(
                    "inspect collector emitted unknown record `{other}`"
                )))
            }
        }
    }

    Ok(EnvInspectResult {
        system: InspectSystem {
            os: os.ok_or_else(|| ApiError::internal("inspect output is missing `os`"))?,
            kernel: kernel
                .ok_or_else(|| ApiError::internal("inspect output is missing `kernel`"))?,
            arch: arch.ok_or_else(|| ApiError::internal("inspect output is missing `arch`"))?,
            hostname: hostname
                .ok_or_else(|| ApiError::internal("inspect output is missing `hostname`"))?,
        },
        uptime_s: uptime_s
            .ok_or_else(|| ApiError::internal("inspect output is missing `uptime_s`"))?,
        failed_units,
        listening,
        disks,
        memory: memory.ok_or_else(|| ApiError::internal("inspect output is missing `mem`"))?,
        targets: Vec::<InspectTarget>::new(),
        last_assertion: Option::<InspectAssertion>::None,
        collected_at: collected_at
            .ok_or_else(|| ApiError::internal("inspect output is missing `collected_at`"))?,
    })
}

/// Parse a `port` host field; helpful for tests.
pub fn parse_address(text: &str) -> Option<Ipv4Addr> {
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collector_is_valid_posix_shell() {
        let status = std::process::Command::new("sh")
            .args(["-n", "-c", COLLECTOR])
            .status()
            .expect("sh");
        assert!(status.success());
    }

    #[test]
    fn parses_a_representative_output() {
        let output = [
            "os\tDebian GNU/Linux 13",
            "kernel\t6.12.0",
            "arch\taarch64",
            "hostname\tdev",
            "uptime_s\t42",
            "mem\t4096\t3000",
            "unit\tfoo.service",
            "port\t0.0.0.0\t22\t",
            "disk\t/\t1000\t500",
            "collected_at\t2026-12-01T00:00:00.000Z",
        ]
        .join("\n");
        let result = parse(&output).expect("parse");
        assert_eq!(result.system.kernel, "6.12.0");
        assert_eq!(result.uptime_s, 42);
        assert_eq!(result.memory.total_mb, 4096);
        assert_eq!(result.listening[0].port, 22);
        assert_eq!(result.disks[0].mount, "/");
    }

    #[test]
    fn parses_real_debian_trixie_output() {
        let output = include_str!("../tests/fixtures/trixie-inspect.txt");
        let result = parse(output).expect("parse trixie output");
        assert!(result.system.os.starts_with("Debian"));
        assert!(!result.system.kernel.is_empty());
        assert!(result.memory.total_mb > 0);
        assert!(result.collected_at.ends_with('Z'));
    }

    #[test]
    fn missing_required_fields_are_errors() {
        let output =
            "os\tDebian\narch\taarch64\nhostname\tdev\nuptime_s\t1\nmem\t1\t1\ncollected_at\tnow";
        assert!(parse(output).is_err());
    }
}
