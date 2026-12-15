//! The real driver: `sysemble-guest target …` run inside the virtual machine
//! that hosts the emulator (design 0008 §5.1).
//!
//! One call is: write the input file (if any) into the exchange directory,
//! run one subcommand, read the single line it printed, read back and check
//! the output file (if any), remove both files. The driver does not know
//! whether the machine is a workspace or the sealed checker; it needs a way
//! to run the tool there ([`ToolRunner`]) and the directory both sides see.

use std::time::Duration;

use serde_json::Value;
use sysemble_api::{PointerAction, POINTER_ACTIONS_MAX};

use super::change::{LinkChange, Probe};
use super::driver::{
    DownReport, DriverError, DriverErrorKind, ExecReport, Frame, LinkReport, Loaded, Login,
    LoginSecret, Moved, NetUp, NetUpReport, PointerReceipt, Probed, Saved, SerialChunk,
    StatusReport, StopReason, TargetDriver, TextBuffer, UpReport, DIFF_REPORT_MAX, KEYS_PER_CALL,
    KEY_GAP_MS, KEY_HOLD_MS, OUTPUT_MAX, POINTER_GAP_MS, SAVE_TIME_LIMIT, SERIAL_READ_MAX,
    SERIAL_WRITE_MAX,
};
use super::exchange::{png_dimensions, verified, Exchange};
use super::launch::{Instance, LaunchSpec};
use super::wire::{
    self, clean_chars, FRAME_MAX_BYTES, MESSAGE_MAX_CHARS, TEXTBUF_BYTES, TEXTBUF_COLS,
    TEXTBUF_ROWS,
};
use crate::exec::{CapturedOutput, ExecError};

/// One pointer action as the tool in the virtual machine reads it.
fn pointer_action_on_the_wire(action: &PointerAction) -> Value {
    match *action {
        PointerAction::Move { x, y } => serde_json::json!({"action": "move", "x": x, "y": y}),
        PointerAction::Press(button) => {
            serde_json::json!({"action": "press", "button": button.as_str()})
        }
        PointerAction::Release(button) => {
            serde_json::json!({"action": "release", "button": button.as_str()})
        }
        PointerAction::Click { x, y, button } => {
            serde_json::json!({"action": "click", "x": x, "y": y, "button": button.as_str()})
        }
        PointerAction::Scroll { lines } => serde_json::json!({"action": "scroll", "lines": lines}),
    }
}

/// Where the driver keeps the one target of a virtual machine.
pub const STATE_DIR: &str = "/var/tmp/sysemble-target";

/// The exchange directory: its name inside the shared control directory, and
/// where that is inside the virtual machine.
pub const EXCHANGE_NAME: &str = "target";
pub const GUEST_EXCHANGE_DIR: &str = "/run/sysemble/target";

/// How long each kind of call may take before the host gives up on it. The
/// tool has its own, shorter limits (20 s to start, 10 s to stop, a few
/// seconds for a lock); these only bound a tool that does not come back.
const START_TIMEOUT: Duration = Duration::from_secs(45);
/// Where a workspace keeps the directory it shares with the host.
const WORK_ROOT: &str = "/work";
/// `probe` looks at a few dozen paths; it has no reason to take long.
const PROBE_WAIT: Duration = Duration::from_secs(20);
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

/// Runs `sysemble-guest target <args…>` in the virtual machine and hands back
/// its exit code and standard output.
pub trait ToolRunner: Send + Sync {
    fn run(&self, args: &[String], timeout: Duration) -> Result<CapturedOutput, ExecError>;

    /// Run `sysemble-guest net <args…>` (design 0008 §8.4). A runner that
    /// only knows `target` cannot.
    fn run_net(&self, _args: &[String], _timeout: Duration) -> Result<CapturedOutput, ExecError> {
        Err(ExecError::Failed(
            "this runner cannot run the network subcommands".to_string(),
        ))
    }
}

/// How long `net up` and `net down` may take: a few `ip` commands, a module
/// or two loaded.
const NET_TIMEOUT: Duration = Duration::from_secs(30);

/// The driver that talks to the real tool.
pub struct GuestDriver {
    runner: Box<dyn ToolRunner>,
    exchange: Exchange,
    state_dir: String,
    remote_display: bool,
    /// Reach a peer target through this socket file in the workspace
    /// instead of an emulated target of the workspace (MP contract item
    /// 11, revision 2): the tool is told `--via` and no instance.
    via: Option<String>,
}

/// Removes an exchange file when the call is over, however it ends.
struct Leftover<'a> {
    exchange: &'a Exchange,
    name: String,
}

impl Drop for Leftover<'_> {
    fn drop(&mut self) {
        self.exchange.remove(&self.name);
    }
}

impl GuestDriver {
    pub fn new(runner: Box<dyn ToolRunner>, exchange: Exchange) -> Self {
        Self {
            runner,
            exchange,
            state_dir: STATE_DIR.to_string(),
            remote_display: false,
            via: None,
        }
    }

    /// Log in through the socket file `remote` in the workspace (a peer
    /// target's, forwarded there) rather than to a target of the
    /// workspace. Only `exec`, `put`, `get` and `sha256` are asked of it.
    pub fn with_via(mut self, remote: &str) -> Self {
        self.via = Some(remote.to_string());
        self
    }

    /// Have the emulator serve its remote display at a socket file in the
    /// state directory, on every start from now on (design 0023 §2). For
    /// the targets of a workspace; a sealed verifier's are started without.
    pub fn with_remote_display(mut self) -> Self {
        self.remote_display = true;
        self
    }

    /// Keep the target somewhere else than [`STATE_DIR`]. For tests that run
    /// the real tool on the machine the test itself runs on.
    pub fn with_state_dir(mut self, state_dir: &str) -> Self {
        self.state_dir = state_dir.to_string();
        self
    }

