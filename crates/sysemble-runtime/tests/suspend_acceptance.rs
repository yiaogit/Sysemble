//! `env.suspend` and `target.suspend` over the scripted helper (design 0028):
//! the memory is kept with the disk it belongs to and goes on once; what is
//! refused and what drops it; and what a runtime that starts again finds.

mod support;
mod window_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_api::i18n::has_chinese;
use sysemble_api::Lang;
use sysemble_runtime::supervisor::window::WindowGate;
use sysemble_runtime::InProcessIdentity;
use window_support::Machine::{Peer, Workspace};
use window_support::*;

const BOTH: [Machine; 2] = [Workspace, Peer];

fn method(machine: Machine) -> &'static str {
    match machine {
        Workspace => "env.suspend",
        Peer => "target.suspend",
    }
}

fn dev() -> Value {
    json!({"env": "dev"})
}

/// What each kind of machine keeps where: its directory, its disk.
fn dir(home: &Path, machine: Machine) -> PathBuf {
    match machine {
        Workspace => home.join("workspaces/dev"),
        Peer => home.join("targets/dev/t1/peer"),
    }
}

fn disk(home: &Path, machine: Machine) -> PathBuf {
    dir(home, machine).join(match machine {
        Workspace => "vm-disk.img",
        Peer => "disk.img",
    })
}

trait Suspending {
    fn home(&self) -> &Path;
    fn asked(&self, machine: Machine, action: &str, lang: Lang) -> Result<Value, Value>;
    fn act(&self, machine: Machine, action: &str) -> Value;
    fn refused_to(&self, machine: Machine, action: &str, code: &str) -> Value;
    fn suspension(&self, machine: Machine) -> Value;
    fn memory(&self, machine: Machine) -> Value;
    fn starts(&self, machine: Machine) -> usize;
    fn script(&self, machine: Machine, file: &str, text: &str);
    fn rows(&self, session: &str) -> Vec<String>;
    fn files(&self, machine: Machine) -> Vec<String>;
}

impl Suspending for Bench {
    fn home(&self) -> &Path {
        self.fixture.home.path()
    }

    fn asked(&self, machine: Machine, action: &str, lang: Lang) -> Result<Value, Value> {
        self.runtime
            .runtime()
            .call_in_process_in(
                method(machine),
                machine.params(json!({"action": action})),
                InProcessIdentity::User,
                Some(lang),
            )
            .map_err(|error| serde_json::to_value(error.into_body()).unwrap())
    }

    fn act(&self, machine: Machine, action: &str) -> Value {
        self.asked(machine, action, Lang::En)
            .unwrap_or_else(|error| panic!("{machine:?} {action}: {error}"))
    }

    /// The refusal in Chinese; each language is told in its own.
    fn refused_to(&self, machine: Machine, action: &str, code: &str) -> Value {
        let mut last = Value::Null;
        for (lang, chinese) in [(Lang::En, false), (Lang::Zh, true)] {
            last = self.asked(machine, action, lang).expect_err("refused");
            assert_eq!(last["code"], code, "{last}");
            for field in ["message", "next"] {
                let text = last[field].as_str().unwrap_or_else(|| panic!("{last}"));
                assert_eq!(has_chinese(text), chinese, "{last}");
            }
        }
        last
    }

    fn suspension(&self, machine: Machine) -> Value {
        self.status(machine).0["suspend"].clone()
    }

    /// The word in the guest's memory.
    fn memory(&self, machine: Machine) -> Value {
        self.status(machine);
        self.helpers
            .timeline()
            .iter()
            .rev()
            .find(|line| line["who"] == machine.helper() && line["sent"]["cmd"] == "status")
            .expect("a status")["sent"]["memory"]
            .clone()
    }

    fn starts(&self, machine: Machine) -> usize {
        self.helpers
            .places(|line| line["who"] == machine.helper() && line["sent"]["event"] == "ready")
            .len()
    }

    fn script(&self, machine: Machine, file: &str, text: &str) {
        let path = self
            .home()
            .join("stand-in/helpers")
            .join(machine.helper())
            .join(file);
        fs::write(path, text).unwrap();
    }

    /// The summaries of the rows of both methods that `session` left.
    fn rows(&self, session: &str) -> Vec<String> {
        oplog(self.home())
            .iter()
            .filter(|line| {
                line["session"] == session
                    && (line["method"] == "env.suspend" || line["method"] == "target.suspend")
            })
            .map(|line| {
                assert_eq!(line["target"], "dev", "{line}");
                line["summary"].as_str().unwrap().to_string()
            })
            .collect()
    }

    /// What is in the machine's directory of all this.
    fn files(&self, machine: Machine) -> Vec<String> {
        files_of(self.home(), machine)
    }
}

fn files_of(home: &Path, machine: Machine) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir(home, machine))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("suspend") || name.contains("resuming"))
        .collect();
    names.sort();
    names
}

// ---- Suspend and resume.

