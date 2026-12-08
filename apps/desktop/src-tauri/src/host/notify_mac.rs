//! Posting a notice through macOS's notification centre (design 0020 §9).
//!
//! `UNUserNotificationCenter` is reached through the Objective-C runtime the
//! window stack already links; no extra crate is needed. Two things the
//! centre insists on are checked first, because it throws (and the process
//! aborts) otherwise: the app runs from its `.app` bundle, and the bundle has
//! an identifier.
//!
//! Every post first asks for permission. The system asks the user once and
//! remembers the answer; after that the request answers at once, and a post
//! is made only when the answer was yes. While the app is in front the
//! system shows nothing: the Pending page already does.

use std::ffi::CString;
use std::sync::atomic::{AtomicU64, Ordering};

use block2::{Block, RcBlock};
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool};

use super::notices::Deliver;

#[link(name = "UserNotifications", kind = "framework")]
extern "C" {}

/// `UNAuthorizationOptionSound | UNAuthorizationOptionAlert`.
const SOUND_AND_ALERT: usize = (1 << 1) | (1 << 2);

static NEXT: AtomicU64 = AtomicU64::new(1);

pub struct SystemCentre {
    title: String,
}

impl SystemCentre {
    /// The centre, when this process is a bundled app the centre will serve.
    pub fn for_this_app(bundled: bool) -> Option<Self> {
        if !bundled || !has_bundle_identifier() {
            return None;
        }
        AnyClass::get(c"UNUserNotificationCenter")?;
        Some(Self {
            title: "Sysemble".to_string(),
        })
    }
}

impl Deliver for SystemCentre {
    fn deliver(&self, body: &str) {
        let title = self.title.clone();
        let body = body.to_string();
        autoreleasepool(|_| {
            let Some(centre) = centre() else { return };
            let handler: RcBlock<dyn Fn(Bool, *mut AnyObject)> =
                RcBlock::new(move |granted: Bool, _error: *mut AnyObject| {
                    if granted.as_bool() {
                        autoreleasepool(|_| post(&title, &body));
                    }
                });
            // SAFETY: the selector and its argument types are those of
            // `-[UNUserNotificationCenter requestAuthorizationWithOptions:
            // completionHandler:]`; the block outlives the call (the centre
            // copies it).
            let _: () = unsafe {
                msg_send![
                    &*centre,
                    requestAuthorizationWithOptions: SOUND_AND_ALERT,
                    completionHandler: &*handler
                ]
            };
        });
    }
}

fn has_bundle_identifier() -> bool {
    autoreleasepool(|_| {
        let Some(class) = AnyClass::get(c"NSBundle") else {
            return false;
        };
        // SAFETY: `+[NSBundle mainBundle]` and `-[NSBundle bundleIdentifier]`
        // take no arguments and return objects (the latter may be nil).
        unsafe {
            let bundle: Option<Retained<AnyObject>> = msg_send![class, mainBundle];
            let Some(bundle) = bundle else { return false };
            let identifier: Option<Retained<AnyObject>> = msg_send![&*bundle, bundleIdentifier];
            identifier.is_some()
        }
    })
}

fn centre() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"UNUserNotificationCenter")?;
    // SAFETY: a class method without arguments returning the shared centre;
    // only reached after the bundle checks above.
    unsafe { msg_send![class, currentNotificationCenter] }
}

/// An `NSString` with the given text; `None` if it holds a NUL.
pub(crate) fn ns_string(text: &str) -> Option<Retained<AnyObject>> {
    let text = CString::new(text).ok()?;
    let class = AnyClass::get(c"NSString")?;
    // SAFETY: `+[NSString stringWithUTF8String:]` copies the NUL-terminated
    // UTF-8 bytes it is given.
    unsafe { msg_send![class, stringWithUTF8String: text.as_ptr()] }
}

fn post(title: &str, body: &str) {
    let (Some(content_class), Some(request_class)) = (
        AnyClass::get(c"UNMutableNotificationContent"),
        AnyClass::get(c"UNNotificationRequest"),
    ) else {
        return;
    };
    let (Some(title), Some(body)) = (ns_string(title), ns_string(body)) else {
        return;
    };
    let identifier = format!(
        "sysemble-notice-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let Some(identifier) = ns_string(&identifier) else {
        return;
    };
    let Some(centre) = centre() else { return };
    // SAFETY: the selectors and argument types are those of
    // `UNMutableNotificationContent` (`new`, `setTitle:`, `setBody:`),
    // `+[UNNotificationRequest requestWithIdentifier:content:trigger:]` (a
    // nil trigger delivers now) and `-[UNUserNotificationCenter
    // addNotificationRequest:withCompletionHandler:]` (a nil handler).
    unsafe {
        let content: Retained<AnyObject> = msg_send![content_class, new];
        let _: () = msg_send![&*content, setTitle: &*title];
        let _: () = msg_send![&*content, setBody: &*body];
        let request: Option<Retained<AnyObject>> = msg_send![
            request_class,
            requestWithIdentifier: &*identifier,
            content: &*content,
            trigger: Option::<&AnyObject>::None
        ];
        let Some(request) = request else { return };
        let _: () = msg_send![
            &*centre,
            addNotificationRequest: &*request,
            withCompletionHandler: Option::<&Block<dyn Fn(*mut AnyObject)>>::None
        ];
    }
}
