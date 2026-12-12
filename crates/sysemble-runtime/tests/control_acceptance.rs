mod support;

use std::fs;

use serde_json::json;
use support::*;
use sysemble_api::{find, METHODS};
use sysemble_runtime::RuntimeHandle;

fn user_taken_fixture(tag: &str) -> (Fixture, RuntimeHandle, Client) {
    let fixture = Fixture::new(tag);
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let takeover = client.call("env.takeover", json!({"env":"dev"}));
    assert_eq!(error_code(&takeover), "", "{takeover}");
    (fixture, runtime, client)
}

#[test]
fn k16_every_workspace_target_is_blocked_after_takeover() {
    let (_fixture, _runtime, client) = user_taken_fixture("control");
    for spec in METHODS {
        if !spec.follows_control() || spec.name == "hello" {
            continue;
        }
        if matches!(
            spec.name,
            "gc" | "doctor" | "env.finish" | "job.cancel" | "env.up"
        ) {
            continue;
        }
        let Some(field) = spec.target_param else {
            continue;
        };
        let mut params = (spec.example_params)();
        let Some(object) = params.as_object_mut() else {
            panic!("{} example is not an object", spec.name);
        };
        object.insert(field.to_string(), json!("dev"));
        let explicit_params = params.clone();
        let explicit = client.call_as(spec.name, explicit_params, "agent");
        assert_eq!(
            error_code(&explicit),
            "SYSEMBLE_USER_IN_CONTROL",
            "{} with explicit target: {explicit}",
            spec.name
        );
        params.as_object_mut().expect("object").remove(field);
        let omitted_params = params.clone();
        let omitted = client.call_as(spec.name, omitted_params, "agent");
        assert_eq!(
            error_code(&omitted),
            "SYSEMBLE_USER_IN_CONTROL",
            "{} with omitted selector: {omitted}",
            spec.name
        );
    }
}

#[test]
fn k16_env_up_and_job_cancel_are_blocked() {
    let fixture = Fixture::new("control-multi");
    let repo = fixture.home.path().join("dev");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("x"), b"x").unwrap();
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    assert_eq!(client.wait_job(&job, 20)["result"]["state"], "succeeded");
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sleep","30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    client.call("env.takeover", json!({"env":"dev"}));

    let explicit_up = client.call_as(
        "env.up",
        json!({"name":"dev","repo":repo.display().to_string()}),
        "agent",
    );
    assert_eq!(error_code(&explicit_up), "SYSEMBLE_USER_IN_CONTROL");
    let omitted_up = client.call_as(
        "env.up",
        json!({"repo":repo.display().to_string()}),
        "agent",
    );
    assert_eq!(error_code(&omitted_up), "SYSEMBLE_USER_IN_CONTROL");

    let cancel = client.call_as("job.cancel", json!({"job":job}), "agent");
    assert_eq!(error_code(&cancel), "SYSEMBLE_USER_IN_CONTROL");
}

#[test]
fn k16_finish_skips_user_controlled_and_stops_the_rest() {
    let fixture = Fixture::new("control-finish");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    for name in ["take", "other"] {
        let repo = fixture.home.path().join(format!("repo-{name}"));
        fs::create_dir_all(&repo).unwrap();
        let up = client.up(name, &repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
    }
    client.call("env.takeover", json!({"env":"take"}));
    let finish = client.call_as("env.finish", json!({}), "agent");
    assert_eq!(error_code(&finish), "", "{finish}");
    let outcomes = finish["result"]["outcomes"].as_array().unwrap();
    let take = outcomes.iter().find(|row| row["env"] == "take").unwrap();
    let other = outcomes.iter().find(|row| row["env"] == "other").unwrap();
    assert_eq!(take["action"], "skipped", "{finish}");
    assert!(take["error"].as_str().unwrap_or("").contains("user"));
    assert_eq!(other["action"], "stopped", "{finish}");
    assert_eq!(
        client.call("env.status", json!({"env":"take"}))["result"]["state"],
        "ready"
    );
    assert_eq!(
        client.call("env.status", json!({"env":"other"}))["result"]["state"],
        "stopped"
    );
}

#[test]
fn k16_gc_has_no_workspace_target_but_skips_user_workspaces() {
    let (_fixture, _runtime, client) = user_taken_fixture("control-gc");
    let gc = client.call_as("gc", json!({"dry_run":true}), "agent");
    assert_eq!(error_code(&gc), "", "{gc}");
    assert_eq!(find("gc").unwrap().target_param, None);
}
