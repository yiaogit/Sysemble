//! `env.window`, `target.window` and the window state in `env.status` and
//! `target.status` (MV contract, acceptance 1, 3, 4 and 11 without
//! `target.input`, handback and checkpoints). The helper is the scripted
//! stand-in, for the workspace and for its peer target alike; "with no
//! request" means that the runtime's window ledger is read directly.

mod support;
mod window_support;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_api::Lang;
use sysemble_runtime::supervisor::window::WindowGate;
use sysemble_runtime::supervisor::{Helper, HelperSpec, WindowAction, WindowCause};
use sysemble_runtime::target::picture::Picture;
use sysemble_runtime::InProcessIdentity;
use window_support::Machine::{Peer, Workspace};
use window_support::*;

/// A window that is not open, confirmed, on the screen the machine starts
/// with, as of the moment of the answer.
fn assert_closed_as_of_now(mut window: Value, before: &str) {
    let as_of = window["as_of"].take();
    let as_of = as_of.as_str().unwrap();
    let after = sysemble_runtime::oplog::now_timestamp();
    assert!(before <= as_of && as_of <= after.as_str(), "{as_of}");
    assert_eq!(
        window,
        json!({"known": true, "as_of": null, "open": false, "fullscreen": false,
            "resizes": false, "current_width": 1280, "current_height": 800})
    );
}

// ---- 2.1 item 3: what the methods do.

#[test]
fn opening_a_closed_window_opens_it_not_full_screen() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "open");
        assert_eq!(bench.open(machine), state(true, false));
        assert_eq!(bench.gate(machine), WindowGate::Open);
        // What the helper was told, word for word. Command 1 was the
        // runtime's own, before the freeze of the takeover.
        let title = match machine {
            Workspace => "dev",
            Peer => "dev / t1",
        };
        assert_eq!(
            bench.helpers.app_commands(machine.helper()),
            vec![json!({"cmd": "window", "id": 2, "action": "open",
                "cause": "app", "title": title, "lang": "en"})]
        );
        // The other machine's window is not this one's.
        let other = if machine == Workspace {
            "dev.t1"
        } else {
            "dev"
        };
        assert!(bench.helpers.app_commands(other).is_empty());
    }
}

#[test]
fn opening_a_closed_window_with_fullscreen_opens_it_full_screen() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "open-full");
        let answer = bench.window(machine, json!({"action": "open", "fullscreen": true}));
        assert_eq!(answer, state(true, true));
        assert_eq!(
            bench.helpers.window_events(machine.helper()),
            ["open", "fullscreen_enter"]
        );
    }
}

#[test]
fn opening_an_open_window_leaves_full_screen_as_it_is() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "again");
        // Twice succeeds twice, with one event.
        assert_eq!(bench.open(machine), state(true, false));
        assert_eq!(bench.open(machine), state(true, false));
        assert_eq!(bench.helpers.window_events(machine.helper()), ["open"]);
        bench.window(machine, json!({"action": "open", "fullscreen": true}));
        assert_eq!(bench.open(machine), state(true, true));
        let commands = bench.helpers.app_commands(machine.helper());
        assert!(commands[3].get("fullscreen").is_none(), "{commands:?}");
        // Every command has the next number, repeated or not.
        let ids: Vec<&Value> = commands.iter().map(|command| &command["id"]).collect();
        assert_eq!(ids, [2, 3, 4, 5]);
    }
}

#[test]
fn opening_an_open_window_with_fullscreen_enters_and_leaves_it() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "full");
        bench.open(machine);
        for wanted in [true, true, false, false] {
            let answer = bench.window(machine, json!({"action": "open", "fullscreen": wanted}));
            assert_eq!(answer, state(true, wanted));
        }
        assert_eq!(
            bench.helpers.window_events(machine.helper()),
            ["open", "fullscreen_enter", "fullscreen_exit"]
        );
    }
}

