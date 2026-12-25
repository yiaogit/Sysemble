//! An executor for verdicts on a workspace's own state: the disks are text
//! files, and a command in a sealed machine runs on the test host with the
//! machine's own copy in `$DISK`.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sysemble_runtime::exec::{
    CapturedOutput, ExecError, ExecRequest, ExecResult, Executor, Forward, FreezeSession, Step,
    StepResult, UnitLogs, UnitResult, UnitSpec, UnitStatus, WorkspaceAccess,
};
use sysemble_runtime::server::event::EventSink;

use crate::support::write_executable;

/// What was there when a command ran in a sealed machine.
#[derive(Debug, Clone)]
pub struct Seen {
    pub dir: PathBuf,
    pub args: String,
    /// How many machines there were at that moment.
    pub running: usize,
    pub socket: bool,
    pub root: bool,
}

pub type Hook = Arc<dyn Fn() + Send + Sync>;
pub type Edit = Arc<dyn Fn(&Path, &str) -> String + Send + Sync>;

/// The queries of a software inventory (design 0036) read a system in the
/// machine's directory instead of the test host's own: a Debian whose
/// packages are the lines of the machine's disk.
fn a_small_system(dir: &Path, argv: &mut [String]) {
    let Some(query) = argv
        .iter_mut()
        .find(|argument| argument.contains("sysemble-inventory-begin"))
    else {
        return;
    };
    let root = dir.join("system");
    fs::create_dir_all(root.join("var/lib/dpkg")).unwrap();
    fs::create_dir_all(root.join("etc")).unwrap();
    fs::write(root.join("var/lib/dpkg/status"), "Package: x\n").unwrap();
    fs::write(root.join("etc/os-release"), "ID=debian\nVERSION_ID=12\n").unwrap();
    write_executable(
        &root.join("dpkg-query"),
        b"#!/bin/sh\nwhile read -r name; do printf '%s\\t1.0\\tall\\tinstall ok installed\\n' \"$name\"; done <\"$DISK\"\n",
    );
    // macOS has the same program under another name.
    write_executable(
        &root.join("sha256sum"),
        b"#!/bin/sh\nfor p in /usr/bin/sha256sum /bin/sha256sum; do [ -x $p ] && exec $p; done\nexec shasum -a 256\n",
    );
    let root = root.display().to_string();
    for path in ["/var/lib/", "/usr/lib/", "/lib/apk/", "/etc/os-release"] {
        *query = query.replace(&format!(" {path}"), &format!(" {root}{path}"));
    }
    *query = query.replace("PATH=/usr/sbin:", &format!("PATH={root}:/usr/sbin:"));
}

pub struct StateExecutor {
    inner: Arc<dyn Executor>,
    pub machines: Mutex<Vec<Seen>>,
    /// Called before each command in a sealed machine.
    pub before: Mutex<Option<Hook>>,
    /// Changes each argument of such a command, given the machine's
    /// directory: what the command names of a system the test host is not.
    pub edit: Mutex<Option<Edit>>,
}

impl StateExecutor {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(sysemble_runtime::exec::local::LocalExecutor::new()),
            machines: Mutex::default(),
            before: Mutex::default(),
            edit: Mutex::default(),
        }
    }
}

