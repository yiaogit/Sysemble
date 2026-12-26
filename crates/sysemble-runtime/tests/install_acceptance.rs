//! Installing a system from a disc (design 0031): the methods as the app
//! calls them, over the scripted helper; what the socket is told of any of
//! it; and what is on the disk at every step.

mod install_support;
mod support;

use std::ffi::CString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use install_support::*;
use serde_json::{json, Value};
use support::*;
use sysemble_api::{Lang, METHODS};
use sysemble_runtime::supervisor::SupervisorConfig;

/// One installation machine in a refusal for want of memory, which an agent
/// can be given too: not which.
const INSTALLING: &str = "a system the user is installing (512 MiB)";

fn deb() -> Value {
    json!({"name": "deb"})
}

// ---- Where it cannot be done.

/// Where the machine has no window nobody could see what is being installed:
/// it does not start, and nothing is looked at or made. The rest goes on.
#[test]
fn without_a_window_nothing_is_installed_and_what_is_there_stays() {
    let bench = Bench::new("inst-no-window");
    bench.start("begun");
    bench.done("install.stop", json!({"name": "begun", "force": true}));
    let bench = bench.restarted_with(|_| {}, &|config| config.install_window = false);
    // Not even the disc is asked for: there is none at this path.
    let start = json!({"name": "deb", "iso": "/nowhere/deb.iso", "disk_gb": 1});
    for (method, params) in [
        ("install.start", start),
        ("install.resume", json!({"name": "begun", "disc": true})),
        ("install.resume", json!({"name": "begun", "disc": false})),
    ] {
        let error = bench.refused(method, params, "SYSEMBLE_HOST_UNSUPPORTED");
        assert!(error.to_string().contains("窗口"), "{error}");
        assert!(error["next"].is_string(), "{error}");
    }
    assert!(!bench.home().join("installs/deb").exists());
    let listed = bench.done("install.list", json!({}));
    let installs = listed["installs"].as_array().unwrap();
    assert_eq!(installs.len(), 1, "{listed}");
    assert_eq!(installs[0]["state"], "stopped", "{listed}");
    assert_eq!(bench.done("image.list", json!({}))["images"], json!([]));
    bench.done("install.abandon", json!({"name": "begun"}));
    assert!(!bench.home().join("installs/begun").exists());
}

/// Where something else draws the windows it is enough that the user is at a
/// screen: then the installation starts, and its helper knows what draws.
#[test]
fn a_window_program_and_a_screen_are_enough_to_install() {
    let bench = Bench::new("inst-window-program");
    let with = |session: bool| {
        move |config: &mut SupervisorConfig| {
            config.install_window = false;
            config.window_program = Some("/opt/app/window".into());
            config.graphical_session = session;
        }
    };
    let bench = bench.restarted_with(|_| {}, &with(false));
    let error = bench.refused(
        "install.start",
        bench.starting("deb"),
        "SYSEMBLE_HOST_UNSUPPORTED",
    );
    assert!(error.to_string().contains("图形会话"), "{error}");
    assert!(!bench.home().join("installs/deb").exists());
    let bench = bench.restarted_with(|_| {}, &with(true));
    bench.start("deb");
    let told = fs::read_to_string(bench.peer("deb").join("helper-args.txt")).unwrap();
    assert!(
        told.lines()
            .next()
            .unwrap()
            .contains(" --window-program /opt/app/window"),
        "{told}"
    );
}

// ---- Whose it is.

#[test]
fn every_method_is_refused_on_the_socket_whoever_it_says_is_asking() {
    let bench = Bench::new("inst-socket");
    let methods: Vec<_> = METHODS
        .iter()
        .filter(|spec| {
            spec.name.starts_with("install.")
                || ["image.list", "image.rm", "image.grow", "env.grow"].contains(&spec.name)
        })
        .collect();
    assert_eq!(methods.len(), 14);
    let disc = bench.disc();
    for spec in methods {
        let mut params = (spec.example_params)();
        if spec.name == "install.start" {
            params["iso"] = json!(disc);
        }
        for actor in ["agent", "user", "system"] {
            // Also when the parameters make no sense: nothing is said of them.
            for params in [params.clone(), json!({"no": "such"})] {
                let error = bench.on_the_socket(spec.name, params, actor).unwrap_err();
                assert_eq!(
                    error["code"], "SYSEMBLE_USER_IN_CONTROL",
                    "{}: {error}",
                    spec.name
                );
            }
        }
    }
    assert!(!bench.home().join("installs").exists());
    assert!(!bench.home().join("local-images").exists());
    // What was tried is in the history, with the disc's name and no path.
    let rows = bench.history("install.start");
    assert!(!rows.is_empty());
    for row in oplog(bench.home()) {
        let text = row.to_string();
        assert!(!text.contains("/discs"), "{text}");
        assert!(
            !text.contains(&*bench.outside.path().to_string_lossy()),
            "{text}"
        );
    }
    assert!(rows[0]["summary"].as_str().unwrap().contains("deb.iso"));
}

