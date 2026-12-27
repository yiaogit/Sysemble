//! What the first programs other than systemd start, each by files of its own:
//! BusyBox and System V (`inittab`, `rcS`, `S??` scripts), OpenRC, OpenWrt's
//! procd, runit, s6, dinit, finit and upstart.

use super::shell::{Variables, Words};
use super::{systemd, How, Init, Reader, Way, DOWN};
use crate::tree::{join, name, split};

impl Reader<'_> {
    pub(super) fn inittab(&mut self, does_without: bool) {
        const PATH: &[u8] = b"/etc/inittab";
        let bytes = match self.says(PATH) {
            Some(bytes) => bytes,
            // What BusyBox does without this file.
            None if does_without => b"::sysinit:/etc/init.d/rcS\n::askfirst:-/bin/sh\n".to_vec(),
            None => return,
        };
        self.found.ways.insert(Way::Inittab);
        if !does_without {
            // `initscript(5)`: System V's init has each line started by it.
            self.script_for_a_shell(
                b"/etc/initscript",
                How::root(),
                &Variables::at_the_root(),
                0,
            );
        }
        let is_procd = self.found.first.init == Some(Init::Procd)
            && self.program(b"/sbin/askfirst", &Variables::new()).is_some();
        for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
            if line.first().is_none_or(|b| *b == b'#') {
                continue;
            }
            let fields: Vec<&[u8]> = line.splitn(4, |b| *b == b':').collect();
            let [_, _, action, process] = fields[..] else {
                continue;
            };
            // Only at the end, or when somebody presses keys.
            let not_at_boot = [
                &b"initdefault"[..],
                b"ctrlaltdel",
                b"shutdown",
                b"restart",
                b"kbrequest",
                b"off",
                b"powerwait",
                b"powerfail",
                b"powerokwait",
                b"powerfailnow",
                b"ondemand",
            ];
            if not_at_boot.contains(&action.trim_ascii()) {
                continue;
            }
            // `-/bin/sh` is a login shell, `+` a mark of System V's init.
            let process = process.trim_ascii();
            let login = process.starts_with(b"-");
            let process = process.strip_prefix(b"-").unwrap_or(process);
            let process = process.strip_prefix(b"+").unwrap_or(process);
            // OpenWrt has a program of its own that waits for a key.
            let asks = [&b"askfirst"[..], b"askconsole", b"askconsolelate"];
            let asks = is_procd && asks.contains(&action.trim_ascii());
            let line = match asks {
                true => [b"/sbin/askfirst ", process].concat(),
                false => process.to_vec(),
            };
            self.line(PATH, &line, How::root(), &mut Variables::at_the_root(), 0);
            if login {
                self.logs_in(PATH, b"root", How::root());
            }
        }
    }

    /// The scripts with a number, and those started by a fixed name. systemd
    /// starts them too, but for those it has a unit of the same name for, also
    /// where that one is switched off (`systemd-sysv-generator(8)`).
    pub(super) fn scripts(&mut self) {
        let mut paths: Vec<Vec<u8>> = Vec::new();
        for pattern in [
            "/etc/init.d/S[0-9]*",
            "/etc/rc.d/S[0-9]*",
            "/etc/rcS.d/S[0-9]*",
            "/etc/rc[2-5].d/S[0-9]*",
            "/etc/rc.d/rc[2-5].d/S[0-9]*",
        ] {
            paths.extend(self.glob(pattern.as_bytes()));
        }
        for path in [
            "/etc/init.d/rcS",
            "/etc/rcS",
            "/etc/rc",
            "/etc/rc.local",
            "/etc/rc.d/rc.local",
        ] {
            paths.push(path.as_bytes().to_vec());
        }
        for path in paths {
            let Some((real, meta)) = self.tree.stat(&path) else {
                continue;
            };
            if !meta.starts() && !(meta.is_file() && path.ends_with(b".sh")) {
                continue;
            }
            // Something was seen to start it, and how.
            if self.certain.contains(&real) {
                continue;
            }
            let of_a_unit = self.units.as_ref().is_some_and(|units| match name(&path) {
                // Its unit starts it, and is made ready for that by a generator.
                b"rc.local" => units.is_masked(b"rc-local.service"),
                _ => units.has(&[name(&real), b".service"].concat()),
            });
            if !of_a_unit {
                self.found.ways.insert(Way::Scripts);
                let start = [(b"start".to_vec(), true, true)].into_iter();
                let words = match path.ends_with(b"/rcS") || path.ends_with(b"/rc") {
                    true => Words::none(),
                    false => Words::of(start),
                };
                // Those of OpenWrt have a function for that.
                let once = words == Words::none()
                    || path.ends_with(b"/rc.local")
                    || path.starts_with(b"/etc/rc.d/");
                let known = Variables::new().given(words, Some(b"/".to_vec()));
                self.script(&path, How::root(), &known, 0);
                if !once {
                    let stop = [(b"stop".to_vec(), true, true)].into_iter();
                    let known = Variables::new().given(Words::of(stop), Some(b"/".to_vec()));
                    self.script(&path, How::root().when(DOWN), &known, 0);
                }
            }
        }
    }

    pub(super) fn open_rc(&mut self) {
        /// The levels that every start goes through, one after the other.
        const FIRST: &[&str] = &["sysinit", "boot", "default"];
        const LAST: &[&str] = &["shutdown", "reboot"];
        let is_in = |path: &[u8], levels: &[&str]| {
            let level = name(split(path).0);
            levels.iter().position(|one| one.as_bytes() == level)
        };
        let mut scripts = self.glob(b"/etc/runlevels/*/*");
        scripts.sort_by_cached_key(|path| is_in(path, FIRST).unwrap_or(FIRST.len()));
        let local = self.glob(b"/etc/local.d/*.start");
        if !scripts.is_empty() {
            self.found.ways.insert(Way::OpenRc);
        }
        // Its own settings: every script of a service reads them in first.
        let mut files: Vec<Vec<u8>> = vec![b"/etc/rc.conf".to_vec()];
        files.extend(self.glob(b"/etc/rc.conf.d/*.conf"));
        let of_all = files.len();
        // Somebody can have written down what else a service needs.
        let settings = |called: &[u8]| [&b"/etc/conf.d/"[..], called].concat();
        files.extend(scripts.iter().map(|path| settings(name(path))));
        for path in scripts.iter().chain(&local) {
            let how = match is_in(path, LAST) {
                Some(_) => How::root().when(DOWN),
                None => How::root(),
            };
            self.script(path, how, &Variables::at_the_root(), 0);
        }
        for (index, path) in files.into_iter().enumerate() {
            let mut known = Variables::at_the_root();
            let bytes = self.says(&path).unwrap_or_default();
            let said = self.commands_in(&path, &bytes, &mut known);
            if index < of_all {
                self.all(&path, &said, How::root(), &mut known, 0);
            }
            // In one order, whatever the table's is.
            for (key, value) in known.texts() {
                let key = key.to_ascii_lowercase();
                if key.ends_with(b"need") || key.ends_with(b"want") {
                    for service in value.split(u8::is_ascii_whitespace) {
                        self.wanted_by_open_rc(service, How::root());
                    }
                }
            }
        }
    }

    /// A service another one needs or wants is started in whatever runlevel it
    /// is, or in none: `openrc-run(8)`. The name can also be of something that
    /// one of them provides.
    pub(super) fn wanted_by_open_rc(&mut self, service: &[u8], how: How) {
        if service.is_empty() || service.contains(&b'/') {
            return;
        }
        let path = join(b"/etc/init.d", service);
        if self.tree.stat(&path).is_some() {
            self.script(&path, how, &Variables::at_the_root(), 0);
            return;
        }
        for path in self.glob(b"/etc/init.d/*") {
            let bytes = self.says(&path).unwrap_or_default();
            let mut lines = bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
            let provides = lines.any(|line| {
                let mut words = line.split(u8::is_ascii_whitespace);
                words.next() == Some(b"provide") && words.any(|word| word == service)
            });
            if provides {
                self.script(&path, how, &Variables::at_the_root(), 0);
            }
        }
    }

    /// OpenWrt's: scripts that are run once and then removed, and those for
    /// devices and interfaces that come and go. They are read in by a shell and
    /// need no right to be started.
    pub(super) fn open_wrt(&mut self) {
        // The first program starts this one before all others, and tells it so.
        // It reads in what is in `/lib/preinit`.
        let mut known = Variables::new().given(Words::none(), Some(b"/".to_vec()));
        known.insert(b"PREINIT".to_vec(), b"1".to_vec());
        self.script(b"/etc/preinit", How::root(), &known.only_these(), 0);
        let happens = How::root().when("a device or the network changes");
        for (pattern, how) in [
            ("/etc/uci-defaults/*", How::root()),
            ("/lib/preinit/*", How::root()),
            ("/etc/hotplug.d/*/*", happens),
            (
                "/etc/rc.button/*",
                How::root().when("somebody presses a button"),
            ),
        ] {
            for path in self.glob(pattern.as_bytes()) {
                if !self.found.scripts.contains(&path) || how != How::root() {
                    self.script(&path, how, &Variables::at_the_root(), 0);
                }
            }
        }
    }

    /// runit and s6: a directory for each service, with a script in it.
    pub(super) fn supervised(&mut self) {
        for pattern in [
            "/etc/service/*/run",
            "/etc/service/*/finish",
            "/etc/service/*/log/run",
            "/var/service/*/run",
            "/var/service/*/finish",
            "/var/service/*/log/run",
            "/etc/runit/runsvdir/default/*/run",
            "/etc/runit/runsvdir/default/*/finish",
            "/etc/runit/runsvdir/default/*/log/run",
            "/etc/runit/[123]",
            "/etc/s6-overlay/s6-rc.d/*/run",
            "/etc/s6-overlay/s6-rc.d/*/finish",
            // One line that is done once, in the language of execline.
            "/etc/s6-overlay/s6-rc.d/*/up",
            "/etc/services.d/*/run",
            "/etc/services.d/*/finish",
            "/etc/services.d/*/log/run",
            "/etc/cont-init.d/*",
        ] {
            for path in self.glob(pattern.as_bytes()) {
                self.found.ways.insert(Way::Supervised);
                self.script(&path, How::root(), &Variables::at_the_root(), 0);
            }
        }
    }

    pub(super) fn dinit(&mut self) {
        for pattern in [
            "/etc/dinit.d/*",
            "/usr/local/lib/dinit.d/*",
            "/lib/dinit.d/*",
        ] {
            for path in self.glob(pattern.as_bytes()) {
                let is_file = self
                    .tree
                    .stat(&path)
                    .is_some_and(|(_, meta)| meta.is_file());
                let Some(bytes) = is_file.then(|| self.says(&path)).flatten() else {
                    continue;
                };
                for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
                    // To start a service, and to end it.
                    let line = line.strip_prefix(b"stop-").unwrap_or(line);
                    let Some(rest) = line.strip_prefix(b"command") else {
                        continue;
                    };
                    let rest = rest.trim_ascii_start();
                    if let Some(command) = rest.strip_prefix(b"=").or(rest.strip_prefix(b":")) {
                        self.found.ways.insert(Way::Supervised);
                        self.line(
                            &path,
                            command,
                            How::root(),
                            &mut Variables::at_the_root(),
                            0,
                        );
                    }
                }
            }
        }
    }

    /// `service [2345] name:x log:null <pid/y> /usr/sbin/x -f -- What it is`
    pub(super) fn finit(&mut self) {
        let mut paths = Vec::new();
        for pattern in [
            "/etc/finit.conf",
            "/etc/finit.d/*.conf",
            "/etc/finit.d/enabled/*.conf",
            "/lib/finit/system/*.conf",
        ] {
            paths.extend(self.glob(pattern.as_bytes()));
        }
        for path in paths {
            let Some(bytes) = self.says(&path) else {
                continue;
            };
            for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
                let words = systemd::words(line);
                let Some((kind, rest)) = words.split_first() else {
                    continue;
                };
                let starts = [
                    &b"service"[..],
                    b"task",
                    b"run",
                    b"sysv",
                    b"runparts",
                    b"rc.local",
                    b"shutdown",
                    b"tty",
                ];
                if !starts.contains(&&kind[..]) {
                    continue;
                }
                let own = |word: &&Vec<u8>| {
                    // What is said about it in front of it.
                    word.starts_with(b"[")
                        || word.starts_with(b"<")
                        || word.starts_with(b"@")
                        || (word.contains(&b':') && !word.starts_with(b"/"))
                        || [&b"notify"[..], b"manual", b"restart"].contains(&&word[..])
                };
                // `pre:/x`, `post:30,/x`: done before it is started, after it, …
                for word in rest.iter().take_while(|word| *word != b"--" && own(word)) {
                    let sign = word.iter().position(|b| *b == b':');
                    let (key, script) = word.split_at(sign.map_or(word.len(), |at| at + 1));
                    let known = [
                        &b"pre:"[..],
                        b"post:",
                        b"ready:",
                        b"cleanup:",
                        b"stop:",
                        b"reload:",
                    ];
                    let script = script.rsplit(|b| *b == b',').next().unwrap_or_default();
                    if known.contains(&key) && script.starts_with(b"/") {
                        self.words(&path, vec![script.to_vec()], usize::MAX, How::root());
                    }
                }
                let command = rest
                    .iter()
                    .skip_while(own)
                    .take_while(|word| *word != b"--");
                let mut words: Vec<Vec<u8>> = command.cloned().collect();
                // `tty [12345] /dev/ttyS0 115200 noclear nologin`: a program of
                // finit's own waits there, or root's shell.
                if kind == b"tty" {
                    if rest.iter().any(|word| word == b"nologin") {
                        self.logs_in(&path, b"root", How::root());
                    }
                    words.retain(|word| ![&b"noclear"[..], b"nowait"].contains(&&word[..]));
                    let first = words.first().filter(|word| word.starts_with(b"/"));
                    if first.is_none_or(|word| word.starts_with(b"/dev/")) {
                        continue;
                    }
                }
                if kind == b"runparts" {
                    words.insert(0, b"run-parts".to_vec());
                }
                self.found.ways.insert(Way::Supervised);
                self.words(&path, words, 0, How::root());
            }
        }
    }

    /// `exec x`, and what stands between `script` and `end script`.
    pub(super) fn upstart(&mut self) {
        for path in self.glob(b"/etc/init/*.conf") {
            let Some(bytes) = self.says(&path) else {
                continue;
            };
            let mut code: Option<Vec<u8>> = None;
            let mut known = Variables::at_the_root();
            self.found.ways.insert(Way::Supervised);
            for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
                let plain = [
                    &b"pre-start "[..],
                    b"post-start ",
                    b"pre-stop ",
                    b"post-stop ",
                ]
                .iter()
                .find_map(|when| line.strip_prefix(*when))
                .unwrap_or(line);
                match &mut code {
                    Some(text) if line == b"end script" => {
                        let text = std::mem::take(text);
                        code = None;
                        self.line(&path, &text, How::root(), &mut known.clone(), 0);
                    }
                    Some(text) => {
                        text.extend(line);
                        text.push(b'\n');
                    }
                    None if plain == b"script" => code = Some(Vec::new()),
                    None => {
                        if let Some(command) = plain.strip_prefix(b"exec ") {
                            self.line(&path, command, How::root(), &mut known.clone(), 0);
                        } else if let Some(setting) = plain.strip_prefix(b"env ") {
                            self.commands_in(&path, setting, &mut known);
                        }
                    }
                }
            }
        }
    }
}
