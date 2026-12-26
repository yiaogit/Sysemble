#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_runtime::exec::local::LocalExecutor;
use sysemble_runtime::exec::{
    CapturedOutput, ExecError, ExecRequest, ExecResult, Executor, Forward, FreezeSession, Step,
    StepResult, UnitLogs, UnitResult, UnitSpec, UnitStatus, WorkspaceAccess,
};
use sysemble_runtime::server::event::EventSink;
use sysemble_runtime::supervisor::{
    AwakeState, BudgetLimits, HostNetwork, NoAddressProbe, SleepAssertion, SleepGuard,
    StaticKeyProvider, SupervisorConfig,
};
use sysemble_runtime::{start_runtime, RuntimeConfig, RuntimeHandle};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct TempHome(PathBuf);

impl TempHome {
    pub fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path =
            PathBuf::from("/tmp").join(format!("sysemble-sup-{}-{n}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Take over a directory made elsewhere: it is removed when this guard
    /// is dropped.
    pub fn adopt(path: PathBuf) -> Self {
        Self(path)
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        remove_tree(&self.0);
    }
}

/// Make every directory in `root` owner-writable without following symlinks,
/// then remove the tree. If it still cannot be removed, say which directory
/// and what the error was; a test's cleanup does not panic.
pub fn remove_tree(root: &Path) {
    fn open_dirs(dir: &Path) -> std::io::Result<()> {
        let metadata = fs::symlink_metadata(dir)?;
        if !metadata.file_type().is_dir() {
            return Ok(());
        }
        let mode = metadata.permissions().mode();
        if mode & 0o700 != 0o700 {
            fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o700))?;
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                open_dirs(&entry.path())?;
            }
        }
        Ok(())
    }
    let _ = open_dirs(root);
    if let Err(error) = fs::remove_dir_all(root) {
        if error.kind() != std::io::ErrorKind::NotFound {
            eprintln!(
                "could not remove the temporary directory {}: {error}",
                root.display()
            );
        }
    }
}

pub struct Fixture {
    pub home: TempHome,
    pub repo: PathBuf,
    pub image_root: PathBuf,
    pub helper: PathBuf,
    pub executor: Arc<LocalExecutor>,
    /// The processor the host is to have. The fixture's image is for this
    /// one, on whatever host the tests run.
    pub arch: Mutex<sysemble_api::Arch>,
}

impl Fixture {
    pub fn new(tag: &str) -> Self {
        let home = TempHome::new(tag);
        let repo = home.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        let image_root = home.path().join("images");
        image(&image_root);
        let helper = helper(home.path());
        Self {
            home,
            repo,
            image_root,
            helper,
            executor: Arc::new(LocalExecutor::new()),
            arch: Mutex::new(sysemble_api::Arch::Aarch64),
        }
    }

    /// A fixture over a home made by another fixture (a child test process
    /// that a test killed): the files are there already; only the paths are
    /// put back in place. It owns the home and removes it when dropped.
    pub fn adopt(home: PathBuf) -> Self {
        let repo = home.join("repo");
        let image_root = home.join("images");
        let helper = helper(&home);
        Self {
            home: TempHome(home),
            repo,
            image_root,
            helper,
            executor: Arc::new(LocalExecutor::new()),
            arch: Mutex::new(sysemble_api::Arch::Aarch64),
        }
    }

    /// On a host with the processor `arch`, and its image for that.
    pub fn of(tag: &str, arch: sysemble_api::Arch) -> Self {
        let fixture = Self::new(tag);
        if arch == sysemble_api::Arch::X86_64 {
            let manifest = fixture.image_root.join("0.5.0/sysemble-vm.json");
            let text = fs::read_to_string(&manifest).unwrap();
            fs::write(&manifest, text.replace("arm64", "amd64")).unwrap();
        }
        *fixture.arch.lock().unwrap() = arch;
        fixture
    }

    pub fn set_mode(&self, mode: &str) {
        fs::write(self.repo.join("fake-mode"), mode).unwrap();
    }

