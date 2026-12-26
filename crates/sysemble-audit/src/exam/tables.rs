//! For every row of the rules that are tables, what breaks it: written down
//! here a second time, for a row the rule has lost would otherwise be missing
//! here too. A test sees to it that there is one for each.

use crate::elf::AARCH64;

/// Protections every kernel of today can have, and those of one processor.
#[rustfmt::skip]
const ON: &[&str] = &[
    "CONFIG_STRICT_KERNEL_RWX", "CONFIG_STRICT_MODULE_RWX", "CONFIG_DEBUG_WX",
    "CONFIG_VMAP_STACK", "CONFIG_SCHED_STACK_END_CHECK", "CONFIG_STACKPROTECTOR_STRONG",
    "CONFIG_FORTIFY_SOURCE", "CONFIG_HARDENED_USERCOPY", "CONFIG_INIT_ON_ALLOC_DEFAULT_ON",
    "CONFIG_INIT_ON_FREE_DEFAULT_ON", "CONFIG_INIT_STACK_ALL_ZERO", "CONFIG_KSTACK_ERASE",
    "CONFIG_ZERO_CALL_USED_REGS", "CONFIG_RANDSTRUCT",
    "CONFIG_SLAB_FREELIST_RANDOM", "CONFIG_SLAB_FREELIST_HARDENED", "CONFIG_SLUB_DEBUG",
    "CONFIG_RANDOM_KMALLOC_CACHES", "CONFIG_SHUFFLE_PAGE_ALLOCATOR", "CONFIG_RANDOMIZE_BASE",
    "CONFIG_RANDOMIZE_KSTACK_OFFSET_DEFAULT", "CONFIG_BUG", "CONFIG_BUG_ON_DATA_CORRUPTION",
    "CONFIG_LIST_HARDENED", "CONFIG_DEBUG_NOTIFIERS", "CONFIG_DEBUG_SG", "CONFIG_PANIC_ON_OOPS",
    "CONFIG_SECCOMP_FILTER", "CONFIG_SECURITY", "CONFIG_SECURITY_YAMA",
    "CONFIG_SECURITY_LANDLOCK", "CONFIG_SECURITY_LOCKDOWN_LSM", "CONFIG_SECURITY_DMESG_RESTRICT",
    "CONFIG_BPF_UNPRIV_DEFAULT_OFF", "CONFIG_BPF_JIT_ALWAYS_ON", "CONFIG_STRICT_DEVMEM",
    "CONFIG_MODULE_SIG", "CONFIG_MODULE_SIG_ALL", "CONFIG_MODULE_SIG_FORCE", "CONFIG_SYN_COOKIES",
];
#[rustfmt::skip]
const ON_X86: &[&str] = &[
    "CONFIG_RANDOMIZE_MEMORY", "CONFIG_LEGACY_VSYSCALL_NONE",
    "CONFIG_MITIGATION_PAGE_TABLE_ISOLATION", "CONFIG_MITIGATION_RETPOLINE",
    "CONFIG_CPU_MITIGATIONS",
];
#[rustfmt::skip]
const ON_ARM64: &[&str] = &[
    "CONFIG_ARM64_SW_TTBR0_PAN", "CONFIG_UNMAP_KERNEL_AT_EL0",
];
/// Those that only older kernels have: later ones always do it, or no longer.
/// With each a release that has it.
const ON_OLD: &[(&str, &str)] = &[
    ("CONFIG_REFCOUNT_FULL", "5.4.99"),
    ("CONFIG_DEBUG_CREDENTIALS", "5.4.99"),
    ("CONFIG_GCC_PLUGIN_LATENT_ENTROPY", "4.19.99"),
];

