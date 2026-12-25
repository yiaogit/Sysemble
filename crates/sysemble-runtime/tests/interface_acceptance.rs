mod support;

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};

static IMAGE_ENV_LOCK: Mutex<()> = Mutex::new(());
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::supervisor::{AddressProbe, BudgetLimits, Supervisor, SupervisorConfig};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "sysemble-r3-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn write_image(directory: &std::path::Path, reference: &str) {
    fs::create_dir_all(directory).unwrap();
    for file in ["vmlinuz", "initrd.img", "disk.img"] {
        fs::write(directory.join(file), b"x").unwrap();
    }
    let (name, version) = reference.split_once(':').unwrap();
    // One for the host the tests run on: another is passed over.
    let arch = std::env::consts::ARCH;
    fs::write(
        directory.join("sysemble-vm.json"),
        format!(
            r#"{{"schema":1,"name":"{name}","version":"{version}","ref":"{reference}","arch":"{arch}","disk":{{"path":"disk.img","sha256":"abc","size_bytes":1}},"dev":{{"modes":["env"],"ssh":{{"port":22,"user":"dev"}}}}}}"#
        ),
    )
    .unwrap();
}

fn make_supervisor(tag: &str) -> (std::path::PathBuf, Arc<Supervisor>) {
    let home = temp_dir(tag);
    let mut config = SupervisorConfig::new(&home);
    config.image_root = home.join("no-explicit-image");
    config.app_resources = Some(home.join("no-resources"));
    config.repo_image_build = Some(home.join("no-build"));
    config.guest_tool = Some(home.join("guest-tool"));
    fs::write(home.join("guest-tool"), b"tool").unwrap();
    let supervisor = Supervisor::new(config).unwrap();
    (home, supervisor)
}

