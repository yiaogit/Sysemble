//! The thin client's side of the local protocol (contract K3, design 0005 §4).
//!
//! One request per Unix-socket connection, one JSON object per line. The client
//! walks the whole connection deadline when the runtime answers
//! `SYSEMBLE_NOT_READY`; when the socket is missing it asks an
//! [`AppStarter`] to launch the desktop app (contract K10) and keeps polling.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::{Client, EventKind, HelloResult, Request, ResultFrame, VERSION};
use sysemble_runtime::HomeLayout;

use crate::error::CliError;
use crate::launcher::{app_not_running, app_not_running_after_timeout, AppStarter, OpenStarter};

/// How often a `SYSEMBLE_NOT_READY` reply or a missing socket is retried.
pub const RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// Default total budget for reaching a ready runtime (contract K3).
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Read budget for the one-shot probes used by `version` and `doctor`.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// `$SYSEMBLE_HOME/run/api.sock`, reusing the runtime's own path function.
pub fn socket_path() -> PathBuf {
    HomeLayout::from_env().socket_path()
}

/// Total connection/readiness budget from `SYSEMBLE_CONNECT_TIMEOUT` seconds.
pub fn connect_timeout() -> Duration {
    match std::env::var("SYSEMBLE_CONNECT_TIMEOUT") {
        Ok(text) if !text.trim().is_empty() => match text.trim().parse::<f64>() {
            Ok(seconds) if seconds.is_finite() && seconds >= 0.0 => {
                Duration::from_secs_f64(seconds)
            }
            _ => DEFAULT_CONNECT_TIMEOUT,
        },
        _ => DEFAULT_CONNECT_TIMEOUT,
    }
}

fn autostart_enabled() -> bool {
    // Only the exact value `1` disables the launch (contract K10).
    std::env::var_os("SYSEMBLE_NO_AUTOSTART").is_none_or(|value| value != "1")
}

fn environment_string(name: &str, fallback: &str) -> String {
    match std::env::var(name) {
        Ok(value) if !value.is_empty() => value,
        _ => fallback.to_string(),
    }
}

/// Who this command line claims to be (K3). `actor` is deliberately not set:
/// the runtime does not trust a socket client's self-declared identity.
pub fn client_info() -> Client {
    let cwd = std::env::current_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    Client::new(
        VERSION,
        environment_string("SYSEMBLE_SESSION", "default"),
        environment_string("SYSEMBLE_AGENT", "unknown"),
        cwd,
    )
    .with_lang(crate::lang::current())
}

/// A connected runtime client with the retry and launch policy attached.
pub struct RuntimeClient {
    socket: PathBuf,
    timeout: Duration,
    autostart: bool,
    starter: Box<dyn AppStarter>,
    client: Client,
    next_id: u64,
}

impl RuntimeClient {
    /// Configure from the process environment (the production path).
    pub fn from_env() -> Self {
        Self::with_parts(
            socket_path(),
            connect_timeout(),
            autostart_enabled(),
            Box::new(OpenStarter::from_current_exe()),
        )
    }

    /// Explicit configuration, used by tests to replace the launcher.
    pub fn with_parts(
        socket: PathBuf,
        timeout: Duration,
        autostart: bool,
        starter: Box<dyn AppStarter>,
    ) -> Self {
        Self {
            socket,
            timeout,
            autostart,
            starter,
            client: client_info(),
            next_id: 0,
        }
    }

