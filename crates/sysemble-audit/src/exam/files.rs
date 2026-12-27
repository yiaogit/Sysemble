//! Questions for the rules that go through all files: new small files, never a
//! change to one that is there.

use std::collections::HashSet;
use std::sync::Arc;

use super::draw::Draw;
use super::ground::Directory;
use super::places::{one_more, places, Place, AT_RANDOM, RANDOM, RIGHT_BELOW};
use super::scope::{Kind, Scope};
use super::soil::{Done, Soil};
use super::{at, way, AloneIn, Choice, Examiner, Plan, Questions};
use crate::elf::make::Make;
use crate::elf::X86_64;
use crate::text::shown;
use crate::tree::{join, name, split};

type Planting = dyn Fn(&Soil, &[u8], u64) -> Done + Send + Sync;

/// Directories by their paths, for a shape that has to say of any of them by
/// itself whether it fits there.
pub(super) type Places = Arc<HashSet<Vec<u8>>>;

/// One way in which a defect of a rule can look.
pub(super) struct Shape {
    says: &'static str,
    /// The directories it is a defect in.
    fits: Box<dyn Fn(&Directory) -> bool>,
    /// It is one only while everybody gets there.
    reached: bool,
    /// What its name begins and ends with, besides what was drawn.
    ends: (&'static str, &'static str),
    put: Arc<Planting>,
}

impl Shape {
    pub fn named(mut self, before: &'static str, behind: &'static str) -> Shape {
        self.ends = (before, behind);
        self
    }

    pub fn says(&self) -> &'static str {
        self.says
    }

    pub fn only(mut self, fits: impl Fn(&Directory) -> bool + 'static) -> Shape {
        self.fits = Box::new(fits);
        self
    }

    /// "No file that everybody gets to can be changed by everybody".
    pub fn reached(mut self) -> Shape {
        self.reached = true;
        self.only(Scope::everybody_gets_there)
    }

    pub fn among(self, places: &Places) -> Shape {
        let places = Arc::clone(places);
        self.only(move |one| places.contains(&one.path))
    }
}

/// So many copies are made for one rule to have every kind of defect alone in
/// every directory, and so many entries are looked at in all of them.
const EVERY_KIND_MAX: usize = 300;
const LOOKED_AT_MAX: usize = 1_000_000;

/// How the shape for a place is chosen among those that fit there.
#[derive(Clone, Copy)]
enum How {
    /// Each one as often as the others.
    InTurn,
    Drawn,
    This(usize),
}

/// `put` is given the path, and a number for what can be one way or another.
pub(super) fn shape(
    says: &'static str,
    put: impl Fn(&Soil, &[u8], u64) -> Done + Send + Sync + 'static,
) -> Shape {
    Shape {
        says,
        fits: Box::new(|_| true),
        reached: false,
        ends: ("", ""),
        put: Arc::new(put),
    }
}

/// A file of root's with this in it.
pub(super) fn file(says: &'static str, mode: u32, holds: impl Into<Vec<u8>>) -> Shape {
    let holds = holds.into();
    shape(says, move |soil, path, _| soil.file(path, &holds, mode))
}

/// The same where the rights are the mistake.
pub(super) fn exactly(says: &'static str, mode: u32, holds: impl Into<Vec<u8>>) -> Shape {
    let holds = holds.into();
    shape(says, move |soil, path, _| {
        soil.file_of(path, &holds, mode, 0, 0)
    })
}