#[test]
fn a_machine_goes_on_from_the_memory_and_the_disk_it_was_suspended_with() {
    for machine in BOTH {
        let bench = Bench::new(machine, "suspend");
        fs::write(bench.home().join("stand-in/guest-writes"), "").unwrap();
        let word = bench.memory(machine);
        let before = bench.suspension(machine);
        assert_eq!(before, json!({"suspended": false, "supported": true}));
        fs::write(disk(bench.home(), machine), "disk then\n").unwrap();

        let done = bench.act(machine, "suspend");
        assert_eq!(done["suspended"], true, "{done}");
        assert!(done["bytes"].as_u64().unwrap() > 0, "{done}");
        assert!(done["since"].as_str().unwrap().ends_with('Z'), "{done}");
        // The power was cut: the guest was not shut down and wrote nothing.
        let read = |machine| fs::read_to_string(disk(bench.home(), machine)).unwrap();
        assert_eq!(read(machine), "disk then\n");
        let status = bench.suspension(machine);
        assert_eq!(
            status,
            json!({"suspended": true, "since": done["since"], "bytes": done["bytes"],
                "supported": true, "resumable": true})
        );
        assert_eq!(bench.status(machine).0["state"], "stopped");
        // The helper is gone, and its memory out of the budget.
        assert_eq!(
            bench.supervisor().windows().gate(&machine.key()),
            WindowGate::Closed
        );
        assert_eq!(bench.files(machine), ["suspended"]);

        // The serial log and the address are what they were.
        let starts = bench.starts(machine);
        let done = bench.act(machine, "resume");
        assert_eq!(done["suspended"], false, "{done}");
        assert_eq!(bench.starts(machine), starts + 1);
        assert_eq!(bench.memory(machine), word);
        assert_eq!(read(machine), "disk then\n");
        assert_eq!(bench.suspension(machine), before);
        assert_eq!(bench.files(machine), Vec::<String>::new());
        bench.open(machine);
        assert_eq!(bench.gate(machine), WindowGate::Open);

        // And once more: the first one was used up.
        bench.act(machine, "suspend");
        assert_eq!(bench.gate(machine), WindowGate::Closed);
        bench.act(machine, "resume");
        assert_eq!(bench.memory(machine), word);
    }
}

/// What design 0029 may give a machine beside the usual devices: a memory
/// goes on only in a machine that has the same ones.
#[test]
fn a_machine_goes_on_with_the_devices_it_had() {
    let args = |bench: &Bench, machine| {
        let text = fs::read_to_string(dir(bench.home(), machine).join("helper-args.txt")).unwrap();
        let words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
        let card = words
            .iter()
            .position(|word| word == "--outbound-mac")
            .map(|at| words[at + 1].clone());
        (card, words.iter().any(|word| word == "--sound"))
    };

    let bench = Bench::made("suspend-sound", LONG, |_| {});
    bench.up("dev", json!({"display": true, "sound": true}));
    bench.take_over();
    assert_eq!(args(&bench, Workspace), (None, true));
    bench.act(Workspace, "suspend");
    bench.act(Workspace, "resume");
    assert_eq!(args(&bench, Workspace), (None, true));

    let in_app = |bench: &Bench, method: &str, params: Value| {
        bench
            .runtime
            .runtime()
            .call_in_process_in(method, params, InProcessIdentity::User, Some(Lang::En))
            .unwrap_or_else(|error| panic!("{method}: {:?}", error.into_body()))
    };
    let definition = PEER.replace("network: none\n", "outbound: true\nsound: true\n");
    fs::write(bench.fixture.repo.join("out.yaml"), definition).unwrap();
    in_app(
        &bench,
        "target.up",
        json!({"env": "dev", "name": "t1", "file": "out.yaml"}),
    );
    let first = args(&bench, Peer);
    assert!(first.0.is_some() && first.1, "{first:?}");
    bench.act(Peer, "suspend");
    // It was let out by the user, and it is the user who has it go on.
    bench.act(Peer, "resume");
    assert_eq!(args(&bench, Peer), first);
    let status = bench.status(Peer).0;
    assert_eq!(status["peer"]["outbound"], true, "{status}");
    assert_eq!(status["peer"]["sound"], true, "{status}");
    // The next boot is another matter: an agent has to ask again.
    bench.act(Peer, "suspend");
    bench.act(Peer, "resume");
    bench
        .call(
            "target.down",
            json!({"env": "dev", "name": "t1", "keep": true}),
        )
        .unwrap();
    in_app(&bench, "env.handback", dev());
    let asked = bench
        .call_as("agent", "target.up", json!({"env": "dev", "name": "t1"}))
        .unwrap_err();
    assert_eq!(asked["code"], "SYSEMBLE_APPROVAL_REQUIRED", "{asked}");
}

