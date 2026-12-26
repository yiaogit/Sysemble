//! The answers of each package manager, the file made of them, and the
//! queries themselves, run by this host's shell on a small system in a
//! directory with stand-in package managers.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};
use sysemble_api::{ApiError, SbomPackage};

use super::cyclonedx::{document, purl};
use super::diff::{compare, Listed};
use super::parse::{apk, dpkg, os_release, pacman, rpm, OsRelease};
use super::*;

const DEBIAN: &str = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"12\"\nID=debian\nHOME_URL=\"https://www.debian.org/\"\n";

fn names(packages: &[Package]) -> Vec<(&str, &str, Option<&str>)> {
    packages
        .iter()
        .map(|one| (one.name.as_str(), one.version.as_str(), one.arch.as_deref()))
        .collect()
}

#[test]
fn dpkg_with_epochs_foreign_architectures_and_what_was_removed() {
    let found = dpkg(
        b"libstdc++6\t12.2.0-14+deb12u1\tarm64\tinstall ok installed\n\
libc6\t2.36-9\tarmhf\tinstall ok installed\n\
libc6\t2.36-9\tarm64\thold ok installed\n\
vim-tiny\t2:9.0.1378-2~bpo+1\tarm64\tinstall ok installed\n\
tzdata\t2024a-0+deb12u1\tall\tinstall ok triggers-pending\n\
broken\t1.0\tall\tinstall reinstreq half-installed\n\
telnetd\t0.17+2.4-2\tarm64\tdeinstall ok config-files\n\
awk\t\t\tunknown ok not-installed\n",
    )
    .unwrap();
    assert_eq!(found.left_out, 2);
    assert_eq!(
        names(&found.packages),
        [
            ("libstdc++6", "12.2.0-14+deb12u1", Some("arm64")),
            ("libc6", "2.36-9", Some("armhf")),
            ("libc6", "2.36-9", Some("arm64")),
            ("vim-tiny", "2:9.0.1378-2~bpo+1", Some("arm64")),
            ("tzdata", "2024a-0+deb12u1", Some("all")),
            ("broken", "1.0", Some("all")),
        ]
    );
    let url = |at: usize| purl(Some("debian"), &found.packages[at]);
    assert_eq!(
        url(0),
        "pkg:deb/debian/libstdc%2B%2B6@12.2.0-14%2Bdeb12u1?arch=arm64"
    );
    assert_eq!(
        url(3),
        "pkg:deb/debian/vim-tiny@2:9.0.1378-2~bpo%2B1?arch=arm64"
    );
}

#[test]
fn rpm_with_epochs_old_kernels_and_the_keys_beside_them() {
    let found = rpm(b"kernel-core\t(none)\t6.8.5-301.fc40\taarch64\n\
kernel-core\t(none)\t6.9.7-200.fc40\taarch64\n\
openssl-libs\t1\t3.2.1-2.fc40\taarch64\n\
NetworkManager\t1\t1.46.0-2.fc40\taarch64\n\
zero\t0\t1-1\tnoarch\n\
fonts\t(none)\t1^20240101gitabc-1\tnoarch\n\
gpg-pubkey\t(none)\ta15b79cc-63d04c2c\t(none)\n")
    .unwrap();
    assert_eq!(found.left_out, 1);
    assert_eq!(
        names(&found.packages)[2..5],
        [
            ("openssl-libs", "1:3.2.1-2.fc40", Some("aarch64")),
            ("NetworkManager", "1:1.46.0-2.fc40", Some("aarch64")),
            ("zero", "1-1", Some("noarch")),
        ]
    );
    let url = |at: usize| purl(Some("fedora"), &found.packages[at]);
    assert_eq!(
        url(3),
        "pkg:rpm/fedora/NetworkManager@1.46.0-2.fc40?arch=aarch64&epoch=1"
    );
    assert_eq!(url(4), "pkg:rpm/fedora/zero@1-1?arch=noarch");
    assert_eq!(
        url(5),
        "pkg:rpm/fedora/fonts@1%5E20240101gitabc-1?arch=noarch"
    );
}

