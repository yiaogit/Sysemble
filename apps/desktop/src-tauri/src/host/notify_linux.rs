//! Posting a notice through the desktop's notification service (design 0020
//! §9, 0037 §6.4): `org.freedesktop.Notifications` on the session bus, by the
//! D-Bus client that comes with the window toolkit.
//!
//! The service of every desktop differs. What is asked of it is what the
//! specification gives all of them: a title, a sentence, the name of our
//! desktop entry, and to be told when the user clicks. A desktop without the
//! service has the Pending page.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gtk::gio::{self, prelude::*};
use gtk::glib;

use super::notices::Deliver;

const SERVICE: &str = "org.freedesktop.Notifications";
const OBJECT: &str = "/org/freedesktop/Notifications";
/// A service that does not answer holds up the next look at what there is to
/// say, and nothing else.
const PATIENCE: Duration = Duration::from_secs(3);
/// The one action the specification calls "the notification was clicked".
const CLICKED: &str = "default";

/// The notices the service still knows; a click is ours when its number is
/// one of them.
type Shown = Arc<Mutex<Vec<u32>>>;

pub struct SystemCentre {
    shown: Shown,
    /// Whether the user has the app's window in front: the Pending page says
    /// it already.
    in_front: Box<dyn Fn() -> bool + Send + Sync>,
}

impl SystemCentre {
    pub fn new(in_front: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self {
            shown: Shown::default(),
            in_front: Box::new(in_front),
        }
    }

    /// Call `clicked` on the main thread when the user clicks one of the
    /// notices. To be called on that thread.
    pub fn on_click(&self, clicked: impl Fn() + 'static) {
        let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
            return;
        };
        let shown = Arc::clone(&self.shown);
        // The connection is the process's own and stays; so does this.
        bus.signal_subscribe(
            Some(SERVICE),
            Some(SERVICE),
            None,
            Some(OBJECT),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, signal, parameters| {
                let Some(number) = parameters
                    .try_child_value(0)
                    .and_then(|number| number.get::<u32>())
                else {
                    return;
                };
                let mut shown = shown.lock().unwrap_or_else(PoisonError::into_inner);
                match signal {
                    "ActionInvoked" if shown.contains(&number) => {
                        drop(shown);
                        clicked();
                    }
                    "NotificationClosed" => shown.retain(|other| *other != number),
                    _ => {}
                }
            },
        );
    }
}

impl Deliver for SystemCentre {
    fn deliver(&self, body: &str) {
        if (self.in_front)() {
            return;
        }
        if let Ok(number) = post(body) {
            let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
            shown.retain(|other| *other != number);
            shown.push(number);
        }
    }
}

fn call(
    method: &str,
    parameters: Option<&glib::Variant>,
    answer: &str,
) -> Result<glib::Variant, glib::Error> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let answer = glib::VariantType::new(answer).ok();
    bus.call_sync(
        Some(SERVICE),
        OBJECT,
        SERVICE,
        method,
        parameters,
        answer.as_deref(),
        gio::DBusCallFlags::NONE,
        i32::try_from(PATIENCE.as_millis()).unwrap_or(i32::MAX),
        gio::Cancellable::NONE,
    )
}

/// The number the service gave the notice.
fn post(body: &str) -> Result<u32, glib::Error> {
    // Asked each time: the user may have changed the service since.
    let abilities = call("GetCapabilities", None, "(as)")?
        .child_value(0)
        .get::<Vec<String>>()
        .unwrap_or_default();
    let number = call("Notify", Some(&request(body, &abilities)), "(u)")?;
    Ok(number.child_value(0).get::<u32>().unwrap_or_default())
}

/// The arguments of `Notify` for one sentence.
fn request(body: &str, abilities: &[String]) -> glib::Variant {
    let able = |ability: &str| abilities.iter().any(|has| has == ability);
    // Where the service reads markup, a workspace's words are not markup.
    let body = if able("body-markup") {
        glib::markup_escape_text(body).to_string()
    } else {
        body.to_string()
    };
    // Without a way to click, a service may show the action as a button.
    let actions: Vec<&str> = if able("actions") {
        vec![CLICKED, ""]
    } else {
        Vec::new()
    };
    let hints = glib::VariantDict::new(None);
    hints.insert("desktop-entry", crate::APP_ID);
    glib::Variant::tuple_from_iter([
        "Sysemble".to_variant(),
        0u32.to_variant(),
        crate::APP_ID.to_variant(),
        "Sysemble".to_variant(),
        body.to_variant(),
        actions.to_variant(),
        hints.end(),
        (-1i32).to_variant(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn able(abilities: &[&str]) -> Vec<String> {
        abilities.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_request_has_the_shape_the_service_asks_for() {
        for abilities in [able(&[]), able(&["body", "body-markup", "actions"])] {
            let request = request("dev 等你批准", &abilities);
            assert_eq!(request.type_().as_str(), "(susssasa{sv}i)");
            assert_eq!(request.child_value(3).get::<String>().unwrap(), "Sysemble");
        }
    }

    #[test]
    fn words_are_not_markup() {
        let body = |abilities: &[String]| {
            request("a <b>&", abilities)
                .child_value(4)
                .get::<String>()
                .unwrap()
        };
        assert_eq!(body(&able(&["body"])), "a <b>&");
        assert_eq!(body(&able(&["body-markup"])), "a &lt;b&gt;&amp;");
    }

    #[test]
    fn a_click_is_asked_for_only_where_there_is_one() {
        let actions = |abilities: &[String]| {
            request("a", abilities)
                .child_value(5)
                .get::<Vec<String>>()
                .unwrap()
        };
        assert!(actions(&able(&["body"])).is_empty());
        assert_eq!(actions(&able(&["actions"])), ["default", ""]);
    }
}
