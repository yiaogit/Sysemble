//! `assert: {probe: …}` (design 0035): the checker machine looks at the
//! target from outside, and what it saw is judged by the table in
//! [`OutsideProbe::judge`]. The record keeps what was seen, not only what it
//! came to.

use sysemble_api::{
    AssertStep, EveryPortRecord, Outcome, OutsideProbe, OutsideProbeRecord, OutsideSeen,
    PortExpect, Reason, StepAction, StepProbe, Verdict,
};

use super::steps::{refused, Done, Hands};
use crate::target::outside::Question;

impl Hands<'_> {
    pub(super) fn assert_probe(&self, assert: &AssertStep) -> Done {
        let asked = assert
            .probe
            .as_ref()
            .and_then(|probe| Some((probe, Question::of(probe)?)));
        let Some((probe, question)) = asked else {
            return Done::inconclusive(
                Reason::ToolError,
                "a probe that asks for not exactly one thing reached the executor",
            );
        };
        let record = match self.bench.look_from_outside(question) {
            Ok(record) => record,
            Err(refusal) => return refused(StepAction::AssertProbe, &refusal),
        };
        if record.seen == OutsideSeen::NoAnswer {
            // A machine that ended meanwhile is silent too, and that is not
            // the silence of its port.
            if let Err(done) = self.running(StepAction::AssertProbe) {
                return *done;
            }
        }
        let outcome = probe.judge(&record);
        let mut done = Done::of(outcome, said(probe, &record, outcome));
        done.probe = Some(StepProbe::Outside(record));
        done
    }
}

/// At most this many ports are named in a sentence.
const NAMED_MAX: usize = 20;

fn names(ports: &[u16]) -> String {
    let mut named: Vec<String> = ports.iter().take(NAMED_MAX).map(u16::to_string).collect();
    if ports.len() > NAMED_MAX {
        named.push(format!("and {} more", ports.len() - NAMED_MAX));
    }
    named.join(", ")
}

fn said_of_every_port(
    probe: &OutsideProbe,
    ports: &EveryPortRecord,
    outcome: Outcome,
    elapsed_ms: u64,
) -> String {
    let open = match ports.open_count {
        0 => "none takes a connection".to_string(),
        1 => format!("one takes a connection ({})", names(&ports.open)),
        count => format!("{count} take a connection ({})", names(&ports.open)),
    };
    let what = format!(
        "from outside, all 65535 TCP ports in {} s: {open}, {} refuse, {} do not answer",
        elapsed_ms.div_ceil(1000),
        ports.closed,
        ports.no_answer
    );
    if outcome.verdict != Verdict::Fail {
        return what;
    }
    format!(
        "{what}; `tcp_only` does not allow {}",
        names(&probe.not_allowed(ports))
    )
}

/// One sentence: from where, what was seen, and what that comes to when it
/// is not a plain pass.
fn said(probe: &OutsideProbe, record: &OutsideProbeRecord, outcome: Outcome) -> String {
    if let Some(ports) = &record.ports {
        return said_of_every_port(probe, ports, outcome, record.elapsed_ms);
    }
    let by = record.by.as_deref().unwrap_or("");
    let seen = match record.seen {
        OutsideSeen::Open => format!("took the connection after {} ms", record.elapsed_ms),
        OutsideSeen::Closed => format!(
            "refused the connection after {} ms ({})",
            record.elapsed_ms,
            by.replace('_', " ")
        ),
        OutsideSeen::NoAnswer => format!(
            "gave no answer within {} s, while the machine was there",
            record.elapsed_ms / 1000
        ),
        OutsideSeen::Methods => {
            let offered = record.offered.as_deref().unwrap_or_default().join(", ");
            let what = format!("from the checker: the SSH service offers {offered}");
            return match outcome.verdict {
                Verdict::Fail => format!("{what}; it takes something typed"),
                _ => what,
            };
        }
        OutsideSeen::LetIn => {
            return "from the checker: the SSH service let it in without any credentials"
                .to_string()
        }
        OutsideSeen::EveryPort => "was looked at, and nothing was written down".to_string(),
    };
    let what = format!(
        "from the checker: port {} {seen}",
        record.tcp.unwrap_or_default()
    );
    let expected = match probe.expect {
        Some(PortExpect::Open) => "open",
        _ => "closed",
    };
    match outcome.verdict {
        Verdict::Pass if record.seen == OutsideSeen::NoAnswer => {
            format!("{what}; accepted, because the step says `or_silent`")
        }
        Verdict::Pass => what,
        Verdict::Fail => format!("{what}; expected {expected}"),
        Verdict::Inconclusive => format!(
            "{what}; that is neither open nor refused, so `expect: {expected}` can be neither confirmed nor refuted{}",
            if expected == "closed" {
                " (a port that a packet filter drops needs `or_silent: true`)"
            } else {
                ""
            }
        ),
    }
}
