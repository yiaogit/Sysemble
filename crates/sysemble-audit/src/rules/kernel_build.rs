//! `kernel-settings`: how the kernels on the disk were configured when they
//! were built.
//!
//! The requirements are those of ANSSI's "Configuration recommendations of a
//! GNU/Linux system" (BP-028, R15 to R27), as the SCAP Security Guide lists
//! them, and of the Kernel Self-Protection Project's recommended settings.
//! Three things are added that a list for one release does not need: from
//! which release on a setting exists, until when, and for which processors.
//! A kernel is not blamed for a setting it does not have.
//!
//! What every distribution leaves switched on because somebody needs it
//! (hibernation, `kexec`, 32-bit programs) is `low`.
//!
//! Left out: `CONFIG_MODULE_SIG_KEY`, which names a file on the machine the
//! kernel was built on, and `CONFIG_IPV6`, which is no protection.

use std::collections::{BTreeMap, BTreeSet};

use super::kernel::without_a_kernel;
use super::table::{row, verdict, Answer, Row};
use super::Verdict;
use crate::catalogue::Severity;
use crate::facts::kernel::{Config, Modules};
use crate::facts::kernel_line::Word;
use crate::facts::modprobe::{asked, Asked, Driver};
use crate::facts::startup::by_a_list::ByAList;
use crate::facts::{restarts, Facts};
use crate::text::{listed, shown};