#[test]
fn closing_closes_whatever_the_window_was() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "close");
        let close = || bench.window(machine, json!({"action": "close"}));
        assert_eq!(close(), state(false, false));
        bench.open(machine);
        assert_eq!(close(), state(false, false));
        bench.window(machine, json!({"action": "open", "fullscreen": true}));
        assert_eq!(close(), state(false, false));
        assert_eq!(close(), state(false, false));
        assert_eq!(bench.gate(machine), WindowGate::Closed);
        assert_eq!(
            bench.helpers.app_commands(machine.helper())[0],
            json!({"cmd": "window", "id": 2, "action": "close", "cause": "app"})
        );
    }
}

#[test]
fn the_answer_is_the_state_in_the_receipt_and_the_language_that_of_the_request() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "receipt");
        // A state only the receipt has.
        bench.helpers.rule(
            machine.helper(),
            json!({"cmd": "window", "window": {"seq": 9, "width": 1024, "height": 768}}),
        );
        let answer = bench
            .ask(machine, json!({"action": "open"}), Lang::Zh)
            .unwrap();
        assert_eq!(answer["width"], 1024, "{answer}");
        assert_eq!(answer["height"], 768, "{answer}");
        // A request that states no language is answered in Chinese.
        bench
            .runtime
            .call_in_process(
                machine.method(),
                machine.params(json!({"action": "open"})),
                InProcessIdentity::User,
            )
            .unwrap();
        for command in bench.helpers.app_commands(machine.helper()) {
            assert_eq!(command["lang"], "zh", "{command}");
        }
    }
}

// ---- 2.1 item 4: what does not hold (rows 0 to 2 are the dispatcher's,
// tested there).

#[test]
fn row_3_a_workspace_or_a_target_that_is_not_there() {
    let bench = Bench::empty("row-3", LONG);
    for machine in [Workspace, Peer] {
        let error = bench.refused(machine, json!({"action": "open"}), "SYSEMBLE_NOT_FOUND");
        assert!(error["message"].as_str().unwrap().contains("`dev`"));
    }
    bench.up("dev", json!({"display": true}));
    // Before the agent's control (row 5) is looked at.
    let error = bench.refused(Peer, json!({"action": "close"}), "SYSEMBLE_NOT_FOUND");
    assert!(error["message"].as_str().unwrap().contains("`t1`"));
}

#[test]
fn row_4a_a_workspace_without_a_display_comes_before_who_controls_it() {
    let bench = Bench::empty("row-4a", LONG);
    bench.up("dev", json!({}));
    // The agent controls it: row 5 holds as well.
    let error = bench.refused(
        Workspace,
        json!({"action": "open"}),
        "SYSEMBLE_INVALID_ARGUMENT",
    );
    assert_eq!(error["message"], "这台工位没有显示器");
    assert_eq!(error["next"], "用带 display 的定义重新起");
    assert!(error.get("details").is_none(), "{error}");
    // Its peer target has a window all the same.
    bench.target_up("t1", "peer.yaml");
    bench.take_over();
    assert_eq!(bench.open(Peer), state(true, false));
    assert!(bench.helpers.app_commands("dev").is_empty());
}

#[test]
fn row_4b_an_emulated_target_comes_before_who_controls_the_workspace() {
    let bench = Bench::empty("row-4b", LONG);
    bench.up("dev", json!({}));
    bench.target_up("t1", "emulated.yaml");
    let error = bench.refused(Peer, json!({"action": "open"}), "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(error["next"], "用工位页里的画面");
    assert_eq!(
        error["details"],
        json!({"backend": "emulated", "method": "target.window",
            "available": "never", "package": null})
    );
}

#[test]
fn row_5_the_agent_in_control_comes_before_a_workspace_that_is_not_running() {
    for machine in [Workspace, Peer] {
        let bench = Bench::empty(&format!("row-5-{}", machine.helper()), LONG);
        bench.up("dev", json!({"display": true}));
        bench.target_up("t1", "peer.yaml");
        for running in [true, false] {
            if !running {
                result(&bench.client.call("env.down", json!({"env": "dev"})));
            }
            for action in ["open", "close"] {
                let error = bench.refused(
                    machine,
                    json!({"action": action}),
                    "SYSEMBLE_INVALID_ARGUMENT",
                );
                assert_eq!(error["next"], "先接管", "{error}");
            }
        }
        assert!(bench.helpers.app_commands(machine.helper()).is_empty());
    }
}

#[test]
fn row_6_a_stopped_workspace_comes_before_its_stopped_target() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "row-6");
        // The target stops with the workspace: row 8 holds as well.
        result(&bench.client.call("env.down", json!({"env": "dev"})));
        let error = bench.refused(machine, json!({"action": "open"}), "SYSEMBLE_BUSY");
        assert_eq!(error["message"], "工位没在运行");
    }
}