#[test]
fn settings_exposes_helper_image_and_budget() {
    let home = temp_dir("settings");
    let mut config = SupervisorConfig::new(&home);
    config.helper_program = home.join("helper");
    config.limits = BudgetLimits {
        max_count: 7,
        max_memory_mb: 12345,
    };
    let supervisor = Supervisor::new(config).unwrap();
    let settings = supervisor.settings();
    assert_eq!(settings.helper_program, home.join("helper"));
    assert_eq!(settings.default_image_ref, "sysemble-vm:0.5.0");
    assert_eq!(settings.max_workspaces, 7);
    assert_eq!(settings.max_memory_mb, 12345);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn resolve_image_uses_each_level_and_lists_searched_paths() {
    let _image_env = IMAGE_ENV_LOCK.lock().unwrap();
    let previous_home = std::env::var_os("SYSEMBLE_HOME");
    std::env::remove_var("SYSEMBLE_HOME");
    // Level 1: explicit config root / <version>.
    let (home, _) = make_supervisor("image-explicit");
    let root = home.join("explicit");
    write_image(&root.join("0.5.0"), "sysemble-vm:0.5.0");
    let mut config = SupervisorConfig::new(&home);
    config.image_root = root.clone();
    let supervisor = Supervisor::new(config).unwrap();
    assert_eq!(
        supervisor.resolve_image(None).unwrap().dir,
        root.join("0.5.0")
    );

    // Level 2: $SYSEMBLE_HOME/images/<name>-<version>/ (config.home is used
    // when the env var is absent).
    let (home2, _) = make_supervisor("image-home");
    write_image(&home2.join("images/sysemble-vm-0.5.0"), "sysemble-vm:0.5.0");
    let mut config = SupervisorConfig::new(&home2);
    config.image_root = home2.join("missing");
    config.app_resources = Some(home2.join("missing-resources"));
    config.repo_image_build = Some(home2.join("missing-build"));
    let supervisor = Supervisor::new(config).unwrap();
    assert_eq!(
        supervisor.resolve_image(None).unwrap().dir,
        home2.join("images/sysemble-vm-0.5.0")
    );

    // Level 3: app resources.
    let (home3, _) = make_supervisor("image-resources");
    write_image(
        &home3.join("resources/images/sysemble-vm-0.5.0"),
        "sysemble-vm:0.5.0",
    );
    let mut config = SupervisorConfig::new(&home3);
    config.image_root = home3.join("missing");
    config.app_resources = Some(home3.join("resources"));
    config.repo_image_build = Some(home3.join("missing-build"));
    let supervisor = Supervisor::new(config).unwrap();
    assert_eq!(
        supervisor.resolve_image(None).unwrap().dir,
        home3.join("resources/images/sysemble-vm-0.5.0")
    );

    // Level 4: repo build, but only with a matching manifest ref.
    let (home4, _) = make_supervisor("image-build");
    let build = home4.join("build");
    write_image(&build, "sysemble-vm:0.5.0");
    let mut config = SupervisorConfig::new(&home4);
    config.image_root = home4.join("missing");
    config.app_resources = Some(home4.join("missing-resources"));
    config.repo_image_build = Some(build.clone());
    let supervisor = Supervisor::new(config).unwrap();
    assert_eq!(supervisor.resolve_image(None).unwrap().dir, build);

    // All missing: the error names every searched path.
    let (home5, _) = make_supervisor("image-missing");
    let mut config = SupervisorConfig::new(&home5);
    config.image_root = home5.join("missing-root");
    config.app_resources = Some(home5.join("missing-resources"));
    config.repo_image_build = Some(home5.join("missing-build"));
    let supervisor = Supervisor::new(config).unwrap();
    let error = supervisor.resolve_image(None).unwrap_err();
    assert_eq!(error.code, sysemble_api::ErrorCode::SysembleHostUnsupported);
    assert!(error.message.contains("missing-root"), "{error}");
    assert!(error.message.contains("sysemble-vm-0.5.0"), "{error}");
    assert!(error.message.contains("missing-build"), "{error}");
    let _ = fs::remove_dir_all(home);
    let _ = fs::remove_dir_all(home2);
    let _ = fs::remove_dir_all(home3);
    let _ = fs::remove_dir_all(home4);
    let _ = fs::remove_dir_all(home5);
    match previous_home {
        Some(value) => std::env::set_var("SYSEMBLE_HOME", value),
        None => std::env::remove_var("SYSEMBLE_HOME"),
    }
}

#[test]
fn resolve_image_uses_the_explicit_environment_dir() {
    let _image_env = IMAGE_ENV_LOCK.lock().unwrap();
    let (home, _) = make_supervisor("image-env-dir");
    let image = home.join("explicit-env-image");
    write_image(&image, "sysemble-vm:0.5.0");
    let previous = std::env::var_os("SYSEMBLE_VM_IMAGE_DIR");
    std::env::set_var("SYSEMBLE_VM_IMAGE_DIR", &image);
    let mut config = SupervisorConfig::new(&home);
    config.image_root = home.join("missing");
    config.app_resources = Some(home.join("missing-resources"));
    config.repo_image_build = Some(home.join("missing-build"));
    let supervisor = Supervisor::new(config).unwrap();
    let resolved = supervisor.resolve_image(None).unwrap();
    match previous {
        Some(value) => std::env::set_var("SYSEMBLE_VM_IMAGE_DIR", value),
        None => std::env::remove_var("SYSEMBLE_VM_IMAGE_DIR"),
    }
    assert_eq!(resolved.dir, image);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn resolve_image_uses_sysemble_home_images() {
    let _image_env = IMAGE_ENV_LOCK.lock().unwrap();
    let (home, _) = make_supervisor("image-sysemble-home");
    write_image(&home.join("images/sysemble-vm-0.5.0"), "sysemble-vm:0.5.0");
    let config_home = home.join("config-home");
    let previous = std::env::var_os("SYSEMBLE_HOME");
    std::env::set_var("SYSEMBLE_HOME", &home);
    let mut config = SupervisorConfig::new(&config_home);
    config.image_root = home.join("missing");
    config.app_resources = Some(home.join("missing-resources"));
    config.repo_image_build = Some(home.join("missing-build"));
    let supervisor = Supervisor::new(config).unwrap();
    let resolved = supervisor.resolve_image(None).unwrap();
    match previous {
        Some(value) => std::env::set_var("SYSEMBLE_HOME", value),
        None => std::env::remove_var("SYSEMBLE_HOME"),
    }
    assert_eq!(resolved.dir, home.join("images/sysemble-vm-0.5.0"));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn guest_tool_install_script_uses_an_exec_tmpfs_and_verifies() {
    let script = sysemble_runtime::exec::ssh::guest_tool_install_script(
        "sysemble-guest",
        "/run/sysemble-tools/sysemble-guest",
    );
    assert!(
        script.contains("mountpoint -q /run/sysemble-tools"),
        "{script}"
    );
    assert!(script.contains("mount -t tmpfs"), "{script}");
    assert!(script.contains("size=16m"), "{script}");
    assert!(script.contains("mode=0755"), "{script}");
    assert!(script.contains("--version"), "{script}");
    assert!(script.contains("/run/sysemble-exec"), "{script}");
    assert!(script.contains("1733"), "{script}");
    // Replaced, never written onto: the tool may be running.
    assert!(
        script.contains(
            "mv -f '/run/sysemble-tools/sysemble-guest.new' '/run/sysemble-tools/sysemble-guest'"
        ),
        "{script}"
    );
    assert!(
        !script.contains(
            "cp /run/sysemble/tools/sysemble-guest '/run/sysemble-tools/sysemble-guest';"
        ),
        "{script}"
    );
    let verify =
        sysemble_runtime::exec::ssh::guest_tool_verify_script("/run/sysemble-tools/sysemble-guest");
    assert!(verify.contains("--version"), "{verify}");
    assert!(!verify.contains(" cp "), "{verify}");
    assert!(!verify.contains(" mv "), "{verify}");
}

/// What the fragment leaves in place, on any Unix: the new bytes, mode 0755
/// (the login user runs the tool as git's credential helper, design 0016
/// §5), and nothing beside it.
#[test]
fn the_tool_the_fragment_puts_in_place_is_0755() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    let dir = std::env::temp_dir().join(format!("sysemble-tool-mode-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("bin")).unwrap();
    // `sudo` here just runs what it is given.
    let sudo = dir.join("bin/sudo");
    fs::write(&sudo, "#!/bin/sh\nexec \"$@\"\n").unwrap();
    fs::set_permissions(&sudo, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", dir.join("bin").display());
    let tool = dir.join("tool");
    fs::write(&tool, b"old").unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    let source = dir.join("fresh");
    fs::write(&source, b"new").unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();
    let fragment = sysemble_runtime::exec::ssh::replace_tool_fragment(
        source.to_str().unwrap(),
        tool.to_str().unwrap(),
    );
    let replaced = Command::new("sh")
        .arg("-c")
        .arg(&fragment)
        .env("PATH", &path)
        .output()
        .unwrap();
    assert!(replaced.status.success(), "{replaced:?}");
    assert_eq!(fs::read(&tool).unwrap(), b"new");
    assert_eq!(
        fs::metadata(&tool).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert!(!dir.join("tool.new").exists());
    let _ = fs::remove_dir_all(&dir);
}

/// The fragment that puts the tool in place, run for real against a tool
/// that is being executed at that moment. (Linux: that is where the tool
/// runs, and where writing onto a running program is refused.)
#[cfg(target_os = "linux")]
#[test]
fn a_tool_that_is_running_can_still_be_replaced() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("sysemble-tool-replace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("bin")).unwrap();
    // `sudo` here just runs what it is given.
    let sudo = dir.join("bin/sudo");
    fs::write(&sudo, "#!/bin/sh\nexec \"$@\"\n").unwrap();
    fs::set_permissions(&sudo, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", dir.join("bin").display());

    // The "tool" in place is a copy of a program that stays running under
    // its new name. Not every program does: where the basic commands are one
    // program that looks at the name it was called by, a copy of `sleep`
    // called `tool` ends at once (seen on a hosted runner). So candidates
    // are tried until one is still running after a moment.
    let tool = dir.join("tool");
    // (The shell waits for a line on its input, which stays open for as
    // long as this test holds the other end.)
    let candidates: [(&str, &[&str]); 2] =
        [("/bin/sleep", &["30"]), ("/bin/sh", &["-c", "read x"])];
    let mut running = None;
    for (program, arguments) in candidates {
        let _ = fs::remove_file(&tool);
        if fs::copy(program, &tool).is_err() {
            continue;
        }
        let Ok(mut child) = Command::new(&tool)
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        std::thread::sleep(std::time::Duration::from_millis(300));
        if child.try_wait().unwrap().is_none() {
            running = Some(child);
            break;
        }
    }
    let mut running = running.expect("no program here keeps running under another name");
    // Writing onto a running program is refused by the kernel. That refusal
    // is why the fragment exists; where a kernel does not refuse, nothing
    // below depends on it. (Asked without changing a byte of the file.)
    let refused = matches!(
        fs::OpenOptions::new().write(true).open(&tool),
        Err(error) if error.raw_os_error() == Some(libc::ETXTBSY)
    );
    if !refused {
        eprintln!("note: this kernel lets a running program be opened for writing");
    }
    // Replacing it always works.
    use std::os::unix::fs::MetadataExt;
    let file_before = fs::metadata(&tool).unwrap().ino();
    let source = dir.join("fresh");
    fs::copy("/bin/true", &source).unwrap();
    let fragment = sysemble_runtime::exec::ssh::replace_tool_fragment(
        source.to_str().unwrap(),
        tool.to_str().unwrap(),
    );
    let replaced = Command::new("sh")
        .arg("-c")
        .arg(&fragment)
        .env("PATH", &path)
        .output()
        .unwrap();
    assert!(replaced.status.success(), "{replaced:?}");
    assert_eq!(fs::read(&tool).unwrap(), fs::read("/bin/true").unwrap());
    // 0755: the login user runs it as git's credential helper (design 0016
    // §5); it is not setuid, so this grants nothing the login user lacks.
    assert_eq!(
        fs::metadata(&tool).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert!(!dir.join("tool.new").exists());
    // It is another file under the same name, not the old file with new
    // bytes in it. This tells replacing from writing onto the file on any
    // kernel, also one that would have allowed the writing.
    assert_ne!(fs::metadata(&tool).unwrap().ino(), file_before);
    // And the one that was running is still running.
    assert!(running.try_wait().unwrap().is_none());

    // A replacement that cannot be finished fails, leaves the tool as it
    // was, and leaves nothing beside it. (Here the last step is refused.)
    fs::write(
        &sudo,
        "#!/bin/sh\ncase \"$1\" in mv) exit 1;; esac\nexec \"$@\"\n",
    )
    .unwrap();
    fs::copy("/bin/sleep", &source).unwrap();
    let refused = Command::new("sh")
        .arg("-c")
        .arg(format!("set -e; {fragment}; echo went-on"))
        .env("PATH", &path)
        .output()
        .unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    assert!(refused.stdout.is_empty(), "the script went on: {refused:?}");
    assert_eq!(fs::read(&tool).unwrap(), fs::read("/bin/true").unwrap());
    assert!(!dir.join("tool.new").exists());
    running.kill().unwrap();
    running.wait().unwrap();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn guest_tool_path_finds_configured_binary() {
    let (home, supervisor) = make_supervisor("tool");
    let _home = TempHome::adopt(home.clone());
    assert_eq!(
        supervisor.guest_tool_path().unwrap(),
        home.join("guest-tool")
    );
}

#[test]
fn workspace_busy_reflects_an_active_operation() {
    let fixture = Fixture::new("busy");
    fixture.set_mode("slow");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let supervisor = runtime.runtime().supervisor().unwrap();
    assert!(!supervisor.workspace_busy("dev"));
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    assert!(wait_until(Duration::from_secs(10), || supervisor.workspace_busy("dev")));
    assert_eq!(client.wait_job(&job, 20)["result"]["state"], "succeeded");
    assert!(!supervisor.workspace_busy("dev"));
}

#[test]
fn ssh_connect_is_retried_while_the_guest_boots() {
    let fixture = Fixture::new("retry");
    fixture.set_mode("slow");
    let scripted = Arc::new(ScriptedExecutor::new());
    scripted
        .connect_failures_remaining
        .store(3, Ordering::SeqCst);
    let mut config = fixture.config();
    config.executor = scripted;
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    assert_eq!(client.wait_job(&job, 30)["result"]["state"], "succeeded");
}

#[test]
fn remove_stale_leases_keeps_existing_workspaces_and_does_not_resurrect() {
    let fixture = Fixture::new("leases");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let supervisor = runtime.runtime().supervisor().unwrap();
    let first = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(first["result"]["state"], "succeeded", "{first}");
    let second_repo = fixture.home.path().join("repo-stale");
    fs::create_dir_all(&second_repo).unwrap();
    let second = client.up("stale", &second_repo, json!({}));
    assert_eq!(second["result"]["state"], "succeeded", "{second}");
    let dev_address = client.call("env.status", json!({"env":"dev"}))["result"]["address"]
        .as_str()
        .unwrap()
        .to_string();
    let stale_address = client.call("env.status", json!({"env":"stale"}))["result"]["address"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(dev_address, stale_address);
    fs::remove_dir_all(fixture.home.path().join("workspaces/stale")).unwrap();
    let removed = supervisor.remove_stale_leases(&["dev", "stale"]);
    assert_eq!(removed, 1);
    let leases = fs::read_to_string(fixture.home.path().join("net/leases.json")).unwrap();
    assert!(
        leases.contains("dev"),
        "existing workspace lease was removed: {leases}"
    );
    assert!(!leases.contains("stale"), "stale lease stayed: {leases}");
    // A different name may take the freed address; the stale name must not
    // get its old mapping back.
    let fresh_repo = fixture.home.path().join("repo-fresh");
    fs::create_dir_all(&fresh_repo).unwrap();
    assert_eq!(
        client.up("fresh", &fresh_repo, json!({}))["result"]["state"],
        "succeeded"
    );
    let fresh_address = client.call("env.status", json!({"env":"fresh"}))["result"]["address"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(
        fresh_address, stale_address,
        "K16 must not immediately reuse the address released by rm"
    );
    let leases = fs::read_to_string(fixture.home.path().join("net/leases.json")).unwrap();
    assert!(
        !leases.contains("stale"),
        "stale lease was written back: {leases}"
    );
}

#[test]
fn shutdown_calls_wait_for_helpers_to_stop() {
    let fixture = Fixture::new("shutdown");
    fixture.set_mode("ignore-control");
    let mut config = fixture.config();
    config.helper_shutdown_timeout = 1;
    let runtime = Arc::new(fixture.start_with(config, true, false, None));
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    // Make the helper ignore the stop command so shutdown has to force it.
    let state: Value = serde_json::from_slice(
        &fs::read(fixture.home.path().join("workspaces/dev/state.json")).unwrap(),
    )
    .unwrap();
    let pid = state["pid"].as_i64().unwrap() as i32;
    let barrier = Arc::new(Barrier::new(3));
    let finished = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let runtime = Arc::clone(&runtime);
        let barrier = Arc::clone(&barrier);
        let finished = Arc::clone(&finished);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            let started = Instant::now();
            runtime.shutdown();
            let elapsed = started.elapsed();
            assert!(
                !support_pid_alive(pid),
                "shutdown returned before helper {pid} stopped ({} ms)",
                elapsed.as_millis()
            );
            finished.fetch_add(1, Ordering::SeqCst);
        }));
    }
    barrier.wait();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(finished.load(Ordering::SeqCst), 2);
    let _ = fs::remove_dir_all(fixture.home.path());
}

fn support_pid_alive(pid: i32) -> bool {
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

struct SlowProbe;
impl AddressProbe for SlowProbe {
    fn is_claimed(&self, _address: std::net::Ipv4Addr) -> bool {
        std::thread::sleep(std::time::Duration::from_millis(300));
        false
    }
}

#[test]
fn env_up_writes_creating_record_before_starting() {
    let fixture = Fixture::new("creating");
    fixture.set_mode("slow");
    let mut config = fixture.config();
    config.probe = Arc::new(SlowProbe);
    let runtime = fixture.start_with(config, true, false, None);
    let socket = runtime.socket_path().to_path_buf();
    let repo = fixture.repo.clone();
    let worker = std::thread::spawn(move || {
        let client = Client::new(&socket);
        client.call(
            "env.up",
            json!({"name":"dev","repo":repo.display().to_string()}),
        )
    });
    let path = fixture.home.path().join("workspaces/dev/workspace.json");
    assert!(wait_until(Duration::from_secs(10), || {
        let Ok(bytes) = fs::read(&path) else {
            return false;
        };
        let record: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        record["state"] == "creating"
    }));
    let up = worker.join().unwrap();
    let job = up["result"]["job"].as_str().unwrap().to_string();
    let client = Client::new(runtime.socket_path());
    assert_eq!(client.wait_job(&job, 20)["result"]["state"], "succeeded");
}

#[test]
fn runner_support_exposes_paths_address_and_checkpoint_disk() {
    let (home, supervisor) = make_supervisor("runner-support");
    let paths = supervisor.runner_paths("r1");
    paths.ensure().unwrap();
    assert!(paths.control.is_dir());
    assert!(supervisor
        .allocate_guest_address("runner-r1")
        .unwrap()
        .starts_with("192.168.64."));
    supervisor.release_guest_address("runner-r1").unwrap();
    let fixture = Fixture::new("runner-ck");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded");
    let created = client.call("env.checkpoint", json!({"env":"dev"}));
    let id = created["result"]["checkpoint"].as_str().unwrap();
    let supervisor = runtime.runtime().supervisor().unwrap();
    let disk = supervisor
        .checkpoint_disk_path("dev", id)
        .expect("checkpoint disk");
    assert!(disk.is_file(), "{}", disk.display());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn default_image_does_not_fall_back_to_an_old_0_4_0_directory() {
    let _image_env = IMAGE_ENV_LOCK.lock().unwrap();
    let home = temp_dir("image-old-only");
    write_image(&home.join("images/sysemble-vm-0.4.0"), "sysemble-vm:0.4.0");
    let mut config = SupervisorConfig::new(&home);
    config.image_root = home.join("missing");
    config.app_resources = Some(home.join("missing-resources"));
    config.repo_image_build = Some(home.join("missing-build"));
    let supervisor = Supervisor::new(config).unwrap();
    let error = supervisor.resolve_image(None).unwrap_err();
    assert_eq!(error.code, sysemble_api::ErrorCode::SysembleHostUnsupported);
    assert!(error.message.contains("sysemble-vm-0.5.0"), "{error}");
    assert!(error.message.contains("searched"), "{error}");
    let _ = fs::remove_dir_all(home);
}

#[test]
fn explicit_image_root_prefers_name_version_directory() {
    let _image_env = IMAGE_ENV_LOCK.lock().unwrap();
    let home = temp_dir("image-name-version");
    let root = home.join("root");
    write_image(&root.join("sysemble-vm-0.5.0"), "sysemble-vm:0.5.0");
    // The version-only directory must lose to the K15 name-version form.
    write_image(&root.join("0.5.0"), "sysemble-vm:0.5.0");
    let mut config = SupervisorConfig::new(&home);
    config.image_root = root.clone();
    config.app_resources = Some(home.join("missing-resources"));
    config.repo_image_build = Some(home.join("missing-build"));
    let supervisor = Supervisor::new(config).unwrap();
    assert_eq!(
        supervisor.resolve_image(None).unwrap().dir,
        root.join("sysemble-vm-0.5.0")
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn image_install_temp_dir_reports_retryable_busy() {
    let _image_env = IMAGE_ENV_LOCK.lock().unwrap();
    let home = temp_dir("image-installing");
    let install = home.join("images/.tmp-sysemble-vm-0.5.0-1234");
    fs::create_dir_all(&install).unwrap();
    let mut config = SupervisorConfig::new(&home);
    config.image_root = home.join("missing");
    config.app_resources = Some(home.join("missing-resources"));
    config.repo_image_build = Some(home.join("missing-build"));
    let supervisor = Supervisor::new(config).unwrap();
    let error = supervisor.resolve_image(None).unwrap_err();
    assert_eq!(error.code, sysemble_api::ErrorCode::SysembleBusy, "{error}");
    assert!(error.message.contains("正在安装"), "{error}");
    assert!(
        error.next.as_deref().unwrap_or("").contains("retry"),
        "{error}"
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn image_digest_change_blocks_up_until_reset() {
    let _image_env = IMAGE_ENV_LOCK.lock().unwrap();
    let fixture = Fixture::new("image-guard");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let down = client.call("env.down", json!({"env":"dev"}));
    assert_eq!(down["result"]["state"], "stopped", "{down}");
    let image = fixture.image_root.join("0.5.0");
    let manifest_path = image.join("sysemble-vm.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["disk"]["sha256"] = json!("def");
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let rejected = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    assert_eq!(
        rejected["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
        "{rejected}"
    );
    let message = rejected["error"]["message"].as_str().unwrap();
    assert!(message.contains("abc"), "{message}");
    assert!(message.contains("def"), "{message}");
    assert!(message.contains("sysemble env reset dev"), "{message}");
    assert!(message.contains("sysemble env rm dev"), "{message}");
    let record: Value = serde_json::from_slice(
        &fs::read(fixture.home.path().join("workspaces/dev/workspace.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(record["state"], "stopped", "{record}");
    assert!(record["helper"].is_null(), "{record}");
    let reset = client.call("env.reset", json!({"env":"dev"}));
    assert!(reset.get("error").is_none(), "{reset}");
    let record: Value = serde_json::from_slice(
        &fs::read(fixture.home.path().join("workspaces/dev/workspace.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(record["image"]["disk_sha256"], "def", "{record}");
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
}
