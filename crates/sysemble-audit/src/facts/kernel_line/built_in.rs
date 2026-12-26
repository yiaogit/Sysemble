//! A line that is built into the kernel, and how the kernel puts it together
//! with the one of the boot loader: x86 in `arch/x86/kernel/setup.c`, the
//! others with the line of the device tree in `drivers/of/fdt.c`.

use super::{told_by, words, Line, Reader, FILE_MAX};
use crate::facts::kernel::{Config, MODULES};
use crate::text::shown;
use crate::tree::{join, tell};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Together {
    /// Before the words of the boot loader, which so have the last say.
    InFront,
    Behind,
    /// The kernel does not listen to the boot loader.
    Alone,
    /// Only when the boot loader says nothing.
    OnlyWithout,
}

struct BuiltIn {
    by: String,
    version: Option<String>,
    words: Vec<String>,
    together: Together,
}

impl BuiltIn {
    fn of(path: &[u8], config: &Config) -> Option<BuiltIn> {
        let on = |options: &[&str]| options.iter().any(|option| config.is(option, "y"));
        // Where there is such a switch, the text counts only with it.
        if config.is_off("CONFIG_CMDLINE_BOOL") {
            return None;
        }
        let text = String::from_utf8_lossy(config.get("CONFIG_CMDLINE")?);
        let text = text.strip_prefix('"')?.strip_suffix('"')?;
        let text = text.replace("\\\"", "\"").replace("\\\\", "\\");
        let words = words(&text);
        let together = if on(&[
            "CONFIG_CMDLINE_FORCE",
            "CONFIG_CMDLINE_OVERRIDE",
            "CONFIG_CMDLINE_OVERWRITE",
        ]) {
            Together::Alone
        } else if on(&["CONFIG_X86", "CONFIG_X86_64", "CONFIG_X86_32"]) {
            Together::InFront
        } else if on(&["CONFIG_CMDLINE_EXTEND", "CONFIG_CMDLINE_BOOL"]) {
            Together::Behind
        } else {
            Together::OnlyWithout
        };
        let says = !words.is_empty();
        says.then(|| BuiltIn {
            by: shown(path),
            version: config.version.clone(),
            words,
            together,
        })
    }

    /// Whether a kernel with this in it is told something else by this line.
    fn changes(&self, line: &Line) -> bool {
        self.together != Together::OnlyWithout || line.told.is_empty()
    }

    fn put(&self, line: &mut Line) {
        let own = told_by(&self.by, self.words.clone());
        match self.together {
            Together::InFront => {
                line.told.splice(0..0, own);
            }
            Together::Behind => line.told.extend(own),
            Together::Alone => line.told = own,
            Together::OnlyWithout if line.told.is_empty() => line.told = own,
            Together::OnlyWithout => {}
        }
    }
}

impl Reader<'_> {
    pub(super) fn built_in(&mut self) {
        let mut paths = Vec::new();
        for pattern in ["/boot/config*", "/config-*"] {
            paths.extend(self.tree.glob(pattern.as_bytes(), &mut self.unseen));
        }
        for place in MODULES {
            let pattern = join(place, b"*/config");
            paths.extend(self.tree.glob(&pattern, &mut self.unseen));
        }
        let (mut found, mut all): (Vec<BuiltIn>, usize) = (Vec::new(), 0);
        for path in paths {
            let real = self.tree.resolve(&path).unwrap_or_else(|_| path.clone());
            if !self.seen.insert(real) {
                continue;
            }
            // The rule about kernels says when one cannot be read.
            let Some(bytes) = self.tree.says(&path, FILE_MAX, &mut Vec::new()) else {
                continue;
            };
            all += 1;
            found.extend(BuiltIn::of(&path, &Config::read(&path, &bytes)));
        }
        if found.is_empty() {
            return;
        }
        if !self.lines.iter().any(|line| line.default) {
            for one in &found {
                let mut line = Line::new("kernel", &one.by, "", "", Vec::new(), true);
                one.put(&mut line);
                self.lines.push(line);
            }
            return;
        }
        let kernels: Vec<String> = self
            .lines
            .iter()
            .map(|line| self.called(&line.kernel))
            .collect();
        for (line, kernel) in self.lines.iter_mut().zip(kernels) {
            let is_of = |one: &&BuiltIn| {
                let version = one.version.as_deref().filter(|version| !version.is_empty());
                version.is_some_and(|version| kernel.ends_with(version))
            };
            if let Some(one) = found.iter().find(is_of) {
                one.put(line);
            } else if all == 1 && (found[0].version.is_none() || kernel.is_empty()) {
                // The only kernel there is, as far as anybody can see.
                found[0].put(line);
            } else if line.default && (kernel.is_empty() || !kernel.contains(char::is_numeric)) {
                // It does not matter which one where none would hear anything else.
                let Some(one) = found.iter().find(|one| one.changes(line)) else {
                    continue;
                };
                let says = format!(
                    "which kernel `{}` starts cannot be told, and so not whether what is built \
                     into one (`{}`) is told to it",
                    line.by, one.by
                );
                tell(&mut self.unseen, says);
                line.doubt = true;
            }
        }
    }

    /// The name of a kernel's file, which has its version at the end, behind
    /// all links.
    fn called(&self, kernel: &str) -> String {
        let real = self
            .named(kernel)
            .and_then(|path| self.tree.resolve(&path).ok());
        real.map_or_else(|| kernel.to_string(), |real| shown(&real))
    }
}