#[test]
fn row_7_a_workspace_that_is_being_changed_is_busy() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "row-7");
        let held = bench
            .supervisor()
            .reserve_workspace("dev", Duration::ZERO)
            .unwrap();
        for action in ["open", "close"] {
            let error = bench.refused(machine, json!({"action": action}), "SYSEMBLE_BUSY");
            assert!(
                error["message"].as_str().unwrap().contains("正在交接"),
                "{error}"
            );
        }
        assert!(bench.helpers.app_commands(machine.helper()).is_empty());
        assert_eq!(bench.gate(machine), WindowGate::Closed);
        drop(held);
        bench.open(machine);
    }
}

#[test]
fn row_8_a_stopped_target_in_a_running_workspace() {
    let bench = Bench::new(Peer, "row-8");
    let down = bench.client.call(
        "target.down",
        json!({"env": "dev", "name": "t1", "keep": true}),
    );
    result(&down);
    bench.refused(Peer, json!({"action": "open"}), "SYSEMBLE_TARGET_EXITED");
    bench.refused(Peer, json!({"action": "close"}), "SYSEMBLE_TARGET_EXITED");
}

#[test]
fn row_8_a_target_whose_helper_ended_by_itself() {
    let bench = Bench::new(Peer, "row-8-itself");
    bench.helpers.event("dev.t1", json!({"exit": 0}));
    bench.until("the target leaves the ledger", || {
        bench.ledger().snapshot(&Peer.key()).is_none()
    });
    bench.until("the process ends", || {
        let answer = bench.ask(Peer, json!({"action": "open"}), Lang::En);
        answer.unwrap_err()["code"] == "SYSEMBLE_TARGET_EXITED"
    });
    // The workspace's own window is not touched by it.
    assert_eq!(bench.open(Workspace), state(true, false));
}

/// Rows 9, 10a and 10c: what the helper answers, and what the request says.
fn a_failure_of_the_helper(tag: &str, said: &str, code: &str) -> Vec<Value> {
    [Workspace, Peer]
        .into_iter()
        .map(|machine| {
            let bench = Bench::new(machine, tag);
            for _ in 0..2 {
                bench
                    .helpers
                    .rule(machine.helper(), json!({"cmd": "window", "error": said}));
            }
            let error = bench.refused(machine, json!({"action": "open"}), code);
            // The failure is a result: nothing is left pending.
            assert_eq!(bench.gate(machine), WindowGate::Closed);
            assert_eq!(bench.open(machine), state(true, false));
            error
        })
        .collect()
}

#[test]
fn row_9_a_host_without_a_graphical_session() {
    a_failure_of_the_helper("row-9", "no screen", "SYSEMBLE_HOST_UNSUPPORTED");
}

#[test]
fn row_10a_a_machine_that_has_just_stopped() {
    a_failure_of_the_helper("row-10a", "the machine has stopped", "SYSEMBLE_BUSY");
}

#[test]
fn row_10a_a_helper_that_ends_while_it_is_waited_for() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "row-10a-gone");
        bench.helpers.rule(
            machine.helper(),
            json!({"cmd": "window", "until": "never-there"}),
        );
        let answer = bench.open_apart(machine);
        bench.until_received(machine, 1);
        bench.helpers.event(machine.helper(), json!({"exit": 3}));
        // Long before the time for the receipt is over.
        let error = answer.recv_timeout(LONG / 2).unwrap().unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("helper is gone"),
            "{error}"
        );
        assert_eq!(bench.gate(machine), WindowGate::Closed);
    }
}

