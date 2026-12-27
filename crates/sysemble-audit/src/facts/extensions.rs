//! Extensions that are laid over `/usr`, `/opt` and `/etc` when the system
//! starts: `systemd-sysext(8)`, as it is in systemd 255. What the disk has in
//! these places is not all that the running system finds there.

use std::collections::{BTreeMap, BTreeSet};

use super::kernel_line::versions;
use super::mounts::Mount;
use super::startup::systemd::environment;
use super::startup::{Started, Startup};
use crate::text::{listed, shown};
use crate::tree::{join, name, tell, Later, Tree};

struct Kind {
    program: &'static str,
    /// Where they lie. Of those with one name the first counts, also when it is
    /// an empty directory.
    places: &'static [&'static str],
    /// What they are laid over.
    over: &'static [&'static str],
    /// The directory in each that says which system it is for.
    release: &'static str,
    /// The key that has to be the same as the system's own.
    level: &'static str,
    options: &'static [&'static str],
}

const KINDS: &[Kind] = &[
    Kind {
        program: "systemd-sysext",
        places: &["/etc/extensions", "/run/extensions", "/var/lib/extensions"],
        over: &["/usr", "/opt"],
        release: "usr/lib/extension-release.d",
        level: "SYSEXT_LEVEL",
        options: &["ro", "nodev"],
    },
    Kind {
        program: "systemd-confext",
        places: &[
            "/run/confexts",
            "/var/lib/confexts",
            "/usr/local/lib/confexts",
            "/usr/lib/confexts",
        ],
        over: &["/etc"],
        release: "etc/extension-release.d",
        level: "CONFEXT_LEVEL",
        options: &["ro", "nodev", "nosuid", "noexec"],
    },
];

/// The fields of an `os-release`, or of the file in an extension that is
/// written like one.
struct Release(Vec<(Vec<u8>, Vec<u8>)>);

impl Release {
    fn get(&self, key: &str) -> Option<&[u8]> {
        let mut own = self.0.iter().rev();
        let value = own.find(|(its, _)| its == key.as_bytes());
        value
            .map(|(_, value)| &value[..])
            .filter(|value| !value.is_empty())
    }
}

/// Everything that is laid over a place at the start, as an overlay with the
/// place itself as its lowest layer.
pub(super) fn laid_over(tree: &Tree, startup: &Startup, unseen: &mut Vec<String>) -> Vec<Mount> {
    let mut found = Vec::new();
    let machine = startup
        .first
        .runs
        .as_deref()
        .and_then(|path| machine_of(tree, path));
    for kind in KINDS {
        let merges = |one: &&Started| {
            let program = one.words.first().map(|word| name(word));
            let does = |verb: &[u8]| one.words.iter().any(|word| word == verb);
            program == Some(kind.program.as_bytes()) && (does(b"refresh") || does(b"merge"))
        };
        let mut started = startup
            .started
            .iter()
            .filter(|one| one.when.on_the_way_up());
        let Some(by) = started.find(merges) else {
            continue;
        };
        let every = by.words.iter().any(|word| word == b"--force");
        let mut layers = kind.extensions(tree, machine, every, unseen);
        // The latest one is the first layer.
        layers.sort_by(|a, b| versions(&b.0, &a.0));
        for place in kind.over {
            let own: Vec<Vec<u8>> = layers
                .iter()
                .map(|(_, directory)| [&directory[..], place.as_bytes()].concat())
                .filter(|path| tree.directory(path).is_some())
                .collect();
            if own.is_empty() {
                continue;
            }
            let layers = [own.join(&b':'), place.as_bytes().to_vec()].join(&b':');
            let mut options: Vec<Vec<u8>> = kind
                .options
                .iter()
                .map(|one| one.as_bytes().to_vec())
                .collect();
            options.push([b"lowerdir=", &layers[..]].concat());
            found.push(Mount {
                source: kind.program.as_bytes().to_vec(),
                at: place.as_bytes().to_vec(),
                kind: b"overlay".to_vec(),
                options,
                by: by.by.clone(),
                ..Mount::default()
            });
        }
    }
    found
}

/// Extensions that are images are not looked into: why not everything is seen
/// that the system has once it has started, and what lies under one then.
pub(crate) fn images(tree: &Tree) -> (Vec<String>, BTreeMap<Vec<u8>, Later>) {
    let (mut unseen, mut under) = (Vec::new(), BTreeMap::new());
    for kind in KINDS {
        let wanted = ["/etc", "/usr/lib"].iter().any(|place| {
            let pattern = format!("{place}/systemd/system/*.wants/{}.service", kind.program);
            !tree.glob(pattern.as_bytes(), &mut unseen).is_empty()
        });
        let places = kind.places.iter().map(|place| place.as_bytes());
        let kept =
            places.flat_map(|place| tree.list(place).into_iter().map(|one| join(place, &one)));
        for one in kept.filter(|path| wanted && path.ends_with(b".raw")) {
            if !tree.stat(&one).is_some_and(|(_, meta)| meta.is_file()) {
                continue;
            }
            let by = shown(&one);
            unseen.push(format!(
                "`{by}` is laid over {} when the system starts; it is an image, and what is in it \
                 was not looked at",
                listed(kind.over, 2)
            ));
            // Programs that are hidden below another one are still those that
            // were looked at; settings are read as they are then.
            for place in kind.over.iter().filter(|place| **place == "/etc") {
                let why = format!("lies under `{by}` once the system has started");
                let (by, then) = (by.clone(), None);
                under.insert(place.as_bytes().to_vec(), Later { why, by, then });
            }
        }
    }
    (unseen, under)
}

