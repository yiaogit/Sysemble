//! The receipts of `window` commands on their way from a helper's reader
//! thread to the requests that wait for them.
//!
//! Every other receipt comes through the helper's one line channel, which
//! only the holder of the helper reads. A `window` command can take ten
//! seconds, and the helper has to be asked other things meanwhile. So its
//! sender registers a [`WindowWaiter`] under the command's `id`, writes the
//! command, lets go of the helper and waits here.
//!
//! A receipt nobody waits for (its request gave up) is dropped: the window
//! ledger has used it by then.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;

/// There is no helper to take the command: it is not running, or its end of
/// the channel is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGone;

/// Why a command that was sent got no receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoReceipt {
    /// The helper ended without answering.
    Gone,
    /// The helper still runs and did not answer in this time.
    Timeout(Duration),
}

#[derive(Debug, Default)]
struct Waiting {
    /// By the `id` of the command.
    waiters: HashMap<u64, Sender<Value>>,
    /// The helper's output has ended: no receipt comes any more.
    ended: bool,
}

/// Who waits for which receipt of one helper.
#[derive(Debug, Default)]
pub struct WindowReceipts {
    waiting: Mutex<Waiting>,
}

impl WindowReceipts {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait for the receipt of command `id`. Called before the command is
    /// written, so that no receipt can come too early.
    pub fn expect(self: &Arc<Self>, id: u64) -> Result<WindowWaiter, WindowGone> {
        let (sender, receiver) = mpsc::channel();
        let mut waiting = self.waiting();
        if waiting.ended {
            return Err(WindowGone);
        }
        waiting.waiters.insert(id, sender);
        drop(waiting);
        Ok(WindowWaiter {
            id,
            receipts: Arc::clone(self),
            receiver,
        })
    }

    /// Hand a receipt to whoever waits for it, if anyone does.
    pub fn deliver(&self, receipt: Value) {
        let waiter = receipt
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|id| self.waiting().waiters.remove(&id));
        if let Some(waiter) = waiter {
            let _ = waiter.send(receipt);
        }
    }

    /// The helper's output has ended: everyone still waiting is told.
    pub fn end(&self) {
        let mut waiting = self.waiting();
        waiting.ended = true;
        waiting.waiters.clear();
    }
}

/// Waits for one receipt, without holding the helper.
#[must_use = "the receipt comes to the waiter"]
#[derive(Debug)]
pub struct WindowWaiter {
    id: u64,
    receipts: Arc<WindowReceipts>,
    receiver: Receiver<Value>,
}

impl WindowWaiter {
    /// The receipt as it is, `ok` or not. By the time it is here the window
    /// ledger has taken it, and every event before it, into account.
    pub fn wait(self, timeout: Duration) -> Result<Value, NoReceipt> {
        self.receiver
            .recv_timeout(timeout)
            .map_err(|error| match error {
                RecvTimeoutError::Timeout => NoReceipt::Timeout(timeout),
                RecvTimeoutError::Disconnected => NoReceipt::Gone,
            })
    }
}

impl Drop for WindowWaiter {
    fn drop(&mut self) {
        self.receipts.waiting().waiters.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHORT: Duration = Duration::from_millis(20);
    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn each_waiter_gets_the_receipt_with_its_own_id() {
        let receipts = Arc::new(WindowReceipts::default());
        let first = receipts.expect(1).unwrap();
        let second = receipts.expect(2).unwrap();
        receipts.deliver(json!({"cmd": "window", "id": 2}));
        receipts.deliver(json!({"cmd": "window", "id": 9}));
        receipts.deliver(json!({"cmd": "window"}));
        receipts.deliver(json!({"cmd": "window", "id": 1}));
        assert_eq!(first.wait(LONG).unwrap()["id"], 1);
        assert_eq!(second.wait(LONG).unwrap()["id"], 2);
    }

    #[test]
    fn a_waiter_that_gave_up_leaves_nothing_behind() {
        let receipts = Arc::new(WindowReceipts::default());
        let waiter = receipts.expect(1).unwrap();
        assert_eq!(waiter.wait(SHORT), Err(NoReceipt::Timeout(SHORT)));
        assert!(receipts.waiting().waiters.is_empty());
        receipts.deliver(json!({"cmd": "window", "id": 1}));
        assert!(receipts.waiting().waiters.is_empty());
    }

    #[test]
    fn the_end_of_the_helper_ends_every_wait_and_allows_no_new_one() {
        let receipts = Arc::new(WindowReceipts::default());
        let waiter = receipts.expect(1).unwrap();
        receipts.end();
        assert_eq!(waiter.wait(LONG), Err(NoReceipt::Gone));
        assert_eq!(receipts.expect(2).err(), Some(WindowGone));
    }
}