#[test]
fn row_10b_a_helper_that_does_not_answer_in_time() {
    for machine in [Workspace, Peer] {
        let bench = Bench::with(machine, "row-10b", SHORT);
        // `close` may be sent while a command has no result, so both
        // languages reach the helper.
        bench.helpers.rule(
            machine.helper(),
            json!({"cmd": "window", "never": true, "keep": true}),
        );
        let error = bench.refused(machine, json!({"action": "close"}), "SYSEMBLE_BUSY");
        assert_eq!(
            error["next"],
            "等状态确定后再试；env.status 显示实际状态；辅助进程一直不回答时用 env down 停机"
        );
        assert_eq!(bench.gate(machine), WindowGate::Pending);
        assert_eq!(bench.helpers.app_commands(machine.helper()).len(), 2);
    }
}

#[test]
fn row_10c_a_helper_that_fails_in_another_way() {
    for said in ["fullscreen did not settle", "this machine has no display"] {
        for error in a_failure_of_the_helper("row-10c", said, "SYSEMBLE_INTERNAL") {
            assert!(error["message"].as_str().unwrap().contains(said), "{error}");
        }
    }
}

#[test]
fn a_command_waits_for_input_being_sent_and_gives_up_without_cancelling_it() {
    let bench = Bench::with(Peer, "inputs", SHORT);
    let input = bench.ledger().enter_input(&Peer.key()).unwrap();
    for action in ["open", "close"] {
        let error = bench.refused(Peer, json!({"action": action}), "SYSEMBLE_BUSY");
        assert!(
            error["message"].as_str().unwrap().contains("输入还没送完"),
            "{error}"
        );
    }
    // Nothing was sent, nothing is pending, the input goes on.
    assert!(bench.helpers.app_commands("dev.t1").is_empty());
    assert_eq!(bench.gate(Peer), WindowGate::Closed);
    assert_eq!(bench.ledger().inputs(&Peer.key()), 1);
    drop(input);
    assert_eq!(bench.open(Peer), state(true, false));
}

// ---- 2.2: the snapshot and the status.

#[test]
fn an_event_is_in_the_ledger_with_no_request() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "event");
        bench.open(machine);
        let asked = bench.helpers.received(machine.helper()).len();
        // The user clicks the close button.
        bench.helpers.event(
            machine.helper(),
            json!({"kind": "close", "cause": "window", "after_ms": 20}),
        );
        bench.until("the gate closes", || {
            bench.gate(machine) == WindowGate::Closed
        });
        assert!(!bench.seen(machine).open);
        // The guest changes its display mode.
        bench.helpers.event(
            machine.helper(),
            json!({"kind": "resize", "window": {"width": 1024, "height": 768}}),
        );
        bench.until("the size changes", || {
            let seen = bench.seen(machine);
            (seen.width, seen.height) == (1024, 768)
        });
        // An older state does not replace a newer one. The newer one is sent
        // once the older one has been, so it is the last to be read.
        let seq = bench.seen(machine).seq;
        for (seq, width) in [(seq - 1, 320), (seq + 1, 640)] {
            let line = json!({"event": "window", "kind": "resize", "window": {
                "seq": seq, "open": false, "fullscreen": false, "resizes": false,
                "width": width, "height": 480}});
            bench
                .helpers
                .event(machine.helper(), json!({"line": line.clone()}));
            bench.until("the line is sent", || {
                bench
                    .helpers
                    .timeline()
                    .iter()
                    .any(|entry| entry["sent"] == line)
            });
            assert_ne!(bench.seen(machine).width, 320);
        }
        bench.until("the newer state arrives", || {
            assert_ne!(bench.seen(machine).width, 320);
            bench.seen(machine).width == 640
        });
        // Nobody was asked anything.
        assert_eq!(bench.helpers.received(machine.helper()).len(), asked);
    }
}

#[test]
fn two_machines_with_events_at_once_keep_their_own_states() {
    let bench = Bench::new(Peer, "two");
    bench.helpers.event(
        "dev",
        json!({"kind": "resize", "window": {"width": 800, "height": 600}}),
    );
    bench
        .helpers
        .event("dev.t1", json!({"kind": "open", "cause": "window"}));
    bench.until("both are in the ledger", || {
        bench.seen(Workspace).width == 800 && bench.seen(Peer).open
    });
    assert!(!bench.seen(Workspace).open);
    assert_eq!(bench.seen(Peer).width, 1280);
    assert_eq!(bench.gate(Workspace), WindowGate::Closed);
    assert_eq!(bench.gate(Peer), WindowGate::Open);
}

