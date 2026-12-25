//! The control-ownership hook (contract K4, final paragraph).
//!
//! The dispatcher calls one hook for every request, before the handler. The
//! hook asks a replaceable [`OwnershipLookup`] for the owner of the request's
//! target workspace, so the supervisor can plug in real `ownership.json`
//! reads later and tests can use a stub.

use sysemble_api::{Actor, ErrorBody, ErrorCode, Owner};

use sysemble_api::MethodSpec;

/// Reads a workspace's current owner. Returning `None` means "not tracked
/// (yet)", which allows the request to proceed to the handler; the handler
/// then reports `SYSEMBLE_NOT_FOUND` if appropriate.
pub trait OwnershipLookup: Send + Sync + 'static {
    fn owner_of(&self, env: &str) -> Option<Owner>;
}

/// Used until the supervisor exists (M1-4): no workspace has an owner.
#[derive(Debug, Default)]
pub struct NoOwnership;

impl OwnershipLookup for NoOwnership {
    fn owner_of(&self, _env: &str) -> Option<Owner> {
        None
    }
}

/// Apply K4's control rules.
///
/// 1. Requests from `user` or `system` are never blocked.
/// 2. Methods that require the user (`env.takeover`, `env.handback`) are
///    blocked for agents with `SYSEMBLE_USER_IN_CONTROL`.
/// 3. Methods in revised K4's read-only set are never blocked.
/// 4. Otherwise, if the target workspace's owner is the user (or the agent
///    handed control to the user), agents get `SYSEMBLE_USER_IN_CONTROL`.
///
/// `target` is the workspace named by the request. Methods without a
/// workspace target pass `None` and are not blocked here.
pub fn check_control(
    spec: &MethodSpec,
    actor: Actor,
    target: Option<&str>,
    ownership: &dyn OwnershipLookup,
) -> Option<ErrorBody> {
    if matches!(actor, Actor::User | Actor::System) {
        return None;
    }

    let user_in_control = || {
        let next = match target {
            Some(env) => format!(
                "the user controls `{env}`. Do not retry or work around it; wait until the user hands control back."
            ),
            None => "the user controls this workspace. Do not retry or work around it.".to_string(),
        };
        ErrorBody::new(
            ErrorCode::SysembleUserInControl,
            match target {
                Some(env) => format!("workspace `{env}` is controlled by the user"),
                None => "the user is in control".to_string(),
            },
        )
        .with_next(next)
    };

    if spec.requires_user {
        return Some(user_only(spec.name));
    }

    if !spec.follows_control() {
        return None;
    }

    let target = target?;
    match ownership.owner_of(target) {
        Some(Owner::User) | Some(Owner::AgentToUser) => Some(user_in_control()),
        _ => None,
    }
}

/// The refusal of a method that only the user may call (K4; M4 contract Q3).
pub(crate) fn user_only(method: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::SysembleUserInControl,
        format!("`{method}` can only be called by the user"),
    )
    .with_next(
        "run this from the Sysemble app as the user; agents must not make the user's decisions",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use sysemble_api::find;

    #[derive(Default)]
    struct StubOwnership {
        owners: BTreeMap<String, Owner>,
    }

    impl OwnershipLookup for StubOwnership {
        fn owner_of(&self, env: &str) -> Option<Owner> {
            self.owners.get(env).copied()
        }
    }

    fn stub() -> StubOwnership {
        let mut stub = StubOwnership::default();
        stub.owners.insert("dev".to_string(), Owner::User);
        stub.owners.insert("mine".to_string(), Owner::Agent);
        stub.owners.insert("handed".to_string(), Owner::AgentToUser);
        stub
    }

    #[test]
    fn control_hook_allows_user_and_system() {
        let ownership = stub();
        let spec = find("env.exec").unwrap();
        assert!(check_control(spec, Actor::User, Some("dev"), &ownership).is_none());
        assert!(check_control(spec, Actor::System, Some("dev"), &ownership).is_none());
    }

    #[test]
    fn control_hook_blocks_agent_for_user_owned_workspace() {
        let ownership = stub();
        let spec = find("env.exec").unwrap();
        let error = check_control(spec, Actor::Agent, Some("dev"), &ownership).expect("blocked");
        assert_eq!(error.code, ErrorCode::SysembleUserInControl);
        assert!(!error.retryable);
        assert!(error
            .next
            .unwrap_or_default()
            .contains("hands control back"));
        assert!(check_control(spec, Actor::Agent, Some("handed"), &ownership).is_some());
        assert!(check_control(spec, Actor::Agent, Some("mine"), &ownership).is_none());
        assert!(check_control(spec, Actor::Agent, None, &ownership).is_none());
    }

    #[test]
    fn the_workspaces_own_screen_follows_who_controls_though_it_only_reads() {
        let frame = find("env.frame").unwrap();
        assert!(frame.read_only && frame.follows_control());
        let ownership = stub();
        // `dev` is the user's in the stub: the agent is refused, the user
        // and the system are not; a workspace the agent controls is shown.
        let refused = check_control(frame, Actor::Agent, Some("dev"), &ownership).unwrap();
        assert_eq!(refused.code, ErrorCode::SysembleUserInControl);
        assert!(check_control(frame, Actor::User, Some("dev"), &ownership).is_none());
        assert!(check_control(frame, Actor::System, Some("dev"), &ownership).is_none());
        assert!(check_control(frame, Actor::Agent, Some("other"), &ownership).is_none());
        // The target's screen stays readable to the agent, as before.
        let target = find("target.frame").unwrap();
        assert!(check_control(target, Actor::Agent, Some("dev"), &ownership).is_none());
    }

    #[test]
    fn control_hook_exempts_read_only_methods() {
        let ownership = stub();
        for spec in sysemble_api::METHODS {
            let blocked = check_control(spec, Actor::Agent, Some("dev"), &ownership).is_some();
            assert_eq!(
                blocked,
                spec.follows_control() || spec.requires_user,
                "{}: control must follow the read-only flag (and the one read that follows who controls); what is the user's own is refused whoever controls",
                spec.name
            );
        }
    }

    #[test]
    fn control_hook_requires_user_for_takeover() {
        let ownership = stub();
        let spec = find("env.takeover").unwrap();
        assert!(check_control(spec, Actor::Agent, Some("mine"), &ownership).is_some());
        assert!(check_control(spec, Actor::User, Some("dev"), &ownership).is_none());
    }
}