impl Executor for StateExecutor {
    fn connect(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        self.inner.connect(access)
    }
    fn exec(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
        events: &EventSink,
    ) -> Result<ExecResult, ExecError> {
        self.inner.exec(access, request, events)
    }
    /// A command in a sealed machine runs on the test host with `DISK`, the
    /// machine's own disk: a text file. `sudo -n` is left out.
    fn capture(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
    ) -> Result<CapturedOutput, ExecError> {
        let Some(socket) = access.socket() else {
            return self.inner.capture(access, request);
        };
        let dir = access.control_dir.parent().unwrap().to_path_buf();
        let root = request.argv[0] == "sudo";
        let skip = if root { 2 } else { 0 };
        self.machines.lock().unwrap().push(Seen {
            dir: dir.clone(),
            args: fs::read_to_string(dir.join("helper-args.txt")).unwrap_or_default(),
            running: fs::read_dir(dir.parent().unwrap()).unwrap().count(),
            socket: Path::new(socket).exists(),
            root,
        });
        let hook = self.before.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        let mut request = request.clone();
        request.argv.drain(..skip);
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        // Whoever runs the tests has no `sudo` without a password.
        write_executable(&bin.join("sudo"), b"#!/bin/sh\nshift\nexec \"$@\"\n");
        a_small_system(&dir, &mut request.argv);
        for argument in &mut request.argv {
            *argument = argument.replace(
                "/run/sysemble/",
                &format!("{}/", access.control_dir.display()),
            );
        }
        let edit = self.edit.lock().unwrap().clone();
        if let Some(edit) = edit {
            for argument in &mut request.argv {
                *argument = edit(&dir, argument);
            }
        }
        let path = std::env::var("PATH").unwrap_or_default();
        for (name, value) in [
            ("DISK", dir.join("vm-disk.img").display().to_string()),
            ("TMPDIR", dir.display().to_string()),
            // The login shell of the machine's user, not that of whoever
            // runs the tests.
            ("SHELL", "/bin/sh".to_string()),
            ("PATH", format!("{}:{path}", bin.display())),
        ] {
            request.env.insert(name.to_string(), value);
        }
        self.inner.capture(access, &request)
    }
    fn run_steps(
        &self,
        access: &WorkspaceAccess,
        steps: &[Step],
        subdir: &str,
        env: &BTreeMap<String, String>,
        events: &EventSink,
    ) -> Result<Vec<StepResult>, ExecError> {
        self.inner.run_steps(access, steps, subdir, env, events)
    }
    fn inspect(
        &self,
        access: &WorkspaceAccess,
        script: &str,
        events: &EventSink,
    ) -> Result<String, ExecError> {
        self.inner.inspect(access, script, events)
    }
    fn sync_clock(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        self.inner.sync_clock(access)
    }
    fn start_unit(&self, access: &WorkspaceAccess, spec: &UnitSpec) -> Result<(), ExecError> {
        self.inner.start_unit(access, spec)
    }
    fn unit_status(&self, access: &WorkspaceAccess, unit: &str) -> Result<UnitStatus, ExecError> {
        self.inner.unit_status(access, unit)
    }
    fn unit_result(
        &self,
        access: &WorkspaceAccess,
        path: &str,
    ) -> Result<Option<UnitResult>, ExecError> {
        self.inner.unit_result(access, path)
    }
    fn cancel_unit(&self, access: &WorkspaceAccess, unit: &str) -> Result<(), ExecError> {
        self.inner.cancel_unit(access, unit)
    }
    fn unit_logs(
        &self,
        access: &WorkspaceAccess,
        unit: &str,
        paths: &sysemble_runtime::exec::UnitLogPaths,
        tail: Option<u32>,
    ) -> Result<UnitLogs, ExecError> {
        self.inner.unit_logs(access, unit, paths, tail)
    }
    fn deliver_tool(
        &self,
        access: &WorkspaceAccess,
        local_tool: &Path,
        guest_path: &str,
    ) -> Result<bool, ExecError> {
        self.inner.deliver_tool(access, local_tool, guest_path)
    }
    fn socket_dir(&self, access: &WorkspaceAccess) -> String {
        self.inner.socket_dir(access)
    }
    fn forward_socket(
        &self,
        access: &WorkspaceAccess,
        remote: &str,
        local: &Path,
    ) -> Result<Forward, ExecError> {
        self.inner.forward_socket(access, remote, local)
    }
    fn cancel_socket(
        &self,
        access: &WorkspaceAccess,
        remote: &str,
        local: &Path,
    ) -> Result<(), ExecError> {
        self.inner.cancel_socket(access, remote, local)
    }
    fn open_socket(
        &self,
        access: &WorkspaceAccess,
        guest_path: &str,
    ) -> Result<sysemble_runtime::exec::SocketStream, ExecError> {
        self.inner.open_socket(access, guest_path)
    }
    fn start_freeze(
        &self,
        access: &WorkspaceAccess,
        guest_tool: &str,
        thaw_ms: u64,
    ) -> Result<Box<dyn FreezeSession>, ExecError> {
        self.inner.start_freeze(access, guest_tool, thaw_ms)
    }
}