#[test]
fn a_forward_is_closed_when_its_machine_is_suspended() {
    for machine in BOTH {
        let bench = Bench::made(&format!("suspend-fwd-{}", machine.helper()), LONG, |_| {});
        bench.up("dev", json!({"display": true}));
        if machine == Peer {
            let definition = PEER.replace("network: none\n", "");
            fs::write(bench.fixture.repo.join("ssh.yaml"), definition).unwrap();
            bench.target_up("t1", "ssh.yaml");
        }
        bench.take_over();
        let method = match machine {
            Workspace => "env.forward",
            Peer => "target.forward",
        };
        let add = || {
            bench
                .runtime
                .runtime()
                .call_in_process_in(
                    method,
                    machine.params(json!({"action": "add", "guest_port": 80})),
                    InProcessIdentity::User,
                    Some(Lang::En),
                )
                .map_err(|error| serde_json::to_value(error.into_body()).unwrap())
        };
        let open = || bench.supervisor().forwards().into_machine(&machine.key());
        let port = add().unwrap()["forward"]["host_port"].as_u64().unwrap() as u16;
        assert_eq!(open().len(), 1);
        bench.act(machine, "suspend");
        assert!(open().is_empty());
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
        let last = oplog(bench.home())
            .into_iter()
            .rfind(|row| row["method"] == method)
            .unwrap();
        assert!(
            last["summary"]
                .as_str()
                .unwrap()
                .ends_with("(the machine is suspended)"),
            "{last}"
        );
        // Not while it is suspended, and not by itself afterwards.
        let refused = add().unwrap_err();
        assert_eq!(refused["code"], "SYSEMBLE_BUSY", "{refused}");
        assert!(
            refused["message"].as_str().unwrap().contains("suspended"),
            "{refused}"
        );
        bench.act(machine, "resume");
        assert!(open().is_empty());
        add().unwrap();
    }
}

#[test]
fn a_request_that_changes_nothing_succeeds() {
    for machine in BOTH {
        let bench = Bench::new(machine, "again");
        let starts = bench.starts(machine);
        for action in ["resume", "discard"] {
            assert_eq!(bench.act(machine, action)["suspended"], false);
        }
        let first = bench.act(machine, "suspend");
        let second = bench.act(machine, "suspend");
        assert_eq!(first["since"], second["since"]);
        assert_eq!(bench.starts(machine), starts);
        bench.act(machine, "discard");
        assert_eq!(bench.act(machine, "discard")["suspended"], false);
        let error = bench.refused_to(machine, "resume", "SYSEMBLE_INVALID_ARGUMENT");
        assert_eq!(error["next"], "照平常的办法启动它");
        bench.refused_to(machine, "suspend", "SYSEMBLE_BUSY");
    }
}

#[test]
fn discarding_leaves_a_stopped_machine_with_the_disk_of_that_moment() {
    for machine in BOTH {
        let bench = Bench::new(machine, "discard");
        fs::write(disk(bench.home(), machine), "disk then\n").unwrap();
        bench.act(machine, "suspend");
        // A resume that got as far as writing to the disk.
        bench.script(machine, "restore-fails", "no such luck");
        // Asked once: only the next start fails.
        let error = bench.asked(machine, "resume", Lang::En).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{error}");
        let read = || fs::read_to_string(disk(bench.home(), machine)).unwrap();
        assert_ne!(read(), "disk then\n");
        bench.act(machine, "discard");
        assert_eq!(read(), "disk then\n");
        assert_eq!(bench.files(machine), Vec::<String>::new());
        let status = bench.suspension(machine);
        assert_eq!(status["suspended"], false, "{status}");
        // Only a running helper can say.
        assert_eq!(status["supported"], Value::Null, "{status}");
        assert!(status["reason"].is_string(), "{status}");
        assert_eq!(bench.status(machine).0["state"], "stopped");
    }
}

#[test]
fn a_resume_that_fails_leaves_the_machine_suspended_and_can_be_tried_again() {
    for machine in BOTH {
        let bench = Bench::new(machine, "retry");
        let word = bench.memory(machine);
        fs::write(disk(bench.home(), machine), "disk then\n").unwrap();
        bench.act(machine, "suspend");
        bench.script(machine, "restore-fails", "no such luck");
        let error = bench.asked(machine, "resume", Lang::En).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{error}");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("no such luck"), "{message}");
        assert_eq!(bench.suspension(machine)["suspended"], true);
        assert_eq!(bench.status(machine).0["state"], "stopped");
        bench.act(machine, "resume");
        assert_eq!(bench.memory(machine), word);
        assert_eq!(
            fs::read_to_string(disk(bench.home(), machine)).unwrap(),
            "disk then\n"
        );
    }
}

/// The key to a machine's memory is there only while the screen is not
/// locked: both ways say so, and leave the machine as it was.
#[test]
fn with_the_screen_locked_nothing_is_kept_and_nothing_is_lost() {
    let locked = "the screen of this Mac is locked, and more of that";
    for machine in BOTH {
        let bench = Bench::new(machine, "locked");
        let word = bench.memory(machine);
        bench.helpers.rule(
            machine.helper(),
            json!({"cmd": "save", "error": locked, "kind": "locked"}),
        );
        let error = bench.asked(machine, "suspend", Lang::En).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
        assert_eq!(error["next"], "unlock the screen and try again", "{error}");
        assert_eq!(bench.memory(machine), word);
        assert_eq!(bench.files(machine), Vec::<String>::new());

        bench.act(machine, "suspend");
        bench.script(machine, "restore-fails", locked);
        let error = bench.asked(machine, "resume", Lang::En).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
        assert_eq!(bench.suspension(machine)["suspended"], true);
        bench.act(machine, "resume");
        assert_eq!(bench.memory(machine), word);
    }
}