    fn leftover(&self, stem: &str) -> Leftover<'_> {
        Leftover {
            exchange: &self.exchange,
            name: Exchange::fresh_name(stem),
        }
    }

    /// Run one subcommand and return the object it printed.
    fn call(
        &self,
        subcommand: &str,
        instance: &Instance,
        extra: &[String],
        timeout: Duration,
    ) -> Result<Value, DriverError> {
        let mut args = vec![
            subcommand.to_string(),
            "--state-dir".to_string(),
            self.state_dir.clone(),
        ];
        match &self.via {
            Some(remote) => args.extend(["--via".to_string(), remote.clone()]),
            None => args.extend(["--instance".to_string(), instance.as_str().to_string()]),
        }
        args.extend_from_slice(extra);
        self.run_tool(subcommand, &args, timeout)
    }

    /// Run the tool with exactly `args` and read its one line of answer.
    fn run_tool(
        &self,
        subcommand: &str,
        args: &[String],
        timeout: Duration,
    ) -> Result<Value, DriverError> {
        self.answer(subcommand, self.runner.run(args, timeout))
    }

    /// Run `net <args…>` and read its one line of answer.
    fn run_net(&self, subcommand: &str, args: &[String]) -> Result<Value, DriverError> {
        self.answer(subcommand, self.runner.run_net(args, NET_TIMEOUT))
    }

    /// Read the one line of answer of a run.
    fn answer(
        &self,
        subcommand: &str,
        ran: Result<CapturedOutput, ExecError>,
    ) -> Result<Value, DriverError> {
        let output = ran.map_err(|error| match error {
            ExecError::Timeout => DriverError::new(
                DriverErrorKind::Timeout,
                format!("the target driver did not answer `{subcommand}` in time"),
            ),
            other => DriverError::new(
                DriverErrorKind::Unreachable,
                format!(
                    "the target driver could not be run: {}",
                    clean_chars(&other.to_string(), MESSAGE_MAX_CHARS)
                ),
            ),
        })?;
        wire::read_answer(output.exit_code, &output.stdout).map_err(|mut error| {
            // A tool that printed nothing was most likely never started (not
            // there, not executable, refused by `sudo`); say so, with the one
            // fact there is, rather than only "not one line".
            if error.kind == DriverErrorKind::Malformed
                && output.stdout.iter().all(u8::is_ascii_whitespace)
            {
                error.message = format!(
                    "the target driver printed nothing and ended with exit code {}; it may not have been started at all",
                    output.exit_code
                );
            }
            error
        })
    }

    fn started(&self, instance: &Instance, extra: &[String]) -> Result<UpReport, DriverError> {
        let mut extra = extra.to_vec();
        if self.remote_display {
            extra.push("--display-socket".to_string());
        }
        wire::up_report(self.call("up", instance, &extra, START_TIMEOUT)?)
    }
}

impl GuestDriver {
    fn write_login(&self, name: &str, login: &Login) -> Result<(), DriverError> {
        let mut object = serde_json::Map::new();
        object.insert("version".to_string(), serde_json::json!(1));
        object.insert("user".to_string(), serde_json::json!(login.user));
        match &login.secret {
            LoginSecret::Password(password) => {
                object.insert("password".to_string(), serde_json::json!(password));
            }
            LoginSecret::Key(path) => {
                object.insert("key".to_string(), serde_json::json!(path));
            }
        }
        let bytes = serde_json::to_vec(&serde_json::Value::Object(object))
            .map_err(|_| DriverError::malformed("the login cannot be written"))?;
        self.exchange.put_private(name, &bytes)
    }
}

impl TargetDriver for GuestDriver {
    fn up(&self, launch: &LaunchSpec) -> Result<UpReport, DriverError> {
        let input = self.leftover("launch");
        let text = serde_json::to_vec(launch)
            .map_err(|_| DriverError::malformed("the launch description cannot be written"))?;
        self.exchange.put(&input.name, &text)?;
        self.started(
            &launch.instance,
            &[
                "--launch".to_string(),
                self.exchange.guest_path(&input.name),
            ],
        )
    }

    fn resume(&self, instance: &Instance) -> Result<UpReport, DriverError> {
        self.started(instance, &["--resume".to_string()])
    }

    fn display_socket(&self) -> Option<String> {
        self.remote_display
            .then(|| format!("{}/display.sock", self.state_dir))
    }

    fn status(&self, instance: &Instance) -> Result<StatusReport, DriverError> {
        wire::status_report(self.call("status", instance, &[], CALL_TIMEOUT)?)
    }

    fn down(
        &self,
        instance: &Instance,
        keep: bool,
        reason: StopReason,
    ) -> Result<DownReport, DriverError> {
        let mut extra = Vec::new();
        if keep {
            extra.push("--keep".to_string());
        }
        extra.push("--reason".to_string());
        extra.push(reason.as_str().to_string());
        wire::down_report(self.call("down", instance, &extra, STOP_TIMEOUT)?, keep)
    }

    fn serial(
        &self,
        instance: &Instance,
        since: u64,
        max_bytes: u64,
    ) -> Result<SerialChunk, DriverError> {
        let max_bytes = max_bytes.min(SERIAL_READ_MAX);
        let output = self.leftover("serial");
        let value = self.call(
            "serial",
            instance,
            &[
                "--since".to_string(),
                since.to_string(),
                "--max-bytes".to_string(),
                max_bytes.to_string(),
                "--out".to_string(),
                self.exchange.guest_path(&output.name),
            ],
            CALL_TIMEOUT,
        )?;
        let header = wire::serial_header(value, since, max_bytes)?;
        let bytes = verified(
            self.exchange.take(&output.name, max_bytes)?,
            header.bytes,
            &header.sha256,
        )?;
        Ok(SerialChunk {
            boot: header.boot,
            since: header.since,
            next: header.next,
            size: header.size,
            bytes,
        })
    }

    fn frame(&self, instance: &Instance) -> Result<Frame, DriverError> {
        let output = self.leftover("frame");
        let value = self.call(
            "frame",
            instance,
            &["--out".to_string(), self.exchange.guest_path(&output.name)],
            CALL_TIMEOUT,
        )?;
        let header = wire::frame_header(value)?;
        let png = verified(
            self.exchange.take(&output.name, FRAME_MAX_BYTES)?,
            header.bytes,
            &header.sha256,
        )?;
        // The size the driver reported has to be the size the file says it
        // has, before anything decodes the picture.
        if png_dimensions(&png) != Some((header.width, header.height)) {
            return Err(DriverError::malformed(
                "the frame is not a PNG of the reported size",
            ));
        }
        Ok(Frame {
            width: header.width,
            height: header.height,
            sha256: header.sha256,
            taken_at: header.taken_at,
            png,
        })
    }