#[derive(Clone, Copy)]
enum Wanted {
    /// One of these is built in. The first one is what it is called today,
    /// the others are older names, or other settings that do the same.
    On(&'static [&'static str]),
    /// None of these is there, not as a module either.
    Off(&'static [&'static str]),
    /// It has one of these values.
    Value(&'static str, &'static [&'static str]),
    /// It is a number that is not smaller; the second for 32-bit and ARM.
    AtLeast(&'static str, u64, u64),
    /// So many seconds at most, or at once, which is less than zero. Zero is
    /// never.
    Seconds(&'static str, i64),
}

/// Processors a setting exists for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum On {
    All,
    X86,
    X86With64,
    Arm64,
    /// 64 bits, of the common kinds.
    Wide,
}

pub(crate) struct Build {
    pub row: Row,
    wanted: Wanted,
    /// The releases that have it: from the first, up to but not the second.
    from: (u32, u32),
    until: (u32, u32),
    on: On,
    /// Only with a kernel that can load modules.
    modules: bool,
    /// Another setting that this one says more about: where it is switched off,
    /// there is no such device file, no call and no page of that kind, and there
    /// are no signatures and no messages.
    about: Option<&'static str>,
    /// A security module by this name: since 5.1 the kernel asks only those on
    /// its list, `CONFIG_LSM`.
    asked: Option<&'static str>,
}

const EVER: (u32, u32) = (0, 0);
const ON: (u32, u32) = (u32::MAX, 0);

const fn build(row: Row, wanted: Wanted, from: (u32, u32), on: On) -> Build {
    Build {
        row,
        wanted,
        from,
        until: ON,
        on,
        modules: false,
        about: None,
        asked: None,
    }
}

impl Build {
    const fn until(mut self, until: (u32, u32)) -> Build {
        self.until = until;
        self
    }

    const fn with_modules(mut self) -> Build {
        self.modules = true;
        self
    }

    const fn about(mut self, other: &'static str) -> Build {
        self.about = Some(other);
        self
    }

    const fn asked_as(mut self, name: &'static str) -> Build {
        self.asked = Some(name);
        self
    }
}

use On::{All, Arm64, Wide, X86With64, X86};
use Wanted::{AtLeast, Off, Seconds, Value};

#[rustfmt::skip]
pub(crate) const TABLE: &[Build] = &[
    // ---- Memory: what is code is not written to, and the other way round.
    build(row!("CONFIG_STRICT_KERNEL_RWX", Medium,
        "The kernel's code cannot be written to, and its data cannot be run",
        "Code in the kernel can be written over once somebody can write anywhere.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R15"], ["kernel_config_strict_kernel_rwx"]),
        // Code that is run from where it is stored cannot be written to at all.
        Wanted::On(&["CONFIG_STRICT_KERNEL_RWX", "CONFIG_DEBUG_RODATA", "CONFIG_XIP_KERNEL"]), (4, 6), All),
    build(row!("CONFIG_STRICT_MODULE_RWX", Medium,
        "The code of modules cannot be written to, and their data cannot be run",
        "The code of a driver can be written over once somebody can write anywhere.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R18"], ["kernel_config_strict_module_rwx"]),
        Wanted::On(&["CONFIG_STRICT_MODULE_RWX", "CONFIG_DEBUG_SET_MODULE_RONX"]), (4, 6), All).with_modules(),
    build(row!("CONFIG_DEBUG_WX", Medium,
        "The kernel looks for memory that is both written to and run when it starts",
        "Memory that can be both written to and run, and that the kernel left so when it started, goes unseen.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R15"], ["kernel_config_debug_wx"]),
        Wanted::On(&["CONFIG_CHECK_WX", "CONFIG_DEBUG_WX"]), (4, 10), Wide),
    build(row!("CONFIG_VMAP_STACK", Medium,
        "The kernel's stacks have a gap behind them",
        "A stack that grows too long can write over what lies next to it.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R15"], ["kernel_config_vmap_stack"]),
        Wanted::On(&["CONFIG_VMAP_STACK"]), (4, 14), Wide),
    build(row!("CONFIG_SCHED_STACK_END_CHECK", Medium,
        "The kernel notices when a stack has grown over its end",
        "A stack of the kernel that has grown over its end goes unseen, and the kernel goes on with other data than its own.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R15"], ["kernel_config_sched_stack_end_check"]),
        // With a gap behind the stack the processor notices it.
        Wanted::On(&["CONFIG_SCHED_STACK_END_CHECK", "CONFIG_VMAP_STACK"]), (3, 18), All),
    build(row!("CONFIG_STACKPROTECTOR_STRONG", Medium,
        "Functions of the kernel notice when their stack was written over",
        "A copy that is too long can change what lies behind it on the stack, and nobody notices.",
        [etsi "MI-ISO-7", nist "SI-16", anssi "R15"], ["kernel_config_stackprotector", "kernel_config_stackprotector_strong"]),
        Wanted::On(&["CONFIG_STACKPROTECTOR_STRONG", "CONFIG_CC_STACKPROTECTOR_STRONG", "CONFIG_CC_STACKPROTECTOR_AUTO"]), (3, 14), All),
    build(row!("CONFIG_FORTIFY_SOURCE", Medium,
        "The kernel checks the length of what it copies where it knows it",
        "A copy inside the kernel that is too long goes through, also where the length is known.",
        [etsi "MI-ISO-7", nist "SI-16", anssi "R15"], ["kernel_config_fortify_source"]),
        Wanted::On(&["CONFIG_FORTIFY_SOURCE"]), (4, 13), Wide),
    build(row!("CONFIG_HARDENED_USERCOPY", Medium,
        "The kernel checks what it copies to and from programs",
        "A wrong length can give a program parts of the kernel's memory, or let it write there.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R15"], ["kernel_config_hardened_usercopy"]),
        Wanted::On(&["CONFIG_HARDENED_USERCOPY"]), (4, 8), All),
    build(row!("CONFIG_HARDENED_USERCOPY_FALLBACK", Medium,
        "Copies to and from programs that fail the check are stopped, not only written down",
        "A copy of something in the kernel that was never meant for programs is only written down, and goes through.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R15"], ["kernel_config_hardened_usercopy_fallback"]),
        Off(&["CONFIG_HARDENED_USERCOPY_FALLBACK"]), EVER, All),
    build(row!("CONFIG_INIT_ON_ALLOC_DEFAULT_ON", Medium,
        "Memory is empty when the kernel hands it out",
        "What was in a piece of memory before can get out where the kernel forgets to fill what it hands on.",
        [etsi "MI-ISO-2", nist "SC-4"], []),
        // What is emptied when it comes back is empty when it goes out.
        Wanted::On(&["CONFIG_INIT_ON_ALLOC_DEFAULT_ON", "CONFIG_INIT_ON_FREE_DEFAULT_ON"]), (5, 3), All),
    build(row!("CONFIG_INIT_ON_FREE_DEFAULT_ON", Low,
        "Memory is emptied as soon as the kernel gets it back",
        "Keys and passwords can stay in memory that is free until something else is written over them.",
        [etsi "MI-ISO-2", nist "SC-4", anssi "R17"],
        ["kernel_config_page_poisoning", "kernel_config_page_poisoning_no_sanity", "kernel_config_page_poisoning_zero"]),
        // Older kernels had `CONFIG_PAGE_POISONING_ZERO`, which does nothing
        // until somebody starts them with `page_poison=1`.
        Wanted::On(&["CONFIG_INIT_ON_FREE_DEFAULT_ON"]), (5, 3), All),
    build(row!("CONFIG_INIT_STACK_ALL_ZERO", Medium,
        "Variables on the kernel's stack are empty when a function begins",
        "What another function of the kernel left on the stack can get out, or be taken for a value.",
        [etsi "MI-ISO-7", nist "SI-16", anssi "R21"], ["kernel_config_gcc_plugin_structleak", "kernel_config_gcc_plugin_structleak_byref_all"]),
        Wanted::On(&["CONFIG_INIT_STACK_ALL_ZERO", "CONFIG_INIT_STACK_ALL_PATTERN", "CONFIG_INIT_STACK_ALL",
                     "CONFIG_GCC_PLUGIN_STRUCTLEAK_BYREF_ALL"]), (4, 14), All),
    build(row!("CONFIG_KSTACK_ERASE", Low,
        "The kernel's stack is emptied after every call",
        "What a call of the kernel leaves on its stack stays there until something else is written over it.",
        [etsi "MI-ISO-7", nist "SI-16", anssi "R21"], ["kernel_config_gcc_plugin_stackleak"]),
        Wanted::On(&["CONFIG_KSTACK_ERASE", "CONFIG_GCC_PLUGIN_STACKLEAK"]), (4, 20), Wide),
    build(row!("CONFIG_ZERO_CALL_USED_REGS", Low,
        "Registers are emptied when a function of the kernel returns",
        "What a function of the kernel leaves in the registers of the processor helps to put an attack together.",
        [etsi "MI-ISO-7", nist "SI-16"], []),
        Wanted::On(&["CONFIG_ZERO_CALL_USED_REGS"]), (5, 15), Wide),
    build(row!("CONFIG_RANDSTRUCT", Low,
        "The kernel's own data is laid out differently in every build",
        "An attack that knows the source knows where each thing lies in the kernel's data.",
        [etsi "MI-ISO-7", nist "SC-30(2)", anssi "R21"], ["kernel_config_gcc_plugin_randstruct"]),
        Wanted::On(&["CONFIG_RANDSTRUCT", "CONFIG_RANDSTRUCT_FULL", "CONFIG_RANDSTRUCT_PERFORMANCE",
                     "CONFIG_GCC_PLUGIN_RANDSTRUCT"]), (4, 13), All),
    build(row!("CONFIG_GCC_PLUGIN_LATENT_ENTROPY", Low,
        "The kernel gathers chance from its own start",
        "Small systems can have gathered little chance (entropy) at their first start, when they make their keys.",
        [etsi "MI-CRYP", nist "SC-12", anssi "R21"], ["kernel_config_gcc_plugin_latent_entropy"]),
        // Since 5.4 a kernel makes its own chance when somebody waits for it.
        Wanted::On(&["CONFIG_GCC_PLUGIN_LATENT_ENTROPY"]), (4, 9), All).until((5, 4)),
    build(row!("CONFIG_REFCOUNT_FULL", Medium,
        "Counters of the kernel do not run over",
        "A counter that starts again at zero frees memory that is still used.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R15"], ["kernel_config_refcount_full"]),
        // For x86 there was another way to do it.
        Wanted::On(&["CONFIG_REFCOUNT_FULL", "CONFIG_ARCH_HAS_REFCOUNT"]), (4, 13), All).until((5, 5)),
    // ---- The kernel's own store of memory.
    build(row!("CONFIG_SLAB_FREELIST_RANDOM", Medium,
        "Pieces of memory are handed out in no order anybody can foresee",
        "An attack can tell which piece of the kernel's memory will lie next to which.",
        [etsi "MI-ISO-7", nist "SC-30(2)", anssi "R17"], ["kernel_config_slab_freelist_random"]),
        Wanted::On(&["CONFIG_SLAB_FREELIST_RANDOM"]), (4, 7), All),
    build(row!("CONFIG_SLAB_FREELIST_HARDENED", Medium,
        "The lists of free memory are protected against being written over",
        "One wrong write can make the kernel hand out memory that is in use.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R17"], ["kernel_config_slab_freelist_hardened"]),
        Wanted::On(&["CONFIG_SLAB_FREELIST_HARDENED"]), (4, 14), All),
    build(row!("CONFIG_SLAB_MERGE_DEFAULT", Low,
        "Pieces of memory for different things are kept apart",
        "The kernel keeps things of different kinds in one store: a mistake with one kind can reach the others.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R17"], ["kernel_config_slab_merge_default"]),
        Off(&["CONFIG_SLAB_MERGE_DEFAULT"]), (4, 13), All),
    build(row!("CONFIG_SLUB_DEBUG", Low,
        "The kernel can be told to check its store of memory",
        "The kernel's checks of its store of memory against wrong writes cannot be switched on, even when they are needed.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R17"], ["kernel_config_slub_debug"]),
        // The other store of older kernels had checks of its own.
        Wanted::On(&["CONFIG_SLUB_DEBUG", "CONFIG_DEBUG_SLAB"]), EVER, All),
    build(row!("CONFIG_RANDOM_KMALLOC_CACHES", Low,
        "Memory for the same size comes from one of several stores",
        "An attack can put its own data into the kernel's memory where it knows that other data of the same size will be.",
        [etsi "MI-ISO-7", nist "SC-30(2)"], []),
        Wanted::On(&["CONFIG_KMALLOC_PARTITION_CACHES", "CONFIG_RANDOM_KMALLOC_CACHES"]), (6, 6), All),
    build(row!("CONFIG_SHUFFLE_PAGE_ALLOCATOR", Low,
        "Pages of memory can be handed out in no order anybody can foresee",
        "An attack can tell which pages of memory the kernel hands out next, and what will lie beside them.",
        [etsi "MI-ISO-7", nist "SC-30(2)"], []),
        Wanted::On(&["CONFIG_SHUFFLE_PAGE_ALLOCATOR"]), (5, 2), All),
    build(row!("CONFIG_COMPAT_BRK", Medium,
        "The heap of a program begins at another address each time",
        "The heap of a program begins right behind it, and many old programs always lie at the same address.",
        [etsi "MI-ISO-7", nist "SC-30(2)", anssi "R17"], ["kernel_config_compat_brk"]),
        Off(&["CONFIG_COMPAT_BRK"]), EVER, All),
    build(row!("CONFIG_DEFAULT_MMAP_MIN_ADDR", Medium,
        "Programs cannot use the first 64 KB of addresses, or 32 KB on ARM",
        "Where the kernel takes an empty pointer for something large, it finds what a program put there, unless the processor forbids it.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R25"], ["kernel_config_default_mmap_min_addr"]),
        AtLeast("CONFIG_DEFAULT_MMAP_MIN_ADDR", 65536, 32768), (2, 6), All),
    // ---- Addresses nobody can know.
    build(row!("CONFIG_RANDOMIZE_BASE", Medium,
        "The kernel lies at another address at every start",
        "An attack that knows the kernel knows where everything in it lies.",
        [etsi "MI-ISO-7", nist "SC-30(2)", anssi "R25"], ["kernel_config_randomize_base"]),
        Wanted::On(&["CONFIG_RANDOMIZE_BASE"]), (4, 6), Wide),
    build(row!("CONFIG_RANDOMIZE_MEMORY", Medium,
        "The kernel's areas of memory lie at other addresses at every start",
        "An attack knows where the kernel keeps the whole memory.",
        [etsi "MI-ISO-7", nist "SC-30(2)", anssi "R25"], ["kernel_config_randomize_memory"]),
        Wanted::On(&["CONFIG_RANDOMIZE_MEMORY"]), (4, 8), X86With64),
    build(row!("CONFIG_RANDOMIZE_KSTACK_OFFSET_DEFAULT", Low,
        "The kernel's stack begins at another place at every call",
        "Where things lie on the kernel's stack is the same at every call.",
        [etsi "MI-ISO-7", nist "SC-30(2)"], []),
        Wanted::On(&["CONFIG_RANDOMIZE_KSTACK_OFFSET_DEFAULT"]), (5, 13), Wide),
    build(row!("CONFIG_LEGACY_VSYSCALL_NONE", Low,
        "No code lies at a fixed address in every program",
        "A page with code lies at the same address in every program, for those from before 2012.",
        [etsi "MI-ISO-7", nist "SC-30(2)", anssi "R15"],
        ["kernel_config_legacy_vsyscall_none", "kernel_config_legacy_vsyscall_emulate", "kernel_config_legacy_vsyscall_xonly"]),
        Wanted::On(&["CONFIG_LEGACY_VSYSCALL_NONE"]), (4, 4), X86With64).about("CONFIG_X86_VSYSCALL_EMULATION"),
    build(row!("CONFIG_X86_VSYSCALL_EMULATION", Low,
        "The kernel cannot make a page at a fixed address for old programs",
        "The page with code at the same address in every program is there, or a start with `vsyscall=` brings it back.",
        [etsi "MI-ISO-7", nist "SC-30(2)", anssi "R15"], ["kernel_config_x86_vsyscall_emulation"]),
        Off(&["CONFIG_X86_VSYSCALL_EMULATION"]), EVER, X86With64),
    build(row!("CONFIG_COMPAT_VDSO", Low,
        "The page the kernel gives to every program lies at another address each time",
        "The page that the kernel gives to every program is at a fixed address, for the sake of old C libraries.",
        [etsi "MI-ISO-7", nist "SC-30(2)", anssi "R15"], ["kernel_config_compat_vdso"]),
        // Since 3.15 it takes the page away from 32-bit programs.
        Off(&["CONFIG_COMPAT_VDSO"]), EVER, X86).until((3, 15)),
    build(row!("CONFIG_ARM64_SW_TTBR0_PAN", Low,
        "The kernel cannot reach the memory of programs by accident, on older processors either",
        "Processors before ARMv8.1 cannot keep the kernel from the memory of programs by themselves: an address that leads there makes it work with what a program wrote.",
        [etsi "MI-ISO-2", nist "SI-16", anssi "R27"], ["kernel_config_arm64_sw_ttbr0_pan"]),
        Wanted::On(&["CONFIG_ARM64_SW_TTBR0_PAN"]), (4, 10), Arm64),
    // ---- What the processor itself gives away.
    build(row!("CONFIG_MITIGATION_PAGE_TABLE_ISOLATION", Medium,
        "The kernel's memory is taken away while a program runs",
        "On processors with the fault called Meltdown a program can read the kernel's memory.",
        [etsi "MI-ISO-6", nist "SC-39", anssi "R25"], ["kernel_config_page_table_isolation"]),
        Wanted::On(&["CONFIG_MITIGATION_PAGE_TABLE_ISOLATION", "CONFIG_PAGE_TABLE_ISOLATION"]), (4, 15), X86With64),
    build(row!("CONFIG_UNMAP_KERNEL_AT_EL0", Medium,
        "The kernel's memory is taken away while a program runs",
        "On processors with the fault called Meltdown a program can read the kernel's memory.",
        [etsi "MI-ISO-6", nist "SC-39", anssi "R27"], ["kernel_config_unmap_kernel_at_el0"]),
        Wanted::On(&["CONFIG_UNMAP_KERNEL_AT_EL0"]), (4, 16), Arm64),
    build(row!("CONFIG_MITIGATION_RETPOLINE", Medium,
        "Jumps of the kernel are built so that a program cannot steer them",
        "On processors with the fault called Spectre and no measure of their own, a program can have code of the kernel tried out, and read what that leaves.",
        [etsi "MI-ISO-6", nist "SC-39", anssi "R15"], ["kernel_config_retpoline"]),
        Wanted::On(&["CONFIG_MITIGATION_RETPOLINE", "CONFIG_RETPOLINE"]), (4, 15), X86),
    build(row!("CONFIG_CPU_MITIGATIONS", Medium,
        "The kernel works around the known faults of processors",
        "The kernel has no measures against the known faults of processors built in.",
        [etsi "MI-ISO-6", nist "SC-39"], []),
        Wanted::On(&["CONFIG_CPU_MITIGATIONS", "CONFIG_SPECULATION_MITIGATIONS"]), (5, 19), X86),
    // ---- When something is wrong already.
    build(row!("CONFIG_BUG", Medium,
        "The kernel says where it found itself in the wrong",
        "The kernel says nothing about smaller mistakes of its own and goes on, and after a big one it does not name the place in its source.",
        [etsi "MI-ISO-2", nist "SI-11", anssi "R19"], ["kernel_config_bug"]),
        Wanted::On(&["CONFIG_BUG"]), EVER, All),
    build(row!("CONFIG_BUG_ON_DATA_CORRUPTION", Medium,
        "The kernel stops when it finds its own data broken",
        "Where the kernel finds its own data broken it writes a line about it at most, and goes on.",
        [etsi "MI-ISO-2", nist "SI-7", anssi "R16"], ["kernel_config_bug_on_data_corruption"]),
        Wanted::On(&["CONFIG_BUG_ON_DATA_CORRUPTION"]), (4, 10), All),
    build(row!("CONFIG_LIST_HARDENED", Low,
        "The kernel checks its lists before it changes them",
        "One wrong write can let an attack write anywhere else.",
        [etsi "MI-ISO-2", nist "SI-7", anssi "R16"], ["kernel_config_debug_list"]),
        Wanted::On(&["CONFIG_LIST_HARDENED", "CONFIG_DEBUG_LIST"]), (2, 6), All),
    build(row!("CONFIG_DEBUG_CREDENTIALS", Low,
        "The kernel checks the record of who a program runs as",
        "A record that is still used after it was given back goes unnoticed, and can make a program run as root.",
        [etsi "MI-PRIV", nist "SI-7", anssi "R16"], ["kernel_config_debug_credentials"]),
        Wanted::On(&["CONFIG_DEBUG_CREDENTIALS"]), (2, 6), All).until((6, 7)),
    build(row!("CONFIG_DEBUG_NOTIFIERS", Low,
        "The kernel checks whom it is about to call",
        "The kernel keeps lists of what it has to call: one that was written over can make it call something else.",
        [etsi "MI-ISO-2", nist "SI-7", anssi "R16"], ["kernel_config_debug_notifiers"]),
        Wanted::On(&["CONFIG_DEBUG_NOTIFIERS"]), (2, 6), All),
    build(row!("CONFIG_DEBUG_SG", Low,
        "The kernel checks the lists of memory it gives to devices",
        "One rough check of the lists that say where a device may write is missing.",
        [etsi "MI-ISO-2", nist "SI-7", anssi "R16"], ["kernel_config_debug_sg"]),
        Wanted::On(&["CONFIG_DEBUG_SG"]), (2, 6), All),
    build(row!("CONFIG_PANIC_ON_OOPS", Low,
        "The kernel starts anew after a mistake of its own",
        "After a mistake of its own the kernel goes on in a state nobody has thought of, and an attack gets to try again.",
        [etsi "MI-CSFR", nist "SC-24", anssi "R19"], ["kernel_config_panic_on_oops"]),
        Wanted::On(&["CONFIG_PANIC_ON_OOPS"]), (3, 5), All),
    // R19 of ANSSI's guide asks for `-1`, which holds here, and says that it is
    // there to keep the machine from starting again: it does the opposite. So
    // that number is not named.
    build(row!("CONFIG_PANIC_TIMEOUT", Low,
        "A kernel that has stopped starts again by itself within ten minutes",
        "A system whose kernel has stopped stands still until somebody comes, unless the machine has a watchdog that is in use.",
        [etsi "MI-CSFR", nist "SC-24"], ["kernel_config_panic_timeout"]),
        Seconds("CONFIG_PANIC_TIMEOUT", 600), (3, 14), All),
    // ---- What programs may ask of it.
    build(row!("CONFIG_SECCOMP_FILTER", Medium,
        "Programs can give up calls to the kernel they do not need",
        "No service can be kept from calls it does not need: a hole in one reaches all of the kernel.",
        [etsi "MI-ISO-1", nist "SC-39", anssi "R20"], ["kernel_config_seccomp", "kernel_config_seccomp_filter"]),
        Wanted::On(&["CONFIG_SECCOMP_FILTER"]), (3, 5), All),
    build(row!("CONFIG_SECURITY", Medium,
        "The kernel can ask a security module before it allows something",
        "Neither AppArmor, SELinux nor any other of its kind can be used.",
        [etsi "MI-ISO-5", nist "AC-3", anssi "R20"], ["kernel_config_security"]),
        Wanted::On(&["CONFIG_SECURITY"]), EVER, All),
    build(row!("CONFIG_SECURITY_WRITABLE_HOOKS", Low,
        "Security modules cannot be switched off while the system runs",
        "One write in the kernel can take away all that its security modules forbid.",
        [etsi "MI-ISO-5", nist "AC-3", anssi "R20"], ["kernel_config_security_writable_hooks"]),
        Off(&["CONFIG_SECURITY_WRITABLE_HOOKS"]), (4, 12), All),
    build(row!("CONFIG_SECURITY_YAMA", Medium,
        "The kernel can keep programs from looking into each other",
        "A program can read the memory of others of the same account, with the passwords in it.",
        [etsi "MI-ISO-2", nist "AC-3", anssi "R20"], ["kernel_config_security_yama"]),
        Wanted::On(&["CONFIG_SECURITY_YAMA"]), (3, 4), All).asked_as("yama"),
    build(row!("CONFIG_SECURITY_LANDLOCK", Low,
        "Programs can shut themselves in without root's help",
        "A program that wants to give up rights to files has no simple way to do that.",
        [etsi "MI-ISO-1", nist "SC-39"], []),
        Wanted::On(&["CONFIG_SECURITY_LANDLOCK"]), (5, 13), All).asked_as("landlock"),
    build(row!("CONFIG_SECURITY_LOCKDOWN_LSM", Low,
        "Root can be kept from changing the running kernel",
        "Whoever becomes root also gets the kernel.",
        [etsi "MI-ISO-1", nist "AC-6"], []),
        Wanted::On(&["CONFIG_SECURITY_LOCKDOWN_LSM"]), (5, 4), All).asked_as("lockdown"),
    build(row!("CONFIG_SECURITY_DMESG_RESTRICT", Medium,
        "Only root reads the kernel's messages",
        "Every account can read the kernel's messages: they tell which faults the machine has, and some give away where something lies in the kernel.",
        [etsi "MI-PDDI-2", nist "SI-11", anssi "R15"], ["kernel_config_security_dmesg_restrict"]),
        Wanted::On(&["CONFIG_SECURITY_DMESG_RESTRICT"]), (2, 6), All).about("CONFIG_PRINTK"),
    build(row!("CONFIG_BPF_UNPRIV_DEFAULT_OFF", Medium,
        "Only root gives the kernel programs to run",
        "Every program can give the kernel programs to run, and holes in what checks these have been found again and again.",
        [etsi "MI-PDDI-2", nist "AC-6"], []),
        Wanted::On(&["CONFIG_BPF_UNPRIV_DEFAULT_OFF"]), (5, 13), All).about("CONFIG_BPF_SYSCALL"),
    build(row!("CONFIG_BPF_JIT_ALWAYS_ON", Low,
        "The kernel translates the programs it is given and never interprets them",
        "On processors that guess what comes next, and where nothing else works around that, what the kernel interprets such programs with can be made to read any memory.",
        [etsi "MI-ISO-6", nist "SC-39"], []),
        Wanted::On(&["CONFIG_BPF_JIT_ALWAYS_ON"]), (4, 15), Wide),
    build(row!("CONFIG_LDISC_AUTOLOAD", Low,
        "Programs cannot make the kernel load rare drivers for terminals",
        "Every program can have the kernel load code that hardly anybody uses.",
        [etsi "MI-ISO-1", nist "CM-7"], []),
        Off(&["CONFIG_LDISC_AUTOLOAD"]), (5, 1), All).with_modules(),
    build(row!("CONFIG_LEGACY_PTYS", Low,
        "Terminals of the old kind are not there",
        "The number of terminals of the old kind is fixed, and whoever may open them can take all of them.",
        [etsi "MI-ISO-4", nist "CM-7", anssi "R23"], ["kernel_config_legacy_ptys"]),
        Off(&["CONFIG_LEGACY_PTYS"]), EVER, All),
    build(row!("CONFIG_MODIFY_LDT_SYSCALL", Low,
        "Programs cannot change the processor's tables of segments",
        "A call to the kernel that hardly any program needs (`modify_ldt`) reaches difficult code in it.",
        [etsi "MI-ISO-2", nist "CM-7", anssi "R25"], ["kernel_config_modify_ldt_syscall"]),
        Off(&["CONFIG_MODIFY_LDT_SYSCALL"]), EVER, X86),
    build(row!("CONFIG_IA32_EMULATION", Low,
        "The kernel does not run 32-bit programs",
        "The kernel's second set of calls, for 32-bit programs, is there to be attacked, whether it is used or not.",
        [etsi "MI-ISO-1", nist "CM-7", anssi "R25"], ["kernel_config_ia32_emulation"]),
        Off(&["CONFIG_IA32_EMULATION"]), EVER, X86With64),
    build(row!("CONFIG_BINFMT_MISC", Low,
        "The kernel cannot be taught to start other kinds of files",
        "Whoever may write to `/proc/sys/fs/binfmt_misc` decides which program starts for a file.",
        [etsi "MI-ISO-1", nist "CM-7", anssi "R23"], ["kernel_config_binfmt_misc"]),
        Off(&["CONFIG_BINFMT_MISC"]), EVER, All),
    // ---- Ways around it.
    build(row!("CONFIG_STRICT_DEVMEM", Medium,
        "The memory cannot be read and written through a device file",
        "Whoever becomes root can read and change the memory of the kernel and of all programs.",
        [etsi "MI-ISO-2", nist "SC-39"], []),
        Wanted::On(&["CONFIG_STRICT_DEVMEM"]), (2, 6), Wide).about("CONFIG_DEVMEM"),
    build(row!("CONFIG_DEVKMEM", Low,
        "There is no device file for the kernel's memory",
        "Whoever becomes root can read and change the kernel's memory.",
        [etsi "MI-ISO-2", nist "SC-39", anssi "R15"], ["kernel_config_devkmem"]),
        Off(&["CONFIG_DEVKMEM"]), EVER, All),
    build(row!("CONFIG_PROC_KCORE", Low,
        "The kernel's memory cannot be read as a file",
        "Whoever becomes root can read the kernel's memory in `/proc/kcore`.",
        [etsi "MI-PDDI-2", nist "SC-39", anssi "R15"], ["kernel_config_proc_kcore"]),
        Off(&["CONFIG_PROC_KCORE"]), EVER, All),
    build(row!("CONFIG_ACPI_CUSTOM_METHOD", Low,
        "The firmware's code cannot be replaced while the system runs",
        "Whoever becomes root can replace code of the firmware, and write anywhere in the kernel with it.",
        [etsi "MI-PDDI-2", nist "CM-7", anssi "R15"], ["kernel_config_acpi_custom_method"]),
        Off(&["CONFIG_ACPI_CUSTOM_METHOD"]), EVER, All),
    build(row!("CONFIG_DEBUG_FS", Low,
        "The kernel's files for its developers are not there",
        "In the kernel's files for its developers drivers show and take what nobody has checked for safety.",
        [etsi "MI-PDDI-2", nist "CM-7", anssi "R15"], ["kernel_config_debug_fs"]),
        Off(&["CONFIG_DEBUG_FS"]), EVER, All),
    build(row!("CONFIG_KEXEC", Low,
        "The running kernel cannot start another one that nobody has signed",
        "Whoever becomes root can start a kernel of his own, past every signature.",
        [etsi "MI-ISO-1", nist "CM-7", anssi "R23"], ["kernel_config_kexec"]),
        Off(&["CONFIG_KEXEC"]), EVER, All),
    build(row!("CONFIG_HIBERNATION", Low,
        "The memory is never written to the disk as a whole",
        "Where there is swap space that is not encrypted, the whole memory can be written to it with the keys and passwords in it, and what is read back can be changed there.",
        [etsi "MI-ACSD", nist "CM-7", anssi "R23"], ["kernel_config_hibernation"]),
        Off(&["CONFIG_HIBERNATION"]), EVER, All),
    // ---- Modules.
    build(row!("CONFIG_MODULE_SIG", Medium,
        "The kernel can check who made a module",
        "The kernel cannot tell who made a module: any one fits, also one that hides itself.",
        [etsi "MI-SUVI", nist "SI-7(15)", anssi "R18"], ["kernel_config_module_sig"]),
        Wanted::On(&["CONFIG_MODULE_SIG"]), (3, 7), All).with_modules(),
    build(row!("CONFIG_MODULE_SIG_ALL", Low,
        "The build of the kernel signs its modules",
        "The build of the kernel signs no module by itself: whether all have a signature goes by who puts them together.",
        [etsi "MI-SUVI", nist "SI-7(15)", anssi "R18"], ["kernel_config_module_sig_all"]),
        Wanted::On(&["CONFIG_MODULE_SIG_ALL"]), (3, 8), All).with_modules().about("CONFIG_MODULE_SIG"),
    build(row!("CONFIG_MODULE_SIG_FORCE", Low,
        "The kernel loads only modules with a good signature",
        "A module without a good signature is loaded all the same.",
        [etsi "MI-SUVI", nist "SI-7(15)", anssi "R18"], ["kernel_config_module_sig_force"]),
        Wanted::On(&["CONFIG_MODULE_SIG_FORCE"]), (3, 7), All).with_modules().about("CONFIG_MODULE_SIG"),
    build(row!("CONFIG_MODULE_SIG_HASH", Medium,
        "The signatures of modules are made with a hash of the kind SHA-2 or SHA-3",
        "Two modules with the same SHA-1 hash can be made, and a signature for one fits the other.",
        [etsi "MI-CRYP", nist "SC-13", anssi "R18"], ["kernel_config_module_sig_hash", "kernel_config_module_sig_sha512"]),
        Value("CONFIG_MODULE_SIG_HASH", &["\"sha224\"", "\"sha256\"", "\"sha384\"", "\"sha512\"",
                                          "\"sha3-256\"", "\"sha3-384\"", "\"sha3-512\""]), (3, 7), All)
        .with_modules().about("CONFIG_MODULE_SIG"),
    // ---- The network.
    build(row!("CONFIG_SYN_COOKIES", Medium,
        "The kernel answers under a flood of connections that are never finished",
        "A few machines can keep everybody else from connecting.",
        [etsi "MI-AVNT", nist "SC-5", anssi "R22"], ["kernel_config_syn_cookies"]),
        Wanted::On(&["CONFIG_SYN_COOKIES"]), EVER, All),
];

