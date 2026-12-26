//! The device-owner check through polkit (design 0037 §6.4).
//!
//! The system's own service asks: it shows the dialog of the desktop, takes
//! the password of the user the app runs as, and answers yes or no. Neither
//! the app nor the runtime ever sees the password. What the dialog says is
//! fixed in a file of the package (`linux/tech.sysemble.desktop.policy`),
//! because a program that is not the administrator's cannot add words of its
//! own to a question; so each thing there is to confirm has its own action.
//!
//! polkit is a service for permissions, and an administrator may write a
//! rule by which this user needs no password. That is an answer, and not a
//! person who confirmed something. So polkit is first asked whether it would
//! have to ask; when it would not, there is no such check on this machine.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use gtk::gio::{self, prelude::*};
use gtk::glib::{self, Variant};

use super::decisions::{asked, OwnerAnswer, OwnerCheck};

const SERVICE: &str = "org.freedesktop.PolicyKit1";
const OBJECT: &str = "/org/freedesktop/PolicyKit1/Authority";
const INTERFACE: &str = "org.freedesktop.PolicyKit1.Authority";
/// Where the system's bus is, by its specification. The environment can name
/// another one, and then whoever started the app would be the one to answer.
const BUS: [&str; 2] = [
    "/run/dbus/system_bus_socket",
    "/var/run/dbus/system_bus_socket",
];
/// Nobody answering for this long counts as cancelled, as on a Mac.
const WAIT: Duration = Duration::from_secs(300);
/// For what no person has to answer.
const PATIENCE: Duration = Duration::from_secs(10);
/// `AllowUserInteraction`: ask, where the answer needs it.
const MAY_ASK: u32 = 1;
const CANCEL_BY: &str = "sysemble-owner-check";

/// The action of the package's policy file for what is asked.
fn action(reason: &str) -> &'static str {
    match reason {
        asked::WAIVER => "tech.sysemble.desktop.waiver",
        asked::RELEASE => "tech.sysemble.desktop.release",
        asked::EVIDENCE => "tech.sysemble.desktop.evidence",
        asked::GATE_OFF => "tech.sysemble.desktop.gate-off",
        asked::LONGER => "tech.sysemble.desktop.longer",
        _ => "tech.sysemble.desktop.request",
    }
}

/// polkit's `AuthorizationResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Said {
    authorized: bool,
    /// It could be yes, after asking.
    challenge: bool,
    details: HashMap<String, String>,
}

impl Said {
    fn read(answer: &Variant) -> Option<Self> {
        let (authorized, challenge, details) = answer.try_child_value(0)?.get()?;
        Some(Said {
            authorized,
            challenge,
            details,
        })
    }

    /// Of the question that nobody is to be asked: whether to go on and ask.
    fn would_ask(&self) -> bool {
        !self.authorized && self.challenge
    }

    /// Of the question that somebody may be asked.
    fn answer(&self) -> OwnerAnswer {
        if self.authorized {
            OwnerAnswer::Passed
        } else if self.details.contains_key("polkit.dismissed") {
            OwnerAnswer::Cancelled
        } else if self.challenge {
            // It would still have to ask: the desktop has nobody to do it.
            OwnerAnswer::Unavailable
        } else {
            OwnerAnswer::Failed
        }
    }
}

pub struct SystemOwnerCheck;

impl SystemOwnerCheck {
    fn ask(action: &str) -> Result<OwnerAnswer, glib::Error> {
        let Some(socket) = BUS.iter().find(|socket| Path::new(socket).exists()) else {
            return Ok(OwnerAnswer::Unavailable);
        };
        let bus = gio::DBusConnection::for_address_sync(
            &format!("unix:path={socket}"),
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            gio::Cancellable::NONE,
        )?;
        let answered = Self::ask_on(&bus, action);
        let _ = bus.close_sync(gio::Cancellable::NONE);
        answered
    }

    fn ask_on(bus: &gio::DBusConnection, action: &str) -> Result<OwnerAnswer, glib::Error> {
        let Some(name) = bus.unique_name() else {
            return Ok(OwnerAnswer::Unavailable);
        };
        let would = check(bus, &question(&name, action, 0), PATIENCE)?;
        if !would.is_some_and(|said| said.would_ask()) {
            return Ok(OwnerAnswer::Unavailable);
        }
        match check(bus, &question(&name, action, MAY_ASK), WAIT) {
            Ok(said) => Ok(said.map_or(OwnerAnswer::Failed, |said| said.answer())),
            Err(error) if error.matches(gio::IOErrorEnum::TimedOut) => {
                // This takes the dialog down.
                let _ = call(
                    bus,
                    "CancelCheckAuthorization",
                    &(CANCEL_BY,).to_variant(),
                    PATIENCE,
                );
                Ok(OwnerAnswer::Cancelled)
            }
            Err(error) => Err(error),
        }
    }
}

impl OwnerCheck for SystemOwnerCheck {
    fn check(&self, reason: &str) -> OwnerAnswer {
        // No bus, no polkit, or no such action because the app was not
        // installed by a package: there is no check on this machine.
        Self::ask(action(reason)).unwrap_or(OwnerAnswer::Unavailable)
    }
}