#[test]
fn pacman_and_apk() {
    let found = pacman(b"lib32-gcc-libs 14.1.1+r58+gfc9fb69ad62-1\nneovim 1:0.10.0-1\n").unwrap();
    assert_eq!(found.left_out, 0);
    assert_eq!(names(&found.packages)[1], ("neovim", "1:0.10.0-1", None));
    assert_eq!(
        purl(Some("arch"), &found.packages[0]),
        "pkg:alpm/arch/lib32-gcc-libs@14.1.1%2Br58%2Bgfc9fb69ad62-1"
    );

    // The last package without a blank line after it; a name with a dash
    // and digits, which cannot be told apart in `apk info -v`.
    let found = apk(b"P:musl\nV:1.2.5-r0\nA:aarch64\n\nP:.build-deps\nV:20240601.120000\n\nP:gtk-3-x\nV:3.24_p1-r2\nA:noarch\n").unwrap();
    assert_eq!(
        names(&found.packages),
        [
            ("musl", "1.2.5-r0", Some("aarch64")),
            (".build-deps", "20240601.120000", None),
            ("gtk-3-x", "3.24_p1-r2", Some("noarch")),
        ]
    );
    assert_eq!(
        purl(Some("alpine"), &found.packages[2]),
        "pkg:apk/alpine/gtk-3-x@3.24_p1-r2?arch=noarch"
    );
}

#[test]
fn a_line_that_is_not_understood_is_never_passed_over() {
    type Parse = fn(&[u8]) -> Result<parse::Found, String>;
    let cases: [(Parse, &[u8]); 9] = [
        (dpkg, b"a\t1\tall\tinstall ok installed\nwarning: odd\n"),
        (dpkg, b"a\t\tall\tinstall ok installed\n"),
        (dpkg, b"a\t1\tall\tinstalled\n"),
        (rpm, b"a\tepoch\t1-1\tnoarch\n"),
        (rpm, b"a b\t(none)\t1-1\tnoarch\n"),
        (pacman, b"error: could not open database\n"),
        (apk, b"P:a\n\n"),
        (apk, b"P:a\nP:b\nV:1\n"),
        (pacman, b"a \xff\xfe\n"),
    ];
    for (parse, bytes) in cases {
        let said = parse(bytes);
        assert!(said.is_err(), "{}", String::from_utf8_lossy(bytes));
    }
    // Nothing at all is not an error here; that it is no inventory is said
    // elsewhere.
    for parse in [dpkg, rpm, pacman, apk] {
        assert_eq!(parse(b"").unwrap(), parse::Found::default());
    }
}

#[test]
fn os_release_with_every_kind_of_quotes() {
    let read = os_release(b"# a comment\n\nID='opensuse-leap'\nVERSION_ID=\"15.6\"\nPRETTY_NAME=\"The \\\"best\\\" \\$one\"\nID_LIKE=suse opensuse\nnonsense\n");
    assert_eq!(read.id.as_deref(), Some("opensuse-leap"));
    assert_eq!(read.version_id.as_deref(), Some("15.6"));
    assert_eq!(read.shown(), "The \"best\" $one");
    // A rolling release has no version.
    let arch = os_release(b"ID=arch\nBUILD_ID=rolling\nVERSION_ID=\"\"\n");
    assert_eq!(arch.version_id, None);
    assert_eq!(arch.shown(), "arch");
}

fn package(name: &str, version: &str) -> Package {
    Package {
        kind: "deb",
        name: name.to_string(),
        version: version.to_string(),
        epoch: None,
        arch: Some("arm64".to_string()),
    }
}