/// The processor a kernel was configured for.
fn processor(config: &Config) -> &'static str {
    [
        ("CONFIG_X86_64", "x86_64"),
        ("CONFIG_X86_32", "x86"),
        ("CONFIG_ARM64", "arm64"),
        ("CONFIG_ARM", "arm"),
        ("CONFIG_RISCV", "riscv"),
    ]
    .iter()
    .find(|(option, _)| config.is(option, "y"))
    .map_or("", |(_, name)| *name)
}

/// The newest release whose settings this table was held against, name by name.
const HELD_AGAINST: (u32, u32) = (7, 4);

/// The releases that brought today's name of something older kernels have too.
const NAMED_SINCE: &[(&str, (u32, u32))] = &[
    ("CONFIG_CHECK_WX", (7, 4)),
    ("CONFIG_CPU_MITIGATIONS", (6, 9)),
    ("CONFIG_INIT_STACK_ALL_ZERO", (5, 9)),
    ("CONFIG_KMALLOC_PARTITION_CACHES", (7, 2)),
    ("CONFIG_KSTACK_ERASE", (6, 17)),
    ("CONFIG_LIST_HARDENED", (6, 6)),
    ("CONFIG_MITIGATION_PAGE_TABLE_ISOLATION", (6, 9)),
    ("CONFIG_MITIGATION_RETPOLINE", (6, 9)),
    ("CONFIG_RANDSTRUCT", (5, 19)),
    ("CONFIG_STACKPROTECTOR_STRONG", (4, 18)),
    ("CONFIG_STRICT_KERNEL_RWX", (4, 11)),
    ("CONFIG_STRICT_MODULE_RWX", (4, 11)),
];

