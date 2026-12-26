//! Starting the Sysemble app when the runtime socket is absent (contract K10).
//!
//! The launcher is a small replaceable interface: the binary uses [`OpenStarter`]
//! (`open -g -a <app> --args --background`); tests substitute a fake so they can
//! assert the assembled command line without launching anything.
//!
//! On Linux the app is a program in a tree of its own (design 0037 §6.4), and
//! nobody but this module starts it: see [`run_program`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use sysemble_api::i18n::tr;

use crate::error::CliError;

/// The path named by `SYSEMBLE_APP`, checked before the fixed fallbacks.
pub const APP_ENV: &str = "SYSEMBLE_APP";

/// The fixed second candidate (contract K10): where a Mac has its apps, or
/// where a Linux package puts this one.
pub const DEFAULT_APP: &str = if cfg!(target_os = "linux") {
    "/usr/lib/sysemble/bin/Sysemble"
} else {
    "/Applications/Sysemble.app"
};

/// Starts the desktop app in the background.
///
/// Returns the app path that was launched, or a human-readable reason.
pub trait AppStarter: Send + Sync {
    fn start(&self) -> Result<PathBuf, String>;
}

/// Arguments passed to `open` (exported for tests and for the report).
pub fn launch_arguments(app: &Path, home: Option<&std::ffi::OsStr>) -> Vec<OsString> {
    let mut arguments = vec![
        OsString::from("-g"),
        OsString::from("-a"),
        app.as_os_str().to_os_string(),
    ];
    // K15: pass only SYSEMBLE_HOME through to the App, and only when this
    // command line has it; no other variables are forwarded explicitly.
    if let Some(home) = home {
        let mut value = OsString::from("SYSEMBLE_HOME=");
        value.push(home);
        arguments.push(OsString::from("--env"));
        arguments.push(value);
    }
    arguments.push(OsString::from("--args"));
    arguments.push(OsString::from("--background"));
    arguments
}

/// The production launcher: resolve an app bundle, then run `open`.
#[derive(Debug, Clone)]
pub struct OpenStarter {
    executable: PathBuf,
}

impl OpenStarter {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
        }
    }

    /// Use the running command line's own location to find its app bundle.
    pub fn from_current_exe() -> Self {
        Self::new(current_executable())
    }
}

impl AppStarter for OpenStarter {
    fn start(&self) -> Result<PathBuf, String> {
        let app = resolve_app(&self.executable)?;
        if cfg!(target_os = "linux") && app.is_file() {
            return run_program(&app).map(|()| app);
        }
        let home = std::env::var_os("SYSEMBLE_HOME").filter(|value| !value.is_empty());
        let status = Command::new("open")
            .args(launch_arguments(&app, home.as_deref()))
            .status()
            .map_err(|error| format!("cannot run `open` to start {}: {error}", app.display()))?;
        if status.success() {
            Ok(app)
        } else {
            Err(format!(
                "`open` failed to start {} (status {})",
                app.display(),
                status
            ))
        }
    }
}

/// What the app needs of the environment of whoever calls this command. `open`
/// gives it none; here it takes what leads to the user's session, and nothing
/// that says which programs or libraries it is to use: the caller may be an
/// agent, and what is started here also gives the verdicts.
fn belongs_to_the_session(name: &str) -> bool {
    const NAMES: [&str; 14] = [
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LANGUAGE",
        "TZ",
        "SYSEMBLE_HOME",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "DBUS_SESSION_BUS_ADDRESS",
        "GDK_SCALE",
        "GDK_DPI_SCALE",
    ];
    NAMES.contains(&name) || name.starts_with("LC_") || name.starts_with("XDG_")
}