// ---- A suspend that comes to nothing.

#[test]
fn a_machine_whose_memory_was_not_kept_goes_on() {
    for machine in BOTH {
        let bench = Bench::new(machine, "not-kept");
        let word = bench.memory(machine);
        bench.helpers.rule(
            machine.helper(),
            json!({"cmd": "save", "error": "no such luck", "kind": "failed"}),
        );
        let error = bench.asked(machine, "suspend", Lang::En).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{error}");
        assert!(error["message"].as_str().unwrap().contains("no such luck"));
        assert_eq!(bench.files(machine), Vec::<String>::new());
        // It was told to go on, it answers, and it can be suspended.
        let told = bench.helpers.received(machine.helper());
        assert!(told.iter().any(|line| line["cmd"] == "resume"), "{told:?}");
        assert_eq!(bench.memory(machine), word);
        assert_eq!(bench.suspension(machine)["suspended"], false);
        bench.act(machine, "suspend");
        bench.act(machine, "resume");
        assert_eq!(bench.memory(machine), word);
    }
}

#[test]
fn a_save_that_is_not_answered_in_time_keeps_nothing() {
    for machine in BOTH {
        let bench = Bench::with_config(machine, "silent", LONG, |config| {
            config.suspend_timeout = Duration::from_millis(300);
        });
        bench
            .helpers
            .rule(machine.helper(), json!({"cmd": "save", "never": true}));
        let error = bench.refused_to_once(machine);
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
        assert_eq!(bench.files(machine), Vec::<String>::new());
        assert_eq!(
            bench.status(machine).0["state"],
            match machine {
                Workspace => "ready",
                Peer => "running",
            }
        );
    }
}

trait Once {
    fn refused_to_once(&self, machine: Machine) -> Value;
}

impl Once for Bench {
    fn refused_to_once(&self, machine: Machine) -> Value {
        self.asked(machine, "suspend", Lang::En)
            .expect_err("refused")
    }
}

#[test]
fn other_workspaces_are_served_while_the_memory_is_written() {
    for machine in BOTH {
        let bench = Bench::new(machine, "meanwhile");
        bench.up("ops", json!({"display": true}));
        bench
            .helpers
            .rule(machine.helper(), json!({"cmd": "save", "until": "go"}));
        std::thread::scope(|scope| {
            let suspending = scope.spawn(|| bench.act(machine, "suspend"));
            bench.until("the helper has the command", || {
                bench
                    .helpers
                    .received(machine.helper())
                    .iter()
                    .any(|line| line["cmd"] == "save")
            });
            let ops = bench.call("env.status", json!({"env": "ops"})).unwrap();
            assert_eq!(ops["suspend"]["supported"], true, "{ops}");
            bench.up("more", json!({}));
            // The same workspace: nothing gets in between.
            let state = bench.call("env.status", dev()).unwrap()["state"].clone();
            if machine == Workspace {
                assert_eq!(state, "stopping");
            }
            for (method, params) in [
                ("env.checkpoint", dev()),
                ("env.exec", json!({"env": "dev", "argv": ["true"]})),
                ("env.down", dev()),
            ] {
                let error = bench.call(method, params).unwrap_err();
                assert_eq!(error["code"], "SYSEMBLE_BUSY", "{method}: {error}");
            }
            for kind in BOTH {
                if kind == Workspace || machine == Peer {
                    let error = bench.asked(kind, "suspend", Lang::En).unwrap_err();
                    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
                }
            }
            let error = bench.call("env.handback", dev());
            bench.helpers.let_go("go");
            suspending.join().unwrap();
            assert_eq!(error.unwrap_err()["code"], "SYSEMBLE_BUSY");
        });
        assert_eq!(bench.suspension(machine)["suspended"], true);
    }
}

// ---- What is refused beforehand.

#[test]
fn only_the_app_while_the_user_is_in_control() {
    for machine in BOTH {
        let bench = Bench::empty(&format!("control-{}", machine.helper()), LONG);
        bench.up("dev", json!({"display": true}));
        bench.target_up("t1", "peer.yaml");
        for action in ["suspend", "resume", "discard"] {
            let error = bench.refused_to(machine, action, "SYSEMBLE_INVALID_ARGUMENT");
            assert_eq!(error["next"], "先接管");
            // Over the socket, whoever it says it is.
            let params = machine.params(json!({"action": action}));
            let error = bench.call_as("agent", method(machine), params).unwrap_err();
            assert_eq!(error["code"], "SYSEMBLE_USER_IN_CONTROL", "{error}");
        }
    }
}

