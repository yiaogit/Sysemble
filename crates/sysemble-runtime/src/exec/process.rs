//! Running a child with two output streams, a timeout and a cancellation
//! signal. Used by both the local test executor and the real SSH executor.

use std::io::{Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::ExecError;
use crate::server::event::EventSink;

pub const KILL_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
pub struct Captured {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub cancelled: bool,
}

/// Spawn `command` with piped output. On timeout/cancellation:
/// - close stdin immediately (the remote watchdog sees EOF);
/// - if `kill_group_now`, send TERM to the child's process group;
/// - return immediately, leaving a reaper that sends KILL after five seconds.
pub fn run(
    command: &mut Command,
    timeout: Option<Duration>,
    events: Option<&EventSink>,
    cancel: Arc<AtomicBool>,
    kill_group_now: bool,
) -> Result<Captured, ExecError> {
    use std::os::unix::process::CommandExt;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| ExecError::Failed(format!("cannot start process: {error}")))?;
    let pid = child.id() as i32;
    let mut stdin = child.stdin.take();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ExecError::Failed("stdout was not captured".to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| ExecError::Failed("stderr was not captured".to_string()))?;

    let stdout_thread = {
        let events = events.cloned();
        thread::spawn(move || pump(stdout, events, true))
    };
    let stderr_thread = {
        let events = events.cloned();
        thread::spawn(move || pump(stderr, events, false))
    };

    let started = Instant::now();
    let reason = loop {
        if cancel.load(Ordering::SeqCst) || events.is_some_and(EventSink::is_closed) {
            break "cancelled";
        }
        if timeout.is_some_and(|limit| started.elapsed() >= limit) {
            break "timeout";
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                drop(stdin.take());
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Ok(Captured {
                    exit_code: status
                        .code()
                        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                    timed_out: false,
                    cancelled: false,
                });
            }
            Ok(None) => thread::sleep(Duration::from_millis(15)),
            Err(error) => return Err(ExecError::Failed(error.to_string())),
        }
    };

    // Stop forwarding events; the final frame may already be on its way.
    if let Some(events) = events {
        events.close();
    }
    drop(stdin.take());
    if kill_group_now {
        signal_group(pid, libc::SIGTERM);
    }
    thread::spawn(move || {
        thread::sleep(KILL_GRACE);
        signal_group(pid, libc::SIGKILL);
        let mut child = child;
        let _ = child.wait();
        let _ = stdout_thread.join();
        let _ = stderr_thread.join();
    });

    Err(if reason == "timeout" {
        ExecError::Timeout
    } else {
        ExecError::Cancelled
    })
}