/// What a kernel calls something that it has not: by its own words, or by what
/// it was called when it was made.
fn called<'a>(options: &'a [&'a str], config: &Config) -> &'a str {
    let since = |option: &str| {
        let named = NAMED_SINCE.iter().find(|(name, _)| *name == option);
        named.map_or(EVER, |(_, since)| *since)
    };
    let its_own = options.iter().find(|option| config.is_off(option));
    let known = |option: &&&str| config.source.is_none_or(|source| source >= since(option));
    its_own
        .or_else(|| options.iter().find(known))
        .unwrap_or(&options[0])
}

/// Whether a row holds with this word on the kernel's line; `None` when the word
/// is about something else.
#[rustfmt::skip]
fn switched(row: &str, word: &str) -> Option<bool> {
    let (key, value) = word.split_once('=').unwrap_or((word, ""));
    let key = key.replace('-', "_");
    let on = matches!(value, "1" | "on" | "y" | "yes" | "true");
    let off = matches!(value, "0" | "off" | "n" | "no" | "false");
    let either = || (on || off).then_some(on);
    match (row, &key[..]) {
        ("CONFIG_INIT_ON_ALLOC_DEFAULT_ON", "init_on_alloc")
        | ("CONFIG_INIT_ON_FREE_DEFAULT_ON", "init_on_free")
        | ("CONFIG_RANDOMIZE_KSTACK_OFFSET_DEFAULT", "randomize_kstack_offset")
        | ("CONFIG_HARDENED_USERCOPY", "hardened_usercopy") => either(),
        ("CONFIG_INIT_ON_ALLOC_DEFAULT_ON", "init_on_free") => on.then_some(true),
        ("CONFIG_HARDENED_USERCOPY_FALLBACK", "slab_common.usercopy_fallback") => off.then_some(true),
        ("CONFIG_BUG_ON_DATA_CORRUPTION", "panic_on_warn") => on.then_some(true),
        ("CONFIG_SLAB_MERGE_DEFAULT", "slab_nomerge" | "slub_nomerge") => Some(true),
        ("CONFIG_SLAB_MERGE_DEFAULT", "slab_merge" | "slub_merge") => Some(false),
        ("CONFIG_RANDOMIZE_BASE" | "CONFIG_RANDOMIZE_MEMORY", "nokaslr") => Some(false),
        ("CONFIG_STRICT_KERNEL_RWX" | "CONFIG_STRICT_MODULE_RWX", "rodata") => off.then_some(false),
        ("CONFIG_STRICT_DEVMEM", "iomem") => (value == "relaxed").then_some(false),
        ("CONFIG_LEGACY_VSYSCALL_NONE" | "CONFIG_X86_VSYSCALL_EMULATION", "vsyscall") => Some(value == "none"),
        ("CONFIG_CPU_MITIGATIONS" | "CONFIG_MITIGATION_PAGE_TABLE_ISOLATION" | "CONFIG_MITIGATION_RETPOLINE"
         | "CONFIG_UNMAP_KERNEL_AT_EL0", "mitigations") => off.then_some(false),
        ("CONFIG_MITIGATION_PAGE_TABLE_ISOLATION", "nopti") => Some(false),
        ("CONFIG_MITIGATION_PAGE_TABLE_ISOLATION", "pti") | ("CONFIG_UNMAP_KERNEL_AT_EL0", "kpti") => off.then_some(false),
        ("CONFIG_MITIGATION_RETPOLINE", "nospectre_v2") => Some(false),
        ("CONFIG_MITIGATION_RETPOLINE", "spectre_v2") => off.then_some(false),
        ("CONFIG_PANIC_ON_OOPS", "oops") => (value == "panic").then_some(true),
        ("CONFIG_PANIC_TIMEOUT", "panic") => {
            let seconds = value.parse::<i64>().ok()?;
            Some(seconds < 0 || (1..=600).contains(&seconds))
        }
        ("CONFIG_MODULE_SIG_FORCE", "module.sig_enforce") => (on || value.is_empty()).then_some(true),
        ("CONFIG_LEGACY_PTYS", "pty.legacy_count") => value.parse::<u32>().ok().map(|many| many == 0),
        ("CONFIG_IA32_EMULATION", "ia32_emulation") => (on || off).then_some(off),
        ("CONFIG_DEBUG_FS", "debugfs") => Some(off || value == "no-mount"),
        ("CONFIG_HIBERNATION", "nohibernate") => Some(true),
        ("CONFIG_HIBERNATION", "hibernate") => off.then_some(true),
        _ => None,
    }
}

/// What has to be built into a kernel for it to listen to a word, and the
/// release since which it does.
const LISTENS: &[(&str, &str, (u32, u32))] = &[
    ("debugfs", "CONFIG_DEBUG_FS", (5, 10)),
    ("hardened_usercopy", "CONFIG_HARDENED_USERCOPY", EVER),
    ("ia32_emulation", "CONFIG_IA32_EMULATION", (6, 7)),
    ("module.sig_enforce", "CONFIG_MODULE_SIG", EVER),
    ("pty.legacy_count", "CONFIG_LEGACY_PTYS", EVER),
    (
        "randomize_kstack_offset",
        "CONFIG_RANDOMIZE_KSTACK_OFFSET",
        EVER,
    ),
    ("vsyscall", "CONFIG_X86_VSYSCALL_EMULATION", EVER),
];

/// What follows from a word, where that is something else than what follows from
/// how a kernel was built.
const BY_A_WORD: &[(&str, &str, &str)] = &[
    (
        "CONFIG_CPU_MITIGATIONS",
        "mitigations=",
        "The kernel's measures against the known faults of processors are switched off.",
    ),
    (
        "CONFIG_STRICT_DEVMEM",
        "iomem=",
        "Whoever becomes root can read and write the registers of devices past their drivers.",
    ),
];
const LATE: &str = "The system stands still for longer than ten minutes before it starts again.";

/// Rows about something that can be a module: what that is called, and the names
/// by which programs have the kernel ask for it.
const AS_A_MODULE: &[(&str, &str, &[&str])] = &[
    ("CONFIG_ACPI_CUSTOM_METHOD", "custom_method", &[]),
    ("CONFIG_BINFMT_MISC", "binfmt_misc", &["fs-binfmt_misc"]),
];

/// What a word on the kernel's line comes to for a row.
struct Told<'w> {
    holds: bool,
    word: &'w Word,
    /// Whether the kernels are known to listen to it.
    is_heard: bool,
}

