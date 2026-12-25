//! What the window tests share: a runtime over the scripted helper, with the
//! workspace `dev` and its peer target `t1`. "With no request" means that
//! the runtime's window ledger is read directly.

#![allow(dead_code)]

use std::fs;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use sysemble_api::i18n::has_chinese;
use sysemble_api::Lang;
use sysemble_runtime::supervisor::window::{WindowGate, WindowKey, WindowLedger, WindowState};
use sysemble_runtime::supervisor::{Supervisor, SupervisorConfig};
use sysemble_runtime::target::FakeTarget;
use sysemble_runtime::{InProcessIdentity, RuntimeHandle};

use super::support::*;

pub const PEER: &str = "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\npointer: true\n";
pub const EMULATED: &str =
    "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: x86_64\nmemory_mb: 512\n";

pub const LONG: Duration = Duration::from_secs(20);
/// For the tests in which a command is not answered in time.
pub const SHORT: Duration = Duration::from_millis(300);

/// One of the two kinds of machine with a window: the workspace `dev`, and
/// its peer target `t1`. Most tests are made with each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Machine {
    Workspace,
    Peer,
}

use Machine::{Peer, Workspace};

impl Machine {
    /// What its helper is called.
    pub fn helper(self) -> &'static str {
        match self {
            Workspace => "dev",
            Peer => "dev.t1",
        }
    }

    pub fn key(self) -> WindowKey {
        match self {
            Workspace => WindowKey::workspace("dev"),
            Peer => WindowKey::target("dev", "t1"),
        }
    }

    pub fn method(self) -> &'static str {
        match self {
            Workspace => "env.window",
            Peer => "target.window",
        }
    }

    pub fn params(self, action: Value) -> Value {
        let mut params = action;
        params["env"] = json!("dev");
        if self == Peer {
            params["name"] = json!("t1");
        }
        params
    }
}

pub struct Bench {
    pub runtime: RuntimeHandle,
    pub fixture: Fixture,
    pub helpers: ScriptedHelper,
    pub client: Client,
    /// What writes down that a freeze starts.
    pub freezes: Arc<MarkingExecutor>,
}

impl Bench {
    /// A runtime with nothing in it. `timeout` is how long a window command
    /// may take, and how long one waits for input being sent.
    pub fn empty(tag: &str, timeout: Duration) -> Self {
        Self::made(tag, timeout, |_| {})
    }