fn pump(mut reader: impl Read + Send + 'static, events: Option<EventSink>, is_stdout: bool) {
    let mut chunk = [0u8; 8192];
    let mut pending: Vec<u8> = Vec::new();
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => {
                if let Some(events) = &events {
                    if !pending.is_empty() {
                        let _ = if is_stdout {
                            events.stdout_bytes(&pending)
                        } else {
                            events.stderr_bytes(&pending)
                        };
                    }
                }
                break;
            }
            Ok(count) => {
                if let Some(events) = &events {
                    pending.extend_from_slice(&chunk[..count]);
                    loop {
                        if pending.is_empty() {
                            break;
                        }
                        match std::str::from_utf8(&pending) {
                            Ok(_) => {
                                let text = String::from_utf8_lossy(&pending).into_owned();
                                let _ = if is_stdout {
                                    events.stdout(&text)
                                } else {
                                    events.stderr(&text)
                                };
                                pending.clear();
                            }
                            Err(error) => {
                                let valid = error.valid_up_to();
                                if valid > 0 {
                                    let text =
                                        String::from_utf8_lossy(&pending[..valid]).into_owned();
                                    let _ = if is_stdout {
                                        events.stdout(&text)
                                    } else {
                                        events.stderr(&text)
                                    };
                                    pending.drain(..valid);
                                    continue;
                                }
                                let incomplete = error.error_len().is_none() && pending.len() <= 3;
                                if incomplete {
                                    break;
                                }
                                let _ = if is_stdout {
                                    events.stdout_bytes(&pending)
                                } else {
                                    events.stderr_bytes(&pending)
                                };
                                pending.clear();
                            }
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }
}

pub fn signal_group(pid: i32, signal: i32) {
    if pid > 0 {
        // SAFETY: negative pid means the child's process group.
        unsafe {
            libc::kill(-pid, signal);
        }
    }
}

/// Write all captured output to an event sink in 64 KiB frames.
pub fn emit(events: &EventSink, is_stdout: bool, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    let _ = if is_stdout {
        events.stdout(&text)
    } else {
        events.stderr(&text)
    };
}

/// Run a command and capture its output (used by inspect and local steps).
pub fn capture(command: &mut Command, timeout: Option<Duration>) -> Result<Captured, ExecError> {
    capture_with_events(command, timeout, None)
}

/// Like [`capture`], but polls the client event sink and stops the process
/// group if the client disconnects (K16). Used by `env.run`.
pub fn capture_with_events(
    command: &mut Command,
    timeout: Option<Duration>,
    events: Option<&EventSink>,
) -> Result<Captured, ExecError> {
    capture_with_events_mode(command, timeout, events, false)
}

/// Like [`capture_with_events`], but keeps stdin open until the child exits.
/// Remote `inspect`/`run_steps` use this so the wrapper's stdin-EOF watchdog
/// does not mistake an intentionally non-interactive command for a cancelled
/// one. The handle is dropped before timeout/cancel signals.
pub fn capture_with_events_keep_stdin(
    command: &mut Command,
    timeout: Option<Duration>,
    events: Option<&EventSink>,
) -> Result<Captured, ExecError> {
    capture_with_events_mode(command, timeout, events, true)
}

fn capture_with_events_mode(
    command: &mut Command,
    timeout: Option<Duration>,
    events: Option<&EventSink>,
    keep_stdin: bool,
) -> Result<Captured, ExecError> {
    use std::os::unix::process::CommandExt;
    command
        .stdin(if keep_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| ExecError::Failed(format!("cannot start process: {error}")))?;
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take().expect("stdout");
    let stderr = child.stderr.take().expect("stderr");
    let out = Arc::new(std::sync::Mutex::new(Vec::new()));
    let err = Arc::new(std::sync::Mutex::new(Vec::new()));
    let out_thread = {
        let buffer = Arc::clone(&out);
        thread::spawn(move || read_all(stdout, buffer))
    };
    let err_thread = {
        let buffer = Arc::clone(&err);
        thread::spawn(move || read_all(stderr, buffer))
    };
    let started = Instant::now();
    loop {
        if events.is_some_and(EventSink::is_closed) {
            drop(stdin.take());
            let pid = child.id() as i32;
            signal_group(pid, libc::SIGTERM);
            thread::sleep(Duration::from_millis(200));
            signal_group(pid, libc::SIGKILL);
            let _ = child.wait();
            let _ = out_thread.join();
            let _ = err_thread.join();
            return Err(ExecError::Cancelled);
        }
        if timeout.is_some_and(|limit| started.elapsed() >= limit) {
            drop(stdin.take());
            let pid = child.id() as i32;
            signal_group(pid, libc::SIGTERM);
            thread::sleep(KILL_GRACE);
            signal_group(pid, libc::SIGKILL);
            let _ = child.wait();
            let _ = out_thread.join();
            let _ = err_thread.join();
            return Err(ExecError::Timeout);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                drop(stdin.take());
                let _ = out_thread.join();
                let _ = err_thread.join();
                return Ok(Captured {
                    exit_code: status
                        .code()
                        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
                    stdout: out.lock().map(|b| b.clone()).unwrap_or_default(),
                    stderr: err.lock().map(|b| b.clone()).unwrap_or_default(),
                    timed_out: false,
                    cancelled: false,
                });
            }
            Ok(None) => thread::sleep(Duration::from_millis(15)),
            Err(error) => return Err(ExecError::Failed(error.to_string())),
        }
    }
}

fn read_all(mut reader: impl Read + Send + 'static, buffer: Arc<std::sync::Mutex<Vec<u8>>>) {
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                if let Ok(mut buffer) = buffer.lock() {
                    buffer.extend_from_slice(&chunk[..count]);
                }
            }
        }
    }
}

/// Write a byte slice to a child's stdin and close it.
pub fn write_stdin(stdin: &mut Option<std::process::ChildStdin>, bytes: &[u8]) {
    if let Some(stdin) = stdin.as_mut() {
        let _ = stdin.write_all(bytes);
        let _ = stdin.flush();
    }
}

#[cfg(test)]
mod chunk_tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixStream;

    struct ChunkedReader {
        bytes: Vec<u8>,
        offset: usize,
        chunk: usize,
    }

    impl Read for ChunkedReader {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            if self.offset >= self.bytes.len() {
                return Ok(0);
            }
            let count = self
                .chunk
                .min(out.len())
                .min(self.bytes.len() - self.offset);
            out[..count].copy_from_slice(&self.bytes[self.offset..self.offset + count]);
            self.offset += count;
            Ok(count)
        }
    }

    fn collect(input: &[u8], chunk: usize) -> Vec<u8> {
        let (writer, reader) = UnixStream::pair().unwrap();
        let sink = EventSink::new("chunk-test", writer);
        let handle = std::thread::spawn(move || {
            let reader = BufReader::new(reader);
            let mut bytes = Vec::new();
            for line in reader.lines() {
                let line = line.unwrap();
                let frame: serde_json::Value = serde_json::from_str(&line).unwrap();
                if let Some(data) = frame.get("data").and_then(serde_json::Value::as_str) {
                    bytes.extend_from_slice(data.as_bytes());
                } else if let Some(b64) = frame.get("data_b64").and_then(serde_json::Value::as_str)
                {
                    bytes.extend_from_slice(&sysemble_api::base64_decode(b64).unwrap());
                }
            }
            bytes
        });
        pump(
            ChunkedReader {
                bytes: input.to_vec(),
                offset: 0,
                chunk,
            },
            Some(sink),
            true,
        );
        handle.join().unwrap()
    }

    #[test]
    fn every_split_point_preserves_bytes() {
        // Valid multibyte text, invalid bytes, an incomplete tail and ASCII in
        // one stream.
        let input = b"abc\xc3\xa9\xff\xe2\x82\xac\xe2\x82";
        for chunk in 1..=input.len() {
            assert_eq!(
                collect(input, chunk),
                input,
                "chunk size {chunk} duplicated or lost bytes"
            );
        }
        let mut state = 0x1234_5678u32;
        for _ in 0..40 {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let chunk = (state as usize % 17).max(1);
            assert_eq!(collect(input, chunk), input, "random chunk size {chunk}");
        }
    }
}