#[test]
fn an_agent_can_read_nothing_of_an_installation_but_its_history() {
    let bench = Bench::new("inst-agent");
    bench.up("dev", json!({}));
    bench.start("zebra");
    bench.done("install.stop", json!({"name": "zebra", "force": true}));
    bench.done("install.attach", json!({"name": "zebra", "size_gb": 1}));
    bench.done("install.resume", json!({"name": "zebra", "disc": true}));
    let own = bench.outside.path().to_string_lossy().into_owned();
    let mut asked = 0;
    for spec in METHODS
        .iter()
        .filter(|spec| !spec.requires_user && (spec.read_only || spec.name == "gc"))
    {
        let mut params = (spec.example_params)();
        if spec.name == "gc" {
            params = json!({"dry_run": true});
        }
        for params in [
            params,
            json!({}),
            json!({"env": "dev"}),
            json!({"name": "zebra"}),
        ] {
            // A refusal may repeat the name it was asked about.
            let named = params["name"] == "zebra";
            let answer = bench.on_the_socket(spec.name, params, "agent");
            let text = format!("{answer:?}");
            asked += usize::from(answer.is_ok());
            for word in [&own, "deb.iso", "installs/"] {
                assert!(
                    spec.name.starts_with("history.") || !text.contains(word),
                    "{}: {text}",
                    spec.name
                );
            }
            assert!(
                named || spec.name.starts_with("history.") || !text.contains("zebra"),
                "{}: {text}",
                spec.name
            );
            assert!(!text.contains(&own), "{}: {text}", spec.name);
        }
    }
    assert!(asked > 10, "{asked}");
    // The rows: what was done, to `install:zebra`, by the user.
    let answer = bench
        .on_the_socket("history.query", json!({}), "agent")
        .unwrap();
    let rows: Vec<&Value> = answer["records"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .filter(|row| row["target"] == "install:zebra")
        .collect();
    let methods: Vec<&str> = rows
        .iter()
        .map(|row| row["method"].as_str().unwrap())
        .collect();
    for method in [
        "install.start",
        "install.stop",
        "install.attach",
        "install.resume",
    ] {
        assert!(methods.contains(&method), "{methods:?}");
    }
    assert!(rows.iter().all(|row| row["actor"] == "user"), "{rows:?}");
}

// ---- Start.

#[test]
fn an_installation_starts_with_an_empty_disk_and_the_disc_and_nothing_else() {
    let bench = Bench::new("inst-start");
    let disc = bench.disc();
    let started = bench.done(
        "install.start",
        json!({"name": "deb", "iso": disc, "disk_gb": 4}),
    );
    assert_eq!(started["state"], "running", "{started}");
    assert_eq!(started["cpus"], 2, "{started}");
    assert_eq!(started["memory_mb"], 4096, "{started}");
    assert_eq!(started["disk_bytes"], 4 * GB, "{started}");
    assert_eq!(started["boots"], 1, "{started}");
    assert_eq!(started["network"], "none", "{started}");
    assert_eq!(started["disks"], json!([]), "{started}");
    assert_eq!(
        started["disc"],
        json!({"path": disc, "file": "deb.iso", "bytes": DISC.len(),
            "sha256": sha256(DISC), "attached": true})
    );
    assert_eq!(started["window"]["open"], false, "{started}");
    assert!(started.get("progress").is_none(), "{started}");
    assert!(started.get("stopped_at").is_none(), "{started}");
    assert_eq!(bench.status("deb")["state"], "running");

    let peer = bench.peer("deb");
    let (dir, disk) = (peer.display().to_string(), peer.join("disk.img"));
    let disk_path = disk.display().to_string();
    assert_eq!(
        bench.helper_words("deb"),
        [
            "serve",
            "--mode",
            "target",
            "--state-dir",
            &dir,
            "--name",
            "install:deb",
            "--disk",
            &disk_path,
            "--cpus",
            "2",
            "--memory-mb",
            "4096",
            "--display",
            "1280x800",
            "--control-stdin",
            "--disc",
            &disc,
        ]
    );
    // An empty disk of its whole length, for the owner only.
    let metadata = fs::metadata(&disk).unwrap();
    assert_eq!((metadata.len(), metadata.blocks()), (4 * GB, 0));
    let home = bench.home();
    assert_eq!(mode(&disk), 0o600);
    assert_eq!(mode(&home.join("installs")), 0o700);
    assert_eq!(mode(&home.join("installs/deb")), 0o700);
    assert_eq!(mode(&home.join("installs/deb/install.json")), 0o600);
    assert_eq!(mode(&peer), 0o700);
    // It is in no list of workspaces and nobody's target.
    let envs = bench.call("env.list", json!({})).unwrap();
    assert_eq!(envs["envs"], json!([]), "{envs}");
}

#[test]
fn one_that_does_not_start_leaves_nothing() {
    let bench = Bench::new("inst-nostart");
    let why = "this system version has no removable storage device";
    bench.script("install:deb", "start-fails", why);
    let error = bench
        .ask("install.start", bench.starting("deb"))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{error}");
    assert!(error["message"].as_str().unwrap().contains(why), "{error}");
    assert_gone(&bench, "deb");
    // The name and the disc are free: the next one starts.
    bench.start("deb");
}

#[test]
fn a_disc_or_a_size_that_will_not_do_is_refused_before_anything_is_made() {
    let bench = Bench::new("inst-iso");
    let mut qcow2 = vec![0u8; 1024];
    qcow2[..4].copy_from_slice(b"QFI\xfb");
    let pipe = bench.outside.path().join("pipe");
    let name = CString::new(pipe.to_str().unwrap()).unwrap();
    // SAFETY: `name` is a valid C string.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let dangling = bench.outside.path().join("dangling.iso");
    std::os::unix::fs::symlink("/nowhere/at/all", &dangling).unwrap();
    let inside = bench.home().join("inside.iso");
    fs::write(&inside, DISC).unwrap();
    let around = bench.outside.path().join("around.iso");
    std::os::unix::fs::symlink(&inside, &around).unwrap();
    for (what, path) in [
        ("missing", "/nowhere/at/all.iso".to_string()),
        ("a directory", bench.outside.path().display().to_string()),
        ("a pipe", pipe.display().to_string()),
        ("a link to nothing", dangling.display().to_string()),
        ("empty", bench.own("empty.iso", b"")),
        ("no whole sectors", bench.own("odd.iso", &[1u8; 700])),
        ("not raw", bench.own("disk.qcow2", &qcow2)),
        ("the runtime's own", inside.display().to_string()),
        ("a link to the runtime's own", around.display().to_string()),
    ] {
        let mut params = bench.starting("deb");
        params["iso"] = json!(path);
        let error = bench.ask("install.start", params).expect_err(what);
        assert_eq!(
            error["code"], "SYSEMBLE_INVALID_ARGUMENT",
            "{what}: {error}"
        );
        assert!(
            error["message"].as_str().unwrap().contains("iso"),
            "{error}"
        );
        assert_gone(&bench, "deb");
    }
    // A link of the user's own is followed, and what it leads to is kept.
    let disc = bench.disc();
    let link = bench.outside.path().join("link.iso");
    std::os::unix::fs::symlink(&disc, &link).unwrap();
    let mut params = bench.starting("deb");
    params["iso"] = json!(link);
    assert_eq!(bench.done("install.start", params)["disc"]["path"], disc);
}

#[test]
fn the_whole_length_of_a_disk_must_fit_with_a_margin() {
    let bench = Bench::with("inst-room", &|config| {
        config.disk_free_bytes = Some((1 << 30) + 4 * GB);
    });
    let mut params = bench.starting("deb");
    params["disk_gb"] = json!(5);
    let error = bench.refused("install.start", params, "SYSEMBLE_INVALID_ARGUMENT");
    let message = error["message"].as_str().unwrap();
    assert!(message.starts_with("宿主的盘放不下"), "{message}");
    assert_gone(&bench, "deb");
    bench.start("deb");
    bench.done("install.stop", json!({"name": "deb", "force": true}));
    // More of it, and more beside it: what is added is counted.
    bench.refused(
        "install.grow",
        json!({"name": "deb", "disk_gb": 9}),
        "SYSEMBLE_INVALID_ARGUMENT",
    );
    bench.refused(
        "install.attach",
        json!({"name": "deb", "size_gb": 5}),
        "SYSEMBLE_INVALID_ARGUMENT",
    );
    bench.done("install.grow", json!({"name": "deb", "disk_gb": 8}));
    bench.done("install.attach", json!({"name": "deb", "size_gb": 4}));
}

#[test]
fn a_name_somebody_else_has_is_refused_and_an_installations_keeps_nobody_out() {
    let bench = Bench::new("inst-names");
    bench.up("dev", json!({"display": true}));
    bench.share("a.img", [7u8; 4096]);
    bench.share(
        "peer.yaml",
        "apiVersion: sysemble.dev/target/v1\nimage: a.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\n",
    );
    bench
        .call(
            "target.up",
            json!({"env": "dev", "name": "t1", "file": "peer.yaml"}),
        )
        .unwrap();
    bench.image("done");
    bench.start("deb");
    for (name, what) in [
        ("dev", "工位"),
        ("t1", "被测机"),
        ("done", "本机镜像"),
        ("deb", "安装"),
    ] {
        let error = bench.refused(
            "install.start",
            bench.starting(name),
            "SYSEMBLE_INVALID_ARGUMENT",
        );
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(what), "{name}: {message}");
    }
    assert_eq!(bench.installs(), ["deb"]);
    // The other way round nothing is refused.
    bench.up("deb", json!({}));
    assert_eq!(bench.status("deb")["state"], "running");
    let envs = bench.call("env.list", json!({})).unwrap();
    assert!(names_of(&envs["envs"], "name").contains(&"deb".to_string()));
    // Each keeps its own rows and its own machine.
    bench.done("install.stop", json!({"name": "deb", "force": true}));
    let status = bench.call("env.status", json!({"env": "deb"})).unwrap();
    assert_eq!(status["state"], "ready", "{status}");
}

#[test]
fn what_is_not_there_is_not_found() {
    let bench = Bench::new("inst-none");
    for (method, params) in [
        ("install.list", deb()),
        ("install.window", json!({"name": "deb", "action": "open"})),
        ("install.stop", deb()),
        ("install.resume", json!({"name": "deb", "disc": true})),
        ("install.attach", json!({"name": "deb", "size_gb": 1})),
        ("install.detach", json!({"name": "deb", "disk": "d1"})),
        ("install.grow", json!({"name": "deb", "disk_gb": 9})),
        ("install.finish", deb()),
        ("install.abandon", deb()),
        ("image.rm", deb()),
        ("image.grow", json!({"name": "deb", "disk_gb": 9})),
        ("env.grow", json!({"env": "deb", "disk_gb": 9})),
    ] {
        bench.refused(method, params, "SYSEMBLE_NOT_FOUND");
    }
    assert!(bench.installs().is_empty() && bench.images().is_empty());
}

// ---- Stop.

#[test]
fn the_power_button_stops_a_guest_that_listens() {
    let bench = Bench::new("inst-stop");
    bench.start("deb");
    let stopped = bench.done("install.stop", deb());
    assert_eq!(stopped["state"], "stopped", "{stopped}");
    assert!(stopped["stopped_at"].is_string(), "{stopped}");
    let told: Vec<Value> = bench
        .helpers
        .received("install:deb")
        .into_iter()
        .filter(|command| command["cmd"] != "status")
        .collect();
    assert_eq!(told, [json!({"cmd": "shutdown"})]);
    assert_eq!(bench.taking(), "nothing");
    // Once more changes nothing.
    assert_eq!(bench.done("install.stop", deb())["state"], "stopped");
    assert_eq!(
        bench.done("install.stop", json!({"name": "deb", "force": true}))["boots"],
        1
    );
}