#[test]
fn status_row_a_workspace_that_is_not_ready_is_not_asked() {
    let bench = Bench::new(Workspace, "status-down");
    bench.open(Workspace);
    result(&bench.client.call("env.down", json!({"env": "dev"})));
    let asked = bench.helpers.received("dev").len();
    let before = sysemble_runtime::oplog::now_timestamp();
    let (status, window) = bench.status(Workspace);
    assert_eq!(status["state"], "stopped");
    assert_closed_as_of_now(window, &before);
    assert_eq!(bench.helpers.received("dev").len(), asked);
}

#[test]
fn status_row_a_ready_workspace_whose_helper_is_gone() {
    let bench = Bench::new(Workspace, "status-gone");
    bench.open(Workspace);
    bench.helpers.event("dev", json!({"exit": 1}));
    bench.until("the helper has ended", || {
        bench.ledger().snapshot(&Workspace.key()).is_none()
    });
    bench.until("the status says so", || {
        bench.status(Workspace).0["state"] == "failed"
    });
    let before = sysemble_runtime::oplog::now_timestamp();
    let (_, window) = bench.status(Workspace);
    assert_closed_as_of_now(window, &before);
}

/// The rows in which the helper answers: the snapshot, as of its last
/// update, which is this answer.
fn status_with_an_answer(machine: Machine) {
    let bench = Bench::new(machine, "status-answer");
    bench.window(machine, json!({"action": "open", "fullscreen": true}));
    bench.helpers.event(
        machine.helper(),
        json!({"kind": "resize", "window": {"width": 1024, "height": 768}}),
    );
    bench.until("the size changes", || bench.seen(machine).width == 1024);
    let before = sysemble_runtime::oplog::now_timestamp();
    let (status, window) = bench.status(machine);
    let as_of = window["as_of"].as_str().unwrap();
    assert!(before.as_str() <= as_of, "{as_of}");
    assert_eq!(
        window,
        json!({"known": true, "as_of": as_of, "open": true, "fullscreen": true,
            "resizes": false, "current_width": 1024, "current_height": 768})
    );
    assert!(!status["warnings"].to_string().contains("not confirmed"));
}

#[test]
fn status_row_a_ready_workspace_that_answers() {
    status_with_an_answer(Workspace);
}

#[test]
fn status_row_a_running_peer_target_that_answers() {
    status_with_an_answer(Peer);
}

/// The rows in which the helper does not answer: the last state, as of when
/// it came, and a warning in the language of the request.
fn status_without_an_answer(machine: Machine, answer: Value, langs: &[&str]) {
    let bench = Bench::new(machine, "status-silent");
    let picture = Picture::from_rgb(2, 2, vec![9; 12]).unwrap().encode();
    bench.helpers.show(&picture);
    bench.open(machine);
    let last = bench.ledger().snapshot(&machine.key()).unwrap();
    let mut rule = answer;
    rule["cmd"] = json!("status");
    rule["keep"] = json!(true);
    bench.helpers.rule(machine.helper(), rule);
    for lang in langs {
        let warning = match *lang {
            "en" => "the state of the window is not confirmed",
            _ => "窗口状态未确认",
        };
        let (status, window) = bench.status_in(machine, lang);
        assert_eq!(
            window,
            json!({"known": false, "as_of": last.as_of, "open": true, "fullscreen": false,
                "resizes": false, "current_width": 1280, "current_height": 800})
        );
        let warnings = status["warnings"].as_array().unwrap();
        assert!(warnings.contains(&json!(warning)), "{status}");
        let expected = if machine == Peer { "running" } else { "ready" };
        assert_eq!(status["state"], expected);
    }
}

#[test]
fn status_row_a_ready_workspace_that_does_not_answer() {
    status_without_an_answer(Workspace, json!({"never": true}), &["en", "zh"]);
}

#[test]
fn status_row_a_running_peer_target_that_does_not_answer() {
    // One question only: the driver gives it 20 seconds.
    status_without_an_answer(Peer, json!({"never": true}), &["en"]);
}

