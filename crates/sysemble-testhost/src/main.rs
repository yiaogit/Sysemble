//! `sysemble-testhost`: run the Sysemble runtime headless.
//!
//! ```text
//! sysemble-testhost --home <dir> [--not-ready] [--trust-client-actor]
//!     [--install-without-window]
//! ```
//!
//! Prints `ready <socket path>` once the socket is accepting connections.
//! `--not-ready` leaves the protocol's readiness gate closed and prints
//! `listening <socket path>` instead: `hello` reports `ready: false` and every
//! other method returns `SYSEMBLE_NOT_READY`.
//!
//! `--trust-client-actor` makes the runtime believe the `client.actor` field
//! on socket requests. It exists only so tests can exercise the `user`
//! behaviour; production hosts never set it (revised K3). Methods that only
//! the user may call are refused from the socket even then (M4 contract Q3):
//! with this flag the test host also opens `user-door.sock` next to the
//! socket, which hands each request to the runtime's in-process entry as the
//! user, the way the app does. The door also answers `testhost.window`
//! (parameters `env` and, for a peer target, `target`), which is no method of
//! the interface: it reads the runtime's window ledger as it is, asking no
//! helper — `{"snapshot": .. or null, "gate": "closed|pending|open",
//! "inputs": n}`.
//!
//! `--install-without-window` lets a system be installed from a disc (design
//! 0031) on a host whose machines have no window, for a disc that asks
//! nothing. No other program has this way.
//!
//! This binary links no GUI framework (no AppKit, WebKit or Tauri); it is the
//! K12 "protocol and kernel" test host.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sysemble_runtime::exec::local::LocalExecutor;
use sysemble_runtime::supervisor::{
    AwakeState, BudgetLimits, NoAddressProbe, PlatformSleepGuard, StaticKeyProvider,
    SupervisorConfig,
};
use sysemble_runtime::{start_runtime, RuntimeConfig};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn request_stop(_signal: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    // SAFETY: the handler only performs an atomic store, which is
    // async-signal-safe. `signal` is the portable Unix entry point.
    unsafe {
        libc::signal(
            libc::SIGTERM,
            request_stop as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGINT,
            request_stop as *const () as libc::sighandler_t,
        );
    }
}

struct Arguments {
    home: PathBuf,
    not_ready: bool,
    trust_client_actor: bool,
    install_without_window: bool,
}

fn usage() -> &'static str {
    "usage: sysemble-testhost --home <dir> [--not-ready] [--trust-client-actor] \
     [--install-without-window]"
}

fn parse_arguments() -> Result<Arguments, String> {
    let mut home: Option<PathBuf> = None;
    let mut not_ready = false;
    let mut trust_client_actor = false;
    let mut install_without_window = false;
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--home" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--home needs a directory".to_string())?;
                home = Some(PathBuf::from(value));
            }
            "--not-ready" => not_ready = true,
            "--trust-client-actor" => trust_client_actor = true,
            "--install-without-window" => install_without_window = true,
            "--help" | "-h" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other if other.starts_with("--home=") => {
                home = Some(PathBuf::from(&other["--home=".len()..]));
            }
            other => return Err(format!("unknown argument `{other}`; {}", usage())),
        }
    }
    let home = home.ok_or_else(|| format!("--home is required; {}", usage()))?;
    Ok(Arguments {
        home,
        not_ready,
        trust_client_actor,
        install_without_window,
    })
}