    fn textbuf(&self, instance: &Instance) -> Result<TextBuffer, DriverError> {
        let output = self.leftover("textbuf");
        let value = self.call(
            "textbuf",
            instance,
            &["--out".to_string(), self.exchange.guest_path(&output.name)],
            CALL_TIMEOUT,
        )?;
        let header = wire::textbuf_header(value)?;
        let cells = verified(
            self.exchange.take(&output.name, TEXTBUF_BYTES)?,
            TEXTBUF_BYTES,
            &header.sha256,
        )?;
        Ok(TextBuffer {
            cols: TEXTBUF_COLS,
            rows: TEXTBUF_ROWS,
            taken_at: header.taken_at,
            cells,
        })
    }

    fn keys(&self, instance: &Instance, keys: &[Vec<String>]) -> Result<u32, DriverError> {
        if keys.len() > KEYS_PER_CALL {
            return Err(DriverError::new(
                DriverErrorKind::Usage,
                format!("at most {KEYS_PER_CALL} keys go in one call"),
            ));
        }
        let input = self.leftover("keys");
        let text = serde_json::to_vec(keys)
            .map_err(|_| DriverError::malformed("the keys cannot be written"))?;
        self.exchange.put(&input.name, &text)?;
        let value = self.call(
            "keys",
            instance,
            &[
                "--from".to_string(),
                self.exchange.guest_path(&input.name),
                "--gap-ms".to_string(),
                KEY_GAP_MS.to_string(),
                "--hold-ms".to_string(),
                KEY_HOLD_MS.to_string(),
            ],
            CALL_TIMEOUT,
        )?;
        wire::keys_sent(value, keys.len())
    }

    fn pointer(
        &self,
        instance: &Instance,
        actions: &[PointerAction],
    ) -> Result<PointerReceipt, DriverError> {
        if actions.len() > POINTER_ACTIONS_MAX {
            return Err(DriverError::new(
                DriverErrorKind::Usage,
                format!("at most {POINTER_ACTIONS_MAX} pointer actions go in one call"),
            ));
        }
        let wire: Vec<Value> = actions.iter().map(pointer_action_on_the_wire).collect();
        let input = self.leftover("pointer");
        let text = serde_json::to_vec(&wire)
            .map_err(|_| DriverError::malformed("the pointer actions cannot be written"))?;
        self.exchange.put(&input.name, &text)?;
        let value = self.call(
            "pointer",
            instance,
            &[
                "--from".to_string(),
                self.exchange.guest_path(&input.name),
                "--gap-ms".to_string(),
                POINTER_GAP_MS.to_string(),
            ],
            CALL_TIMEOUT,
        )?;
        wire::pointer_sent(value, actions.len())
    }

    fn serial_write(&self, instance: &Instance, bytes: &[u8]) -> Result<u64, DriverError> {
        if bytes.len() > SERIAL_WRITE_MAX {
            return Err(DriverError::new(
                DriverErrorKind::Usage,
                format!("at most {SERIAL_WRITE_MAX} bytes go in one call"),
            ));
        }
        let input = self.leftover("serial-in");
        self.exchange.put(&input.name, bytes)?;
        let value = self.call(
            "serial-write",
            instance,
            &["--from".to_string(), self.exchange.guest_path(&input.name)],
            CALL_TIMEOUT,
        )?;
        wire::serial_written(value, bytes.len())
    }

    fn exec(
        &self,
        instance: &Instance,
        login: &Login,
        command: &str,
        timeout: Duration,
    ) -> Result<ExecReport, DriverError> {
        let login_file = self.leftover("login");
        let command_file = self.leftover("command");
        let stdout_file = self.leftover("stdout");
        let stderr_file = self.leftover("stderr");
        self.write_login(&login_file.name, login)?;
        self.exchange.put(&command_file.name, command.as_bytes())?;
        let value = self.call(
            "exec",
            instance,
            &[
                "--login".to_string(),
                self.exchange.guest_path(&login_file.name),
                "--timeout-s".to_string(),
                timeout.as_secs().to_string(),
                "--command".to_string(),
                self.exchange.guest_path(&command_file.name),
                "--stdout".to_string(),
                self.exchange.guest_path(&stdout_file.name),
                "--stderr".to_string(),
                self.exchange.guest_path(&stderr_file.name),
            ],
            timeout + Duration::from_secs(30),
        )?;
        let mut report = wire::exec_report(value, timeout)?;
        report.stdout = verified(
            self.exchange.take(&stdout_file.name, OUTPUT_MAX)?,
            report.stdout_bytes,
            &report.stdout_sha256,
        )?;
        report.stderr = verified(
            self.exchange.take(&stderr_file.name, OUTPUT_MAX)?,
            report.stderr_bytes,
            &report.stderr_sha256,
        )?;
        Ok(report)
    }

    fn put(
        &self,
        instance: &Instance,
        login: &Login,
        from_guest_path: &str,
        to: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        let login_file = self.leftover("login");
        self.write_login(&login_file.name, login)?;
        let value = self.call(
            "put",
            instance,
            &[
                "--login".to_string(),
                self.exchange.guest_path(&login_file.name),
                "--timeout-s".to_string(),
                timeout.as_secs().to_string(),
                "--from".to_string(),
                from_guest_path.to_string(),
                "--to".to_string(),
                to.to_string(),
            ],
            timeout + Duration::from_secs(30),
        )?;
        wire::moved(value)
    }

    fn get(
        &self,
        instance: &Instance,
        login: &Login,
        from: &str,
        to_guest_path: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        let login_file = self.leftover("login");
        self.write_login(&login_file.name, login)?;
        let value = self.call(
            "get",
            instance,
            &[
                "--login".to_string(),
                self.exchange.guest_path(&login_file.name),
                "--timeout-s".to_string(),
                timeout.as_secs().to_string(),
                "--from".to_string(),
                from.to_string(),
                "--to".to_string(),
                to_guest_path.to_string(),
            ],
            timeout + Duration::from_secs(30),
        )?;
        wire::moved(value)
    }

    fn outbox(&self) -> Result<(String, String), DriverError> {
        let name = Exchange::fresh_name("out");
        let path = self.exchange.guest_path(&name);
        Ok((name, path))
    }

    fn take_out(&self, name: &str, max: u64) -> Result<Vec<u8>, DriverError> {
        self.exchange.take(name, max)
    }

