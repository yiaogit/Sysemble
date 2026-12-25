//! `probe [--json] [--image-dir <dir>]`: whether this host can run a machine,
//! and if not, what is missing. A diagnostic, not a gate: it exits 0 whatever
//! it finds.

use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::error::HelperError;
use crate::sys::Programs;

const KVM: &str = "/dev/kvm";
const KVM_GET_API_VERSION: libc::c_ulong = 0xAE00;
/// The one version there has been since 2007; anything else is not KVM.
const KVM_API_VERSION: i32 = 12;

/// For all programs together: `doctor` waits two seconds for the whole probe.
const VERSION_TIMEOUT: Duration = Duration::from_millis(1200);

pub fn run(json: bool, image_dir: Option<&Path>) -> Result<i32, HelperError> {
    let report = Report::gather(
        Path::new(KVM),
        &Programs::find(),
        read_build_mode(image_dir),
    );
    let text = if json {
        format!("{:#}\n", report.to_json())
    } else {
        report.to_text()
    };
    crate::sys::write_ignoring_errors(libc::STDOUT_FILENO, text.as_bytes());
    Ok(0)
}

#[derive(Debug)]
struct Report {
    supported: bool,
    reason: String,
    arch: String,
    os: String,
    kernel: String,
    cpus: usize,
    /// QEMU, virtiofsd, passt.
    programs: [(&'static str, Option<Program>); 3],
    build_mode: BuildMode,
}

impl Report {
    fn gather(kvm: &Path, programs: &Programs, build_mode: BuildMode) -> Self {
        let (arch, kernel) = machine_and_kernel();
        let [qemu, virtiofsd, passt] =
            Program::ask([&programs.qemu, &programs.virtiofsd, &programs.passt]);
        let mut problems: Vec<String> = Vec::new();
        problems.extend(kvm_problem(kvm));
        if arch != "x86_64" {
            problems.push(format!(
                "host architecture is {arch}; the guest image is for x86_64 only."
            ));
        }
        problems.extend(program_problem(
            "QEMU (qemu-system-x86_64)",
            "SYSEMBLE_VM_QEMU",
            &qemu,
        ));
        problems.extend(program_problem(
            "virtiofsd",
            "SYSEMBLE_VM_VIRTIOFSD",
            &virtiofsd,
        ));
        let supported = problems.is_empty();
        if supported {
            problems.push("ok: KVM, QEMU and virtiofsd are usable.".into());
        }
        if let Some(problem) = program_problem("passt", "SYSEMBLE_VM_PASST", &passt) {
            problems.push(format!(
                "{problem} Only workspaces that may reach the network need it."
            ));
        }
        Self {
            supported,
            reason: problems.join(" "),
            arch,
            os: os_name(),
            kernel,
            cpus: std::thread::available_parallelism().map_or(1, usize::from),
            programs: [("qemu", qemu), ("virtiofsd", virtiofsd), ("passt", passt)],
            build_mode,
        }
    }

    /// The macOS helper's fields, with the values that make no difference here,
    /// and Linux's own.
    fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("supported".into(), json!(self.supported));
        object.insert("entitled".into(), json!(true));
        object.insert("arch".into(), json!(self.arch));
        object.insert("macos".into(), json!(""));
        object.insert("os".into(), json!(self.os));
        object.insert("kernel".into(), json!(self.kernel));
        object.insert("cpus".into(), json!(self.cpus));
        object.insert("rosetta".into(), json!("notSupported"));
        object.insert("reason".into(), json!(self.reason));
        for (name, program) in &self.programs {
            object.insert(
                (*name).into(),
                program.as_ref().map_or(Value::Null, |program| {
                    json!({
                        "path": program.path.to_string_lossy(),
                        "version": program.version.as_ref().ok(),
                    })
                }),
            );
        }
        if let Some(mode) = &self.build_mode.mode {
            object.insert("build_mode".into(), json!(mode));
        }
        if let Some(reason) = &self.build_mode.reason {
            object.insert("build_mode_reason".into(), json!(reason));
        }
        Value::Object(object)
    }

    fn to_text(&self) -> String {
        let mut lines = vec![
            "sysemble-vm probe".to_owned(),
            format!("  supported: {}", self.supported),
            "  entitled:  true".to_owned(),
            format!("  arch:      {}", self.arch),
            format!("  os:        {}", self.os),
            format!("  kernel:    {}", self.kernel),
            format!("  cpus:      {}", self.cpus),
            "  rosetta:   notSupported".to_owned(),
        ];
        for (name, program) in &self.programs {
            let found = match program {
                Some(program) => format!(
                    "{} ({})",
                    program.path.display(),
                    program.version.as_deref().unwrap_or("unknown version")
                ),
                None => "not found".to_owned(),
            };
            lines.push(format!("  {:<10} {found}", format!("{name}:")));
        }
        if let Some(mode) = &self.build_mode.mode {
            lines.push(format!("  build_mode: {mode}"));
        }
        lines.push(format!("  reason:    {}\n", self.reason));
        lines.join("\n")
    }
}

/// Why KVM cannot be used, in a full sentence.
fn kvm_problem(device: &Path) -> Option<String> {
    let name = device.display();
    let device = match File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(device)
    {
        Ok(device) => device,
        Err(error) => {
            let hint = match error.kind() {
                io::ErrorKind::NotFound => {
                    "virtualization may be off in the firmware, or the kvm module not loaded"
                }
                io::ErrorKind::PermissionDenied => {
                    "this user needs access to it, usually as a member of the group `kvm`"
                }
                _ => "KVM is needed to run a machine",
            };
            return Some(format!("cannot open {name}: {error}; {hint}."));
        }
    };
    // SAFETY: the request takes no argument.
    let version = unsafe { libc::ioctl(device.as_raw_fd(), KVM_GET_API_VERSION as _, 0) };
    if version < 0 {
        let error = io::Error::last_os_error();
        return Some(format!("{name} does not answer like KVM: {error}."));
    }
    (version != KVM_API_VERSION).then(|| {
        format!("{name} has KVM API version {version}; version {KVM_API_VERSION} is needed.")
    })
}

/// A program that was found, and what it said when asked for its version.
#[derive(Debug)]
struct Program {
    path: PathBuf,
    version: Result<String, NoVersion>,
}

#[derive(Debug)]
enum NoVersion {
    /// It does not run: a missing library, a wrong architecture.
    Broken(String),
    /// It did not answer in time. A first start from a cold disk can be slow,
    /// so this alone says nothing against it.
    Silent,
}

impl Program {
    /// Ask all of them at the same time.
    fn ask<const N: usize>(paths: [&Option<PathBuf>; N]) -> [Option<Self>; N] {
        let deadline = Instant::now() + VERSION_TIMEOUT;
        paths
            .map(|path| path.as_ref().map(|path| (path, Question::ask(path))))
            .map(|asked| {
                asked.map(|(path, question)| Self {
                    path: path.clone(),
                    version: question
                        .map_err(|error| NoVersion::Broken(error.to_string()))
                        .and_then(|question| question.answer(deadline)),
                })
            })
    }
}

struct Question {
    child: Child,
    /// In memory rather than a pipe, which could fill up or stay open.
    output: File,
}

impl Question {
    fn ask(path: &Path) -> io::Result<Self> {
        // SAFETY: the name is a C string and the descriptor is new.
        let output = unsafe {
            let fd = libc::memfd_create(c"version".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            File::from(OwnedFd::from_raw_fd(fd))
        };
        let child = Command::new(path)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output.try_clone()?)
            .spawn()?;
        Ok(Self { child, output })
    }