#[test]
fn a_guest_that_takes_no_notice_runs_on_until_its_power_is_cut() {
    let bench = Bench::with("inst-deaf", &|config| {
        config.install_off_wait = Duration::from_millis(200);
    });
    bench.start("deb");
    bench.guest_writes("deb", b"something");
    bench.helpers.rule(
        "install:deb",
        json!({"cmd": "shutdown", "stay": true, "keep": true}),
    );
    for method in ["install.stop", "install.finish"] {
        let error = bench.refused(method, deb(), "SYSEMBLE_BUSY");
        assert!(error["next"].as_str().unwrap().contains("断电"), "{error}");
        let status = bench.status("deb");
        assert_eq!(status["state"], "running", "{method}: {status}");
        assert_eq!(status["boots"], 1, "{status}");
    }
    assert!(bench.images().is_empty());
    let told = bench.helpers.received("install:deb");
    assert!(!told.iter().any(|command| command["cmd"] == "stop"));
    let cut = bench.done("install.stop", json!({"name": "deb", "force": true}));
    assert_eq!(cut["state"], "stopped", "{cut}");
    assert_eq!(bench.taking(), "nothing");
}

#[test]
fn a_power_button_that_cannot_be_pressed_says_why_and_changes_nothing() {
    let bench = Bench::new("inst-button");
    bench.start("deb");
    bench.guest_writes("deb", b"a system");
    for (refusal, code, says, next) in [
        (
            json!({"error": "the machine is paused", "kind": "paused"}),
            "SYSEMBLE_BUSY",
            "暂停",
            "断电",
        ),
        // The framework cannot ask the guest: its own words, no kind.
        (
            json!({"error": "a stop cannot be requested now"}),
            "SYSEMBLE_INTERNAL",
            "a stop cannot be requested now",
            "在窗口里",
        ),
    ] {
        let mut rule = json!({"cmd": "shutdown", "keep": true});
        for (key, value) in refusal.as_object().unwrap() {
            rule[key] = value.clone();
        }
        bench.helpers.rule("install:deb", rule);
        for method in ["install.stop", "install.finish"] {
            let error = bench.refused(method, deb(), code);
            assert!(error["message"].as_str().unwrap().contains(says), "{error}");
            assert!(error["next"].as_str().unwrap().contains(next), "{error}");
            let status = bench.status("deb");
            assert_eq!(status["state"], "running", "{method}: {status}");
            assert!(status.get("stopped_at").is_none(), "{status}");
        }
        assert_eq!(bench.taking(), INSTALLING);
        // The way out that is named works.
        bench.done("install.stop", json!({"name": "deb", "force": true}));
        let rules = bench.home().join("stand-in/helpers/install:deb/rules");
        for name in entries(&rules) {
            fs::remove_file(rules.join(name)).unwrap();
        }
        bench.done("install.resume", json!({"name": "deb", "disc": true}));
    }
    assert!(bench.images().is_empty());
}

#[test]
fn a_guest_that_powers_itself_off_is_seen_to_have_stopped() {
    let bench = Bench::new("inst-itself");
    bench.start("deb");
    bench.helpers.event("install:deb", json!({"exit": 0}));
    bench.until("it has stopped", || {
        bench.status("deb")["state"] == "stopped"
    });
    assert!(bench.status("deb")["stopped_at"].is_string());
    assert_eq!(bench.taking(), "nothing");
}

// ---- Resume.

#[test]
fn it_goes_on_with_the_disc_or_without_and_keeps_its_disk_and_variables() {
    let bench = Bench::new("inst-resume");
    bench.start("deb");
    bench.refused(
        "install.resume",
        json!({"name": "deb", "disc": true}),
        "SYSEMBLE_BUSY",
    );
    let peer = bench.peer("deb");
    bench.guest_writes("deb", b"half installed");
    fs::write(peer.join("efi-vars.fd"), "variables").unwrap();
    bench.done("install.stop", deb());
    let disc = bench.disc();

    let ejected = bench.done("install.resume", json!({"name": "deb", "disc": false}));
    assert_eq!(ejected["state"], "running", "{ejected}");
    assert_eq!(ejected["boots"], 2, "{ejected}");
    assert_eq!(ejected["disc"]["attached"], false, "{ejected}");
    assert_eq!(ejected["disc"]["path"], disc, "{ejected}");
    assert!(storage_of(&bench.helper_words("deb")).is_empty());
    assert_eq!(fs::read(peer.join("efi-vars.fd")).unwrap(), b"variables");
    assert_eq!(
        &fs::read(peer.join("disk.img")).unwrap()[512..526],
        b"half installed"
    );

    bench.done("install.stop", deb());
    let with = bench.done("install.resume", json!({"name": "deb", "disc": true}));
    assert_eq!(with["disc"]["attached"], true, "{with}");
    assert_eq!(storage_of(&bench.helper_words("deb")), ["--disc", &disc]);
}

#[test]
fn a_disc_that_is_another_one_now_is_refused_and_one_that_was_only_touched_is_not() {
    let bench = Bench::new("inst-disc");
    bench.start("deb");
    bench.done("install.stop", deb());
    let disc = bench.disc();
    let resume = |disc: bool| json!({"name": "deb", "disc": disc});

    // Written again with the same bytes: read through, and accepted.
    fs::File::options()
        .write(true)
        .open(&disc)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    bench.done("install.resume", resume(true));
    bench.done("install.stop", deb());
    // Another file with the same bytes in its place.
    fs::rename(&disc, format!("{disc}.old")).unwrap();
    fs::copy(format!("{disc}.old"), &disc).unwrap();
    bench.done("install.resume", resume(true));
    bench.done("install.stop", deb());

    // Other bytes of the same length; another length; gone.
    for change in ["bytes", "length", "gone"] {
        match change {
            "bytes" => write_at(disc.as_ref(), b"other", 0),
            "length" => fs::write(&disc, [3u8; 8192]).unwrap(),
            _ => fs::remove_file(&disc).unwrap(),
        }
        let error = bench.refused("install.resume", resume(true), "SYSEMBLE_INVALID_ARGUMENT");
        assert!(
            error["next"].as_str().unwrap().contains("安装盘"),
            "{error}"
        );
        let status = bench.status("deb");
        assert_eq!(status["state"], "stopped", "{change}: {status}");
        assert_eq!(status["boots"], 3, "{change}: {status}");
    }
    // Without it it goes on, and what is known of the disc stays.
    let ejected = bench.done("install.resume", resume(false));
    assert_eq!(ejected["disc"]["sha256"], sha256(DISC), "{ejected}");
    bench.done("install.stop", deb());
    fs::rename(format!("{disc}.old"), &disc).unwrap();
    bench.done("install.resume", resume(true));
}

#[test]
fn one_that_does_not_go_on_is_as_it_was() {
    let bench = Bench::new("inst-noresume");
    bench.start("deb");
    bench.guest_writes("deb", b"half installed");
    bench.done("install.stop", deb());
    let before = bench.status("deb");
    bench.script("install:deb", "start-fails", "no such luck");
    let error = bench
        .ask("install.resume", json!({"name": "deb", "disc": false}))
        .unwrap_err();
    assert!(error["message"].as_str().unwrap().contains("no such luck"));
    let mut after = bench.status("deb");
    after["window"]["as_of"] = before["window"]["as_of"].clone();
    assert_eq!(after, before);
    assert_eq!(bench.taking(), "nothing");
    let resumed = bench.done("install.resume", json!({"name": "deb", "disc": true}));
    assert_eq!(resumed["boots"], 2, "{resumed}");
}

// ---- Other disks.