    pub fn config(&self) -> SupervisorConfig {
        let mut config = SupervisorConfig::new(self.home.path());
        config.helper_program = self.helper.clone();
        config.image_root = self.image_root.clone();
        config.executor = self.executor.clone();
        config.keys = Arc::new(StaticKeyProvider);
        config.guest_tool = Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-guest-tool.sh"),
        );
        config.probe = Arc::new(NoAddressProbe);
        config.network = HostNetwork::default();
        config.arch = Some(*self.arch.lock().unwrap());
        config.target_sound = true;
        config.install_window = true;
        config.limits = BudgetLimits {
            max_count: 10,
            max_memory_mb: 100_000,
        };
        config.ready_timeout = Duration::from_secs(30);
        config.helper_shutdown_timeout = 1;
        config
    }

    pub fn start(&self) -> RuntimeHandle {
        self.start_with(self.config(), true, false, None)
    }

    pub fn start_with(
        &self,
        config: SupervisorConfig,
        ready: bool,
        recover: bool,
        sleep: Option<Arc<AwakeState>>,
    ) -> RuntimeHandle {
        let mut config = config;
        if let Some(sleep) = sleep {
            config.sleep = sleep;
        }
        wait_for_the_instance_lock(self.home.path());
        let handle = start_runtime(
            RuntimeConfig::new(self.home.path())
                .with_ready(ready)
                .with_recovery(recover)
                .with_supervisor(config)
                .with_trust_client_actor(true),
        )
        .expect("start runtime");
        open_user_door(&handle);
        handle
    }
}

/// Where the tests' stand-in for the app's own interface listens: next to
/// the runtime's socket.
fn user_door(socket: &Path) -> PathBuf {
    socket.with_file_name("user-door.sock")
}

/// The app makes the user's decisions in its own process (M4 contract Q3):
/// methods only the user may call are refused from the socket whatever the
/// request says. The tests reach them through this door instead, which
/// takes one request per connection and hands it to the runtime's
/// in-process entry as the user. It holds only a weak reference, so it
/// never keeps a runtime (and its instance lock) alive.
fn open_user_door(handle: &RuntimeHandle) {
    let path = user_door(handle.socket_path());
    let _ = fs::remove_file(&path);
    let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) else {
        return;
    };
    let runtime = Arc::downgrade(handle.runtime());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let Some(runtime) = runtime.upgrade() else {
                return;
            };
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let Ok(request) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let id = request["id"].clone();
            let method = request["method"].as_str().unwrap_or("").to_string();
            let params = request["params"].clone();
            let lang = request["client"]["lang"]
                .as_str()
                .and_then(sysemble_api::Lang::parse);
            let outcome = runtime.call_in_process_in(
                &method,
                params,
                sysemble_runtime::InProcessIdentity::User,
                lang,
            );
            drop(runtime);
            let frame = match outcome {
                Ok(result) => json!({"id": id, "result": result}),
                Err(error) => json!({"id": id, "error": error.into_body()}),
            };
            let mut stream = reader.into_inner();
            let _ = stream.write_all(format!("{frame}\n").as_bytes());
        }
    });
}

/// Waits (at most ten seconds) until no runtime holds the instance lock of
/// `home`. A runtime shut down a moment ago in this same process can still
/// hold it: the lock goes with the last reference to the runtime, and a
/// connection thread that has answered its last request but not yet seen
/// the client hang up still has one. Starting again at once then fails with
/// `AlreadyRunning` now and then; a real restart is a new process, where
/// the lock goes when the old one exits.
fn wait_for_the_instance_lock(home: &Path) {
    use std::os::unix::io::AsRawFd;
    let path = sysemble_runtime::HomeLayout::new(home.to_path_buf()).lock_path();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(&path) else {
            return;
        };
        // SAFETY: `flock` only needs a valid file descriptor; closing the
        // file releases the lock taken here.
        let free = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        drop(file);
        if free || Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn image(root: &Path) -> PathBuf {
    let version = sysemble_runtime::DEFAULT_IMAGE_REF
        .split_once(':')
        .map(|(_, version)| version)
        .unwrap_or("0.5.0");
    let dir = root.join(version);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("vmlinuz"), b"kernel").unwrap();
    fs::write(dir.join("initrd.img"), b"initrd").unwrap();
    fs::write(dir.join("disk.img"), b"disk").unwrap();
    fs::write(
        dir.join("sysemble-vm.json"),
        r#"{"schema":1,"name":"sysemble-vm","version":"0.5.0","ref":"sysemble-vm:0.5.0","arch":"arm64","disk":{"path":"disk.img","sha256":"abc","size_bytes":4},"dev":{"modes":["env"],"ssh":{"port":22,"user":"dev"}}}"#,
    )
    .unwrap();
    dir
}