/// Which checks of its store of memory a kernel makes for all that is in there,
/// by the letters that `slub_debug=` has for them.
fn checks(configs: &[&Config], words: &[Word]) -> String {
    const ALL: &str = "FZPU";
    let every = |option: &str| {
        let mut configs = configs.iter();
        configs.len() > 0 && configs.all(|config| config.is(option, "y"))
    };
    if !every("CONFIG_SLUB_DEBUG") {
        return String::new();
    }
    // The second name came with 6.9.
    let mut releases = configs.iter().map(|config| config.source);
    let is_new = releases.all(|release| release.is_some_and(|release| release >= (6, 9)));
    let said = |word: &Word| {
        let by_the_new_name = || word.text.strip_prefix("slab_debug").filter(|_| is_new);
        let rest = word
            .text
            .strip_prefix("slub_debug")
            .or_else(by_the_new_name)?;
        let letters = match rest.strip_prefix('=') {
            None if !rest.is_empty() => return None,
            None | Some("") => ALL.to_string(),
            // What has a name behind it is for that store alone.
            Some(value) => {
                let all = value.split(';').filter(|part| !part.contains(','));
                all.collect::<String>().to_ascii_uppercase()
            }
        };
        Some(if word.sure { letters } else { String::new() })
    };
    let by_itself = if every("CONFIG_SLUB_DEBUG_ON") {
        ALL
    } else {
        ""
    };
    let mut last = words.iter().rev();
    last.find_map(said).unwrap_or(by_itself.to_string())
}

/// Whether every one of these kernels calls only functions of the kind it
/// expects in a place.
fn is_of_one_kind(configs: &[&Config], words: &[Word]) -> bool {
    let is_so = |config: &&Config| {
        let mut names = ["CONFIG_CFI", "CONFIG_CFI_CLANG"].iter();
        names.any(|name| config.is(name, "y")) && !config.is("CONFIG_CFI_PERMISSIVE", "y")
    };
    !configs.is_empty()
        && configs.iter().all(is_so)
        && !words.iter().any(|word| word.text.starts_with("cfi="))
}

/// Built in, and out of reach unless somebody asks for it at the start: the
/// developers' files that nobody can mount, the old terminals of which there are
/// none, and the calls of 32-bit programs.
const KEPT_BACK: &[(&str, &str, &str)] = &[
    ("CONFIG_DEBUG_FS", "CONFIG_DEBUG_FS_ALLOW_NONE", "y"),
    ("CONFIG_DEBUG_FS", "CONFIG_DEBUG_FS_DISALLOW_MOUNT", "y"),
    (
        "CONFIG_IA32_EMULATION",
        "CONFIG_IA32_EMULATION_DEFAULT_DISABLED",
        "y",
    ),
    ("CONFIG_LEGACY_PTYS", "CONFIG_LEGACY_PTY_COUNT", "0"),
];

/// What a kernel that is locked down forbids, however the rest of it was built:
/// from the level `integrity` on, or only at `confidentiality`. The source: who
/// asks `security_locked_down()`.
const LOCKED: &[(&str, &str)] = &[
    ("CONFIG_ACPI_CUSTOM_METHOD", "integrity"),
    ("CONFIG_DEVKMEM", "integrity"),
    ("CONFIG_HIBERNATION", "integrity"),
    ("CONFIG_KEXEC", "integrity"),
    ("CONFIG_MODULE_SIG_FORCE", "integrity"),
    ("CONFIG_PROC_KCORE", "confidentiality"),
    ("CONFIG_STRICT_DEVMEM", "integrity"),
];
const LOCKDOWN: &str = "CONFIG_SECURITY_LOCKDOWN_LSM";
/// What such a kernel leaves of these files can only be read, and by everybody:
/// `debugfs_locked_down()`.
const NEARLY: &str = "CONFIG_DEBUG_FS";
/// The row that something else than the kernel can see to: [`restarts`].
const STARTS_AGAIN: &str = "CONFIG_PANIC_TIMEOUT";
/// Kernels of distributions lock themselves to `integrity` when a machine starts
/// them with Secure Boot: a change of their own.
const BY_SECURE_BOOT: [&str; 2] = [
    "CONFIG_LOCK_DOWN_IN_EFI_SECURE_BOOT",
    "CONFIG_LOCK_DOWN_IN_SECURE_BOOT",
];

/// Whether a kernel asks its lockdown at all.
fn asks_lockdown(config: &Config, words: &[Word]) -> bool {
    let row = TABLE.iter().find(|one| one.row.id == LOCKDOWN);
    row.is_some_and(|row| {
        let built = row.holds(config) == Some(Ok(()));
        let told = row.by_the_line(&[config], words);
        let told = told.filter(|told| told.word.sure && told.is_heard);
        told.map_or(built, |told| told.holds)
    })
}

impl Build {
    fn is_for(&self, processor: &str) -> bool {
        match self.on {
            All => true,
            X86 => processor.starts_with("x86"),
            X86With64 => processor == "x86_64",
            Arm64 => processor == "arm64",
            Wide => matches!(processor, "x86_64" | "arm64"),
        }
    }