#[test]
fn machines_of_another_kind_are_refused() {
    let bench = Bench::empty("kinds", LONG);
    bench.up("dev", json!({}));
    bench.target_up("t1", "emulated.yaml");
    bench.take_over();
    let error = bench.refused_to(Workspace, "suspend", "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(error["message"], "这台工位没有显示器");
    let status = bench.call("env.status", dev()).unwrap();
    assert_eq!(status["suspend"]["supported"], false, "{status}");
    let error = bench.refused_to(Peer, "suspend", "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(error["details"]["backend"], "emulated", "{error}");
    let status = bench.call("target.status", to_t1(json!({}))).unwrap();
    assert_eq!(status.get("suspend"), None, "{status}");
    for (name, params) in [
        ("env.suspend", json!({"env": "nobody", "action": "suspend"})),
        (
            "target.suspend",
            json!({"env": "dev", "name": "t9", "action": "suspend"}),
        ),
    ] {
        let error = bench.call(name, params).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_NOT_FOUND", "{error}");
    }
}

#[test]
fn a_machine_that_cannot_be_saved_says_why_and_is_left_alone() {
    for machine in BOTH {
        let bench = Bench::new(machine, "cannot");
        // Before it starts; what the running one said stands until then.
        bench.script(
            machine,
            "save_restore.json",
            &json!({"supported": false, "kind": "configuration", "error": "no such luck",
                "blocked_by": ["directory_shares"]})
            .to_string(),
        );
        bench.act(machine, "suspend");
        bench.act(machine, "resume");
        let status = bench.suspension(machine);
        assert_eq!(status["supported"], false, "{status}");
        let reason = status["reason"].as_str().unwrap();
        assert!(reason.contains("directory_shares"), "{reason}");
        assert!(reason.contains("no such luck"), "{reason}");
        let saves = || {
            let mut told = bench.helpers.received(machine.helper());
            told.retain(|line| line["cmd"] == "save");
            told.len()
        };
        let before = saves();
        let error = bench.refused_to(machine, "suspend", "SYSEMBLE_HOST_UNSUPPORTED");
        assert!(error["message"].as_str().unwrap().contains("no such luck"));
        assert_eq!(saves(), before);
    }
}

#[test]
fn the_host_must_have_room_for_the_memory() {
    for machine in BOTH {
        let bench = Bench::with_config(machine, "room", LONG, |config| {
            config.suspend_free_bytes = Some(1 << 30);
        });
        let error = bench.refused_to(machine, "suspend", "SYSEMBLE_BUDGET_EXCEEDED");
        assert_eq!(error["details"]["free_bytes"], 1u64 << 30, "{error}");
        let needed = error["details"]["needed_bytes"].as_u64().unwrap();
        // The memory and the margin; on this host the disk is copied, too.
        assert!(needed >= (512 << 20) + (1 << 30), "{needed}");
        assert_eq!(bench.suspension(machine)["suspended"], false);
    }
}

#[test]
fn a_job_or_a_command_under_way_is_not_cut_off() {
    let bench = Bench::empty("jobs", LONG);
    bench.up("dev", json!({"display": true}));
    let detached = bench
        .call(
            "env.exec",
            json!({"env": "dev", "argv": ["sleep", "30"], "detach": true}),
        )
        .unwrap();
    bench.take_over();
    let error = bench.refused_to(Workspace, "suspend", "SYSEMBLE_BUSY");
    assert_eq!(
        error["details"]["jobs"],
        json!([detached["job"]]),
        "{error}"
    );
    bench
        .call("job.cancel", json!({"job": detached["job"]}))
        .unwrap();
    {
        let _command = bench
            .supervisor()
            .reserve_shared("dev", "env.exec")
            .unwrap();
        bench.refused_to(Workspace, "suspend", "SYSEMBLE_BUSY");
    }
    bench.act(Workspace, "suspend");
}

#[test]
fn a_window_that_cannot_be_closed_keeps_the_machine_running() {
    for machine in BOTH {
        let bench = Bench::new(machine, "stuck");
        bench.open(machine);
        bench.helpers.rule(
            machine.helper(),
            json!({"cmd": "window", "match": {"action": "close"}, "error": "stuck"}),
        );
        let error = bench.asked(machine, "suspend", Lang::En).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{error}");
        assert_eq!(bench.gate(machine), WindowGate::Open);
        // Next time it closes, before the memory is written.
        bench.act(machine, "suspend");
        let closed = bench
            .helpers
            .places(|line| line["who"] == machine.helper() && line["sent"]["kind"] == "close");
        let saved = bench
            .helpers
            .places(|line| line["who"] == machine.helper() && line["got"]["cmd"] == "save");
        assert!(closed[0] < saved[0], "{closed:?} {saved:?}");
        let history = bench.history(machine.method());
        let last = history.last().unwrap();
        assert_eq!(last["session"], "system", "{last}");
        assert!(
            last["summary"].as_str().unwrap().contains("suspend"),
            "{last}"
        );
    }
}

// ---- What is refused, and what is not, while a machine is suspended.

#[test]
fn a_suspended_workspace_is_busy_for_everything_that_needs_it() {
    let bench = Bench::new(Workspace, "refusals");
    bench.act(Workspace, "suspend");
    for (method, params) in [
        ("env.exec", json!({"env": "dev", "argv": ["true"]})),
        ("env.run", json!({"env": "dev", "script": "true"})),
        ("env.inspect", dev()),
        ("env.frame", dev()),
        ("env.checkpoint", dev()),
        ("env.handback", dev()),
        ("env.handback", json!({"env": "dev", "discard": true})),
        ("env.window", json!({"env": "dev", "action": "open"})),
        ("target.up", json!({"env": "dev", "file": "peer.yaml"})),
        (
            "env.up",
            json!({"name": "dev", "repo": bench.fixture.repo.display().to_string()}),
        ),
    ] {
        let error = bench.call(method, params).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{method}: {error}");
        assert!(
            error["message"].as_str().unwrap().contains("挂起"),
            "{method}: {error}"
        );
        assert!(
            error["next"].as_str().unwrap().contains("丢弃"),
            "{method}: {error}"
        );
        // The agent is told what it is told whenever the user is in control.
    }
    // A comparison with the disk as it is now takes a snapshot of it.
    let diff = bench
        .call("env.diff", json!({"env": "dev", "from": "c1"}))
        .unwrap();
    let job = bench.client.wait_job(diff["job"].as_str().unwrap(), 20);
    assert_eq!(job["result"]["error"]["code"], "SYSEMBLE_BUSY", "{job}");
    let error = bench
        .call_as("agent", "env.exec", json!({"env": "dev", "argv": ["true"]}))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_USER_IN_CONTROL", "{error}");
    // Nothing of it changed anything, and it is in no list of checkpoints.
    assert_eq!(bench.owner(), "user");
    let kept = bench.call("env.checkpoints", dev()).unwrap();
    assert_eq!(kept["checkpoints"].as_array().unwrap().len(), 1, "{kept}");
    let list = bench.call("env.list", json!({})).unwrap();
    assert_eq!(list["envs"][0]["suspended"], true, "{list}");
    bench.act(Workspace, "resume");
    bench.call("env.handback", dev()).unwrap();
    assert_eq!(bench.owner(), "agent");
}

#[test]
fn a_suspended_target_is_busy_and_keeps_the_workspace_from_the_agent() {
    let bench = Bench::new(Peer, "target-refusals");
    bench.act(Peer, "suspend");
    for (method, params) in [
        ("target.frame", json!({})),
        ("target.input", json!({"text": "a"})),
        ("target.window", json!({"action": "open"})),
        ("target.up", json!({})),
        ("target.up", json!({"file": "peer.yaml"})),
    ] {
        let error = bench.call(method, to_t1(params)).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{method}: {error}");
        assert!(
            error["message"].as_str().unwrap().contains("`t1` 挂起"),
            "{method}: {error}"
        );
    }
    bench.call("target.serial", to_t1(json!({}))).unwrap();
    let error = bench.call("env.handback", dev()).unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
    assert_eq!(error["next"], "先继续或丢弃挂起的内存，再交还");
    assert_eq!(bench.owner(), "user");
    // The workspace itself runs, and its disk can be kept.
    bench.call("env.checkpoint", dev()).unwrap();
    bench.act(Peer, "discard");
    bench.call("env.handback", dev()).unwrap();
}

#[test]
fn a_workspace_waits_for_its_peer_targets_and_they_for_it() {
    let bench = Bench::new(Peer, "order");
    let word = bench.memory(Peer);
    let error = bench.refused_to(Workspace, "suspend", "SYSEMBLE_BUSY");
    assert_eq!(error["details"]["targets"], json!(["t1"]), "{error}");
    bench.act(Peer, "suspend");
    bench.act(Workspace, "suspend");
    let error = bench.refused_to(Peer, "resume", "SYSEMBLE_BUSY");
    assert!(error["next"].as_str().unwrap().contains("工位"), "{error}");
    assert_eq!(bench.suspension(Peer)["suspended"], true);
    let listed = || bench.call("target.list", dev()).unwrap()["targets"][0].clone();
    assert_eq!(listed()["state"], "stopped");
    assert_eq!(listed()["suspended"], true);
    bench.act(Workspace, "resume");
    assert_eq!(listed()["suspended"], true);
    bench.act(Peer, "resume");
    assert_eq!(listed()["state"], "running");
    assert_eq!(listed().get("suspended"), None);
    assert_eq!(bench.memory(Peer), word);
}

#[test]
fn an_emulated_target_is_paused_with_its_workspace() {
    let bench = Bench::empty("emulated", LONG);
    bench.up("dev", json!({"display": true}));
    bench.target_up("t1", "emulated.yaml");
    bench.take_over();
    bench.act(Workspace, "suspend");
    let target = || {
        (
            bench.call("target.status", to_t1(json!({}))).unwrap()["state"].clone(),
            bench.call("target.list", dev()).unwrap()["targets"][0]["state"].clone(),
        )
    };
    assert_eq!(target(), (json!("paused"), json!("paused")));
    bench.act(Workspace, "resume");
    assert_eq!(target(), (json!("running"), json!("running")));
    bench.act(Workspace, "suspend");
    bench.act(Workspace, "discard");
    assert_eq!(target(), (json!("stopped"), json!("stopped")));
}

// ---- What drops it.

#[test]
fn stopping_removing_and_another_disk_drop_the_memory() {
    for (method, params, row) in [
        ("env.down", dev(), "挂起的内存丢弃了（停机）"),
        ("env.rm", dev(), "挂起的内存丢弃了（删除）"),
        (
            "env.restore",
            json!({"env": "dev", "checkpoint": "c1"}),
            "挂起的内存丢弃了（恢复）",
        ),
        ("env.reset", dev(), "挂起的内存丢弃了（重置）"),
    ] {
        let bench = Bench::new(Peer, &format!("drop-{}", method.replace('.', "-")));
        fs::write(disk(bench.home(), Peer), "target then\n").unwrap();
        bench.act(Peer, "suspend");
        bench.act(Workspace, "suspend");
        bench
            .call(method, params)
            .unwrap_or_else(|error| panic!("{method}: {error}"));
        assert_eq!(
            bench.rows("system"),
            [row.to_string(), format!("t1: {row}")],
            "{method}"
        );
        match method {
            "env.rm" => continue,
            "env.down" => {
                // The target is kept, stopped, with the disk of that moment.
                assert_eq!(bench.files(Peer), Vec::<String>::new());
                let now = fs::read_to_string(disk(bench.home(), Peer)).unwrap();
                assert_eq!(now, "target then\n");
            }
            _ => assert!(!dir(bench.home(), Peer).exists(), "{method}"),
        }
        assert_eq!(bench.files(Workspace), Vec::<String>::new());
        let status = bench.call("env.status", dev()).unwrap();
        assert_eq!(status["state"], "stopped", "{status}");
        assert_eq!(status["suspend"]["suspended"], false, "{status}");
        bench.up("dev", json!({"display": true}));
    }
}

#[test]
fn stopping_a_suspended_target_drops_its_memory() {
    for keep in [true, false] {
        let bench = Bench::new(Peer, &format!("target-down-{keep}"));
        fs::write(disk(bench.home(), Peer), "disk then\n").unwrap();
        bench.act(Peer, "suspend");
        bench
            .call("target.down", to_t1(json!({"keep": keep})))
            .unwrap();
        assert_eq!(bench.rows("system"), ["t1: 挂起的内存丢弃了（停机）"]);
        assert_eq!(disk(bench.home(), Peer).exists(), keep);
        if keep {
            assert_eq!(bench.files(Peer), Vec::<String>::new());
            bench.call("target.up", to_t1(json!({}))).unwrap();
        }
    }
}

// ---- Only where it was kept.

#[test]
fn a_memory_kept_elsewhere_is_only_good_for_discarding() {
    for machine in BOTH {
        for (field, told) in [
            ("host", "宿主"),
            ("system", "宿主的系统版本"),
            ("helper", "辅助进程"),
            ("cpus", "cpus"),
        ] {
            let bench = Bench::new(machine, &format!("elsewhere-{field}"));
            bench.act(machine, "suspend");
            let path = dir(bench.home(), machine).join("suspended/suspended.json");
            let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let place = if field == "cpus" {
                &mut record["machine"][field]
            } else {
                &mut record[field]
            };
            assert!(!place.as_str().unwrap().is_empty(), "{field}");
            *place = json!("another");
            fs::write(&path, record.to_string()).unwrap();

            let status = bench.suspension(machine);
            assert_eq!(status["suspended"], true, "{status}");
            assert_eq!(status["resumable"], false, "{status}");
            assert!(status["reason"].is_string(), "{status}");
            let starts = bench.starts(machine);
            let error = bench.refused_to(machine, "resume", "SYSEMBLE_HOST_UNSUPPORTED");
            assert_eq!(error["details"]["changed"], json!([field]), "{error}");
            let message = error["message"].as_str().unwrap();
            assert!(message.ends_with(told), "{message}");
            assert_eq!(bench.starts(machine), starts);
            bench.act(machine, "discard");
        }
    }
}

#[test]
fn resuming_needs_room_in_the_budget() {
    for machine in BOTH {
        let bench = Bench::with_config(machine, "budget", LONG, |config| {
            config.limits.max_memory_mb = 10_000;
        });
        bench.act(machine, "suspend");
        // Its memory is free for others.
        let taken = if machine == Workspace { 9_000 } else { 5_800 };
        bench.up("ops", json!({"memory_mb": taken}));
        let error = bench.asked(machine, "resume", Lang::En).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUDGET_EXCEEDED", "{error}");
        assert_eq!(bench.suspension(machine)["suspended"], true);
        bench.call("env.down", json!({"env": "ops"})).unwrap();
        bench.act(machine, "resume");
    }
}

// ---- The runtime starts again.

#[test]
fn a_suspended_machine_is_still_suspended_when_the_runtime_starts_again() {
    for machine in BOTH {
        let bench = Bench::new(machine, "restart");
        let word = bench.memory(machine);
        fs::write(disk(bench.home(), machine), "disk then\n").unwrap();
        let since = bench.act(machine, "suspend")["since"].clone();
        let bench = bench.restarted(|_| {});
        assert_eq!(bench.owner(), "user");
        assert_eq!(bench.suspension(machine)["since"], since);
        if machine == Peer {
            // The workspace was stopped with the runtime.
            bench.refused_to(Peer, "resume", "SYSEMBLE_BUSY");
            bench.up("dev", json!({}));
        }
        bench.act(machine, "resume");
        assert_eq!(bench.memory(machine), word);
        assert_eq!(
            fs::read_to_string(disk(bench.home(), machine)).unwrap(),
            "disk then\n"
        );
    }
}

#[test]
fn everything_in_a_suspended_workspace_survives_the_restart_with_it() {
    let bench = Bench::new(Peer, "restart-both");
    let word = bench.memory(Peer);
    bench.act(Peer, "suspend");
    bench.act(Workspace, "suspend");
    let bench = bench.restarted(|_| {});
    bench.act(Workspace, "resume");
    bench.act(Peer, "resume");
    assert_eq!(bench.memory(Peer), word);
}

#[test]
fn what_a_suspend_cut_short_has_left_is_removed() {
    for machine in BOTH {
        let bench = Bench::new(machine, "half");
        if machine == Peer {
            // Something that lets the target's record live through it.
            bench.act(Workspace, "resume");
        }
        let bench = bench.restarted(|home| {
            let making = dir(home, machine).join("suspending");
            fs::create_dir(&making).unwrap();
            fs::write(making.join("memory.vzstate"), "half a mem").unwrap();
        });
        assert_eq!(files_in(&bench, machine), Vec::<String>::new());
        assert_eq!(
            bench.call("env.status", dev()).unwrap()["suspend"]["suspended"],
            false
        );
        let rows = bench.rows("system");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].ends_with("存到一半的内存删掉了"), "{rows:?}");
        bench.up("dev", json!({}));
    }
}

