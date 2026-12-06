//! What is done to a running target from outside it, as values: the link of
//! one interface, the hardware clock, and what the probe of a network saw
//! (contract N6, N7, N9). The `target.*` methods and the check executor
//! both speak in these.

use sysemble_api::LinkConditions;

/// What a `link`, `unplug` or `plug` fault does to one interface (contract
/// N6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkChange {
    /// Replace whatever conditions the interface had with these.
    Set(LinkConditions),
    Clear,
    Unplug,
    Plug,
}

/// A move of the hardware clock of a stopped target (contract N7.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClockChange {
    /// Read this time (RFC 3339, UTC) at the next boot.
    To(String),
    /// Move it by this many seconds.
    By(i64),
}

/// How a connection from the probe ended (design 0008 §8.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    Open,
    Refused,
    Timeout,
    Unreachable,
}

impl ProbeOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            ProbeOutcome::Open => "open",
            ProbeOutcome::Refused => "refused",
            ProbeOutcome::Timeout => "timeout",
            ProbeOutcome::Unreachable => "unreachable",
        }
    }
}

/// One connection from the probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub outcome: ProbeOutcome,
    pub elapsed_ms: u64,
}

impl ClockChange {
    /// The offset from real time a clock gets that had `offset_ms` before,
    /// now being `now_ms` (Unix milliseconds). `None` for a time that is
    /// not one (the definition was checked; a method checks first).
    pub fn applied_to(&self, offset_ms: i64, now_ms: i64) -> Option<i64> {
        match self {
            ClockChange::To(to) => sysemble_api::parse_utc_seconds(to)
                .map(|seconds| seconds.saturating_mul(1000).saturating_sub(now_ms)),
            ClockChange::By(seconds) => {
                Some(offset_ms.saturating_add(seconds.saturating_mul(1000)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_is_moved_to_a_time_or_by_seconds() {
        let to = ClockChange::To("1970-01-01T01:00:00Z".to_string());
        assert_eq!(to.applied_to(123, 1_000), Some(3_599_000));
        assert_eq!(ClockChange::By(-60).applied_to(5_000, 0), Some(-55_000));
        assert_eq!(ClockChange::To("soon".to_string()).applied_to(0, 0), None);
    }
}
