//! What a machine of the target kind may be given beyond the devices every
//! one of them has (design 0029 §7): a second network card that reaches out,
//! and sound output. Off unless said, and said in one place.
//!
//! [`helper_args`] turns it into the helper's arguments. Whatever starts a
//! helper in its target mode goes through it: the peer targets here, and a
//! machine a person installs from a disc, which wants the same choice.

use sha2::{Digest, Sha256};

use crate::approval::{DecidedBy, HeldDecision};

/// A person's yes to one start of one machine with a card that reaches out.
///
/// There is no other way to give a machine that card: it takes one of these,
/// and only the two functions below make them. A definition that asks for
/// the card is a question, never the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundGrant(());

impl OutboundGrant {
    /// The person asked for it in the app: asking is approving. The caller
    /// has seen that the request did not come through the socket and that
    /// its actor is the user.
    pub(crate) fn asked_by_the_user() -> Self {
        Self(())
    }

    /// The person approved the request that was held; `None` for any other
    /// ending of it.
    pub(crate) fn approved(decision: &HeldDecision) -> Option<Self> {
        (decision.by == DecidedBy::User && decision.decision == "approve").then_some(Self(()))
    }
}

/// The card that reaches out through the host's shared network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundCard {
    _grant: OutboundGrant,
    mac: String,
}

impl OutboundCard {
    /// `identity` names the machine for as long as it exists: its address
    /// stays the same from one start to the next, so the host's address
    /// server gives it one lease and not one for every start.
    pub fn new(grant: OutboundGrant, identity: &str) -> Self {
        let digest = Sha256::digest(format!("outbound/{identity}").as_bytes());
        Self {
            _grant: grant,
            mac: format!(
                "02:34:{:02x}:{:02x}:{:02x}:{:02x}",
                digest[0], digest[1], digest[2], digest[3]
            ),
        }
    }

    pub fn mac(&self) -> &str {
        &self.mac
    }
}

/// The devices of one start. The default is none of them, which is what a
/// verdict's machine and a self-test's always get.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MachineDevices {
    pub outbound: Option<OutboundCard>,
    /// Sound output; never a microphone.
    pub sound: bool,
}

/// The helper's arguments for its network cards and its sound.
/// `forwarding`: the descriptor and the address of the card whose other end
/// is the runtime's forwarding loop, when there is one. The two cards do not
/// depend on each other.
pub fn helper_args(forwarding: Option<(i32, &str)>, devices: &MachineDevices) -> Vec<String> {
    let mut args = Vec::new();
    if let Some((descriptor, mac)) = forwarding {
        args.extend([
            "--net-fd".to_string(),
            descriptor.to_string(),
            "--mac".to_string(),
            mac.to_string(),
        ]);
    }
    if let Some(card) = &devices.outbound {
        args.extend(["--outbound-mac".to_string(), card.mac.clone()]);
    }
    if devices.sound {
        args.push("--sound".to_string());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_added_unless_it_is_asked_for() {
        assert!(helper_args(None, &MachineDevices::default()).is_empty());
        assert_eq!(
            helper_args(Some((3, "02:33:00:00:00:02")), &MachineDevices::default()),
            ["--net-fd", "3", "--mac", "02:33:00:00:00:02"]
        );
    }

    #[test]
    fn the_two_cards_and_sound_are_told_apart() {
        let card = OutboundCard::new(OutboundGrant::asked_by_the_user(), "i-1");
        let mac = card.mac().to_string();
        let devices = MachineDevices {
            outbound: Some(card),
            sound: true,
        };
        assert_eq!(
            helper_args(Some((3, "02:33:00:00:00:02")), &devices),
            [
                "--net-fd",
                "3",
                "--mac",
                "02:33:00:00:00:02",
                "--outbound-mac",
                &mac,
                "--sound"
            ]
        );
        // Without the forwarding loop: an installation machine.
        assert_eq!(
            helper_args(None, &devices),
            ["--outbound-mac", &mac, "--sound"]
        );
    }

    #[test]
    fn the_card_keeps_its_address_and_no_two_machines_share_one() {
        let of = |identity| {
            OutboundCard::new(OutboundGrant::asked_by_the_user(), identity)
                .mac()
                .to_string()
        };
        assert_eq!(of("i-1"), of("i-1"));
        assert_ne!(of("i-1"), of("i-2"));
        assert!(sysemble_api::is_unicast_mac(&of("i-1")));
        assert_ne!(of("i-1"), super::super::net::GUEST_MAC);
    }

    #[test]
    fn only_an_approval_by_the_user_is_one() {
        use sysemble_api::Decision;
        let yes = HeldDecision::by_user(Decision::Approve, None, None);
        assert!(OutboundGrant::approved(&yes).is_some());
        for no in [
            HeldDecision::by_user(Decision::Deny, None, None),
            HeldDecision::expired(),
            HeldDecision::withdrawn(DecidedBy::Agent),
            HeldDecision::withdrawn(DecidedBy::WorkspaceRemoved),
        ] {
            assert!(OutboundGrant::approved(&no).is_none(), "{no:?}");
        }
    }
}