    /// The same with a last word on the configuration.
    pub fn made(tag: &str, timeout: Duration, change: impl FnOnce(&mut SupervisorConfig)) -> Self {
        let fixture = Fixture::new(tag);
        let helpers = ScriptedHelper::install(fixture.home.path());
        let (config, freezes) = Self::configured(&fixture, &helpers, timeout, change);
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        for (file, bytes) in [
            ("images/a.img", vec![7u8; 8192]),
            ("peer.yaml", PEER.into()),
            ("emulated.yaml", EMULATED.into()),
        ] {
            let path = fixture.repo.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        Self {
            runtime,
            fixture,
            helpers,
            client,
            freezes,
        }
    }

    fn configured(
        fixture: &Fixture,
        helpers: &ScriptedHelper,
        timeout: Duration,
        change: impl FnOnce(&mut SupervisorConfig),
    ) -> (SupervisorConfig, Arc<MarkingExecutor>) {
        let mut config = fixture
            .config()
            .with_helper(helpers.program())
            .with_target_driver(Arc::new(FakeTarget::new()));
        config.display_without_desktop = true;
        config.window_timeout = timeout;
        config.window_input_wait = timeout;
        change(&mut config);
        let freezes = MarkingExecutor::over(config.executor.clone(), helpers);
        config.executor = freezes.clone();
        (config, freezes)
    }

    /// The runtime ends, `meanwhile` happens to its home, and another one
    /// starts on it and recovers.
    pub fn restarted(self, meanwhile: impl FnOnce(&std::path::Path)) -> Self {
        let Self {
            runtime,
            fixture,
            helpers,
            ..
        } = self;
        drop(runtime);
        meanwhile(fixture.home.path());
        let (config, freezes) = Self::configured(&fixture, &helpers, LONG, |_| {});
        let runtime = fixture.start_with(config, false, true, None);
        assert!(wait_until(LONG, || runtime.runtime().ready()));
        let client = Client::new(runtime.socket_path());
        Self {
            runtime,
            fixture,
            helpers,
            client,
            freezes,
        }
    }

    /// `dev` with a display, controlled by the user, and for `Peer` its peer
    /// target `t1`.
    pub fn with(machine: Machine, tag: &str, timeout: Duration) -> Self {
        Self::with_config(machine, tag, timeout, |_| {})
    }

    pub fn with_config(
        machine: Machine,
        tag: &str,
        timeout: Duration,
        change: impl FnOnce(&mut SupervisorConfig),
    ) -> Self {
        let bench = Self::made(&format!("{tag}-{}", machine.helper()), timeout, change);
        bench.up("dev", json!({"display": true}));
        if machine == Peer {
            bench.target_up("t1", "peer.yaml");
        }
        bench.take_over();
        bench
    }

    pub fn new(machine: Machine, tag: &str) -> Self {
        Self::with(machine, tag, LONG)
    }

    pub fn up(&self, name: &str, extra: Value) {
        let job = self.client.up(name, &self.fixture.repo, extra);
        assert_eq!(job["result"]["state"], "succeeded", "{job}");
    }

    pub fn target_up(&self, name: &str, file: &str) {
        let up = self.client.call(
            "target.up",
            json!({"env": "dev", "name": name, "file": file}),
        );
        result(&up);
    }

    pub fn take_over(&self) {
        let taken = self.client.call("env.takeover", json!({"env": "dev"}));
        assert_eq!(result(&taken)["owner"], "user", "{taken}");
    }

    pub fn supervisor(&self) -> &Arc<Supervisor> {
        self.runtime.runtime().supervisor().unwrap()
    }

    pub fn ledger(&self) -> &Arc<WindowLedger> {
        self.supervisor().windows()
    }

    /// The window state in the ledger, asking nobody.
    pub fn seen(&self, machine: Machine) -> WindowState {
        self.ledger().snapshot(&machine.key()).unwrap().state
    }

    pub fn gate(&self, machine: Machine) -> WindowGate {
        self.ledger().gate(&machine.key())
    }

    /// The window method as the app calls it.
    pub fn ask(&self, machine: Machine, action: Value, lang: Lang) -> Result<Value, Value> {
        self.runtime
            .runtime()
            .call_in_process_in(
                machine.method(),
                machine.params(action),
                InProcessIdentity::User,
                Some(lang),
            )
            .map_err(|error| serde_json::to_value(error.into_body()).unwrap())
    }

    pub fn window(&self, machine: Machine, action: Value) -> Value {
        self.ask(machine, action.clone(), Lang::En)
            .unwrap_or_else(|error| panic!("{machine:?} {action}: {error}"))
    }

    pub fn open(&self, machine: Machine) -> Value {
        self.window(machine, json!({"action": "open"}))
    }

    /// The same on a thread of its own; the answer comes to the receiver.
    pub fn open_apart(&self, machine: Machine) -> mpsc::Receiver<Result<Value, Value>> {
        let (sender, answer) = mpsc::channel();
        let runtime = Arc::clone(self.runtime.runtime());
        std::thread::spawn(move || {
            let outcome = runtime.call_in_process_in(
                machine.method(),
                machine.params(json!({"action": "open"})),
                InProcessIdentity::User,
                Some(Lang::En),
            );
            drop(runtime);
            let _ = sender
                .send(outcome.map_err(|error| serde_json::to_value(error.into_body()).unwrap()));
        });
        answer
    }

    /// Ask in English and in Chinese, and check that each is told in its own
    /// language. Returns the Chinese refusal.
    pub fn refused(&self, machine: Machine, action: Value, code: &str) -> Value {
        let english = self
            .ask(machine, action.clone(), Lang::En)
            .expect_err("refused");
        let chinese = self.ask(machine, action, Lang::Zh).expect_err("refused");
        for (error, is_chinese) in [(&english, false), (&chinese, true)] {
            assert_eq!(error["code"], code, "{error}");
            for field in ["message", "next"] {
                let text = error[field]
                    .as_str()
                    .unwrap_or_else(|| panic!("no {field}: {error}"));
                assert_eq!(has_chinese(text), is_chinese, "{error}");
            }
        }
        chinese
    }

    /// The machine's status, and its window in one shape for both: `known`,
    /// `as_of`, `open`, `fullscreen`, `resizes`, `current_width` and
    /// `current_height`.
    pub fn status_in(&self, machine: Machine, lang: &str) -> (Value, Value) {
        let (method, params) = match machine {
            Workspace => ("env.status", json!({"env": "dev"})),
            Peer => ("target.status", json!({"env": "dev", "name": "t1"})),
        };
        let answer = self.client.call_in_lang(method, params, lang);
        let status = result(&answer).clone();
        let window = match machine {
            Peer => status["window"].clone(),
            Workspace => {
                let display = &status["display"];
                assert_eq!(display["width"], 1280, "{status}");
                assert_eq!(display["height"], 800, "{status}");
                json!({
                    "known": display["window_known"],
                    "as_of": display["window_as_of"],
                    "open": display["window_open"],
                    "fullscreen": display["fullscreen"],
                    "resizes": display["resizes"],
                    "current_width": display["current_width"],
                    "current_height": display["current_height"],
                })
            }
        };
        (status, window)
    }

    pub fn status(&self, machine: Machine) -> (Value, Value) {
        self.status_in(machine, "en")
    }

    pub fn until(&self, what: &str, done: impl FnMut() -> bool) {
        assert!(
            wait_until(LONG, done),
            "{what}: {:#?}",
            self.helpers.timeline()
        );
    }

    /// Wait until the helper has read `count` window commands.
    pub fn until_received(&self, machine: Machine, count: usize) {
        self.until("the helper has the command", || {
            self.helpers.app_commands(machine.helper()).len() >= count
        });
    }

    /// Call a method over the socket and take its answer or its error.
    pub fn call_as(&self, actor: &str, method: &str, params: Value) -> Result<Value, Value> {
        answer_of(self.client.call_as(method, params, actor))
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Value, Value> {
        self.call_as("user", method, params)
    }

    /// The same on a thread of its own, in English.
    pub fn call_apart(&self, method: &str, params: Value) -> mpsc::Receiver<Result<Value, Value>> {
        let (sender, answer) = mpsc::channel();
        let client = Client::new(self.runtime.socket_path());
        let method = method.to_string();
        std::thread::spawn(move || {
            let _ = sender.send(answer_of(client.call_in_lang(&method, params, "en")));
        });
        answer
    }

    /// `target.input` to `t1`.
    pub fn input_as(&self, actor: &str, what: Value) -> Result<Value, Value> {
        self.call_as(actor, "target.input", to_t1(what))
    }

    pub fn owner(&self) -> Value {
        result(&self.client.call("env.status", json!({"env": "dev"})))["owner"].clone()
    }

    /// Wait until `method` holds a slot of the workspace, beside another
    /// request that holds one all the while. Asks without taking anything.
    pub fn until_running(&self, method: &str) {
        self.until("the request holds its slot", || {
            let held = self
                .supervisor()
                .reserve_workspace_kind("dev", Duration::ZERO, "a look")
                .err()
                .expect("a request is under way");
            held.message.contains(method)
        });
    }

    /// The lines of the history that `method` has, oldest first.
    pub fn history(&self, method: &str) -> Vec<Value> {
        let ledger = self.ledger();
        assert!(ledger.wait_record(ledger.last_record(), LONG));
        let mut lines = oplog(self.fixture.home.path());
        lines.retain(|line| line["method"] == method);
        lines
    }
}

pub fn state(open: bool, fullscreen: bool) -> Value {
    json!({"open": open, "fullscreen": fullscreen, "resizes": false,
        "width": 1280, "height": 800})
}

pub fn answer_of(frame: Value) -> Result<Value, Value> {
    match frame.get("error") {
        Some(error) => Err(error.clone()),
        None => Ok(result(&frame).clone()),
    }
}

pub fn to_t1(mut params: Value) -> Value {
    params["env"] = json!("dev");
    params["name"] = json!("t1");
    params
}