#[test]
fn status_row_a_running_peer_target_whose_answer_is_a_failure() {
    status_without_an_answer(
        Peer,
        json!({"error": "not now", "drop": ["window"]}),
        &["en", "zh"],
    );
}

#[test]
fn status_row_a_peer_target_of_a_stopped_workspace_is_answered_from_the_record() {
    let bench = Bench::new(Peer, "status-record");
    bench.open(Peer);
    result(&bench.client.call("env.down", json!({"env": "dev"})));
    let asked = bench.helpers.received("dev.t1").len();
    let before = sysemble_runtime::oplog::now_timestamp();
    let (status, window) = bench.status(Peer);
    assert_eq!(status["state"], "stopped");
    assert_closed_as_of_now(window, &before);
    assert_eq!(bench.helpers.received("dev.t1").len(), asked);
}

#[test]
fn status_row_a_peer_target_that_does_not_run_in_a_running_workspace() {
    let bench = Bench::new(Peer, "status-stopped");
    bench.open(Peer);
    let down = bench.client.call(
        "target.down",
        json!({"env": "dev", "name": "t1", "keep": true}),
    );
    result(&down);
    let asked = bench.helpers.received("dev.t1").len();
    let before = sysemble_runtime::oplog::now_timestamp();
    let (status, window) = bench.status(Peer);
    assert_eq!(status["state"], "stopped");
    assert_closed_as_of_now(window, &before);
    assert!(status.get("warnings").is_none(), "{status}");
    assert_eq!(bench.helpers.received("dev.t1").len(), asked);
}

#[test]
fn lost_window_records_are_reported_once_by_the_status_of_any_workspace() {
    let bench = Bench::new(Workspace, "lost");
    bench.up("ops", json!({}));
    // The history takes no more: what comes now is lost.
    bench.ledger().drain(LONG);
    for kind in ["open", "close"] {
        bench
            .helpers
            .event("dev", json!({"kind": kind, "cause": "window"}));
    }
    bench.until("both events are in", || bench.seen(Workspace).seq == 2);
    // The record is counted just after the state is in the ledger; the next
    // answer of the same helper comes after both.
    bench.supervisor().helper_status("dev").unwrap();
    let warnings = |lang: &str| {
        bench
            .client
            .call_in_lang("env.status", json!({"env": "ops"}), lang)["result"]["warnings"]
            .to_string()
    };
    assert!(warnings("en").contains("2 window records were not written to the history"));
    assert!(!warnings("en").contains("window records"));
    // Reported means counted from nothing again.
    bench
        .helpers
        .event("dev", json!({"kind": "open", "cause": "window"}));
    bench.until("the event is in", || bench.seen(Workspace).seq == 3);
    bench.supervisor().helper_status("dev").unwrap();
    assert!(warnings("zh").contains("有 1 条窗口记录没有写进历史"));
}

// ---- Acceptance 4: receipts that take long.

#[test]
fn while_an_open_has_no_receipt_the_same_helper_answers_everything_else() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "in-flight");
        let picture = Picture::from_rgb(4, 2, vec![9; 24]).unwrap().encode();
        bench.helpers.show(&picture);
        bench
            .helpers
            .rule(machine.helper(), json!({"cmd": "window", "until": "go"}));
        let answer = bench.open_apart(machine);
        bench.until_received(machine, 1);

        // Its own answer: the state from before the command.
        let (_, window) = bench.status(machine);
        assert_eq!(window["known"], true, "{window}");
        assert_eq!(window["open"], false, "{window}");
        assert_eq!(bench.gate(machine), WindowGate::Pending);
        let frame = match machine {
            Workspace => bench.client.call("env.frame", json!({"env": "dev"})),
            Peer => bench
                .client
                .call("target.frame", json!({"env": "dev", "name": "t1"})),
        };
        assert_eq!(result(&frame)["frame"]["width"], 4, "{frame}");
        assert!(bench.supervisor().pause("dev").unwrap().paused);
        assert!(!bench.supervisor().resume("dev").unwrap().paused);
        // Another `open` is refused at once and does not reach the helper.
        let error = bench
            .ask(machine, json!({"action": "open"}), Lang::En)
            .unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
        assert_eq!(bench.helpers.app_commands(machine.helper()).len(), 1);

        // All of that came while the command was still waited for.
        assert!(answer.try_recv().is_err());
        assert_eq!(bench.gate(machine), WindowGate::Pending);
        bench.helpers.let_go("go");
        assert_eq!(answer.recv_timeout(LONG).unwrap(), Ok(state(true, false)));
        assert_eq!(bench.gate(machine), WindowGate::Open);
        assert_eq!(bench.status(machine).1["open"], true);
    }
}