    fn answer(mut self, deadline: Instant) -> Result<String, NoVersion> {
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return Err(NoVersion::Silent);
                }
            }
        };
        let mut bytes = [0; 4096];
        let length = self.output.read_at(&mut bytes, 0).unwrap_or(0);
        understand(status, &String::from_utf8_lossy(&bytes[..length]))
    }
}

/// `QEMU emulator version 11.2.0`, `virtiofsd 1.15.0`, `passt 2026_12_04.…`:
/// the first word that begins with a digit, or else the whole line. The lines
/// below are about the licence, whose version is not the program's.
fn understand(status: ExitStatus, output: &str) -> Result<String, NoVersion> {
    let first = output.lines().next().unwrap_or_default().trim();
    if !status.success() {
        return Err(NoVersion::Broken(format!("{status}: {first}")));
    }
    let word = first
        .split_whitespace()
        .find(|word| word.starts_with(|first: char| first.is_ascii_digit()));
    Ok(word.unwrap_or(first).to_owned())
}

/// Why a program cannot be used, in a full sentence.
fn program_problem(name: &str, variable: &str, program: &Option<Program>) -> Option<String> {
    match program {
        None => Some(match std::env::var_os(variable) {
            Some(path) if !path.is_empty() => format!(
                "{name} was not found: {variable} names {}, which is not a program.",
                path.to_string_lossy()
            ),
            _ => format!("{name} was not found."),
        }),
        Some(Program {
            path,
            version: Err(NoVersion::Broken(problem)),
        }) => Some(format!(
            "{name} does not run: {}: {problem}.",
            path.display()
        )),
        Some(_) => None,
    }
}

