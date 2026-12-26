//! Startup options for the desktop runtime host.
//!
//! Everything the host needs is resolved here, before Tauri starts: the caller
//! (the real app or a test) supplies explicit options, and
//! [`HostOptions::from_process`] fills them from the environment.

use std::path::PathBuf;
use std::time::Duration;

use sysemble_runtime::home::home_from_env;

use super::components::ComponentOverrides;
use super::provision::ProvisionOptions;

/// Also accept the background intent through the environment. `open --args`
/// can be swallowed by a calling sandbox (S11, experiment d3); `--env` is a
/// documented fallback for tests and development.
pub const BACKGROUND_ENV: &str = "SYSEMBLE_BACKGROUND";

/// Test/development override for the directory that stands in for `$HOME`
/// when the app installs the command-line link and entry skills. Production
/// leaves it unset and uses `$HOME`.
pub const USER_HOME_ENV: &str = "SYSEMBLE_USER_HOME";

/// Installer payload override (the frozen `bundle.json` directory). This is a
/// payload location, not a runtime component location.
pub const BUNDLE_DIR_ENV: &str = "SYSEMBLE_BUNDLE_DIR";

/// Repository root as compiled into the binary. In a packaged `.app` this path
/// usually does not exist on the user's machine; component resolution treats
/// the repository as the last candidate.
pub fn compiled_repo_root() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    if root.is_dir() {
        Some(root)
    } else {
        None
    }
}

/// The repository a program may take its parts from. One of a Linux package has
/// its own and takes none from elsewhere: the path it was built in means
/// nothing on the machine it is installed on, and there may be something there.
fn repo_root_for(exe: Option<&std::path::Path>) -> Option<PathBuf> {
    if cfg!(target_os = "linux") && exe.and_then(tree_for_exe).is_some() {
        return None;
    }
    compiled_repo_root()
}

/// `Contents/Resources` when `exe` is `<bundle>.app/Contents/MacOS/<name>`;
/// on Linux also `Resources` of the package's tree.
pub fn resource_dir_for_exe(exe: &std::path::Path) -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        if let Some(root) = tree_for_exe(exe) {
            return Some(root.join("Resources"));
        }
    }
    let macos = exe.parent()?;
    if macos.file_name().and_then(|name| name.to_str()) != Some("MacOS") {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name().and_then(|name| name.to_str()) != Some("Contents") {
        return None;
    }
    Some(contents.join("Resources"))
}

/// The tree of a Linux package (design 0037 §6.4) when `exe` is its
/// `bin/Sysemble`: the program's real place decides, wherever the tree is.
pub fn tree_for_exe(exe: &std::path::Path) -> Option<PathBuf> {
    let exe = std::fs::canonicalize(exe).ok()?;
    let bin = exe.parent().filter(|dir| dir.ends_with("bin"))?;
    let root = bin.parent()?;
    let whole = root.join("Helpers").is_dir() && root.join("Resources").is_dir();
    whole.then(|| root.to_path_buf())
}

fn flag(value: Option<String>) -> bool {
    value.as_deref() == Some("1")
}

/// Startup configuration.
#[derive(Debug, Clone)]
pub struct HostOptions {
    /// Started by `--background`: no window, no activation, no Dock bounce.
    pub background: bool,
    pub home: PathBuf,
    /// Directory standing in for `$HOME` for the CLI link and entry skills.
    pub user_home: PathBuf,
    /// Bundle `Contents/Resources`, when running from a `.app`; `Resources` of
    /// a Linux package's tree.
    pub resource_dir: Option<PathBuf>,
    /// Frozen installer payload (`bundle.json` + files), when one is shipped
    /// or explicitly configured.
    pub bundle_dir: Option<PathBuf>,
    /// Free-space floor for the first-run image install; tests lower it.
    pub install_min_free_bytes: u64,
    /// Development checkout, when one is available.
    pub repo_root: Option<PathBuf>,
    pub overrides: ComponentOverrides,
    pub app_version: String,
    pub shutdown_grace: Duration,
    pub helper_shutdown_timeout: u64,
    /// Test-host parity: local process executor, static keys and no address
    /// probe (`SYSEMBLE_TEST_LOCAL_EXEC=1`).
    pub test_local_exec: bool,
    /// The helpers of the tests have windows, whatever this host has. Not to
    /// be had from the environment: without a window nobody sees what an
    /// installer does.
    pub test_windows: bool,
    /// What draws the machines' windows where their helpers do not (Linux,
    /// design 0037 §6.3): this app itself, started once more. Tests have none.
    pub window_program: Option<PathBuf>,
    /// Test-host parity: `SYSEMBLE_TEST_NO_PROBE=1`.
    pub no_address_probe: bool,
    pub budget_max_count: Option<usize>,
    pub budget_max_memory_mb: Option<u64>,
    pub recovery_delay: Option<Duration>,
    /// CLI link / entry skill provisioning. `None` in unit tests and in
    /// development runs that are not inside a `.app`.
    pub provision: Option<ProvisionOptions>,
    /// Ask the system for the device owner (M4 contract Q3 item 3). Only the
    /// app itself does; tests never raise a system dialog, and
    /// `SYSEMBLE_OWNER_CHECK=off` turns it off for automated runs of the
    /// app, where every decision that needs it is then refused.
    pub system_owner_check: bool,
}