    /// Send one request, retrying `SYSEMBLE_NOT_READY` every 100 ms until the
    /// total deadline. `on_event` receives streamed output as it arrives.
    pub fn call(
        &mut self,
        method: &str,
        params: Value,
        on_event: &mut dyn FnMut(EventKind, &[u8]),
    ) -> Result<Value, CliError> {
        self.next_id += 1;
        let id = format!("c{}-{}", std::process::id(), self.next_id);
        let request = Request::new(id, method, params, self.client.clone());
        let line = encode_request(&request)?;
        let started = Instant::now();
        let deadline = started + self.timeout;
        let mut launched = false;

        loop {
            match UnixStream::connect(&self.socket) {
                Ok(stream) => match exchange(stream, &line, &request, on_event, None) {
                    Ok(value) => return Ok(value),
                    Err(error) if error.is_not_ready() => {
                        if Instant::now() >= deadline {
                            // 0005 §3.1: if we launched the app, a runtime that
                            // never becomes ready is reported as the app not
                            // running; a runtime that was already there keeps
                            // the more precise NOT_READY.
                            if launched {
                                return Err(app_not_running_after_timeout(
                                    &self.socket,
                                    self.timeout.as_secs_f64(),
                                ));
                            }
                            return Err(not_ready_timeout(self.timeout));
                        }
                        sleep_for_retry(deadline);
                    }
                    Err(error) => return Err(error),
                },
                Err(io_error) => {
                    if !self.autostart {
                        return Err(app_not_running(
                            &self.socket,
                            &format!("cannot connect: {io_error}"),
                        ));
                    }
                    if !launched {
                        self.starter.start().map_err(|reason| {
                            app_not_running(
                                &self.socket,
                                &format!("cannot start the app: {reason}"),
                            )
                        })?;
                        launched = true;
                    }
                    if Instant::now() >= deadline {
                        return Err(app_not_running_after_timeout(
                            &self.socket,
                            self.timeout.as_secs_f64(),
                        ));
                    }
                    sleep_for_retry(deadline);
                }
            }
        }
    }
}

fn not_ready_timeout(timeout: Duration) -> CliError {
    CliError::new(
        sysemble_api::ErrorCode::SysembleNotReady,
        format!(
            "the Sysemble runtime did not become ready within {} second(s)",
            timeout.as_secs_f64()
        ),
    )
    .with_next(
        "retry in a moment; the runtime is still restoring its inventory. Raise \
         SYSEMBLE_CONNECT_TIMEOUT if the host is slow",
    )
}

fn sleep_for_retry(deadline: Instant) {
    let now = Instant::now();
    if now >= deadline {
        return;
    }
    std::thread::sleep(RETRY_INTERVAL.min(deadline - now));
}

/// One-shot `hello`, used by `version` and `doctor`. Never launches the app and
/// never retries: a missing runtime is a regular answer there.
pub fn hello_once() -> Result<HelloResult, CliError> {
    let value = call_once("hello", json!({}))?;
    serde_json::from_value(value)
        .map_err(|error| CliError::internal(format!("hello returned an unexpected shape: {error}")))
}

/// One request with no retry and no automatic launch. Used by local commands so
/// they stay usable when the app is down.
pub fn call_once(method: &str, params: Value) -> Result<Value, CliError> {
    let id = format!("c{}-probe", std::process::id());
    let request = Request::new(id, method, params, client_info());
    let line = encode_request(&request)?;
    let socket = socket_path();
    let stream = UnixStream::connect(&socket).map_err(|error| {
        CliError::app_not_running(format!(
            "cannot connect to the Sysemble runtime at {}: {error}",
            socket.display()
        ))
    })?;
    exchange(stream, &line, &request, &mut |_, _| {}, Some(PROBE_TIMEOUT))
}

/// Serialize a request and enforce the protocol's one-line limit before any
/// socket work (K14: report 64 before sending).
fn encode_request(request: &Request) -> Result<Vec<u8>, CliError> {
    let mut line = serde_json::to_vec(request)
        .map_err(|error| CliError::internal(format!("cannot encode the request: {error}")))?;
    // The runtime's reader counts the trailing newline against the same limit;
    // checking `>=` here means a request we send is never rejected for length.
    if line.len() >= sysemble_api::REQUEST_LINE_MAX_BYTES {
        return Err(CliError::invalid(format!(
            "the serialized request is {} bytes, which exceeds the protocol limit of {} bytes",
            line.len(),
            sysemble_api::REQUEST_LINE_MAX_BYTES
        ))
        .with_next(
            "shorten the script or the arguments; the runtime accepts one request line up to the \
             protocol limit",
        ));
    }
    line.push(b'\n');
    Ok(line)
}