    fn file_sha256(
        &self,
        instance: &Instance,
        login: &Login,
        path: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        let login_file = self.leftover("login");
        self.write_login(&login_file.name, login)?;
        let value = self.call(
            "sha256",
            instance,
            &[
                "--login".to_string(),
                self.exchange.guest_path(&login_file.name),
                "--timeout-s".to_string(),
                timeout.as_secs().to_string(),
                "--path".to_string(),
                path.to_string(),
            ],
            timeout + Duration::from_secs(30),
        )?;
        wire::moved(value)
    }

    fn probe(&self, files: &[String]) -> Result<Vec<Probed>, DriverError> {
        let mut args = vec![
            "probe".to_string(),
            "--work-root".to_string(),
            WORK_ROOT.to_string(),
        ];
        for file in files {
            args.push("--file".to_string());
            args.push(file.clone());
        }
        wire::probed(self.run_tool("probe", &args, PROBE_WAIT)?, files)
    }

    fn save(&self, instance: &Instance) -> Result<Saved, DriverError> {
        wire::saved(self.call("save", instance, &save_limit(), SAVE_WAIT)?)
    }

    fn load(&self, instance: &Instance, id: &str) -> Result<Loaded, DriverError> {
        let mut extra = vec!["--id".to_string(), id.to_string()];
        extra.extend(save_limit());
        wire::loaded(self.call("load", instance, &extra, SAVE_WAIT)?, id)
    }

    fn diff(
        &self,
        instance: &Instance,
        from: &str,
        to: Option<&str>,
    ) -> Result<serde_json::Value, DriverError> {
        let output = self.leftover("diff");
        let mut extra = vec!["--from".to_string(), from.to_string()];
        if let Some(to) = to {
            extra.push("--to".to_string());
            extra.push(to.to_string());
        }
        extra.extend(save_limit());
        extra.push("--out".to_string());
        extra.push(self.exchange.guest_path(&output.name));
        let header = wire::diff_header(self.call("diff", instance, &extra, SAVE_WAIT)?)?;
        let bytes = verified(
            self.exchange.take(&output.name, DIFF_REPORT_MAX)?,
            header.bytes,
            &header.sha256,
        )?;
        wire::diff_report(&bytes, from, to)
    }

    fn net_up(&self, net: &NetUp) -> Result<NetUpReport, DriverError> {
        let mut args = vec![
            "up".to_string(),
            "--id".to_string(),
            net.id.to_string(),
            "--subnet".to_string(),
            net.subnet.to_string(),
        ];
        if net.attach {
            args.push("--attach".to_string());
        }
        wire::net_up_report(self.run_net("net up", &args)?, net)
    }

    fn link(
        &self,
        instance: &Instance,
        nic: u8,
        change: &LinkChange,
    ) -> Result<LinkReport, DriverError> {
        let mut extra = vec!["--nic".to_string(), nic.to_string()];
        match change {
            LinkChange::Set(conditions) => {
                let set = serde_json::json!({
                    "delay_ms": conditions.delay_ms.unwrap_or(0),
                    "jitter_ms": conditions.jitter_ms.unwrap_or(0),
                    "loss_pct": conditions.loss_pct.unwrap_or_default(),
                    "direction": conditions.direction.unwrap_or_default(),
                });
                extra.push("--set".to_string());
                extra.push(set.to_string());
            }
            LinkChange::Clear => extra.push("--clear".to_string()),
            LinkChange::Unplug => extra.push("--unplug".to_string()),
            LinkChange::Plug => extra.push("--plug".to_string()),
        }
        wire::link_report(
            self.call("link", instance, &extra, CALL_TIMEOUT)?,
            nic,
            change,
        )
    }

    fn disk_error(&self, instance: &Instance, disk: u32, on: bool) -> Result<bool, DriverError> {
        let extra = [
            "--disk".to_string(),
            disk.to_string(),
            if on { "--on" } else { "--off" }.to_string(),
        ];
        wire::disk_error_report(
            self.call("disk-error", instance, &extra, CALL_TIMEOUT)?,
            disk,
            on,
        )
    }

    fn balloon(&self, instance: &Instance, mb: Option<u64>) -> Result<u64, DriverError> {
        let extra = match mb {
            Some(mb) => vec!["--mb".to_string(), mb.to_string()],
            None => vec!["--query".to_string()],
        };
        wire::balloon_report(self.call("balloon", instance, &extra, CALL_TIMEOUT)?)
    }

    fn clock(&self, instance: &Instance, offset_ms: i64) -> Result<i64, DriverError> {
        let extra = ["--offset-ms".to_string(), offset_ms.to_string()];
        wire::clock_report(
            self.call("clock", instance, &extra, CALL_TIMEOUT)?,
            offset_ms,
        )
    }

    fn net_probe(
        &self,
        id: u8,
        address: std::net::Ipv4Addr,
        port: u16,
        timeout: Duration,
    ) -> Result<Probe, DriverError> {
        let args = [
            "probe".to_string(),
            "--id".to_string(),
            id.to_string(),
            "--address".to_string(),
            address.to_string(),
            "--port".to_string(),
            port.to_string(),
            "--timeout-ms".to_string(),
            timeout.as_millis().to_string(),
        ];
        wire::probe_report(self.run_net("net probe", &args)?, timeout)
    }

    fn net_down(&self, id: u8) -> Result<(), DriverError> {
        self.run_net(
            "net down",
            &["down".to_string(), "--id".to_string(), id.to_string()],
        )
        .map(|_| ())
    }
}

/// How long the host waits for `save`, `load` and `diff`: the limit the
/// tool is given and a margin for it to tidy up and answer.
const SAVE_WAIT: Duration = Duration::from_secs(SAVE_TIME_LIMIT.as_secs() + 30);

