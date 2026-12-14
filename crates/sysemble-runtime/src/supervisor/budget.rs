//! Count and memory budgets (design 0005 §6.1).

use sysemble_api::{ApiError, ErrorCode};

#[derive(Debug, Clone, Copy)]
pub struct BudgetLimits {
    /// Maximum number of active workspaces.
    pub max_count: usize,
    /// Maximum total guest memory in MiB.
    pub max_memory_mb: u64,
}

impl Default for BudgetLimits {
    fn default() -> Self {
        Self {
            max_count: 4,
            max_memory_mb: host_memory_mb().saturating_mul(60) / 100,
        }
    }
}

/// Check whether adding `memory_mb` keeps the active set within the limits.
pub fn check(
    limits: BudgetLimits,
    active: &[(&str, u64)],
    adding_memory_mb: u64,
) -> Result<(), ApiError> {
    check_with(limits, active, &[], adding_memory_mb, true)
}

/// [`check`], with `uncounted` taking memory but not counted (peer
/// targets: MP contract item 6), and `adds_one` saying whether what is added
/// is counted.
pub fn check_with(
    limits: BudgetLimits,
    counted: &[(&str, u64)],
    uncounted: &[(&str, u64)],
    adding_memory_mb: u64,
    adds_one: bool,
) -> Result<(), ApiError> {
    let count = counted.len();
    let active: Vec<(&str, u64)> = counted.iter().chain(uncounted).copied().collect();
    let memory: u64 = active.iter().map(|(_, memory)| *memory).sum();
    let mut problems = Vec::new();
    if adds_one && count + 1 > limits.max_count {
        problems.push(format!(
            "count {} would become {} (limit {})",
            count,
            count + 1,
            limits.max_count
        ));
    }
    if memory + adding_memory_mb > limits.max_memory_mb {
        problems.push(format!(
            "memory {} MiB would become {} MiB (limit {} MiB)",
            memory,
            memory + adding_memory_mb,
            limits.max_memory_mb
        ));
    }
    if problems.is_empty() {
        return Ok(());
    }
    let occupants = active
        .iter()
        .map(|(name, memory)| format!("{name} ({memory} MiB)"))
        .collect::<Vec<_>>()
        .join(", ");
    Err(ApiError::new(
        ErrorCode::SysembleBudgetExceeded,
        format!(
            "{}; occupied by: {}",
            problems.join("; "),
            if occupants.is_empty() {
                "nothing".to_string()
            } else {
                occupants
            }
        ),
    )
    .with_next("stop or remove a workspace, or raise the budget in settings"))
}

fn host_memory_mb() -> u64 {
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = std::process::Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
        {
            if let Ok(text) = String::from_utf8(output.stdout) {
                if let Ok(bytes) = text.trim().parse::<u64>() {
                    return bytes / (1024 * 1024);
                }
            }
        }
    }
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            if let Some(kb) = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok())
            {
                return kb / 1024;
            }
        }
    }
    8192
}