#[test]
fn the_same_packages_give_the_same_bytes() {
    let os = os_release(DEBIAN.as_bytes());
    let packages = [package("zsh", "5.9-4"), package("adduser", "3.134")];
    let (bytes, count) = document(Some(&os), &packages);
    assert_eq!(count, 2);
    // The whole of it, so that no build of this program writes another.
    let expected = r#"{
  "bomFormat": "CycloneDX",
  "specVersion": "1.5",
  "serialNumber": "SERIAL",
  "version": 1,
  "metadata": {
    "tools": {
      "components": [
        {
          "type": "application",
          "name": "sysemble"
        }
      ]
    },
    "component": {
      "type": "operating-system",
      "bom-ref": "operating-system",
      "name": "debian",
      "version": "12",
      "description": "Debian GNU/Linux 12 (bookworm)"
    },
    "properties": [
      {
        "name": "sysemble:statement",
        "value": "STATEMENT"
      }
    ]
  },
  "components": [
    {
      "type": "library",
      "bom-ref": "pkg:deb/debian/adduser@3.134?arch=arm64",
      "name": "adduser",
      "version": "3.134",
      "purl": "pkg:deb/debian/adduser@3.134?arch=arm64"
    },
    {
      "type": "library",
      "bom-ref": "pkg:deb/debian/zsh@5.9-4?arch=arm64",
      "name": "zsh",
      "version": "5.9-4",
      "purl": "pkg:deb/debian/zsh@5.9-4?arch=arm64"
    }
  ],
  "compositions": [
    {
      "aggregate": "incomplete",
      "assemblies": [
        "operating-system"
      ]
    }
  ]
}
"#
    .replace("STATEMENT", sysemble_api::SBOM_STATEMENT);
    let text = String::from_utf8(bytes.clone()).unwrap();
    let read: Value = serde_json::from_str(&text).unwrap();
    let serial = read["serialNumber"].as_str().unwrap().to_string();
    assert_eq!(text, expected.replace("SERIAL", &serial));
    let groups: Vec<&str> = serial
        .strip_prefix("urn:uuid:")
        .unwrap()
        .split('-')
        .collect();
    assert_eq!(
        groups.iter().map(|group| group.len()).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12]
    );
    assert!(groups
        .concat()
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));

    // In another order, and with one listed twice: the same.
    let again = [
        packages[1].clone(),
        packages[0].clone(),
        packages[1].clone(),
    ];
    assert_eq!(document(Some(&os), &again), (bytes, 2));
    // Another version, or another system: another serial number.
    for (os, packages) in [
        (
            os.clone(),
            vec![package("zsh", "5.9-5"), packages[1].clone()],
        ),
        (OsRelease::default(), packages.to_vec()),
    ] {
        let (other, _) = document(Some(&os), &packages);
        let other: Value = serde_json::from_slice(&other).unwrap();
        assert_ne!(other["serialNumber"], serial.as_str());
    }
    // Without an os-release no distribution is made up.
    let (nameless, _) = document(None, &packages);
    let nameless: Value = serde_json::from_slice(&nameless).unwrap();
    assert_eq!(nameless["metadata"]["component"]["name"], "linux");
    assert_eq!(
        nameless["components"][0]["purl"],
        "pkg:deb/adduser@3.134?arch=arm64"
    );
}

/// Writes an inventory for each package manager into the directory named by
/// `SYSEMBLE_SBOM_SAMPLES`, for `tools/check-sbom-schema.py` to hold against
/// CycloneDX's own schema.
#[test]
#[ignore = "writes files for tools/check-sbom-schema.py"]
fn samples_for_the_schema() {
    let place = PathBuf::from(std::env::var_os("SYSEMBLE_SBOM_SAMPLES").expect("a directory"));
    let write = |name: &str, os: Option<&str>, packages: &[Package]| {
        let os = os.map(|text| os_release(text.as_bytes()));
        let (bytes, _) = document(os.as_ref(), packages);
        fs::write(place.join(format!("{name}.json")), bytes).unwrap();
    };
    let debian = dpkg(
        b"libstdc++6\t12.2.0-14+deb12u1\tarm64\tinstall ok installed\n\
libc6\t2.36-9\tarmhf\tinstall ok installed\n\
libc6\t2.36-9\tarm64\thold ok installed\n\
vim-tiny\t2:9.0.1378-2~bpo+1\tarm64\tinstall ok installed\n\
tzdata\t2024a-0+deb12u1\tall\tinstall ok triggers-pending\n",
    )
    .unwrap()
    .packages;
    write("debian", Some(DEBIAN), &debian);
    write("without-os-release", None, &debian);
    write("without-packages", Some(DEBIAN), &[]);
    let fedora = rpm(b"kernel-core\t(none)\t6.8.5-301.fc40\taarch64\n\
kernel-core\t(none)\t6.9.7-200.fc40\taarch64\n\
openssl-libs\t1\t3.2.1-2.fc40\taarch64\n\
fonts\t(none)\t1^20240101gitabc-1\tnoarch\n")
    .unwrap()
    .packages;
    write("fedora", Some("ID=fedora\nVERSION_ID=40\n"), &fedora);
    let arch = pacman(b"lib32-gcc-libs 14.1.1+r58+gfc9fb69ad62-1\nneovim 1:0.10.0-1\n")
        .unwrap()
        .packages;
    // No version: a rolling release.
    write("arch", Some("ID=arch\nPRETTY_NAME=\"Arch Linux\"\n"), &arch);
    let alpine = apk(b"P:musl\nV:1.2.5-r0\nA:aarch64\n\nP:.build-deps\nV:20240601.120000\n")
        .unwrap()
        .packages;
    write("alpine", Some("ID=alpine\nVERSION_ID=3.20.1\n"), &alpine);
}