/// What systemd calls the processor a program is for.
fn machine_of(tree: &Tree, program: &[u8]) -> Option<&'static str> {
    let mut head = [0; 20];
    tree.open(program).ok()?.read_exact_at(&mut head, 0).ok()?;
    let little = head[5] == 1;
    let number = [head[18], head[19]];
    Some(
        match (
            little,
            u16::from_le_bytes(number),
            u16::from_be_bytes(number),
        ) {
            _ if !head.starts_with(crate::elf::MAGIC) => return None,
            (true, 62, _) => "x86-64",
            (true, 3, _) => "x86",
            (true, 183, _) => "arm64",
            (true, 40, _) => "arm",
            (true, 243, _) => "riscv64",
            (true, 258, _) => "loongarch64",
            (true, 21, _) => "ppc64-le",
            (false, _, 21) => "ppc64",
            (false, _, 22) => "s390x",
            _ => return None,
        },
    )
}

impl Kind {
    /// The names of those that are taken, and where each really is.
    fn extensions(
        &self,
        tree: &Tree,
        machine: Option<&str>,
        every: bool,
        unseen: &mut Vec<String>,
    ) -> Vec<(String, Vec<u8>)> {
        let mut found = Vec::new();
        let mut names: BTreeSet<Vec<u8>> = BTreeSet::new();
        for place in self.places {
            for entry in tree.list(place.as_bytes()) {
                let path = join(place.as_bytes(), &entry);
                let Some((real, meta)) = tree.stat(&path) else {
                    continue;
                };
                if meta.is_file() {
                    let Some(name) = entry.strip_suffix(b".raw") else {
                        continue;
                    };
                    // Another one of this name counts no more; `images` says it.
                    names.insert(name.to_vec());
                } else if meta.is_directory() && names.insert(entry.clone()) {
                    match self.is_for_this_system(tree, &entry, &real, machine, every) {
                        Ok(true) => found.push((shown(&entry), real)),
                        Ok(false) => {}
                        Err(why) => tell(unseen, format!("`{}` {why}", shown(&path))),
                    }
                }
            }
        }
        found
    }

