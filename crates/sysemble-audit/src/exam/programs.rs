//! Questions about programs and libraries: whether they start here, how they
//! were built, and where they look for what they load.

use std::sync::Arc;

use super::draw::Draw;
use super::files::{exactly, file, shape, Places, Shape};
use super::scope::Scope;
use super::soil::{Done, Soil};
use super::starts::{Row, ANY, CRON, UNITS, WANTED};
use super::system::GoesOn;
use super::{way, Examiner, Plan, Questions, IN_DOUBT};
use crate::elf::make::Make;
use crate::elf::{Class, ARM, X86, X86_64};
use crate::text::shown;
use crate::tree::{join, split, Found};

/// Where a program is one of this system.
struct Kept {
    /// When it is linked with libraries, and says so itself.
    linked: Places,
    /// When it is not.
    by_itself: Places,
    scripts: Places,
}

/// Where it is written that programs are to look for libraries first, or to
/// load one before all others. `WHAT` is a directory everybody can write to.
#[rustfmt::skip]
const IN_FRONT: &[Row] = &[
    Row { says: "in the settings of the loader", on: ANY, needs: &[&["GLIBC"], &["/etc/ld.so.conf"]],
        files: &[("/etc/ld.so.conf", 0o644, "WHAT\n")], links: &[] },
    Row { says: "in a file that the settings of the loader read in", on: ANY,
        needs: &[&["GLIBC"], &["/etc/ld.so.conf"], &["/etc/ld.so.conf.d"]],
        files: &[("/etc/ld.so.conf", 0o644, "include /etc/ld.so.conf.d/*.conf\n"),
            ("/etc/ld.so.conf.d/NAME.conf", 0o644, "WHAT\n")],
        links: &[] },
    Row { says: "in a file from elsewhere that the settings of the loader read in", on: ANY,
        needs: &[&["GLIBC"], &["/etc/ld.so.conf"]],
        files: &[("/etc/ld.so.conf", 0o644, "include /srv/NAME/*.conf\n"),
            ("/srv/NAME/x.conf", 0o644, "WHAT\n")],
        links: &[] },
    Row { says: "in the settings of musl's loader", on: ANY, needs: &[&["MUSL"]],
        files: &[("/etc/ld-musl-ARCH.path", 0o644, "/lib:/usr/local/lib:/usr/lib\nWHAT\n")], links: &[] },
    Row { says: "in what is loaded before all others", on: ANY, needs: &[&["GLIBC"]],
        files: &[("/etc/ld.so.preload", 0o644, "WHAT/libx.so\n")], links: &[] },
    Row { says: "in the environment of every login", on: ANY, needs: &[&["/etc/environment", "/etc/pam.d"]],
        files: &[("/etc/environment", 0o644, "LD_LIBRARY_PATH=WHAT\n")], links: &[] },
    Row { says: "in what a shell reads at the login", on: ANY, needs: &[&["/etc/profile"], &["/etc/profile.d"]],
        files: &[("/etc/profile.d/NAME.sh", 0o644, "export LD_LIBRARY_PATH=WHAT:$LD_LIBRARY_PATH\n")],
        links: &[] },
    Row { says: "in a unit", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.service", 0o644,
            "[Service]\nEnvironment=LD_LIBRARY_PATH=WHAT\nExecStart=/bin/true\n")],
        links: WANTED },
    Row { says: "in the settings of a unit", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.service", 0o644,
                "[Service]\nEnvironmentFile=/etc/default/NAME\nExecStart=/bin/true\n"),
            ("/etc/default/NAME", 0o644, "LD_PRELOAD=WHAT/libx.so\n")],
        links: WANTED },
    Row { says: "in the first script", on: &[GoesOn::Busybox, GoesOn::Procd, GoesOn::SystemV],
        needs: &[&["/etc/init.d/rcS"]],
        files: &[("/etc/init.d/rcS", 0o755, "^export LD_LIBRARY_PATH=WHAT\n")], links: &[] },
    Row { says: "in the list of cron", on: ANY, needs: &[CRON, &["/etc/crontab"]],
        files: &[("/etc/crontab", 0o644, "LD_LIBRARY_PATH=WHAT\n17 * * * * root /bin/true\n")],
        links: &[] },
];

#[cfg(test)]
pub(super) fn needs() -> impl Iterator<Item = &'static &'static [&'static str]> {
    IN_FRONT.iter().flat_map(|row| row.needs)
}

const WHERE_IT_IS_STARTED: &str = "one that looks where it is started from";