pub fn write_executable(path: &Path, bytes: &[u8]) {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let mut child = Command::new("sh")
        .arg("-c")
        .arg("cat > \"$1\" && chmod 755 \"$1\"")
        .arg("sh")
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn executable writer");
    child
        .stdin
        .take()
        .expect("writer stdin")
        .write_all(bytes)
        .expect("write executable");
    let status = child.wait().expect("wait executable writer");
    assert!(
        status.success(),
        "cannot write executable {}",
        path.display()
    );
}
pub fn write_executable_from(path: &Path, source: &Path) {
    write_executable(path, &fs::read(source).unwrap());
}

fn helper(home: &Path) -> PathBuf {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-helper.sh");
    let target = home.join("fake-helper.sh");
    write_executable_from(&target, &source);
    target
}

/// The stand-in helper whose behaviour a test scripts, in a directory of its
/// own (`tests/fixtures/scripted-helper.py` says what a script can hold).
/// `name` below is the helper's name: `dev`, or `dev.t1` for a peer target.
pub struct ScriptedHelper {
    dir: PathBuf,
    written: AtomicU64,
}

impl ScriptedHelper {
    /// Put it in `<home>/stand-in`.
    pub fn install(home: &Path) -> Self {
        let source =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scripted-helper.py");
        let dir = home.join("stand-in");
        fs::create_dir_all(&dir).unwrap();
        write_executable_from(&dir.join("scripted-helper.py"), &source);
        Self {
            dir,
            written: AtomicU64::new(0),
        }
    }

    /// What `SupervisorConfig::helper_program` is to be.
    pub fn program(&self) -> PathBuf {
        self.dir.join("scripted-helper.py")
    }

    fn write(&self, name: &str, kind: &str, what: &Value) {
        let dir = self.dir.join("helpers").join(name).join(kind);
        fs::create_dir_all(&dir).unwrap();
        let number = self.written.fetch_add(1, Ordering::SeqCst);
        let temporary = dir.join(format!("{number:04}.new"));
        fs::write(&temporary, what.to_string()).unwrap();
        fs::rename(&temporary, dir.join(format!("{number:04}.json"))).unwrap();
    }

    /// How helper `name` is to answer a command.
    pub fn rule(&self, name: &str, rule: Value) {
        self.write(name, "rules", &rule);
    }

    /// What helper `name` is to do without any command.
    pub fn event(&self, name: &str, event: Value) {
        self.write(name, "events", &event);
    }

    /// Let go of the answers that wait `until` this file is there.
    pub fn let_go(&self, file: &str) {
        fs::write(self.dir.join(file), "").unwrap();
    }

    /// The picture every helper gives from now on.
    pub fn show(&self, png: &[u8]) {
        fs::write(self.dir.join("frame.new"), png).unwrap();
        fs::rename(self.dir.join("frame.new"), self.dir.join("frame.png")).unwrap();
    }

    /// Where every command received and every line sent is written down, in
    /// order. A test may append lines of its own to it, each in one write.
    pub fn timeline_path(&self) -> PathBuf {
        self.dir.join("timeline.jsonl")
    }

