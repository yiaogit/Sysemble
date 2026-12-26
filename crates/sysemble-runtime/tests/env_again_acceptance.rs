//! `env.up` on a workspace that is there already: what the request does not
//! say stays as it was, and what it says and differs is taken and told.
//! And the directories that are never shared, whatever way they were named.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use support::*;

/// Start it, from the directory `cwd`, and give what became of the job.
fn start(client: &Client, cwd: &Path, params: Value) -> Value {
    let up = call_from(client, cwd, "env.up", params);
    let job = up["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("{up}"))
        .to_string();
    let done = client.wait_job(&job, 20);
    assert_eq!(done["result"]["state"], "succeeded", "{done}");
    done["result"]["result"].clone()
}

fn status(client: &Client, name: &str) -> Value {
    client.call("env.status", json!({ "env": name }))["result"].clone()
}

fn down(client: &Client, name: &str) {
    let down = client.call("env.down", json!({ "env": name }));
    assert!(down.get("error").is_none(), "{down}");
}

/// What a request can say, as the workspace has it.
fn settings(status: &Value) -> Value {
    json!({
        "cpus": status["cpus"], "memory_mb": status["memory_mb"], "network": status["channels"]["network"],
        "repo": status["repo"]["host"], "repo_mode": status["repo"]["access"],
    })
}

fn changes(status: &Value) -> Vec<String> {
    let said = status["warnings"].as_array().unwrap();
    said.iter()
        .filter_map(|warning| warning.as_str()?.strip_prefix("和上次不一样："))
        .map(str::to_string)
        .collect()
}

fn directory(fixture: &Fixture, name: &str) -> PathBuf {
    let path = fixture.home.path().join(name);
    fs::create_dir_all(&path).unwrap();
    fs::canonicalize(path).unwrap()
}

const UNLIKE_A_NEW_ONE: fn(&Path) -> Value = |repo| json!({"name": "dev", "repo": repo, "cpus": 2, "memory_mb": 3072, "network": "off", "repo_mode": "ro"});

#[test]
fn a_stopped_workspace_starts_as_it_was() {
    let fixture = Fixture::new("again-stopped");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let elsewhere = directory(&fixture, "elsewhere");
    let repo = fs::canonicalize(&fixture.repo).unwrap();
    start(&client, &repo, UNLIKE_A_NEW_ONE(&repo));
    let before = settings(&status(&client, "dev"));
    assert_eq!(before["network"], "off");
    down(&client, "dev");

    // From somewhere else, with nothing but its name.
    start(&client, &elsewhere, json!({"name": "dev"}));
    let after = status(&client, "dev");
    assert_eq!(settings(&after), before);
    assert_eq!(changes(&after), Vec::<String>::new());
    down(&client, "dev");

    // What is said is taken, and told; the rest stays.
    let told = start(
        &client,
        &elsewhere,
        json!({"name": "dev", "cpus": 4, "memory_mb": 3072, "repo": "."}),
    );
    let expected = [
        "cpus 2 -> 4".to_string(),
        format!(
            "repo {} (ro) -> {} (ro)",
            repo.display(),
            elsewhere.display()
        ),
    ];
    assert_eq!(changes(&told), expected);
    let after = status(&client, "dev");
    assert_eq!(changes(&after), expected);
    let mut wanted = before.clone();
    wanted["cpus"] = json!(4);
    wanted["repo"] = json!(elsewhere);
    assert_eq!(settings(&after), wanted);
    down(&client, "dev");

    // And that is what it was, the next time.
    start(&client, &repo, json!({"name": "dev"}));
    let after = status(&client, "dev");
    assert_eq!(settings(&after), wanted);
    assert_eq!(changes(&after), Vec::<String>::new());
}

#[test]
fn a_running_workspace_is_answered_for_and_not_changed() {
    let fixture = Fixture::new("again-running");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let elsewhere = directory(&fixture, "elsewhere");
    let repo = fs::canonicalize(&fixture.repo).unwrap();
    start(&client, &repo, UNLIKE_A_NEW_ONE(&repo));
    let before = status(&client, "dev");

    start(&client, &elsewhere, json!({"name": "dev"}));
    start(&client, &elsewhere, json!({"name": "dev", "cpus": 2}));
    let after = status(&client, "dev");
    assert_eq!(settings(&after), settings(&before));
    assert_eq!(after["helper"]["pid"], before["helper"]["pid"]);

    let refused = call_from(
        &client,
        &elsewhere,
        "env.up",
        json!({"name": "dev", "cpus": 4}),
    );
    assert_eq!(error_code(&refused), "SYSEMBLE_INVALID_ARGUMENT");
    let message = error_message(&refused);
    assert!(message.contains("already running"), "{message}");
    assert!(message.contains("cpus 2 -> 4"), "{message}");
    assert!(!message.contains("repo"), "{message}");
}

#[test]
fn one_that_came_from_a_checkpoint_keeps_what_it_took_from_there() {
    let fixture = Fixture::new("again-from");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let elsewhere = directory(&fixture, "elsewhere");
    let repo = fs::canonicalize(&fixture.repo).unwrap();
    start(&client, &repo, UNLIKE_A_NEW_ONE(&repo));
    let made = client.call("env.checkpoint", json!({"env": "dev"}));
    assert_eq!(made["result"]["checkpoint"], "c1", "{made}");

    start(
        &client,
        &elsewhere,
        json!({"name": "exp", "from": "dev:c1", "cpus": 1}),
    );
    let first = settings(&status(&client, "exp"));
    let mut wanted = settings(&status(&client, "dev"));
    wanted["cpus"] = json!(1);
    assert_eq!(first, wanted);
    down(&client, "exp");
    start(&client, &elsewhere, json!({"name": "exp"}));
    let again = status(&client, "exp");
    assert_eq!(settings(&again), wanted);
    assert_eq!(changes(&again), Vec::<String>::new());
}

#[test]
fn an_env_file_says_only_what_is_written_in_it() {
    let fixture = Fixture::new("again-file");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let repo = fs::canonicalize(&fixture.repo).unwrap();
    let file = fixture.home.path().join("env.yaml");
    let write = |resources: &str| {
        let text = format!(
            "apiVersion: sysemble/env/v1\nname: dev\nruntime: vm\nrepo:\n  path: {}\n{resources}",
            repo.display()
        );
        fs::write(&file, text).unwrap();
        json!({"name": "dev", "file": &file})
    };
    // A new one: the file, then the built-in values.
    start(&client, &repo, write("resources:\n  cpus: 2\n"));
    let new = status(&client, "dev");
    assert_eq!((&new["cpus"], &new["memory_mb"]), (&json!(2), &json!(4096)));
    down(&client, "dev");
    start(&client, &repo, json!({"name": "dev", "memory_mb": 3072}));
    down(&client, "dev");
    // What the file leaves out stays; what it says is taken.
    let told = start(&client, &repo, write("resources:\n  cpus: 3\n"));
    assert_eq!(changes(&told), ["cpus 2 -> 3"]);
    let after = status(&client, "dev");
    assert_eq!(
        (&after["cpus"], &after["memory_mb"]),
        (&json!(3), &json!(3072))
    );
    down(&client, "dev");
    let told = start(&client, &repo, write(""));
    assert_eq!(changes(&told), Vec::<String>::new());
}

#[test]
fn a_name_from_the_directory_is_not_another_projects() {
    let fixture = Fixture::new("again-namesake");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let mine = directory(&fixture, "mine/app");
    let other = directory(&fixture, "other/app");
    start(&client, &mine, json!({}));
    assert_eq!(status(&client, "app")["repo"]["host"], json!(mine));

    for running in [true, false] {
        // The same directory is the same workspace.
        start(&client, &mine, json!({}));
        if !running {
            down(&client, "app");
        }
        let refused = call_from(&client, &other, "env.up", json!({}));
        assert_eq!(error_code(&refused), "SYSEMBLE_INVALID_ARGUMENT");
        let message = error_message(&refused);
        assert!(message.contains(mine.to_str().unwrap()), "{message}");
        assert!(message.contains(other.to_str().unwrap()), "{message}");
        assert_eq!(status(&client, "app")["repo"]["host"], json!(mine));
    }
    // Moved: the directory it had is gone, and the new place can be said.
    let moved = fixture.home.path().join("moved");
    fs::rename(&mine, &moved).unwrap();
    let gone = call_from(&client, &moved, "env.up", json!({"name": "app"}));
    assert_eq!(error_code(&gone), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error_message(&gone).contains("不在了"), "{gone}");
    start(&client, &moved, json!({"name": "app", "repo": "."}));
    let moved = fs::canonicalize(moved).unwrap();
    assert_eq!(status(&client, "app")["repo"]["host"], json!(moved));
}

#[test]
fn the_users_home_is_never_shared_whatever_way_it_is_named() {
    let fixture = Fixture::new("again-home");
    let people = directory(&fixture, "people");
    let home = directory(&fixture, "people/ana");
    let project = directory(&fixture, "people/ana/project");
    let mut config = fixture.config();
    config.user_homes = vec![home.clone()];
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let file = home.join("env.yaml");
    fs::write(
        &file,
        "apiVersion: sysemble/env/v1\nname: dev\nruntime: vm\nrepo:\n  path: .\n",
    )
    .unwrap();
    let root = Path::new("/");
    for (cwd, params) in [
        (home.as_path(), json!({"name": "dev"})),
        (home.as_path(), json!({})),
        (root, json!({"name": "dev"})),
        (root, json!({"name": "dev", "repo": "."})),
        (project.as_path(), json!({"name": "dev", "repo": ".."})),
        (project.as_path(), json!({"name": "dev", "repo": &home})),
        (
            project.as_path(),
            json!({"name": "dev", "repo": &people, "repo_mode": "ro"}),
        ),
        (project.as_path(), json!({"name": "dev", "repo": "/"})),
        (project.as_path(), json!({"name": "dev", "file": &file})),
    ] {
        let refused = call_from(&client, cwd, "env.up", params.clone());
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{params}: {refused}"
        );
        assert!(
            error_message(&refused).contains("不属于这个项目的东西也交给工位"),
            "{params}: {refused}"
        );
    }
    assert_eq!(
        client.call("env.list", json!({}))["result"]["envs"],
        json!([])
    );
    // Without a shared directory it does not matter from where.
    start(&client, &home, json!({"name": "bare", "repo_mode": "none"}));
    down(&client, "bare");
    start(&client, root, json!({"name": "bare"}));
    assert_eq!(status(&client, "bare")["repo"]["access"], "none");
    down(&client, "bare");
    // Whoever names a directory then wants it.
    start(&client, &project, json!({"name": "bare", "repo": "."}));
    let after = settings(&status(&client, "bare"));
    assert_eq!(
        (&after["repo"], &after["repo_mode"]),
        (&json!(project), &json!("rw"))
    );
    // One that has it from before is not started with it again.
    down(&client, "bare");
    let record = fixture.home.path().join("workspaces/bare/workspace.json");
    drop(runtime);
    let text = fs::read_to_string(&record).unwrap();
    let old = text.replace(project.to_str().unwrap(), home.to_str().unwrap());
    assert_ne!(old, text);
    fs::write(&record, old).unwrap();
    let mut config = fixture.config();
    config.user_homes = vec![home.clone()];
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let refused = call_from(&client, &project, "env.up", json!({"name": "bare"}));
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    start(&client, &project, json!({"name": "bare", "repo": "."}));
}
