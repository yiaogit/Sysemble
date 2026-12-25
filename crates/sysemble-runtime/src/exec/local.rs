//! Test executor: runs real local subprocesses so process groups, watchdogs,
//! timeouts, two streams, exit codes and signal deaths behave like the guest.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use super::process;
use super::{
    CapturedOutput, ExecError, ExecRequest, ExecResult, Executor, FreezeSession, Step, StepResult,
    UnitLogPaths, UnitLogs, UnitSpec, UnitStatus, WorkspaceAccess,
};
use crate::server::event::EventSink;

#[derive(Debug)]
struct LocalUnit {
    child: Option<Child>,
    exit_code: Option<i32>,
    cancelled: bool,
}

pub struct LocalExecutor {
    units: Mutex<BTreeMap<String, LocalUnit>>,
    calls: Mutex<Vec<String>>,
    guest_tools: Mutex<BTreeMap<String, String>>,
}

impl Default for LocalExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalExecutor {
    pub fn new() -> Self {
        Self {
            units: Mutex::new(BTreeMap::new()),
            calls: Mutex::new(Vec::new()),
            guest_tools: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Simulate a reboot: guest `/run` is empty again.
    pub fn clear_guest_tools(&self) {
        self.guest_tools
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    pub fn deliveries(&self) -> usize {
        self.calls()
            .iter()
            .filter(|call| call.starts_with("deliver-tool copy"))
            .count()
    }
}

impl Executor for LocalExecutor {
    /// The "workspace" here is the host itself, so the sockets of each
    /// workspace go to a short private directory of their own (a socket path
    /// has to stay under the Unix limit, and tests run side by side).
    fn socket_dir(&self, access: &WorkspaceAccess) -> String {
        let digest = crate::oplog::sha256_hex(access.logs_dir.to_string_lossy().as_bytes());
        super::ssh::control_dir()
            .join(format!("g-{}", &digest[..8]))
            .to_string_lossy()
            .into_owned()
    }

    /// The "workspace" is this machine: the socket file is connected to
    /// directly.
    fn open_socket(
        &self,
        _access: &WorkspaceAccess,
        guest_path: &str,
    ) -> Result<super::SocketStream, ExecError> {
        let stream = std::os::unix::net::UnixStream::connect(guest_path).map_err(|error| {
            ExecError::Failed(format!("cannot connect to {guest_path}: {error}"))
        })?;
        let reader = stream
            .try_clone()
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        let writer = stream
            .try_clone()
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        Ok(super::SocketStream {
            reader: Box::new(reader),
            writer: Box::new(writer),
            close: Box::new(move || {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }),
        })
    }

    /// The workspace is the host itself, so its loopback is the host's: a
    /// listener on `local` that carries each connection there, until the
    /// file is removed.
    fn loopback_socket(
        &self,
        _access: &WorkspaceAccess,
        port: u16,
        local: &Path,
    ) -> Result<super::Forward, ExecError> {
        let failed = |error: std::io::Error| ExecError::Failed(error.to_string());
        let listener = UnixListener::bind(local).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(format!("loopback {port}"));
        let local = local.to_path_buf();
        std::thread::spawn(move || {
            while local.exists() {
                let Ok((mut near, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                std::thread::spawn(move || {
                    let _ = near.set_nonblocking(false);
                    let Ok(mut far) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
                        return;
                    };
                    let (Ok(mut near_in), Ok(mut far_in)) = (near.try_clone(), far.try_clone())
                    else {
                        return;
                    };
                    let up = std::thread::spawn(move || {
                        let _ = std::io::copy(&mut near_in, &mut far);
                        let _ = far.shutdown(std::net::Shutdown::Write);
                    });
                    let _ = std::io::copy(&mut far_in, &mut near);
                    let _ = near.shutdown(std::net::Shutdown::Write);
                    let _ = up.join();
                });
            }
        });
        Ok(super::Forward::standing())
    }

    /// A link at `remote` to the host socket stands in for the forward.
    fn forward_socket(
        &self,
        _access: &WorkspaceAccess,
        remote: &str,
        local: &Path,
    ) -> Result<super::Forward, ExecError> {
        let remote = Path::new(remote);
        if let Some(dir) = remote.parent() {
            super::ssh::ensure_private_directory(&super::ssh::control_dir())?;
            fs::create_dir_all(dir).map_err(|error| ExecError::Failed(error.to_string()))?;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        let _ = fs::remove_file(remote);
        std::os::unix::fs::symlink(local, remote).map_err(|error| {
            ExecError::Failed(format!("cannot forward {}: {error}", remote.display()))
        })?;
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(format!("forward {}", remote.display()));
        Ok(super::Forward::standing())
    }

    fn cancel_socket(
        &self,
        _access: &WorkspaceAccess,
        remote: &str,
        _local: &Path,
    ) -> Result<(), ExecError> {
        let _ = fs::remove_file(remote);
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(format!("cancel {remote}"));
        Ok(())
    }

    fn connect(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(format!("connect {}", access.name));
        Ok(())
    }

    fn exec(
        &self,
        _access: &WorkspaceAccess,
        request: &ExecRequest,
        events: &EventSink,
    ) -> Result<ExecResult, ExecError> {
        let started = std::time::Instant::now();
        let mut command = Command::new(&request.argv[0]);
        command.args(&request.argv[1..]);
        command.envs(&request.env);
        let captured = process::run(
            &mut command,
            request.timeout,
            Some(events),
            Arc::new(AtomicBool::new(false)),
            true,
        )?;
        Ok(ExecResult {
            exit_code: captured.exit_code,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn capture(
        &self,
        _access: &WorkspaceAccess,
        request: &ExecRequest,
    ) -> Result<CapturedOutput, ExecError> {
        let Some((program, arguments)) = request.argv.split_first() else {
            return Err(ExecError::Failed("empty command".to_string()));
        };
        let mut command = Command::new(program);
        command.args(arguments);
        command.envs(&request.env);
        let captured = process::capture(&mut command, request.timeout)?;
        Ok(CapturedOutput {
            exit_code: captured.exit_code,
            stdout: captured.stdout,
        })
    }

    fn run_steps(
        &self,
        access: &WorkspaceAccess,
        steps: &[Step],
        subdir: &str,
        env: &std::collections::BTreeMap<String, String>,
        events: &EventSink,
    ) -> Result<Vec<StepResult>, ExecError> {
        let directory = access.control_dir.join(subdir);
        write_runner(&directory, steps)?;
        let mut command = Command::new("sh");
        command.arg(directory.join("runner.sh")).arg(&directory);
        command.envs(env);
        let _captured = process::capture_with_events(
            &mut command,
            Some(std::time::Duration::from_secs(3600)),
            Some(events),
        )?;
        let results = read_step_results(&directory, steps)?;
        if results.is_empty() {
            return Err(ExecError::Failed(
                "the step runner produced no results".to_string(),
            ));
        }
        Ok(results)
    }

    fn inspect(
        &self,
        _access: &WorkspaceAccess,
        script: &str,
        events: &EventSink,
    ) -> Result<String, ExecError> {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        let captured = process::capture_with_events(
            &mut command,
            Some(std::time::Duration::from_secs(30)),
            Some(events),
        )?;
        if captured.exit_code != 0 {
            return Err(ExecError::Failed(format!(
                "collector exited {}: {}",
                captured.exit_code,
                String::from_utf8_lossy(&captured.stderr)
            )));
        }
        Ok(String::from_utf8_lossy(&captured.stdout).into_owned())
    }

    fn sync_clock(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(format!("sync-clock {}", access.name));
        Ok(())
    }

    fn start_unit(&self, access: &WorkspaceAccess, spec: &UnitSpec) -> Result<(), ExecError> {
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(format!("start-unit {} {:?}", spec.unit, spec.argv));
        fs::create_dir_all(&access.logs_dir).ok();
        let out = access.logs_dir.join(format!("{}.out", spec.unit));
        let err = access.logs_dir.join(format!("{}.err", spec.unit));
        let stdout =
            fs::File::create(&out).map_err(|error| ExecError::Failed(error.to_string()))?;
        let stderr =
            fs::File::create(&err).map_err(|error| ExecError::Failed(error.to_string()))?;
        let mut command = Command::new(&spec.argv[0]);
        command
            .args(&spec.argv[1..])
            .envs(&spec.env)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        let child = command
            .spawn()
            .map_err(|error| ExecError::Failed(format!("cannot start unit: {error}")))?;
        self.units.lock().unwrap_or_else(|p| p.into_inner()).insert(
            spec.unit.clone(),
            LocalUnit {
                child: Some(child),
                exit_code: None,
                cancelled: false,
            },
        );
        Ok(())
    }

    fn unit_status(&self, _access: &WorkspaceAccess, unit: &str) -> Result<UnitStatus, ExecError> {
        let mut units = self.units.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = units.get_mut(unit) else {
            return Ok(UnitStatus {
                state: "gone".to_string(),
                running: false,
                exit_code: None,
                result: "gone".to_string(),
            });
        };
        if let Some(child) = entry.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    entry.exit_code = Some(
                        status
                            .code()
                            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
                    );
                    entry.child = None;
                }
                Ok(None) => {
                    return Ok(UnitStatus {
                        state: "running".to_string(),
                        running: true,
                        exit_code: None,
                        result: String::new(),
                    })
                }
                Err(error) => return Err(ExecError::Failed(error.to_string())),
            }
        }
        let code = entry.exit_code;
        Ok(UnitStatus {
            state: if entry.cancelled {
                "cancelled".to_string()
            } else {
                "finished".to_string()
            },
            running: false,
            exit_code: code,
            result: if code == Some(0) { "success" } else { "failed" }.to_string(),
        })
    }

    fn cancel_unit(&self, _access: &WorkspaceAccess, unit: &str) -> Result<(), ExecError> {
        let mut units = self.units.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = units.get_mut(unit) {
            entry.cancelled = true;
            if let Some(child) = entry.child.as_mut() {
                let _ = child.kill();
                if let Ok(status) = child.wait() {
                    entry.exit_code = Some(
                        status
                            .code()
                            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
                    );
                }
                entry.child = None;
            }
        }
        Ok(())
    }

    fn unit_logs(
        &self,
        access: &WorkspaceAccess,
        unit: &str,
        _paths: &UnitLogPaths,
        tail: Option<u32>,
    ) -> Result<UnitLogs, ExecError> {
        let out = access.logs_dir.join(format!("{unit}.out"));
        let err = access.logs_dir.join(format!("{unit}.err"));
        Ok(UnitLogs {
            stdout: read_log(&out, tail),
            stderr: read_log(&err, tail),
            dropped_bytes: 0,
        })
    }

    fn deliver_tool(
        &self,
        access: &WorkspaceAccess,
        local_tool: &Path,
        guest_path: &str,
    ) -> Result<bool, ExecError> {
        let bytes = fs::read(local_tool).map_err(|error| {
            ExecError::Failed(format!(
                "cannot read guest tool {}: {error}",
                local_tool.display()
            ))
        })?;
        let digest = crate::oplog::sha256_hex(&bytes);
        // Each workspace is a guest of its own: a tool delivered to one is
        // not thereby in another.
        let delivered_key = format!("{}\u{0}{guest_path}", access.logs_dir.display());
        {
            let tools = self.guest_tools.lock().unwrap_or_else(|p| p.into_inner());
            if tools.get(&delivered_key) == Some(&digest) {
                self.calls
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push(format!("deliver-tool skip {guest_path}"));
                return Ok(false);
            }
        }
        let directory = access.logs_dir.join("guest-tools");
        fs::create_dir_all(&directory).map_err(|error| ExecError::Failed(error.to_string()))?;
        fs::write(directory.join("sysemble-guest"), &bytes)
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        self.guest_tools
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(delivered_key, digest);
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(format!("deliver-tool copy {guest_path}"));
        Ok(true)
    }

    fn start_freeze(
        &self,
        access: &WorkspaceAccess,
        guest_tool: &str,
        thaw_ms: u64,
    ) -> Result<Box<dyn FreezeSession>, ExecError> {
        let mode = fs::read_to_string(access.control_dir.join("fake-freeze-mode"))
            .unwrap_or_else(|_| "ok".to_string());
        let mode = mode.trim().to_string();
        let delivered = access.logs_dir.join("guest-tools/sysemble-guest");
        let tool = if delivered.is_file() {
            delivered
        } else {
            std::path::PathBuf::from(guest_tool)
        };
        let mut command = Command::new("sh");
        command
            .arg(tool)
            .arg("freeze")
            .arg("--thaw-after-ms")
            .arg(thaw_ms.to_string())
            .env("FAKE_FREEZE_MODE", mode)
            .env(
                "FAKE_FREEZE_MARKER",
                access
                    .control_dir
                    .join("freeze-closed")
                    .display()
                    .to_string(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| ExecError::Failed(format!("cannot start freeze tool: {error}")))?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ExecError::Failed("freeze stdout was not captured".to_string()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| ExecError::Failed("freeze stderr was not captured".to_string()))?;
        let stderr_buffer = Arc::new(Mutex::new(Vec::new()));
        let stderr_thread = {
            let stderr_buffer = Arc::clone(&stderr_buffer);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut chunk = [0u8; 1024];
                loop {
                    match std::io::Read::read(&mut reader, &mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            let mut buffer =
                                stderr_buffer.lock().unwrap_or_else(|p| p.into_inner());
                            buffer.extend_from_slice(&chunk[..count]);
                            let excess = buffer.len().saturating_sub(4096);
                            if excess > 0 {
                                buffer.drain(..excess);
                            }
                        }
                    }
                }
            })
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push("start-freeze".to_string());
        Ok(Box::new(LocalFreeze {
            child: Some(child),
            stdin,
            lines: receiver,
            stderr: stderr_buffer,
            stderr_thread: Some(stderr_thread),
        }))
    }
}

struct LocalFreeze {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_thread: Option<std::thread::JoinHandle<()>>,
}

impl FreezeSession for LocalFreeze {
    fn wait_frozen(&mut self, timeout: std::time::Duration) -> Result<(), ExecError> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err(ExecError::Timeout);
            }
            match self.lines.recv_timeout(deadline - now) {
                Ok(line) if line.trim() == "frozen" => return Ok(()),
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(ExecError::Timeout),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some(handle) = self.stderr_thread.take() {
                        let _ = handle.join();
                    }
                    let status = self.child.as_mut().and_then(|child| {
                        crate::exec::status_after_output_ended(
                            child,
                            crate::exec::EXIT_AFTER_OUTPUT_GRACE,
                        )
                    });
                    let stderr = crate::exec::stderr_tail(
                        &self.stderr.lock().unwrap_or_else(|p| p.into_inner()),
                    );
                    return Err(ExecError::Failed(format!(
                        "freeze tool exited before printing frozen (status {}): {stderr}",
                        status
                            .map(|status| status
                                .code()
                                .map(|code| code.to_string())
                                .unwrap_or_else(|| "signal".to_string()))
                            .unwrap_or_else(|| "unknown".to_string())
                    )));
                }
            }
        }
    }