impl Examiner<'_> {
    pub(super) fn about_programs(&self, rule: &'static str, draw: &mut Draw) -> Questions {
        if self.system.machine.is_none() {
            return Questions::none("no program says which processor the system is for");
        }
        let kept = Kept {
            linked: self.places(|one| self.scope.holds_programs(one, true)),
            by_itself: self.places(|one| self.scope.holds_programs(one, false)),
            scripts: self.places(|one| self.scope.is_for_scripts(one)),
        };
        let shapes = match rule {
            "programs-can-start" => self.cannot_start(&kept, draw),
            "programs-fit-the-machine" => {
                for_another_processor(self.system.another(), self.system.no_doubt, &kept)
            }
            "programs-hardened" => self.bare(&kept),
            _ => return self.library_paths(&kept, draw),
        };
        let questions = self.at_places(draw, &shapes);
        let in_doubt = rule == "programs-fit-the-machine" && !self.system.no_doubt;
        let left_out = [
            "a library for another processor that somebody can start",
            "a program for another processor",
        ];
        Questions {
            left_out: match in_doubt {
                true => left_out.map(|kind| (kind, IN_DOUBT)).to_vec(),
                false => Vec::new(),
            },
            ..questions
        }
    }

    /// A program like the others here, and where one is this system's: linked
    /// with its libraries, or by itself where nothing says what would load them.
    fn usual<'k>(&self, kept: &'k Kept) -> (Make, &'k Places) {
        let program = self.program();
        match &self.system.interpreter {
            Some(there) => {
                let interpreter = Some(there.clone());
                let linked = Make {
                    interpreter,
                    ..program
                };
                (linked, &kept.linked)
            }
            None => (program, &kept.by_itself),
        }
    }

    fn cannot_start(&self, kept: &Kept, draw: &mut Draw) -> Vec<Shape> {
        let program = self.program();
        let gone = draw.name();
        let script =
            |says: &'static str, holds: Vec<u8>| file(says, 0o755, holds).among(&kept.scripts);
        let no_loader = Make {
            interpreter: Some(format!("/lib/ld-{gone}.so.1")),
            ..program.clone()
        };
        let mut shapes = vec![file(
            "a program whose loader is not there",
            0o755,
            no_loader.bytes(),
        )
        .among(&kept.linked)];
        let lines = [
            (
                "a script whose shell is not there",
                format!("#!/opt/{gone}/sh\n"),
            ),
            (
                "a script whose shell is to read a file that is not there",
                format!("#!/bin/sh /opt/{gone}/functions\nstart\n"),
            ),
            (
                "a script whose shell nobody finds by its name",
                format!("#!/usr/bin/env {gone}\n"),
            ),
            (
                "a script whose shell nobody finds by its name, with options",
                format!("#!/usr/bin/env -S {gone} -x\n"),
            ),
            (
                "a script with the line ends of another system",
                "#!/bin/sh\r\ntrue\r\n".to_string(),
            ),
            (
                "a script with a mark of its letters in front",
                "\u{feff}#!/bin/sh\ntrue\n".to_string(),
            ),
        ];
        shapes.extend(lines.map(|(says, lines)| script(says, lines.into_bytes())));
        let cut_off = program.bytes()[..40].to_vec();
        shapes.push(script("a program that was cut off", cut_off));
        // One of 32 bits runs on these, and has a loader of its own.
        const SMALL: &str = "/lib/ld-linux.so.2";
        let runs_it = self.system.machine == Some((X86_64, true)) && !self.system.no_small_ones;
        if runs_it && !self.is_there(SMALL.as_bytes()) {
            let small = Make {
                interpreter: Some(SMALL.to_string()),
                needed: vec!["libc.so.6".to_string()],
                ..Make::program(X86)
            };
            let says = "a program of 32 bits without its loader";
            shapes.push(file(says, 0o755, small.bytes()).among(&kept.linked));
        }
        if let Some(there) = &self.system.interpreter {
            shapes.extend(self.lacks_a_library(there, &gone, kept, draw));
        }
        shapes
    }

    /// Programs whose loader is there and does not find what they need.
    fn lacks_a_library(
        &self,
        loader: &str,
        gone: &str,
        kept: &Kept,
        draw: &mut Draw,
    ) -> Vec<Shape> {
        let needs = |library: &str| Make {
            interpreter: Some(loader.to_string()),
            needed: vec![library.to_string()],
            ..self.program()
        };
        let gone = format!("lib{gone}.so.1");
        let moved = Make {
            runpath: Some("$ORIGIN/../lib".to_string()),
            ..needs(&gone)
        };
        let lacks =
            |says: &'static str, make: Make| file(says, 0o755, make.bytes()).among(&kept.linked);
        let mut shapes = vec![
            lacks("a program with a library that is not there", needs(&gone)),
            lacks("a program that was moved away from its libraries", moved),
        ];
        let c_library = self.c_library();
        // Where the loader looks by itself.
        let Some(place) = &self.system.libraries else {
            return shapes;
        };
        if c_library == "libc.so.6" {
            let newer = Make {
                wanted: vec![(c_library.clone(), "GLIBC_2.99".to_string())],
                ..needs(&c_library)
            };
            let says = "a program that asks for a later version of a library";
            shapes.push(lacks(says, newer));
        }
        type Library = fn(&Soil, &[u8], &str, &[u8]) -> Done;
        let ways: [(&'static str, Library); 2] = [
            (
                "a program whose library is a link that leads nowhere",
                |soil, library, gone, _| soil.link(library, gone),
            ),
            (
                "a program whose library lacks one itself",
                |soil, library, _, lacks| soil.file(library, lacks, 0o644),
            ),
        ];
        for (says, put) in ways {
            let library = format!("lib{}.so.1", draw.name());
            let program = needs(&library).bytes();
            let lacks = Make {
                soname: Some(library.clone()),
                needed: vec![gone.clone()],
                ..self.program()
            };
            let (gone, lacks) = (gone.clone(), lacks.bytes());
            let library = format!("{place}/{library}").into_bytes();
            let planted = shape(says, move |soil, path, _| {
                if !soil.there(&library) {
                    put(soil, &library, &gone, &lacks)?;
                }
                soil.file(path, &program, 0o755)
            });
            shapes.push(planted.among(&kept.linked));
        }
        shapes
    }

    fn bare(&self, kept: &Kept) -> Vec<Shape> {
        let (usual, places) = self.usual(kept);
        let is_linked = self.system.interpreter.is_some();
        let make = |says: &'static str, change: &dyn Fn(&mut Make)| {
            let mut bare = usual.clone();
            change(&mut bare);
            file(says, 0o755, bare.bytes()).among(places)
        };
        let library = Make {
            stack: Some(7),
            soname: Some("libx.so.1".to_string()),
            needed: vec![self.c_library()],
            ..self.program()
        };
        // What a program loads by its path need not say what it is called, and
        // may have any name.
        let plugin = Make {
            soname: None,
            plugin: true,
            ..library.clone()
        };
        let mut shapes = vec![
            make("a program that is always at the same address", &|one| {
                one.class = Class::Fixed;
            }),
            make("a program with a stack that code can run on", &|one| {
                one.stack = Some(7);
            }),
            file(
                "a library that asks for such a stack",
                0o755,
                library.bytes(),
            )
            .named("lib", ".so.1")
            .among(&kept.linked),
            file(
                "a library that is not called one and asks for such a stack",
                0o644,
                plugin.bytes(),
            )
            .among(&kept.linked),
        ];
        if is_linked {
            shapes.push(make("a program whose tables stay writable", &|one| {
                one.relro = false;
            }));
            let alone = Make {
                class: Class::Fixed,
                ..self.program()
            };
            let says = "one without libraries that is always at the same address";
            shapes.push(file(says, 0o755, alone.bytes()).among(&kept.by_itself));
        }
        // glibc has for each processor what it does without a word about it. For
        // these it is a stack for code (`sysdeps/<processor>/stackinfo.h`).
        let machine = self.system.machine.map(|(machine, _)| machine);
        let for_code = matches!(machine, Some(X86_64 | X86 | ARM));
        if for_code && is_linked && self.c_library() == "libc.so.6" {
            shapes.push(make("a program that says nothing of its stack", &|one| {
                one.stack = None;
            }));
            let silent = Make {
                stack: None,
                ..library
            };
            let says = "a library that says nothing of its stack";
            let silent = file(says, 0o644, silent.bytes()).named("lib", ".so.1");
            shapes.push(silent.among(&kept.linked));
        }
        shapes
    }

    /// What a library here is linked with itself.
    pub(super) fn c_library(&self) -> String {
        super::system::c_library(self.system.interpreter.as_deref().unwrap_or_default())
    }

    fn library_paths(&self, kept: &Kept, draw: &mut Draw) -> Questions {
        // Somewhere everybody can put a library, somewhere one account can, one
        // of root's below that, and a link to the first.
        let (open, of_one) = (format!("/{}", draw.name()), format!("/{}", draw.name()));
        let below_it = format!("{of_one}/lib");
        let link = format!("/opt/{}", draw.name());
        let other = self.system.other();
        let (usual, places) = self.usual(kept);
        let there = [
            (open.clone(), 0o1777, 0),
            (of_one.clone(), 0o755, other),
            (below_it.clone(), 0o755, 0),
        ];
        let to_open = (link.clone(), open.clone());
        let prepare = Arc::new(move |soil: &Soil| {
            for (directory, mode, uid) in &there {
                if !soil.there(directory.as_bytes()) {
                    soil.directory(directory.as_bytes(), *mode)?;
                    soil.owner(directory.as_bytes(), *uid, 0)?;
                }
            }
            let (link, open) = &to_open;
            if !soil.there(link.as_bytes()) {
                soil.link(link.as_bytes(), open)?;
            }
            soil.others_get_to(open.as_bytes())
        });
        let made = |says: &'static str, make: Make, mode: u32| {
            let (bytes, prepare) = (make.bytes(), Arc::clone(&prepare));
            shape(says, move |soil, path, _| {
                prepare(soil)?;
                soil.file(path, &bytes, mode)
            })
        };
        let in_the_old_way = Make {
            rpath: Some(open.clone()),
            ..usual.clone()
        };
        let where_it_is_started = Make {
            rpath: Some("/usr/lib:".to_string()),
            ..usual.clone()
        };
        let looks_in = |says: &'static str, paths: &str| {
            let makes = Make {
                runpath: Some(paths.to_string()),
                ..usual.clone()
            };
            made(says, makes, 0o755).among(places)
        };
        let library = Make {
            soname: Some("libx.so.1".to_string()),
            needed: vec![self.c_library()],
            runpath: Some(open.clone()),
            ..self.program()
        };
        let beside = usual.clone();
        let open_ones =
            self.places(|one| places.contains(&one.path) && Scope::everybody_gets_there(one));
        let shapes = [
            made(
                "a program that looks in a directory open to all",
                in_the_old_way,
                0o755,
            )
            .among(places),
            looks_in(
                "one that looks in a directory anybody can make",
                &format!("/usr/lib:{open}/lib"),
            ),
            made(WHERE_IT_IS_STARTED, where_it_is_started, 0o755).among(places),
            looks_in("one that looks in `lib`, seen from there", "lib"),
            looks_in("one that looks in a directory of an account", &of_one),
            looks_in("one that looks below a directory of an account", &below_it),
            looks_in(
                "one that looks where a link leads to such a directory",
                &link,
            ),
            // `$ORIGIN` is the directory the program is in.
            shape(
                "one that looks beside itself in a directory open to all",
                move |soil, path, number| {
                    // Not called after the program: its name may be no text.
                    let called = format!("{number:x}.d");
                    let beside_it = join(split(path).0, called.as_bytes());
                    soil.whole_directory(&beside_it, 0o777)?;
                    let program = Make {
                        runpath: Some(format!("$ORIGIN/{called}")),
                        ..beside.clone()
                    };
                    soil.file(path, &program.bytes(), 0o755)?;
                    soil.others_get_to(&beside_it)
                },
            )
            .only(move |one| open_ones.contains(&one.path)),
            made(
                "a library that looks in a directory open to all",
                library,
                0o644,
            )
            .named("lib", ".so.1")
            .among(&kept.linked),
        ];
        // musl passes over an empty part of a list, and looks for no library where
        // somebody happens to be.
        let by_musl = self.has_musls_loader();
        let shapes: Vec<Shape> = shapes
            .into_iter()
            .filter(|shape| !by_musl || shape.says() != WHERE_IT_IS_STARTED)
            .collect();
        let mut questions = self.at_places(draw, &shapes);
        // Only what the login itself reads in is a part of it.
        let is_read = |row: &&Row| {
            let mut files = row.files.iter();
            let is_beside = files.any(|(path, ..)| path.starts_with("/etc/profile.d/"));
            !is_beside || self.says(b"/etc/profile", "profile.d")
        };
        let rows = IN_FRONT.iter().filter(|row| self.fits_here(row));
        for row in rows.filter(is_read) {
            let (by, start) = self.as_the_row_says(row, &open, draw);
            let prepare = Arc::clone(&prepare);
            let put = move |soil: &Soil| {
                prepare(soil)?;
                start(soil)
            };
            let plan = way(by, row.says, Box::new(put));
            questions.many.push(vec![Arc::new(plan)]);
        }
        let alone = [self.libraries_of_all(other), self.local_libraries()];
        self.with_ways(questions, alone.into_iter().flatten().collect())
    }

    /// Whether programs here are loaded by musl: a program says so, and where none
    /// could be read, the loaders that are on the disk.
    fn has_musls_loader(&self) -> bool {
        if self.system.interpreter.is_some() {
            return self.c_library().starts_with("libc.musl-");
        }
        let has = |start: &[u8]| {
            let mut places = [&b"/lib"[..], b"/lib64"].into_iter();
            places.any(|at| self.tree.list(at).iter().any(|one| one.starts_with(start)))
        };
        has(b"ld-musl-") && !has(b"ld-linux")
    }

    /// The directory every program looks in, open to one account by a list.
    /// Without a program that looks for libraries nobody uses what is there.
    fn libraries_of_all(&self, other: u32) -> Option<Plan> {
        self.system.interpreter.as_ref()?;
        let mut places = ["/usr/lib", "/lib"].into_iter();
        let directory = places.find(|directory| {
            let its_own = self.ground.directory(directory.as_bytes());
            its_own.is_some_and(|one| one.meta.uid == 0)
        })?;
        let put = move |soil: &Soil| soil.access(directory.as_bytes(), &[(true, other, 7)], 7);
        let says = "an account that an access list lets into the directory of the libraries";
        Some(way(directory, says, Box::new(put)))
    }

    /// Where the settings of the loader name `/usr/local/lib`: open to a group
    /// that somebody is in.
    fn local_libraries(&self) -> Option<Plan> {
        const LOCAL: &str = "/usr/local/lib";
        const SETTINGS: &[u8] = b"/etc/ld.so.conf.d";
        let mut all = self.system.all_accounts().iter();
        let gid = all.find(|one| one.uid != 0 && one.gid != 0)?.gid;
        self.ground.directory(LOCAL.as_bytes())?;
        if !self.says(b"/etc/ld.so.conf", "ld.so.conf.d") {
            return None;
        }
        let mut files = self.tree.list(SETTINGS).into_iter();
        let by = files.find_map(|file| {
            let path = join(SETTINGS, &file);
            let Found::There(text) = self.tree.read(&path, 1 << 20) else {
                return None;
            };
            let mut lines = text.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
            lines
                .any(|line| line == LOCAL.as_bytes())
                .then(|| shown(&path))
        })?;
        let put = move |soil: &Soil| {
            soil.owner(LOCAL.as_bytes(), 0, gid)?;
            soil.mode(LOCAL.as_bytes(), 0o2775)
        };
        let says = "the directory for libraries of this machine's own, open to a group";
        Some(way(by, says, Box::new(put)))
    }
}