fn main() -> ExitCode {
    let arguments = match parse_arguments() {
        Ok(arguments) => arguments,
        Err(message) => {
            eprintln!("sysemble-testhost: {message}");
            return ExitCode::from(2);
        }
    };

    install_signal_handlers();

    let home = arguments.home.clone();
    let mut supervisor = SupervisorConfig::new(&home);
    // Credential values in memory, gone with the process (design 0016 §2):
    // the test host never touches the system keychain.
    supervisor.vault = Arc::new(sysemble_runtime::credential::store::MemoryVault::default());
    if arguments.install_without_window {
        supervisor.install_window = true;
    }
    if let Ok(helper) = std::env::var("SYSEMBLE_TEST_HELPER") {
        supervisor.helper_program = PathBuf::from(helper);
    }
    if let Ok(root) = std::env::var("SYSEMBLE_TEST_IMAGE_ROOT") {
        supervisor.image_root = PathBuf::from(root);
    }
    if let Ok(image) = std::env::var("SYSEMBLE_TEST_DEFAULT_IMAGE") {
        supervisor.default_image_ref = image;
    }
    // The baselines the app ships (M4 contract Q8); the test host has no
    // app resources to find them in.
    if let Ok(dir) = std::env::var("SYSEMBLE_TEST_BASELINES") {
        supervisor.baselines = Some(PathBuf::from(dir));
    }
    if std::env::var("SYSEMBLE_TEST_LOCAL_EXEC").as_deref() == Ok("1") {
        supervisor.executor = Arc::new(LocalExecutor::new());
        supervisor.keys = Arc::new(StaticKeyProvider);
        supervisor.probe = Arc::new(NoAddressProbe);
        supervisor.sleep = Arc::new(AwakeState::new(Box::new(PlatformSleepGuard)));
    }
    if std::env::var("SYSEMBLE_TEST_NO_PROBE").as_deref() == Ok("1") {
        supervisor.probe = Arc::new(NoAddressProbe);
    }
    let mut limits = BudgetLimits::default();
    if let Ok(value) = std::env::var("SYSEMBLE_TEST_BUDGET_COUNT") {
        if let Ok(value) = value.parse() {
            limits.max_count = value;
        }
    }
    if let Ok(value) = std::env::var("SYSEMBLE_TEST_BUDGET_MEMORY_MB") {
        if let Ok(value) = value.parse() {
            limits.max_memory_mb = value;
        }
    }
    supervisor.limits = limits;
    if let Ok(value) = std::env::var("SYSEMBLE_TEST_RECOVERY_DELAY_MS") {
        if let Ok(value) = value.parse::<u64>() {
            supervisor.recovery_delay = Duration::from_millis(value);
        }
    }
    // R45: hold a checkpoint with the guest frozen and the machine paused,
    // so the suite can kill the runtime inside that window; the file says
    // when the window is open.
    if let Ok(value) = std::env::var("SYSEMBLE_TEST_CHECKPOINT_HOLD_MS") {
        if let Ok(value) = value.parse::<u64>() {
            supervisor.checkpoint_hold = Some((
                Duration::from_millis(value),
                home.join("run").join("test-checkpoint-held"),
            ));
        }
    }
    let config = RuntimeConfig::new(home)
        .with_ready(false)
        .with_recovery(!arguments.not_ready)
        .with_supervisor(supervisor)
        .with_trust_client_actor(arguments.trust_client_actor);
    let handle = match start_runtime(config) {
        Ok(handle) => handle,
        Err(error) => {
            eprintln!("sysemble-testhost: {error}");
            return ExitCode::FAILURE;
        }
    };

    // A door left by an earlier host in the same home must not outlive it:
    // a client that finds the file would knock on a door nobody opens.
    let door = handle.socket_path().with_file_name("user-door.sock");
    let _ = std::fs::remove_file(&door);
    if arguments.trust_client_actor {
        open_user_door(&handle);
    }

    // The kernel's readiness entry point. This round has no recovery work, so
    // a normal start is ready immediately; `--not-ready` exercises the gate and
    // uses a different startup word so tests cannot confuse the two states.
    if arguments.not_ready {
        println!("listening {}", handle.socket_path().display());
    } else {
        // The recovery inventory runs in the runtime; only print `ready` once
        // the kernel says it is usable.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !handle.ready() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if !handle.ready() {
            eprintln!("sysemble-testhost: runtime did not become ready within 60s");
            return ExitCode::FAILURE;
        }
        println!("ready {}", handle.socket_path().display());
    }
    let _ = std::io::stdout().flush();

    while !STOP.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }

    handle.shutdown();
    let _ = std::fs::remove_file(&door);
    ExitCode::SUCCESS
}

/// The test host's stand-in for the app's own interface (M4 contract Q3):
/// one request per connection on `user-door.sock`, handed to the runtime's
/// in-process entry as the user. It holds a weak reference only, so it never
/// keeps the runtime alive.
fn open_user_door(handle: &sysemble_runtime::RuntimeHandle) {
    use std::io::{BufRead, BufReader};
    let path = handle.socket_path().with_file_name("user-door.sock");
    let _ = std::fs::remove_file(&path);
    let listener = match std::os::unix::net::UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("sysemble-testhost: cannot open {}: {error}", path.display());
            return;
        }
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
            let Ok(request) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            let id = request["id"].clone();
            let method = request["method"].as_str().unwrap_or("").to_string();
            let outcome = if method == "testhost.window" {
                Ok(window_in_the_ledger(&runtime, &request["params"]))
            } else {
                runtime.call_in_process_in(
                    &method,
                    request["params"].clone(),
                    sysemble_runtime::InProcessIdentity::User,
                    request["client"]["lang"]
                        .as_str()
                        .and_then(sysemble_api::Lang::parse),
                )
            };
            drop(runtime);
            let frame = match outcome {
                Ok(result) => serde_json::json!({"id": id, "result": result}),
                Err(error) => serde_json::json!({"id": id, "error": error.into_body()}),
            };
            let mut stream = reader.into_inner();
            let _ = stream.write_all(format!("{frame}\n").as_bytes());
        }
    });
}

/// What the window ledger holds about one machine at this moment.
fn window_in_the_ledger(
    runtime: &sysemble_runtime::Runtime,
    params: &serde_json::Value,
) -> serde_json::Value {
    use sysemble_runtime::supervisor::window::{WindowGate, WindowKey};
    let Some(supervisor) = runtime.supervisor() else {
        return serde_json::Value::Null;
    };
    let env = params["env"].as_str().unwrap_or("");
    let key = match params["target"].as_str() {
        Some(target) => WindowKey::target(env, target),
        None => WindowKey::workspace(env),
    };
    let ledger = supervisor.windows();
    serde_json::json!({
        "snapshot": ledger.snapshot(&key).map(|last| serde_json::json!({
            "seq": last.state.seq,
            "open": last.state.open,
            "fullscreen": last.state.fullscreen,
            "resizes": last.state.resizes,
            "width": last.state.width,
            "height": last.state.height,
            "as_of": last.as_of,
            "boot_id": last.boot_id,
        })),
        "gate": match ledger.gate(&key) {
            WindowGate::Closed => "closed",
            WindowGate::Pending => "pending",
            WindowGate::Open => "open",
        },
        "inputs": ledger.inputs(&key),
    })
}
