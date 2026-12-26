//! The user's decisions and what the window shows for them (M4 contract
//! Q3, Q4, Q5; design 0020 §1, §2).
//!
//! Reading goes through the in-process entry as the user, like the rest of
//! the dashboard. Every decision goes through one function here, and the
//! four kinds the contract names (approving a waiver or a release,
//! loosening the rules, adding a credential) ask the device owner first:
//! when the owner check does not pass, nothing is sent to the runtime.

use serde::Serialize;
use serde_json::{json, Value};
use sysemble_api::{ApprovalInfo, ApprovalListResult, ReviewInfo, ReviewListResult};

use super::dashboard::{InProcessCaller, UiError};

/// What the system's device-owner check answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerAnswer {
    Passed,
    Failed,
    Cancelled,
    /// The check cannot be made on this machine.
    Unavailable,
}

/// What the device owner is asked to confirm, in the words the system's
/// dialog shows after the app's name.
pub mod asked {
    pub const WAIVER: &str = "approve a waiver of a baseline deviation";
    pub const RELEASE: &str = "approve signing a release";
    pub const EVIDENCE: &str = "sign an evidence bundle with your key";
    pub const REQUEST: &str = "approve a request";
    pub const GATE_OFF: &str = "turn an approval gate off";
    pub const LONGER: &str = "give requests longer to wait for approval";
    pub const CREDENTIAL: &str = "keep a credential for agents to use";
}

/// The system's device-owner check (Touch ID or the login password, asked
/// by the system itself). One question, one answer.
pub trait OwnerCheck: Send + Sync {
    fn check(&self, reason: &str) -> OwnerAnswer;
}

/// What a failed LocalAuthentication evaluation's `LAError` code means for a
/// decision. Only success passes; this sorts the rest into what the window
/// says (design 0020 §2).
pub fn answer_for_la_code(code: isize) -> OwnerAnswer {
    match code {
        // userCancel, systemCancel, appCancel
        -2 | -4 | -9 => OwnerAnswer::Cancelled,
        // passcodeNotSet, biometryNotAvailable, biometryNotEnrolled,
        // notInteractive
        -5 | -6 | -7 | -1004 => OwnerAnswer::Unavailable,
        // authenticationFailed, userFallback, biometryLockout, invalidContext
        // and any code this build does not know
        _ => OwnerAnswer::Failed,
    }
}

/// Where the system check is not there (another host, the tests), no
/// decision that needs it can be made: safer than letting it through.
pub struct NoOwnerCheck;

impl OwnerCheck for NoOwnerCheck {
    fn check(&self, _reason: &str) -> OwnerAnswer {
        OwnerAnswer::Unavailable
    }
}

/// What the Pending view shows (design 0020 §2): requests that hold an
/// agent first, then requests to confirm a node. Each part says when it
/// could not be read instead of hiding the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PendingView {
    pub approvals: Vec<ApprovalInfo>,
    pub reviews: Vec<ReviewInfo>,
    /// `true` while the approval rules were found changed outside the app
    /// (M4 contract Q4 item 3): Pending says so until the user saves them
    /// again. Not counted on the menu bar: it is not a request.
    pub rules_changed_outside: bool,
    pub errors: Vec<UiError>,
}

impl PendingView {
    /// What the menu bar icon counts.
    pub fn count(&self) -> usize {
        self.approvals.len() + self.reviews.len()
    }
}

pub fn build_pending(caller: &dyn InProcessCaller) -> PendingView {
    let mut errors = Vec::new();
    let approvals = match caller.call_in_process("approval.list", json!({"state": "waiting"})) {
        Ok(value) => serde_json::from_value::<ApprovalListResult>(value)
            .map(|list| {
                // Oldest first: the one that has waited longest, and expires
                // first, is on top.
                let mut approvals = list.approvals;
                approvals.sort_by(|a, b| a.requested_at.cmp(&b.requested_at));
                approvals
            })
            .unwrap_or_else(|error| {
                errors.push(UiError::internal("approval.list", error.to_string()));
                Vec::new()
            }),
        Err(error) => {
            errors.push(UiError::from_api("approval.list", error));
            Vec::new()
        }
    };
    let reviews = match caller.call_in_process("review.list", json!({"state": "waiting"})) {
        Ok(value) => serde_json::from_value::<ReviewListResult>(value)
            .map(|list| {
                let mut reviews = list.reviews;
                reviews.sort_by(|a, b| a.requested_at.cmp(&b.requested_at));
                reviews
            })
            .unwrap_or_else(|error| {
                errors.push(UiError::internal("review.list", error.to_string()));
                Vec::new()
            }),
        Err(error) => {
            errors.push(UiError::from_api("review.list", error));
            Vec::new()
        }
    };
    let rules_changed_outside = match caller.call_in_process("gate.get", json!({})) {
        Ok(value) => value["source"] == "changed_outside",
        Err(error) => {
            errors.push(UiError::from_api("gate.get", error));
            false
        }
    };
    PendingView {
        approvals,
        reviews,
        rules_changed_outside,
        errors,
    }
}

