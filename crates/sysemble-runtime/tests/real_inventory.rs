//! The software inventory (design 0036) of real systems, each in a container,
//! beside what the system's own tools say in another way than the inventory
//! asks: the same packages, no more and no fewer.
//!
//! `#[ignore]`: it needs podman, or what `SYSEMBLE_CONTAINERS` names, and the
//! network, and loads some hundred megabytes. `-- --ignored --nocapture`
//! prints what was found.
#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::process::{Command, Output, Stdio};

use sysemble_runtime::check::bench::Asked;
use sysemble_runtime::inventory::{take, Taken};

/// What one command may answer; the rest is dropped and counted.
const ANSWER_MAX: usize = 64 * 1024;

fn engine() -> Command {
    Command::new(std::env::var_os("SYSEMBLE_CONTAINERS").unwrap_or_else(|| "podman".into()))
}

struct System {
    image: &'static str,
    id: String,
}

impl System {
    fn start(image: &'static str) -> Self {
        let run = engine()
            .args(["run", "--detach", "--rm", "--init", image, "sleep", "7200"])
            .stderr(Stdio::inherit())
            .output()
            .expect("podman");
        assert!(run.status.success(), "{image} does not start");
        let id = String::from_utf8(run.stdout).unwrap().trim().to_string();
        Self { image, id }
    }

    fn run(&self, command: &str) -> Output {
        engine()
            .args(["exec", &self.id, "sh", "-c", command])
            .output()
            .expect("podman")
    }

    /// The lines a command prints, which has to succeed.
    fn lines(&self, command: &str) -> Vec<String> {
        let output = self.run(command);
        assert!(
            output.status.success(),
            "{}: {command}: {}",
            self.image,
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout).unwrap();
        text.lines().map(str::to_string).collect()
    }

    fn inventory(&self) -> Taken {
        let ask = |command: &str, _| {
            let mut output = self.run(command);
            let dropped = output.stdout.len().saturating_sub(ANSWER_MAX);
            output.stdout.truncate(ANSWER_MAX);
            Ok(Asked {
                exit_code: output.status.code().unwrap_or(-1),
                stdout: output.stdout,
                stdout_dropped: dropped as u64,
            })
        };
        take(&ask, &|| true).unwrap_or_else(|why| panic!("{}: {why:?}", self.image))
    }

    /// Take the inventory and hold it against `others`: each a name for the
    /// tool, what it lists, and how one of our packages is written there.
    fn check(&self, when: &str, manager: &str, others: &[(&str, Vec<String>, Written)]) -> Taken {
        let taken = self.inventory();
        assert_eq!(
            taken.document,
            self.inventory().document,
            "not the same twice"
        );
        assert_eq!(taken.sources.len(), 1, "{:?}", taken.sources);
        let source = &taken.sources[0];
        assert_eq!(source.name, manager);
        assert_eq!(source.packages as usize, taken.packages.len());
        assert_eq!(taken.components as usize, taken.packages.len());
        let listed = taken
            .raw
            .iter()
            .find(|(name, _)| *name == format!("{manager}.txt"))
            .unwrap();
        println!(
            "{} ({}), {when}: {manager} {} packages, {} left out, {} bytes listed",
            self.image,
            taken.os.as_deref().unwrap_or("no name"),
            source.packages,
            source.left_out,
            listed.1.len()
        );
        for (tool, lines, written) in others {
            let theirs: BTreeSet<&str> = lines.iter().map(String::as_str).collect();
            let ours: Vec<String> = taken.packages.iter().map(written).collect();
            let ours: BTreeSet<&str> = ours.iter().map(String::as_str).collect();
            let missing: Vec<_> = theirs.difference(&ours).collect();
            let extra: Vec<_> = ours.difference(&theirs).collect();
            println!(
                "   {tool}: {} lines, {} different ones; missing here {}, only here {}",
                lines.len(),
                theirs.len(),
                missing.len(),
                extra.len()
            );
            assert!(missing.is_empty(), "{tool} has {missing:?}");
            assert!(extra.is_empty(), "{tool} does not have {extra:?}");
            assert_eq!(lines.len(), taken.packages.len(), "{tool}: how many");
        }
        taken
    }
}

type Written = fn(&sysemble_runtime::inventory::parse::Package) -> String;