/// The arguments of `CheckAuthorization` about the connection `name`.
fn question(name: &str, action: &str, flags: u32) -> Variant {
    let subject = HashMap::from([("name", name.to_variant())]);
    (
        ("system-bus-name", subject),
        action,
        HashMap::<String, String>::new(),
        flags,
        if flags == MAY_ASK { CANCEL_BY } else { "" },
    )
        .to_variant()
}

fn check(
    bus: &gio::DBusConnection,
    question: &Variant,
    wait: Duration,
) -> Result<Option<Said>, glib::Error> {
    call(bus, "CheckAuthorization", question, wait).map(|answer| Said::read(&answer))
}

fn call(
    bus: &gio::DBusConnection,
    method: &str,
    parameters: &Variant,
    wait: Duration,
) -> Result<Variant, glib::Error> {
    bus.call_sync(
        Some(SERVICE),
        OBJECT,
        INTERFACE,
        method,
        Some(parameters),
        None,
        gio::DBusCallFlags::NONE,
        i32::try_from(wait.as_millis()).unwrap_or(i32::MAX),
        gio::Cancellable::NONE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLICY: &str = include_str!("../../linux/tech.sysemble.desktop.policy");
    const ASKED: [&str; 6] = [
        asked::WAIVER,
        asked::RELEASE,
        asked::EVIDENCE,
        asked::REQUEST,
        asked::GATE_OFF,
        asked::LONGER,
    ];

    #[test]
    fn everything_there_is_to_confirm_has_its_own_words_in_the_package() {
        let mut messages = Vec::new();
        for reason in ASKED {
            let id = action(reason);
            let begin = format!("<action id=\"{id}\">");
            assert_eq!(POLICY.matches(&begin).count(), 1, "{id}");
            let of = POLICY.split_once(&begin).unwrap().1;
            let of = of.split_once("</action>").unwrap().0;
            // The user's own password, each time, and only from the session
            // that is in front of the screen.
            for line in [
                "<allow_any>no</allow_any>",
                "<allow_inactive>no</allow_inactive>",
                "<allow_active>auth_self</allow_active>",
            ] {
                assert!(of.contains(line), "{id}: {line}");
            }
            for begin in [
                "<message>",
                "<message xml:lang=\"zh_CN\">",
                "<message xml:lang=\"es\">",
            ] {
                let message = of
                    .split_once(begin)
                    .unwrap_or_else(|| panic!("{id}: {begin}"));
                let message = message.1.split_once("</message>").unwrap().0;
                assert!(message.contains("Sysemble"), "{id}: {message}");
                messages.push(message);
            }
        }
        assert_eq!(POLICY.matches("<action id=").count(), ASKED.len());
        messages.sort_unstable();
        let all = messages.len();
        messages.dedup();
        assert_eq!(messages.len(), all, "each says what it is about");
    }

    #[test]
    fn the_question_has_the_shape_that_polkit_takes() {
        let question = question(":1.7", "tech.sysemble.desktop.waiver", MAY_ASK);
        assert_eq!(question.type_().as_str(), "((sa{sv})sa{ss}us)");
        let subject = question.child_value(0);
        assert_eq!(subject.child_value(0).str(), Some("system-bus-name"));
        let name = glib::VariantDict::new(Some(&subject.child_value(1)));
        assert_eq!(
            name.lookup::<String>("name").unwrap().as_deref(),
            Some(":1.7")
        );
    }

    #[test]
    fn only_a_person_who_was_asked_and_agreed_passes() {
        let said = |authorized: bool, challenge: bool, details: &[(&str, &str)]| {
            let details: HashMap<String, String> = details
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect();
            Said::read(&((authorized, challenge, details),).to_variant()).unwrap()
        };
        // Without asking: a yes is nobody's, a no is final.
        assert!(said(false, true, &[]).would_ask());
        assert!(!said(true, false, &[]).would_ask());
        assert!(!said(false, false, &[]).would_ask());
        assert!(!said(true, true, &[]).would_ask());
        // After asking.
        assert_eq!(said(true, false, &[]).answer(), OwnerAnswer::Passed);
        assert_eq!(said(false, false, &[]).answer(), OwnerAnswer::Failed);
        assert_eq!(said(false, true, &[]).answer(), OwnerAnswer::Unavailable);
        assert_eq!(
            said(false, false, &[("polkit.dismissed", "true")]).answer(),
            OwnerAnswer::Cancelled
        );
        assert_eq!(Said::read(&("another shape",).to_variant()), None);
    }

    /// Against the machine's own polkit, driven by the script of experiment
    /// LX24: it says in `SYSEMBLE_LX24_OUT` where the answer goes.
    #[test]
    #[ignore = "asks the system; run by docs/experiments/2026-12-26-lx24-owner-by-polkit/run.py"]
    fn the_system_is_asked() {
        let Some(out) = std::env::var_os("SYSEMBLE_LX24_OUT") else {
            return;
        };
        let answer = SystemOwnerCheck.check(asked::RELEASE);
        std::fs::write(out, format!("{answer:?}")).unwrap();
    }
}