/// `uname -m` and `uname -r`.
fn machine_and_kernel() -> (String, String) {
    // SAFETY: a `utsname` of zeros is valid, and uname ends its strings with 0.
    unsafe {
        let mut info: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut info) != 0 {
            return ("unknown".into(), "unknown".into());
        }
        let text = |field: &[libc::c_char]| {
            CStr::from_ptr(field.as_ptr())
                .to_string_lossy()
                .into_owned()
        };
        (text(&info.machine), text(&info.release))
    }
}

/// What the distribution calls itself, as `macos` is the version of macOS.
fn os_name() -> String {
    ["/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|path| pretty_name(&std::fs::read_to_string(path).ok()?))
        .unwrap_or_else(|| "Linux".into())
}

fn pretty_name(os_release: &str) -> Option<String> {
    os_release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map(|value| value.trim().trim_matches(['"', '\'']).to_owned())
        .filter(|name| !name.is_empty())
}

/// `guest.build_mode` of an image's `sysemble-vm.json`.
#[derive(Debug, Default, PartialEq, Eq)]
struct BuildMode {
    mode: Option<String>,
    /// Why there is none, only when the caller named the directory.
    reason: Option<String>,
}

/// From `--image-dir`, else `SYSEMBLE_VM_IMAGE_DIR`, else the development
/// tree's image, which may be missing without a word.
fn read_build_mode(image_dir: Option<&Path>) -> BuildMode {
    let named = image_dir.map(Path::to_owned).or_else(|| {
        std::env::var_os("SYSEMBLE_VM_IMAGE_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    });
    match named {
        Some(directory) => build_mode_in(&directory),
        None => BuildMode {
            reason: None,
            ..build_mode_in(Path::new("engine/vm/image/build"))
        },
    }
}

fn build_mode_in(directory: &Path) -> BuildMode {
    let path = directory.join("sysemble-vm.json");
    let problem = |what: String| BuildMode {
        mode: None,
        reason: Some(what),
    };
    let text = match std::fs::read(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return problem(format!("manifest not found: {}", path.display()))
        }
        Err(error) => return problem(format!("cannot read {}: {error}", path.display())),
    };
    let manifest: Value = match serde_json::from_slice(&text) {
        Ok(manifest) => manifest,
        Err(error) => return problem(format!("cannot read {}: {error}", path.display())),
    };
    match manifest["guest"]["build_mode"].as_str() {
        Some(mode) if !mode.is_empty() => BuildMode {
            mode: Some(mode.to_owned()),
            reason: None,
        },
        _ => problem(format!(
            "manifest has no guest.build_mode: {}",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;

    /// A program that runs `script`. A child writes the file: if this process
    /// had it open for writing while another test starts a child, running it
    /// could fail with "text file busy".
    fn program(directory: &TempDir, name: &str, script: &str) -> PathBuf {
        let path = directory.0.join(name);
        let status = Command::new("/bin/sh")
            .args([
                "-c",
                r#"printf '#!/bin/sh\n%s\n' "$2" >"$1" && chmod 755 "$1""#,
                "sh",
            ])
            .arg(&path)
            .arg(script)
            .status()
            .expect("a shell");
        assert!(status.success());
        path
    }

    fn version(program: &Option<Program>) -> &str {
        let program = program.as_ref().expect("a program");
        program.version.as_deref().expect("a version")
    }

    #[test]
    fn the_programs_versions_are_read() {
        let directory = TempDir::new("versions");
        let qemu = program(
            &directory,
            "qemu",
            "echo 'QEMU emulator version 10.0.2 (Debian 1:10.0.2+ds-2)'; echo Copyright 2003-2025",
        );
        let virtiofsd = program(&directory, "virtiofsd", "echo virtiofsd 1.15.0 >&2");
        let passt = program(
            &directory,
            "passt",
            "echo passt 2026_12_04.abc-1; echo Copyright",
        );
        let [qemu, virtiofsd, passt, none] =
            Program::ask([&Some(qemu), &Some(virtiofsd), &Some(passt), &None]);
        assert_eq!(version(&qemu), "10.0.2");
        assert_eq!(version(&virtiofsd), "1.15.0");
        assert_eq!(version(&passt), "2026_12_04.abc-1");
        assert!(none.is_none());

        // What passt built without a version really says.
        let unknown = program(
            &directory,
            "unknown",
            "echo passt unknown version; echo GNU General Public License, version 2 or later",
        );
        let [unknown] = Program::ask([&Some(unknown)]);
        assert_eq!(version(&unknown), "passt unknown version");
    }

    #[test]
    fn a_program_that_does_not_run_is_a_problem_and_a_slow_one_is_not() {
        let directory = TempDir::new("broken");
        let broken = program(&directory, "broken", "echo 'no such library' >&2; exit 127");
        let slow = program(&directory, "slow", "exec sleep 60");
        let begin = Instant::now();
        let [broken, slow, missing] = Program::ask([
            &Some(broken),
            &Some(slow),
            &Some(directory.0.join("missing")),
        ]);
        assert!(begin.elapsed() < Duration::from_secs(10));
        let variable = "SYSEMBLE_VM_TEST_NO_SUCH_VARIABLE";
        let problem = program_problem("virtiofsd", variable, &broken).expect("a problem");
        assert!(
            problem.starts_with("virtiofsd does not run: ") && problem.contains("no such library"),
            "{problem}"
        );
        assert_eq!(program_problem("QEMU", variable, &slow), None);
        assert!(program_problem("QEMU", variable, &missing).is_some());
        assert_eq!(
            program_problem("QEMU", variable, &None).as_deref(),
            Some("QEMU was not found.")
        );
    }

    #[test]
    fn a_missing_kvm_and_missing_programs_are_all_named() {
        let directory = TempDir::new("no-kvm");
        let report = Report::gather(
            &directory.0.join("kvm"),
            &Programs::default(),
            BuildMode::default(),
        );
        assert!(!report.supported);
        for word in ["/kvm", "QEMU", "virtiofsd", "passt"] {
            assert!(report.reason.contains(word), "{word}: {}", report.reason);
        }
        let value = report.to_json();
        // What `doctor` reads.
        assert_eq!(value["supported"], false);
        assert_eq!(value["entitled"], true);
        assert_eq!(value["reason"], report.reason);
        assert_eq!(value["rosetta"], "notSupported");
        assert_eq!(value["macos"], "");
        assert_eq!(value["qemu"], Value::Null);
        assert_eq!(value.get("build_mode"), None);
        assert!(value["cpus"].as_u64().is_some_and(|cpus| cpus > 0));
        for field in ["arch", "os", "kernel"] {
            assert!(value[field].as_str().is_some_and(|text| !text.is_empty()));
        }
        assert!(report.to_text().contains("  passt:     not found\n"));
    }

    #[test]
    fn a_device_that_is_not_kvm_is_told_apart() {
        let problem = kvm_problem(Path::new("/dev/null")).expect("a problem");
        assert!(problem.contains("does not answer like KVM"), "{problem}");
    }

    #[test]
    fn a_found_program_shows_its_path_and_version() {
        let directory = TempDir::new("found");
        let qemu = program(&directory, "qemu", "echo QEMU emulator version 11.2.0");
        let report = Report::gather(
            Path::new("/dev/null"),
            &Programs {
                qemu: Some(qemu.clone()),
                ..Programs::default()
            },
            BuildMode {
                mode: Some("engine-in-vm".into()),
                reason: None,
            },
        );
        let value = report.to_json();
        assert_eq!(
            value["qemu"],
            json!({"path": qemu.to_str().expect("text"), "version": "11.2.0"})
        );
        assert_eq!(value["build_mode"], "engine-in-vm");
        assert!(!report.reason.contains("QEMU (qemu"), "{}", report.reason);
        assert!(report.to_text().contains("(11.2.0)"));
    }

    #[test]
    fn the_name_of_the_distribution_is_unquoted() {
        assert_eq!(
            pretty_name("NAME=x\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n").as_deref(),
            Some("Debian GNU/Linux 13 (trixie)")
        );
        assert_eq!(
            pretty_name("PRETTY_NAME=CachyOS").as_deref(),
            Some("CachyOS")
        );
        assert_eq!(pretty_name("NAME=x\nPRETTY_NAME=\n"), None);
    }

    #[test]
    fn the_build_mode_comes_from_the_images_manifest() {
        let directory = TempDir::new("manifest");
        let path = directory.0.join("sysemble-vm.json");
        let reason = |mode: BuildMode| {
            assert_eq!(mode.mode, None);
            mode.reason.expect("a reason")
        };
        assert!(reason(build_mode_in(&directory.0)).starts_with("manifest not found: "));
        std::fs::write(&path, "{").expect("a manifest");
        assert!(reason(build_mode_in(&directory.0)).starts_with("cannot read "));
        for text in [
            "{}",
            "[]",
            r#"{"guest":{"build_mode":""}}"#,
            r#"{"guest":{"build_mode":1}}"#,
        ] {
            std::fs::write(&path, text).expect("a manifest");
            assert!(reason(build_mode_in(&directory.0)).starts_with("manifest has no"));
        }
        std::fs::write(&path, r#"{"guest":{"build_mode":"engine-in-vm"}}"#).expect("a manifest");
        assert_eq!(
            build_mode_in(&directory.0),
            BuildMode {
                mode: Some("engine-in-vm".into()),
                reason: None
            }
        );
    }
}