/// One more that somebody can start may leave nobody to say which processor is
/// the system's; what cannot be started is wrong all the same.
fn for_another_processor(other: u16, no_doubt: bool, kept: &Kept) -> Vec<Shape> {
    let (names, loader) = match other {
        X86_64 => (
            &["x86_64", "x86-64", "amd64", "x64"][..],
            "/lib64/ld-linux-x86-64.so.2",
        ),
        _ => (&["aarch64", "arm64"][..], "/lib/ld-linux-aarch64.so.1"),
    };
    let not_its_own = |shape: Shape, places: &Places| {
        let places = Arc::clone(places);
        shape.only(move |one| places.contains(&one.path) && !Scope::is_named_after(one, names))
    };
    let program = Make {
        needed: vec!["libc.so.6".to_string()],
        ..Make::program(other)
    };
    let library = Make {
        soname: Some("libx.so.1".to_string()),
        ..program.clone()
    };
    let plugin = Make {
        plugin: true,
        ..program.clone()
    };
    let planted = |says: &'static str, make: &Make, mode: u32| {
        not_its_own(exactly(says, mode, make.bytes()), &kept.linked)
    };
    let mut shapes = vec![
        planted(
            "a library for another processor that nobody may start",
            &library,
            0o644,
        )
        .named("lib", ".so.1"),
        planted(
            "a library for another processor that is not called one",
            &plugin,
            0o644,
        ),
    ];
    if no_doubt {
        let usual = planted("a library for another processor", &library, 0o755);
        shapes.push(usual.named("lib", ".so.1"));
        let linked = Make {
            interpreter: Some(loader.to_string()),
            ..program
        };
        shapes.push(planted("a program for another processor", &linked, 0o755));
        let by_itself = file(
            "one for another processor without libraries",
            0o755,
            Make::program(other).bytes(),
        );
        shapes.push(not_its_own(by_itself, &kept.by_itself));
    }
    shapes
}