/// What weakens a kernel.
#[rustfmt::skip]
const OFF: &[&str] = &[
    "CONFIG_HARDENED_USERCOPY_FALLBACK", "CONFIG_SLAB_MERGE_DEFAULT", "CONFIG_COMPAT_BRK",
    "CONFIG_SECURITY_WRITABLE_HOOKS", "CONFIG_LDISC_AUTOLOAD", "CONFIG_LEGACY_PTYS",
    "CONFIG_BINFMT_MISC", "CONFIG_DEVKMEM", "CONFIG_PROC_KCORE", "CONFIG_ACPI_CUSTOM_METHOD",
    "CONFIG_DEBUG_FS", "CONFIG_KEXEC", "CONFIG_HIBERNATION",
];
#[rustfmt::skip]
const OFF_X86: &[&str] = &[
    "CONFIG_X86_VSYSCALL_EMULATION", "CONFIG_MODIFY_LDT_SYSCALL", "CONFIG_IA32_EMULATION",
];
/// That means something else since 3.15.
const OFF_OLD_X86: &[(&str, &str)] = &[("CONFIG_COMPAT_VDSO", "3.10.99")];

/// Settings with a value: a right one, and a wrong one.
const VALUES: &[(&str, &str, &str)] = &[
    ("CONFIG_DEFAULT_MMAP_MIN_ADDR", "65536", "4096"),
    ("CONFIG_PANIC_TIMEOUT", "-1", "0"),
    ("CONFIG_MODULE_SIG_HASH", "\"sha256\"", "\"sha1\""),
];

/// What makes up for a row that is wrong, and has to be wrong as well.
const MAKES_UP: &[(&str, &str)] = &[
    (
        "CONFIG_INIT_ON_ALLOC_DEFAULT_ON",
        "CONFIG_INIT_ON_FREE_DEFAULT_ON",
    ),
    (
        "CONFIG_LEGACY_VSYSCALL_NONE",
        "CONFIG_X86_VSYSCALL_EMULATION",
    ),
    ("CONFIG_SCHED_STACK_END_CHECK", "CONFIG_VMAP_STACK"),
];

/// A setting of a kernel, as its configuration has it with the protection and
/// without.
pub(super) struct Built {
    pub row: &'static str,
    pub right: String,
    pub wrong: String,
}

impl Built {
    /// What takes this protection away: which lines, and what comes in their
    /// place.
    pub fn changes(&self) -> Vec<(String, String)> {
        let others = MAKES_UP.iter().filter(|(row, _)| *row == self.row);
        let others = others.map(|(_, other)| {
            let (on, off) = (format!("{other}=y\n"), format!("# {other} is not set\n"));
            match OFF_X86.contains(other) {
                true => (off, on),
                false => (on, off),
            }
        });
        let own = (self.right.clone(), self.wrong.clone());
        std::iter::once(own).chain(others).collect()
    }

    /// The configuration without this protection.
    #[cfg(test)]
    pub fn broken(&self, config: &str) -> String {
        let all = self.changes().into_iter();
        all.fold(config.to_string(), |config, (right, wrong)| {
            config.replace(&right, &wrong)
        })
    }
}

/// Every row that a kernel can have which is of today, or an `old` one.
pub(super) fn built(machine: u16, old: bool) -> Vec<Built> {
    let is_on = |row: &str| format!("{row}=y\n");
    let is_off = |row: &str| format!("# {row} is not set\n");
    let (on, off) = match machine {
        AARCH64 => (ON_ARM64, &[][..]),
        _ => (ON_X86, OFF_X86),
    };
    let of_old = if old { ON_OLD } else { &[] };
    let on = ON.iter().chain(on).chain(of_old.iter().map(|(row, _)| row));
    let on = on.map(|row| Built {
        row,
        right: is_on(row),
        wrong: is_off(row),
    });
    let of_old = match machine {
        AARCH64 => &[],
        _ if old => OFF_OLD_X86,
        _ => &[],
    };
    let of_old = of_old.iter().map(|(row, _)| row);
    let off = OFF.iter().chain(off).chain(of_old).map(|row| Built {
        row,
        right: is_off(row),
        wrong: is_on(row),
    });
    let values = VALUES.iter().map(|(row, right, wrong)| Built {
        row,
        right: format!("{row}={right}\n"),
        wrong: format!("{row}={wrong}\n"),
    });
    on.chain(off).chain(values).collect()
}

/// The release of an older kernel that has a row which those of today have not.
pub(super) fn of_old_ones(row: &str) -> Option<&'static str> {
    let mut all = ON_OLD.iter().chain(OFF_OLD_X86);
    all.find(|(own, _)| *own == row)
        .map(|(_, release)| *release)
}