/// Whether a page may read through this method: only a read-only one, so
/// that a page can never make a decision or a change through the reading
/// path.
pub fn readable(method: &str) -> bool {
    sysemble_api::find(method).is_some_and(|spec| spec.read_only && !spec.requires_user)
}

/// How a decision ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "outcome")]
pub enum Decided {
    /// Sent, and the runtime answered.
    Done { answer: Value },
    /// The runtime refused it.
    Refused { error: UiError },
    /// The device owner was asked and it did not pass: nothing was sent.
    NotSent { owner: OwnerAnswer },
}

fn send(caller: &dyn InProcessCaller, method: &str, params: Value) -> Decided {
    match caller.call_in_process(method, params) {
        Ok(answer) => Decided::Done { answer },
        Err(error) => Decided::Refused {
            error: UiError::from_api(method, error),
        },
    }
}

/// Ask the owner when `needed`; `Some` is the decision not to send.
fn owner_first(owner: &dyn OwnerCheck, needed: bool, reason: &str) -> Option<Decided> {
    if !needed {
        return None;
    }
    match owner.check(reason) {
        OwnerAnswer::Passed => None,
        other => Some(Decided::NotSent { owner: other }),
    }
}

fn gate_of(caller: &dyn InProcessCaller, job: &str) -> Option<String> {
    let listed = caller
        .call_in_process("approval.list", json!({"state": "waiting", "limit": 500}))
        .ok()?;
    let list: ApprovalListResult = serde_json::from_value(listed).ok()?;
    list.approvals
        .into_iter()
        .find(|approval| approval.job == job)
        .map(|approval| approval.gate.as_str().to_string())
}

/// `approval.decide` (Q4). Approving a waiver or a release asks the device
/// owner first (Q3 item 3); denying never does.
pub fn decide_approval(
    caller: &dyn InProcessCaller,
    owner: &dyn OwnerCheck,
    job: &str,
    approve: bool,
    note: Option<String>,
) -> Decided {
    let gate = gate_of(caller, job);
    let needed = approve
        && matches!(
            gate.as_deref(),
            Some("waiver") | Some("release") | Some("evidence_sign")
        );
    let reason = match gate.as_deref() {
        Some("waiver") => asked::WAIVER,
        Some("release") => asked::RELEASE,
        Some("evidence_sign") => asked::EVIDENCE,
        _ => asked::REQUEST,
    };
    if let Some(stopped) = owner_first(owner, needed, reason) {
        return stopped;
    }
    let mut params = json!({
        "job": job,
        "decision": if approve { "approve" } else { "deny" },
    });
    if let Some(note) = note.filter(|note| !note.trim().is_empty()) {
        params["note"] = json!(note);
    }
    if needed {
        params["auth"] = json!("device_owner");
    }
    send(caller, "approval.decide", params)
}

/// `review.decide` (Q5): never asks the device owner.
pub fn decide_review(
    caller: &dyn InProcessCaller,
    review: &str,
    confirm: bool,
    note: Option<String>,
) -> Decided {
    let mut params = json!({
        "review": review,
        "decision": if confirm { "confirm" } else { "reject" },
    });
    if let Some(note) = note.filter(|note| !note.trim().is_empty()) {
        params["note"] = json!(note);
    }
    send(caller, "review.decide", params)
}