#[test]
fn a_command_in_flight_does_not_hold_up_another_workspace() {
    for machine in [Workspace, Peer] {
        let bench = Bench::new(machine, "elsewhere");
        bench.up("ops", json!({"display": true}));
        result(&bench.client.call("env.takeover", json!({"env": "ops"})));
        bench
            .helpers
            .rule(machine.helper(), json!({"cmd": "window", "until": "go"}));
        let answer = bench.open_apart(machine);
        bench.until_received(machine, 1);
        let status = bench.client.call("env.status", json!({"env": "ops"}));
        assert_eq!(result(&status)["display"]["window_known"], true);
        let opened = bench
            .runtime
            .call_in_process(
                "env.window",
                json!({"env": "ops", "action": "open"}),
                InProcessIdentity::User,
            )
            .unwrap();
        assert_eq!(opened["open"], true);
        assert!(answer.try_recv().is_err());
        assert!(!bench.seen(machine).open);
        bench.helpers.let_go("go");
        assert_eq!(answer.recv_timeout(LONG).unwrap(), Ok(state(true, false)));
    }
}

#[test]
fn after_a_timeout_the_machine_is_pending_until_the_late_receipt() {
    for machine in [Workspace, Peer] {
        let bench = Bench::with(machine, "late", SHORT);
        bench
            .helpers
            .rule(machine.helper(), json!({"cmd": "window", "until": "go"}));
        let open = || {
            bench
                .ask(machine, json!({"action": "open"}), Lang::En)
                .unwrap_err()
        };
        let error = open();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
        assert!(error["message"].as_str().unwrap().contains("10 seconds"));
        assert_eq!(bench.gate(machine), WindowGate::Pending);

        // A status gets its own answer and settles nothing.
        let (_, window) = bench.status(machine);
        assert_eq!(window["known"], true, "{window}");
        assert_eq!(window["open"], false, "{window}");
        assert_eq!(bench.gate(machine), WindowGate::Pending);
        // Another `open` is refused for what is pending, and not sent.
        let error = open();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
        assert!(
            error["message"].as_str().unwrap().contains("no result yet"),
            "{error}"
        );
        assert_eq!(bench.helpers.app_commands(machine.helper()).len(), 1);

        // With no request at all, the late receipt settles it.
        let asked = bench.helpers.received(machine.helper()).len();
        bench.helpers.let_go("go");
        bench.until("the late receipt opens the gate", || {
            bench.gate(machine) == WindowGate::Open
        });
        assert!(bench.seen(machine).open);
        assert_eq!(bench.helpers.received(machine.helper()).len(), asked);
        // Nobody is given it: the next requests get their own answers.
        assert_eq!(bench.status(machine).1["open"], true);
        assert_eq!(
            bench.window(machine, json!({"action": "close"})),
            state(false, false)
        );
        assert_eq!(bench.gate(machine), WindowGate::Closed);
    }
}

#[test]
fn a_close_may_be_sent_while_a_command_never_gets_its_receipt() {
    for machine in [Workspace, Peer] {
        let bench = Bench::with(machine, "never", Duration::from_secs(2));
        bench.helpers.rule(
            machine.helper(),
            json!({"cmd": "window", "match": {"action": "open"}, "never": true}),
        );
        bench
            .ask(machine, json!({"action": "open"}), Lang::En)
            .unwrap_err();
        assert_eq!(bench.gate(machine), WindowGate::Pending);
        // A later command's receipt ends what the earlier one left.
        assert_eq!(
            bench.window(machine, json!({"action": "close"})),
            state(false, false)
        );
        assert_eq!(bench.gate(machine), WindowGate::Closed);
        assert_eq!(bench.open(machine), state(true, false));
    }
}

