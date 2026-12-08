//! The device-owner check through the system's LocalAuthentication (M4
//! contract Q3 item 3; experiment S23).
//!
//! `LAPolicyDeviceOwnerAuthentication`: Touch ID or a paired watch when
//! there is one, otherwise the login password, in the system's own dialog.
//! Neither the app nor the runtime ever sees the password. The reason is
//! shown by the system after the app's name ("Sysemble is trying to ...").
//!
//! The question is asked from a worker thread (a decision runs off the
//! window's thread) and the answer waited for; nobody answering within five
//! minutes counts as cancelled, and the dialog is taken down.

use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool};

use super::decisions::{answer_for_la_code, OwnerAnswer, OwnerCheck};
use super::notify_mac::ns_string;

#[link(name = "LocalAuthentication", kind = "framework")]
extern "C" {}

/// `LAPolicyDeviceOwnerAuthentication`.
const DEVICE_OWNER: isize = 2;
const WAIT: Duration = Duration::from_secs(300);

pub struct SystemOwnerCheck;

impl SystemOwnerCheck {
    /// The check, when the system has LocalAuthentication.
    pub fn new() -> Option<Self> {
        AnyClass::get(c"LAContext").map(|_| Self)
    }
}

fn error_code(error: *mut AnyObject) -> Option<isize> {
    // SAFETY: a non-null pointer the system passed as the block's NSError;
    // `-[NSError code]` returns an NSInteger.
    let error = unsafe { error.as_ref() }?;
    Some(unsafe { msg_send![error, code] })
}

impl OwnerCheck for SystemOwnerCheck {
    fn check(&self, reason: &str) -> OwnerAnswer {
        let (sender, receiver) = mpsc::channel::<OwnerAnswer>();
        let asked = autoreleasepool(|_| -> Result<Retained<AnyObject>, OwnerAnswer> {
            let class = AnyClass::get(c"LAContext").ok_or(OwnerAnswer::Unavailable)?;
            let reason = ns_string(reason).ok_or(OwnerAnswer::Failed)?;
            // SAFETY: `+[LAContext new]`; `-[LAContext canEvaluatePolicy:
            // error:]` with an NSInteger policy and a nil error pointer.
            let context: Retained<AnyObject> = unsafe { msg_send![class, new] };
            let can: Bool = unsafe {
                msg_send![
                    &*context,
                    canEvaluatePolicy: DEVICE_OWNER,
                    error: std::ptr::null_mut::<*mut AnyObject>()
                ]
            };
            if !can.as_bool() {
                return Err(OwnerAnswer::Unavailable);
            }
            let reply: RcBlock<dyn Fn(Bool, *mut AnyObject)> =
                RcBlock::new(move |success: Bool, error: *mut AnyObject| {
                    let answer = if success.as_bool() {
                        OwnerAnswer::Passed
                    } else {
                        error_code(error).map_or(OwnerAnswer::Failed, answer_for_la_code)
                    };
                    let _ = sender.send(answer);
                });
            // SAFETY: `-[LAContext evaluatePolicy:localizedReason:reply:]`;
            // the system copies the block and calls it once.
            let _: () = unsafe {
                msg_send![
                    &*context,
                    evaluatePolicy: DEVICE_OWNER,
                    localizedReason: &*reason,
                    reply: &*reply
                ]
            };
            Ok(context)
        });
        let context = match asked {
            Ok(context) => context,
            Err(answer) => return answer,
        };
        match receiver.recv_timeout(WAIT) {
            Ok(answer) => answer,
            Err(_) => {
                // SAFETY: `-[LAContext invalidate]` takes the dialog down.
                let _: () = unsafe { msg_send![&*context, invalidate] };
                OwnerAnswer::Cancelled
            }
        }
    }
}