#[test]
fn empty_disks_and_sticks_are_put_in_and_taken_out_while_it_is_stopped() {
    let bench = Bench::new("inst-attach");
    let disc = bench.disc();
    let stick = bench.own("stick.img", &[5u8; 2048]);
    let locked = bench.own("driver.iso", &[6u8; 1024]);
    bench.start("deb");
    for (method, params) in [
        ("install.attach", json!({"name": "deb", "size_gb": 1})),
        ("install.detach", json!({"name": "deb", "disk": "d1"})),
        ("install.grow", json!({"name": "deb", "disk_gb": 8})),
    ] {
        bench.refused(method, params, "SYSEMBLE_BUSY");
    }
    bench.done("install.stop", deb());
    let attach = |more: Value| {
        let mut params = deb();
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    bench.done(
        "install.attach",
        attach(json!({"image": stick, "readonly": false})),
    );
    bench.done("install.attach", attach(json!({"size_gb": 2})));
    let status = bench.done(
        "install.attach",
        attach(json!({"image": locked, "readonly": true})),
    );
    assert_eq!(
        status["disks"],
        json!([
            {"id": "d1", "kind": "removable", "bytes": 2048, "path": stick, "readonly": false},
            {"id": "d2", "kind": "blank", "bytes": 2 * GB, "readonly": false},
            {"id": "d3", "kind": "removable", "bytes": 1024, "path": locked, "readonly": true},
        ])
    );
    let blank = bench.peer("deb").join("blank-d2.img");
    assert_eq!((length(&blank), mode(&blank)), (2 * GB, 0o600));

    bench.done("install.resume", json!({"name": "deb", "disc": true}));
    let blank_path = blank.display().to_string();
    assert_eq!(
        storage_of(&bench.helper_words("deb")),
        [
            "--disc",
            &disc,
            "--usb-disk",
            &stick,
            "--data-disk",
            &blank_path,
            "--usb-disk-ro",
            &locked
        ]
    );
    bench.done("install.stop", deb());

    // Four at most.
    bench.done("install.attach", attach(json!({"size_gb": 1})));
    bench.refused(
        "install.attach",
        attach(json!({"size_gb": 1})),
        "SYSEMBLE_INVALID_ARGUMENT",
    );
    // An empty disk goes with what is on it, the user's file stays, and a
    // number is not used again.
    bench.refused(
        "install.detach",
        json!({"name": "deb", "disk": "d9"}),
        "SYSEMBLE_NOT_FOUND",
    );
    for disk in ["d1", "d2", "d4"] {
        bench.done("install.detach", json!({"name": "deb", "disk": disk}));
    }
    assert!(!blank.exists());
    assert_eq!(fs::read(&stick).unwrap(), [5u8; 2048]);
    let status = bench.done("install.attach", attach(json!({"size_gb": 1})));
    assert_eq!(names_of(&status["disks"], "id"), ["d3", "d5"]);
    // A stick that is gone when it is to start: said so, and it stays off.
    fs::remove_file(&locked).unwrap();
    let error = bench.refused(
        "install.resume",
        json!({"name": "deb", "disc": true}),
        "SYSEMBLE_INVALID_ARGUMENT",
    );
    assert!(error["next"].as_str().unwrap().contains("盘"), "{error}");
    bench.done("install.detach", json!({"name": "deb", "disk": "d3"}));
    bench.done("install.resume", json!({"name": "deb", "disc": true}));
}

#[test]
fn a_file_is_in_two_places_only_where_neither_writes_to_it_and_once_in_a_machine() {
    let bench = Bench::new("inst-twice");
    let disc = bench.disc();
    let stick = bench.own("stick.img", &[5u8; 2048]);
    let link = bench.outside.path().join("link.img");
    std::os::unix::fs::symlink(&stick, &link).unwrap();
    let second = bench.outside.path().join("second-name.img");
    fs::hard_link(&stick, &second).unwrap();
    for name in ["deb", "rpm"] {
        bench.start(name);
        bench.done("install.stop", json!({"name": name}));
    }
    let attach = |name: &str, image: &str, readonly: bool| json!({"name": name, "image": image, "readonly": readonly});
    let refused = |params: Value| {
        bench.refused("install.attach", params, "SYSEMBLE_INVALID_ARGUMENT");
    };
    // The disc: read by both machines, so nobody writes to it; and the
    // helper takes no file twice, so not beside itself either.
    for name in ["deb", "rpm"] {
        for readonly in [false, true] {
            refused(attach(name, &disc, readonly));
        }
    }
    // Two that read are fine, one that writes is not, by whatever name.
    bench.done("install.attach", attach("deb", &stick, true));
    bench.done("install.attach", attach("rpm", &stick, true));
    for name in ["deb", "rpm"] {
        for other in [
            stick.as_str(),
            link.to_str().unwrap(),
            second.to_str().unwrap(),
        ] {
            for readonly in [false, true] {
                refused(attach(name, other, readonly));
            }
        }
    }
    bench.done("install.detach", json!({"name": "rpm", "disk": "d1"}));
    refused(attach("rpm", second.to_str().unwrap(), false));
    bench.done("install.detach", json!({"name": "deb", "disk": "d1"}));
    bench.done("install.attach", attach("rpm", &stick, false));
    refused(attach("deb", &stick, true));
    // A disc somebody writes to is no installer disc.
    let mut params = bench.starting("third");
    params["iso"] = json!(stick);
    bench.refused("install.start", params, "SYSEMBLE_INVALID_ARGUMENT");
    // One file put in another's place while both were stopped.
    let other = bench.own("other.img", &[8u8; 2048]);
    bench.done("install.attach", attach("deb", &other, true));
    fs::remove_file(&other).unwrap();
    fs::hard_link(&stick, &other).unwrap();
    bench.refused(
        "install.resume",
        json!({"name": "deb", "disc": true}),
        "SYSEMBLE_INVALID_ARGUMENT",
    );
    assert_eq!(bench.status("deb")["state"], "stopped");
}

/// Two paths that were two files when they were attached: a machine is not
/// started with one file in two places, which its helper would refuse.
#[test]
fn two_paths_that_have_become_one_file_are_seen_when_it_starts_again() {
    let bench = Bench::new("inst-became");
    let disc = bench.disc();
    let sticks = ["a.img", "b.img"].map(|name| bench.own(name, &[5u8; 2048]));
    bench.start("deb");
    bench.done("install.stop", deb());
    for (stick, readonly) in [(&sticks[0], true), (&sticks[1], true)] {
        bench.done(
            "install.attach",
            json!({"name": "deb", "image": stick, "readonly": readonly}),
        );
    }
    let starts = || {
        bench
            .helpers
            .places(|line| line["sent"]["event"] == "ready")
            .len()
    };
    let resume = |disc: bool| json!({"name": "deb", "disc": disc});
    let one_file = |of: &str, with: &str| {
        fs::remove_file(of).unwrap();
        fs::hard_link(with, of).unwrap();
    };
    let before = starts();
    // The two sticks, with the disc and without.
    one_file(&sticks[1], &sticks[0]);
    for disc in [true, false] {
        let error = bench.refused("install.resume", resume(disc), "SYSEMBLE_INVALID_ARGUMENT");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(&sticks[1]), "{message}");
    }
    // A stick and the disc: only where the disc is in.
    one_file(&sticks[1], &disc);
    bench.refused("install.resume", resume(true), "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(bench.status("deb")["boots"], 1);
    assert_eq!(starts(), before);
    bench.done("install.resume", resume(false));
    bench.done("install.stop", deb());
    bench.done("install.detach", json!({"name": "deb", "disk": "d2"}));
    bench.done("install.resume", resume(true));
}

/// Two installations have a lock each: what one of them attaches must be seen
/// by the other also when both are asked at the same moment.
#[test]
fn of_two_that_want_to_write_to_one_file_at_the_same_moment_one_is_refused() {
    let bench = Bench::new("inst-race");
    let stick = bench.own("stick.img", &[5u8; 2048]);
    // Long to read through, so that the other call comes in between.
    let large = bench.own("large.iso", &[1u8; 512]);
    fs::File::options()
        .write(true)
        .open(&large)
        .unwrap()
        .set_len(64 * GB)
        .unwrap();
    for name in ["deb", "rpm"] {
        bench.start(name);
        bench.done("install.stop", json!({"name": name}));
    }
    let runtime = bench.runtime.runtime();
    let ask = |method: &str, params: Value| as_the_user(runtime, method, params, Lang::En);
    for _ in 0..20 {
        let attach = |name: &str| {
            ask(
                "install.attach",
                json!({"name": name, "image": stick, "readonly": false}),
            )
        };
        let both = std::thread::scope(|scope| {
            let first = scope.spawn(|| attach("deb"));
            [attach("rpm"), first.join().unwrap()]
        });
        assert_eq!(both.iter().filter(|one| one.is_ok()).count(), 1, "{both:?}");
        for status in both.into_iter().flatten() {
            let params = json!({"name": status["name"], "disk": status["disks"][0]["id"]});
            bench.done("install.detach", params);
        }
    }
    for round in 0..4 {
        let mut params = bench.starting("third");
        params["iso"] = json!(large);
        let (started, attached) = std::thread::scope(|scope| {
            let starting = scope.spawn(|| ask("install.start", params));
            // At another moment of the reading each time.
            std::thread::sleep(Duration::from_millis(5 * round));
            let attached = ask(
                "install.attach",
                json!({"name": "deb", "image": large, "readonly": false}),
            );
            (starting.join().unwrap(), attached)
        });
        assert!(
            started.is_ok() != attached.is_ok(),
            "{started:?} {attached:?}"
        );
        match attached {
            Ok(status) => bench.done(
                "install.detach",
                json!({"name": "deb", "disk": status["disks"][0]["id"]}),
            ),
            Err(_) => bench.done("install.abandon", json!({"name": "third"})),
        };
    }
}

#[test]
fn a_disk_only_grows() {
    let bench = Bench::new("inst-grow");
    bench.start("deb");
    bench.guest_writes("deb", b"half installed");
    bench.done("install.stop", deb());
    for size in [1, 4] {
        bench.refused(
            "install.grow",
            json!({"name": "deb", "disk_gb": size}),
            "SYSEMBLE_INVALID_ARGUMENT",
        );
    }
    let grown = bench.done("install.grow", json!({"name": "deb", "disk_gb": 6}));
    assert_eq!(grown["disk_bytes"], 6 * GB, "{grown}");
    let disk = fs::read(bench.peer("deb").join("disk.img")).unwrap();
    assert_eq!(disk.len() as u64, 6 * GB);
    assert_eq!(&disk[512..526], b"half installed");
    assert!(disk[526..].iter().all(|byte| *byte == 0));
    // 64 is the most, whatever a GB is.
    let error = bench
        .ask("install.grow", json!({"name": "deb", "disk_gb": 65}))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_INVALID_ARGUMENT", "{error}");
}

// ---- Finish and abandon.

#[test]
fn finishing_makes_the_disk_and_its_variables_a_local_image() {
    let bench = Bench::new("inst-finish");
    let disc = bench.disc();
    let stick = bench.own("stick.img", &[5u8; 2048]);
    bench.start("deb");
    bench.guest_writes("deb", b"a system");
    fs::write(bench.peer("deb").join("efi-vars.fd"), "variables").unwrap();
    bench.done("install.stop", deb());
    bench.done(
        "install.attach",
        json!({"name": "deb", "image": stick, "readonly": true}),
    );
    bench.done("install.resume", json!({"name": "deb", "disc": true}));
    let disk = fs::read(bench.peer("deb").join("disk.img")).unwrap();
    let inode = fs::metadata(bench.peer("deb").join("disk.img"))
        .unwrap()
        .ino();

    // Asked of a machine that runs: the power button first.
    let image = bench.done("install.finish", deb());
    let told = bench.helpers.received("install:deb");
    assert_eq!(told.last().unwrap(), &json!({"cmd": "shutdown"}));
    assert_eq!(image["name"], "deb", "{image}");
    assert_eq!(image["reference"], "local:deb", "{image}");
    assert_eq!(image["bytes"], 4 * GB, "{image}");
    assert_eq!(image["sha256"], sha256(&disk), "{image}");
    assert_eq!(image["created_by"], "user", "{image}");
    assert_eq!(image["cpus"], 2, "{image}");
    assert_eq!(image["memory_mb"], 512, "{image}");
    assert_eq!(
        image["iso"],
        json!({"file": "deb.iso", "sha256": sha256(DISC)})
    );
    assert_eq!(
        bench.done("image.list", json!({}))["images"],
        json!([image])
    );

    let dir = bench.home().join("local-images/deb");
    assert_eq!(entries(&dir), ["disk.img", "efi-vars.fd", "manifest.json"]);
    assert_eq!(fs::read(dir.join("disk.img")).unwrap(), disk);
    assert_eq!(fs::read(dir.join("efi-vars.fd")).unwrap(), b"variables");
    assert_eq!(mode(&bench.home().join("local-images")), 0o700);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("disk.img")), 0o400);
    assert_eq!(mode(&dir.join("efi-vars.fd")), 0o400);
    assert_eq!(mode(&dir.join("manifest.json")), 0o600);
    // Moved, not copied: its holes are still holes.
    assert_eq!(fs::metadata(dir.join("disk.img")).unwrap().ino(), inode);
    assert_gone(&bench, "deb");
    // The user's files are where they were.
    assert_eq!(fs::read(&disc).unwrap(), DISC);
    assert_eq!(fs::read(&stick).unwrap(), [5u8; 2048]);
    // The history has the digest, and no path.
    let row = bench.history("install.finish").pop().unwrap();
    assert_eq!(row["target"], "install:deb", "{row}");
    let summary = row["summary"].as_str().unwrap();
    assert!(summary.contains(&sha256(&disk)), "{summary}");

    // The name can be had again once the image is gone.
    bench.refused(
        "install.start",
        bench.starting("deb"),
        "SYSEMBLE_INVALID_ARGUMENT",
    );
    assert_eq!(
        bench.done("image.rm", deb()),
        json!({"name": "deb", "removed": true})
    );
    assert!(entries(&bench.home().join("local-images")).is_empty());
    bench.start("deb");
}