/// `off` turns the system's device-owner check off for an app run.
pub const OWNER_CHECK_ENV: &str = "SYSEMBLE_OWNER_CHECK";

impl HostOptions {
    /// Options with no environment lookups; used by tests.
    pub fn for_home(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        Self {
            background: false,
            user_home: std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.clone()),
            home,
            resource_dir: None,
            bundle_dir: None,
            install_min_free_bytes: crate::install::INSTALL_MIN_FREE_BYTES,
            repo_root: None,
            overrides: ComponentOverrides::default(),
            app_version: sysemble_api::VERSION.to_string(),
            shutdown_grace: Duration::from_secs(5),
            helper_shutdown_timeout: 10,
            test_local_exec: false,
            test_windows: false,
            window_program: None,
            no_address_probe: false,
            budget_max_count: None,
            budget_max_memory_mb: None,
            recovery_delay: None,
            provision: None,
            system_owner_check: false,
        }
    }

    pub fn with_user_home(mut self, dir: impl Into<PathBuf>) -> Self {
        self.user_home = dir.into();
        self
    }

    pub fn with_bundle(mut self, dir: impl Into<PathBuf>) -> Self {
        self.bundle_dir = Some(dir.into());
        self
    }

    pub fn with_provision(mut self, provision: ProvisionOptions) -> Self {
        self.provision = Some(provision);
        self
    }

    /// Enable the test-host runtime pieces: local execution, static keys and
    /// no address probing. The fake helper must still be supplied through
    /// `overrides.helper` or `overrides.image_root`.
    pub fn with_test_runtime(mut self) -> Self {
        self.test_local_exec = true;
        self.test_windows = true;
        self.no_address_probe = true;
        self.helper_shutdown_timeout = 2;
        // The test fixtures use the default 4096 MiB workspace; a small CI
        // container would otherwise hit the host-memory-derived budget.
        self.budget_max_count = Some(10);
        self.budget_max_memory_mb = Some(100_000);
        self
    }

    pub fn with_repo_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.repo_root = Some(root.into());
        self
    }

    pub fn with_overrides(mut self, overrides: ComponentOverrides) -> Self {
        self.overrides = overrides;
        self
    }

    pub fn with_resource_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.resource_dir = Some(dir.into());
        self
    }

    /// Whether this is the app of a Linux package: it has its own resources and
    /// takes nothing from a repository.
    pub fn packaged_on_linux(&self) -> bool {
        cfg!(target_os = "linux") && self.resource_dir.is_some() && self.repo_root.is_none()
    }

    pub fn from_process(background: bool) -> Self {
        let mut options = Self::for_home(home_from_env());
        options.background = background;
        options.user_home = std::env::var_os(USER_HOME_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|value| !value.is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| options.home.clone());
        options.repo_root = repo_root_for(std::env::current_exe().ok().as_deref());
        options.resource_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| resource_dir_for_exe(&exe));
        // A helper on a Mac draws them itself.
        options.window_program = std::env::current_exe()
            .ok()
            .filter(|_| cfg!(target_os = "linux"));
        options.bundle_dir = std::env::var_os(BUNDLE_DIR_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                options
                    .resource_dir
                    .as_ref()
                    .map(|resources| resources.join("engine-vm"))
                    .filter(|dir| dir.join("bundle.json").is_file())
            });
        options.overrides = ComponentOverrides::from_env(|key| std::env::var(key).ok());
        options.system_owner_check = std::env::var(OWNER_CHECK_ENV).ok().as_deref() != Some("off");
        options.test_local_exec = flag(std::env::var("SYSEMBLE_TEST_LOCAL_EXEC").ok());
        options.no_address_probe = flag(std::env::var("SYSEMBLE_TEST_NO_PROBE").ok());
        options.budget_max_count = std::env::var("SYSEMBLE_TEST_BUDGET_COUNT")
            .ok()
            .and_then(|value| value.parse().ok());
        options.budget_max_memory_mb = std::env::var("SYSEMBLE_TEST_BUDGET_MEMORY_MB")
            .ok()
            .and_then(|value| value.parse().ok());
        options.recovery_delay = std::env::var("SYSEMBLE_TEST_RECOVERY_DELAY_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .map(Duration::from_millis);
        options.provision = provision_options_from_process(&options);
        options
    }
}