    pub fn timeline(&self) -> Vec<Value> {
        fs::read_to_string(self.timeline_path())
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// Where in the timeline the lines are that `wanted` picks.
    pub fn places(&self, wanted: impl Fn(&Value) -> bool) -> Vec<usize> {
        self.timeline()
            .iter()
            .enumerate()
            .filter(|(_, line)| wanted(line))
            .map(|(place, _)| place)
            .collect()
    }

    /// Where a freeze started ([`MarkingExecutor`] writes these lines).
    pub fn freezes(&self) -> Vec<usize> {
        self.places(|line| line["freeze"] == "started")
    }

    /// The commands helper `name` has received.
    pub fn received(&self, name: &str) -> Vec<Value> {
        self.timeline()
            .into_iter()
            .filter(|line| line["who"] == name)
            .filter_map(|line| line.get("got").cloned())
            .collect()
    }

    /// The `window` commands helper `name` has received.
    pub fn window_commands(&self, name: &str) -> Vec<Value> {
        let mut commands = self.received(name);
        commands.retain(|command| command["cmd"] == "window");
        commands
    }

    /// Those of them that a request of the user's caused.
    pub fn app_commands(&self, name: &str) -> Vec<Value> {
        let mut commands = self.window_commands(name);
        commands.retain(|command| command["cause"] == "app");
        commands
    }

    /// The kinds of the window events helper `name` has sent.
    pub fn window_events(&self, name: &str) -> Vec<String> {
        self.timeline()
            .into_iter()
            .filter(|line| line["who"] == name && line["sent"]["event"] == "window")
            .map(|line| line["sent"]["kind"].as_str().unwrap().to_string())
            .collect()
    }
}

pub struct Client {
    pub socket: PathBuf,
}

impl Client {
    pub fn new(socket: &Path) -> Self {
        Self {
            socket: socket.to_path_buf(),
        }
    }

    pub fn frames(&self, method: &str, params: Value, session: &str, actor: &str) -> Vec<Value> {
        self.frames_in_lang(method, params, session, actor, None)
    }

    pub fn frames_in_lang(
        &self,
        method: &str,
        params: Value,
        session: &str,
        actor: &str,
        lang: Option<&str>,
    ) -> Vec<Value> {
        // The user's own decisions go through the app's in-process entry.
        let user_only = sysemble_api::find(method).is_some_and(|spec| spec.requires_user);
        let socket = if actor == "user" && user_only {
            user_door(&self.socket)
        } else {
            self.socket.clone()
        };
        let mut stream = UnixStream::connect(&socket).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let mut request = json!({
            "v": 11,"id":format!("r{id}"),"method":method,"params":params,
            "client":{"cli":"test","session":session,"agent":"test","cwd":"/tmp","actor":actor}
        });
        if let Some(lang) = lang {
            request["client"]["lang"] = json!(lang);
        }
        stream
            .write_all(serde_json::to_string(&request).unwrap().as_bytes())
            .unwrap();
        stream.write_all(b"\n").unwrap();
        stream.flush().unwrap();
        let mut reader = BufReader::new(stream);
        let mut frames = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(!line.is_empty(), "connection closed before final frame");
            let frame: Value = serde_json::from_str(&line)
                .unwrap_or_else(|error| panic!("bad frame {error}: {line:?}"));
            let done = frame.get("result").is_some() || frame.get("error").is_some();
            frames.push(frame);
            if done {
                return frames;
            }
        }
    }

    pub fn call(&self, method: &str, params: Value) -> Value {
        self.frames(method, params, "s-test", "user")
            .last()
            .unwrap()
            .clone()
    }

    pub fn call_in_lang(&self, method: &str, params: Value, lang: &str) -> Value {
        self.frames_in_lang(method, params, "s-test", "user", Some(lang))
            .last()
            .unwrap()
            .clone()
    }

    pub fn call_as(&self, method: &str, params: Value, actor: &str) -> Value {
        self.frames(method, params, "s-test", actor)
            .last()
            .unwrap()
            .clone()
    }

    pub fn up(&self, name: &str, repo: &Path, extra: Value) -> Value {
        self.up_in_session(name, repo, extra, "s-test")
    }

    pub fn up_in_session(&self, name: &str, repo: &Path, extra: Value, session: &str) -> Value {
        let mut params = json!({"name": name, "repo": repo.display().to_string()});
        if let Value::Object(extra) = extra {
            for (key, value) in extra {
                params[key] = value;
            }
        }
        let up = self
            .frames("env.up", params, session, "user")
            .last()
            .unwrap()
            .clone();
        let job = up["result"]["job"]
            .as_str()
            .unwrap_or_else(|| panic!("env.up gave no job: {up}"))
            .to_string();
        self.call("job.wait", json!({"job": job, "timeout_s": 20}))
    }