fn save_limit() -> [String; 2] {
    [
        "--timeout-s".to_string(),
        SAVE_TIME_LIMIT.as_secs().to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::exchange::tests::Home;
    use crate::target::launch::{in_workspace, translate};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use sysemble_api::TargetDefinition;

    const TIME: &str = "2026-12-04T06:00:00.000Z";

    fn sha(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 2, 0, 0, 0, 1, 2, 3, 4]);
        bytes
    }

    type Answer =
        Box<dyn Fn(&[String], &PathBuf) -> Result<CapturedOutput, ExecError> + Send + Sync>;

    /// Plays the tool: sees the arguments, can read and write the exchange
    /// directory as the "guest" would, and prints an answer.
    struct Scripted {
        shared: PathBuf,
        answer: Answer,
        seen: Arc<Mutex<Vec<Vec<String>>>>,
    }

    impl ToolRunner for Scripted {
        fn run(&self, args: &[String], _timeout: Duration) -> Result<CapturedOutput, ExecError> {
            self.seen.lock().unwrap().push(args.to_vec());
            (self.answer)(args, &self.shared)
        }
    }

    fn printed(exit_code: i32, value: serde_json::Value) -> Result<CapturedOutput, ExecError> {
        Ok(CapturedOutput {
            exit_code,
            stdout: format!("{value}\n").into_bytes(),
        })
    }

    /// The host-side path of the file an argument such as `--out` names.
    fn shared_file(args: &[String], flag: &str, shared: &Path) -> PathBuf {
        let at = args.iter().position(|arg| arg == flag).expect(flag);
        let guest = &args[at + 1];
        let name = guest
            .strip_prefix("/run/sysemble/target/")
            .expect("a path in the exchange directory");
        shared.join(name)
    }

    fn scripted(home: &Home, answer: Answer) -> (GuestDriver, Arc<Mutex<Vec<Vec<String>>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let runner = Scripted {
            shared: home.shared(),
            answer,
            seen: seen.clone(),
        };
        (GuestDriver::new(Box::new(runner), home.exchange()), seen)
    }

    fn leftovers(home: &Home) -> Vec<String> {
        fs::read_dir(home.shared())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn id() -> Instance {
        Instance::parse("5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f").unwrap()
    }

    fn launch() -> LaunchSpec {
        let definition: TargetDefinition = serde_json::from_value(json!({
            "apiVersion": "sysemble.dev/target/v1", "image": "out/disk.img", "arch": "x86_64"
        }))
        .unwrap();
        translate(
            &definition,
            &id(),
            &in_workspace,
            &crate::target::launch::Seat::lone(&definition, 0),
        )
    }

    fn up_answer() -> serde_json::Value {
        json!({
            "state": "running", "boot": 1, "pid": 4242, "started_at": TIME,
            "emulator": {"binary": "/usr/bin/qemu-system-x86_64", "version": "10.0.13",
                         "machine": "q35", "accel": "tcg", "argv": ["qemu-system-x86_64"]},
            "ssh_port": null
        })
    }

    #[test]
    fn up_hands_over_the_launch_description_and_cleans_up() {
        let home = Home::new("guest-up");
        let (driver, seen) = scripted(
            &home,
            Box::new(|args, shared| {
                let handed: LaunchSpec = serde_json::from_slice(
                    &fs::read(shared_file(args, "--launch", shared)).unwrap(),
                )
                .unwrap();
                assert_eq!(handed.main.path, "/work/out/disk.img");
                printed(0, up_answer())
            }),
        );
        let report = driver.up(&launch()).unwrap();
        assert_eq!((report.boot, report.pid), (1, 4242));
        let args = seen.lock().unwrap()[0].clone();
        assert_eq!(
            &args[..5],
            ["up", "--state-dir", STATE_DIR, "--instance", id().as_str()]
        );
        assert_eq!(args[5], "--launch");
        assert!(leftovers(&home).is_empty(), "{:?}", leftovers(&home));

        let (driver, seen) = driver_resume(&home);
        assert_eq!(driver.resume(&id()).unwrap().boot, 1);
        assert_eq!(seen.lock().unwrap()[0].last().unwrap(), "--resume");
    }

    fn driver_resume(home: &Home) -> (GuestDriver, Arc<Mutex<Vec<Vec<String>>>>) {
        scripted(home, Box::new(|_, _| printed(0, up_answer())))
    }

    #[test]
    fn errors_of_the_tool_come_through_with_their_kind() {
        let home = Home::new("guest-errors");
        let (driver, _) = scripted(
            &home,
            Box::new(|_, _| {
                printed(
                    28,
                    json!({"error": {"code": "start_failed", "message": "the emulator exited",
                                     "stderr_tail": ["could not bind 2222"]}}),
                )
            }),
        );
        let error = driver.up(&launch()).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::StartFailed);
        assert_eq!(error.stderr_tail, ["could not bind 2222"]);
        assert!(
            leftovers(&home).is_empty(),
            "the input is removed on failure too"
        );
    }

    #[test]
    fn a_tool_that_cannot_be_run_or_does_not_come_back_is_told_apart() {
        let home = Home::new("guest-unreachable");
        let (gone, _) = scripted(
            &home,
            Box::new(|_, _| Err(ExecError::GuestUnreachable("no route\u{7}".to_string()))),
        );
        let error = gone.status(&id()).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Unreachable);
        assert!(
            !error.message.chars().any(char::is_control),
            "{}",
            error.message
        );
        let (slow, _) = scripted(&home, Box::new(|_, _| Err(ExecError::Timeout)));
        assert_eq!(
            slow.status(&id()).unwrap_err().kind,
            DriverErrorKind::Timeout
        );
        let (odd, _) = scripted(
            &home,
            Box::new(|_, _| {
                Ok(CapturedOutput {
                    exit_code: 0,
                    stdout: b"Welcome to the machine\n{\"state\":\"absent\"}\n".to_vec(),
                })
            }),
        );
        let error = odd.status(&id()).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Malformed);
        assert!(!error.message.contains("Welcome"), "{}", error.message);
        // Not started at all (not executable, refused by `sudo`): nothing on
        // standard output, and an exit code that is the only clue there is.
        let (unstarted, _) = scripted(
            &home,
            Box::new(|_, _| {
                Ok(CapturedOutput {
                    exit_code: 126,
                    stdout: Vec::new(),
                })
            }),
        );
        let error = unstarted.status(&id()).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Malformed);
        assert!(error.message.contains("exit code 126"), "{}", error.message);
        assert!(
            error.message.contains("not have been started"),
            "{}",
            error.message
        );
    }

    #[test]
    fn status_and_down_pass_their_options() {
        let home = Home::new("guest-down");
        let (driver, seen) = scripted(
            &home,
            Box::new(|args, _| match args[0].as_str() {
                "status" => printed(0, json!({"state": "absent"})),
                _ if args.contains(&"--keep".to_string()) => printed(
                    0,
                    json!({"state": "stopped", "was": "running",
                           "exit": {"code": null, "signal": 9, "by": "cut"}}),
                ),
                _ => printed(
                    0,
                    json!({"state": "absent", "was": "stopped", "exit": null}),
                ),
            }),
        );
        assert_eq!(driver.status(&id()).unwrap(), StatusReport::Absent);
        let kept = driver.down(&id(), true, StopReason::Cut).unwrap();
        assert!(!kept.now_absent);
        let gone = driver.down(&id(), false, StopReason::Down).unwrap();
        assert!(gone.now_absent);
        let seen = seen.lock().unwrap();
        assert_eq!(&seen[1][5..], ["--keep", "--reason", "cut"]);
        assert_eq!(&seen[2][5..], ["--reason", "down"]);
    }

    #[test]
    fn serial_bytes_are_read_back_checked_and_removed() {
        let home = Home::new("guest-serial");
        let (driver, seen) = scripted(
            &home,
            Box::new(|args, shared| {
                let bytes = b"login: ";
                fs::write(shared_file(args, "--out", shared), bytes).unwrap();
                printed(
                    0,
                    json!({"boot": 2, "since": 100, "next": 107, "size": 107,
                           "bytes": 7, "sha256": sha(bytes)}),
                )
            }),
        );
        let chunk = driver.serial(&id(), 100, 1 << 20).unwrap();
        assert_eq!(
            (chunk.boot, chunk.next, chunk.bytes.as_slice()),
            (2, 107, &b"login: "[..])
        );
        let args = seen.lock().unwrap()[0].clone();
        assert_eq!(&args[5..9], ["--since", "100", "--max-bytes", "1048576"]);
        assert!(leftovers(&home).is_empty());
    }

    #[test]
    fn an_output_that_is_not_what_was_described_is_refused() {
        let home = Home::new("guest-swapped");
        // The digest is of other bytes than those in the file.
        let (driver, _) = scripted(
            &home,
            Box::new(|args, shared| {
                fs::write(shared_file(args, "--out", shared), b"swapped").unwrap();
                printed(
                    0,
                    json!({"boot": 1, "since": 0, "next": 7, "size": 7,
                           "bytes": 7, "sha256": sha(b"login: ")}),
                )
            }),
        );
        assert_eq!(
            driver.serial(&id(), 0, 100).unwrap_err().kind,
            DriverErrorKind::Malformed
        );
        assert!(leftovers(&home).is_empty());

        // The output is a link to a file of the host.
        let secret = home.0.join("secret");
        fs::write(&secret, b"host secret").unwrap();
        let target = secret.clone();
        let (driver, _) = scripted(
            &home,
            Box::new(move |args, shared| {
                std::os::unix::fs::symlink(&target, shared_file(args, "--out", shared)).unwrap();
                printed(
                    0,
                    json!({"boot": 1, "since": 0, "next": 11, "size": 11,
                           "bytes": 11, "sha256": sha(b"host secret")}),
                )
            }),
        );
        assert_eq!(
            driver.serial(&id(), 0, 100).unwrap_err().kind,
            DriverErrorKind::Malformed
        );
        assert_eq!(fs::read(&secret).unwrap(), b"host secret");

        // No output file at all.
        let (driver, _) = scripted(
            &home,
            Box::new(|_, _| {
                printed(
                    0,
                    json!({"boot": 1, "since": 0, "next": 1, "size": 1, "bytes": 1, "sha256": sha(b"x")}),
                )
            }),
        );
        assert_eq!(
            driver.serial(&id(), 0, 100).unwrap_err().kind,
            DriverErrorKind::Malformed
        );
    }

    #[test]
    fn a_frame_has_to_be_a_png_of_the_size_it_claims() {
        let home = Home::new("guest-frame");
        let (driver, _) = scripted(
            &home,
            Box::new(|args, shared| {
                let picture = png(720, 400);
                fs::write(shared_file(args, "--out", shared), &picture).unwrap();
                printed(
                    0,
                    json!({"width": 720, "height": 400, "bytes": picture.len(),
                           "sha256": sha(&picture), "taken_at": TIME}),
                )
            }),
        );
        let frame = driver.frame(&id()).unwrap();
        assert_eq!((frame.width, frame.height), (720, 400));
        assert_eq!(frame.sha256, sha(&frame.png));

        let (lying, _) = driver_frame(&home, png(640, 480), 720, 400);
        assert_eq!(
            lying.frame(&id()).unwrap_err().kind,
            DriverErrorKind::Malformed
        );
        let (not_png, _) =
            driver_frame(&home, b"P6\n720 400\n255\n............".to_vec(), 720, 400);
        assert_eq!(
            not_png.frame(&id()).unwrap_err().kind,
            DriverErrorKind::Malformed
        );
        assert!(leftovers(&home).is_empty());
    }

    fn driver_frame(
        home: &Home,
        picture: Vec<u8>,
        width: u32,
        height: u32,
    ) -> (GuestDriver, Arc<Mutex<Vec<Vec<String>>>>) {
        scripted(
            home,
            Box::new(move |args, shared| {
                fs::write(shared_file(args, "--out", shared), &picture).unwrap();
                printed(
                    0,
                    json!({"width": width, "height": height, "bytes": picture.len(),
                           "sha256": sha(&picture), "taken_at": TIME}),
                )
            }),
        )
    }

    #[test]
    fn the_text_buffer_is_exactly_four_thousand_bytes() {
        let home = Home::new("guest-textbuf");
        let (driver, _) = scripted(
            &home,
            Box::new(|args, shared| {
                let cells = vec![b' '; 4000];
                fs::write(shared_file(args, "--out", shared), &cells).unwrap();
                printed(
                    0,
                    json!({"cols": 80, "rows": 25, "bytes": 4000, "sha256": sha(&cells), "taken_at": TIME}),
                )
            }),
        );
        assert_eq!(driver.textbuf(&id()).unwrap().cells.len(), 4000);
        let (short, _) = driver_short_textbuf(&home);
        assert_eq!(
            short.textbuf(&id()).unwrap_err().kind,
            DriverErrorKind::Malformed
        );
        let (arm, _) = scripted(
            &home,
            Box::new(|_, _| {
                printed(
                    25,
                    json!({"error": {"code": "unsupported", "message": "no text buffer"}}),
                )
            }),
        );
        assert_eq!(
            arm.textbuf(&id()).unwrap_err().kind,
            DriverErrorKind::Unsupported
        );
    }

    fn driver_short_textbuf(home: &Home) -> (GuestDriver, Arc<Mutex<Vec<Vec<String>>>>) {
        scripted(
            home,
            Box::new(|args, shared| {
                let cells = vec![b' '; 3999];
                fs::write(shared_file(args, "--out", shared), &cells).unwrap();
                printed(
                    0,
                    json!({"cols": 80, "rows": 25, "bytes": 4000, "sha256": sha(&cells), "taken_at": TIME}),
                )
            }),
        )
    }

    #[test]
    fn keys_and_serial_input_are_handed_over_as_files() {
        let home = Home::new("guest-input");
        let (driver, seen) = scripted(
            &home,
            Box::new(|args, shared| {
                let handed = fs::read(shared_file(args, "--from", shared)).unwrap();
                match args[0].as_str() {
                    "keys" => {
                        let keys: Vec<Vec<String>> = serde_json::from_slice(&handed).unwrap();
                        assert_eq!(keys, [vec!["shift", "a"], vec!["ret"]]);
                        printed(0, json!({"sent": 2}))
                    }
                    _ => {
                        assert_eq!(handed, b"root\n");
                        printed(0, json!({"bytes": 5}))
                    }
                }
            }),
        );
        let keys = vec![
            vec!["shift".to_string(), "a".to_string()],
            vec!["ret".to_string()],
        ];
        assert_eq!(driver.keys(&id(), &keys).unwrap(), 2);
        assert_eq!(driver.serial_write(&id(), b"root\n").unwrap(), 5);
        let seen = seen.lock().unwrap();
        assert_eq!(&seen[0][7..], ["--gap-ms", "50", "--hold-ms", "50"]);
        assert!(leftovers(&home).is_empty());
        drop(seen);

        // Too much for one call never reaches the tool.
        let too_many = vec![vec!["a".to_string()]; KEYS_PER_CALL + 1];
        assert_eq!(
            driver.keys(&id(), &too_many).unwrap_err().kind,
            DriverErrorKind::Usage
        );
        assert_eq!(
            driver
                .serial_write(&id(), &vec![0u8; SERIAL_WRITE_MAX + 1])
                .unwrap_err()
                .kind,
            DriverErrorKind::Usage
        );
    }

    #[test]
    fn a_key_refused_part_way_says_how_many_went_out() {
        let home = Home::new("guest-keys-refused");
        let (driver, _) = scripted(
            &home,
            Box::new(|_, _| {
                printed(
                    20,
                    json!({"error": {"code": "invalid", "message": "key 2 is not a key", "sent": 1}}),
                )
            }),
        );
        let error = driver
            .keys(&id(), &[vec!["a".to_string()], vec!["nope".to_string()]])
            .unwrap_err();
        assert_eq!(
            (error.kind, error.sent),
            (DriverErrorKind::Invalid, Some(1))
        );
    }
    fn login() -> Login {
        Login {
            user: "dev".to_string(),
            secret: LoginSecret::Password("test-only".to_string()),
        }
    }

    #[test]
    fn exec_hands_over_a_private_login_and_reads_the_checked_outputs() {
        let home = Home::new("guest-exec");
        let (driver, seen) = scripted(
            &home,
            Box::new(|args, shared| {
                let login_path = shared_file(args, "--login", shared);
                let mode = fs::metadata(&login_path).unwrap().permissions().mode();
                assert_eq!(mode & 0o077, 0, "login note is not private: {mode:o}");
                assert_eq!(
                    fs::read(shared_file(args, "--command", shared)).unwrap(),
                    b"echo hi"
                );
                // The real tool removes the note after reading it; the host
                // must tolerate that.
                fs::remove_file(&login_path).unwrap();
                let out = b"hello\n";
                let err = b"oops\n";
                fs::write(shared_file(args, "--stdout", shared), out).unwrap();
                fs::write(shared_file(args, "--stderr", shared), err).unwrap();
                printed(
                    0,
                    json!({"exit_code": 3,
                           "stdout_bytes": out.len(), "stdout_sha256": sha(out), "stdout_dropped": 0,
                           "stderr_bytes": err.len(), "stderr_sha256": sha(err), "stderr_dropped": 0,
                           "duration_ms": 12}),
                )
            }),
        );
        let report = driver
            .exec(&id(), &login(), "echo hi", Duration::from_secs(2))
            .unwrap();
        assert_eq!(
            (
                report.exit_code,
                report.stdout.as_slice(),
                report.stderr.as_slice()
            ),
            (3, &b"hello\n"[..], &b"oops\n"[..])
        );
        let args = seen.lock().unwrap()[0].clone();
        assert_eq!(&args[..4], ["exec", "--state-dir", STATE_DIR, "--instance"]);
        assert!(args.iter().any(|arg| arg == "--login"));
        assert!(leftovers(&home).is_empty(), "{:?}", leftovers(&home));
    }

    #[test]
    fn exec_rejects_a_swapped_output_and_maps_refused() {
        let home = Home::new("guest-exec-bad");
        let (driver, _) = scripted(
            &home,
            Box::new(|args, shared| {
                let out = b"not what was reported";
                fs::write(shared_file(args, "--stdout", shared), out).unwrap();
                fs::write(shared_file(args, "--stderr", shared), b"").unwrap();
                printed(
                    0,
                    json!({"exit_code": 0,
                           "stdout_bytes": out.len(), "stdout_sha256": sha(b"other"), "stdout_dropped": 0,
                           "stderr_bytes": 0, "stderr_sha256": sha(b""), "stderr_dropped": 0,
                           "duration_ms": 1}),
                )
            }),
        );
        let error = driver
            .exec(&id(), &login(), "true", Duration::from_secs(2))
            .unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Malformed);
        assert!(leftovers(&home).is_empty());

        let (driver, _) = scripted(
            &home,
            Box::new(|_, _| {
                printed(
                    30,
                    json!({"error": {"code": "refused", "message": "cat failed"}}),
                )
            }),
        );
        let error = driver
            .exec(&id(), &login(), "true", Duration::from_secs(2))
            .unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Refused);
    }

    #[test]
    fn put_get_and_sha_pass_their_arguments_and_clean_up_the_login() {
        let home = Home::new("guest-copy");
        let (driver, seen) = scripted(
            &home,
            Box::new(|_args, _| printed(0, json!({"bytes": 4, "sha256": sha(b"data")}))),
        );
        let moved = driver
            .put(
                &id(),
                &login(),
                "/work/src",
                "/tmp/dst",
                Duration::from_secs(2),
            )
            .unwrap();
        assert_eq!(moved.bytes, 4);
        assert!(leftovers(&home).is_empty());
        let args = seen.lock().unwrap()[0].clone();
        assert_eq!(&args[..3], ["put", "--state-dir", STATE_DIR]);
        assert!(args.windows(2).any(|pair| pair == ["--from", "/work/src"]));
        assert!(args.windows(2).any(|pair| pair == ["--to", "/tmp/dst"]));
    }

    #[test]
    fn save_and_load_pass_their_arguments_and_the_kinds_of_refusal_come_through() {
        let home = Home::new("guest-save");
        let (driver, seen) = scripted(
            &home,
            Box::new(|args, _| match args[0].as_str() {
                "save" => printed(
                    0,
                    json!({"id": "t1", "boot": 2, "bytes": 5, "files": [
                        {"name": "overlay.qcow2", "bytes": 5, "sha256": sha(b"disk!")}]}),
                ),
                _ => printed(0, json!({"id": "t1", "files": 1, "bytes": 5})),
            }),
        );
        let saved = driver.save(&id()).unwrap();
        assert_eq!((saved.id.as_str(), saved.boot, saved.bytes), ("t1", 2, 5));
        let loaded = driver.load(&id(), "t1").unwrap();
        assert_eq!((loaded.files, loaded.bytes), (1, 5));
        // Asked for t2, answered about t1: not an answer to this call.
        assert_eq!(
            driver.load(&id(), "t2").unwrap_err().kind,
            DriverErrorKind::Malformed
        );
        let seen = seen.lock().unwrap().clone();
        assert_eq!(&seen[0][..3], ["save", "--state-dir", STATE_DIR]);
        assert!(seen[0]
            .windows(2)
            .any(|pair| pair == ["--timeout-s", "300"]));
        assert_eq!(seen[1][0], "load");
        assert!(seen[1].windows(2).any(|pair| pair == ["--id", "t1"]));

        for (exit, code, kind) in [
            (31, "no_space", DriverErrorKind::NoSpace),
            (32, "mismatch", DriverErrorKind::Mismatch),
            (23, "running", DriverErrorKind::Running),
            (21, "not_found", DriverErrorKind::NotFound),
        ] {
            let (driver, _) = scripted(
                &home,
                Box::new(move |_, _| {
                    printed(
                        exit,
                        json!({"error": {"code": code, "message": "said why"}}),
                    )
                }),
            );
            let error = driver.load(&id(), "t1").unwrap_err();
            assert_eq!(error.kind, kind);
            assert_eq!(error.message, "said why");
        }
    }

    fn diff_report_bytes(from: &str, to: serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "version": 1, "from": from, "to": to, "firmware_vars": null,
            "disks": [{"disk": "main", "partitions": [
                {"number": 1, "start_sector": 2048, "filesystem": "ext4", "system": true,
                 "report": {"files": {"added": [{"path": "/etc/new"}]}}}]}],
            "skipped": [], "timings_ms": {"total": 12}
        }))
        .unwrap()
    }

    #[test]
    fn diff_reads_back_the_report_it_was_told_about_and_removes_it() {
        let home = Home::new("guest-diff");
        let (driver, seen) = scripted(
            &home,
            Box::new(|args, shared| {
                let to = args
                    .iter()
                    .position(|arg| arg == "--to")
                    .map(|at| json!(args[at + 1]))
                    .unwrap_or(serde_json::Value::Null);
                let bytes = diff_report_bytes("t1", to);
                fs::write(shared_file(args, "--out", shared), &bytes).unwrap();
                printed(
                    0,
                    json!({"bytes": bytes.len(), "sha256": sha(&bytes), "compared": 1, "skipped": 0}),
                )
            }),
        );
        let report = driver.diff(&id(), "t1", None).unwrap();
        assert!(report["to"].is_null());
        assert_eq!(
            report["disks"][0]["partitions"][0]["report"]["files"]["added"][0]["path"],
            "/etc/new"
        );
        let report = driver.diff(&id(), "t1", Some("t2")).unwrap();
        assert_eq!(report["to"], "t2");
        assert!(leftovers(&home).is_empty());
        let seen = seen.lock().unwrap().clone();
        assert_eq!(&seen[0][..3], ["diff", "--state-dir", STATE_DIR]);
        assert!(seen[0].windows(2).any(|pair| pair == ["--from", "t1"]));
        assert!(!seen[0].iter().any(|arg| arg == "--to"));
        assert!(seen[1].windows(2).any(|pair| pair == ["--to", "t2"]));
    }

    #[test]
    fn a_diff_report_that_is_not_the_one_described_is_refused() {
        let home = Home::new("guest-diff-bad");
        // The file is not what the answer says it is.
        let (driver, _) = scripted(
            &home,
            Box::new(|args, shared| {
                let bytes = diff_report_bytes("t1", serde_json::Value::Null);
                fs::write(shared_file(args, "--out", shared), &bytes).unwrap();
                printed(
                    0,
                    json!({"bytes": bytes.len(), "sha256": sha(b"another"), "compared": 1, "skipped": 0}),
                )
            }),
        );
        assert_eq!(
            driver.diff(&id(), "t1", None).unwrap_err().kind,
            DriverErrorKind::Malformed
        );
        assert!(leftovers(&home).is_empty());

        // A report about other save points than the ones asked for.
        let (driver, _) = scripted(
            &home,
            Box::new(|args, shared| {
                let bytes = diff_report_bytes("t9", serde_json::Value::Null);
                fs::write(shared_file(args, "--out", shared), &bytes).unwrap();
                printed(
                    0,
                    json!({"bytes": bytes.len(), "sha256": sha(&bytes), "compared": 1, "skipped": 0}),
                )
            }),
        );
        assert_eq!(
            driver.diff(&id(), "t1", None).unwrap_err().kind,
            DriverErrorKind::Malformed
        );

        // No file at all.
        let (driver, _) = scripted(
            &home,
            Box::new(|_, _| {
                printed(
                    0,
                    json!({"bytes": 10, "sha256": sha(b"x"), "compared": 0, "skipped": 0}),
                )
            }),
        );
        assert_eq!(
            driver.diff(&id(), "t1", None).unwrap_err().kind,
            DriverErrorKind::Malformed
        );
    }
}