/// [`Suspending::files`] of a machine that may be gone altogether.
fn files_in(bench: &Bench, machine: Machine) -> Vec<String> {
    if dir(bench.home(), machine).exists() {
        bench.files(machine)
    } else {
        Vec::new()
    }
}

#[test]
fn a_runtime_that_ended_while_resuming_finds_the_workspace_suspended() {
    let bench = Bench::new(Workspace, "mid-resume");
    let word = bench.memory(Workspace);
    fs::write(disk(bench.home(), Workspace), "disk then\n").unwrap();
    bench.act(Workspace, "suspend");
    let bench = bench.restarted(|home| {
        // The record as it is while the helper starts, and a disk the guest
        // has written to.
        let path = home.join("workspaces/dev/workspace.json");
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["state"] = json!("starting");
        fs::write(&path, record.to_string()).unwrap();
        fs::write(disk(home, Workspace), "disk after\n").unwrap();
    });
    assert_eq!(bench.suspension(Workspace)["resumable"], true);
    assert_eq!(bench.status(Workspace).0["state"], "stopped");
    bench.act(Workspace, "resume");
    assert_eq!(bench.memory(Workspace), word);
    assert_eq!(
        fs::read_to_string(disk(bench.home(), Workspace)).unwrap(),
        "disk then\n"
    );
}