impl Drop for System {
    fn drop(&mut self) {
        let _ = engine()
            .args(["rm", "--force", "--time", "0", &self.id])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn after_the_epoch(version: &str) -> &str {
    version.split_once(':').map_or(version, |(_, rest)| rest)
}

fn fedora(system: &System, when: &str) -> Taken {
    // Keys are kept beside the packages and are none.
    let keys = system.lines("rpm -qa gpg-pubkey").len();
    let rpm = system.lines("rpm -qa | grep -v '^gpg-pubkey-' || true");
    let dnf = system.lines(
        "dnf -q --cacheonly repoquery --installed --qf '%{name} %{epoch}:%{version}-%{release} %{arch}\\n' \
         | grep -v '^gpg-pubkey ' | grep . || true",
    );
    let taken = system.check(
        when,
        "rpm",
        &[
            ("rpm -qa", rpm, |one| {
                let arch = one.arch.as_deref().unwrap();
                format!("{}-{}.{arch}", one.name, after_the_epoch(&one.version))
            }),
            ("dnf repoquery", dnf, |one| {
                let (epoch, version) = one.version.split_once(':').unwrap_or(("0", &one.version));
                let arch = one.arch.as_deref().unwrap();
                format!("{} {epoch}:{version} {arch}", one.name)
            }),
        ],
    );
    assert_eq!(taken.sources[0].left_out as usize, keys, "the keys");
    taken
}

#[test]
#[ignore = "needs podman and the network"]
fn fedora_with_epochs_keys_and_a_list_of_several_pages() {
    let system = System::start("docker.io/library/fedora:43");
    fedora(&system, "as it comes");
    // Many small packages, for a list that one answer cannot hold; NetworkManager
    // and its like have an epoch.
    system.lines(
        "dnf -y -q --setopt=install_weak_deps=False install NetworkManager vim-enhanced openssl >/dev/null 2>&1 \
         && dnf -y -q --setopt=install_weak_deps=False install --skip-broken 'rust-a*-devel' 'rust-b*-devel' >/dev/null 2>&1",
    );
    let taken = fedora(&system, "with many more");
    assert!(taken.raw.iter().any(|(_, list)| list.len() > 48_000));
    assert!(taken
        .packages
        .iter()
        .any(|one| one.name == "NetworkManager" && one.version.starts_with("1:")));
    system.lines("dnf -y -q remove vim-enhanced >/dev/null 2>&1");
    let taken = fedora(&system, "after one was removed");
    assert!(!taken.packages.iter().any(|one| one.name == "vim-enhanced"));
}

fn arch(system: &System, when: &str) -> Taken {
    // The directory of the local database, without the program.
    let local = system.lines("cd /var/lib/pacman/local && ls -d */ | tr -d /");
    let explicit = system.lines("pacman -Qi | sed -n 's/^Name  *: //p'");
    system.check(
        when,
        "pacman",
        &[
            ("the local database", local, |one| {
                format!("{}-{}", one.name, one.version)
            }),
            ("pacman -Qi", explicit, |one| one.name.clone()),
        ],
    )
}

#[test]
#[ignore = "needs podman and the network"]
fn arch_linux() {
    let system = System::start("docker.io/library/archlinux:latest");
    arch(&system, "as it comes");
    system.lines("pacman -Syu --noconfirm base-devel git vim python-pytest >/dev/null 2>&1");
    let taken = arch(&system, "with more");
    assert!(taken.packages.iter().any(|one| one.version.contains(':')));
    system.lines("pacman -Rs --noconfirm vim >/dev/null 2>&1");
    let taken = arch(&system, "after one was removed");
    assert!(!taken.packages.iter().any(|one| one.name == "vim"));
}

fn alpine(system: &System, when: &str) -> Taken {
    let list = system
        .lines("apk list --installed 2>/dev/null | sed 's/^\\([^ ]*\\) \\([^ ]*\\) .*/\\1 \\2/'");
    let info = system.lines("apk info -v 2>/dev/null");
    system.check(
        when,
        "apk",
        &[
            ("apk list --installed", list, |one| {
                format!(
                    "{}-{} {}",
                    one.name,
                    one.version,
                    one.arch.as_deref().unwrap()
                )
            }),
            ("apk info -v", info, |one| {
                format!("{}-{}", one.name, one.version)
            }),
        ],
    )
}

fn alpine_of(image: &'static str) {
    let system = System::start(image);
    alpine(&system, "as it comes");
    system.lines("apk update -q && apk add -q build-base git vim python3");
    let taken = alpine(&system, "with more");
    assert!(taken.packages.iter().any(|one| one.name == "vim"));
    system.lines("apk del -q vim");
    let taken = alpine(&system, "after one was removed");
    assert!(!taken.packages.iter().any(|one| one.name == "vim"));
    // Many small packages, for a list that one answer cannot hold. In
    // portions: one that does not go with another takes its portion with it.
    system.lines(
        "apk search -q doc | grep -e '-doc$' | sort -u | head -n 2500 \
         | xargs -n 40 apk add -q >/dev/null 2>&1; true",
    );
    let taken = alpine(&system, "with many more");
    assert!(taken.raw.iter().any(|(_, list)| list.len() > 48_000));
}

#[test]
#[ignore = "needs podman and the network"]
fn alpine_linux() {
    alpine_of("docker.io/library/alpine:3.23");
}

/// Where the next release is made, and where its database may lie elsewhere.
#[test]
#[ignore = "needs podman and the network"]
fn alpine_linux_edge() {
    alpine_of("docker.io/library/alpine:edge");
}