/// Where the app finds the system's programs, whatever the caller's is.
const SYSTEM_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// Start the app as a program in a session of its own, so that it stays when
/// the caller's terminal goes.
#[cfg(unix)]
fn run_program(app: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let shown = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if !shown("WAYLAND_DISPLAY") && !shown("DISPLAY") {
        return Err(format!(
            "{} needs a graphical session, and this command runs in none; start it from the desktop",
            app.display()
        ));
    }
    let mut command = Command::new(app);
    command
        .arg("--background")
        .env_clear()
        .envs(
            std::env::vars_os()
                .filter(|(name, _)| name.to_str().is_some_and(belongs_to_the_session)),
        )
        .env("PATH", SYSTEM_PATH)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no memory.
    unsafe {
        command.pre_exec(|| match libc::setsid() {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    command
        .spawn()
        .map(drop)
        .map_err(|error| format!("cannot start {}: {error}", app.display()))
}

#[cfg(not(unix))]
fn run_program(app: &Path) -> Result<(), String> {
    Err(format!("cannot start {} here", app.display()))
}

/// The app beside a command line that is in a Linux package's tree:
/// `<tree>/Helpers/sysemble` and `<tree>/bin/Sysemble`.
pub fn app_in_the_tree(executable: &Path) -> Option<PathBuf> {
    let helpers = executable.parent()?;
    (helpers.file_name()? == "Helpers").then_some(())?;
    Some(helpers.parent()?.join("bin/Sysemble")).filter(|app| app.is_file())
}

/// Resolve the app bundle in the contract's order:
///
/// 1. `SYSEMBLE_APP`;
/// 2. `/Applications/Sysemble.app`;
/// 3. the `.app` bundle that contains this executable.
///
/// On Linux the tree that contains this executable comes before the installed
/// one: a tree that is not installed is a whole app too.
pub fn resolve_app(executable: &Path) -> Result<PathBuf, String> {
    let explicit = std::env::var_os(APP_ENV).filter(|value| !value.is_empty());
    resolve_app_with(explicit.as_deref().map(Path::new), executable)
}

/// The explicit `SYSEMBLE_APP` is authoritative (K14): when it points at a
/// missing path we report that path and do not fall back to another bundle.
pub fn resolve_app_with(explicit: Option<&Path>, executable: &Path) -> Result<PathBuf, String> {
    if let Some(app) = explicit {
        if app.exists() {
            return Ok(app.to_path_buf());
        }
        return Err(format!(
            "{APP_ENV} points to `{}`, but that path does not exist; fix or unset {APP_ENV}",
            app.display()
        ));
    }
    if cfg!(target_os = "linux") {
        if let Some(app) = app_in_the_tree(&resolve_executable(executable)) {
            return Ok(app);
        }
    }
    let candidate = PathBuf::from(DEFAULT_APP);
    if candidate.exists() {
        return Ok(candidate);
    }
    // K16/M1-13: `current_exe()` can be the `~/.local/bin/sysemble` symlink.
    // Resolve it to the real target before walking up to the .app; the package
    // puts the CLI in Contents/Helpers/, not Contents/MacOS/.
    let linked_executable = executable;
    let executable = resolve_executable(linked_executable);
    if let Some(bundle) =
        enclosing_app(&executable).or_else(|| enclosing_app_through_links(linked_executable))
    {
        return Ok(bundle);
    }

    let (beside, package) = if cfg!(target_os = "linux") {
        ("the tree containing this executable", "Sysemble's package")
    } else {
        ("the .app bundle containing this executable", "Sysemble.app")
    };
    Err(format!(
        "cannot find the Sysemble app (looked at {DEFAULT_APP}, {beside}). Install {package} or set \
         {APP_ENV} to its path"
    ))
}

/// Resolve every symbolic link in `path` to the real file. If the path (or a
/// target) does not exist yet, return the original path instead of failing the
/// launcher's diagnosis.
pub fn resolve_executable(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The current executable with symlinks resolved (K16).
pub fn current_executable() -> PathBuf {
    let executable = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("sysemble"));
    resolve_executable(&executable)
}

/// If the final executable is itself a symlink out of an app bundle, keep the
/// `.app` context visible: check every hop's path before following it. This is
/// what makes a test binary linked into `X.app/Contents/Helpers/sysemble`
/// behave like a copied one, and it never affects an installed real file.
fn enclosing_app_through_links(path: &Path) -> Option<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..40 {
        if let Some(app) = enclosing_app(&current) {
            return Some(std::fs::canonicalize(&app).unwrap_or(app));
        }
        let metadata = std::fs::symlink_metadata(&current).ok()?;
        if !metadata.file_type().is_symlink() {
            return None;
        }
        let target = std::fs::read_link(&current).ok()?;
        current = if target.is_absolute() {
            target
        } else {
            current.parent().unwrap_or(Path::new(".")).join(target)
        };
    }
    None
}

/// Walk up from the real executable (normally
/// `.../Sysemble.app/Contents/Helpers/sysemble`, but also the old
/// `Contents/MacOS/sysemble`) to the `.app`.
pub fn enclosing_app(executable: &Path) -> Option<PathBuf> {
    for ancestor in executable.ancestors() {
        if ancestor
            .extension()
            .is_some_and(|extension| extension == "app")
        {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// The error reported when the runtime cannot be reached.
pub fn app_not_running(socket: &Path, reason: &str) -> CliError {
    CliError::app_not_running(format!(
        "the Sysemble runtime is not running (socket {}): {reason}",
        socket.display()
    ))
    .with_next(tr(
        crate::lang::current(),
        if cfg!(target_os = "linux") {
            "先从桌面打开 Sysemble（装在别处时把 SYSEMBLE_APP 设成它的路径），再重试"
        } else {
            "先启动 App：`open -a Sysemble`（装在别处时把 SYSEMBLE_APP 设成它的路径），再重试"
        },
    ))
}

/// The error reported after an automatic launch did not bring the runtime up
/// within the total deadline.
pub fn app_not_running_after_timeout(socket: &Path, seconds: f64) -> CliError {
    CliError::app_not_running(format!(
        "the Sysemble runtime was started but did not become ready on {} within {} second(s)",
        socket.display(),
        seconds
    ))
    .with_next(
        "open the Sysemble app and check its window; raise SYSEMBLE_CONNECT_TIMEOUT if the host \
         is slow, then retry",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_arguments_match_the_contract() {
        let arguments = launch_arguments(Path::new("/Applications/Sysemble.app"), None);
        let strings: Vec<String> = arguments
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            strings,
            [
                "-g",
                "-a",
                "/Applications/Sysemble.app",
                "--args",
                "--background"
            ]
        );
    }

    #[test]
    fn launch_arguments_forward_only_sysemble_home() {
        use std::ffi::OsStr;
        let arguments = launch_arguments(
            Path::new("/Applications/Sysemble.app"),
            Some(OsStr::new("/tmp/sysemble-home")),
        );
        let strings: Vec<String> = arguments
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            strings,
            [
                "-g",
                "-a",
                "/Applications/Sysemble.app",
                "--env",
                "SYSEMBLE_HOME=/tmp/sysemble-home",
                "--args",
                "--background"
            ]
        );
    }

    #[test]
    fn enclosing_app_finds_the_bundle() {
        assert_eq!(
            enclosing_app(Path::new(
                "/Applications/Sysemble.app/Contents/Helpers/sysemble"
            )),
            Some(PathBuf::from("/Applications/Sysemble.app"))
        );
        // Backwards compatibility with the pre-K16 package layout.
        assert_eq!(
            enclosing_app(Path::new(
                "/Applications/Sysemble.app/Contents/MacOS/sysemble"
            )),
            Some(PathBuf::from("/Applications/Sysemble.app"))
        );
        assert_eq!(enclosing_app(Path::new("/usr/local/bin/sysemble")), None);
    }

    #[test]
    fn the_app_gets_the_way_into_the_session_and_nothing_about_programs() {
        for name in [
            "HOME",
            "SYSEMBLE_HOME",
            "WAYLAND_DISPLAY",
            "LC_ALL",
            "XDG_RUNTIME_DIR",
        ] {
            assert!(belongs_to_the_session(name), "{name}");
        }
        for name in [
            "PATH",
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "GTK_MODULES",
            "GTK_PATH",
            "SYSEMBLE_VM_HELPER",
            "SYSEMBLE_TEST_HELPER",
            "SYSEMBLE_GUEST_TOOL",
            "SYSEMBLE_OWNER_CHECK",
            "SYSEMBLE_VM_QEMU",
        ] {
            assert!(!belongs_to_the_session(name), "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_command_line_in_a_tree_finds_the_app_of_that_tree() {
        use std::os::unix::fs::symlink;
        let root = std::fs::canonicalize(temp_root("tree")).unwrap();
        let (app, cli) = (
            root.join("tree/bin/Sysemble"),
            root.join("tree/Helpers/sysemble"),
        );
        for file in [&app, &cli] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"").unwrap();
        }
        let link = root.join("sysemble");
        symlink(&cli, &link).unwrap();
        for executable in [&cli, &link] {
            assert_eq!(resolve_app_with(None, executable), Ok(app.clone()));
        }
        // Not everything called `sysemble` is in one.
        let alone = root.join("elsewhere/sysemble");
        std::fs::create_dir_all(alone.parent().unwrap()).unwrap();
        std::fs::write(&alone, b"").unwrap();
        assert_eq!(app_in_the_tree(&alone), None);
        std::fs::remove_file(&app).unwrap();
        assert_eq!(app_in_the_tree(&cli), None);
        let _ = std::fs::remove_dir_all(root);
    }

    fn temp_root(tag: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "sysemble-cli-launcher-{}-{}-{tag}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn resolved_executable_finds_the_app_through_relative_and_two_level_links() {
        use std::os::unix::fs::symlink;
        let root = temp_root("links");
        let app = root.join("X.app");
        let helpers = app.join("Contents/Helpers");
        std::fs::create_dir_all(&helpers).unwrap();
        let target = helpers.join("sysemble");
        std::fs::write(&target, b"cli").unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();

        let relative = root.join("bin/relative");
        symlink("../X.app/Contents/Helpers/sysemble", &relative).unwrap();
        assert_eq!(
            resolve_executable(&relative),
            std::fs::canonicalize(&target).unwrap()
        );
        assert_eq!(
            enclosing_app(&resolve_executable(&relative)),
            Some(std::fs::canonicalize(&app).unwrap())
        );

        let first = root.join("bin/first");
        symlink("../X.app/Contents/Helpers/sysemble", &first).unwrap();
        let second = root.join("bin/second");
        symlink("first", &second).unwrap();
        assert_eq!(
            resolve_executable(&second),
            std::fs::canonicalize(&target).unwrap()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_linked_app_entry_keeps_the_bundle_context() {
        use std::os::unix::fs::symlink;
        let root = temp_root("linked-entry");
        let app = root.join("X.app");
        let helpers = app.join("Contents/Helpers");
        std::fs::create_dir_all(&helpers).unwrap();
        let real_binary = root.join("real-binary");
        std::fs::write(&real_binary, b"bin").unwrap();
        let app_cli = helpers.join("sysemble");
        symlink("../../../real-binary", &app_cli).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let outer = root.join("bin/sysemble");
        symlink("../X.app/Contents/Helpers/sysemble", &outer).unwrap();
        assert_eq!(
            enclosing_app_through_links(&outer),
            Some(std::fs::canonicalize(&app).unwrap())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn explicit_missing_app_is_an_error_without_fallback() {
        let missing = Path::new("/tmp/sysemble-cli-does-not-exist.app");
        let error = resolve_app_with(Some(missing), Path::new("/usr/local/bin/sysemble"))
            .expect_err("a missing SYSEMBLE_APP must be an error");
        assert!(error.contains(missing.to_str().unwrap()), "{error}");
        assert!(error.contains("does not exist"), "{error}");
        assert!(error.contains(APP_ENV), "{error}");
    }

    #[test]
    fn explicit_existing_app_is_used_directly() {
        let app =
            std::env::temp_dir().join(format!("sysemble-cli-test-app-{}.app", std::process::id()));
        let _ = std::fs::remove_dir_all(&app);
        std::fs::create_dir_all(&app).unwrap();
        assert_eq!(
            resolve_app_with(Some(&app), Path::new("/usr/local/bin/sysemble")).unwrap(),
            app
        );
        let _ = std::fs::remove_dir_all(&app);
    }

    /// The fake starter proves the interface is replaceable and that the client
    /// calls it exactly once when the socket is missing.
    #[test]
    fn fake_starter_is_replaceable() {
        use std::sync::Mutex;

        struct Fake {
            calls: Mutex<usize>,
        }
        impl AppStarter for Fake {
            fn start(&self) -> Result<PathBuf, String> {
                *self.calls.lock().unwrap() += 1;
                Ok(PathBuf::from("/Applications/Sysemble.app"))
            }
        }

        let fake = Fake {
            calls: Mutex::new(0),
        };
        assert_eq!(
            fake.start().unwrap(),
            PathBuf::from("/Applications/Sysemble.app")
        );
        assert_eq!(*fake.calls.lock().unwrap(), 1);
    }
}