/// Write the request, then read events until exactly one result or error.
fn exchange(
    mut stream: UnixStream,
    line: &[u8],
    request: &Request,
    on_event: &mut dyn FnMut(EventKind, &[u8]),
    read_timeout: Option<Duration>,
) -> Result<Value, CliError> {
    let _ = stream.set_read_timeout(read_timeout);
    let _ = stream.set_write_timeout(Some(PROBE_TIMEOUT));

    stream
        .write_all(line)
        .and_then(|()| stream.flush())
        .map_err(|error| {
            CliError::internal(format!("cannot send the request to the runtime: {error}"))
        })?;
    // K16: keep the write half open until the result arrives. Moving the
    // stream into the reader does not shut it down; the runtime treats even a
    // half-close as "client disconnected".
    let mut reader = BufReader::new(stream);
    loop {
        let mut reply = String::new();
        let read = reader.read_line(&mut reply).map_err(|error| {
            CliError::internal(format!("cannot read the runtime's reply: {error}"))
        })?;
        if read == 0 {
            return Err(CliError::internal(
                "the runtime closed the connection before sending a result",
            ));
        }
        let frame: Value = serde_json::from_str(reply.trim_end()).map_err(|error| {
            CliError::internal(format!("the runtime sent a line that is not JSON: {error}"))
        })?;
        let id = frame.get("id").and_then(Value::as_str);
        if let Some(event) = frame.get("event") {
            // Events always belong to this request; a missing or different id
            // is a protocol violation, not something to print.
            if id != Some(request.id.as_str()) {
                return Err(CliError::internal(format!(
                    "the runtime sent an event for a different request id (expected {}, got {})",
                    request.id,
                    id.unwrap_or("null")
                )));
            }
            let kind = serde_json::from_value::<EventKind>(event.clone()).map_err(|error| {
                CliError::internal(format!("the runtime sent an unknown event kind: {error}"))
            })?;
            // K16: exactly one of `data` (valid UTF-8) or `data_b64` (raw
            // bytes). Both, neither, a non-string value or bad base64 is a
            // protocol error, not something to print.
            let data = frame.get("data").filter(|value| !value.is_null());
            let data_b64 = frame.get("data_b64").filter(|value| !value.is_null());
            let bytes = match (data, data_b64) {
                (Some(Value::String(text)), None) => text.as_bytes().to_vec(),
                (None, Some(Value::String(text))) => sysemble_api::base64_decode(text)
                    .map_err(|error| CliError::internal(format!("invalid `data_b64`: {error}")))?,
                _ => {
                    return Err(CliError::internal(
                        "an event frame must have exactly one of string `data` or `data_b64`",
                    ))
                }
            };
            on_event(kind, &bytes);
            continue;
        }

        if frame.get("result").is_some() {
            if id != Some(request.id.as_str()) {
                return Err(CliError::internal(format!(
                    "the runtime replied for a different request id (expected {}, got {})",
                    request.id,
                    id.unwrap_or("null")
                )));
            }
            // Re-serialize into the result frame type so a malformed frame is
            // reported instead of silently accepted.
            let frame: ResultFrame = serde_json::from_value(frame).map_err(|error| {
                CliError::internal(format!(
                    "the runtime sent a malformed result frame: {error}"
                ))
            })?;
            return Ok(frame.result);
        }

        if let Some(error) = frame.get("error") {
            // `id: null` is how the runtime reports a request it could not parse
            // far enough; a non-null, different id belongs to someone else.
            if id.is_some() && id != Some(request.id.as_str()) {
                return Err(CliError::internal(format!(
                    "the runtime replied for a different request id (expected {}, got {})",
                    request.id,
                    id.unwrap_or("null")
                )));
            }
            let parsed = CliError::from_wire(error).map_err(|parse_error| {
                CliError::internal(format!(
                    "the runtime sent a malformed error object: {parse_error}"
                ))
            })?;
            return Err(parsed);
        }

        return Err(CliError::internal(
            "the runtime sent a frame with neither `event`, `result` nor `error`",
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_timeout_is_fifteen_seconds() {
        assert_eq!(DEFAULT_CONNECT_TIMEOUT, Duration::from_secs(15));
        assert_eq!(RETRY_INTERVAL, Duration::from_millis(100));
    }

    #[test]
    fn request_generated_by_the_client_has_no_actor() {
        // The client never calls `.with_actor`; serialize and check the shape.
        let value = serde_json::to_value(client_info()).unwrap();
        assert!(
            value.get("actor").is_none(),
            "actor must not be sent: {value}"
        );
        assert_eq!(value["cli"], VERSION);
    }
}