    fn options(&self) -> Vec<&'static str> {
        match self.wanted {
            Wanted::On(options) | Off(options) => options.to_vec(),
            Value(option, _) | AtLeast(option, ..) | Seconds(option, _) => vec![option],
        }
    }

    /// Whether the configuration has a line for it, one way or the other.
    fn is_named(&self, config: &Config) -> bool {
        let mut options = self.options().into_iter();
        options.any(|option| config.get(option).is_some() || config.is_off(option))
    }

    /// Whether it can have another name by now: a kernel that is newer than all
    /// that this table was held against has no line for it.
    fn may_be_renamed(&self, config: &Config) -> bool {
        config.source.is_some_and(|source| source > HELD_AGAINST) && !self.is_named(config)
    }

    /// What one kernel says; `None` when it does not have the setting.
    fn holds(&self, config: &Config) -> Option<Result<(), String>> {
        let processor = processor(config);
        let without_modules = self.modules && !config.is("CONFIG_MODULES", "y");
        let about_nothing = self.about.is_some_and(|other| config.is_off(other));
        if !self.is_for(processor) || without_modules || about_nothing {
            return None;
        }
        if let Some(release) = config.source {
            // Kernels of distributions have settings of later releases, and
            // stable releases have lost some that the first of their line had.
            let is_named = self.is_named(config);
            let is_older = release < self.from && !is_named;
            if is_older || release >= self.until || self.until != ON && !is_named {
                return None;
            }
        }
        let on = |option: &&&str| matches!(config.get(option), Some(b"y" | b"m"));
        let says = |option: &str| match config.get(option) {
            Some(value) => format!("`{option}={}`", shown(value)),
            None => format!("`{option}` is not set"),
        };
        let wrong = match self.wanted {
            Wanted::On(options) => {
                let on = options.iter().any(|option| config.is(option, "y"));
                (!on).then(|| match called(options, config) {
                    own if own == self.row.id => says(own),
                    other => format!("{}, as this kernel calls it", says(other)),
                })
            }
            Off(options) => options.iter().find(on).map(|option| says(option)),
            Value(option, values) => {
                let value = config.get(option).map(shown).unwrap_or_default();
                (!values.contains(&value.as_str())).then(|| says(option))
            }
            AtLeast(option, wide, narrow) => {
                let least = if processor == "x86_64" { wide } else { narrow };
                let value = config
                    .get(option)
                    .and_then(|v| shown(v).parse::<u64>().ok());
                (value.is_none_or(|value| value < least)).then(|| says(option))
            }
            Seconds(option, most) => {
                let value = config.get(option).map(shown).unwrap_or_default();
                let value = value.parse::<i64>().unwrap_or(0);
                (value == 0 || value > most).then(|| says(option))
            }
        };
        let kept_back = |(row, option, value): &(&str, &str, &str)| {
            *row == self.row.id && config.get(option) == Some(value.as_bytes())
        };
        let wrong = wrong.filter(|_| !KEPT_BACK.iter().any(kept_back));
        let wrong = wrong.or_else(|| self.by_another_way(config));
        let wrong = wrong.or_else(|| self.without_effect(config));
        Some(wrong.map_or(Ok(()), Err))
    }

    /// A kernel can start another one by a second call, which looks at the
    /// signature only where that was asked for.
    fn by_another_way(&self, config: &Config) -> Option<String> {
        const ASKS: [&str; 2] = ["CONFIG_KEXEC_SIG_FORCE", "CONFIG_KEXEC_VERIFY_SIG"];
        let takes_any = self.row.id == "CONFIG_KEXEC"
            && config.is("CONFIG_KEXEC_FILE", "y")
            && !ASKS.iter().any(|option| config.is(option, "y"));
        takes_any.then(|| format!("`CONFIG_KEXEC_FILE=y` and `{}` is not set", ASKS[0]))
    }

    /// What is built in and does nothing all the same, unless whoever starts
    /// the kernel asks for it.
    fn without_effect(&self, config: &Config) -> Option<String> {
        if let Some(name) = self.asked {
            let list = shown(config.get("CONFIG_LSM")?);
            let on_it = list.trim_matches('"').split(',').any(|one| one == name);
            // One of them can also be asked before all others.
            let first = config.is(&format!("{}_EARLY", self.row.id), "y");
            return (!on_it && !first).then(|| format!("`CONFIG_LSM` does not name `{name}`"));
        }
        let switch = format!("{}_DEFAULT_ON", self.row.id);
        let off = config.is_off(&switch);
        off.then(|| format!("`{switch}` is not set"))
    }

    /// What the loader says about it: whether the row holds then, and by which
    /// word. The last one counts of those that a kernel listens to.
    fn by_the_line<'w>(&self, configs: &[&Config], words: &'w [Word]) -> Option<Told<'w>> {
        let mut found = None;
        for word in words {
            let holds = switched(self.row.id, &word.text).or_else(|| {
                let list = word.text.strip_prefix("lsm=")?;
                let name = self.asked?;
                Some(list.split(',').any(|one| one == name))
            });
            let Some(holds) = holds else {
                continue;
            };
            // Without any configuration nobody knows what is built in.
            let nothing = [&Config::default()];
            let known = if configs.is_empty() {
                &nothing
            } else {
                configs
            };
            let heard: Vec<Option<bool>> = known
                .iter()
                .map(|config| self.listens(config, word, words))
                .collect();
            // To a good one all of them have to listen, to a bad one any.
            let is_heard = match holds {
                true => heard.iter().all(|one| *one == Some(true)),
                false => heard.contains(&Some(true)),
            };
            let is_in_vain = match holds {
                true => heard.contains(&Some(false)),
                false => !heard.contains(&Some(true)) && !heard.contains(&None),
            };
            if !is_in_vain {
                found = Some(Told {
                    holds,
                    word,
                    is_heard,
                });
            }
        }
        found
    }

    /// Whether a kernel listens to a word about this; `None` where nobody can
    /// tell.
    fn listens(&self, config: &Config, word: &Word, words: &[Word]) -> Option<bool> {
        let key = word.text.split('=').next().unwrap_or_default();
        let key = key.replace('-', "_");
        let is_known = !config.is_empty();
        if key == "lsm" {
            // One that is asked before all others needs no place on the list, and
            // one that was not built in gets none.
            let is_first = config.is(&format!("{}_EARLY", self.row.id), "y");
            return is_known.then(|| !is_first && !config.is_off(self.row.id));
        }
        // A kernel that lies at another address at every start does it for the
        // sake of that, unless the machine gives it no number to begin with.
        if (self.row.id, &key[..]) == ("CONFIG_UNMAP_KERNEL_AT_EL0", "mitigations") {
            let lies_still = words.iter().any(|word| word.text == "nokaslr");
            let is_built_so = is_known && !config.is("CONFIG_RANDOMIZE_BASE", "y");
            return (lies_still || is_built_so).then_some(true);
        }
        let Some((_, option, since)) = LISTENS.iter().find(|(word, ..)| *word == key) else {
            return Some(true);
        };
        if config.is_off(option) {
            return Some(false);
        }
        // Distributions bring some of it to older ones.
        let is_older = config.source.is_some_and(|release| release < *since);
        (is_known && !is_older).then_some(true)
    }

    /// With `page_poison=1` a kernel writes over whole pages that it gets back,
    /// and since 5.11 looks neither at `init_on_alloc` nor at `init_on_free`. Over
    /// the small pieces it writes only where its checks are told to.
    fn by_poison(&self, configs: &[&Config], words: &[Word]) -> Option<Answer> {
        const ROWS: [&str; 2] = [
            "CONFIG_INIT_ON_ALLOC_DEFAULT_ON",
            "CONFIG_INIT_ON_FREE_DEFAULT_ON",
        ];
        const KEY: &str = "page_poison=";
        if !ROWS.contains(&self.row.id) {
            return None;
        }
        let word = words.iter().rfind(|word| word.text.starts_with(KEY))?;
        let is_on = matches!(&word.text[KEY.len()..], "1" | "on" | "y" | "yes" | "true");
        let mut built = configs.iter();
        let is_built = built.len() > 0 && built.all(|one| one.is("CONFIG_PAGE_POISONING", "y"));
        if !is_on || !word.sure || !is_built {
            return None;
        }
        if checks(configs, words).contains('P') {
            return Some(Answer::Holds);
        }
        let mut releases = configs.iter().map(|config| config.source);
        if !releases.all(|release| release.is_some_and(|release| release >= (5, 11))) {
            return None;
        }
        let why = format!(
            "`{}` tells the kernel `{}`, and with that it empties whole pages only, whatever else \
             it is told. {}",
            word.by, word.text, self.row.why
        );
        Some(Answer::fails(self.row.id, why))
    }

    /// Whether the checks of the store of memory see to it.
    fn is_checked(&self, configs: &[&Config], words: &[Word]) -> bool {
        let letters = match self.row.id {
            // One wrong write is noticed before the piece is handed out again.
            "CONFIG_SLAB_FREELIST_HARDENED" => &['F'][..],
            // What has such marks around it is kept apart.
            "CONFIG_SLAB_MERGE_DEFAULT" => &['Z', 'P', 'U'],
            "CONFIG_DEBUG_NOTIFIERS" => return is_of_one_kind(configs, words),
            _ => return false,
        };
        checks(configs, words).contains(letters)
    }

    /// Whether it is a module in all of these kernels that nobody can have
    /// loaded: it is not on the disk, or `modprobe.d` keeps it out.
    fn cannot_be_loaded(&self, facts: &Facts, configs: &[&Config]) -> bool {
        let row = AS_A_MODULE.iter().find(|(row, ..)| *row == self.row.id);
        let Some((_, name, by)) = row else {
            return false;
        };
        let wanted = Driver {
            name,
            by,
            plugged: false,
        };
        let is_out = |modules: &Modules| {
            let refused = || matches!(asked(facts, &wanted, modules), Asked::Refused);
            !modules.names.contains_key(*name) || !by.is_empty() && refused()
        };
        let modules = &facts.kernels.modules;
        let is_built = |config: &&Config| self.options().iter().any(|one| config.is(one, "y"));
        !configs.iter().any(is_built) && !modules.is_empty() && modules.iter().all(is_out)
    }

    /// Whether a file says it to the kernel at every start, however that was
    /// built.
    fn is_said_later(&self, facts: &Facts) -> bool {
        let instead = super::runtime::INSTEAD.iter();
        let mut all = instead.filter(|(option, ..)| *option == self.row.id);
        let by_a_number = || {
            let AtLeast(_, wide, narrow) = self.wanted else {
                return false;
            };
            let value = facts.sysctl.value("vm/mmap_min_addr");
            let value = value.and_then(|(value, _)| value.parse::<u64>().ok());
            let mut configs = facts.kernels.in_use().into_iter();
            let is_wide = configs.any(|config| processor(config) == "x86_64");
            value.is_some_and(|value| value >= if is_wide { wide } else { narrow })
        };
        by_a_number()
            || all.any(|(_, key, good)| {
                let value = facts.sysctl.value(key);
                value.is_some_and(|(value, _)| good(value))
            })
    }

    /// What follows where a file takes back how the kernel was built, for the two
    /// that the table about the running kernel does not have.
    fn undone_later(&self, facts: &Facts) -> Option<String> {
        const KEYS: [(&str, &str); 2] = [
            ("CONFIG_LDISC_AUTOLOAD", "dev/tty/ldisc_autoload"),
            (STARTS_AGAIN, "kernel/panic"),
        ];
        let (_, key) = KEYS.iter().find(|(row, _)| *row == self.row.id)?;
        let (value, by) = facts.sysctl.value(key)?;
        // Those that are good have been counted before.
        let number = value.parse::<i64>().ok()?;
        let is_late = self.row.id == STARTS_AGAIN && number > 600;
        let why = if is_late { LATE } else { self.row.why };
        let key = key.replace('/', ".");
        Some(format!("`{by}` sets `{key}` to `{value}`. {why}"))
    }

    /// A word for the kernel holds until a file says something else about the same:
    /// who does that.
    fn is_taken_back(&self, facts: &Facts) -> Option<String> {
        const KEYS: [(&str, &str); 2] = [
            ("CONFIG_BUG_ON_DATA_CORRUPTION", "kernel/panic_on_warn"),
            ("CONFIG_PANIC_ON_OOPS", "kernel/panic_on_oops"),
        ];
        let (_, key) = KEYS.iter().find(|(row, _)| *row == self.row.id)?;
        let (value, by) = facts.sysctl.value(key)?;
        // One that is good has been counted before.
        let key = key.replace('/', ".");
        Some(format!(
            "`{by}` takes that back: it sets `{key}` to `{value}`"
        ))
    }

    /// From which level on the lockdown forbids this.
    fn is_locked_from(&self) -> Option<&'static str> {
        let one = LOCKED.iter().find(|(row, _)| *row == self.row.id);
        one.map(|(_, level)| *level)
    }

    /// Whether the lockdown forbids all of it: of the two calls that start
    /// another kernel the second asks only where it looks at signatures.
    fn is_all_locked(&self, config: &Config) -> bool {
        const LOOKS: [&str; 2] = ["CONFIG_KEXEC_SIG", "CONFIG_KEXEC_VERIFY_SIG"];
        self.row.id != "CONFIG_KEXEC"
            || !config.is("CONFIG_KEXEC_FILE", "y")
            || LOOKS.iter().any(|option| config.is(option, "y"))
    }

    /// Whether every one of these kernels is locked down from the start, by how
    /// it was built or by the loader.
    fn is_locked(&self, from: &str, configs: &[&Config], words: &[Word]) -> bool {
        let at = |config: &Config, level: &str| {
            let option = format!("CONFIG_LOCK_DOWN_KERNEL_FORCE_{}", level.to_uppercase());
            let said =
                |word: &Word| word.sure && word.text.strip_prefix("lockdown=") == Some(level);
            config.is(&option, "y") || words.iter().any(said)
        };
        configs.iter().all(|config| {
            let is_locked = at(config, from) || at(config, "confidentiality");
            is_locked && asks_lockdown(config, words) && self.is_all_locked(config)
        })
    }

    fn answer(&self, facts: &Facts, configs: &[&Config], words: &[Word], unknown: bool) -> Answer {
        let mut answer = self.by_what_is_known(facts, configs, words, unknown);
        if matches!(answer, Answer::Fails(_)) && self.is_for_a_list(facts).is_some() {
            return Answer::CannotTell;
        }
        if let (Answer::Fails(wrong), Some(more)) = (&mut answer, self.is_open_later(facts)) {
            wrong.iter_mut().for_each(|(_, why)| why.push_str(&more));
        }
        answer
    }

    /// The list that the start goes by, where nothing else on the disk sets the
    /// same once the system runs.
    fn is_for_a_list<'f>(&self, facts: &'f Facts) -> Option<&'f ByAList> {
        let instead = super::runtime::INSTEAD.iter();
        let mut keys = instead.filter(|(option, ..)| *option == self.row.id);
        keys.find_map(|(_, key, _)| {
            let mut lists = facts.startup.by_lists.iter();
            let list = lists.find(|list| list.settings.contains(*key));
            list.filter(|_| facts.sysctl.value(key).is_none())
        })
    }

    /// Where something sets the same once the system runs, and to what is not on
    /// the disk.
    fn is_open_later(&self, facts: &Facts) -> Option<String> {
        let instead = super::runtime::INSTEAD.iter();
        let mut keys = instead.filter(|(option, ..)| *option == self.row.id);
        keys.find_map(|(_, key, _)| {
            let values = facts.sysctl.values(key);
            let (_, by) = values.iter().find(|(value, _)| value.is_none())?;
            let key = key.replace('/', ".");
            Some(format!(
                " What `{by}` sets `{key}` to is known only once it runs."
            ))
        })
    }

    fn by_what_is_known(
        &self,
        facts: &Facts,
        configs: &[&Config],
        words: &[Word],
        unknown: bool,
    ) -> Answer {
        let built = self.as_built(configs, words, unknown);
        // A kernel without the setting listens to no word about it.
        if built == Answer::NotHere {
            return built;
        }
        let mut drivers = None;
        if self.row.id == "CONFIG_LDISC_AUTOLOAD" {
            drivers = for_terminals(facts);
        }
        let nothing_to_load = drivers.as_ref().is_some_and(BTreeSet::is_empty)
            || !unknown && self.cannot_be_loaded(facts, configs);
        let from = self.is_locked_from().filter(|_| !unknown);
        let is_locked = from.is_some_and(|from| self.is_locked(from, configs, words));
        let starts_again = || match self.row.id {
            STARTS_AGAIN => restarts::by_another(facts).is_some(),
            "CONFIG_PANIC_ON_OOPS" => restarts::stops_after_a_mistake(facts),
            _ => false,
        };
        if self.is_said_later(facts) || nothing_to_load || is_locked || starts_again() {
            return Answer::Holds;
        }
        if !unknown && self.is_checked(configs, words) {
            return Answer::Holds;
        }
        if let Some(answer) = self.by_poison(configs, words) {
            return answer;
        }
        if let Some(why) = self.undone_later(facts) {
            return Answer::fails(self.row.id, why);
        }
        let named = |answer: Answer| match (answer, &drivers) {
            (Answer::Fails(mut wrong), Some(drivers)) => {
                let drivers: Vec<&str> = drivers.iter().map(String::as_str).collect();
                let there = if drivers.len() == 1 { "is" } else { "are" };
                for (_, why) in &mut wrong {
                    *why = format!("{why} There {there} {}.", listed(&drivers, 4));
                }
                Answer::Fails(wrong)
            }
            (answer, _) => answer,
        };
        let Some(told) = self.by_the_line(configs, words) else {
            return named(built);
        };
        let word = told.word;
        if let Some(by) = self.is_taken_back(facts).filter(|_| told.holds) {
            let mut answer = named(built);
            if let Answer::Fails(wrong) = &mut answer {
                let says = format!(" `{}` tells it `{}`, and {by}.", word.by, word.text);
                wrong.iter_mut().for_each(|(_, why)| why.push_str(&says));
            }
            return answer;
        }
        named(match (told.holds, &built) {
            (true, Answer::Holds) => built,
            // What it is told only by one of several entries it may not be told.
            (true, _) if !word.sure || !told.is_heard => Answer::CannotTell,
            (true, _) => Answer::Holds,
            (false, Answer::Fails(_)) if !told.is_heard => built,
            (false, _) if !told.is_heard => Answer::CannotTell,
            (false, _) => {
                let entry = if word.sure {
                    ""
                } else {
                    " in one of its entries"
                };
                let why = format!(
                    "`{}` tells the kernel `{}`{entry}. {}",
                    word.by,
                    word.text,
                    self.why_of(word)
                );
                Answer::fails(self.row.id, why)
            }
        })
    }

    /// What follows from a word that takes it away.
    fn why_of(&self, word: &Word) -> &'static str {
        let mut own = BY_A_WORD.iter();
        let own = own.find(|(row, key, _)| *row == self.row.id && word.text.starts_with(key));
        let seconds = word.text.strip_prefix("panic=");
        let seconds = seconds.and_then(|value| value.parse::<i64>().ok());
        match own {
            Some((.., why)) => why,
            None if self.row.id == STARTS_AGAIN && seconds.is_some_and(|value| value > 600) => LATE,
            None => self.row.why,
        }
    }

    /// Whether the kernel starts again by itself, only too late.
    fn is_late(&self, config: &Config) -> bool {
        let Seconds(option, most) = self.wanted else {
            return false;
        };
        let value = config.get(option).map(shown).unwrap_or_default();
        value.parse::<i64>().is_ok_and(|value| value > most)
    }

    /// What follows where every one of these kernels does a part of it.
    fn by_half(&self, configs: &[&Config]) -> Option<&'static str> {
        const PARTS: [(&str, &[&str], &str); 1] = [(
            "CONFIG_STACKPROTECTOR_STRONG",
            &["CONFIG_STACKPROTECTOR", "CONFIG_CC_STACKPROTECTOR_REGULAR"],
            "Only functions that keep a longer text on their stack notice it: in all others a copy \
             that is too long can change what lies behind it.",
        )];
        let (_, parts, half) = PARTS.iter().find(|(row, ..)| *row == self.row.id)?;
        let has_a_part = |config: &&Config| parts.iter().any(|option| config.is(option, "y"));
        configs.iter().all(has_a_part).then_some(*half)
    }

    fn as_built(&self, configs: &[&Config], words: &[Word], unknown: bool) -> Answer {
        let mut held = false;
        let mut late = true;
        let mut wrong = Vec::new();
        let mut by_secure_boot =
            self.is_locked_from() == Some("integrity") || self.row.id == NEARLY;
        let mut unknown = unknown;
        for config in configs {
            match self.holds(config) {
                Some(_) if self.may_be_renamed(config) => unknown = true,
                None => {}
                Some(Ok(())) => held = true,
                Some(Err(says)) => {
                    // Which one, when there are several.
                    let which = match (&config.version, configs.len()) {
                        (Some(version), 2..) => format!("{says} in {version}"),
                        _ => says,
                    };
                    let mut can = BY_SECURE_BOOT.iter();
                    by_secure_boot &= can.any(|option| config.is(option, "y"));
                    by_secure_boot &= asks_lockdown(config, words) && self.is_all_locked(config);
                    late &= self.is_late(config);
                    // The settings of one may lie in several places.
                    if !wrong.contains(&which) {
                        wrong.push(which);
                    }
                }
            }
        }
        if !wrong.is_empty() {
            let is_nearly = self.row.id == NEARLY;
            let but = match by_secure_boot {
                _ if is_nearly && self.is_locked("integrity", configs, words) => {
                    " It is locked down from the start, and forbids nearly all of that."
                }
                true if is_nearly => {
                    " Only where a machine starts it with Secure Boot, which asks for signed boot \
                     programs, does this kernel forbid nearly all of that."
                }
                true => {
                    " Only where a machine starts it with Secure Boot, which asks for signed boot \
                     programs, does this kernel forbid it."
                }
                false => "",
            };
            let why = match self.by_half(configs) {
                Some(half) => half,
                None if late => LATE,
                None => self.row.why,
            };
            let why = format!("{} ({}).{but}", why.trim_end_matches('.'), wrong.join(", "));
            return Answer::fails(self.row.id, why);
        }
        match (unknown, held) {
            (true, _) => Answer::CannotTell,
            (false, true) => Answer::Holds,
            (false, false) => Answer::NotHere,
        }
    }
}