    fn finish_thaw(&mut self) -> Result<(), ExecError> {
        self.stdin.take();
        let Some(mut child) = self.child.take() else {
            if let Some(handle) = self.stderr_thread.take() {
                let _ = handle.join();
            }
            return Ok(());
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ExecError::Failed(
                        "freeze tool did not exit within 5s after stdin closed".to_string(),
                    ));
                }
                Err(error) => return Err(ExecError::Failed(error.to_string())),
            }
        };
        if let Some(handle) = self.stderr_thread.take() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
            while !handle.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
        if status.success() {
            Ok(())
        } else {
            let stderr =
                crate::exec::stderr_tail(&self.stderr.lock().unwrap_or_else(|p| p.into_inner()));
            Err(ExecError::Failed(format!(
                "freeze tool exited with status {} while thawing: {stderr}",
                status
                    .code()
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "signal".to_string())
            )))
        }
    }
}

impl Drop for LocalFreeze {
    fn drop(&mut self) {
        self.close_stdin();
    }
}

fn read_log(path: &Path, tail: Option<u32>) -> Vec<u8> {
    let bytes = fs::read(path).unwrap_or_default();
    match tail {
        Some(count) => {
            let mut starts: Vec<usize> = bytes
                .iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
                .map(|(index, _)| index + 1)
                .collect();
            starts.insert(0, 0);
            let start = starts.len().saturating_sub(count as usize + 1);
            bytes[starts[start]..].to_vec()
        }
        None => bytes,
    }
}