    /// One that says it is for another system is left out, and one that does
    /// not say it.
    fn is_for_this_system(
        &self,
        tree: &Tree,
        called: &[u8],
        directory: &[u8],
        machine: Option<&str>,
        every: bool,
    ) -> Result<bool, String> {
        let release = |path: &[u8]| -> Option<Release> {
            let bytes = tree.says(path, 1024 * 1024, &mut Vec::new())?;
            Some(Release(environment(&bytes)))
        };
        let file = [b"extension-release.", called].concat();
        let own = join(&join(directory, self.release.as_bytes()), &file);
        let Some(own) = release(&own) else {
            let place = join(directory, self.release.as_bytes());
            let others = tree.list(&place);
            // With a mark beside the file another name is good, too.
            return match others
                .iter()
                .any(|name| name.starts_with(b"extension-release."))
            {
                true => Err(format!(
                    "is only laid over the system when `{}` says that its name does not matter, \
                     which was not looked at",
                    shown(&place)
                )),
                false => Ok(false),
            };
        };
        if every {
            return Ok(true);
        }
        let host = release(b"/etc/os-release").or_else(|| release(b"/usr/lib/os-release"));
        let host = host.unwrap_or(Release(Vec::new()));
        if let Some(scope) = own.get("SYSEXT_SCOPE").or(own.get("CONFEXT_SCOPE")) {
            if !scope
                .split(u8::is_ascii_whitespace)
                .any(|one| one == b"system")
            {
                return Ok(false);
            }
        }
        if let (Some(its), Some(machine)) = (own.get("ARCHITECTURE"), machine) {
            if its != b"_any" && its != machine.as_bytes() {
                return Ok(false);
            }
        }
        if own.get("ID") == Some(b"_any") {
            return Ok(true);
        }
        if own.get("ID").is_none() || own.get("ID") != host.get("ID") {
            return Ok(false);
        }
        // A system without versions takes every one.
        let key = match own.get(self.level).is_some() && host.get(self.level).is_some() {
            true => self.level,
            false => "VERSION_ID",
        };
        Ok(host.get(key).is_none() || own.get(key) == host.get(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::mounts::Mounts;
    use crate::little::Little;

    const HOST: &str = "ID=any\nVERSION_ID=7\n";

    /// A system that lays its extensions over itself when it starts.
    fn system() -> Little {
        let little = Little::new();
        little
            .file("/usr/lib/systemd/systemd", 0o755, "")
            .link("/sbin/init", "/usr/lib/systemd/systemd")
            .file("/etc/os-release", 0o644, HOST)
            .file("/usr/bin/tool", 0o755, "")
            .dir("/opt", 0o755)
            .file(
                "/usr/lib/systemd/system/default.target",
                0o644,
                "[Unit]\nWants=basic.target\n",
            )
            .file(
                "/usr/lib/systemd/system/basic.target",
                0o644,
                "[Unit]\nWants=sysinit.target\n",
            )
            .file(
                "/usr/lib/systemd/system/sysinit.target",
                0o644,
                "[Unit]\nDescription=x\n",
            );
        for kind in ["sysext", "confext"] {
            let unit = format!("/usr/lib/systemd/system/systemd-{kind}.service");
            let line = format!(
                "[Unit]\nDefaultDependencies=no\n[Service]\nExecStart=systemd-{kind} refresh\n"
            );
            little.file(&unit, 0o644, line).link(
                &format!("/etc/systemd/system/sysinit.target.wants/systemd-{kind}.service"),
                &unit,
            );
        }
        little
    }

    fn extension(little: &Little, path: &str, release: &str, has: &str) {
        let name = path.rsplit('/').next().unwrap();
        let top = if path.contains("confext") {
            "etc"
        } else {
            "usr/lib"
        };
        little
            .file(
                &format!("{path}/{top}/extension-release.d/extension-release.{name}"),
                0o644,
                release,
            )
            .file(&format!("{path}/{has}"), 0o755, "");
    }

    fn told(little: &Little) -> (Vec<String>, Vec<String>) {
        let mounts = Mounts::read(&little.tree, &Startup::read(&little.tree));
        let line =
            |mount: &Mount| format!("{} {}", shown(&mount.at), shown(&mount.options.join(&b',')));
        (mounts.mounts.iter().map(line).collect(), mounts.unseen)
    }

    #[test]
    fn extensions_are_laid_over_the_system() {
        let little = system();
        assert_eq!(told(&little), (vec![], vec![]));
        extension(&little, "/var/lib/extensions/a-9", HOST, "usr/bin/tool");
        extension(
            &little,
            "/var/lib/extensions/a-10",
            "ID=_any\n",
            "usr/bin/tool",
        );
        extension(&little, "/opt/kept", HOST, "opt/more");
        little.file(
            "/opt/kept/usr/lib/extension-release.d/extension-release.b",
            0o644,
            HOST,
        );
        little.link("/etc/extensions/b", "/opt/kept");
        extension(&little, "/var/lib/confexts/c", HOST, "etc/ssh/sshd_config");
        // The latest one is the first layer, and the system itself the last.
        let (mounts, unseen) = told(&little);
        assert_eq!(
            mounts,
            [
                "/usr ro,nodev,lowerdir=/opt/kept/usr:/var/lib/extensions/a-10/usr:/var/lib/extensions/a-9/usr:/usr",
                "/opt ro,nodev,lowerdir=/opt/kept/opt:/opt",
                "/etc ro,nodev,nosuid,noexec,lowerdir=/var/lib/confexts/c/etc:/etc",
            ]
        );
        assert!(unseen.is_empty(), "{unseen:?}");
        // Without the service they are only files.
        little.remove("/etc/systemd/system/sysinit.target.wants");
        assert_eq!(told(&little), (vec![], vec![]));
    }

    #[test]
    fn what_is_for_another_system_is_left_out() {
        for (release, taken) in [
            (HOST, true),
            ("ID=_any\n", true),
            ("ID=other\nVERSION_ID=7\n", false),
            ("ID=any\nVERSION_ID=8\n", false),
            ("ID=any\n", false),
            // The level counts only when both have one.
            ("ID=any\nVERSION_ID=7\nSYSEXT_LEVEL=2\n", true),
            (
                "ID=any\nVERSION_ID=7\nSYSEXT_SCOPE=\"initrd portable\"\n",
                false,
            ),
            ("ID=any\nVERSION_ID=7\nARCHITECTURE=_any\n", true),
        ] {
            let little = system();
            extension(&little, "/var/lib/extensions/a", release, "usr/bin/tool");
            assert_eq!(told(&little).0.len(), usize::from(taken), "{release}");
        }
        // An empty directory of the same name in the first place hides one.
        let little = system();
        extension(&little, "/var/lib/extensions/a", HOST, "usr/bin/tool");
        little.dir("/etc/extensions/a", 0o755);
        assert_eq!(told(&little), (vec![], vec![]));
    }

    #[test]
    fn an_image_among_them_is_said() {
        let little = system();
        little.file("/var/lib/extensions/a.raw", 0o644, "x");
        assert_eq!(told(&little), (vec![], vec![]));
        let (unseen, under) = images(&little.tree);
        assert!(
            unseen[0].contains("`/var/lib/extensions/a.raw` is laid over `/usr` and `/opt`"),
            "{unseen:?}"
        );
        assert!(under.is_empty());
        little.file("/var/lib/confexts/b.raw", 0o644, "x");
        let (unseen, under) = images(&little.tree);
        assert_eq!((unseen.len(), under.len()), (2, 1));
        assert!(under.contains_key(&b"/etc"[..]));
    }
}