/// The drivers for terminals that a program can have loaded, as far as the lists
/// of the modules say; `None` where one of them is missing or too long.
fn for_terminals(facts: &Facts) -> Option<BTreeSet<String>> {
    // No kernel has more.
    const MOST: usize = 100;
    let mut found = BTreeSet::new();
    if facts.modprobe.kernel_can_ask(facts) == Ok(false) {
        return Some(found);
    }
    let modules = &facts.kernels.modules;
    if modules.is_empty() {
        return None;
    }
    for modules in modules {
        let list = modules.asked_by.as_ref()?.iter();
        let list = list.filter(|(name, _)| name.starts_with("tty-ldisc-"));
        let list: Vec<&(String, String)> = list.take(MOST + 1).collect();
        if list.len() > MOST {
            return None;
        }
        for (name, driver) in list {
            let wanted = Driver {
                name: driver,
                by: &[name],
                plugged: false,
            };
            if !matches!(asked(facts, &wanted, modules), Asked::Refused) {
                found.insert(driver.clone());
            }
        }
    }
    Some(found)
}

/// What one row says, for a rule whose words hang on it.
pub(crate) fn one(facts: &Facts, row: &str) -> Answer {
    let configs = facts.kernels.in_use();
    let unknown = configs.is_empty() || !facts.kernels.without_config().is_empty();
    let words = facts.kernel_line.words();
    let one = TABLE.iter().find(|one| one.row.id == row);
    one.map_or(Answer::NotHere, |one| {
        one.answer(facts, &configs, &words, unknown)
    })
}