#[test]
fn expectations_are_about_whole_names() {
    let packages = [
        package("openssh-server", "1:9.2"),
        package("linux-image", "6.1"),
        package("linux-image", "6.5"),
    ];
    let unmet = |expect: Value| {
        let step: SbomStep = serde_json::from_value(json!({ "expect": expect })).unwrap();
        super::unmet(&step, &packages)
    };
    assert!(super::unmet(&SbomStep::default(), &packages).is_empty());
    assert!(
        unmet(json!({"absent": ["openssh", "telnetd"], "present": ["openssh-server"]})).is_empty()
    );
    assert_eq!(
        unmet(json!({"absent": ["linux-image", "telnetd"], "present": ["auditd", "linux-image"]})),
        [
            "linux-image is installed (6.1, 6.5)",
            "auditd is not installed"
        ]
    );
}

fn listed(name: &str, version: &str, kind: &str, arch: &str) -> Listed {
    Listed {
        name: name.to_string(),
        version: version.to_string(),
        purl: format!("pkg:{kind}/debian/{name}@{version}?arch={arch}"),
    }
}

#[test]
fn a_difference_tells_changes_from_what_came_and_went() {
    let base = [
        listed("openssl", "3.0.11", "deb", "arm64"),
        listed("libc6", "2.36", "deb", "arm64"),
        listed("libc6", "2.36", "deb", "armhf"),
        listed("telnetd", "0.17", "deb", "arm64"),
        listed("kernel", "6.1", "deb", "arm64"),
        listed("kernel", "6.2", "deb", "arm64"),
        listed("tool", "1", "deb", "arm64"),
    ];
    let head = [
        listed("openssl", "3.0.15", "deb", "arm64"),
        listed("libc6", "2.36", "deb", "arm64"),
        listed("libc6", "2.37", "deb", "armhf"),
        listed("nftables", "1.0", "deb", "arm64"),
        listed("kernel", "6.2", "deb", "arm64"),
        listed("kernel", "6.3", "deb", "arm64"),
        listed("kernel", "6.4", "deb", "arm64"),
        listed("tool", "1", "rpm", "arm64"),
    ];
    let found = compare(&base, &head);
    assert_eq!(found.same, 2);
    let changed: Vec<_> = found
        .changed
        .iter()
        .map(|one| {
            (
                one.name.as_str(),
                one.from.as_str(),
                one.to.as_str(),
                one.arch.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        changed,
        [
            ("libc6", "2.36", "2.37", Some("armhf")),
            ("openssl", "3.0.11", "3.0.15", Some("arm64")),
        ]
    );
    let versions = |list: &[SbomPackage]| -> Vec<String> {
        list.iter()
            .map(|one| format!("{} {}", one.name, one.version))
            .collect()
    };
    assert_eq!(
        versions(&found.added),
        ["kernel 6.3", "kernel 6.4", "nftables 1.0", "tool 1"]
    );
    assert_eq!(
        versions(&found.removed),
        ["kernel 6.1", "telnetd 0.17", "tool 1"]
    );
    // The other way round, the other way round.
    let back = compare(&head, &base);
    assert_eq!((back.added, back.removed), (found.removed, found.added));
    let same = compare(&base, &base);
    assert_eq!((same.same, same.changed.len()), (7, 0));
    assert!(same.added.is_empty() && same.removed.is_empty());
}

#[test]
fn the_queries_are_fixed_and_fit_everywhere_they_have_to_pass() {
    let commands = commands();
    assert_eq!(commands.len(), 1 + MANAGERS.len() * PAGES_MAX);
    let distinct: std::collections::BTreeSet<&String> = commands.iter().collect();
    assert_eq!(distinct.len(), commands.len());
    assert_eq!(super::commands(), commands);
    for command in &commands {
        assert!(!command.contains('\n') && command.len() < 4096, "{command}");
        // One word for `/bin/sh -c`, whatever the login shell is.
        assert_eq!(command.matches('\'').count(), 2, "{command}");
        assert!(!command.contains('@'), "{command}");
        // Nothing is written anywhere.
        let rest = command.replace("2>&1", "").replace(">/dev/null", "");
        assert!(!rest.contains('>'), "{command}");
    }
    let largest = PAGE_BYTES as u64 + 1024;
    assert!(largest < crate::target::driver::OUTPUT_MAX);
}

/// A system in a directory: databases that are only looked for, and
/// programs that print what they are told.
struct Small {
    dir: PathBuf,
    asked: RefCell<Vec<String>>,
}

impl Drop for Small {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn this_machines(tool: &str) -> PathBuf {
    ["/usr/bin", "/bin"]
        .iter()
        .map(|dir| PathBuf::from(dir).join(tool))
        .find(|path| path.exists())
        .unwrap()
}

impl Small {
    fn new() -> Small {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sysemble-inventory-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        let small = Small {
            dir,
            asked: RefCell::default(),
        };
        // Of this machine only the tools the queries are made of: it may have
        // a package manager itself, with a database of its own.
        fs::create_dir_all(small.dir.join("bin")).unwrap();
        for tool in ["cat", "head", "sed", "tail", "tr", "wc"] {
            symlink(this_machines(tool), small.dir.join("bin").join(tool)).unwrap();
        }
        // macOS has the same program under another name.
        small.program(
            "sha256sum",
            "for p in /usr/bin/sha256sum /bin/sha256sum; do [ -x $p ] && exec $p; done; exec /usr/bin/shasum -a 256",
        );
        small
    }

    fn file(&self, path: &str, text: &str) {
        let path = self.dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn program(&self, name: &str, script: &str) {
        self.file(&format!("bin/{name}"), &format!("#!/bin/sh\n{script}\n"));
        fs::set_permissions(
            self.dir.join("bin").join(name),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }

    fn take(&self) -> Result<Taken, NotTaken> {
        let dir = self.dir.to_str().unwrap();
        let place = Place {
            root: dir.to_string(),
            path: format!("{dir}/bin"),
        };
        take_at(
            &place,
            &|command, _| {
                self.asked.borrow_mut().push(command.to_string());
                let ran = Command::new("/bin/sh")
                    .args(["-c", command])
                    .env("PATH", format!("{dir}/bin"))
                    .output()
                    .unwrap();
                Ok(Asked {
                    exit_code: ran.status.code().unwrap_or(-1),
                    // What a login shell may say before the command.
                    stdout: [b"Welcome!\n".to_vec(), ran.stdout].concat(),
                    stdout_dropped: 0,
                })
            },
            &|| true,
        )
    }

    fn unusable(&self) -> String {
        match self.take() {
            Err(NotTaken::Unusable(why)) => why,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_shell_asks_every_package_manager_that_keeps_a_database() {
    let small = Small::new();
    small.file("etc/os-release", DEBIAN);
    small.file("var/lib/dpkg/status", "Package: x\n");
    // It writes what the query's format makes of one package.
    small.program(
        "dpkg-query",
        r#"[ "$1 $2" = "-W -f" ] || exit 9
printf "$(printf '%s' "$3" | sed -e 's/\${Package}/bash/' -e 's/\${Version}/5.2-1/' -e 's/\${Architecture}/arm64/' -e 's/\${Status}/install ok installed/')""#,
    );
    small.file("usr/lib/sysimage/rpm/Packages.db", "x");
    small.program(
        "rpm",
        r#"[ "$1" = --eval ] && exit 0
[ "$1 $2" = "-qa --qf" ] || exit 9
printf "$(printf '%s' "$3" | sed -e 's/%{NAME}/zlib/' -e 's/%{EPOCH}/(none)/' -e 's/%{VERSION}-%{RELEASE}/1.3-1/' -e 's/%{ARCH}/aarch64/')""#,
    );
    small.file("var/lib/pacman/local/ALPM_DB_VERSION", "9\n");
    small.program("pacman", r#"[ "$*" = -Q ] && echo "zstd 1.5.6-1""#);
    small.file(
        "lib/apk/db/installed",
        "C:Q1abc=\nP:musl\nV:1.2.5-r0\nA:aarch64\nS:1\nT:P:not a name\nF:lib\nR:x\n\n",
    );
    let taken = small.take().unwrap();
    let names: Vec<(&str, &str)> = taken
        .packages
        .iter()
        .map(|one| (one.kind, one.name.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("deb", "bash"),
            ("rpm", "zlib"),
            ("alpm", "zstd"),
            ("apk", "musl")
        ]
    );
    assert_eq!(taken.components, 4);
    assert_eq!(taken.os.as_deref(), Some("Debian GNU/Linux 12 (bookworm)"));
    let sources: Vec<(&str, u32)> = taken
        .sources
        .iter()
        .map(|one| (one.name.as_str(), one.packages))
        .collect();
    assert_eq!(
        sources,
        [("dpkg", 1), ("rpm", 1), ("pacman", 1), ("apk", 1)]
    );
    let raw: Vec<&str> = taken.raw.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        raw,
        ["os-release", "dpkg.txt", "rpm.txt", "pacman.txt", "apk.txt"]
    );
    for (source, (_, text)) in taken.sources.iter().zip(&taken.raw[1..]) {
        assert_eq!(source.output_sha256, sha256_hex(text));
    }
    // One survey, one page each; and asked again, the same file.
    assert_eq!(small.asked.borrow().len(), 5);
    assert_eq!(small.take().unwrap().document, taken.document);
}

#[test]
fn a_long_list_comes_in_pages_and_counts_only_when_it_is_whole() {
    let small = Small::new();
    small.file("usr/lib/os-release", "ID=arch\n");
    small.file("var/lib/pacman/local/ALPM_DB_VERSION", "9\n");
    let count = 5_000;
    let list: String = (0..count)
        .map(|n| format!("package-number-{n} 1.{n}-1\n"))
        .collect();
    assert!(list.len() > 2 * PAGE_BYTES);
    small.file("list", &list);
    let cat = format!("cat {}/list", small.dir.display());
    small.program("pacman", &cat);
    let taken = small.take().unwrap();
    assert_eq!(taken.components, count);
    assert_eq!(taken.raw[1].1, list.as_bytes());
    assert!(small.asked.borrow().len() > 3);

    // It changes between the pages: what it lists is another thing each
    // time it is asked.
    small.program(
        "pacman",
        &format!(
            "{cat}; echo x >>{0}/n; echo \"n $(wc -l <{0}/n | tr -d \" \")\"",
            small.dir.display()
        ),
    );
    assert!(small.unusable().contains("changed while it was being read"));
}

#[test]
fn what_is_not_a_whole_answer_is_no_inventory() {
    // No package manager.
    let small = Small::new();
    small.file("etc/os-release", "ID=buildroot\n");
    let why = small.unusable();
    assert!(
        why.contains("no package manager that is known (dpkg, rpm, pacman, apk)"),
        "{why}"
    );
    // A database that nothing here can read, beside one that is read.
    small.file("lib/apk/db/installed", "P:musl\nV:1.2.5-r0\n\n");
    assert_eq!(small.take().unwrap().components, 1);
    small.file("var/lib/pacman/local/ALPM_DB_VERSION", "9\n");
    let why = small.unusable();
    assert!(why.contains("database of pacman and no pacman"), "{why}");
    // A program that fails, after it has listed something.
    small.program("pacman", "echo 'a 1-1'; echo 'cannot go on' >&2; exit 3");
    assert!(small.unusable().contains("pacman -Q ended with exit 3"));
    // One that lists nothing beside one that does: recorded as such.
    small.program("pacman", "true");
    let taken = small.take().unwrap();
    assert_eq!(
        (taken.sources[0].packages, taken.sources[1].packages),
        (0, 1)
    );
    // And alone, it is no inventory.
    fs::remove_file(small.dir.join("lib/apk/db/installed")).unwrap();
    assert!(small.unusable().contains("lists no installed package"));
}

#[test]
fn a_failure_on_the_way_in_and_a_cancel_are_told_apart() {
    let refused = take(
        &|_, _| Err(Refusal::from(ApiError::internal("no way"))),
        &|| true,
    );
    assert!(matches!(refused, Err(NotTaken::Refused(_))));
    let cancelled = take(&|_, _| panic!("asked"), &|| false);
    assert!(matches!(cancelled, Err(NotTaken::Cancelled)));
    // Cut off, or not run at all.
    let printed = |stdout: &[u8], dropped| {
        let stdout = stdout.to_vec();
        match take(
            &move |_, _| {
                Ok(Asked {
                    exit_code: 127,
                    stdout: stdout.clone(),
                    stdout_dropped: dropped,
                })
            },
            &|| true,
        ) {
            Err(NotTaken::Unusable(why)) => why,
            other => panic!("{other:?}"),
        }
    };
    assert!(printed(b"", 0).contains("did not run in this system (exit 127)"));
    assert!(printed(b"sysemble-inventory-begin\n", 5).contains("more than can be taken"));
    assert!(printed(
        b"sysemble-inventory-begin\nsysemble-inventory-no-sha256sum\n",
        0
    )
    .contains("no sha256sum"));
    assert!(printed(b"sysemble-inventory-begin\nos-release absent\n", 0).contains("cannot be read"));
}

#[test]
fn the_stand_in_for_a_system_answers_like_one() {
    let long: String = (0..4_000)
        .map(|n| format!("p{n}\t1.{n}\tarm64\tinstall ok installed\n"))
        .collect();
    let answers = fake::answers(Some(DEBIAN), &[("dpkg", &long)]);
    let taken = take(
        &|command, _| {
            let (_, stdout) = answers.iter().find(|(one, _)| one == command).unwrap();
            Ok(Asked {
                exit_code: 0,
                stdout: stdout.clone(),
                stdout_dropped: 0,
            })
        },
        &|| true,
    )
    .unwrap();
    assert_eq!(taken.components, 4_000);
}

/// The queries as a target gets them, on a host that is itself a system
/// with a package manager; elsewhere there is nothing to ask.
#[test]
fn this_hosts_own_package_manager_is_read_when_it_has_one() {
    if !std::path::Path::new("/var/lib/dpkg/status").exists() {
        eprintln!("skipped: no dpkg on this host");
        return;
    }
    let taken = take(
        &|command, _| {
            let ran = Command::new("/bin/sh")
                .args(["-c", command])
                .output()
                .unwrap();
            Ok(Asked {
                exit_code: ran.status.code().unwrap_or(-1),
                stdout: ran.stdout,
                stdout_dropped: 0,
            })
        },
        &|| true,
    )
    .unwrap();
    assert!(taken.packages.iter().any(|one| one.name == "dpkg"));
    let source = &taken.sources[0];
    assert_eq!(source.name, "dpkg");
    assert_eq!(
        taken.raw[1].1.iter().filter(|byte| **byte == b'\n').count() as u32,
        source.packages + source.left_out
    );
}