/// `gate.set` (Q4 item 2): turning a gate off, or giving requests longer to
/// wait for approval, is loosening the rules and asks the device owner
/// first, as the runtime counts it. `gates` is `{rm, network, credential,
/// forward}`.
pub fn set_gates(
    caller: &dyn InProcessCaller,
    owner: &dyn OwnerCheck,
    gates: Value,
    approval_timeout_s: u64,
) -> Decided {
    let now = match caller.call_in_process("gate.get", json!({})) {
        Ok(now) => now,
        Err(error) => {
            return Decided::Refused {
                error: UiError::from_api("gate.get", error),
            }
        }
    };
    let longer = now["approval_timeout_s"]
        .as_u64()
        .is_none_or(|current| approval_timeout_s > current);
    let gate_off = ["rm", "network", "credential", "forward"]
        .iter()
        .any(|gate| {
            now["gates"][gate].as_bool() == Some(true) && gates[gate].as_bool() == Some(false)
        });
    let loosened = longer || gate_off;
    // The system shows this to the device owner; it names what is loosened.
    let reason = if gate_off {
        asked::GATE_OFF
    } else {
        asked::LONGER
    };
    if let Some(stopped) = owner_first(owner, loosened, reason) {
        return stopped;
    }
    let mut params = json!({"gates": gates, "approval_timeout_s": approval_timeout_s});
    if loosened {
        params["auth"] = json!("device_owner");
    }
    send(caller, "gate.set", params)
}

/// What the settings form hands over to register a credential. Its
/// `Debug` leaves the value out.
#[derive(Clone, serde::Deserialize)]
pub struct CredentialDraft {
    pub name: String,
    pub kind: String,
    pub hosts: Vec<String>,
    pub value: String,
}

impl std::fmt::Debug for CredentialDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialDraft")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("hosts", &self.hosts)
            .field("value", &"…")
            .finish()
    }
}

/// `credential.add` (Q7 item 1): always asks the device owner first (Q3
/// item 3); the value goes from the form into this one call.
pub fn add_credential(
    caller: &dyn InProcessCaller,
    owner: &dyn OwnerCheck,
    draft: CredentialDraft,
) -> Decided {
    if let Some(stopped) = owner_first(owner, true, asked::CREDENTIAL) {
        return stopped;
    }
    send(
        caller,
        "credential.add",
        json!({
            "name": draft.name,
            "kind": draft.kind,
            "hosts": draft.hosts,
            "value": draft.value,
            "auth": "device_owner",
        }),
    )
}

/// `credential.rm`: the user's own, without the device owner (Q3 item 3
/// names registering only).
pub fn remove_credential(caller: &dyn InProcessCaller, name: &str) -> Decided {
    send(caller, "credential.rm", json!({"name": name}))
}

