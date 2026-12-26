//! First-run onboarding outside the VM image: the `sysemble` command-line
//! link and the entry skill (0005 §13, 0004 §15 items 1–3).
//!
//! Every filesystem root comes from [`ProvisionOptions`], so tests and the
//! real-launch smoke can point the "user home" at `/tmp` and never touch the
//! real `~/.local/bin` or `~/.claude`.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

/// Marker written inside a skill directory managed by this app.
pub const SKILL_MARKER: &str = ".sysemble-skill.json";

/// The M1 target table: one agent, installed only when its config directory
/// already exists.
#[derive(Debug, Clone, Copy)]
pub struct SkillTarget {
    pub id: &'static str,
    /// Directory that must already exist (`~/.claude`).
    pub config_root: &'static str,
    /// Directory below the config root that receives `SKILL.md`.
    pub install_path: &'static str,
}

pub const SKILL_TARGETS: [SkillTarget; 1] = [SkillTarget {
    id: "claude",
    config_root: ".claude",
    install_path: "skills/sysemble",
}];

#[derive(Debug, Clone)]
pub struct ProvisionOptions {
    pub user_home: PathBuf,
    pub app_bundle: PathBuf,
    pub cli_path: PathBuf,
    /// Whether the link to the command line is the app's to make. A Linux
    /// package has put one in place already.
    pub install_link: bool,
    pub skill_source: PathBuf,
    pub app_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkStatus {
    Created,
    Updated,
    Unchanged,
    UserOwned,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkOutcome {
    pub status: LinkStatus,
    pub path: String,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillStatus {
    Installed,
    Updated,
    Unchanged,
    UserOwned,
    MissingParent,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillOutcome {
    pub id: String,
    pub target: String,
    pub status: SkillStatus,
    pub version: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct ProvisionView {
    pub cli_link: Option<LinkOutcome>,
    pub skills: Vec<SkillOutcome>,
    pub path_hint: Option<String>,
    pub error: Option<String>,
}

/// Install the CLI link and all skill targets.
pub fn run(options: &ProvisionOptions) -> ProvisionView {
    let mut view = ProvisionView {
        skills: SKILL_TARGETS
            .iter()
            .map(|target| install_skill(options, target))
            .collect(),
        ..ProvisionView::default()
    };
    if !options.install_link {
        return view;
    }
    match install_cli_link(options) {
        Ok(outcome) => view.cli_link = Some(outcome),
        Err(error) => {
            view.error = Some(format!("command-line link: {error}"));
            view.cli_link = Some(LinkOutcome {
                status: LinkStatus::Error,
                path: link_path(options).display().to_string(),
                target: options.cli_path.display().to_string(),
                message: error,
            });
        }
    }
    view.path_hint = if path_contains(&options.user_home.join(".local/bin")) {
        None
    } else {
        Some(format!(
            "export PATH=\"{}:$PATH\"",
            options.user_home.join(".local/bin").display()
        ))
    };
    view
}

pub fn link_path(options: &ProvisionOptions) -> PathBuf {
    options.user_home.join(".local/bin/sysemble")
}

/// Create/update `~/.local/bin/sysemble` under the strict ownership rules.
fn install_cli_link(options: &ProvisionOptions) -> Result<LinkOutcome, String> {
    let link = link_path(options);
    let desired = &options.cli_path;
    let desired_text = desired.display().to_string();
    let path_text = link.display().to_string();

    if !desired.is_file() {
        return Ok(LinkOutcome {
            status: LinkStatus::Error,
            path: path_text,
            target: desired_text,
            message: format!("the bundled command line is missing: {}", desired.display()),
        });
    }

    match fs::symlink_metadata(&link) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(link.parent().expect("link has a parent")).map_err(|error| {
                format!(
                    "cannot create {}: {error}",
                    link.parent().unwrap().display()
                )
            })?;
            symlink(desired, &link)
                .map_err(|error| format!("cannot create link {}: {error}", link.display()))?;
            Ok(LinkOutcome {
                status: LinkStatus::Created,
                path: path_text,
                target: desired_text,
                message: "created".to_string(),
            })
        }
        Err(error) => Err(format!("cannot inspect {}: {error}", link.display())),
        Ok(metadata) if metadata.file_type().is_symlink() => {
            let current = fs::read_link(&link)
                .map_err(|error| format!("cannot read link {}: {error}", link.display()))?;
            let resolved = if current.is_absolute() {
                current.clone()
            } else {
                link.parent().unwrap_or(Path::new(".")).join(&current)
            };
            if is_app_cli_link(&current) || is_app_cli_link(&resolved) {
                if resolved == *desired {
                    return Ok(LinkOutcome {
                        status: LinkStatus::Unchanged,
                        path: path_text,
                        target: desired_text,
                        message: "already points at this app".to_string(),
                    });
                }
                replace_symlink(&link, desired)?;
                Ok(LinkOutcome {
                    status: LinkStatus::Updated,
                    path: path_text,
                    target: desired_text,
                    message: format!("updated from {}", current.display()),
                })
            } else {
                Ok(LinkOutcome {
                    status: LinkStatus::UserOwned,
                    path: path_text,
                    target: current.display().to_string(),
                    message: "a symlink to something else; left untouched".to_string(),
                })
            }
        }
        Ok(_) => Ok(LinkOutcome {
            status: LinkStatus::UserOwned,
            path: path_text,
            target: "regular file".to_string(),
            message: "an existing regular file; left untouched".to_string(),
        }),
    }
}

fn is_app_cli_link(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.contains("/Sysemble.app/Contents/Helpers/sysemble")
        || text.contains("/Sysemble.app/Contents/MacOS/sysemble")
}

fn replace_symlink(link: &Path, desired: &Path) -> Result<(), String> {
    let temporary = link.with_extension(format!("tmp-{}", std::process::id()));
    let _ = fs::remove_file(&temporary);
    symlink(desired, &temporary).map_err(|error| {
        format!(
            "cannot create temporary link {}: {error}",
            temporary.display()
        )
    })?;
    if let Err(error) = fs::rename(&temporary, link) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("cannot replace link {}: {error}", link.display()));
    }
    Ok(())
}

fn install_skill(options: &ProvisionOptions, target: &SkillTarget) -> SkillOutcome {
    let config_root = options.user_home.join(target.config_root);
    let install_dir = options
        .user_home
        .join(target.config_root)
        .join(target.install_path);
    let target_text = install_dir.display().to_string();
    let source = match fs::read(&options.skill_source) {
        Ok(bytes) => bytes,
        Err(error) => {
            return SkillOutcome {
                id: target.id.to_string(),
                target: target_text,
                status: SkillStatus::Error,
                version: None,
                message: format!(
                    "cannot read the bundled skill {}: {error}",
                    options.skill_source.display()
                ),
            }
        }
    };
    if !config_root.is_dir() {
        return SkillOutcome {
            id: target.id.to_string(),
            target: target_text,
            status: SkillStatus::MissingParent,
            version: None,
            message: format!(
                "{} does not exist; not creating another tool's config directory",
                config_root.display()
            ),
        };
    }

    let marker_path = install_dir.join(SKILL_MARKER);
    match fs::symlink_metadata(&install_dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match publish_skill(options, target, &source, None) {
                Ok(()) => SkillOutcome {
                    id: target.id.to_string(),
                    target: target_text,
                    status: SkillStatus::Installed,
                    version: Some(options.app_version.clone()),
                    message: "installed".to_string(),
                },
                Err(error) => SkillOutcome {
                    id: target.id.to_string(),
                    target: target_text,
                    status: SkillStatus::Error,
                    version: None,
                    message: error,
                },
            }
        }
        Err(error) => SkillOutcome {
            id: target.id.to_string(),
            target: target_text,
            status: SkillStatus::Error,
            version: None,
            message: format!("cannot inspect {}: {error}", install_dir.display()),
        },
        Ok(_) => {
            let marker = fs::read_to_string(&marker_path)
                .ok()
                .and_then(|text| serde_json::from_str::<SkillMarker>(&text).ok());
            let Some(marker) = marker else {
                return SkillOutcome {
                    id: target.id.to_string(),
                    target: target_text,
                    status: SkillStatus::UserOwned,
                    version: None,
                    message: "the directory was not installed by Sysemble; left untouched"
                        .to_string(),
                };
            };
            let digest = sha256(&source);
            let current = fs::read(install_dir.join("SKILL.md")).ok();
            if marker.schema == 1
                && marker.version == options.app_version
                && marker.sha256 == digest
                && current.as_deref() == Some(source.as_slice())
            {
                return SkillOutcome {
                    id: target.id.to_string(),
                    target: target_text,
                    status: SkillStatus::Unchanged,
                    version: Some(marker.version),
                    message: "already up to date".to_string(),
                };
            }
            match publish_skill(options, target, &source, Some(&install_dir)) {
                Ok(()) => SkillOutcome {
                    id: target.id.to_string(),
                    target: target_text,
                    status: SkillStatus::Updated,
                    version: Some(options.app_version.clone()),
                    message: format!("updated from {}", marker.version),
                },
                Err(error) => SkillOutcome {
                    id: target.id.to_string(),
                    target: target_text,
                    status: SkillStatus::Error,
                    version: None,
                    message: error,
                },
            }
        }
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct SkillMarker {
    schema: u32,
    version: String,
    sha256: String,
}

/// Publish `SKILL.md` + marker through a sibling temporary directory.
fn publish_skill(
    options: &ProvisionOptions,
    target: &SkillTarget,
    source: &[u8],
    replace: Option<&Path>,
) -> Result<(), String> {
    let skills = options.user_home.join(target.config_root).join("skills");
    fs::create_dir_all(&skills)
        .map_err(|error| format!("cannot create {}: {error}", skills.display()))?;
    let temporary = skills.join(format!(
        ".sysemble-tmp-{}-{}",
        std::process::id(),
        target.id
    ));
    let backup = skills.join(format!(
        ".sysemble-old-{}-{}",
        std::process::id(),
        target.id
    ));
    let _ = fs::remove_dir_all(&temporary);
    let _ = fs::remove_dir_all(&backup);
    fs::create_dir_all(&temporary)
        .map_err(|error| format!("cannot create {}: {error}", temporary.display()))?;
    let written = (|| -> Result<(), String> {
        fs::write(temporary.join("SKILL.md"), source)
            .map_err(|error| format!("cannot write SKILL.md: {error}"))?;
        let marker = SkillMarker {
            schema: 1,
            version: options.app_version.clone(),
            sha256: sha256(source),
        };
        fs::write(
            temporary.join(SKILL_MARKER),
            serde_json::to_vec_pretty(&marker)
                .map_err(|error| format!("cannot encode marker: {error}"))?,
        )
        .map_err(|error| format!("cannot write marker: {error}"))?;

        let install_dir = options
            .user_home
            .join(target.config_root)
            .join(target.install_path);
        if let Some(existing) = replace {
            fs::rename(existing, &backup)
                .map_err(|error| format!("cannot move the old skill aside: {error}"))?;
            match fs::rename(&temporary, &install_dir) {
                Ok(()) => {
                    let _ = fs::remove_dir_all(&backup);
                    Ok(())
                }
                Err(error) => {
                    let _ = fs::rename(&backup, existing);
                    Err(format!("cannot move the new skill into place: {error}"))
                }
            }
        } else {
            match fs::rename(&temporary, &install_dir) {
                Ok(()) => Ok(()),
                Err(error) => Err(format!("cannot move the skill into place: {error}")),
            }
        }
    })();
    if written.is_err() {
        let _ = fs::remove_dir_all(&temporary);
    }
    written
}

fn sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 0x0f) as usize] as char);
    }
    text
}