/// Without a finding, and why that is no defect:
/// * a setting this release or this processor does not have: there is nothing
///   to blame it for;
/// * one that a file or the loader switches the right way at every start;
/// * a configuration of a kernel that is not on the disk: nobody starts it.
pub(crate) fn settings(facts: &Facts) -> Verdict {
    let kernels = &facts.kernels;
    let configs = kernels.in_use();
    if kernels.kernels.is_empty() && configs.is_empty() {
        return without_a_kernel(facts, "");
    }
    // By what they are packed with, where that is not read here.
    let mut without: BTreeMap<Option<&str>, Vec<String>> = BTreeMap::new();
    let mut in_a_module = Vec::new();
    for kernel in kernels.without_config() {
        if let Some((module, how)) = &kernel.config_in {
            in_a_module.push(format!(
                "How `{}` was configured stands in `{}`, and what is packed with {how} is not \
                 read here; keep that as `/boot/config-<version>`.",
                shown(&kernel.path),
                shown(module)
            ));
            continue;
        }
        let its = without.entry(kernel.packed_with).or_default();
        its.push(shown(&kernel.path));
    }
    let unknown = !without.is_empty() || !in_a_module.is_empty();
    let words = facts.kernel_line.words();
    let verdict = verdict(
        TABLE
            .iter()
            .map(|one| (&one.row, one.answer(facts, &configs, &words, unknown))),
        Severity::Medium,
        "None of the settings exists in this kernel.",
    );
    let mut verdict = verdict.without(&kernels.unseen);
    if facts.kernel_line.nothing_is_known().is_some() {
        verdict = verdict.noting(
            "What the kernel is told when it starts is not on the disk: a word there can switch \
             some of this off.",
        );
    }
    for list in &facts.startup.by_lists {
        let is_open = |one: &&Build| {
            verdict.unanswered.contains(&one.row.id) && one.is_for_a_list(facts) == Some(list)
        };
        let open: Vec<&str> = TABLE.iter().filter(is_open).map(|one| one.row.id).collect();
        if !open.is_empty() {
            verdict = verdict.noting(list.decides(&open));
        }
    }
    // How it was built holds until a file says something else to the kernel that
    // runs.
    let back = super::runtime::INSTEAD
        .iter()
        .filter_map(|(row, key, good)| {
            let (value, by) = facts.sysctl.value(key).filter(|(value, _)| !good(value))?;
            let key = key.replace('/', ".");
            let holds = verdict.held.contains(row);
            holds.then(|| format!("`{by}` sets `{key}` to `{value}` (`{row}`)"))
        });
    let back: Vec<String> = back.collect();
    if !back.is_empty() {
        verdict = verdict.noting(format!(
            "The kernel is built the right way, and a file takes that back at every start: {}. The \
             rule `kernel-runtime-settings` has that.",
            back.join(", ")
        ));
    }
    // Which row has no answer because nobody can tell whether a word is heard.
    let doubtful = TABLE.iter().find_map(|one| {
        let is_open = verdict.unanswered.contains(&one.row.id);
        let told = one.by_the_line(&configs, &words).filter(|_| is_open)?;
        (!told.is_heard).then_some(told.word)
    });
    if let Some(word) = doubtful {
        verdict = verdict.noting(format!(
            "`{}` tells the kernel `{}`: whether this one goes by that is not known here.",
            word.by, word.text
        ));
    }
    let newer = |config: &&&Config| config.source.is_some_and(|source| source > HELD_AGAINST);
    if let Some(config) = configs.iter().find(newer) {
        let version = config.version.as_deref().unwrap_or("The kernel");
        verdict = verdict.noting(format!(
            "`{version}` is newer than the releases whose settings are known here (up to {}.{}): \
             of one that it does not name nobody knows whether it has another name by now.",
            HELD_AGAINST.0, HELD_AGAINST.1
        ));
    }
    if let Some(says) = in_a_module.first() {
        verdict = verdict.noting(match in_a_module.len() {
            1 => says.clone(),
            more => format!("{says} And {} more like this.", more - 1),
        });
    }
    for (packed_with, its) in without {
        let why = match packed_with {
            None => "was not found on the disk".to_string(),
            Some(how) => format!("is not known, for what is packed with {how} is not read here"),
        };
        verdict = verdict.noting(format!(
            "How {} was configured {why}; keep that as `/boot/config-<version>`.",
            listed(&its, 3)
        ));
    }
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Build {
        /// The line of a configuration in which the row holds, or does not.
        fn line(&self, right: bool) -> String {
            match (self.wanted, right) {
                (Wanted::On(options), true) => format!("{}=y\n", options[0]),
                (Wanted::On(options), false) => format!("# {} is not set\n", options[0]),
                (Off(options), true) => format!("# {} is not set\n", options[0]),
                (Off(options), false) => format!("{}=y\n", options[0]),
                (Value(option, values), true) => format!("{option}={}\n", values[0]),
                (Value(option, _), false) => format!("{option}=\"sha1\"\n"),
                (AtLeast(option, wide, _), true) => format!("{option}={wide}\n"),
                (AtLeast(option, ..), false) => format!("{option}=4096\n"),
                (Seconds(option, _), true) => format!("{option}=-1\n"),
                (Seconds(option, _), false) => format!("{option}=0\n"),
            }
        }
    }

    /// The beginning of a configuration for this kind of processor.
    fn heading(version: (u32, u32), processor: &str) -> String {
        let (option, name) = match processor {
            "aarch64" => ("CONFIG_ARM64", "arm64"),
            _ => ("CONFIG_X86_64", "x86"),
        };
        format!(
            "#\n# Linux/{name} {}.{}.0 Kernel Configuration\n#\n{option}=y\nCONFIG_MODULES=y\n\
             CONFIG_DUMMY=m\n",
            version.0, version.1
        )
    }

    /// All rows right but one, and what would make up for it.
    fn recommended(version: (u32, u32), processor: &str, but: &str) -> String {
        let mut text = heading(version, processor);
        let but = TABLE.iter().find(|one| one.row.id == but);
        // Without the other one nobody asks for it.
        let about = but.and_then(|but| but.about);
        let wrong = |one: &Build| match but.map(|but| (but.row.id, but.wanted)) {
            Some(_) if about == Some(one.row.id) => matches!(one.wanted, Off(_)),
            Some((_, Wanted::On(any))) => any.contains(&one.row.id),
            Some((id, _)) => id == one.row.id,
            None => false,
        };
        text.extend(TABLE.iter().map(|one| one.line(!wrong(one))));
        text
    }

    fn failing(config: &str) -> Vec<&'static str> {
        let config = Config::read(b"/boot/config-6.12.0", config.as_bytes());
        TABLE
            .iter()
            .filter(|one| matches!(one.holds(&config), Some(Err(_))))
            .map(|one| one.row.id)
            .collect()
    }

    #[test]
    fn a_kernel_with_all_of_them_passes_and_each_one_is_missed() {
        for processor in ["x86_64", "aarch64"] {
            let whole = recommended((6, 12), processor, "");
            assert_eq!(failing(&whole), Vec::<&str>::new(), "{processor}");
        }
        for one in TABLE {
            let processor = if one.on == Arm64 { "aarch64" } else { "x86_64" };
            let version = match one.until {
                ON => (6, 18),
                (major, minor) => (major, minor - 1),
            };
            let text = recommended(version, processor, one.row.id);
            let config = Config::read(b"/boot/config", text.as_bytes());
            let Some(Err(says)) = one.holds(&config) else {
                panic!("{} is not missed", one.row.id);
            };
            assert!(says.contains("CONFIG_"), "{says}");
        }
    }

    #[test]
    fn a_kernel_is_not_blamed_for_what_it_does_not_have() {
        let config = |text: &str| Config::read(b"/boot/config", text.as_bytes());
        let find = |id: &str| TABLE.iter().find(|one| one.row.id == id).unwrap();
        let old = config("# Linux/x86 4.9.0 Kernel Configuration\nCONFIG_X86_64=y\n");
        assert!(find("CONFIG_RANDOM_KMALLOC_CACHES").holds(&old).is_none());
        assert!(find("CONFIG_UNMAP_KERNEL_AT_EL0").holds(&old).is_none());
        // Nothing can be loaded into it.
        assert!(find("CONFIG_MODULE_SIG").holds(&old).is_none());
        // Rocky has no such device file, and Raspberry Pi OS signs nothing.
        for (row, other) in [
            ("CONFIG_STRICT_DEVMEM", "CONFIG_DEVMEM"),
            ("CONFIG_MODULE_SIG_HASH", "CONFIG_MODULE_SIG"),
        ] {
            let with = |line: &str| {
                let text = format!("CONFIG_X86_64=y\nCONFIG_MODULES=y\n{line}\n");
                find(row).holds(&config(&text))
            };
            assert!(matches!(with(&format!("{other}=y")), Some(Err(_))), "{row}");
            assert_eq!(with(&format!("# {other} is not set")), None, "{row}");
        }
        let files = |line: &str| {
            let text = format!("CONFIG_X86_64=y\nCONFIG_DEBUG_FS=y\n{line}\n");
            find("CONFIG_DEBUG_FS").holds(&config(&text)).unwrap()
        };
        assert!(files("CONFIG_DEBUG_FS_ALLOW_ALL=y").is_err());
        assert!(files("CONFIG_DEBUG_FS_ALLOW_NONE=y").is_ok());
        assert!(matches!(
            find("CONFIG_RANDOMIZE_BASE").holds(&old),
            Some(Err(_))
        ));
        // Built in, and never asked.
        let module = find("CONFIG_SECURITY_YAMA");
        let list = |names: &str| {
            let text = format!("CONFIG_X86_64=y\nCONFIG_SECURITY_YAMA=y\n{names}\n");
            module.holds(&config(&text)).unwrap().is_ok()
        };
        assert!(list("") && list("CONFIG_LSM=\"yama,bpf\""));
        assert!(!list("CONFIG_LSM=\"landlock,bpf\"") && !list("CONFIG_LSM=\"\""));
        let copies = "CONFIG_X86_64=y\nCONFIG_HARDENED_USERCOPY=y\n";
        let row = find("CONFIG_HARDENED_USERCOPY");
        assert_eq!(row.holds(&config(copies)), Some(Ok(())));
        let off = format!("{copies}# CONFIG_HARDENED_USERCOPY_DEFAULT_ON is not set\n");
        assert!(matches!(row.holds(&config(&off)), Some(Err(_))));
        // Under its older name.
        let old = config("CONFIG_X86_64=y\nCONFIG_RETPOLINE=y\n");
        assert_eq!(
            find("CONFIG_MITIGATION_RETPOLINE").holds(&old),
            Some(Ok(()))
        );
        // Always so since then.
        let new = config("# Linux/x86 6.1.0 Kernel Configuration\nCONFIG_X86_64=y\n");
        assert!(find("CONFIG_REFCOUNT_FULL").holds(&new).is_none());
    }
}