/// `evidence.sign` (design 0032 §6) by the user: the request goes the way
/// every request to sign goes, held for approval, and is approved here once
/// the device owner has been verified. When that does not pass, the request
/// is closed again rather than left waiting. `Done` carries the job whose
/// result is the signature.
pub fn sign_evidence(
    caller: &dyn InProcessCaller,
    owner: &dyn OwnerCheck,
    dir: &str,
    key: &str,
    identity: Option<&str>,
) -> Decided {
    let mut params = json!({"dir": dir, "key": key});
    if let Some(identity) = identity.filter(|identity| !identity.trim().is_empty()) {
        params["identity"] = json!(identity);
    }
    let error = match caller.call_in_process("evidence.sign", params) {
        Ok(answer) => return Decided::Done { answer },
        Err(error) => error,
    };
    let job = error
        .details
        .as_ref()
        .filter(|_| error.code == sysemble_api::ErrorCode::SysembleApprovalRequired)
        .and_then(|details| details["job"].as_str())
        .map(str::to_string);
    let Some(job) = job else {
        return Decided::Refused {
            error: UiError::from_api("evidence.sign", error),
        };
    };
    let decided = decide_approval(caller, owner, &job, true, None);
    if matches!(decided, Decided::NotSent { .. }) {
        let note = "the device owner was not verified".to_string();
        decide_approval(caller, owner, &job, false, Some(note));
    }
    decided
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use sysemble_api::ApiError;

    #[test]
    fn the_evidence_chain_is_read_but_not_changed_through_the_reading_path() {
        for method in ["state.list", "claim.list", "check.show", "evidence.get"] {
            assert!(readable(method), "{method}");
        }
        for method in [
            "state.rm",
            "check.confirm",
            "evidence.export",
            "evidence.sign",
            "image.import",
            "verify.replay",
        ] {
            assert!(!readable(method), "{method}");
        }
    }

    struct Recorder {
        calls: Mutex<Vec<(String, Value)>>,
        gate: &'static str,
        gates_now: Value,
    }

    impl Recorder {
        fn new(gate: &'static str) -> Self {
            Recorder {
                calls: Mutex::new(Vec::new()),
                gate,
                gates_now: json!({"gates": {"rm": true, "network": false, "credential": true}, "approval_timeout_s": 86400}),
            }
        }

        fn sent(&self, method: &str) -> Vec<Value> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|(name, _)| name == method)
                .map(|(_, params)| params.clone())
                .collect()
        }
    }

    impl InProcessCaller for Recorder {
        fn call_in_process(&self, method: &str, params: Value) -> Result<Value, ApiError> {
            self.calls
                .lock()
                .unwrap()
                .push((method.to_string(), params.clone()));
            Ok(match method {
                "approval.list" => json!({"approvals": [{
                    "job": "jwaiting0001", "gate": self.gate, "method": "x", "env": "dev",
                    "summary": "s", "requested_at": "2026-12-07T10:00:00.000Z",
                    "expires_at": "2026-12-08T10:00:00.000Z", "state": "waiting",
                    "decided_at": null, "note": null, "auth": null
                }]}),
                "review.list" => json!({"reviews": []}),
                "gate.get" => self.gates_now.clone(),
                _ => json!({"ok": true}),
            })
        }
    }

    struct Answer(OwnerAnswer, Mutex<usize>, Mutex<Vec<String>>);

    impl OwnerCheck for Answer {
        fn check(&self, reason: &str) -> OwnerAnswer {
            *self.1.lock().unwrap() += 1;
            self.2.lock().unwrap().push(reason.to_string());
            self.0
        }
    }

    fn answer(owner: OwnerAnswer) -> Answer {
        Answer(owner, Mutex::new(0), Mutex::new(Vec::new()))
    }

    #[test]
    fn approving_a_waiver_asks_the_owner_and_nothing_is_sent_unless_it_passes() {
        for owner in [
            OwnerAnswer::Failed,
            OwnerAnswer::Cancelled,
            OwnerAnswer::Unavailable,
        ] {
            let caller = Recorder::new("waiver");
            let check = answer(owner);
            let decided = decide_approval(&caller, &check, "jwaiting0001", true, None);
            assert_eq!(decided, Decided::NotSent { owner });
            assert!(caller.sent("approval.decide").is_empty(), "{owner:?}");
            assert_eq!(*check.1.lock().unwrap(), 1);
        }
        let caller = Recorder::new("waiver");
        let decided = decide_approval(
            &caller,
            &answer(OwnerAnswer::Passed),
            "jwaiting0001",
            true,
            Some("fine".into()),
        );
        assert!(matches!(decided, Decided::Done { .. }));
        assert_eq!(
            caller.sent("approval.decide"),
            [
                json!({"job": "jwaiting0001", "decision": "approve", "note": "fine", "auth": "device_owner"})
            ]
        );
    }

    #[test]
    fn other_approvals_and_every_denial_go_without_the_owner() {
        let caller = Recorder::new("network");
        let check = answer(OwnerAnswer::Failed);
        decide_approval(&caller, &check, "jwaiting0001", true, Some("  ".into()));
        assert_eq!(
            caller.sent("approval.decide"),
            [json!({"job": "jwaiting0001", "decision": "approve"})]
        );
        let caller = Recorder::new("waiver");
        decide_approval(&caller, &check, "jwaiting0001", false, Some("no".into()));
        assert_eq!(
            caller.sent("approval.decide"),
            [json!({"job": "jwaiting0001", "decision": "deny", "note": "no"})]
        );
        assert_eq!(*check.1.lock().unwrap(), 0);
        let caller = Recorder::new("rm");
        decide_review(&caller, "r1", false, Some("blank screen".into()));
        assert_eq!(
            caller.sent("review.decide"),
            [json!({"review": "r1", "decision": "reject", "note": "blank screen"})]
        );
    }

    fn draft() -> CredentialDraft {
        CredentialDraft {
            name: "gh".into(),
            kind: "token".into(),
            hosts: vec!["github.com".into()],
            value: "ghp_TESTONLY0123456789".into(),
        }
    }

    #[test]
    fn registering_a_credential_always_asks_the_owner_first() {
        for owner in [
            OwnerAnswer::Failed,
            OwnerAnswer::Cancelled,
            OwnerAnswer::Unavailable,
        ] {
            let caller = Recorder::new("rm");
            let check = answer(owner);
            assert_eq!(
                add_credential(&caller, &check, draft()),
                Decided::NotSent { owner }
            );
            assert!(caller.calls.lock().unwrap().is_empty(), "{owner:?}");
        }
        let caller = Recorder::new("rm");
        let check = answer(OwnerAnswer::Passed);
        assert!(matches!(
            add_credential(&caller, &check, draft()),
            Decided::Done { .. }
        ));
        assert_eq!(
            caller.sent("credential.add"),
            [
                json!({"name": "gh", "kind": "token", "hosts": ["github.com"], "value": "ghp_TESTONLY0123456789", "auth": "device_owner"})
            ]
        );
        assert_eq!(
            *check.2.lock().unwrap(),
            ["keep a credential for agents to use"]
        );
        // The form's value never shows in a debug line.
        assert!(!format!("{:?}", draft()).contains("ghp_"));

        // Removing does not ask.
        let caller = Recorder::new("rm");
        assert!(matches!(
            remove_credential(&caller, "gh"),
            Decided::Done { .. }
        ));
        assert_eq!(caller.sent("credential.rm"), [json!({"name": "gh"})]);
    }

    #[test]
    fn letting_forwards_open_unasked_asks_the_owner_like_any_other_gate() {
        let gates = |forward: bool| json!({"rm": true, "network": false, "credential": true, "forward": forward});
        let caller = |forward: bool| Recorder {
            gates_now: json!({"gates": gates(forward), "approval_timeout_s": 86400}),
            ..Recorder::new("forward")
        };
        let cancelled = answer(OwnerAnswer::Cancelled);
        let on = caller(true);
        assert_eq!(
            set_gates(&on, &cancelled, gates(false), 86400),
            Decided::NotSent {
                owner: OwnerAnswer::Cancelled
            }
        );
        assert!(on.sent("gate.set").is_empty());

        let passed = answer(OwnerAnswer::Passed);
        set_gates(&on, &passed, gates(false), 86400);
        let sent = on.sent("gate.set");
        assert_eq!(sent[0]["gates"]["forward"], false);
        assert_eq!(sent[0]["auth"], "device_owner");

        // Turning it on again asks nobody.
        let off = caller(false);
        set_gates(&off, &passed, gates(true), 86400);
        assert!(off.sent("gate.set")[0].get("auth").is_none());
        assert_eq!(*passed.1.lock().unwrap(), 1);
    }

    #[test]
    fn turning_a_gate_off_asks_the_owner_and_turning_one_on_does_not() {
        let check = answer(OwnerAnswer::Cancelled);
        let caller = Recorder::new("rm");
        let decided = set_gates(
            &caller,
            &check,
            json!({"rm": false, "network": false, "credential": true}),
            86400,
        );
        assert_eq!(
            decided,
            Decided::NotSent {
                owner: OwnerAnswer::Cancelled
            }
        );
        assert!(caller.sent("gate.set").is_empty());
        let caller = Recorder::new("rm");
        set_gates(
            &caller,
            &check,
            json!({"rm": true, "network": true, "credential": true}),
            3600,
        );
        assert_eq!(
            caller.sent("gate.set"),
            [
                json!({"gates": {"rm": true, "network": true, "credential": true}, "approval_timeout_s": 3600})
            ]
        );
        assert_eq!(*check.1.lock().unwrap(), 1);
        // A longer wait for approval is loosening too; a shorter one is not.
        let longer = answer(OwnerAnswer::Failed);
        let caller = Recorder::new("rm");
        let same = json!({"rm": true, "network": false, "credential": true});
        assert_eq!(
            set_gates(&caller, &longer, same.clone(), 604800),
            Decided::NotSent {
                owner: OwnerAnswer::Failed
            }
        );
        assert!(caller.sent("gate.set").is_empty());
        let passed = answer(OwnerAnswer::Passed);
        let caller = Recorder::new("rm");
        set_gates(&caller, &passed, same.clone(), 604800);
        assert_eq!(caller.sent("gate.set")[0]["auth"], "device_owner");
        let caller = Recorder::new("rm");
        set_gates(&caller, &longer, same, 3600);
        assert_eq!(caller.sent("gate.set").len(), 1);
        assert!(caller.sent("gate.set")[0].get("auth").is_none());
        // What the owner is asked names what is loosened.
        assert_eq!(
            *longer.2.lock().unwrap(),
            ["give requests longer to wait for approval"]
        );
        assert_eq!(*check.2.lock().unwrap(), ["turn an approval gate off"]);
    }

    #[test]
    fn only_success_passes_and_the_rest_is_sorted() {
        for code in [-2, -4, -9] {
            assert_eq!(answer_for_la_code(code), OwnerAnswer::Cancelled, "{code}");
        }
        for code in [-5, -6, -7, -1004] {
            assert_eq!(answer_for_la_code(code), OwnerAnswer::Unavailable, "{code}");
        }
        for code in [-1, -3, -8, -10, 0, 1, -9999] {
            assert_eq!(answer_for_la_code(code), OwnerAnswer::Failed, "{code}");
        }
    }

    #[test]
    fn a_page_reads_only_through_read_only_methods() {
        for method in [
            "review.pack",
            "gate.get",
            "evidence.get",
            "job.logs",
            "history.verify",
        ] {
            assert!(readable(method), "{method}");
        }
        for method in [
            "approval.decide",
            "review.decide",
            "gate.set",
            "env.rm",
            "review.diff",
            "baseline.waive",
            "no.such",
        ] {
            assert!(!readable(method), "{method}");
        }
        for spec in sysemble_api::METHODS {
            if readable(spec.name) {
                assert!(spec.read_only && !spec.requires_user, "{}", spec.name);
            }
        }
    }

    #[test]
    fn the_pending_view_puts_the_oldest_first_and_counts_both_kinds() {
        let caller = Recorder::new("network");
        let view = build_pending(&caller);
        assert_eq!(view.approvals.len(), 1);
        assert_eq!(view.count(), 1);
        assert!(view.errors.is_empty());
        assert!(!view.rules_changed_outside);
    }

    #[test]
    fn rules_changed_outside_the_app_are_in_pending_but_not_counted() {
        let mut caller = Recorder::new("network");
        caller.gates_now = json!({"gates": {"rm": true, "network": true, "credential": true}, "approval_timeout_s": 86400, "source": "changed_outside"});
        let view = build_pending(&caller);
        assert!(view.rules_changed_outside);
        assert_eq!(view.count(), 1, "a note, not a request");
        caller.gates_now["source"] = json!("ok");
        assert!(!build_pending(&caller).rules_changed_outside);
    }

    #[test]
    fn signing_evidence_asks_the_owner_and_closes_the_request_when_it_does_not_pass() {
        struct Signing(Recorder);
        impl InProcessCaller for Signing {
            fn call_in_process(&self, method: &str, params: Value) -> Result<Value, ApiError> {
                let answer = self.0.call_in_process(method, params);
                if method != "evidence.sign" {
                    return answer;
                }
                Err(
                    ApiError::new(sysemble_api::ErrorCode::SysembleApprovalRequired, "waits")
                        .with_details(json!({"job": "jwaiting0001", "gate": "evidence_sign"})),
                )
            }
        }
        let caller = Signing(Recorder::new("evidence_sign"));
        let check = answer(OwnerAnswer::Passed);
        let decided = sign_evidence(&caller, &check, "/tmp/e1", "/tmp/k.pub", Some(" "));
        assert!(matches!(decided, Decided::Done { .. }));
        assert_eq!(
            caller.0.sent("evidence.sign"),
            [json!({"dir": "/tmp/e1", "key": "/tmp/k.pub"})]
        );
        assert_eq!(
            caller.0.sent("approval.decide"),
            [json!({"job": "jwaiting0001", "decision": "approve", "auth": "device_owner"})]
        );
        assert_eq!(*check.1.lock().unwrap(), 1);

        let caller = Signing(Recorder::new("evidence_sign"));
        let check = answer(OwnerAnswer::Cancelled);
        let decided = sign_evidence(&caller, &check, "/tmp/e1", "/tmp/k.pub", None);
        assert_eq!(
            decided,
            Decided::NotSent {
                owner: OwnerAnswer::Cancelled
            }
        );
        let sent = caller.0.sent("approval.decide");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["decision"], "deny");
    }
}