fn path_contains(directory: &Path) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|entry| entry == directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "sysemble-provision-{}-{id}-{tag}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn options(temp: &TempDir) -> ProvisionOptions {
        let app = temp.path().join("Sysemble.app");
        let macos = app.join("Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        let cli = macos.join("sysemble");
        fs::write(&cli, "#!/bin/sh\nexit 0\n").unwrap();
        let skill_source = temp.path().join("source/SKILL.md");
        fs::create_dir_all(skill_source.parent().unwrap()).unwrap();
        fs::write(
            &skill_source,
            b"---\nname: sysemble\n---\nRun `sysemble skill`.\n",
        )
        .unwrap();
        ProvisionOptions {
            user_home: temp.path().join("user"),
            app_bundle: app,
            cli_path: cli,
            install_link: true,
            skill_source,
            app_version: "0.0.1".to_string(),
        }
    }

    fn make_claude(options: &ProvisionOptions) {
        fs::create_dir_all(options.user_home.join(".claude")).unwrap();
    }

    fn temporary_skill(options: &ProvisionOptions, target: &SkillTarget) -> PathBuf {
        options
            .user_home
            .join(target.config_root)
            .join("skills")
            .join(format!(
                ".sysemble-tmp-{}-{}",
                std::process::id(),
                target.id
            ))
    }

    #[test]
    fn a_missing_link_is_created() {
        let temp = TempDir::new("link-create");
        let options = options(&temp);
        let view = run(&options);
        let link = view.cli_link.expect("link outcome");
        assert_eq!(link.status, LinkStatus::Created);
        assert_eq!(
            fs::read_link(link_path(&options)).unwrap(),
            options.cli_path
        );
        assert!(
            view.path_hint.is_some(),
            "PATH does not contain the test bin"
        );
    }

    #[test]
    fn a_link_that_a_package_makes_is_left_to_it() {
        let temp = TempDir::new("link-package");
        let mut options = options(&temp);
        options.install_link = false;
        make_claude(&options);
        let view = run(&options);
        assert_eq!(
            (view.cli_link, view.path_hint, view.error),
            (None, None, None)
        );
        assert!(!options.user_home.join(".local").exists());
        assert_eq!(view.skills[0].status, SkillStatus::Installed);
    }

    #[test]
    fn our_old_link_is_updated_even_when_broken() {
        let temp = TempDir::new("link-update");
        let options = options(&temp);
        let link = link_path(&options);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink("/Applications/Sysemble.app/Contents/MacOS/sysemble", &link).unwrap();
        let view = run(&options);
        assert_eq!(view.cli_link.unwrap().status, LinkStatus::Updated);
        assert_eq!(fs::read_link(&link).unwrap(), options.cli_path);
    }

    #[test]
    fn a_regular_file_is_not_touched() {
        let temp = TempDir::new("link-regular");
        let options = options(&temp);
        let link = link_path(&options);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        fs::write(&link, b"user script").unwrap();
        let view = run(&options);
        assert_eq!(view.cli_link.unwrap().status, LinkStatus::UserOwned);
        assert_eq!(fs::read(&link).unwrap(), b"user script");
    }

    #[test]
    fn a_link_to_somewhere_else_is_not_touched() {
        let temp = TempDir::new("link-other");
        let options = options(&temp);
        let link = link_path(&options);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink("/opt/other/sysemble", &link).unwrap();
        let view = run(&options);
        assert_eq!(view.cli_link.unwrap().status, LinkStatus::UserOwned);
        assert_eq!(
            fs::read_link(&link).unwrap(),
            PathBuf::from("/opt/other/sysemble")
        );
    }

    #[test]
    fn a_missing_claude_directory_creates_nothing() {
        let temp = TempDir::new("skill-no-claude");
        let options = options(&temp);
        let view = run(&options);
        assert_eq!(view.skills[0].status, SkillStatus::MissingParent);
        assert!(!options.user_home.join(".claude").exists());
    }

    #[test]
    fn installs_and_then_leaves_the_skill_alone() {
        let temp = TempDir::new("skill-install");
        let options = options(&temp);
        make_claude(&options);
        let view = run(&options);
        assert_eq!(view.skills[0].status, SkillStatus::Installed);
        let installed = options.user_home.join(".claude/skills/sysemble");
        let skill = installed.join("SKILL.md");
        let marker = installed.join(SKILL_MARKER);
        assert!(skill.is_file());
        assert!(marker.is_file());
        let modified = fs::metadata(&skill).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let second = run(&options);
        assert_eq!(second.skills[0].status, SkillStatus::Unchanged);
        assert_eq!(fs::metadata(&skill).unwrap().modified().unwrap(), modified);
    }

    #[test]
    fn our_old_skill_version_is_replaced() {
        let temp = TempDir::new("skill-update");
        let options = options(&temp);
        make_claude(&options);
        run(&options);
        let installed = options.user_home.join(".claude/skills/sysemble");
        let mut marker: SkillMarker =
            serde_json::from_str(&fs::read_to_string(installed.join(SKILL_MARKER)).unwrap())
                .unwrap();
        marker.version = "0.0.0".to_string();
        fs::write(
            installed.join(SKILL_MARKER),
            serde_json::to_vec(&marker).unwrap(),
        )
        .unwrap();
        let view = run(&options);
        assert_eq!(view.skills[0].status, SkillStatus::Updated);
        let version: SkillMarker =
            serde_json::from_str(&fs::read_to_string(installed.join(SKILL_MARKER)).unwrap())
                .unwrap();
        assert_eq!(version.version, "0.0.1");
    }

    #[test]
    fn a_user_owned_directory_is_left_alone() {
        let temp = TempDir::new("skill-user");
        let options = options(&temp);
        make_claude(&options);
        let installed = options.user_home.join(".claude/skills/sysemble");
        fs::create_dir_all(&installed).unwrap();
        fs::write(installed.join("SKILL.md"), b"mine").unwrap();
        let view = run(&options);
        assert_eq!(view.skills[0].status, SkillStatus::UserOwned);
        assert_eq!(fs::read(installed.join("SKILL.md")).unwrap(), b"mine");
    }

    #[test]
    fn a_failed_skill_publish_leaves_no_temporary_directory() {
        let temp = TempDir::new("skill-write-failure");
        let options = options(&temp);
        let target = &SKILL_TARGETS[0];
        fs::create_dir_all(options.user_home.join(target.config_root)).unwrap();
        let installed = options
            .user_home
            .join(target.config_root)
            .join(target.install_path);
        let temporary = temporary_skill(&options, target);

        fs::create_dir_all(&installed).unwrap();
        fs::write(installed.join("keep"), b"not ours").unwrap();
        assert!(publish_skill(&options, target, b"new skill", None).is_err());
        assert!(
            !temporary.exists(),
            "temporary skill directory was left behind"
        );
        assert!(installed.join("keep").is_file());

        assert!(publish_skill(
            &options,
            target,
            b"new skill",
            Some(&options.user_home.join("missing-old-skill"))
        )
        .is_err());
        assert!(
            !temporary.exists(),
            "temporary skill directory was left behind"
        );
    }
}