pub fn write_runner(directory: &Path, steps: &[Step]) -> Result<(), ExecError> {
    if directory.exists() {
        let _ = fs::remove_dir_all(directory);
    }
    fs::create_dir_all(directory).map_err(|error| ExecError::Failed(error.to_string()))?;
    for (index, step) in steps.iter().enumerate() {
        fs::write(directory.join(format!("step.{index}.sh")), &step.script)
            .map_err(|error| ExecError::Failed(error.to_string()))?;
    }
    let count = steps.len();
    let runner = format!(
        r#"#!/bin/sh
dir=$1
count={count}
i=0
while [ "$i" -lt "$count" ]; do
    current=$i
    start=$(date +%s)
    trap 'rc=$?; printf "%s\n" "$rc" >"$dir/rc.$current"; printf "0\n" >"$dir/ms.$current"; trap - EXIT; exit "$rc"' EXIT
    {{ . "$dir/step.$i.sh"; }} >"$dir/out.$i" 2>"$dir/err.$i"
    rc=$?
    trap - EXIT
    end=$(date +%s)
    printf '%s\n' "$rc" >"$dir/rc.$i"
    printf '%s\n' "$(( (end-start) * 1000 ))" >"$dir/ms.$i"
    if [ "$rc" -ne 0 ]; then break; fi
    i=$((i+1))
done
printf '%s\n' done >"$dir/done"
"#
    );
    let path = directory.join("runner.sh");
    fs::write(&path, runner).map_err(|error| ExecError::Failed(error.to_string()))?;
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
    Ok(())
}

pub fn read_step_results(directory: &Path, steps: &[Step]) -> Result<Vec<StepResult>, ExecError> {
    let mut results = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let rc = match fs::read_to_string(directory.join(format!("rc.{index}"))) {
            Ok(text) => text.trim().parse::<i32>().unwrap_or(1),
            Err(_) => break,
        };
        let ms = fs::read_to_string(directory.join(format!("ms.{index}")))
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let out = fs::read(directory.join(format!("out.{index}"))).unwrap_or_default();
        let err = fs::read(directory.join(format!("err.{index}"))).unwrap_or_default();
        let (stdout_raw, stdout_dropped) = super::truncate_bytes(&out);
        let (stderr_raw, stderr_dropped) = super::truncate_bytes(&err);
        results.push(StepResult {
            name: step.name.clone(),
            exit_code: rc,
            duration_ms: ms,
            stdout: String::from_utf8_lossy(&stdout_raw).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_raw).into_owned(),
            stdout_raw,
            stderr_raw,
            stdout_dropped_bytes: stdout_dropped,
            stderr_dropped_bytes: stderr_dropped,
        });
        if rc != 0 {
            break;
        }
    }
    Ok(results)
}
