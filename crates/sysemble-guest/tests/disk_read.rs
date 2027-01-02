//! `sysemble-guest disk read` as the disk reader starts it: a disk to look
//! at, the disk with the job, and an answer whatever happens.

#![cfg(target_os = "linux")]

use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sysemble_audit::job::{
    answer_from_disk, AnswerFile, Job, OpenscapJob, ANSWER_AT, ERROR_FILE, EXCHANGE_BYTES,
    FINDINGS_FILE, JOB_VERSION, REPORT_FILE,
};
use sysemble_audit::report::{listed, Exam, Outcome, Report};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path =
            std::env::temp_dir().join(format!("sysemble-disk-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Dir(path)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    /// An exchange disk with `job` on it.
    fn exchange(&self, job: Option<&Job>) -> PathBuf {
        let path = self.0.join("exchange");
        let file = File::create(&path).unwrap();
        file.set_len(EXCHANGE_BYTES).unwrap();
        if let Some(job) = job {
            file.write_all_at(&job.to_disk().unwrap(), 0).unwrap();
        }
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn job() -> Job {
    Job {
        version: JOB_VERSION,
        system: None,
        openscap: None,
        exam: true,
        draw: None,
        draft: false,
    }
}

fn guest(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sysemble-guest"))
        .args(args)
        .output()
        .unwrap()
}

fn read(judged: &Path, exchange: &Path) -> Output {
    let (judged, exchange) = (judged.to_str().unwrap(), exchange.to_str().unwrap());
    guest(&["disk", "read", "--judged", judged, "--exchange", exchange])
}

fn answer(exchange: &Path) -> Vec<AnswerFile> {
    let disk = fs::read(exchange).unwrap();
    answer_from_disk(&disk[ANSWER_AT as usize..]).unwrap()
}

fn error(exchange: &Path) -> String {
    let files = answer(exchange);
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0].name, ERROR_FILE);
    let value: serde_json::Value = serde_json::from_slice(&files[0].bytes).unwrap();
    value["error"].as_str().unwrap().to_string()
}

#[test]
fn what_is_no_disk_of_a_system_gets_an_answer_that_helps() {
    let dir = Dir::new("none");
    let mut ext4 = vec![0u8; 1 << 20];
    ext4[1080..1082].copy_from_slice(&[0x53, 0xEF]);
    for (name, bytes, said) in [
        ("empty", vec![0u8; 1 << 20], "the disk is empty"),
        ("nothing", Vec::new(), "the disk is empty"),
        (
            "garbage",
            vec![0xA7u8; 1 << 20],
            "neither a partition table nor",
        ),
        ("qcow2", b"QFI\xFB\0\0\0\x03".to_vec(), "qemu-img convert"),
        // Known, and a file cannot be mounted; nor can an ordinary user.
        ("ext4", ext4, "cannot be mounted"),
    ] {
        let judged = dir.file(name, &bytes);
        let exchange = dir.exchange(Some(&job()));
        let ended = read(&judged, &exchange);
        assert_eq!(ended.status.code(), Some(7), "{name}: {ended:?}");
        let why = error(&exchange);
        assert!(why.contains(said), "{name}: {why}");
        assert_eq!(fs::read(&judged).unwrap(), bytes, "{name} is as it was");
    }
    let exchange = dir.exchange(Some(&job()));
    assert_eq!(read(&dir.0.join("gone"), &exchange).status.code(), Some(7));
    assert!(error(&exchange).contains("cannot open"));
}

#[test]
fn a_missing_job_is_answered_and_an_answer_is_left_alone() {
    let dir = Dir::new("job");
    let judged = dir.file("disk", &[0; 4096]);
    let exchange = dir.exchange(None);
    assert_eq!(read(&judged, &exchange).status.code(), Some(7));
    assert!(error(&exchange).contains("no job"), "{}", error(&exchange));

    // The machine was started again: what stands there stays.
    let file = OpenOptions::new().write(true).open(&exchange).unwrap();
    file.write_all_at(&job().to_disk().unwrap(), 0).unwrap();
    assert_eq!(read(&judged, &exchange).status.code(), Some(7));
    assert!(error(&exchange).contains("no job"), "{}", error(&exchange));

    // Nowhere to put an answer.
    let ended = read(&judged, &dir.0.join("no-exchange"));
    assert_eq!(ended.status.code(), Some(1), "{ended:?}");
}

#[test]
fn a_wrong_command_line_says_how_it_goes() {
    for args in [
        &["disk"][..],
        &["disk", "write"],
        &["disk", "read"],
        &["disk", "read", "--judged"],
        &[
            "disk",
            "read",
            "--judged",
            "a",
            "--exchange",
            "b",
            "--more",
            "c",
        ],
    ] {
        let ended = guest(args);
        assert_eq!(ended.status.code(), Some(2), "{args:?}");
        let said = String::from_utf8(ended.stderr).unwrap();
        assert!(said.contains("usage: sysemble-guest disk read"), "{said}");
    }
}

fn run(program: &str, args: &[&str]) -> String {
    let ended = Command::new(program).args(args).output().unwrap();
    assert!(ended.status.success(), "{program} {args:?}: {ended:?}");
    String::from_utf8(ended.stdout).unwrap().trim().to_string()
}

/// One look at `disk` over a loop device; the report and the list of all
/// findings are all there is.
fn look_at(dir: &Dir, disk: &str, job: &Job, read_only: bool) -> Report {
    let how = if read_only { "-rfP" } else { "-fP" };
    let device = run("losetup", &[how, "--show", disk]);
    let exchange = dir.exchange(Some(job));
    let ended = read(Path::new(&device), &exchange);
    run("losetup", &["-d", &device]);
    assert!(ended.status.success(), "{ended:?}");
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap();
    assert!(!mounts.contains(&device), "nothing stays mounted: {mounts}");
    let files = answer(&exchange);
    let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(
        names,
        [REPORT_FILE, FINDINGS_FILE],
        "no files of OpenSCAP, which is not here"
    );
    let report: Report = serde_json::from_slice(&files[0].bytes).unwrap();
    assert_eq!(report.exam.is_some(), job.exam);
    for rule in &report.rules {
        let list = listed(&files[1].bytes, &rule.id).unwrap();
        assert_eq!(list.findings.len() as u64 + list.not_listed, rule.count);
    }
    report
}

/// Whether a rule found something at `what`.
fn found(report: &Report, rule: &str, what: &str) -> bool {
    let rule = report.rules.iter().find(|result| result.id == rule);
    let findings = &rule.unwrap().findings;
    findings.iter().any(|finding| finding.what == what)
}

/// An ext4 with what is in the directory `from`.
fn ext4(from: &str, label: &str, bytes: u64) -> String {
    let image = format!("{from}.fs");
    File::create(&image).unwrap().set_len(bytes).unwrap();
    run(
        "mke2fs",
        &["-q", "-t", "ext4", "-L", label, "-d", from, &image],
    );
    image
}

#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, debugfs and losetup"]
fn what_stands_only_in_a_journal_is_seen_and_without_it_nothing_passes() {
    const RULE: &str = "no-file-anyone-can-change";
    let dir = Dir::new("journal");
    dir.file("root/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    dir.file("root/etc/inittab", b"::respawn:/bin/sh\n");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    let used = ext4(&path("root"), "root", 24 << 20);

    // A machine that is switched off: the change has reached the journal and
    // not yet its place.
    let (mounted, disk) = (path("mounted"), path("disk"));
    fs::create_dir(&mounted).unwrap();
    run("mount", &["-o", "loop,commit=300", &used, &mounted]);
    let inittab = File::open(path("mounted/etc/inittab")).unwrap();
    let everybody = fs::Permissions::from_mode(0o666);
    inittab.set_permissions(everybody).unwrap();
    inittab.sync_all().unwrap();
    fs::copy(&used, &disk).unwrap();
    drop(inittab);
    run("umount", &[&mounted]);
    let in_place = run("debugfs", &["-R", "stat /etc/inittab", &disk]);
    assert!(in_place.contains("Mode:  0644"), "{in_place}");

    // The same with a journal that cannot be read any more.
    let mut torn = fs::read(&disk).unwrap();
    let journal = run("debugfs", &["-R", "bmap <8> 0", &disk]);
    let block: usize = journal.lines().last().unwrap().trim().parse().unwrap();
    let block_bytes = 1024 << u32::from_le_bytes(torn[1048..1052].try_into().unwrap());
    torn[block * block_bytes..][..1024].fill(0);
    let torn = dir.file("torn", &torn);

    let without = [
        (disk.as_str(), true, "(the disk cannot be written to)"),
        (torn.to_str().unwrap(), false, "so no rule passes"),
    ];
    for (disk, read_only, why) in without {
        let report = look_at(&dir, disk, &job(), read_only);
        assert!(!found(&report, RULE, "/etc/inittab"));
        let passes = report.rules.iter().any(|r| r.outcome == Outcome::Pass);
        assert!(!passes && report.limits[0].contains(why), "{report:?}");
    }
    let report = look_at(&dir, &disk, &job(), false);
    assert!(found(&report, RULE, "/etc/inittab"));
    assert!(report.rules.iter().any(|r| r.outcome == Outcome::Pass));
    assert_eq!(limits(&report), Vec::<&str>::new());
}

/// What the report says that it did not see, without the one thing that is so
/// on every disk here that has no boot loader.
fn limits(report: &Report) -> Vec<&str> {
    let known = "What the kernel is told when it starts is not on the disk";
    let all = report.limits.iter().map(String::as_str);
    all.filter(|limit| !limit.starts_with(known)).collect()
}

fn outcome(report: &Report, rule: &str) -> Outcome {
    let rule = report.rules.iter().find(|result| result.id == rule);
    rule.unwrap().outcome
}

/// A system that has another `/etc` when it runs than the one on its root:
/// there root has no password, and there is a second account with number 0.
fn with_another_etc(dir: &Dir, name: &str, etc: &str, fstab: &str) -> String {
    let own = "root:x:0:0:root:/root:/bin/sh\n";
    let file = |path: String, text: &str| dir.file(&format!("{name}/{path}"), text.as_bytes());
    file("etc/passwd".to_string(), own);
    file("etc/shadow".to_string(), "root:!:20000::::::\n");
    file("etc/fstab".to_string(), fstab);
    file(
        format!("{etc}/passwd"),
        &format!("{own}toor:x:0:0::/root:/bin/sh\n"),
    );
    file(
        format!("{etc}/shadow"),
        "root::20000::::::\ntoor::20000::::::\n",
    );
    for path in ["etc/shadow".to_string(), format!("{etc}/shadow")] {
        let path = dir.0.join(name).join(path);
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    ext4(dir.0.join(name).to_str().unwrap(), name, 24 << 20)
}

/// Units below `usr`, one of which is started: `name`.
fn units(dir: &Dir, usr: &str, name: &str, says: &str) {
    let wants = format!("[Unit]\nWants={name}\n");
    for (name, says) in [
        ("basic.target", "[Unit]\n"),
        ("default.target", &wants[..]),
        (name, says),
    ] {
        dir.file(&format!("{usr}/lib/systemd/system/{name}"), says.as_bytes());
    }
}

#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs and losetup"]
fn what_the_system_puts_over_its_own_files_is_what_is_looked_at() {
    let dir = Dir::new("over");
    // No fstab says the third one, only a unit does.
    let unit = "[Mount]\nWhat=/var/lib/site/etc\nWhere=/etc\nOptions=bind\n";
    units(&dir, "unit/usr", "etc.mount", unit);
    for (name, etc, line) in [
        ("unit", "var/lib/site/etc", ""),
        (
            "bind",
            "var/lib/site/etc",
            "/var/lib/site/etc /etc none bind 0 0\n",
        ),
        (
            "overlay",
            "var/lib/etc/upper",
            "overlay /etc overlay lowerdir=/etc,upperdir=/var/lib/etc/upper,workdir=/var/lib/etc/work 0 0\n",
        ),
    ] {
        let disk = with_another_etc(&dir, name, etc, line);
        let report = look_at(&dir, &disk, &job(), false);
        assert!(found(&report, "one-root-account", "toor"), "{name}: {report:?}");
        assert!(found(&report, "no-empty-password", "root"), "{name}");
        // An overlay still shows what lies under it.
        let covered = "there are files at `/etc` that the system covers when it starts";
        let by = "as `/usr/lib/systemd/system/etc.mount` says";
        match name {
            "overlay" => assert_eq!(limits(&report), Vec::<&str>::new(), "{name}"),
            _ => {
                assert!(report.limits[0].starts_with(covered) && limits(&report).len() == 1);
                assert_eq!(report.limits[0].contains(by), name == "unit");
            }
        }
        // What is planted lands where the system has it, too.
        let missed = report.rules.iter().find(|rule| rule.noticed < rule.planted);
        assert!(missed.is_none(), "{name}: {missed:?}");
        let passwords = report.rules.iter().find(|rule| rule.id == "no-empty-password");
        assert!(passwords.unwrap().planted > 0, "{name}");
    }
}

#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs and losetup"]
fn where_the_system_has_other_files_that_cannot_be_reached_nothing_passes() {
    let dir = Dir::new("elsewhere");
    let line = "/dev/sdb1 /etc ext4 defaults 0 2\n";
    let disk = with_another_etc(&dir, "over", "srv/etc", line);
    let report = look_at(&dir, &disk, &job(), false);
    assert!(!report.rules.iter().any(|r| r.outcome == Outcome::Pass));
    let first = &report.limits[0];
    assert!(
        first.contains("so no rule passes: it mounts `/dev/sdb1` at `/etc`"),
        "{first}"
    );

    // A memory over the settings is filled by somebody; one over the logs is an
    // ordinary thing.
    for (name, place, passes) in [("filled", "/etc", false), ("logs", "/var/log", true)] {
        dir.file(&format!("{name}/var/log/old"), b"x");
        let line = format!("tmpfs {place} tmpfs mode=755 0 0\n");
        let disk = with_another_etc(&dir, name, "srv/etc", &line);
        let report = look_at(&dir, &disk, &job(), false);
        let any = report.rules.iter().any(|r| r.outcome == Outcome::Pass);
        assert_eq!(any, passes, "{name}: {:?}", report.limits);
        let said = report.limits.join("; ");
        assert!(said.contains(&format!("`{place}`")), "{said}");
    }
    // Empty directories are no files, and nothing is covered.
    fs::create_dir_all(dir.0.join("empty/var/log/site/old")).unwrap();
    let line = "tmpfs /var/log tmpfs mode=755 0 0\n";
    let disk = with_another_etc(&dir, "empty", "srv/etc", line);
    let report = look_at(&dir, &disk, &job(), false);
    assert_eq!(limits(&report), Vec::<&str>::new());

    // Where there is nothing, it is only said.
    let line = "/dev/sdb1 /data ext4 defaults 0 2\nLABEL=x /old ext4 noauto 0 0\n";
    fs::create_dir_all(dir.0.join("beside/data")).unwrap();
    let disk = with_another_etc(&dir, "beside", "srv/etc", line);
    let report = look_at(&dir, &disk, &job(), false);
    assert_eq!(outcome(&report, "one-root-account"), Outcome::Pass);
    let limits = report.limits.join("; ");
    assert!(limits.contains("`/data` (`/dev/sdb1`) was not looked at: it is not on this disk"));
    assert!(limits.contains("`/old` (`LABEL=x`) is not mounted when the system starts"));
}

/// A start script can ask for something before it mounts: then what was looked at
/// may be what the system finds, or not.
#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs and losetup"]
fn what_a_script_mounts_only_where_something_is_so_is_said_so() {
    let dir = Dir::new("perhaps");
    let with = |name: &str, lines: &str, fstab: &str| {
        let inittab = "::sysinit:/etc/rc\n::respawn:/bin/sh\n";
        dir.file(&format!("{name}/etc/inittab"), inittab.as_bytes());
        let script = format!("#!/bin/sh\n{lines}");
        let rc = dir.file(&format!("{name}/etc/rc"), script.as_bytes());
        fs::set_permissions(rc, fs::Permissions::from_mode(0o755)).unwrap();
        dir.file(&format!("{name}/var/log/old"), b"x");
        let disk = with_another_etc(&dir, name, "srv/etc", fstab);
        look_at(&dir, &disk, &job(), false)
    };
    let passes = |report: &Report| report.rules.iter().any(|r| r.outcome == Outcome::Pass);
    const MAY: &str =
        "at its next start the system may find other files than were looked at, so no rule passes: ";
    const ONLY: &str = "as `/etc/rc` says, but only where `[ -b /dev/sdz ]` succeeds";
    for (name, lines, why) in [
        (
            "memory",
            "if [ -b /dev/sdz ]; then mount -t tmpfs tmpfs /etc; fi\n",
            "it covers `/etc` with a tmpfs in memory",
        ),
        (
            "shown",
            "if [ -b /dev/sdz ]; then mount -o bind /srv/etc /etc; fi\n",
            "there are files at `/etc` that the system covers when it starts, with `/srv/etc`",
        ),
        (
            "disk",
            "if [ -b /dev/sdz ]; then mount /dev/sdz /etc; fi\n",
            "it mounts `/dev/sdz` at `/etc`",
        ),
    ] {
        let report = with(name, lines, "");
        assert!(!passes(&report), "{name}: {report:?}");
        let says = format!("{MAY}{why}, {ONLY}");
        assert!(
            report.limits[0].starts_with(&says),
            "{name}: {:?}",
            report.limits
        );
        let notes = report.rules.iter().filter_map(|rule| rule.note.as_deref());
        let said = notes.filter(|note| note.contains("may find other files when it starts"));
        assert!(said.count() > 0, "{name}");
    }

    // Over the logs it is an ordinary thing, and said once however often it is
    // tried. Without a kind the option is taken for one, and nothing is mounted.
    let lines = "none=\nif [ -b /dev/sdz ]; then\n\
                 mount -t tmpfs -o size=1m tmpfs /var/log || mount -t tmpfs tmpfs /var/log\n\
                 mount -t $none -o size=1m sysfs /opt\nfi\n";
    let report = with("logs", lines, "/srv/etc /mnt fuse.bindfs ro 0 0\n");
    assert!(passes(&report), "{report:?}");
    let limits = limits(&report);
    let logs = limits.iter().filter(|limit| limit.contains("`/var/log`"));
    assert_eq!(logs.count(), 1, "{limits:?}");
    assert!(limits
        .iter()
        .any(|limit| limit.contains("`/var/log`") && limit.contains(ONLY)));
    assert!(
        !limits.iter().any(|limit| limit.contains("/opt")),
        "{limits:?}"
    );
    let shown = "`/mnt` (`/srv/etc`) was not looked at: it is a directory, and what shows of it \
                 there is up to a program (`fuse.bindfs`)";
    assert!(limits.contains(&shown), "{limits:?}");
}

/// Two systems on one disk, a rescue in front: the one that a boot loader
/// starts is the one that counts.
#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, sfdisk and losetup"]
fn the_root_is_the_one_the_boot_loader_starts() {
    let dir = Dir::new("menu");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    let own = "root:x:0:0:root:/root:/bin/sh\n";
    dir.file("rescue/etc/passwd", own.as_bytes());
    dir.file("main/etc/passwd", own.as_bytes());
    dir.file("main/etc/main", b"this is the one");
    let table = b"label: gpt\nstart=2048, size=8M\nsize=8M\nsize=8M\n";
    let table = dir.file("table", table);
    // With this menu on the first partition.
    let disk = |menu: &str| {
        let disk = path("disk");
        let _ = fs::remove_file(&disk);
        File::create(&disk).unwrap().set_len(26 << 20).unwrap();
        run(
            "sh",
            &["-c", &format!("sfdisk --quiet {disk} <{}", table.display())],
        );
        dir.file("rescue/boot/grub/grub.cfg", menu.as_bytes());
        let whole = OpenOptions::new().write(true).open(&disk).unwrap();
        for (name, at) in [("rescue", 1 << 20), ("main", 9 << 20)] {
            let image = ext4(&path(name), name, 8 << 20);
            whole.write_all_at(&fs::read(image).unwrap(), at).unwrap();
        }
        // What is locked is on the third.
        whole.write_all_at(b"LUKS\xba\xbe\0\x02", 17 << 20).unwrap();
        disk
    };
    let entry = |name: &str, root: &str| {
        format!("menuentry '{name}' --id {name} {{\n linux /vmlinuz root={root} ro\n}}\n")
    };
    let look = |menu: &str| look_at(&dir, &disk(menu), &job(), false);

    for (menu, root) in [
        // Without a word about it, the first that is a system.
        (String::new(), 1),
        (
            entry("one", "LABEL=main") + &entry("two", "LABEL=rescue"),
            2,
        ),
        (
            format!(
                "set default=1\n{}{}",
                entry("one", "LABEL=main"),
                entry("two", "LABEL=rescue")
            ),
            1,
        ),
        (entry("one", "/dev/sda2"), 2),
    ] {
        let report = look(&menu);
        assert_eq!(report.disk.root, Some(root), "{menu}: {:?}", report.limits);
        assert!(report.rules.iter().any(|r| r.outcome == Outcome::Pass));
    }

    // Which one it is depends on a key somebody holds down.
    let either = entry("one", "LABEL=main") + &entry("two", "LABEL=rescue");
    let report = look(&format!(
        "if keystatus --shift; then set default=1; fi\n{either}"
    ));
    let limits = report.limits.join("; ");
    assert!(
        limits.contains("which root is started cannot be told"),
        "{limits}"
    );

    // On another disk, or in a place that this machine cannot read.
    let report = look(&entry("one", "/dev/mapper/site-root"));
    assert!(!report.rules.iter().any(|r| r.outcome == Outcome::Pass));
    let why = "at its next start the system finds other files than were looked at, so no rule passes: the boot loader gives the kernel `root=/dev/mapper/site-root` (`/boot/grub/grub.cfg`)";
    assert!(report.limits[0].starts_with(why), "{:?}", report.limits);
    let device = run(
        "losetup",
        &["-fP", "--show", &disk(&entry("one", "/dev/sda3"))],
    );
    let exchange = dir.exchange(Some(&job()));
    read(Path::new(&device), &exchange);
    run("losetup", &["-d", &device]);
    let files = answer(&exchange);
    let said = String::from_utf8_lossy(&files[0].bytes).into_owned();
    let why = "the boot loader (`/boot/grub/grub.cfg`) starts the root on partition 3, which this machine cannot read (LUKS, encrypted)";
    assert!(files[0].name == ERROR_FILE && said.contains(why), "{said}");
}

/// Small devices keep the kernel and the boot loader's menu on a partition that
/// the system mounts nowhere. The rules about the kernel need both.
#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, sfdisk and losetup"]
fn a_kernel_on_a_partition_that_the_system_never_mounts_is_found() {
    let dir = Dir::new("beside");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    dir.file("system/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    dir.file("system/lib/modules/6.12.1/kernel/a.ko", b"\x7fELF");
    let table = dir.file("table", b"label: gpt\nstart=2048, size=8M\nsize=8M\n");
    let disk = || {
        let disk = path("disk");
        let _ = fs::remove_file(&disk);
        File::create(&disk).unwrap().set_len(18 << 20).unwrap();
        run(
            "sh",
            &["-c", &format!("sfdisk --quiet {disk} <{}", table.display())],
        );
        let whole = OpenOptions::new().write(true).open(&disk).unwrap();
        for (name, at) in [("boot", 1 << 20), ("system", 9 << 20)] {
            let image = ext4(&path(name), name, 8 << 20);
            whole.write_all_at(&fs::read(image).unwrap(), at).unwrap();
        }
        disk
    };
    let row = |report: &Report| {
        let rules = &report.rules;
        let rule = rules.iter().find(|rule| rule.id == "kernel-settings");
        let rule = rule.unwrap();
        (rule.outcome, rule.note.clone().unwrap_or_default())
    };

    dir.file("boot/readme", b"nothing here");
    let report = look_at(&dir, &disk(), &job(), false);
    let (outcome, note) = row(&report);
    assert_ne!(outcome, Outcome::Fail, "{note}");
    assert!(
        note.contains("no kernel among the system's files"),
        "{note}"
    );
    let limits = report.limits.join("; ");
    assert!(limits.contains("nothing was found that mounts partition 1 (ext4) when the system starts; only a kernel and the files of a boot loader were looked for there"), "{limits}");
    assert!(limits.contains("is not on the disk"), "{limits}");

    // The menu names it, at a place where nobody else would look.
    let menu = "menuentry 'One' { linux /site/image root=LABEL=system }\n";
    dir.file("boot/boot/grub/grub.cfg", menu.as_bytes());
    let mut kernel = vec![0; 128 * 1024];
    let says = b"Linux version 6.12.1 (a@b) #1 ";
    kernel[1000..1000 + says.len()].copy_from_slice(says);
    dir.file("boot/site/image", &kernel);
    dir.file(
        "boot/config-6.12.1",
        b"# Linux/x86 6.12.1 Kernel Configuration\nCONFIG_MODULES=y\n",
    );
    let report = look_at(&dir, &disk(), &job(), false);
    assert_eq!(report.disk.root, Some(2));
    let limits = report.limits.join("; ");
    assert!(!limits.contains("is not on the disk"), "{limits}");
    let (outcome, note) = row(&report);
    assert_eq!(outcome, Outcome::Fail, "{note}");
    let rules = &report.rules;
    let rule = rules.iter().find(|rule| rule.id == "kernel-settings");
    assert_eq!(rule.unwrap().exam, Exam::Noticed);

    // What the kernel is told there can put another directory over the one on
    // the disk.
    let unit = "[Mount]\nWhat=tmpfs\nWhere=/mnt\nType=tmpfs\n";
    units(&dir, "system/usr", "mnt.mount", unit);
    dir.file(
        "system/srv/etc/passwd",
        b"root:x:0:0:root:/root:/bin/sh\ntoor:x:0:0::/:/bin/sh\n",
    );
    for told in ["quiet", "systemd.mount-extra=/srv/etc:/etc:none:bind"] {
        let menu = format!("menuentry 'One' {{ linux /site/image root=LABEL=system {told} }}\n");
        dir.file("boot/boot/grub/grub.cfg", menu.as_bytes());
        let report = look_at(&dir, &disk(), &job(), false);
        assert_eq!(
            found(&report, "one-root-account", "toor"),
            told != "quiet",
            "{told}: {:?}",
            report.limits
        );
    }
}

/// A start script can mount something, take a look at it and take it away again.
/// Once the system runs, the files of the disk are there that lie in that place.
#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, sfdisk and losetup"]
fn what_is_only_mounted_for_a_while_is_not_what_the_system_has() {
    let dir = Dir::new("while");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    let everybody = |name: &str| {
        let file = dir.file(name, b"x");
        fs::set_permissions(file, fs::Permissions::from_mode(0o666)).unwrap();
    };
    // A kernel, a boot menu and something else on the first partition.
    let mut kernel = vec![0; 128 * 1024];
    let says = b"Linux version 6.12.1 (a@b) #1 ";
    kernel[1000..1000 + says.len()].copy_from_slice(says);
    dir.file("boot/vmlinuz", &kernel);
    let menu = b"menuentry 'One' { linux /vmlinuz root=LABEL=system }\n";
    dir.file("boot/boot/grub/grub.cfg", menu);
    dir.file("boot/config-6.12.1", b"CONFIG_MODULES=y\n");
    everybody("boot/theirs");
    dir.file("system/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    dir.file("system/etc/inittab", b"::sysinit:/etc/rc\n");
    fs::create_dir_all(dir.0.join("system/srv")).unwrap();
    fs::create_dir_all(dir.0.join("system/mnt")).unwrap();
    let table = dir.file("table", b"label: gpt\nstart=2048, size=8M\nsize=8M\n");
    let look = |lines: &str| {
        let rc = dir.file("system/etc/rc", format!("#!/bin/sh\n{lines}\n").as_bytes());
        fs::set_permissions(rc, fs::Permissions::from_mode(0o755)).unwrap();
        let disk = path("disk");
        let _ = fs::remove_file(&disk);
        File::create(&disk).unwrap().set_len(18 << 20).unwrap();
        run(
            "sh",
            &["-c", &format!("sfdisk --quiet {disk} <{}", table.display())],
        );
        let whole = OpenOptions::new().write(true).open(&disk).unwrap();
        for (name, at) in [("boot", 1 << 20), ("system", 9 << 20)] {
            let image = ext4(&path(name), name, 8 << 20);
            whole.write_all_at(&fs::read(image).unwrap(), at).unwrap();
        }
        look_at(&dir, &disk, &job(), false)
    };
    let passes = |report: &Report| report.rules.iter().any(|r| r.outcome == Outcome::Pass);
    const OPEN: &str = "no-file-anyone-can-change";
    const KERNEL: &str = "kernel-settings";
    let has = |report: &Report, says: &str| report.limits.iter().any(|limit| limit == says);

    // There is nothing below it: what a command finds there is on the disk.
    let named = "mount LABEL=boot /mnt || exit 1\ncp /mnt/x /run/x\numount /mnt";
    let report = look(named);
    assert!(passes(&report), "{:?}", report.limits);
    assert!(found(&report, OPEN, "/mnt/theirs"));
    assert_eq!(outcome(&report, KERNEL), Outcome::Fail);
    let while_it_starts = "partition 1 (ext4) is mounted only for a while, at `/mnt` as `/etc/rc` \
                           says, when the system starts; ";
    let says = format!("{while_it_starts}it was looked at as if it stayed there");
    assert!(has(&report, &says), "{:?}", report.limits);

    // And where there is something, that is what the system has.
    everybody("system/mnt/open");
    let report = look(named);
    assert!(passes(&report), "{:?}", report.limits);
    assert!(found(&report, OPEN, "/mnt/open") && !found(&report, OPEN, "/mnt/theirs"));
    assert_eq!(outcome(&report, KERNEL), Outcome::Fail);
    let says = format!(
        "{while_it_starts}only a kernel and the files of a boot loader were looked for there"
    );
    assert!(has(&report, &says), "{:?}", report.limits);

    // Nobody knows here which one it is, and nothing hangs on it.
    let report = look(
        "for d in /sys/class/block/*; do\n\
         if mount -o ro \"/dev/${d##*/}\" /mnt; then cp /mnt/x /run/x; umount /mnt; fi\ndone",
    );
    assert!(passes(&report), "{:?}", report.limits);
    assert!(found(&report, OPEN, "/mnt/open"));
    let says =
        "`/etc/rc` mounts `/dev/${d##*/}` at `/mnt` for a while when the system starts, and \
                it was not looked at: its name is only known once the system runs";
    assert!(has(&report, says), "{:?}", report.limits);

    // It stays in the end, at another place or here.
    let report = look(&format!("{named}\nmount LABEL=boot /srv"));
    let at = report.disk.partitions[0].mounted_at.as_deref();
    assert_eq!(at, Some("/srv"), "{:?}", report.limits);
    assert!(found(&report, OPEN, "/srv/theirs"));
    let report = look("mount /dev/$(cat /run/disk) /srv");
    let says = "`/srv` (`/dev/$(cat /run/disk)`, as `/etc/rc` says) was not looked at: its name \
                is only known once the system runs";
    assert!(has(&report, says), "{:?}", report.limits);
    let report = look("mount /dev/$(cat /run/disk) /mnt");
    assert!(!passes(&report), "{:?}", report.limits);
}

/// What a damaged disk gives an error for is there, and nobody saw it: a pass
/// would say that it is in order.
#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, debugfs and losetup"]
fn a_damaged_place_costs_the_answers_that_need_it() {
    let dir = Dir::new("damaged");
    dir.file("root/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    dir.file("root/etc/shadow", b"root:!:20000::::::\n");
    dir.file("root/usr/share/site/open", b"for all to write to");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    let open = path("root/usr/share/site/open");
    fs::set_permissions(open, fs::Permissions::from_mode(0o666)).unwrap();
    let whole = ext4(&path("root"), "root", 24 << 20);
    let outcome = |report: &Report, id: &str| {
        let rule = report.rules.iter().find(|rule| rule.id == id);
        rule.unwrap().outcome
    };
    let (each, accounts) = ("no-file-anyone-can-change", "no-empty-password");
    let report = look_at(&dir, &whole, &job(), false);
    assert_eq!(outcome(&report, each), Outcome::Fail);
    assert_eq!(outcome(&report, accounts), Outcome::Pass);

    // The list of names in a directory, and what the disk knows of a file.
    let size = run("dumpe2fs", &["-h", &whole]);
    let size = size
        .lines()
        .find_map(|line| line.strip_prefix("Block size:"));
    let size: u64 = size.unwrap().trim().parse().unwrap();
    let said = |ask: &str| run("debugfs", &["-R", ask, &whole]);
    let names = said("blocks /usr/share/site");
    let names: u64 = names.split(' ').next().unwrap().parse().unwrap();
    // `… located at block 131, offset 0x0c00`
    let of_file = said("imap /etc/shadow");
    let of_file = of_file.split("at block ").nth(1).unwrap();
    let (block, offset) = of_file.split_once(", offset 0x").unwrap();
    let offset = u64::from_str_radix(offset.trim(), 16).unwrap();
    let of_file = block.parse::<u64>().unwrap() * size + offset;
    for (place, at, loses) in [
        ("/usr/share/site", names * size, each),
        ("/etc/shadow", of_file, accounts),
    ] {
        let disk = path("disk");
        fs::copy(&whole, &disk).unwrap();
        let raw = OpenOptions::new().write(true).open(&disk).unwrap();
        raw.write_all_at(&[0xa5; 128], at).unwrap();
        let report = look_at(&dir, &disk, &job(), false);
        assert_eq!(outcome(&report, loses), Outcome::NotAnswered, "{place}");
        let limits = report.limits.join("; ");
        assert!(limits.contains(place), "{place}: {limits}");
    }
}

#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, mksquashfs, mkswap, sfdisk and losetup"]
fn what_was_not_looked_at_is_said() {
    let dir = Dir::new("said");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    dir.file("root/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    let lines = "LABEL=home /home ext4 defaults 0 2\n/var/tool.img /opt/tool squashfs ro 0 0\n";
    dir.file("root/etc/fstab", lines.as_bytes());
    dir.file("root/home/old/id_rsa", b"left behind");
    fs::create_dir_all(dir.0.join("root/opt/tool")).unwrap();
    dir.file("home/dev/notes", b"mine");

    // Swap space, a file system in a file that is gone, and files under a mount.
    let table = b"label: gpt\nstart=2048, size=8M\nsize=8M\nsize=1M, type=swap\n";
    let (disk, table) = (path("disk"), dir.file("table", table));
    File::create(&disk).unwrap().set_len(19 << 20).unwrap();
    run(
        "sh",
        &["-c", &format!("sfdisk --quiet {disk} <{}", table.display())],
    );
    let swap = path("swap");
    File::create(&swap).unwrap().set_len(1 << 20).unwrap();
    run("mkswap", &["-q", &swap]);
    let whole = OpenOptions::new().write(true).open(&disk).unwrap();
    for (image, at) in [
        (ext4(&path("root"), "root", 8 << 20), 1 << 20),
        (ext4(&path("home"), "home", 8 << 20), 9 << 20),
        (swap, 17 << 20),
    ] {
        whole.write_all_at(&fs::read(image).unwrap(), at).unwrap();
    }
    let report = look_at(&dir, &disk, &job(), false);
    assert!(report.rules.iter().any(|r| r.outcome == Outcome::Pass));
    let limits = report.limits.join("; ");
    for said in [
        "there are files at `/home` that the system covers when it starts, with partition 2",
        "`/opt/tool` (`/var/tool.img`) was not looked at: it is not on this disk",
        "partition 3 is swap space",
    ] {
        assert!(limits.contains(said), "{said}: {limits}");
    }
    // The file is not there, so nothing of this disk was left out.
    let answer = |report: &Report, id: &str| {
        let mut rules = report.rules.iter();
        let rule = rules.find(|rule| rule.id == id).unwrap();
        (rule.outcome, rule.note.clone().unwrap_or_default())
    };
    let each = "no-file-anyone-can-change";
    assert_eq!(answer(&report, each).0, Outcome::Pass);

    // When it is, it holds files that nobody looked at.
    dir.file("root/var/tool.img", b"a file system");
    dir.file(
        "root/etc/fstab",
        b"/var/tool.img /opt/tool squashfs ro 0 0\n",
    );
    let report = look_at(&dir, &ext4(&path("root"), "root", 8 << 20), &job(), false);
    let (outcome, note) = answer(&report, each);
    let why = "`/opt/tool` (`/var/tool.img`) was not looked at: it is a file with a file system";
    assert!(
        outcome == Outcome::NotAnswered && note.starts_with(why),
        "{note}"
    );
    assert_eq!(answer(&report, "one-root-account").0, Outcome::Pass);

    // A squashfs with nothing behind it, and with what was changed since.
    dir.file("plain/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    let (plain, first) = (path("plain"), path("first"));
    run("mksquashfs", &[&plain, &first, "-quiet", "-no-progress"]);
    let end = fs::metadata(&first).unwrap().len();
    let changed = fs::read(ext4(&path("home"), "rootfs_data", 8 << 20)).unwrap();
    for second in [false, true] {
        let whole = OpenOptions::new().write(true).open(&first).unwrap();
        whole.set_len(16 << 20).unwrap();
        if second {
            let at = end.next_multiple_of(64 * 1024);
            whole.write_all_at(&changed, at).unwrap();
        }
        let report = look_at(&dir, &first, &job(), false);
        let passes = report.rules.iter().any(|r| r.outcome == Outcome::Pass);
        assert_eq!(passes, !second, "{:?}", report.limits);
        let limits = report.limits.join("; ");
        let said = limits.contains("a second file system (ext4)");
        assert_eq!(said, second, "{limits}");
    }
}

#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, sfdisk and losetup"]
fn a_partition_for_home_is_found_by_its_purpose_where_the_system_does_so() {
    let dir = Dir::new("purpose");
    dir.file("root/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    fs::create_dir_all(dir.0.join("root/home")).unwrap();
    dir.file("home/dev/notes", b"mine");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    let table = dir.file(
        "table",
        b"label: gpt\nstart=2048, size=8M\nsize=8M, type=933AC7E1-2EB4-4F13-B844-0E14E2AEF915\n",
    );
    let mut disks = Vec::new();
    for generator in [false, true] {
        if generator {
            let name = "root/usr/lib/systemd/system-generators/systemd-gpt-auto-generator";
            dir.file(name, b"\x7fELF");
        }
        let disk = path(if generator { "by-purpose" } else { "by-nobody" });
        File::create(&disk).unwrap().set_len(18 << 20).unwrap();
        run(
            "sh",
            &["-c", &format!("sfdisk --quiet {disk} <{}", table.display())],
        );
        let whole = OpenOptions::new().write(true).open(&disk).unwrap();
        for (name, at) in [("root", 1 << 20), ("home", 9 << 20)] {
            let image = fs::read(ext4(&path(name), name, 8 << 20)).unwrap();
            whole.write_all_at(&image, at).unwrap();
        }
        let report = look_at(&dir, &disk, &job(), false);
        let limits = limits(&report).into_iter().map(str::to_string);
        let at = report.disk.partitions[1].mounted_at.clone();
        disks.push((at, limits.collect::<Vec<_>>()));
    }
    let left = "nothing was found that mounts partition 2 (ext4) when the system starts; only a kernel and the files of a boot loader were looked for there";
    assert_eq!(disks[0], (None, vec![left.to_string()]));
    assert_eq!(disks[1], (Some("/home".to_string()), Vec::new()));
}

#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, sfdisk and losetup"]
fn a_partition_can_say_what_else_is_mounted() {
    let dir = Dir::new("further");
    dir.file("root/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    dir.file("root/etc/fstab", b"LABEL=usr /usr ext4 ro 0 2\n");
    for empty in ["root/usr", "root/var"] {
        fs::create_dir_all(dir.0.join(empty)).unwrap();
    }
    // The unit for /var is only there once /usr is.
    let unit = "[Mount]\nWhat=/dev/disk/by-label/var\nWhere=/var\n";
    units(&dir, "usr", "var.mount", unit);
    let open = dir.file("var/lib/open", b"anybody writes here");
    fs::set_permissions(open, fs::Permissions::from_mode(0o666)).unwrap();
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    let table = dir.file(
        "table",
        b"label: gpt\nstart=2048, size=8M\nsize=8M\nsize=8M\n",
    );
    let disk = path("disk");
    File::create(&disk).unwrap().set_len(26 << 20).unwrap();
    run(
        "sh",
        &["-c", &format!("sfdisk --quiet {disk} <{}", table.display())],
    );
    let whole = OpenOptions::new().write(true).open(&disk).unwrap();
    for (name, at) in [("root", 1 << 20), ("usr", 9 << 20), ("var", 17 << 20)] {
        let image = fs::read(ext4(&path(name), name, 8 << 20)).unwrap();
        whole.write_all_at(&image, at).unwrap();
    }
    let report = look_at(&dir, &disk, &job(), false);
    let partitions = report.disk.partitions.iter();
    let at: Vec<Option<&str>> = partitions.map(|p| p.mounted_at.as_deref()).collect();
    assert_eq!(at, [Some("/"), Some("/usr"), Some("/var")]);
    assert!(found(&report, "no-file-anyone-can-change", "/var/lib/open"));
    assert_eq!(limits(&report), Vec::<&str>::new());
}

#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, sfdisk and losetup"]
fn a_disk_with_two_partitions_is_put_together_and_left_as_it_was() {
    let dir = Dir::new("whole");
    dir.file("root/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    dir.file("root/etc/fstab", b"LABEL=second /boot ext4 defaults 0 2\n");
    fs::create_dir_all(dir.0.join("root/boot")).unwrap();
    dir.file("boot/vmlinuz", b"kernel");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    let disk = path("disk");
    File::create(&disk).unwrap().set_len(18 << 20).unwrap();
    let table = dir.file("table", b"label: gpt\nstart=2048, size=8M\nsize=8M\n");
    run(
        "sh",
        &["-c", &format!("sfdisk --quiet {disk} <{}", table.display())],
    );
    let whole = OpenOptions::new().write(true).open(&disk).unwrap();
    for (name, label, at) in [("root", "first", 1 << 20), ("boot", "second", 9 << 20)] {
        let image = fs::read(ext4(&path(name), label, 8 << 20)).unwrap();
        whole.write_all_at(&image, at).unwrap();
    }
    let before = fs::read(&disk).unwrap();

    let look = |job: Job| look_at(&dir, &disk, &job, false);
    let report = look(Job {
        openscap: Some(OpenscapJob::default()),
        ..job()
    });
    assert_eq!(
        (report.disk.table.as_str(), report.disk.root),
        ("gpt", Some(1))
    );
    let partitions = report.disk.partitions.iter();
    let at: Vec<Option<&str>> = partitions.map(|p| p.mounted_at.as_deref()).collect();
    assert_eq!(at, [Some("/"), Some("/boot")]);
    assert_eq!(report.rules.len(), sysemble_audit::catalogue::RULES.len());
    assert_eq!(report.openscap, None);
    let limits = report.limits.join("; ");
    assert!(
        limits.contains("build-reader.sh --with-openscap"),
        "{limits}"
    );
    assert!(!limits.contains("copy"), "{limits}");
    assert!(fs::read(&disk).unwrap() == before, "the disk is as it was");

    // The declaration's word for where the root is counts, and is doubted.
    let system = serde_json::json!({
        "apiVersion": "sysemble.dev/system/v1", "name": "x", "root_partition": 2,
    });
    let report = look(Job {
        system: serde_json::from_value(system).unwrap(),
        ..job()
    });
    assert_eq!(report.disk.root, Some(2));
    assert!(report.limits[0].contains("neither an /etc/passwd nor"));
    let left = "nothing was found that mounts partition 1 (ext4) when the system starts";
    assert!(report.limits[1].contains(left));
}

/// A `/usr` has a first program in it and is no root all the same: every path in
/// it would be a level too high, and no program would find its libraries.
#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, sfdisk and losetup"]
fn what_belongs_at_usr_is_never_taken_for_the_root() {
    let dir = Dir::new("usr");
    for name in ["usr/bin/sh", "usr/share/licence", "usr/lib/os-release"] {
        dir.file(name, b"x");
    }
    for name in ["usr/sbin/init", "usr/lib/systemd/systemd"] {
        dir.file(name, b"\x7fELF");
    }
    dir.file("root/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    fs::create_dir_all(dir.0.join("root/usr")).unwrap();
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    let table = dir.file("table", b"label: gpt\nstart=2048, size=8M\nsize=8M\n");
    let disk = || {
        let disk = path("disk");
        let _ = fs::remove_file(&disk);
        File::create(&disk).unwrap().set_len(18 << 20).unwrap();
        run(
            "sh",
            &["-c", &format!("sfdisk --quiet {disk} <{}", table.display())],
        );
        let whole = OpenOptions::new().write(true).open(&disk).unwrap();
        for (name, at) in [("usr", 1 << 20), ("root", 9 << 20)] {
            let image = fs::read(ext4(&path(name), name, 8 << 20)).unwrap();
            whole.write_all_at(&image, at).unwrap();
        }
        disk
    };
    let report = look_at(&dir, &disk(), &job(), false);
    let partitions = report.disk.partitions.iter();
    let at: Vec<Option<&str>> = partitions.map(|p| p.mounted_at.as_deref()).collect();
    assert_eq!(
        (report.disk.root, at),
        (Some(2), vec![Some("/usr"), Some("/")])
    );
    let limits = report.limits.join("; ");
    assert!(
        limits.contains("partition 1 was taken for `/usr`"),
        "{limits}"
    );

    // One that makes the rest when it starts: there is no root to look at,
    // whatever the declaration says.
    fs::remove_dir_all(dir.0.join("root/etc")).unwrap();
    let device = run("losetup", &["-fP", "--show", &disk()]);
    let declared = serde_json::json!({
        "apiVersion": "sysemble.dev/system/v1", "name": "x", "root_partition": 2,
    });
    let looks = [None, serde_json::from_value(declared).unwrap()].map(|system| {
        let exchange = dir.exchange(Some(&Job { system, ..job() }));
        assert_eq!(read(Path::new(&device), &exchange).status.code(), Some(7));
        error(&exchange)
    });
    run("losetup", &["-d", &device]);
    let why = "partition 1 is the `/usr` of a system whose `/etc` is on no partition";
    assert!(looks.iter().all(|said| said.contains(why)), "{looks:?}");
    assert!(looks[0].starts_with("no system was found"), "{looks:?}");
    assert!(looks[1].contains("neither an /etc/passwd nor"), "{looks:?}");
}

/// A directory whose name is gone: its files are on the disk and in use, no
/// list shows them, and the file system still counts them.
#[test]
#[ignore = "mounts a disk over a loop device: needs root, mke2fs, debugfs and losetup"]
fn what_the_file_system_counts_and_nobody_finds_leaves_no_answer() {
    let dir = Dir::new("counted");
    let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
    dir.file("root/etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    dir.file("root/etc/group", b"root:x:0:\n");
    dir.file("root/usr/lib/known/x", b"x");
    // One file with two names is one.
    fs::hard_link(path("root/usr/lib/known/x"), path("root/usr/lib/known/y")).unwrap();
    // Below a place where the system puts something else, and hidden there.
    dir.file("root/srv/old/under/x", b"x");
    dir.file("root/srv/new/x", b"x");
    dir.file("root/etc/fstab", b"/srv/new /srv/old none bind 0 0\n");
    fs::create_dir_all(path("root/proc/1/task")).unwrap();
    for name in ["lost", "lost/deeper"] {
        dir.file(&format!("root/usr/lib/{name}/open"), b"x");
    }
    let whole = ext4(&path("root"), "root", 24 << 20);
    let each_file = "every-owner-exists";
    let report = look_at(&dir, &whole, &job(), false);
    assert_eq!(outcome(&report, each_file), Outcome::Pass, "{report:?}");
    let says_so = |report: &Report| {
        let mut limits = report.limits.iter();
        limits
            .find(|limit| limit.contains("were not found"))
            .cloned()
    };
    assert_eq!(says_so(&report), None);

    let torn = path("torn");
    fs::copy(&whole, &torn).unwrap();
    run("debugfs", &["-w", "-R", "unlink /usr/lib/lost", &torn]);
    for exam in [true, false] {
        let job = Job { exam, ..job() };
        let report = look_at(&dir, &torn, &job, false);
        let why = says_so(&report).unwrap();
        // Two directories and two files.
        assert!(why.contains("4 of them were not found"), "{why}");
        assert_eq!(outcome(&report, each_file), Outcome::NotAnswered);
        // What goes by single files has its answer.
        assert_eq!(outcome(&report, "one-root-account"), Outcome::Pass);
    }
}