/// Whether only an old kernel has this row.
pub(super) fn is_of_old_ones(row: &str) -> bool {
    of_old_ones(row).is_some()
}

/// The configuration of a kernel with every protection there is.
pub(crate) fn protected(version: &str, machine: u16, old: bool) -> String {
    let (option, name) = match machine {
        AARCH64 => ("CONFIG_ARM64", "arm64"),
        _ => ("CONFIG_X86_64", "x86"),
    };
    // Something of it is a module, as in every kernel of a distribution.
    let mut text = format!(
        "#\n# Linux/{name} {version} Kernel Configuration\n#\n{option}=y\nCONFIG_MODULES=y\n\
         CONFIG_DUMMY=m\n"
    );
    text.extend(built(machine, old).into_iter().map(|one| one.right));
    text
}

/// When a line of an SSH server's settings is a mistake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    Always,
    /// The declaration lets nobody log in with a password.
    NoPasswords,
    /// It does not let root do so.
    NotForRoot,
}

pub(super) struct Set {
    pub row: &'static str,
    pub when: When,
    /// The lines that break it, wherever they are the first of their kind.
    pub wrong: &'static str,
}

const fn set(row: &'static str, wrong: &'static str) -> Set {
    Set {
        row,
        when: When::Always,
        wrong,
    }
}

const fn set_when(when: When, row: &'static str, wrong: &'static str) -> Set {
    Set { row, when, wrong }
}

/// The settings of an SSH server.
pub(super) const SET: &[Set] = &[
    // A password has to help at all.
    set(
        "PermitEmptyPasswords",
        "AuthenticationMethods any\nPasswordAuthentication yes\nPermitEmptyPasswords yes\n",
    ),
    set_when(
        When::NoPasswords,
        "PasswordAuthentication",
        "AuthenticationMethods any\nPasswordAuthentication yes\n",
    ),
    set_when(
        When::NoPasswords,
        "KbdInteractiveAuthentication",
        "AuthenticationMethods any\nUsePAM yes\nKbdInteractiveAuthentication yes\n",
    ),
    set_when(
        When::NotForRoot,
        "PermitRootLogin",
        "PubkeyAuthentication yes\nPermitRootLogin yes\n",
    ),
    set("HostbasedAuthentication", "HostbasedAuthentication yes\n"),
    set(
        "IgnoreRhosts",
        "HostbasedAuthentication yes\nIgnoreRhosts no\n",
    ),
    set("StrictModes", "PubkeyAuthentication yes\nStrictModes no\n"),
    set("PermitUserEnvironment", "PermitUserEnvironment yes\n"),
    set(
        "GSSAPIAuthentication",
        "AuthenticationMethods any\nGSSAPIAuthentication yes\n",
    ),
    // Only an old server speaks it.
    set("Protocol", "Protocol 2,1\n"),
    set("Ciphers", "Ciphers aes256-ctr,3des-cbc\n"),
    // Some ciphers need none of these.
    set(
        "MACs",
        "Ciphers aes256-ctr,3des-cbc\nMACs hmac-sha2-256,hmac-md5\n",
    ),
    set(
        "KexAlgorithms",
        "KexAlgorithms curve25519-sha256,diffie-hellman-group1-sha1\n",
    ),
    set(
        "MaxAuthTries",
        "AuthenticationMethods any\nPasswordAuthentication yes\nMaxAuthTries 100000\n",
    ),
    set("LoginGraceTime", "LoginGraceTime 100000\n"),
    set("MaxStartups", "MaxStartups 100:30:1000\n"),
    set("MaxSessions", "MaxSessions 100000\n"),
    // The kernel can ask as well.
    set(
        "ClientAliveInterval",
        "TCPKeepAlive no\nClientAliveInterval 100000\n",
    ),
    set(
        "ClientAliveCountMax",
        "ClientAliveInterval 100000\nClientAliveCountMax 100000\n",
    ),
    // Where all forwarding is off, a line for one kind changes nothing, and
    // without this program no windows are passed on.
    set(
        "X11Forwarding",
        "DisableForwarding no\nX11Forwarding yes\nXAuthLocation /usr/bin/xauth\n",
    ),
    set(
        "DisableForwarding",
        "DisableForwarding no\nPermitOpen any\nAllowTcpForwarding yes\n",
    ),
    // Any name will do.
    set("AllowUsers", "AllowUsers *\n"),
    set("LogLevel", "LogLevel QUIET\n"),
];