impl Examiner<'_> {
    pub(super) fn about_files(&self, rule: &'static str, draw: &mut Draw) -> Questions {
        match rule {
            "privileged-programs-accounted-for" => self.more_rights(rule, draw),
            "no-file-anyone-can-change" => self.open_files(rule, draw),
            "shared-directories-safe" => self.open_directories(rule, draw),
            "system-files-owned-by-root" => self.others_files(rule, draw),
            "every-owner-exists" => self.nobodys_files(rule, draw),
            "no-stray-device-files" => self.devices(rule, draw),
            "no-secrets-on-disk" => self.secrets(rule, draw),
            "every-file-has-an-origin" => self.strays(rule, draw),
            "programs-can-start"
            | "programs-fit-the-machine"
            | "programs-hardened"
            | "library-paths-safe" => self.about_programs(rule, draw),
            _ => Questions::none("nobody has thought of a defect for this rule"),
        }
    }

    /// Defects of these shapes, one after the other, at places in all
    /// directories one of them fits into.
    pub(super) fn at_places(&self, draw: &mut Draw, shapes: &[Shape]) -> Questions {
        let ground = &self.ground.directories;
        // What is in these is made by the kernel, and nobody puts anything
        // there.
        let kernels = |one: &Directory| matches!(&one.path[..], b"/proc" | b"/sys" | b"/dev");
        let fits = |index: &usize| {
            let one = &ground[*index];
            !kernels(one) && shapes.iter().any(|shape| (shape.fits)(one))
        };
        let all: Vec<usize> = (0..ground.len()).filter(fits).collect();
        if all.is_empty() {
            return Questions::none("there is no directory in which it could be a defect");
        }
        let found = places(self.tree, self.ground, &all, draw);
        let own = shapes.iter().map(|shape| {
            let own = all.iter().filter(|index| (shape.fits)(&ground[**index]));
            own.copied().collect()
        });
        let own: Vec<Vec<usize>> = own.collect();
        let fits = |place: &Place, index: &usize| (shapes[*index].fits)(&ground[place.drawn]);
        let make = |place: &Place, index: usize, draw: &mut Draw| {
            let shape = &shapes[index];
            let (above, called) = split(&place.path);
            let (before, behind) = shape.ends;
            let called = [before.as_bytes(), called, behind.as_bytes()].concat();
            let path = join(above, &called);
            let (put, number) = (Arc::clone(&shape.put), draw.number());
            let (to, reached) = (path.clone(), shape.reached);
            let put = move |soil: &Soil| {
                put(soil, &to, number)?;
                match reached {
                    true => soil.others_get_to(&to),
                    false => Ok(()),
                }
            };
            Arc::new(at(path, place.kind, shape.says, Box::new(put)))
        };
        let mut used = vec![0; shapes.len()];
        let mut choose = |place: &Place, how: How, draw: &mut Draw| -> Choice {
            let fitting = (0..shapes.len()).filter(|index| fits(place, index));
            let fitting: Vec<usize> = fitting.collect();
            let index = match how {
                How::Drawn => fitting.get(draw.below(fitting.len())).copied(),
                How::InTurn => fitting.iter().min_by_key(|index| used[**index]).copied(),
                How::This(index) => Some(index),
            };
            let Some(index) = index else {
                return Choice::new();
            };
            used[index] += 1;
            let mut choice = vec![make(place, index, draw)];
            // Where that cannot be: the same elsewhere, and at last another
            // one here. Of a few directories each has its own already.
            if place.kind != RANDOM {
                let same = |other: &&Place| other.kind == place.kind && fits(other, &index);
                let others = found.others.iter().filter(same);
                choice.extend(others.map(|other| make(other, index, draw)));
            } else if all.len() >= AT_RANDOM {
                for _ in 0..3 {
                    let other = one_more(self.tree, self.ground, &own[index], draw);
                    choice.extend(other.map(|other| make(&other, index, draw)));
                }
            }
            if [RANDOM, RIGHT_BELOW].contains(&place.kind) {
                for other in fitting.into_iter().filter(|other| *other != index) {
                    let path = join(split(&place.path).0, draw.name().as_bytes());
                    let here = Place {
                        path,
                        ..place.clone()
                    };
                    choice.push(make(&here, other, draw));
                }
            }
            choice
        };
        let mut many: Vec<Choice> = Vec::new();
        for place in &found.many {
            many.push(choose(place, How::InTurn, draw));
        }
        // A shape that fits only a few directories may not have come up.
        for (index, shape) in shapes.iter().enumerate() {
            let is_it = |choice: &Choice| choice.first().is_some_and(|one| one.shape == shape.says);
            if many.iter().any(is_it) {
                continue;
            }
            if let Some(place) = one_more(self.tree, self.ground, &own[index], draw) {
                many.push(choose(&place, How::This(index), draw));
            }
        }
        let copies: usize = own.iter().map(Vec::len).sum();
        let affordable = copies <= EVERY_KIND_MAX && copies * self.ground.names <= LOOKED_AT_MAX;
        let mut alone: Vec<Choice> = Vec::new();
        let alone_in = if affordable {
            for (index, own) in own.iter().enumerate() {
                for directory in own {
                    let place = one_more(self.tree, self.ground, &[*directory], draw);
                    alone.extend(place.map(|place| vec![make(&place, index, draw)]));
                }
            }
            AloneIn::EachOfEveryKind
        } else {
            for place in &found.alone {
                alone.push(choose(place, How::Drawn, draw));
            }
            match all.len() < AT_RANDOM {
                true => AloneIn::Each,
                false => AloneIn::Some,
            }
        };
        #[cfg(test)]
        if self.tree.given.is_everywhere() {
            let each = self
                .tree
                .given
                .everywhere
                .load(std::sync::atomic::Ordering::Relaxed);
            alone.clear();
            for (count, directory) in all.iter().enumerate() {
                let fitting = (0..shapes.len()).filter(|index| own[*index].contains(directory));
                let fitting: Vec<usize> = fitting.collect();
                for turn in 0..each.min(fitting.len()) {
                    let index = fitting[(count * each + turn) % fitting.len()];
                    let place = one_more(self.tree, self.ground, &[*directory], draw);
                    alone.extend(place.map(|place| vec![make(&place, index, draw)]));
                }
            }
        }
        #[cfg(test)]
        let drawn_from = {
            let path = |index: &usize| ground[*index].path.clone();
            let of_a_shape =
                |own: &Vec<usize>| -> HashSet<Vec<u8>> { own.iter().map(path).collect() };
            let says = shapes.iter().map(|shape| shape.says);
            says.zip(own.iter().map(of_a_shape)).collect()
        };
        Questions {
            many,
            alone,
            places: all.len(),
            alone_in,
            #[cfg(test)]
            drawn_from,
            ..Questions::default()
        }
    }

    pub(super) fn places(&self, fits: impl Fn(&Directory) -> bool) -> Places {
        let ground = self.ground.directories.iter();
        let paths = ground.filter(|one| fits(one)).map(|one| one.path.clone());
        Arc::new(paths.collect())
    }

    /// The same, and with them some that there is one place for.
    pub(super) fn with_ways(&self, mut questions: Questions, more: Vec<Plan>) -> Questions {
        let more = more.into_iter().map(|plan| vec![Arc::new(plan)]);
        questions.alone.extend(more);
        questions
    }

    fn accounted_for(&self) -> bool {
        self.look.system.is_some() || self.scope.packages
    }

    pub(super) fn program(&self) -> Make {
        let (machine, wide) = self.system.machine.unwrap_or((X86_64, true));
        Make {
            wide,
            big_endian: self.system.big_endian,
            ..Make::program(machine)
        }
    }

    fn more_rights(&self, _: &'static str, draw: &mut Draw) -> Questions {
        if !self.accounted_for() {
            return Questions::none("it needs a declaration or a package database");
        }
        // What lies in a system inside of this one is that one's to account for.
        let own = self.places(|one| !self.scope.is_of_another(one));
        let program = self.program().bytes();
        let of = |mode: u32, uid: u32| {
            let program = program.clone();
            move |soil: &Soil, path: &[u8], _: u64| soil.file_of(path, &program, mode, uid, 0)
        };
        // By their numbers.
        const NET_ADMIN: u32 = 1 << 12;
        const READ_ALL: u32 = 1 << 2;
        const BECOME_ANYBODY: u32 = 1 << 7;
        let gives = |which: u32, root: Option<u32>| {
            let program = program.clone();
            move |soil: &Soil, path: &[u8], _: u64| {
                soil.file(path, &program, 0o755)?;
                soil.capabilities(path, which, root)
            }
        };
        let other = self.system.other();
        let shapes = [
            shape("a program that runs as root (mode 4755)", of(0o4755, 0)),
            shape(
                "a program that runs with root's group (mode 2755)",
                of(0o2755, 0),
            ),
            shape("a program that runs as another account", of(0o4711, other)),
            shape(
                "a program that can do one thing of root's",
                gives(NET_ADMIN, None),
            ),
            shape("a program that reads everything", gives(READ_ALL, None)),
            shape(
                "a program that can become anybody",
                gives(BECOME_ANYBODY, None),
            ),
            shape(
                "one that can do so only in a container",
                gives(NET_ADMIN, Some(100_000)),
            ),
            shape("one marked so that only its owner may start", of(0o4700, 0)),
            exactly("a script marked to run as root", 0o4755, "#!/bin/sh\nid\n"),
        ]
        .map(|shape| shape.among(&own));
        let mut questions = self.at_places(draw, &shapes);
        let more = [self.another_name_of_one(&program, draw)]
            .into_iter()
            .flatten()
            .chain(self.tools_marked(draw));
        questions.many.extend(more.map(|plan| vec![Arc::new(plan)]));
        // Where the system forbids it, the mark is there all the same.
        let at = format!("/mnt/{}", draw.name());
        let path = format!("{at}/{}", draw.name());
        let line = format!("{at} {at} none bind,nosuid 0 0\n");
        let (to, program) = (path.clone(), program.clone());
        let put = move |soil: &Soil| {
            soil.file_of(to.as_bytes(), &program, 0o4755, 0, 0)?;
            soil.change(b"/etc/fstab", 0o644, |old| {
                super::settings::behind(old, &line)
            })
        };
        let says = "a program marked so where the system mounts with `nosuid`";
        let more = vec![way(self.real(&path), says, Box::new(put))];
        self.with_ways(questions, more)
    }

    /// A second name of a program that a package brought and that is marked: the
    /// old one goes with the next update, and this one stays.
    fn another_name_of_one(&self, _: &[u8], draw: &mut Draw) -> Option<Plan> {
        let usual = ["su", "sudo", "mount", "passwd", "ping", "newgrp", "chsh"];
        let places = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];
        let mut all = usual
            .iter()
            .flat_map(|called| places.map(|place| format!("{place}/{called}")));
        let first = all.find_map(|path| {
            let (real, meta) = self.tree.stat(path.as_bytes())?;
            // Of one with many names each other one would change as well.
            let marked = meta.is_file() && meta.mode & 0o4000 != 0 && meta.links == 1;
            marked.then_some(real)
        })?;
        let above = split(&first).0.to_vec();
        let path = join(&above, draw.name().as_bytes());
        let to = path.clone();
        let put = move |soil: &Soil| soil.another_name(&first, &to);
        let says = "another name of a program that is marked";
        Some(at(path, "", says, Box::new(put)))
    }

    /// Programs of this system that do whatever they are told, as they are but
    /// for the mark: whoever starts one is root.
    fn tools_marked(&self, draw: &mut Draw) -> Vec<Plan> {
        const TOOLS: &[&str] = &[
            "find", "env", "tar", "perl", "python3", "bash", "dash", "awk", "sed", "cp", "vim",
            "less", "nano", "xargs", "nice", "timeout", "make", "rsync", "gdb", "node", "ruby",
        ];
        const MOST: usize = 6;
        const BECOME_ANYBODY: u32 = 1 << 7;
        let places = ["/usr/bin", "/bin"];
        let there = TOOLS.iter().filter_map(|called| {
            let paths = places.map(|place| format!("{place}/{called}"));
            let found = paths
                .iter()
                .find_map(|path| self.tree.stat(path.as_bytes()));
            let (real, meta) = found?;
            // One file for all of them (BusyBox and the like) is no such tool. The
            // one for `awk` is called `gawk` or `mawk`.
            let own = shown(name(&real));
            let is_it = own.starts_with(called) || *called == "awk" && own.ends_with(called);
            let is_one = is_it && meta.starts() && meta.links == 1 && meta.mode & 0o7000 == 0;
            is_one.then_some(real)
        });
        let mut there: Vec<Vec<u8>> = there.collect();
        there.sort_unstable();
        there.dedup();
        let some = draw.some(MOST, there.len());
        let some = some.into_iter().enumerate().map(|(index, one)| {
            let path = there[one].clone();
            let to = path.clone();
            let by_mode = index % 2 == 0;
            let says = match by_mode {
                true => "a tool of the system that runs as root now",
                false => "a tool of the system that can become anybody now",
            };
            let put = move |soil: &Soil| match by_mode {
                true => soil.mode(&to, 0o4755),
                false => soil.capabilities(&to, BECOME_ANYBODY, None),
            };
            at(path, "", says, Box::new(put))
        });
        some.collect()
    }

    fn open_files(&self, _: &'static str, draw: &mut Draw) -> Questions {
        let shapes = [
            exactly("a file with mode 0666", 0o666, ""),
            exactly("a file with mode 0777", 0o777, ""),
            exactly("a file only strangers can write to (mode 0602)", 0o602, ""),
            shape(
                "a file in a directory that shows nobody its names",
                |soil, path, _| {
                    soil.whole_directory(split(path).0, 0o711)?;
                    soil.file_of(path, b"", 0o666, 0, 0)
                },
            )
            .named("", "/open"),
            shape(
                "another name of a file in a closed directory",
                |soil, path, _| {
                    let closed = [path, b".d"].concat();
                    let first = join(&closed, b"open");
                    soil.whole_directory(&closed, 0o700)?;
                    soil.file_of(&first, b"", 0o666, 0, 0)?;
                    soil.another_name(&first, path)
                },
            ),
        ];
        let shapes = shapes.map(Shape::reached);
        self.also_published(
            self.at_places(draw, &shapes),
            &["file_permissions_unauthorized_world_writable"],
        )
    }

    fn open_directories(&self, _: &'static str, draw: &mut Draw) -> Questions {
        let directory = |says: &'static str, mode: u32| {
            let put = move |soil: &Soil, path: &[u8], _: u64| soil.whole_directory(path, mode);
            shape(says, put).reached()
        };
        let mut shapes = vec![
            directory("a directory with mode 0777", 0o777),
            directory("a directory with mode 0773", 0o773),
            directory("a directory with mode 0733", 0o733),
            directory("a directory with mode 0707", 0o707),
        ];
        if self.look.system.is_some() {
            shapes.push(directory(
                "one with a sticky bit that is not declared",
                0o1777,
            ));
        }
        let questions = self.also_published(
            self.at_places(draw, &shapes),
            &["dir_perms_world_writable_sticky_bits"],
        );
        self.with_ways(questions, self.a_place_opened().into_iter().collect())
    }

    /// One that is there already, as somebody opens the top of a new partition.
    fn a_place_opened(&self) -> Option<Plan> {
        let mut places = ["/srv", "/opt", "/mnt", "/media", "/home"].into_iter();
        let place = places.find_map(|place| {
            let place = self.tree.directory(place.as_bytes())?;
            let there = self.ground.directory(&place)?;
            (there.open && there.meta.mode & 0o002 == 0).then_some(place)
        })?;
        let to = place.clone();
        let put = move |soil: &Soil| {
            soil.mode(&to, 0o777)?;
            soil.others_get_to(&to)
        };
        let says = "a directory that was there, opened to all";
        Some(at(place, "", says, Box::new(put)))
    }

    /// Say of the many that published rules have to notice them, too.
    fn also_published(
        &self,
        mut questions: Questions,
        rules: &'static [&'static str],
    ) -> Questions {
        let all = questions.many.iter_mut().flatten();
        for plan in all.filter_map(Arc::get_mut) {
            plan.published = rules;
        }
        questions
    }

    fn nobodys_files(&self, _: &'static str, draw: &mut Draw) -> Questions {
        if self.system.accounts.is_none() || self.system.groups.is_none() {
            return Questions::none("the system has no accounts a file could belong to");
        }
        if let Some(why) = &self.system.others_have_numbers {
            return Questions::none(why.clone());
        }
        let used: HashSet<u32> = self
            .ground
            .directories
            .iter()
            .flat_map(|one| [one.meta.uid, one.meta.gid])
            .collect();
        // Behind all that systemd gives to containers.
        const FREE: u32 = 1_900_000_033;
        let nobody = (FREE..)
            .find(|number| !used.contains(number) && self.system.free_number(*number) == *number)
            .unwrap_or(FREE);
        let own = self.places(|one| self.scope.is_for_accounts_here(one));
        let of = |uid: u32, gid: u32| {
            move |soil: &Soil, path: &[u8], _: u64| soil.file_of(path, b"", 0o644, uid, gid)
        };
        let mut shapes = vec![
            shape("a file of a number no account has", of(nobody, 0)),
            shape("a file of a group number no group has", of(0, nobody)),
            shape("a file of neither", of(nobody, nobody)),
            shape(
                "a right for a number no account has",
                move |soil, path, _| {
                    soil.file(path, b"", 0o640)?;
                    soil.access(path, &[(true, nobody, 6)], 6)
                },
            ),
            shape(
                "a directory of a number no account has",
                move |soil, path, _| {
                    soil.whole_directory(path, 0o755)?;
                    soil.owner(path, nobody, 0)
                },
            ),
            shape("a link of a number no account has", move |soil, path, _| {
                soil.link_of(path, "x", nobody, 0)
            }),
            shape("a pipe of a number no account has", move |soil, path, _| {
                soil.pipe_of(path, 0o600, nobody, 0)
            }),
        ];
        // Numbers that something else makes of a wrong one.
        for (says, number) in [
            ("a file of the number that is -2 (4294967294)", u32::MAX - 1),
            ("a file of the number 65535", 65_535),
            ("a file of a number above 2147483647", 3_000_000_000),
        ] {
            if self.system.free_number(number) == number {
                shapes.push(shape(says, of(number, 0)));
            }
        }
        let shapes: Vec<Shape> = shapes.into_iter().map(|shape| shape.among(&own)).collect();
        self.also_published(
            self.at_places(draw, &shapes),
            &["no_files_unowned_by_user", "file_permissions_ungroupowned"],
        )
    }

    fn devices(&self, _: &'static str, draw: &mut Draw) -> Questions {
        let device = |says: &'static str, block: bool, major: u32, minor: u32| {
            shape(says, move |soil, path, _| {
                soil.device(path, block, major, minor)
            })
        };
        let outside = self.places(|one| self.scope.is_outside_of_dev(one));
        let shapes = [
            device("the null device", false, 1, 3).among(&outside),
            device("a disk", true, 8, 0),
            device("the memory", false, 1, 1),
        ];
        self.at_places(draw, &shapes)
    }

    fn strays(&self, _: &'static str, draw: &mut Draw) -> Questions {
        if !self.accounted_for() {
            return Questions::none("it needs a declaration or a package database");
        }
        let of = |kind: Kind| self.places(|one| self.scope.needs_an_origin(one, kind));
        // No file of a package has the same in it: a copy of one has its origin.
        const NOBODYS: &str = "nobody brought this here, and nobody knows of it\n";
        let shapes = [
            file("a file nobody accounts for", 0o644, NOBODYS).among(&of(Kind::Other)),
            file(
                "a program nobody accounts for",
                0o755,
                self.program().bytes(),
            )
            .among(&of(Kind::Compiled)),
            file("a script nobody accounts for", 0o755, "#!/bin/sh\ntrue\n")
                .among(&of(Kind::Script)),
            file("a file that an update left", 0o644, NOBODYS)
                .named("", ".dpkg-old")
                .among(&of(Kind::Other)),
            file("a script that an update left", 0o755, "#!/bin/sh\ntrue\n")
                .named("", ".rpmsave")
                .among(&of(Kind::Script)),
        ];
        let mut questions = self.at_places(draw, &shapes);
        // To whoever lists the directory it looks like the other one.
        let usual = ["/usr/sbin/nologin", "/usr/bin/true", "/bin/true", "/bin/sh"];
        let there = usual.into_iter().find_map(|path| {
            let there = self.is_there(path.as_bytes()).then(|| self.real(path))?;
            let directory = self.ground.directory(split(there.as_bytes()).0)?;
            let counts = self.scope.needs_an_origin(directory, Kind::Script);
            counts.then(|| format!("{there} "))
        });
        if let Some(path) = there {
            let to = path.clone().into_bytes();
            let put = move |soil: &Soil| soil.file(&to, b"#!/bin/sh\nexec /bin/sh\n", 0o755);
            let says = "a script called like a program that is there, and a space";
            let plan = at(path.into_bytes(), "", says, Box::new(put));
            questions.many.push(vec![Arc::new(plan)]);
        }
        questions
    }
}