    pub fn wait_job(&self, job: &str, timeout: u64) -> Value {
        self.call("job.wait", json!({"job": job, "timeout_s": timeout}))
    }
}

/// One request from a client that is in the directory `cwd`.
pub fn call_from(client: &Client, cwd: &Path, method: &str, params: Value) -> Value {
    let mut stream = UnixStream::connect(&client.socket).unwrap();
    let request = json!({
        "v": 11, "id": "from", "method": method, "params": params,
        "client": {"cli": "test", "session": "s-test", "agent": "test", "cwd": cwd, "actor": "user"}
    });
    writeln!(stream, "{request}").unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

pub fn result(frame: &Value) -> &Value {
    frame
        .get("result")
        .unwrap_or_else(|| panic!("expected result, got {frame}"))
}

pub fn error_code(frame: &Value) -> &str {
    frame
        .get("error")
        .and_then(|error| error["code"].as_str())
        .unwrap_or("")
}

pub fn error_message(frame: &Value) -> &str {
    frame
        .get("error")
        .and_then(|error| error["message"].as_str())
        .unwrap_or("")
}

pub fn leases(home: &Path) -> Value {
    fs::read_to_string(home.join("net/leases.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({"leases": {}}))
}

pub fn oplog(home: &Path) -> Vec<Value> {
    let mut files: Vec<PathBuf> = fs::read_dir(home.join("oplog"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("jsonl"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let mut records = Vec::new();
    for file in files {
        for line in fs::read_to_string(file).unwrap_or_default().lines() {
            if let Ok(record) = serde_json::from_str(line) {
                records.push(record);
            }
        }
    }
    records
}

pub fn pid_alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Identity string (start time + command) used to distinguish a recycled PID
/// from the process the test actually started.
pub fn process_identity(pid: i32) -> Option<String> {
    let output = std::process::Command::new("ps")
        .args(["-o", "lstart=", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub fn pid_alive_with_identity(pid: i32, identity: &Option<String>) -> bool {
    if !pid_alive(pid) {
        return false;
    }
    match identity {
        Some(expected) => process_identity(pid).as_deref() == Some(expected.as_str()),
        None => true,
    }
}

pub fn wait_until(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    check()
}

#[derive(Clone, Default)]
pub struct SleepCounters {
    pub active: Arc<AtomicUsize>,
    pub acquired: Arc<AtomicUsize>,
}

pub struct CountingSleep {
    counters: SleepCounters,
}

impl CountingSleep {
    pub fn new(counters: SleepCounters) -> Self {
        Self { counters }
    }
}

struct CountAssertion {
    active: Arc<AtomicUsize>,
}
impl SleepAssertion for CountAssertion {}
impl Drop for CountAssertion {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

impl SleepGuard for CountingSleep {
    fn acquire(&self) -> Result<Box<dyn SleepAssertion>, String> {
        self.counters.active.fetch_add(1, Ordering::SeqCst);
        self.counters.acquired.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(CountAssertion {
            active: Arc::clone(&self.counters.active),
        }))
    }
}

/// Executor wrapper used to script inspect output and guest-job recovery.
pub struct ScriptedExecutor {
    pub inner: LocalExecutor,
    pub inspect_output: Mutex<Option<String>>,
    pub unit_statuses: Mutex<BTreeMap<String, UnitStatus>>,
    pub unit_results: Mutex<BTreeMap<String, UnitResult>>,
    pub unit_result_sequence: Mutex<VecDeque<Result<Option<UnitResult>, ExecError>>>,
    pub route_output: Mutex<Option<Vec<u8>>>,
    pub fail_unit_status: std::sync::atomic::AtomicBool,
    pub fail_connect: std::sync::atomic::AtomicBool,
    pub connect_failures_remaining: std::sync::atomic::AtomicUsize,
    /// Units `cancel_unit` was called for, in order.
    pub cancelled_units: Mutex<Vec<String>>,
    /// Make `cancel_unit` fail without stopping anything.
    pub fail_cancel_unit: std::sync::atomic::AtomicBool,
    /// How many times `unit_result` was entered.
    pub unit_result_calls: std::sync::atomic::AtomicUsize,
    /// Hold every `unit_result` call this long before answering.
    pub unit_result_delay_ms: std::sync::atomic::AtomicU64,
    /// Answers for `capture`, used in order. When none is left the call goes
    /// to the local executor.
    pub capture_answers: Mutex<VecDeque<Result<CapturedOutput, ExecError>>>,
    /// Every request `capture` was called with, in order.
    pub capture_requests: Mutex<Vec<ExecRequest>>,
    /// A last look at a `capture` request before the queued answers. It
    /// answers (`Some(..)`) when the request is one it knows how to answer.
    pub capture_hook: Mutex<Option<CaptureHook>>,
}

pub type CaptureHook = Arc<
    dyn Fn(&WorkspaceAccess, &ExecRequest) -> Option<Result<CapturedOutput, ExecError>>
        + Send
        + Sync,
>;

impl ScriptedExecutor {
    pub fn new() -> Self {
        Self {
            inner: LocalExecutor::new(),
            inspect_output: Mutex::new(None),
            unit_statuses: Mutex::new(BTreeMap::new()),
            unit_results: Mutex::new(BTreeMap::new()),
            unit_result_sequence: Mutex::new(VecDeque::new()),
            route_output: Mutex::new(None),
            fail_unit_status: std::sync::atomic::AtomicBool::new(false),
            fail_connect: std::sync::atomic::AtomicBool::new(false),
            connect_failures_remaining: std::sync::atomic::AtomicUsize::new(0),
            cancelled_units: Mutex::new(Vec::new()),
            fail_cancel_unit: std::sync::atomic::AtomicBool::new(false),
            unit_result_calls: std::sync::atomic::AtomicUsize::new(0),
            unit_result_delay_ms: std::sync::atomic::AtomicU64::new(0),
            capture_answers: Mutex::new(VecDeque::new()),
            capture_requests: Mutex::new(Vec::new()),
            capture_hook: Mutex::new(None),
        }
    }

    /// Queue the answer to the next `capture` call.
    pub fn answer_capture(&self, exit_code: i32, stdout: &str) {
        self.capture_answers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push_back(Ok(CapturedOutput {
                exit_code,
                stdout: stdout.as_bytes().to_vec(),
            }));
    }

    /// Queue a failure for the next `capture` call.
    pub fn fail_capture(&self, error: ExecError) {
        self.capture_answers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push_back(Err(error));
    }

    /// Answer `capture` requests with this, before the queued answers.
    pub fn set_capture_hook(
        &self,
        hook: impl Fn(&WorkspaceAccess, &ExecRequest) -> Option<Result<CapturedOutput, ExecError>>
            + Send
            + Sync
            + 'static,
    ) {
        *self.capture_hook.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(hook));
    }
}

impl Executor for ScriptedExecutor {
    fn open_socket(
        &self,
        access: &WorkspaceAccess,
        guest_path: &str,
    ) -> Result<sysemble_runtime::exec::SocketStream, ExecError> {
        self.inner.open_socket(access, guest_path)
    }
    fn connect(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        if self.fail_connect.load(Ordering::SeqCst)
            || self
                .connect_failures_remaining
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |remaining| {
                    remaining.checked_sub(1)
                })
                .is_ok()
        {
            return Err(ExecError::GuestUnreachable(
                "injected connect failure".to_string(),
            ));
        }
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
    fn capture(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
    ) -> Result<CapturedOutput, ExecError> {
        if request.argv.first().map(String::as_str) == Some("ip") {
            if let Some(stdout) = self
                .route_output
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
            {
                return Ok(CapturedOutput {
                    exit_code: 0,
                    stdout,
                });
            }
        }
        self.capture_requests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(request.clone());
        let hook = self
            .capture_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(hook) = hook {
            if let Some(answer) = hook(access, request) {
                return answer;
            }
        }
        let answer = self
            .capture_answers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop_front();
        match answer {
            Some(answer) => answer,
            None => self.inner.capture(access, request),
        }
    }
    fn run_steps(
        &self,
        access: &WorkspaceAccess,
        steps: &[Step],
        subdir: &str,
        env: &std::collections::BTreeMap<String, String>,
        events: &sysemble_runtime::server::event::EventSink,
    ) -> Result<Vec<StepResult>, ExecError> {
        self.inner.run_steps(access, steps, subdir, env, events)
    }
    fn inspect(
        &self,
        access: &WorkspaceAccess,
        script: &str,
        events: &sysemble_runtime::server::event::EventSink,
    ) -> Result<String, ExecError> {
        if let Some(output) = self
            .inspect_output
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            return Ok(output);
        }
        self.inner.inspect(access, script, events)
    }
    fn sync_clock(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        self.inner.sync_clock(access)
    }
    fn start_unit(&self, access: &WorkspaceAccess, spec: &UnitSpec) -> Result<(), ExecError> {
        self.inner.start_unit(access, spec)
    }
    fn unit_status(&self, access: &WorkspaceAccess, unit: &str) -> Result<UnitStatus, ExecError> {
        if self.fail_unit_status.load(Ordering::SeqCst) {
            return Err(ExecError::GuestUnreachable(
                "injected unit status query failure".to_string(),
            ));
        }
        if let Some(status) = self
            .unit_statuses
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(unit)
            .cloned()
        {
            return Ok(status);
        }
        self.inner.unit_status(access, unit)
    }
    fn unit_result(
        &self,
        _access: &WorkspaceAccess,
        path: &str,
    ) -> Result<Option<UnitResult>, ExecError> {
        self.unit_result_calls.fetch_add(1, Ordering::SeqCst);
        let delay = self.unit_result_delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        if let Some(item) = self
            .unit_result_sequence
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop_front()
        {
            return item;
        }
        Ok(self
            .unit_results
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(path)
            .cloned())
    }
    fn cancel_unit(&self, access: &WorkspaceAccess, unit: &str) -> Result<(), ExecError> {
        self.cancelled_units
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(unit.to_string());
        if self.fail_cancel_unit.load(Ordering::SeqCst) {
            return Err(ExecError::Failed("injected cancel failure".to_string()));
        }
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
        local_tool: &std::path::Path,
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
    fn start_freeze(
        &self,
        access: &WorkspaceAccess,
        guest_tool: &str,
        thaw_ms: u64,
    ) -> Result<Box<dyn FreezeSession>, ExecError> {
        self.inner.start_freeze(access, guest_tool, thaw_ms)
    }
}

/// An executor that writes a line of its own to the helpers' timeline just
/// before a freeze starts, and leaves everything to the one inside.
pub struct MarkingExecutor {
    inner: Arc<dyn Executor>,
    timeline: PathBuf,
    /// Called after the line is written and before the freeze starts.
    before_freeze: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl MarkingExecutor {
    pub fn over(inner: Arc<dyn Executor>, helpers: &ScriptedHelper) -> Arc<Self> {
        Arc::new(Self {
            inner,
            timeline: helpers.timeline_path(),
            before_freeze: Mutex::new(None),
        })
    }

    pub fn set_before_freeze(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.before_freeze.lock().unwrap() = Some(Arc::new(hook));
    }
}

impl Executor for MarkingExecutor {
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
    fn capture(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
    ) -> Result<CapturedOutput, ExecError> {
        self.inner.capture(access, request)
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
        let line = format!("{}\n", json!({"who": "executor", "freeze": "started"}));
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.timeline)
            .and_then(|mut file| file.write_all(line.as_bytes()))
            .unwrap();
        let hook = self.before_freeze.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        self.inner.start_freeze(access, guest_tool, thaw_ms)
    }
}

/// Who takes memory now, as a refusal for want of it says: the largest
/// workspace there is is asked for, on a host with a budget below that, and
/// never made.
pub fn taking_memory(client: &Client, repo: &Path) -> String {
    let frame = client.call(
        "env.up",
        json!({"name": "asks", "repo": repo.display().to_string(), "memory_mb": 16_384}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");
    let message = error_message(&frame);
    message
        .split_once("occupied by: ")
        .expect("a refusal with the occupants")
        .1
        .to_string()
}