#[test]
fn a_disk_nobody_wrote_to_and_a_machine_with_an_empty_disk_are_not_finished() {
    let bench = Bench::new("inst-unfinished");
    bench.start("deb");
    bench.refused("install.finish", deb(), "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(bench.status("deb")["state"], "stopped");
    bench.guest_writes("deb", b"a system");
    bench.done("install.attach", json!({"name": "deb", "size_gb": 1}));
    bench.done("install.resume", json!({"name": "deb", "disc": false}));
    // Said before the machine is asked to go.
    let error = bench.refused("install.finish", deb(), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(
        error["message"].as_str().unwrap().contains("空盘"),
        "{error}"
    );
    assert_eq!(bench.status("deb")["state"], "running");
    assert!(bench.images().is_empty());
    bench.done("install.stop", deb());
    bench.done("install.detach", json!({"name": "deb", "disk": "d1"}));
    bench.done("install.finish", deb());
    assert_eq!(bench.images(), ["deb"]);
}

#[test]
fn an_image_of_the_name_that_came_meanwhile_is_not_replaced() {
    let bench = Bench::new("inst-taken");
    let (_, disk) = bench.image("other");
    bench.start("deb");
    bench.guest_writes("deb", b"a system");
    let images = bench.home().join("local-images");
    copy_tree(&images.join("other"), &images.join("deb"));
    bench.refused("install.finish", deb(), "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(bench.status("deb")["state"], "running");
    assert_eq!(fs::read(images.join("deb/disk.img")).unwrap(), disk);
}

#[test]
fn abandoning_removes_all_of_it_and_none_of_the_users_files() {
    let bench = Bench::new("inst-abandon");
    let disc = bench.disc();
    let stick = bench.own("stick.img", &[5u8; 2048]);
    for running in [true, false] {
        bench.start("deb");
        bench.done("install.stop", deb());
        bench.done("install.attach", json!({"name": "deb", "size_gb": 1}));
        bench.done(
            "install.attach",
            json!({"name": "deb", "image": stick, "readonly": false}),
        );
        if running {
            bench.done("install.resume", json!({"name": "deb", "disc": true}));
        }
        assert_eq!(
            bench.done("install.abandon", deb()),
            json!({"name": "deb", "removed": true})
        );
        assert_gone(&bench, "deb");
        assert_eq!(fs::read(&disc).unwrap(), DISC);
        assert_eq!(fs::read(&stick).unwrap(), [5u8; 2048]);
    }
    assert!(bench.images().is_empty());
}

#[test]
fn a_record_that_cannot_be_read_is_said_and_can_be_abandoned_with_its_machine() {
    let bench = Bench::new("inst-damaged");
    bench.start("rpm");
    bench.start("deb");
    let record = bench.home().join("installs/deb/install.json");
    let whole = fs::read_to_string(&record).unwrap();
    let mut newer: Value = serde_json::from_str(&whole).unwrap();
    newer["version"] = json!(9);
    let machine = bench.peer("deb").join("peer.json");
    let kept = fs::read(&machine).unwrap();
    // What is wrong, with which file, and the words for it.
    let unreadable = |file: &Path, word: &str| {
        // The others are listed as ever, and this one is not left out.
        let listed = bench.done("install.list", json!({}));
        assert_eq!(bench.installs(), ["rpm"], "{listed}");
        let one = &listed["unreadable"][0];
        assert_eq!(listed["unreadable"].as_array().unwrap().len(), 1);
        assert_eq!(one["name"], "deb", "{listed}");
        assert!(Path::new(one["file"].as_str().unwrap()).ends_with(file));
        assert!(one["why"].as_str().unwrap().contains(word), "{listed}");
        // Asked for alone it says the same, and what to do.
        let error = bench.refused("install.list", deb(), "SYSEMBLE_INTERNAL");
        assert!(error["next"].as_str().unwrap().contains("放弃"), "{error}");
    };
    assert!(bench.done("install.list", json!({}))["unreadable"].is_null());
    fs::write(&machine, "{").unwrap();
    unreadable(Path::new("installs/deb/peer/peer.json"), "another machine");
    fs::write(&machine, kept).unwrap();
    assert_eq!(bench.installs(), ["deb", "rpm"]);
    fs::write(&record, newer.to_string()).unwrap();
    unreadable(Path::new("installs/deb/install.json"), "version 9");
    // What is no installation is none.
    fs::write(bench.home().join("installs/.DS_Store"), "x").unwrap();
    fs::create_dir(bench.home().join("installs/empty")).unwrap();
    fs::write(&record, "{").unwrap();
    unreadable(Path::new("installs/deb/install.json"), "line 1");
    bench.refused("install.stop", deb(), "SYSEMBLE_INTERNAL");
    // Its machine does not go on without its disk.
    let pid = helper_pid(&bench, "deb");
    bench.done("install.abandon", deb());
    assert!(!pid_alive(pid), "the machine runs on");
    assert_eq!(bench.taking(), INSTALLING);
}

fn helper_pid(bench: &Bench, name: &str) -> i32 {
    let ready = format!("install:{name}");
    bench
        .helpers
        .timeline()
        .iter()
        .rev()
        .find(|line| line["who"] == *ready && line["sent"]["event"] == "ready")
        .unwrap()["sent"]["pid"]
        .as_i64()
        .unwrap() as i32
}

// ---- One thing at a time.

#[test]
fn a_second_action_is_told_to_wait_and_looking_is_not_held_up() {
    let bench = Bench::new("inst-busy");
    bench.start("deb");
    bench
        .helpers
        .rule("install:deb", json!({"cmd": "shutdown", "stay": true}));
    std::thread::scope(|scope| {
        let stopping = scope.spawn(|| bench.done("install.stop", deb()));
        bench.until("the button was pressed", || {
            bench
                .helpers
                .received("install:deb")
                .iter()
                .any(|command| command["cmd"] == "shutdown")
        });
        for (method, params) in [
            ("install.start", bench.starting("deb")),
            ("install.window", json!({"name": "deb", "action": "open"})),
            ("install.stop", json!({"name": "deb", "force": true})),
            ("install.resume", json!({"name": "deb", "disc": true})),
            ("install.attach", json!({"name": "deb", "size_gb": 1})),
            ("install.detach", json!({"name": "deb", "disk": "d1"})),
            ("install.grow", json!({"name": "deb", "disk_gb": 9})),
            ("install.finish", deb()),
            ("install.abandon", deb()),
        ] {
            bench.refused(method, params, "SYSEMBLE_BUSY");
        }
        assert_eq!(bench.status("deb")["state"], "running");
        // Another one is not concerned.
        bench.start("rpm");
        bench.helpers.event("install:deb", json!({"exit": 0}));
        assert_eq!(stopping.join().unwrap()["state"], "stopped");
    });
}

/// Reading a whole disc takes a while, and there is nothing on the disk yet:
/// it is listed all the same, by itself and among the others.
#[test]
fn one_whose_disc_is_still_being_read_is_listed_with_how_far_it_has_come() {
    let bench = Bench::new("inst-reading");
    bench.start("rpm");
    let length = 256 * GB;
    let disc = bench.own("discs/large.iso", b"");
    fs::File::options()
        .write(true)
        .open(&disc)
        .unwrap()
        .set_len(length)
        .unwrap();
    let start = json!({"name": "deb", "iso": disc, "disk_gb": 2, "cpus": 3, "memory_mb": 512});
    let runtime = bench.runtime.runtime();
    std::thread::scope(|scope| {
        let starting =
            scope.spawn(|| as_the_user(runtime, "install.start", start.clone(), Lang::En).unwrap());
        let (mut seen, mut phases) = (Vec::new(), Vec::new());
        while !starting.is_finished() {
            let listed = bench.done("install.list", json!({}));
            let names: Vec<&str> = ["installs", "beginning"]
                .iter()
                .flat_map(|list| listed[list].as_array().into_iter().flatten())
                .map(|one| one["name"].as_str().unwrap())
                .collect();
            assert!(names.contains(&"rpm") && names.len() <= 2, "{listed}");
            let Some(one) = listed["beginning"].get(0) else {
                assert!(seen.is_empty() || names.len() == 2, "{listed}");
                continue;
            };
            assert_eq!(names, ["rpm", "deb"], "{listed}");
            assert_eq!(one["disc"]["path"], json!(disc), "{one}");
            assert_eq!(one["disc"]["file"], "large.iso", "{one}");
            assert_eq!(one["disc"]["bytes"], length, "{one}");
            assert_eq!(one["disk_bytes"], 2 * GB, "{one}");
            assert_eq!(one["cpus"], 3, "{one}");
            assert_eq!(one["memory_mb"], 512, "{one}");
            assert_eq!(one["progress"]["total_bytes"], length, "{one}");
            seen.push(one["progress"]["done_bytes"].as_u64().unwrap());
            phases.push(one["phase"].as_str().unwrap().to_string());
            if seen.len() == 1 {
                // Asked for by its name it is found, too, and nothing else
                // can be done to it.
                bench.refused("install.start", start.clone(), "SYSEMBLE_BUSY");
                if let Ok(named) = bench.ask("install.list", deb()) {
                    let lists = [&named["installs"], &named["beginning"]];
                    let count = |list: &Value| list.as_array().map_or(0, Vec::len);
                    assert_eq!(lists.iter().map(|list| count(list)).sum::<usize>(), 1);
                }
            }
        }
        assert!(
            phases.iter().any(|phase| phase == "reading_disc"),
            "{phases:?}"
        );
        assert!(phases.is_sorted(), "back to reading: {phases:?}");
        assert!(seen.is_sorted(), "{seen:?}");
        assert_eq!(starting.join().unwrap()["state"], "running");
    });
    let listed = bench.done("install.list", json!({}));
    assert_eq!(bench.installs(), ["deb", "rpm"]);
    assert!(listed.get("beginning").is_none(), "{listed}");
}

#[test]
fn finishing_is_shown_with_how_far_it_has_come() {
    let bench = Bench::with("inst-progress", &|config| config.disk_gb = 64 * GB);
    bench.start("deb");
    bench.guest_writes("deb", b"a system");
    bench.done("install.stop", deb());
    let runtime = bench.runtime.runtime();
    std::thread::scope(|scope| {
        let finishing =
            scope.spawn(|| as_the_user(runtime, "install.finish", deb(), Lang::En).unwrap());
        let mut seen = Vec::new();
        while !finishing.is_finished() {
            let listed = bench.done("install.list", json!({}));
            let one = &listed["installs"][0];
            if one["state"] == "finishing" {
                let (done, total) = (
                    &one["progress"]["done_bytes"],
                    &one["progress"]["total_bytes"],
                );
                assert_eq!(*total, 4 * 64 * GB, "{one}");
                seen.push(done.as_u64().unwrap());
            }
        }
        assert!(!seen.is_empty());
        assert!(seen.windows(2).all(|pair| pair[0] <= pair[1]), "{seen:?}");
        finishing.join().unwrap();
    });
    assert_eq!(bench.images(), ["deb"]);
}

// ---- Memory.

#[test]
fn its_memory_is_counted_once_and_given_back_and_it_takes_no_workspaces_place() {
    let bench = Bench::with("inst-budget", &|config| {
        config.limits.max_count = 1;
        config.limits.max_memory_mb = 4096 + 1000;
    });
    bench.up("dev", json!({}));
    let dev = "dev (4096 MiB)";
    // While it is being started.
    bench.script("install:deb", "start-held", "");
    std::thread::scope(|scope| {
        let starting = scope.spawn(|| bench.start("deb"));
        bench.until("it is being started", || bench.taking() != dev);
        assert_eq!(bench.taking(), format!("{dev}, {INSTALLING}"));
        fs::remove_file(bench.home().join("stand-in/helpers/install:deb/start-held")).unwrap();
        starting.join().unwrap();
    });
    let both = format!("{dev}, {INSTALLING}");
    assert_eq!(bench.taking(), both);

    // Not another one, and nothing is left of it.
    let error = bench
        .ask("install.start", bench.starting("rpm"))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_BUDGET_EXCEEDED", "{error}");
    assert!(!bench.home().join("installs/rpm").exists());
    // Stopped it is not counted, by whichever way, and it must fit again.
    for force in [false, true] {
        bench.done("install.stop", json!({"name": "deb", "force": force}));
        assert_eq!(bench.taking(), dev);
        bench.start("rpm");
        let error = bench
            .ask("install.resume", json!({"name": "deb", "disc": true}))
            .unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUDGET_EXCEEDED", "{error}");
        assert_eq!(bench.status("deb")["state"], "stopped");
        bench.done("install.abandon", json!({"name": "rpm"}));
        bench.done("install.resume", json!({"name": "deb", "disc": true}));
        assert_eq!(bench.taking(), both);
    }
    bench.guest_writes("deb", b"a system");
    bench.done("install.finish", deb());
    assert_eq!(bench.taking(), dev);
}

// ---- Its window.

#[test]
fn its_window_opens_closes_and_goes_with_the_machine() {
    let bench = Bench::new("inst-window");
    bench.start("deb");
    let window = |action: Value| {
        let mut params = deb();
        for (key, value) in action.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    let opened = bench.done(
        "install.window",
        window(json!({"action": "open", "fullscreen": true})),
    );
    assert_eq!(opened["open"], true, "{opened}");
    assert_eq!(opened["fullscreen"], true, "{opened}");
    let asked = bench.helpers.window_commands("install:deb").pop().unwrap();
    assert_eq!(asked["cause"], "app", "{asked}");
    assert_eq!(asked["lang"], "en", "{asked}");
    assert!(asked["title"].as_str().unwrap().contains("deb"), "{asked}");
    assert_eq!(bench.status("deb")["window"]["open"], true);
    // Closed by the person in the window itself: a row like any other.
    bench
        .helpers
        .event("install:deb", json!({"kind": "close", "cause": "window"}));
    bench.until("it is closed", || {
        bench.status("deb")["window"]["open"] == false
    });
    bench.done("install.window", window(json!({"action": "open"})));
    let closed = bench.done("install.window", window(json!({"action": "close"})));
    assert_eq!(closed["open"], false, "{closed}");

    // Cut with the window open: it is closed first.
    bench.done("install.window", window(json!({"action": "open"})));
    bench.done("install.stop", json!({"name": "deb", "force": true}));
    let told = bench.helpers.received("install:deb");
    let last = &told[told.len() - 2..];
    assert_eq!(last[0]["action"], "close", "{last:?}");
    assert_eq!(last[1]["cmd"], "stop", "{last:?}");
    assert_eq!(bench.status("deb")["window"]["open"], false);
    bench.refused(
        "install.window",
        window(json!({"action": "open"})),
        "SYSEMBLE_TARGET_EXITED",
    );
    // The next boot has none open, and it can be opened.
    bench.done("install.resume", json!({"name": "deb", "disc": false}));
    assert_eq!(bench.status("deb")["window"]["open"], false);
    bench.done("install.window", window(json!({"action": "open"})));
    bench.done("install.stop", deb());
    assert_eq!(bench.status("deb")["window"]["open"], false);
    let rows = bench.history("install.window");
    assert!(
        rows.iter().all(|row| row["target"] == "install:deb"),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|row| row["session"] == "system"),
        "{rows:?}"
    );
}

#[test]
fn a_host_without_a_desktop_says_so_of_the_window() {
    let bench = Bench::new("inst-headless");
    bench.start("deb");
    bench.helpers.rule(
        "install:deb",
        json!({"cmd": "window", "error": "no screen"}),
    );
    let error = bench
        .ask("install.window", json!({"name": "deb", "action": "open"}))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_HOST_UNSUPPORTED", "{error}");
    assert_eq!(bench.status("deb")["state"], "running");
}

// ---- Interrupted, and started again.

/// Everything is where a stopped installation has it, and it goes on.
fn assert_goes_on(bench: &Bench, disk: &[u8]) {
    assert_eq!(bench.installs(), ["deb"]);
    assert_eq!(bench.status("deb")["state"], "stopped");
    assert!(fs::read(bench.peer("deb").join("disk.img")).unwrap() == disk);
    bench.done("install.resume", json!({"name": "deb", "disc": true}));
    bench.done("install.stop", deb());
}

#[test]
fn a_runtime_that_ends_leaves_every_installation_stopped_and_whole() {
    let bench = Bench::new("inst-restart");
    let stick = bench.own("stick.img", &[5u8; 2048]);
    bench.start("deb");
    bench.guest_writes("deb", b"half installed");
    fs::write(bench.peer("deb").join("efi-vars.fd"), "variables").unwrap();
    bench.done("install.stop", deb());
    bench.done(
        "install.attach",
        json!({"name": "deb", "image": stick, "readonly": false}),
    );
    bench.done("install.attach", json!({"name": "deb", "size_gb": 1}));
    bench.done("install.resume", json!({"name": "deb", "disc": false}));
    bench.image("done");
    let before = bench.status("deb");
    let disk = fs::read(bench.peer("deb").join("disk.img")).unwrap();
    // One disk was made and not written down yet when it ended.
    let bench = bench.restarted(|home| {
        let peer = home.join("installs/deb/peer");
        fs::write(peer.join("blank-d3.img"), [0u8; 512]).unwrap();
    });
    let after = bench.status("deb");
    assert_eq!(after["state"], "stopped", "{after}");
    for field in ["disc", "disks", "boots", "created_at", "cpus", "memory_mb"] {
        assert_eq!(after[field], before[field], "{field}: {after}");
    }
    assert_eq!(bench.images(), ["done"]);
    assert_eq!(bench.taking(), "nothing");
    assert!(!bench.peer("deb").join("blank-d3.img").exists());
    bench.done("install.attach", json!({"name": "deb", "size_gb": 1}));
    assert!(bench.peer("deb").join("blank-d2.img").exists());
    assert_goes_on(&bench, &disk);
    assert_eq!(
        fs::read(bench.peer("deb").join("efi-vars.fd")).unwrap(),
        b"variables"
    );
}

#[test]
fn an_interrupted_finish_leaves_the_installation_or_the_image_and_never_a_half() {
    // What is there after each step, made of what is there before the first
    // and after the last.
    type Step = (&'static str, bool, fn(&fs_steps::Dirs));
    let steps: [Step; 5] = [
        (
            "the variables and the manifest are written",
            false,
            |dirs| {
                dirs.move_image_to(".new-deb");
                fs::remove_file(dirs.images.join(".new-deb/disk.img")).unwrap();
            },
        ),
        ("only some of that is", false, |dirs| {
            fs::remove_dir_all(dirs.images.join("deb")).unwrap();
            fs::create_dir(dirs.images.join(".new-deb")).unwrap();
        }),
        ("the disk is moved", true, |dirs| {
            dirs.move_image_to(".new-deb");
            fs::remove_file(dirs.install.join("peer/disk.img")).unwrap();
        }),
        ("the directory has its name", true, |dirs| {
            fs::remove_file(dirs.install.join("peer/disk.img")).unwrap();
        }),
        ("the installation is half cleared", true, |dirs| {
            fs::remove_dir_all(dirs.install.join("peer")).unwrap();
        }),
    ];
    for (step, made, arrange) in steps {
        let bench = Bench::new("inst-cut");
        bench.start("deb");
        bench.guest_writes("deb", b"a system");
        bench.done("install.stop", deb());
        let disk = fs::read(bench.peer("deb").join("disk.img")).unwrap();
        let dirs = fs_steps::Dirs::of(bench.home());
        copy_tree(&dirs.install, &dirs.kept);
        let image = bench.done("install.finish", deb());
        let bench = bench.restarted(|_| {
            fs::rename(&dirs.kept, &dirs.install).unwrap();
            arrange(&dirs);
        });
        if made {
            assert_eq!(
                bench.done("image.list", json!({}))["images"],
                json!([image])
            );
            assert_eq!(bench.installs(), Vec::<String>::new(), "{step}");
        } else {
            assert_eq!(bench.images(), Vec::<String>::new(), "{step}");
            assert_goes_on(&bench, &disk);
            let again = bench.done("install.finish", deb());
            assert_eq!(again["sha256"], image["sha256"], "{step}");
        }
        assert!(entries(&dirs.root.join("installs")).is_empty(), "{step}");
        assert_eq!(entries(&dirs.images), ["deb"], "{step}");
        let filed = dirs.images.join("deb");
        assert_eq!(
            entries(&filed),
            ["disk.img", "efi-vars.fd", "manifest.json"]
        );
        assert!(fs::read(filed.join("disk.img")).unwrap() == disk, "{step}");
        assert_eq!(mode(&filed.join("disk.img")), 0o400, "{step}");
    }
}

/// The directories an interrupted step is arranged in.
mod fs_steps {
    use std::path::{Path, PathBuf};

    pub struct Dirs {
        pub root: PathBuf,
        pub install: PathBuf,
        pub images: PathBuf,
        /// Where the installation as it was is kept meanwhile.
        pub kept: PathBuf,
    }

    impl Dirs {
        pub fn of(home: &Path) -> Self {
            Self {
                root: home.to_path_buf(),
                install: home.join("installs/deb"),
                images: home.join("local-images"),
                kept: home.join("kept-by-the-test"),
            }
        }

        pub fn move_image_to(&self, name: &str) {
            std::fs::rename(self.images.join("deb"), self.images.join(name)).unwrap();
        }
    }
}

#[test]
fn a_start_and_an_abandon_that_were_interrupted_leave_nothing() {
    for step in ["the record is not written", "the record is gone"] {
        let bench = Bench::new("inst-half");
        bench.start("deb");
        let bench = bench.restarted(|home| {
            let dir = home.join("installs/deb");
            fs::remove_file(dir.join("install.json")).unwrap();
            if step == "the record is gone" {
                fs::remove_file(dir.join("peer/disk.img")).unwrap();
            }
        });
        assert_gone(&bench, "deb");
        bench.start("deb");
    }
    // Abandoned: the record is what goes first.
    let bench = Bench::new("inst-first");
    bench.start("deb");
    let peer = bench.peer("deb");
    bench.done("install.stop", deb());
    // Something that cannot be removed stops the rest.
    let stuck = Stuck::in_place_of(&peer.join("logs"));
    let removed = bench.ask("install.abandon", deb());
    drop(stuck);
    if removed.is_err() {
        assert!(!bench.home().join("installs/deb/install.json").exists());
        let bench = bench.restarted(|_| {});
        assert_gone(&bench, "deb");
    }
}

/// A directory nothing can be removed from for as long as this lives. As
/// root it is no obstacle.
struct Stuck(PathBuf);

impl Stuck {
    fn in_place_of(path: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("a"), "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o500)).unwrap();
        Self(path.to_path_buf())
    }
}

impl Drop for Stuck {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

// ---- A helper that outlived its runtime.

const KILLED_AT: &str = "SYSEMBLE_INSTALL_KILLED_AT";
const KILLED_SAYS: &str = "SYSEMBLE_INSTALL_KILLED_SAYS";

/// Whether process `pid` is there and is a helper in the directory `dir`.
/// One that has ended and that nobody has asked for has no command line.
fn helper_runs(pid: i32, dir: &Path) -> bool {
    sysemble_env::command_line(pid).is_some_and(|line| line.contains(&*dir.to_string_lossy()))
}

/// Two machines on one disk would ruin it. The runtime is killed for real,
/// in a process of its own, with a helper that takes no notice.
#[test]
fn a_helper_that_outlived_a_killed_runtime_is_ended_before_its_disk_is_used() {
    for moment in [
        "it runs",
        "it is being started",
        "it is being started again",
    ] {
        let own = TempHome::new("killed");
        let marker = own.path().join("says.json");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "the_runtime_that_is_killed", "--nocapture"])
            .env(KILLED_AT, moment)
            .env(KILLED_SAYS, &marker)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let there = wait_until(LONG, || marker.is_file());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(there, "{moment}: the other runtime did not get that far");
        let says: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
        let path = |field: &str| PathBuf::from(says[field].as_str().unwrap());
        let pid = says["pid"].as_i64().unwrap() as i32;
        let (home, outside) = (path("home"), TempHome::adopt(path("outside")));
        let dir = home.join("installs/deb/peer");
        assert!(helper_runs(pid, &dir), "{moment}: it did not outlive it");

        let bench = Bench::on(Fixture::adopt(home), outside, &|_| {}, true);
        assert!(!helper_runs(pid, &dir), "{moment}: it runs on");
        let status = bench.status("deb");
        assert_eq!(status["state"], "stopped", "{moment}: {status}");
        for file in ["outlives", "start-held"] {
            let _ = fs::remove_file(bench.home().join("stand-in/helpers/install:deb").join(file));
        }
        bench.done("install.resume", json!({"name": "deb", "disc": true}));
    }
}

/// The other half of the test above, in a process of its own.
#[test]
fn the_runtime_that_is_killed() {
    let (Ok(moment), Some(marker)) = (
        std::env::var(KILLED_AT),
        std::env::var_os(KILLED_SAYS).map(PathBuf::from),
    ) else {
        return;
    };
    let bench = Bench::new("inst-killed");
    bench.script("install:deb", "outlives", "");
    let state = bench.peer("deb").join("state.json");
    let written = || -> Value {
        serde_json::from_slice(&fs::read(&state).unwrap_or_default()).unwrap_or_default()
    };
    let starting = moment != "it runs";
    if moment != "it is being started" {
        bench.start("deb");
    }
    let before = written()["pid"].clone();
    if moment == "it is being started again" {
        bench.done("install.stop", json!({"name": "deb", "force": true}));
    }
    let runtime = bench.runtime.runtime();
    std::thread::scope(|scope| {
        if starting {
            bench.script("install:deb", "start-held", "");
            let (method, params) = if moment == "it is being started" {
                ("install.start", bench.starting("deb"))
            } else {
                ("install.resume", json!({"name": "deb", "disc": true}))
            };
            scope.spawn(move || as_the_user(runtime, method, params, Lang::En));
            bench.until("the helper is there", || {
                written()["state"] == "starting" && written()["pid"] != before
            });
        }
        let says = json!({
            "home": bench.home(), "outside": bench.outside.path(), "pid": written()["pid"],
        });
        let part = marker.with_extension("part");
        fs::write(&part, says.to_string()).unwrap();
        fs::rename(&part, &marker).unwrap();
        loop {
            std::thread::sleep(LONG);
        }
    });
}

#[test]
fn a_process_that_merely_has_the_number_of_a_helper_is_left_alone() {
    let bench = Bench::new("inst-number");
    for name in ["deb", "rpm"] {
        bench.start(name);
    }
    // One that has nothing to do with it, and one of another installation.
    let other = bench.home().join("installs/deb-two/peer/serial.log");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, "").unwrap();
    let mut innocents = [Path::new("/dev/null"), &other].map(|file| {
        std::process::Command::new("tail")
            .arg("-f")
            .arg(file)
            .spawn()
            .unwrap()
    });
    let numbers = innocents.each_ref().map(std::process::Child::id);
    let bench = bench.restarted(|home| {
        for (name, pid) in ["deb", "rpm"].into_iter().zip(numbers) {
            for file in ["install.json", "peer/state.json"] {
                let path = home.join("installs").join(name).join(file);
                let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                record["pid"] = json!(pid);
                fs::write(&path, record.to_string()).unwrap();
            }
        }
    });
    assert_eq!(bench.installs(), ["deb", "rpm"]);
    let ended: Vec<bool> = innocents
        .iter_mut()
        .map(|process| {
            let ended = process.try_wait().unwrap().is_some();
            let _ = process.kill();
            let _ = process.wait();
            ended
        })
        .collect();
    assert_eq!(ended, [false, false]);
}
