//! Where `assert: {probe: …}` is refused (MP2b contract, revision 1; design
//! 0035 §4): everywhere there is no checker machine to look from. A
//! self-test has none, and neither has a verdict on an emulated target.
//! What to do instead is said each time. The look at every port is the
//! runtime's own, at a peer target's network card, and a self-test may have
//! it (design 0038 §7).

use std::collections::BTreeMap;

use sysemble_api::{ApiError, CheckDefinition, TargetDefinition};

use super::peers::PeerGate;
use crate::i18n::tr;
use crate::target::outside::probe_of;

const NO_CHECKER_IN_A_SELF_TEST: &str =
    "`assert probe` 由封闭判定的检验机从外面看被测机，自测没有检验机，做不了这一步";
const JUDGE_INSTEAD: &str = "用 `sysemble verify` 对这份检验做封闭判定（被测机要是 `backend: peer`）；自测里改用 `assert exec` 问被测机自己，例如 `ss -Hltn` 或 `sshd -T`，那是它自己的说法";
const NO_CHECKER_FOR_EMULATED: &str =
    "`assert probe` 只有平级被测机（`backend: peer`）的封闭判定做得了：模拟的被测机没有另一台检验机从外面看它";
const NO_CARD_FOR_EMULATED: &str =
    "`tcp_only` 由运行时在被测机网卡的另一头看，只有平级被测机（`backend: peer`）有那块网卡";
const PORT_INSTEAD: &str = "把被测机改成 `backend: peer`；或者用 `check/v2` 的具名网络和 `assert: {port: …}` 从网络上连它的端口；或者用 `assert exec` 问被测机自己";

/// The refusal of `check` when it has a probe and nothing to make it from.
pub(super) fn no_checker_for_a_probe(
    gate: PeerGate,
    check: &CheckDefinition,
    targets: &BTreeMap<String, TargetDefinition>,
) -> Option<ApiError> {
    let peer = targets.values().any(TargetDefinition::is_peer);
    let (position, probe) = check
        .steps
        .iter()
        .enumerate()
        .filter_map(|(position, step)| Some((position, probe_of(step)?)))
        .find(|(_, probe)| !peer || probe.needs_a_checker())?;
    let (backend, message, next) = match (gate, peer) {
        (_, false) if !probe.needs_a_checker() => ("emulated", NO_CARD_FOR_EMULATED, PORT_INSTEAD),
        (_, false) => ("emulated", NO_CHECKER_FOR_EMULATED, PORT_INSTEAD),
        (PeerGate::CheckRun, true) => ("peer", NO_CHECKER_IN_A_SELF_TEST, JUDGE_INSTEAD),
        (PeerGate::VerifyRun, true) => return None,
    };
    Some(
        ApiError::invalid(tr(message))
            .with_next(tr(next))
            .with_details(serde_json::json!({
                "backend": backend,
                "method": gate.method(),
                "available": "never",
                "package": null,
                "step": position + 1,
            })),
    )
}