fn provision_options_from_process(options: &HostOptions) -> Option<ProvisionOptions> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(target_os = "linux") {
        // The package puts the command line in place itself, where every user
        // has it; what is left is the skill in the user's own directory.
        let tree = tree_for_exe(&exe)?;
        return Some(ProvisionOptions {
            user_home: options.user_home.clone(),
            cli_path: tree.join("Helpers/sysemble"),
            install_link: false,
            skill_source: tree.join("Resources/skills/sysemble/SKILL.md"),
            app_bundle: tree,
            app_version: options.app_version.clone(),
        });
    }
    // Only a packaged `.app` installs the link/skill; a `cargo run` binary is
    // not a bundle and must not create entries pointing at a build product.
    let app_bundle = exe
        .ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == "app"))?
        .to_path_buf();
    let contents = exe.parent()?.parent()?;
    // The command line lives in Contents/Helpers so the CLI's own helper
    // discovery (sibling `sysemble-vm`) still works; the MacOS path is only a
    // compatibility fallback for older bundles.
    let cli = [
        contents.join("Helpers/sysemble"),
        contents.join("MacOS/sysemble"),
    ]
    .into_iter()
    .find(|path| path.is_file())?;
    let skill_source = options
        .resource_dir
        .as_ref()
        .map(|resources| resources.join("skills/sysemble/SKILL.md"))
        .filter(|path| path.is_file())
        .or_else(|| {
            options
                .repo_root
                .as_ref()
                .map(|repo| repo.join("skills/sysemble/SKILL.md"))
                .filter(|path| path.is_file())
        })?;
    Some(ProvisionOptions {
        user_home: options.user_home.clone(),
        app_bundle,
        cli_path: cli,
        install_link: true,
        skill_source,
        app_version: options.app_version.clone(),
    })
}

/// Whether this launch is a background launch.
pub fn background_intent(
    arguments: impl IntoIterator<Item = String>,
    get_env: impl Fn(&str) -> Option<String>,
) -> bool {
    arguments
        .into_iter()
        .any(|argument| argument == "--background")
        || flag(get_env(BACKGROUND_ENV))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_linux_package_is_known_by_where_its_program_really_is() {
        let root = std::env::temp_dir().join(format!("sysemble-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let exe = root.join("a tree/bin/Sysemble");
        for dir in ["bin", "Helpers", "Resources"] {
            std::fs::create_dir_all(root.join("a tree").join(dir)).unwrap();
        }
        std::fs::write(&exe, b"").unwrap();
        let tree = std::fs::canonicalize(root.join("a tree")).unwrap();
        assert_eq!(tree_for_exe(&exe), Some(tree.clone()));
        assert_eq!(resource_dir_for_exe(&exe), Some(tree.join("Resources")));
        let link = root.join("started-as");
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        assert_eq!(tree_for_exe(&link), Some(tree.clone()));
        // What it was built from is no part of it.
        assert_eq!(repo_root_for(Some(&exe)), None);
        let mut options = HostOptions::for_home(root.join("home"));
        options.repo_root = compiled_repo_root();
        assert!(!options.packaged_on_linux());
        options.resource_dir = resource_dir_for_exe(&exe);
        options.repo_root = repo_root_for(Some(&exe));
        assert!(options.packaged_on_linux());
        // `/usr/bin/<name>` is in a `bin` too.
        std::fs::remove_dir(tree.join("Helpers")).unwrap();
        assert_eq!(tree_for_exe(&exe), None);
        assert_eq!(resource_dir_for_exe(&exe), None);
        assert!(repo_root_for(Some(&exe)).is_some(), "a build of one's own");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn background_flag_and_environment_are_both_accepted() {
        assert!(background_intent(vec!["--background".to_string()], |_| {
            None
        }));
        assert!(background_intent(Vec::<String>::new(), |key| {
            (key == BACKGROUND_ENV).then(|| "1".to_string())
        }));
        assert!(!background_intent(vec!["--other".to_string()], |_| None));
        assert!(!background_intent(Vec::<String>::new(), |key| {
            (key == BACKGROUND_ENV).then(|| "0".to_string())
        }));
    }

    #[test]
    fn resource_dir_is_found_from_the_bundle_layout() {
        let exe = Path::new("/Applications/Sysemble.app/Contents/MacOS/Sysemble");
        assert_eq!(
            resource_dir_for_exe(exe).as_deref(),
            Some(Path::new("/Applications/Sysemble.app/Contents/Resources"))
        );
        assert_eq!(
            resource_dir_for_exe(Path::new("/repo/target/debug/sysemble-desktop")),
            None
        );
    }
}