#[test]
fn a_machine_with_a_pending_command_can_be_stopped_and_starts_afresh() {
    for machine in [Workspace, Peer] {
        let bench = Bench::with(machine, "stop-pending", Duration::from_secs(2));
        bench
            .helpers
            .rule(machine.helper(), json!({"cmd": "window", "never": true}));
        bench
            .ask(machine, json!({"action": "open"}), Lang::En)
            .unwrap_err();
        assert_eq!(bench.gate(machine), WindowGate::Pending);
        match machine {
            Workspace => {
                result(&bench.client.call("env.down", json!({"env": "dev"})));
                bench.up("dev", json!({"display": true}));
            }
            Peer => {
                let named = json!({"env": "dev", "name": "t1"});
                result(&bench.client.call(
                    "target.down",
                    json!({"env": "dev", "name": "t1", "keep": true}),
                ));
                result(&bench.client.call("target.up", named));
            }
        }
        assert_eq!(bench.gate(machine), WindowGate::Closed);
        assert_eq!(bench.ledger().inputs(&machine.key()), 0);
        assert_eq!(bench.open(machine), state(true, false));
        // Numbered from 1 again for the new helper.
        let commands = bench.helpers.app_commands(machine.helper());
        assert_eq!(commands.last().unwrap()["id"], 1, "{commands:?}");
    }
}

// ---- Acceptance 11: machines without a window.

#[test]
fn a_workspace_without_a_display_is_as_it_was() {
    let bench = Bench::empty("without", LONG);
    bench.up("dev", json!({}));
    let dir: PathBuf = bench.fixture.home.path().join("workspaces/dev");
    let args = fs::read_to_string(dir.join("helper-args.txt")).unwrap();
    let record: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("workspace.json")).unwrap()).unwrap();
    assert_eq!(
        args.trim_end(),
        format!(
            "serve --image-dir {} --state-dir {} --name dev --cpus {} --memory-mb {} --mac {} --control-stdin --shutdown-timeout 1 --repo {}",
            record["image"]["dir"].as_str().unwrap(),
            dir.display(),
            record["cpus"],
            record["memory_mb"],
            record["mac"].as_str().unwrap(),
            bench.fixture.repo.display(),
        )
    );
    let status = bench.client.call("env.status", json!({"env": "dev"}));
    let status = result(&status);
    assert!(status.get("display").is_none(), "{status}");
    assert!(!status.to_string().contains("window"), "{status}");
    // Its helper says nothing of a window either.
    assert!(!fs::read_to_string(bench.helpers.timeline_path())
        .unwrap()
        .contains("window"));
    assert_eq!(bench.ledger().snapshot(&Workspace.key()), None);
    // An emulated target has no window in its status.
    bench.target_up("t1", "emulated.yaml");
    let status = bench
        .client
        .call("target.status", json!({"env": "dev", "name": "t1"}));
    assert!(result(&status).get("window").is_none(), "{status}");
}

#[test]
fn a_helper_without_a_display_refuses_a_window_command() {
    let home = TempHome::new("bare-helper");
    let helpers = ScriptedHelper::install(home.path());
    let state = home.path().join("state");
    fs::create_dir_all(&state).unwrap();
    let mut helper = Helper::launch(&HelperSpec {
        program: helpers.program(),
        image_dir: state.clone(),
        state_dir: state.clone(),
        control_dir: state.join("control"),
        name: "dev".to_string(),
        cpus: 1,
        memory_mb: 512,
        mac: "02:00:00:00:00:01".to_string(),
        repo: None,
        repo_ro: false,
        mode: None,
        extra_disk: None,
        egress_off: false,
        shutdown_timeout: 1,
        log_path: state.join("helper.log"),
        display: None,
        window: None,
        sound: false,
    })
    .unwrap();
    helper.wait_ready(LONG).unwrap();
    let receipt = helper
        .send_window(1, WindowAction::Close, WindowCause::App)
        .unwrap()
        .wait(LONG)
        .unwrap();
    assert_eq!(
        receipt,
        json!({"ok": false, "cmd": "window", "id": 1, "error": "this machine has no display"})
    );
    let status = helper.ask(&json!({"cmd": "status"}), LONG).unwrap();
    assert!(status.get("window").is_none(), "{status}");
    helper.stop(1);
}