/// Where a kernel looks at no signature nobody asks for more about them.
#[cfg(test)]
pub(crate) const OF_SIGNATURES: [&str; 3] = [
    "CONFIG_MODULE_SIG_ALL",
    "CONFIG_MODULE_SIG_FORCE",
    "CONFIG_MODULE_SIG_HASH",
];

/// The configuration of a kernel without any protection, and the rows it
/// breaks.
#[cfg(test)]
pub(crate) fn all_wrong(machine: u16, old: bool) -> (String, std::collections::BTreeSet<String>) {
    let mut text = protected("6.12.1", machine, old);
    let built = built(machine, old);
    for one in &built {
        text = one.broken(&text);
    }
    (text, built.iter().map(|one| one.row.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elf::X86_64;
    use crate::facts::kernel::make;
    use crate::little::Little;
    use crate::report::RuleResult;
    use std::collections::BTreeSet;

    fn asked(version: &str, config: &str) -> RuleResult {
        let little = Little::new();
        little
            .file(&format!("/boot/vmlinuz-{version}"), 0o644, make(version))
            .file(&format!("/boot/config-{version}"), 0o644, config)
            .file("/sbin/modprobe", 0o755, "x");
        let rules = little.look(None);
        let own = rules.into_iter().find(|rule| rule.id == "kernel-settings");
        own.unwrap()
    }

    #[test]
    fn the_exam_breaks_every_row_a_new_kernel_has() {
        for (machine, least) in [(X86_64, 60), (AARCH64, 55)] {
            let (text, mut rows) = all_wrong(machine, false);
            let found = |text: &str| -> BTreeSet<String> {
                let result = asked("6.12.1", text);
                let found: BTreeSet<String> = result.findings.into_iter().map(|f| f.what).collect();
                assert_eq!(result.count as usize, found.len());
                found
            };
            for row in OF_SIGNATURES {
                assert!(rows.remove(row));
            }
            assert_eq!(found(&text), rows);
            let all = built(machine, false).into_iter();
            for alone in all.filter(|one| OF_SIGNATURES.contains(&one.row)) {
                let text = alone.broken(&protected("6.12.1", machine, false));
                assert_eq!(found(&text), [alone.row.to_string()].into());
            }
            assert!(rows.len() >= least, "{machine}: {}", rows.len());
        }
    }

    /// Or a row that is planted alone would not be.
    #[test]
    fn a_kernel_with_all_the_right_lines_has_nothing_wrong() {
        for machine in [X86_64, AARCH64] {
            for (version, old) in [("6.12.1", false), ("5.4.1", true)] {
                let result = asked(version, &protected(version, machine, old));
                assert_eq!(result.findings, [], "{version}");
                // Where the page at a fixed address is not made, nobody asks how.
                let held = result.held.len() + usize::from(machine == X86_64);
                assert!(
                    old || held == built(machine, old).len(),
                    "{version}: {held}"
                );
                assert!(!old || result.held.iter().any(|row| row == ON_OLD[0].0));
            }
        }
    }

    #[test]
    fn there_is_one_for_every_row_there_is() {
        let of = |rule: &str| -> BTreeSet<&str> {
            let all = crate::requirements()
                .into_iter()
                .filter(|one| one.rule == rule);
            all.filter_map(|one| one.id).collect()
        };
        let own: BTreeSet<&str> = SET.iter().map(|one| one.row).collect();
        assert_eq!((own.len(), &own), (SET.len(), &of("ssh-server-settings")));
        let own = [X86_64, AARCH64].map(|machine| built(machine, true));
        let own: BTreeSet<&str> = own.iter().flatten().map(|one| one.row).collect();
        assert_eq!(own, of("kernel-settings"));
        assert!(ON_OLD.iter().all(|(row, _)| is_of_old_ones(row)) && !is_of_old_ones(ON[0]));
    }
}
