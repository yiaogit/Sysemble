//! Questions for the rule about whose the files of the system are, and about
//! what root starts at boot: that is the system's wherever it lies.

use std::sync::Arc;

use super::draw::Draw;
use super::files::shape;
use super::scope::Scope;
use super::soil::Soil;
use super::system::GoesOn;
use super::{at, Examiner, Plan, Questions};
use crate::text::shown;
use crate::tree::within;

const SOMEBODYS: &str = "what root starts at boot, and is another account's";
const BY_ITS_PATH: &str =
    "what the `PATH` of a service of root's leads to, and is another account's";

impl Examiner<'_> {
    pub(super) fn others_files(&self, _: &'static str, draw: &mut Draw) -> Questions {
        let known: Vec<u32> = self.system.all_accounts().iter().map(|a| a.uid).collect();
        let owners: Vec<u32> = known
            .into_iter()
            .chain([1, 2, 3])
            .filter(|u| *u != 0)
            .collect();
        // Below a directory of the same owner a file is no mistake of its own.
        let ground = self.ground.directories.iter();
        let others = ground.filter(|one| one.meta.uid != 0);
        let others: Vec<(Vec<u8>, u32)> = others.map(|o| (o.path.clone(), o.meta.uid)).collect();
        let others = Arc::new(others);
        let of_another = |says: &'static str, mode: u32, holds: Vec<u8>| {
            let (owners, others) = (owners.clone(), Arc::clone(&others));
            shape(says, move |soil, path, _| {
                let above = |(directory, _): &&(Vec<u8>, u32)| within(path, directory);
                let its: Vec<u32> = others.iter().filter(above).map(|(_, uid)| *uid).collect();
                let uid = owners.iter().find(|uid| !its.contains(uid)).copied();
                soil.file_of(path, &holds, mode, uid.unwrap_or(4), 0)
            })
        };
        let program = self.program().bytes();
        let shapes = [
            of_another("a file of another account", 0o644, b"# settings\n".to_vec())
                .only(Scope::is_the_systems),
            of_another("a program of another account", 0o755, program.clone())
                .only(Scope::may_hold_programs_of_the_system),
            of_another("a library of another account", 0o644, program)
                .named("lib", ".so.1")
                .only(Scope::may_hold_programs_of_the_system),
            of_another(
                "a setting of another account",
                0o644,
                b"key = value\n".to_vec(),
            )
            .named("", ".conf")
            .only(Scope::holds_settings_elsewhere),
        ];
        let mut questions = self.at_places(draw, &shapes);
        // One that root does not start with the system is no defect there, and
        // the way it is started is what a rule may not know: all of them.
        let more = self.started_otherwise(draw).into_iter();
        questions.many.extend(more.map(|plan| vec![Arc::new(plan)]));
        let (started, left_out) = self.started_by_root(draw);
        Questions {
            left_out,
            ..self.with_ways(questions, started)
        }
    }

    /// What root starts at boot, and somebody else can write to: wherever it
    /// is, that somebody becomes root.
    fn started_by_root(&self, draw: &mut Draw) -> (Vec<Plan>, Vec<(&'static str, &'static str)>) {
        let mut all = self.system.all_accounts().iter();
        let of_a_group = all.find(|one| one.uid != 0 && one.gid != 0);
        let ways = [
            (
                "what root starts at boot, and a group can write to",
                of_a_group.map(|one| ("/usr/bin", 0o775, 0, one.gid)),
            ),
            (
                SOMEBODYS,
                Some((self.somewhere(), 0o755, self.system.other(), 0)),
            ),
        ];
        let (mut plans, mut left_out) = (Vec::new(), Vec::new());
        for (says, how) in ways {
            let Some((place, mode, uid, gid)) = how else {
                left_out.push((says, "no account but root is in a group"));
                continue;
            };
            let path = self.real(&format!("{place}/{}", draw.name()));
            let Some((_, start)) = self.at_boot(&path, draw) else {
                left_out.push((says, "how the system starts things is not known"));
                continue;
            };
            let (program, path) = (self.program().bytes(), path.into_bytes());
            let to = path.clone();
            let put = move |soil: &Soil| {
                start(soil)?;
                soil.file_of(&to, &program, mode, uid, gid)
            };
            plans.push(at(path, "", says, Box::new(put)));
        }
        plans.extend(self.decides_on_what_root_starts(draw));
        (plans, left_out)
    }

    /// The same of an account in every place where such programs lie, and once
    /// for every way in which this system starts something as root by itself.
    fn started_otherwise(&self, draw: &mut Draw) -> Vec<Plan> {
        let (home, owner) = self.a_home();
        let mut places = vec![&home, "/srv", "/var/lib", "/opt", "/usr/local/lib"];
        places.retain(|place| self.is_kept(place));
        let how_many = places.len();
        let mut commands = Vec::new();
        let mut command = |draw: &mut Draw| {
            let place = places[commands.len() % places.len()];
            let path = self.real(&format!("{place}/{}/{}", draw.name(), draw.name()));
            commands.push(path.clone());
            path
        };
        let mut starts = Vec::new();
        for _ in 0..how_many {
            let path = command(draw);
            starts.extend(self.at_boot(&path, draw).map(|(_, start)| ("", start)));
        }
        let ways = self.as_root_at_boot(&mut command, draw);
        starts.extend(ways.into_iter().map(|(says, _, start)| (says, start)));
        let program = self.program().bytes();
        let plans = starts.into_iter().zip(commands).map(|((by, start), path)| {
            let (program, to) = (program.clone(), path.clone().into_bytes());
            let put = move |soil: &Soil| {
                start(soil)?;
                soil.file_of(&to, &program, 0o755, owner, 0)
            };
            at(path.into_bytes(), by, SOMEBODYS, Box::new(put))
        });
        // The scripts themselves, where they are not among the system's own
        // files. Lists of cron and at that are somebody else's nobody reads.
        let scripts = self.as_root_at_boot(&mut |_| "/bin/true".to_string(), draw);
        let scripts = scripts
            .into_iter()
            .filter(|(_, by, _)| by.starts_with("/var/") && !by.starts_with("/var/spool/"));
        let scripts = scripts.map(|(says, by, start)| {
            let to = by.clone();
            let put = move |soil: &Soil| {
                start(soil)?;
                soil.owner(to.as_bytes(), owner, 0)
            };
            let shape = "a script that root runs at boot, and another account's";
            at(by.into_bytes(), says, shape, Box::new(put))
        });
        plans.chain(scripts).collect()
    }

    /// Where a system has something that is not among its own files, and where it
    /// is still there once the system runs.
    fn somewhere(&self) -> &'static str {
        let places = ["/srv", "/opt", "/usr/local/lib"];
        self.a_place(&places).unwrap_or("/usr/lib")
    }

    /// The home of somebody who has one, and whose it is.
    fn a_home(&self) -> (String, u32) {
        let mut all = self.system.all_accounts().iter();
        let home = all.find(|one| one.uid != 0 && one.home.starts_with("/home/"));
        match home {
            Some(one) => (one.home.clone(), one.uid),
            None => ("/home".to_string(), self.system.other()),
        }
    }

    /// What a script of root's hangs on: the shell in its first line, a file that
    /// it reads in, and the directory it is in.
    fn around_what_root_starts(&self, place: &str, whose: u32, draw: &mut Draw) -> Vec<Plan> {
        let mut plans = Vec::new();
        for (says, first, second) in [
            (
                "the shell of a script that root runs at boot, and is another account's",
                "#!FILE\ntrue\n",
                None,
            ),
            (
                "what a script that root runs at boot reads in, and is another account's",
                "#!/bin/sh\n. FILE\n",
                Some("A=1\n"),
            ),
        ] {
            let script = self.real(&format!("/usr/local/bin/{}", draw.name()));
            let file = self.real(&format!("{place}/{}", draw.name()));
            let Some((_, start)) = self.at_boot(&script, draw) else {
                return plans;
            };
            let text = first.replace("FILE", &file);
            let program = self.program().bytes();
            let to = file.clone();
            let put = move |soil: &Soil| {
                start(soil)?;
                soil.file(script.as_bytes(), text.as_bytes(), 0o755)?;
                match second {
                    Some(says) => soil.file_of(to.as_bytes(), says.as_bytes(), 0o644, whose, 0),
                    None => soil.file_of(to.as_bytes(), &program, 0o755, whose, 0),
                }
            };
            plans.push(at(file.into_bytes(), "", says, Box::new(put)));
        }
        let directory = self.real(&format!("{place}/{}", draw.name()));
        let path = format!("{directory}/{}", draw.name());
        if let Some((_, start)) = self.at_boot(&path, draw) {
            let (to, program) = (path.clone(), self.program().bytes());
            let put = move |soil: &Soil| {
                start(soil)?;
                soil.file(to.as_bytes(), &program, 0o755)?;
                soil.owner(directory.as_bytes(), whose, 0)
            };
            let says = "what root starts at boot, in a directory of another account's";
            plans.push(at(path.into_bytes(), "", says, Box::new(put)));
        }
        plans
    }

    /// Files of another account that root starts nothing from by their own
    /// names: they are given to a program, or say what is started.
    fn decides_on_what_root_starts(&self, draw: &mut Draw) -> Vec<Plan> {
        const PYTHON: &str = "/usr/bin/python3";
        let (whose, program) = (self.system.other(), self.program().bytes());
        let mut plans = Vec::new();
        let place = self.somewhere();
        let given = self.real(&format!("{place}/{}", draw.name()));
        if let Some((_, start)) = self.at_boot(&format!("{PYTHON} {given}"), draw) {
            let to = given.clone().into_bytes();
            let put = move |soil: &Soil| {
                if !soil.there(PYTHON.as_bytes()) {
                    soil.file(PYTHON.as_bytes(), &program, 0o755)?;
                }
                start(soil)?;
                soil.file_of(&to, b"print()\n", 0o644, whose, 0)
            };
            let says = "what an interpreter is given to run at boot, and is another account's";
            plans.push(at(given.into_bytes(), "", says, Box::new(put)));
        }
        plans.extend(self.around_what_root_starts(place, whose, draw));
        let first = self.system.first.as_ref();
        if first.is_none_or(|first| first.goes_on != GoesOn::Units) {
            return plans;
        }
        let target = self.system.target.clone().unwrap_or_default();
        let units = "/etc/systemd/system";
        for (says, ending) in [
            (
                "the settings of a service of root's, and another account's",
                ".env",
            ),
            (
                "a unit that only a link leads to, and is another account's",
                ".service",
            ),
            (BY_ITS_PATH, "/python3"),
        ] {
            if says == BY_ITS_PATH && !self.is_there(b"/usr/bin/env") {
                continue;
            }
            let (called, target, program) = (draw.name(), target.clone(), self.program().bytes());
            let path = self.real(&format!("{place}/{called}{ending}"));
            let to = path.clone().into_bytes();
            let put = move |soil: &Soil| {
                let unit = format!("{units}/{called}.service");
                let service = "[Service]\nExecStart=/bin/true\n";
                let path = shown(&to);
                match ending {
                    ".env" => {
                        let service = format!("{service}EnvironmentFile={path}\n");
                        soil.file(unit.as_bytes(), service.as_bytes(), 0o644)?;
                        soil.file_of(&to, b"A=1\n", 0o644, whose, 0)?;
                    }
                    ".service" => {
                        soil.file_of(&to, service.as_bytes(), 0o644, whose, 0)?;
                        soil.link(unit.as_bytes(), &path)?;
                    }
                    _ => {
                        let script = format!("/usr/local/bin/{called}");
                        let service = format!(
                            "[Service]\nEnvironment=PATH={place}/{called}:/usr/bin:/bin\nExecStart={script}\n"
                        );
                        soil.file(unit.as_bytes(), service.as_bytes(), 0o644)?;
                        let first = b"#!/usr/bin/env python3\nprint()\n";
                        soil.file(script.as_bytes(), first, 0o755)?;
                        soil.file_of(&to, &program, 0o755, whose, 0)?;
                    }
                }
                let wanted = format!("{units}/{target}.wants/{called}.service");
                soil.link(wanted.as_bytes(), &format!("../{called}.service"))
            };
            plans.push(at(path.into_bytes(), "", says, Box::new(put)));
        }
        plans
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::super::answer::Of;
    use super::super::fixtures::not_noticed;
    use super::super::ground::Ground;
    use super::super::tests::{look_of, named};
    use super::super::{drawn, ABOUT_THE_RUNNING_SYSTEM};
    use super::*;
    use crate::little::Little;
    use crate::rules::tests::ways::{systemd, with_first};
    use crate::rules::tests::{declared, linked};

    /// Whatever is planted for these rules is still there once the system runs:
    /// below `/tmp`, or where something in memory is mounted, it harms nobody.
    #[test]
    fn nothing_is_planted_where_the_start_covers_the_disk() {
        // OpenWrt keeps no `/var`, and Yocto only a part of it.
        let openwrt = with_first("procd");
        let own = [&linked().bytes()[..], b"\0/etc/inittab\0"].concat();
        openwrt
            .link("/var", "tmp")
            .file("/usr/sbin/procd", 0o755, own)
            .file("/etc/inittab", 0o644, "::sysinit:/etc/init.d/rcS S boot\n")
            .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\ntrue\n")
            .file("/usr/sbin/dropbear", 0o755, "x");
        let yocto = systemd();
        yocto
            .file(
                "/etc/fstab",
                0o644,
                "tmpfs /var/volatile tmpfs defaults 0 0\n",
            )
            .dir("/var/volatile", 0o755)
            .link("/var/lib", "volatile/lib")
            .file("/lib/preinit/10_x", 0o644, "mount -t tmpfs none /srv\n");
        let covered = |path: &str, places: &[&str]| {
            let mut places = places.iter();
            places.any(|place| Path::new(path).starts_with(place))
        };
        for (little, places) in [
            (openwrt, &["/tmp", "/var", "/run"][..]),
            (
                yocto,
                &["/tmp", "/var/lib", "/var/volatile", "/srv", "/run"],
            ),
        ] {
            let system = declared();
            for rule in ABOUT_THE_RUNNING_SYSTEM.iter().copied() {
                let asked = asked(&little, rule);
                assert!(asked.len() > 8, "{rule}: {asked:?}");
                let wrong: Vec<&String> =
                    asked.iter().filter(|path| covered(path, places)).collect();
                assert!(wrong.is_empty(), "{rule}: {wrong:?}");
            }
            let rule = "system-files-owned-by-root";
            let (kinds, missed) = not_noticed(&little, Some(&system), rule);
            assert!(kinds.contains(SOMEBODYS) && missed.is_empty(), "{missed:?}");
        }
    }

    /// What a rule is asked about here.
    fn asked(little: &Little, rule: &'static str) -> Vec<String> {
        let (root, system) = (little.path("/"), declared());
        let look = look_of(&root, Some(&system));
        let ground = Ground::of(&little.tree).unwrap();
        let drawn = drawn(&ground, &named("0"));
        let before = Of::default();
        let examiner = Examiner::of(&little.tree, &look, &ground, &drawn, &before);
        let asked = examiner.ask(rule);
        let all = asked.together().chain(&asked.alone).flatten();
        all.map(|plan| plan.what.clone()).collect()
    }
}
