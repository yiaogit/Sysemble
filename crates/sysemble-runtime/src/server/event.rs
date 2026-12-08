//! Event frames for streaming methods.
//!
//! A handler receives an [`EventSink`] and may write `stdout`/`stderr`/
//! `progress` events before returning its result. Each frame carries at most
//! 64 KiB ([`sysemble_api::EVENT_DATA_MAX_BYTES`]) and never splits a UTF-8
//! character, as required by contract K3.

use std::io::{self, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use sysemble_api::{EventFrame, EventKind, EVENT_DATA_MAX_BYTES};

/// Writer for one request's events. Cloning the socket keeps event writes and
/// the final frame on the same connection. The in-process entry builds one
/// with [`EventSink::discard`], which drops events (the app calls non-streaming
/// methods directly).
pub struct EventSink {
    id: String,
    /// All clones share one writer lock. A per-clone `UnixStream` would let
    /// stdout and stderr frames interleave mid-line on the same socket.
    writer: Arc<Mutex<Option<UnixStream>>>,
    closed: Arc<AtomicBool>,
    refs: Arc<std::sync::atomic::AtomicUsize>,
    /// The masking of credential values on the way out (M4 contract Q7
    /// item 4): one held-back tail per stream, shared by every clone.
    masks: Arc<Mutex<Option<EventMasks>>>,
}

struct EventMasks {
    masker: Arc<crate::credential::mask::Masker>,
    out: crate::credential::mask::StreamMask,
    err: crate::credential::mask::StreamMask,
}

impl Clone for EventSink {
    fn clone(&self) -> Self {
        self.refs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self {
            id: self.id.clone(),
            writer: Arc::clone(&self.writer),
            closed: Arc::clone(&self.closed),
            refs: Arc::clone(&self.refs),
            masks: Arc::clone(&self.masks),
        }
    }
}

#[allow(dead_code)] // streaming handlers arrive with env.exec in M1-5
impl EventSink {
    pub fn new(id: impl Into<String>, writer: UnixStream) -> Self {
        let monitor = writer.try_clone().ok();
        let closed = Arc::new(AtomicBool::new(false));
        if let Some(monitor) = monitor {
            let closed_for_monitor = Arc::clone(&closed);
            std::thread::Builder::new()
                .name("sysemble-client-monitor".to_string())
                .spawn(move || {
                    let fd = monitor.as_raw_fd();
                    loop {
                        if closed_for_monitor.load(Ordering::SeqCst) {
                            return;
                        }
                        let mut poll = libc::pollfd {
                            fd,
                            events: libc::POLLIN,
                            revents: 0,
                        };
                        // 50 ms keeps an idle, silent command responsive to a
                        // client hangup without relying on an event write.
                        let ready = unsafe { libc::poll(&mut poll, 1, 50) };
                        if ready < 0 {
                            let error = io::Error::last_os_error();
                            if error.kind() == io::ErrorKind::Interrupted {
                                continue;
                            }
                            closed_for_monitor.store(true, Ordering::SeqCst);
                            return;
                        }
                        if ready == 0 {
                            continue;
                        }
                        if poll.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                            closed_for_monitor.store(true, Ordering::SeqCst);
                            return;
                        }
                        if poll.revents & libc::POLLIN != 0 {
                            let mut byte = 0u8;
                            let count = unsafe {
                                libc::recv(
                                    fd,
                                    (&mut byte as *mut u8).cast(),
                                    1,
                                    libc::MSG_PEEK | libc::MSG_DONTWAIT,
                                )
                            };
                            if count == 0 {
                                closed_for_monitor.store(true, Ordering::SeqCst);
                                return;
                            }
                        }
                    }
                })
                .ok();
        }
        Self {
            id: id.into(),
            writer: Arc::new(Mutex::new(Some(writer))),
            closed,
            refs: Arc::new(std::sync::atomic::AtomicUsize::new(1)),
            masks: Arc::new(Mutex::new(None)),
        }
    }

    /// Mask what this sink sends (Q7 item 4). Call [`EventSink::finish`]
    /// before the final frame so a held-back tail is not lost.
    pub fn with_masker(self, masker: Option<Arc<crate::credential::mask::Masker>>) -> Self {
        *self.masks.lock().unwrap_or_else(|p| p.into_inner()) = masker.map(|masker| EventMasks {
            out: masker.stream(),
            err: masker.stream(),
            masker,
        });
        self
    }

    /// Send what the masking still holds back; the streams end here.
    pub fn finish(&self) {
        let rests = {
            let mut guard = self.masks.lock().unwrap_or_else(|p| p.into_inner());
            let Some(masks) = guard.as_mut() else {
                return;
            };
            let out = std::mem::replace(&mut masks.out, masks.masker.stream()).finish();
            let err = std::mem::replace(&mut masks.err, masks.masker.stream()).finish();
            [(EventKind::Stdout, out), (EventKind::Stderr, err)]
        };
        for (kind, rest) in rests {
            if !rest.is_empty() {
                let _ = self.send_raw(kind, &rest);
            }
        }
    }

    /// The masked form of a piece, or `None` when this sink does not mask.
    fn masked(&self, kind: EventKind, data: &[u8]) -> Option<Vec<u8>> {
        let mut guard = self.masks.lock().unwrap_or_else(|p| p.into_inner());
        let masks = guard.as_mut()?;
        Some(match kind {
            EventKind::Stdout => masks.out.push(data),
            EventKind::Stderr => masks.err.push(data),
            _ => masks.masker.mask_bytes(data).into_owned(),
        })
    }

    fn send_raw(&self, kind: EventKind, data: &[u8]) -> io::Result<()> {
        match std::str::from_utf8(data) {
            Ok(text) => self.send_plain(kind, text),
            Err(_) => self.send_bytes_plain(kind, data),
        }
    }

    /// An event sink that accepts and drops events.
    pub fn discard(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            writer: Arc::new(Mutex::new(None)),
            closed: Arc::new(AtomicBool::new(false)),
            refs: Arc::new(std::sync::atomic::AtomicUsize::new(1)),
            masks: Arc::new(Mutex::new(None)),
        }
    }

    pub fn stdout(&self, data: &str) -> io::Result<()> {
        self.send(EventKind::Stdout, data)
    }

    pub fn stderr(&self, data: &str) -> io::Result<()> {
        self.send(EventKind::Stderr, data)
    }

    pub fn stdout_bytes(&self, data: &[u8]) -> io::Result<()> {
        self.send_bytes(EventKind::Stdout, data)
    }

    pub fn stderr_bytes(&self, data: &[u8]) -> io::Result<()> {
        self.send_bytes(EventKind::Stderr, data)
    }

    pub fn progress(&self, data: &str) -> io::Result<()> {
        self.send(EventKind::Progress, data)
    }

    /// Whether a write to the client already failed (the client went away).
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Stop forwarding further events (used after a timeout or cancellation).
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    fn send_bytes(&self, kind: EventKind, data: &[u8]) -> io::Result<()> {
        match self.masked(kind, data) {
            Some(masked) if masked.is_empty() => Ok(()),
            Some(masked) => self.send_raw(kind, &masked),
            None => self.send_bytes_plain(kind, data),
        }
    }

    fn send(&self, kind: EventKind, data: &str) -> io::Result<()> {
        match self.masked(kind, data.as_bytes()) {
            Some(masked) if masked.is_empty() => Ok(()),
            Some(masked) => self.send_raw(kind, &masked),
            None => self.send_plain(kind, data),
        }
    }

    fn send_bytes_plain(&self, kind: EventKind, data: &[u8]) -> io::Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let frame = EventFrame::from_bytes(self.id.clone(), kind, data);
        let mut guard = self
            .writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(writer) = guard.as_mut() else {
            return Ok(());
        };
        if let Err(error) = write_json_line(writer, &frame) {
            self.closed.store(true, Ordering::SeqCst);
            return Err(error);
        }
        Ok(())
    }

    fn send_plain(&self, kind: EventKind, data: &str) -> io::Result<()> {
        for chunk in split_utf8_chunks(data, EVENT_DATA_MAX_BYTES) {
            if self.closed.load(Ordering::SeqCst) {
                return Ok(());
            }
            let frame = EventFrame::new(self.id.clone(), kind, chunk);
            let mut guard = self
                .writer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(writer) = guard.as_mut() else {
                return Ok(());
            };
            if let Err(error) = write_json_line(writer, &frame) {
                self.closed.store(true, Ordering::SeqCst);
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for EventSink {
    fn drop(&mut self) {
        if self.refs.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            self.closed.store(true, Ordering::SeqCst);
        }
    }
}

/// Split `text` into chunks of at most `max_bytes` without breaking a char.
#[allow(dead_code)] // used by EventSink::send, which streaming handlers use later
pub fn split_utf8_chunks(text: &str, max_bytes: usize) -> Vec<&str> {
    if text.is_empty() || max_bytes == 0 {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + max_bytes).min(text.len());
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            // A single character longer than max_bytes; emit it alone.
            end = text[start..]
                .chars()
                .next()
                .map(|character| start + character.len_utf8())
                .unwrap_or(text.len());
        }
        chunks.push(&text[start..end]);
        start = end;
    }
    chunks
}

/// Write one compact JSON object plus a newline and flush it.
pub fn write_json_line(writer: &mut UnixStream, value: &impl Serialize) -> io::Result<()> {
    let line = serde_json::to_vec(value).map_err(io::Error::other)?;
    writer.write_all(&line)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_chunks_are_bounded_and_valid_utf8() {
        let text = "aé漢字🙂b".repeat(100);
        let chunks = split_utf8_chunks(&text, 16);
        assert!(!chunks.is_empty());
        assert!(chunks.iter().all(|chunk| chunk.len() <= 16));
        assert_eq!(chunks.concat(), text);
        assert!(chunks
            .iter()
            .all(|chunk| std::str::from_utf8(chunk.as_bytes()).is_ok()));
    }

    #[test]
    fn empty_text_has_no_chunks() {
        assert!(split_utf8_chunks("", 10).is_empty());
        assert!(split_utf8_chunks("x", 0).is_empty());
    }
}