#[test]
fn a_memory_file_that_is_not_whole_is_no_suspended_machine() {
    let bench = Bench::new(Workspace, "torn");
    bench.act(Workspace, "suspend");
    let bench = bench.restarted(|home| {
        fs::write(dir(home, Workspace).join("suspended/memory.vzstate"), "x").unwrap();
    });
    assert_eq!(bench.suspension(Workspace)["suspended"], false);
    assert_eq!(bench.files(Workspace), Vec::<String>::new());
    bench.up("dev", json!({}));
}

// ---- The history.

#[test]
fn every_action_of_the_users_is_a_row() {
    for (machine, name) in [(Workspace, ""), (Peer, "t1 ")] {
        let bench = Bench::new(machine, "history");
        bench.act(machine, "suspend");
        bench.asked(machine, "resume", Lang::Zh).unwrap();
        bench.act(machine, "suspend");
        bench.act(machine, "discard");
        let rows: Vec<Value> = oplog(bench.home())
            .into_iter()
            .filter(|line| line["method"] == method(machine))
            .collect();
        let said: Vec<&str> = rows
            .iter()
            .map(|row| row["summary"].as_str().unwrap())
            .collect();
        assert_eq!(
            said,
            [
                format!("suspend: {name}suspend with its memory"),
                format!("suspend: {name}继续运行"),
                format!("suspend: {name}suspend with its memory"),
                format!("suspend: {name}discard the suspended memory"),
            ]
        );
        for row in rows {
            assert_eq!(
                (&row["actor"], &row["target"]),
                (&json!("user"), &json!("dev"))
            );
            assert_eq!(row["result"], "ok");
        }
    }
}
