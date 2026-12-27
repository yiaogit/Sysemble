use super::image::make;
use super::*;
use crate::little::{Damage, Little};

fn read(little: &Little) -> KernelLines {
    KernelLines::read(&little.tree)
}

/// Every entry: `*` for one that is started when nobody chooses, `?` when that
/// is not sure, its name, its kernel and its words.
fn all(little: &Little) -> Vec<String> {
    let one = |line: KernelLine| {
        let sign = match (line.default, line.sure) {
            (true, true) => "* ",
            (true, false) => "? ",
            _ => "",
        };
        format!(
            "{sign}{}|{}|{}",
            line.entry,
            line.kernel,
            line.words.join(" ")
        )
    };
    read(little).told().into_iter().map(one).collect()
}

fn with(files: &[(&str, &str)]) -> Little {
    let little = Little::new();
    for (path, text) in files {
        little.file(path, 0o644, *text);
    }
    little
}

#[test]
fn a_line_falls_into_words_as_the_kernel_takes_it() {
    let line = "root=UUID=1  quiet systemd.run=\"/bin/x y\" \"a b\"=c\tlast";
    let wanted = [
        "root=UUID=1",
        "quiet",
        "systemd.run=/bin/x y",
        "a b=c",
        "last",
    ];
    assert_eq!(words(line), wanted);
}

#[test]
fn a_later_version_is_later() {
    // The first six are the manual's own, the older one first.
    let sorted = [
        "122.1",
        "123~rc1-1",
        "123",
        "123-a",
        "123-a.1",
        "123-1",
        "123-1.1",
        "123^post1",
        "123.a-1",
        "123.1-1",
        "123a-1",
        "124-1",
    ];
    for (index, one) in sorted.iter().enumerate() {
        for (number, other) in sorted.iter().enumerate() {
            assert_eq!(versions(one, other), index.cmp(&number), "{one} {other}");
        }
    }
    for (one, other) in [
        ("6.8.0-9", "6.8.0-10"),
        ("5.15", "6.1"),
        ("1", "1.1"),
        ("a-1", "b-1"),
    ] {
        assert_eq!(versions(one, other), Ordering::Less, "{one} {other}");
        assert_eq!(versions(other, one), Ordering::Greater, "{other} {one}");
    }
    for (one, other) in [("6.08", "6.8"), ("a_1", "a1"), ("", "+")] {
        assert_eq!(versions(one, other), Ordering::Equal, "{one} {other}");
    }
}

/// Two entries, the second in a menu below, as `grub-mkconfig` writes them.
const MENU: &str = "if [ -s $prefix/grubenv ]; then\n  load_env\nfi\n\
    if [ \"${next_entry}\" ]; then\n  set default=\"${next_entry}\"\nelse\n  set default=\"DEFAULT\"\nfi\n\
    menuentry 'One' --id first { linux /vmlinuz-1 root=/dev/sda1 quiet\n initrd /initrd-1 }\n\
    submenu 'More' --id more { menuentry 'Two' --id second { linux /vmlinuz-2 root=/dev/sda1 single } }\n\
    menuentry 'Other system' { chainloader +1 }\n";

fn menu(default: &str) -> String {
    MENU.replace("DEFAULT", default)
}

#[test]
fn grub_starts_the_entry_it_is_told_to() {
    let first = [
        "* One|/vmlinuz-1|root=/dev/sda1 quiet",
        "Two|/vmlinuz-2|root=/dev/sda1 single",
    ];
    let second = [
        "* Two|/vmlinuz-2|root=/dev/sda1 single",
        "One|/vmlinuz-1|root=/dev/sda1 quiet",
    ];
    for (default, wanted) in [
        ("0", &first),
        ("first", &first),
        ("One", &first),
        ("nothing that is there", &first),
        ("1>0", &second),
        ("more>second", &second),
        ("More>Two", &second),
    ] {
        for place in ["/boot/grub", "/boot/grub2", "/boot/efi/EFI/any", "/grub"] {
            let little = with(&[(&format!("{place}/grub.cfg"), &menu(default))]);
            assert_eq!(all(&little), wanted, "{default} in {place}");
        }
    }
    // The other system tells no kernel of this one anything.
    let little = with(&[("/boot/grub/grub.cfg", &menu("2"))]);
    let wanted = [
        "One|/vmlinuz-1|root=/dev/sda1 quiet",
        "Two|/vmlinuz-2|root=/dev/sda1 single",
    ];
    assert_eq!(all(&little), wanted);
    assert!(read(&little).nothing_is_known().is_some());
}

#[test]
fn grub_remembers_an_entry() {
    for (env, sign) in [
        ("saved_entry=more>second\n", "* Two"),
        ("saved_entry=first\n", "* One"),
        ("saved_entry=first\nnext_entry=more>second\n", "* Two"),
        ("", "* One"),
    ] {
        let env = format!("# GRUB Environment Block\n{env}######");
        let little = with(&[
            ("/boot/grub/grub.cfg", &menu("${saved_entry}")),
            ("/boot/grub/grubenv", &env),
        ]);
        assert!(
            all(&little)[0].starts_with(sign),
            "{env}: {:?}",
            all(&little)
        );
    }
}

/// A menu may take the kernel, its words and its memory disk from a file with
/// any name, and look first whether it is there.
#[test]
fn a_menu_goes_by_any_file_it_names() {
    let menu = "load_env -f PLACEany.vars\nif [ -f PLACEmore.vars ]; then\n  \
                load_env --file PLACEmore.vars more\nelse\n  set more=none\nfi\n\
                menuentry 'Any' {\n  linux PLACE$its_kernel root=/dev/sda1 $its_words $more\n  \
                if [ -f PLACE$its_memory ]; then\n    initrd PLACE$its_memory\n  fi\n}\n";
    let first = "# Of this kernel\nits_kernel=k-1\nits_words=quiet panic=9\nits_memory=m-1\n";
    let second = "more=lsm=x\nits_kernel=no\n";
    let seen = |place: &str, files: &[(&str, &str)]| {
        let menu = menu.replace("PLACE", place);
        let mut all = vec![("/boot/any-grub/grub.cfg", "")];
        all[0] = ("/boot/grub/grub.cfg", &menu);
        all.extend(files);
        let read = read(&with(&all));
        let lines: Vec<String> = read
            .lines
            .iter()
            .map(|line| {
                let words = line.told.iter().map(|word| word.text.as_str());
                let words = words.collect::<Vec<_>>().join(" ");
                format!("{}|{words}|{}", line.kernel, line.memory.join(" "))
            })
            .collect();
        (lines, read.limits())
    };
    let all = [
        ("/boot/any.vars", first),
        ("/boot/more.vars", second),
        ("/boot/k-1", "x"),
        ("/boot/m-1", "x"),
    ];
    // Below the root of the system, on a partition of its own, and behind the
    // name of one.
    for place in ["/boot/", "/", "(hd0,gpt2)/", "($root)/boot/"] {
        let (lines, limits) = seen(place, &all);
        let wanted = format!("{place}k-1|root=/dev/sda1 quiet panic=9 lsm=x|{place}m-1");
        let wanted = wanted.replace("$root", "${root}");
        assert_eq!(lines, [wanted], "{place}");
        assert!(limits.is_empty(), "{limits:?}");
    }
    // One that is not there is said, unless the menu asked for it first.
    let (_, limits) = seen("/boot/", &all[1..]);
    assert_eq!(
        limits,
        ["`/boot/grub/grub.cfg` goes by `/boot/any.vars`, and that is not seen on this disk"]
    );
    let (lines, limits) = seen("/boot/", &all[..1]);
    assert_eq!(
        lines,
        ["/boot/k-1|root=/dev/sda1 quiet panic=9 none|/boot/m-1"]
    );
    assert!(limits.is_empty(), "{limits:?}");
}

/// Where GRUB cannot write into a file, it remembers in blocks of the disk that
/// none has. Any entry may be named there, and nothing else is lost with that.
#[test]
fn what_grub_remembers_outside_of_files_is_not_known() {
    let menu = "load_env\nif [ \"${env_block}\" ]; then\n  \
                set env_block=\"(${root})${env_block}\"\n  load_env -f \"${env_block}\"\nfi\n\
                set default=\"${saved_entry}\"\n\
                menuentry 'One' --id one { linux /k-1 root=/dev/a }\n\
                menuentry 'Two' --id two { linux /k-2 root=/dev/a single }\n";
    let system = |env: &str| {
        with(&[
            ("/boot/grub2/grub.cfg", menu),
            ("/boot/grub2/grubenv", &format!("saved_entry=two\n{env}")),
        ])
    };
    let wanted = ["* Two|/k-2|root=/dev/a single", "One|/k-1|root=/dev/a"];
    assert_eq!(all(&system("")), wanted);
    assert!(read(&system("")).limits().is_empty());
    let little = system("env_block=512+1\n");
    let wanted = ["? One|/k-1|root=/dev/a", "? Two|/k-2|root=/dev/a single"];
    assert_eq!(all(&little), wanted);
    let read = read(&little);
    assert!(read.unseen.is_empty(), "{:?}", read.unseen);
    assert_eq!(
        read.limits(),
        ["`/boot/grub2/grub.cfg` lets GRUB remember which entry it starts in blocks of the disk \
          that belong to no file (`512+1`), and what is there was not read"]
    );
}

/// Red Hat and its relatives count how often a start went wrong, and take the
/// second entry when it was too often: `/etc/grub.d/08_fallback_counting`.
pub(crate) const COUNTED: &str = "if [ -f ${config_directory}/grubenv ]; then\n\
    \x20 load_env -f ${config_directory}/grubenv\n\
    elif [ -s $prefix/grubenv ]; then\n  load_env\nfi\n\
    if [ \"${next_entry}\" ] ; then\n   set default=\"${next_entry}\"\n\
    else\n   set default=\"${saved_entry}\"\nfi\n\
    insmod increment\n\
    # Check if boot_counter exists and boot_success=0 to activate this behaviour.\n\
    if [ -n \"${boot_counter}\" -a \"${boot_success}\" = \"0\" ]; then\n\
    \x20 # if countdown has ended, choose to boot rollback deployment,\n\
    \x20 if  [ \"${boot_counter}\" = \"0\" -o \"${boot_counter}\" = \"-1\" ]; then\n\
    \x20   set default=1\n    set boot_counter=-1\n\
    \x20 else\n    decrement boot_counter\n  fi\n  save_env boot_counter\nfi\n\
    insmod blscfg\nblscfg\n";

#[test]
fn grub_counts_the_starts_that_went_wrong() {
    let entry = |version: &str, root: &str| {
        format!("title {version}\nversion {version}\nlinux /k-{version}\noptions root={root}\n")
    };
    let system = |env: &str| {
        let little = with(&[
            ("/boot/grub2/grub.cfg", COUNTED),
            (
                "/boot/loader/entries/a-6.12.conf",
                &entry("6.12", "/dev/sda1"),
            ),
            (
                "/boot/loader/entries/a-0-rescue.conf",
                &entry("0-rescue", "/dev/sda2"),
            ),
        ]);
        if !env.is_empty() {
            let env = format!("# GRUB Environment Block\n{env}######");
            little.file("/boot/grub2/grubenv", 0o644, env);
        }
        little
    };
    let newest = "* 6.12|/k-6.12|root=/dev/sda1";
    let second = "* 0-rescue|/k-0-rescue|root=/dev/sda2";
    for (env, wanted) in [
        // What is not in it is empty, and without the file all is.
        ("", newest),
        ("# nothing\n", newest),
        ("boot_success=1\nboot_counter=0\n", newest),
        ("boot_success=0\n", newest),
        ("boot_success=0\nboot_counter=2\n", newest),
        ("boot_success=0\nboot_counter=0\n", second),
        ("boot_success=0\nboot_counter=-1\n", second),
        ("saved_entry=a-0-rescue\n", second),
    ] {
        assert_eq!(all(&system(env))[0], wanted, "{env}");
    }
    // What stands in one that cannot be read may be about any of them.
    let little = system("boot_success=0\n");
    little.damaged("/boot/grub2/grubenv", Damage::Read);
    let found = all(&little);
    assert!(found.iter().all(|line| line.starts_with("? ")), "{found:?}");
    let limits = read(&little).limits();
    assert!(
        limits.iter().any(|why| why.contains("grubenv")),
        "{limits:?}"
    );
}

#[test]
fn a_stub_on_the_firmwares_partition_only_leads_to_the_menu() {
    let stub = "search.fs_uuid 1 root\nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n";
    let little = with(&[
        ("/boot/efi/EFI/any/grub.cfg", stub),
        ("/boot/grub/grub.cfg", &menu("0")),
    ]);
    assert_eq!(all(&little)[0], "* One|/vmlinuz-1|root=/dev/sda1 quiet");
}

/// An entry can lead to another file, and what is started then is what that one
/// starts by itself.
#[test]
fn a_menu_can_lead_to_that_of_another_file() {
    let entry = |title: &str, told: &str| {
        format!("menuentry '{title}' {{\nlinux /k root=/dev/a {told}\n}}\n")
    };
    let inner = format!(
        "default=1\n{}{}",
        entry("In", "quiet"),
        entry("It", "single")
    );
    let to = |file: &str| format!("menuentry 'Go' {{\nset root=hd0,1\nconfigfile {file}\n}}\n");
    let of = |outer: &str| {
        let little = with(&[
            ("/boot/grub/grub.cfg", outer),
            ("/boot/grub/more/it.cfg", &inner),
        ]);
        (all(&little), read(&little).limits())
    };
    let (inside, other) = ("In|/k|root=/dev/a quiet", "It|/k|root=/dev/a single");
    let meant = format!("* {other}");
    for file in [
        "/boot/grub/more/it.cfg",
        "($root)/grub/more/it.cfg",
        "$prefix/grub/more/it.cfg",
    ] {
        let (found, limits) = of(&(to(file) + &entry("Own", "")));
        let own = "Own|/k|root=/dev/a".to_string();
        assert_eq!(found, [meant.clone(), inside.to_string(), own], "{file}");
        assert_eq!(limits.len(), 0, "{limits:?}");
    }
    // One that nobody chooses, and one that is not there.
    let (found, limits) = of(&(entry("Own", "") + &to("/boot/grub/more/it.cfg")));
    assert_eq!(found, ["* Own|/k|root=/dev/a", inside, other]);
    assert_eq!(limits.len(), 0, "{limits:?}");
    assert_eq!(of(&(entry("Own", "") + &to("/grub/none.cfg"))).1.len(), 0);
    let (_, limits) = of(&(to("/grub/none.cfg") + &entry("Own", "")));
    assert!(
        limits.iter().any(|why| why.contains("`/grub/none.cfg`")),
        "{limits:?}"
    );
    // Before anybody sees the menu.
    let (found, _) = of(&(entry("Own", "") + "configfile /boot/grub/more/it.cfg\n"));
    assert_eq!(found, [&meant, "Own|/k|root=/dev/a", inside]);
    let perhaps = "if keystatus --shift; then configfile /boot/grub/more/it.cfg; fi\n";
    let (found, _) = of(&(entry("Own", "") + perhaps));
    assert_eq!(
        found,
        ["? Own|/k|root=/dev/a", &format!("? {other}"), inside]
    );
    // One that leads back.
    assert_eq!(of(&to("/boot/grub/grub.cfg")).0.len(), 0);
}

/// The same with the others.
#[test]
fn the_others_lead_to_further_files_too() {
    let config = "DEFAULT b\nLABEL a\nLINUX /k\nAPPEND quiet\nLABEL b\nLINUX /k\nAPPEND single\n";
    for file in ["/extra/more.conf", "/boot/extra/more.conf"] {
        let outer = format!("LABEL go\nCONFIG {file}\nLABEL own\nLINUX /k\nAPPEND own\n");
        let little = with(&[
            ("/boot/extlinux/extlinux.conf", &outer),
            ("/boot/extra/more.conf", config),
        ]);
        assert_eq!(
            all(&little),
            ["* b|/k|single", "a|/k|quiet", "own|/k|own"],
            "{file}"
        );
    }
    let little = with(&[("/boot/extlinux.conf", "LABEL go\nCONFIG /none.conf\n")]);
    let limits = read(&little).limits();
    assert!(
        limits.iter().any(|why| why.contains("none.conf")),
        "{limits:?}"
    );

    let script = "load mmc 0:1 ${scriptaddr} /boot/more.scr\nsource ${scriptaddr}\nbooti 1 2 3\n";
    let little = with(&[]);
    little.file("/boot/boot.scr", 0o644, make::wrapped(script));
    let limits = read(&little).limits();
    assert!(
        limits.iter().any(|why| why.contains("more.scr")),
        "{limits:?}"
    );
    little.file(
        "/boot/more.scr",
        0o644,
        make::wrapped("setenv bootargs single\n"),
    );
    assert_eq!(all(&little), ["* ||single"]);

    let little = with(&[(
        "/boot/grub/menu.lst",
        "default 0\ntitle One\nconfigfile (hd0,0)/other.lst\ntitle Two\nkernel /k single\n",
    )]);
    let limits = read(&little).limits();
    assert!(
        limits.iter().any(|why| why.contains("other.lst")),
        "{limits:?}"
    );
}

#[test]
fn entries_of_the_specification_stand_in_grubs_menu() {
    let entry = |version: &str| {
        format!("title Any ({version})\nversion {version}\nlinux /vmlinuz-{version}\noptions $kernelopts v={version}\n")
    };
    let cfg =
        "load_env\nset default=\"${saved_entry}\"\nset kernelopts=\"root=/dev/a ro\"\nblscfg\n";
    let old = entry("5.9");
    let new = entry("5.10");
    let mut files = vec![
        ("/boot/grub2/grub.cfg", cfg),
        ("/boot/loader/entries/id-5.9.conf", &old),
        ("/boot/loader/entries/id-5.10.conf", &new),
    ];
    let (one, other) = (
        "Any (5.10)|/vmlinuz-5.10|root=/dev/a ro v=5.10",
        "Any (5.9)|/vmlinuz-5.9|root=/dev/a ro v=5.9",
    );
    assert_eq!(all(&with(&files)), [format!("* {one}"), other.to_string()]);
    files.push(("/boot/grub2/grubenv", "saved_entry=id-5.9\n"));
    assert_eq!(all(&with(&files)), [format!("* {other}"), one.to_string()]);
}

#[test]
fn systemds_boot_loader_goes_by_its_settings_and_then_by_the_order() {
    let entry = |rest: &str| format!("title T\n{rest}");
    let a = entry("version 6.1\nlinux /a\noptions root=/dev/a\noptions quiet\n");
    let b = entry("version 6.12\nlinux /b\noptions root=/dev/b\n");
    let old = entry("sort-key z\nversion 1\nlinux /c\noptions root=/dev/c\n");
    let base = [
        ("/efi/loader/entries/a.conf", a.as_str()),
        ("/efi/loader/entries/b.conf", b.as_str()),
    ];
    let first = |more: &[(&str, &str)]| {
        let files: Vec<(&str, &str)> = base.iter().chain(more).copied().collect();
        let all = all(&with(&files));
        let default: Vec<&str> = all
            .iter()
            .filter(|l| l.starts_with(['*', '?']))
            .map(|l| &l[2..5])
            .collect();
        default.join(" ")
    };
    assert_eq!(first(&[]), "T|/");
    assert_eq!(all(&with(&base))[0], "* T|/b|root=/dev/b");
    // One with a key to sort by stands before those without.
    let with_key = [
        base[0],
        base[1],
        ("/efi/loader/entries/c.conf", old.as_str()),
    ];
    assert_eq!(all(&with(&with_key))[0], "* T|/c|root=/dev/c");
    // No tries are left for this one.
    let bad = [base[0], ("/efi/loader/entries/b+0-3.conf", b.as_str())];
    assert_eq!(all(&with(&bad))[0], "* T|/a|root=/dev/a quiet");
    for (settings, wanted) in [
        ("default a.conf\n", vec!["* T|/a|root=/dev/a quiet"]),
        ("timeout 3\ndefault a*\n", vec!["* T|/a|root=/dev/a quiet"]),
        ("default none\n", vec!["* T|/b|root=/dev/b"]),
        (
            "default @saved\n",
            vec!["? T|/b|root=/dev/b", "? T|/a|root=/dev/a quiet"],
        ),
    ] {
        let files = [base[0], base[1], ("/efi/loader/loader.conf", settings)];
        assert_eq!(all(&with(&files))[..wanted.len()], wanted, "{settings}");
    }
}

#[test]
fn a_kernel_for_the_firmware_has_its_line_in_it() {
    let little = Little::new();
    let kernel = make::program(&[
        (".osrel", "ID=any\nPRETTY_NAME=\"Any 1\"\nVERSION_ID=1\n"),
        (".cmdline", "root=/dev/a quiet\n"),
    ]);
    little.file("/efi/EFI/Linux/any-1.efi", 0o644, kernel);
    let line = "Any 1|/efi/EFI/Linux/any-1.efi|root=/dev/a quiet";
    assert_eq!(all(&little), [format!("* {line}")]);
    // Words can lie beside it.
    let more = make::program(&[(".cmdline", "debug")]);
    little.file("/efi/EFI/Linux/any-1.efi.extra.d/x.addon.efi", 0o644, more);
    assert_eq!(all(&little), [format!("* {line} debug")]);
    let told = read(&little);
    let words: Vec<(String, String)> = told.words().into_iter().map(|w| (w.text, w.by)).collect();
    assert_eq!(words[2].1, "/efi/EFI/Linux/any-1.efi.extra.d/x.addon.efi");
    // A program that is no kernel says nothing.
    let little = Little::new();
    little.file(
        "/efi/EFI/BOOT/BOOTX64.EFI",
        0o644,
        make::program(&[(".text", "x")]),
    );
    assert!(all(&little).is_empty());
}

/// Of the entry that is started, however a boot loader writes it.
#[test]
fn every_loader_says_which_initial_memory_disk_it_hands_over() {
    let wrapped = make::wrapped(
        "load mmc 0:1 ${a} /Image\nload mmc 0:1 ${b} /uInitrd\nsetenv bootargs root=/dev/a\nbooti ${a} ${b}",
    );
    let program = make::program(&[(".cmdline", "root=/dev/a"), (".initrd", "07070")]);
    let without = make::program(&[(".cmdline", "root=/dev/a")]);
    let text = |text: &str| text.as_bytes().to_vec();
    for (path, says, disks) in [
        ("/boot/grub/grub.cfg", text(&menu("0")), "/initrd-1"),
        ("/boot/grub/grub.cfg", text(&menu("more>second")), ""),
        (
            "/boot/grub/grub.cfg",
            text("menuentry 'x' {\nlinux16 /k\ninitrd16 --nounzip /ucode /i\n}\n"),
            "/i /ucode",
        ),
        (
            "/boot/grub/grub.cfg",
            text("menuentry 'Xen' {\nmultiboot2 /xen.gz\nmodule2 /vmlinuz placeholder root=/dev/a\nmodule2 --nounzip /initrd.img\n}\n"),
            "/initrd.img",
        ),
        (
            "/boot/grub/menu.lst",
            text("title a\nroot (hd0,0)\nkernel /k root=/dev/a\ninitrd /i\n"),
            "/i",
        ),
        (
            "/boot/loader/entries/a.conf",
            text("title a\nlinux /k\ninitrd /ucode.img\ninitrd /i $tuned_initrd\noptions root=/dev/a\n"),
            "/i /ucode.img",
        ),
        (
            "/boot/loader/entries/a.conf",
            text("title a\nlinux /k\noptions root=/dev/a initrd=\\i,\\j\n"),
            "/i /j",
        ),
        ("/efi/EFI/Linux/a.efi", program, "/efi/EFI/Linux/a.efi"),
        ("/efi/EFI/Linux/a.efi", without, ""),
        (
            "/boot/extlinux/extlinux.conf",
            text("LABEL a\nLINUX /k\nINITRD /ucode,/i\nAPPEND root=/dev/a\n"),
            "/i /ucode",
        ),
        (
            "/boot/syslinux/syslinux.cfg",
            text("LABEL a\nKERNEL k\nAPPEND initrd=i root=/dev/a\n"),
            "i",
        ),
        (
            "/boot/limine.conf",
            text("/a\nprotocol: linux\nkernel_path: boot():/k\ncmdline: root=/dev/a\nmodule_path: boot():/i\n"),
            "boot():/i",
        ),
        ("/boot/boot.scr", wrapped, "/uInitrd"),
    ] {
        let little = Little::new();
        little.file(path, 0o644, says.clone());
        let found = read(&little).memory_disks().into_iter();
        let found: Vec<String> = found.map(|(file, _)| file).collect();
        assert_eq!(found.join(" "), disks, "{}", String::from_utf8_lossy(&says));
    }
    for (settings, disks) in [
        ("initramfs initramfs8 followkernel\n", "initramfs8"),
        ("ramfsfile=other\n", "other"),
        ("auto_initramfs=1\n", "initramfs8"),
        ("auto_initramfs=0\n", ""),
    ] {
        let little = with(&[
            ("/boot/firmware/config.txt", settings),
            ("/boot/firmware/cmdline.txt", "root=/dev/a\n"),
            ("/boot/firmware/initramfs8", ""),
        ]);
        let found = read(&little).memory_disks();
        // The settings say so, and not the file with the line.
        assert!(found
            .iter()
            .all(|(_, by)| by == "/boot/firmware/config.txt"));
        let found: Vec<String> = found.into_iter().map(|(file, _)| file).collect();
        assert_eq!(found.join(" "), disks, "{settings}");
    }
}

#[test]
fn syslinux_and_its_relatives() {
    let text = "UI menu.c32\nTIMEOUT 50\nAPPEND root=/dev/a\n\n\
        LABEL one\n  MENU LABEL ^One\n  LINUX ../vmlinuz\n  INITRD ../initrd\n\
        LABEL two\n  KERNEL /vmlinuz-2\n  APPEND root=/dev/b single\n  FDT /x.dtb\n\
        LABEL off\n  COM32 poweroff.c32\n";
    for path in [
        "/boot/extlinux/extlinux.conf",
        "/boot/syslinux/syslinux.cfg",
        "/extlinux/extlinux.conf",
    ] {
        let first = [
            "* One|../vmlinuz|root=/dev/a",
            "two|/vmlinuz-2|root=/dev/b single",
        ];
        assert_eq!(all(&with(&[(path, text)])), first, "{path}");
    }
    let path = "/boot/extlinux/extlinux.conf";
    let second = [
        "* two|/vmlinuz-2|root=/dev/b single",
        "One|../vmlinuz|root=/dev/a",
    ];
    for more in [
        "DEFAULT two",
        "DEFAULT one\nDEFAULT TWO",
        "ONTIMEOUT two\nDEFAULT one",
    ] {
        assert_eq!(
            all(&with(&[(path, &format!("{more}\n{text}"))])),
            second,
            "{more}"
        );
    }
    let marked = text.replace("KERNEL /vmlinuz-2", "MENU DEFAULT\n  KERNEL /vmlinuz-2");
    assert_eq!(
        all(&with(&[(path, &format!("DEFAULT one\n{marked}"))])),
        second
    );
    // One without a menu, one in another file.
    let little = with(&[(path, "DEFAULT /vmlinuz root=/dev/a ro\n")]);
    assert_eq!(all(&little), ["* |/vmlinuz|root=/dev/a ro"]);
    let little = with(&[
        (path, "INCLUDE more.cfg\n"),
        ("/boot/extlinux/more.cfg", text),
    ]);
    assert_eq!(all(&little).len(), 2);
    let little = with(&[(path, "INCLUDE extlinux.conf\n")]);
    assert!(all(&little).is_empty());
}

#[test]
fn limine_has_two_forms_of_its_menu() {
    let new = "timeout: 5\nWANTED\n/One\n    protocol: linux\n    path: boot():/vmlinuz\n    cmdline: root=/dev/a x=1:2\n\
        /Two\n    protocol: linux\n    path: boot():/vmlinuz-2\n    cmdline: root=/dev/b\n/Other\n    protocol: efi\n    path: boot():/x.efi\n";
    let old = "TIMEOUT=5\nWANTED\n:One\nPROTOCOL=linux\nKERNEL_PATH=boot():/vmlinuz\nCMDLINE=root=/dev/a x=1:2\n\
        :Two\nPROTOCOL=linux\nKERNEL_PATH=boot():/vmlinuz-2\nCMDLINE=root=/dev/b\n";
    let one = "One|boot():/vmlinuz|root=/dev/a x=1:2";
    let two = "Two|boot():/vmlinuz-2|root=/dev/b";
    let first = [format!("* {one}"), two.to_string()];
    let second = [format!("* {two}"), one.to_string()];
    for (path, text, sign) in [
        ("/boot/limine.conf", new, ": "),
        ("/boot/limine.cfg", old, "="),
    ] {
        assert_eq!(
            all(&with(&[(path, &text.replace("WANTED", ""))])),
            first,
            "{path}"
        );
        let wanted = text.replace("WANTED", &format!("default_entry{sign}2"));
        assert_eq!(all(&with(&[(path, &wanted)])), second, "{path}");
    }
    let below = new
        .replace("/Two", "/+More\n//Two")
        .replace("WANTED", "default_entry: 3");
    assert!(all(&with(&[("/boot/limine.conf", &below)]))[0].starts_with('?'));
}

#[test]
fn small_boards_have_it_in_a_file_of_its_own() {
    let one = "console=tty1 root=PARTUUID=1-2 rootwait\n";
    let little = with(&[
        ("/boot/firmware/cmdline.txt", one),
        ("/boot/firmware/config.txt", "arm_64bit=1\n"),
    ]);
    assert_eq!(
        all(&little),
        ["* ||console=tty1 root=PARTUUID=1-2 rootwait"]
    );
    // Another name, for all boards or for one.
    let files = |settings: &'static str| {
        with(&[
            ("/boot/firmware/cmdline.txt", one),
            ("/boot/firmware/other.txt", "single\n"),
            ("/boot/firmware/config.txt", settings),
        ])
    };
    assert_eq!(
        all(&files("[pi4]\nx=1\n[all]\ncmdline=other.txt\n")),
        ["* ||single"]
    );
    let both = all(&files("[pi4]\ncmdline=other.txt\n"));
    assert_eq!(
        both.iter().filter(|line| line.starts_with('?')).count(),
        2,
        "{both:?}"
    );
    let little = with(&[
        ("/boot/firmware/current/cmdline.txt", one),
        ("/boot/firmware/config.txt", "os_prefix=current/\n"),
    ]);
    assert_eq!(all(&little).len(), 1);
    // The settings of a file it includes stand in its place.
    let little = files("arm_64bit=1\ninclude more.txt\n");
    little.file(
        "/boot/firmware/more.txt",
        0o644,
        "include still-more.txt\ninclude more.txt\ninclude gone.txt\n",
    );
    assert_eq!(all(&little), [format!("* ||{}", one.trim())]);
    little.file(
        "/boot/firmware/still-more.txt",
        0o644,
        "cmdline=other.txt\n",
    );
    assert_eq!(all(&little), ["* ||single"]);
}

#[test]
fn uboot_goes_through_a_script() {
    let script = "setenv rootdev /dev/none\n\
        if test -e mmc 0 ${prefix}armbianEnv.txt; then\n  load mmc 0 1 ${prefix}armbianEnv.txt\n  env import -t 1 ${filesize}\nfi\n\
        setenv bootargs \"root=${rootdev} rootwait ${extraargs}\"\nbooti 1 2 3\n";
    let little = with(&[(
        "/boot/armbianEnv.txt",
        "rootdev=UUID=1\nextraargs=mitigations=off\n",
    )]);
    // Without a script: what the board makes of it nobody can see.
    assert_eq!(all(&little), ["? ||mitigations=off"]);
    little.file("/boot/boot.cmd", 0o644, script);
    assert!(all(&little)[0].starts_with("? ||root=UUID=1 rootwait mitigations=off"));
    little.file("/boot/boot.scr", 0o644, make::wrapped(script));
    assert_eq!(all(&little), ["* ||root=UUID=1 rootwait mitigations=off"]);
    little.file("/boot/boot.scr", 0o644, "something else");
    assert!(read(&little).unseen[0].contains("/boot/boot.scr"));
}

/// `run` does what stands in a variable. One of the board's own may say anything.
#[test]
fn uboot_does_what_stands_in_its_variables() {
    let of = |script: &str| {
        let script = format!("{script}\nbooti 1 2 3\n");
        all(with(&[]).file("/boot/boot.scr", 0o644, make::wrapped(&script)))
    };
    let tell = "setenv tell 'setenv bootargs root=${rootdev} quiet'";
    let whole = format!("setenv rootdev /dev/a\n{tell}\nrun tell");
    assert_eq!(of(&whole), ["* ||root=/dev/a quiet"]);
    let both = format!("setenv find 'setenv rootdev /dev/b'; {tell}; run find tell");
    assert_eq!(of(&both), ["* ||root=/dev/b quiet"]);
    // Whether it runs is not known.
    let perhaps = format!("setenv bootargs single; {tell}; if button x; then run tell; fi");
    assert!(of(&perhaps)[0].starts_with("? "), "{:?}", of(&perhaps));
    // Nor what the board has in it.
    assert_eq!(of("setenv bootargs quiet; run boardcmd"), ["? ||quiet"]);
    assert_eq!(of("run boardcmd; setenv bootargs quiet"), ["* ||quiet"]);
}

#[test]
fn the_older_ones() {
    let text = "default WANTED\ntimeout 5\ntitle One\nroot (hd0,0)\nkernel /vmlinuz root=/dev/a ro\ntitle Two\nkernel /vmlinuz-2 single\n";
    let of = |wanted: &str| {
        all(&with(&[(
            "/boot/grub/menu.lst",
            &text.replace("WANTED", wanted),
        )]))
    };
    assert_eq!(of("0")[0], "* One|/vmlinuz|root=/dev/a ro");
    assert_eq!(of("1")[0], "* Two|/vmlinuz-2|single");
    assert!(of("saved").iter().all(|line| line.starts_with('?')));
    let little = with(&[(
        "/boot/refind_linux.conf",
        "# x\n\"Usual\"  \"root=/dev/a quiet\"\n\"Alone\" \"single\"\n",
    )]);
    assert_eq!(
        all(&little),
        ["* Usual||root=/dev/a quiet", "Alone||single"]
    );
}

#[test]
fn a_boot_loader_that_is_not_read_is_named() {
    for path in [
        "/boot/efi/startup.nsh",
        "/boot/efi/EFI/refind/refind.conf",
        "/etc/lilo.conf",
    ] {
        let found = read(&with(&[(path, "x\n")]));
        assert!(found.unseen[0].contains(path), "{:?}", found.unseen);
    }
}

#[test]
fn two_boot_loaders_that_say_different_things() {
    let grub = ("/boot/grub/grub.cfg", "linux /vmlinuz root=/dev/a quiet\n");
    let same = with(&[
        grub,
        (
            "/boot/extlinux/extlinux.conf",
            "DEFAULT /vmlinuz root=/dev/a quiet\n",
        ),
    ]);
    assert!(
        all(&same).iter().all(|line| line.starts_with('*')),
        "{:?}",
        all(&same)
    );
    let other = with(&[
        grub,
        (
            "/boot/extlinux/extlinux.conf",
            "DEFAULT /vmlinuz root=/dev/a single\n",
        ),
    ]);
    assert!(
        all(&other).iter().all(|line| line.starts_with('?')),
        "{:?}",
        all(&other)
    );
    let words = read(&other).words();
    let sure = |text: &str| {
        words
            .iter()
            .find(|word| word.text == text)
            .map(|word| word.sure)
    };
    assert_eq!(sure("root=/dev/a"), Some(true));
    assert_eq!(sure("single"), Some(false));
    assert_eq!(sure("quiet"), Some(false));
}

#[test]
fn nothing_on_the_disk_says_it() {
    let little = with(&[("/etc/os-release", "ID=any\n")]);
    let found = read(&little);
    assert!(found.told().is_empty() && found.words().is_empty() && found.unseen.is_empty());
    assert!(found.nothing_is_known().is_some());
    // What the next kernel will be told is better than nothing.
    let little = with(&[("/etc/kernel/cmdline", "root=/dev/a quiet\n")]);
    assert_eq!(all(&little), ["? ||root=/dev/a quiet"]);
}

#[test]
fn a_line_is_built_into_the_kernel() {
    let config = |text: &str| {
        format!(
            "# Linux/x 6.1.0 Kernel Configuration\nCONFIG_CMDLINE=\"in=\\\"a b\\\" quiet\"\n{text}"
        )
    };
    let grub = ("/boot/grub/grub.cfg", "linux /vmlinuz-6.1.0 root=/dev/a\n");
    let of = |text: &str| all(&with(&[grub, ("/boot/config-6.1.0", &config(text))]));
    for (text, wanted) in [
        (
            "CONFIG_X86=y\nCONFIG_CMDLINE_BOOL=y\n# CONFIG_CMDLINE_OVERRIDE is not set\n",
            "in=a b quiet root=/dev/a",
        ),
        (
            "CONFIG_X86=y\nCONFIG_CMDLINE_BOOL=y\nCONFIG_CMDLINE_OVERRIDE=y\n",
            "in=a b quiet",
        ),
        (
            "CONFIG_X86=y\n# CONFIG_CMDLINE_BOOL is not set\n",
            "root=/dev/a",
        ),
        (
            "CONFIG_ARM64=y\nCONFIG_CMDLINE_FROM_BOOTLOADER=y\n",
            "root=/dev/a",
        ),
        ("CONFIG_ARM64=y\nCONFIG_CMDLINE_FORCE=y\n", "in=a b quiet"),
        (
            "CONFIG_RISCV=y\nCONFIG_CMDLINE_EXTEND=y\n",
            "root=/dev/a in=a b quiet",
        ),
    ] {
        assert_eq!(of(text), [format!("* |/vmlinuz-6.1.0|{wanted}")], "{text}");
    }
    // It belongs to a kernel that is not the one that is started.
    let forced = config("CONFIG_ARM64=y\nCONFIG_CMDLINE_FORCE=y\n");
    let little = with(&[
        grub,
        ("/boot/config-5.0.0", &forced),
        ("/boot/config-6.1.0", "CONFIG_X=y\n"),
    ]);
    assert_eq!(all(&little), ["* |/vmlinuz-6.1.0|root=/dev/a"]);
    // Which kernel a line is for need not be known where that changes nothing.
    let line = ("/boot/cmdline.txt", "root=/dev/a quiet\n");
    let plain = config("CONFIG_ARM64=y\nCONFIG_CMDLINE_FROM_BOOTLOADER=y\n");
    let both = |other: &str, line: (&str, &str)| {
        let little = with(&[
            line,
            ("/boot/config-6.1.0-a", &plain),
            ("/boot/config-6.1.0-b", other),
        ]);
        (all(&little), read(&little).unseen)
    };
    let sure = vec!["* ||root=/dev/a quiet".to_string()];
    assert_eq!(both(&plain, line), (sure, Vec::new()));
    let (found, unseen) = both(&forced, line);
    assert_eq!(found, ["? ||root=/dev/a quiet"]);
    assert!(unseen[0].contains("`/boot/config-6.1.0-b`"), "{unseen:?}");
    let (_, unseen) = both(&plain, ("/boot/cmdline.txt", "\n"));
    assert_eq!(unseen.len(), 1, "{unseen:?}");
    // No boot loader says anything: the kernel's own is all there is.
    let little = with(&[("/usr/lib/modules/6.1.0/config", &forced)]);
    assert_eq!(all(&little), ["* ||in=a b quiet"]);
}

#[test]
fn a_device_tree_says_it() {
    let little = Little::new();
    little.file(
        "/boot/board.dtb",
        0o644,
        make::device_tree("console=ttyS0 root=/dev/a"),
    );
    assert_eq!(all(&little), ["? ||console=ttyS0 root=/dev/a"]);
    let label = "LABEL a\nLINUX /vmlinuz\nFDT /board.dtb\n";
    little.file("/boot/extlinux/extlinux.conf", 0o644, label);
    assert_eq!(all(&little), ["* a|/vmlinuz|console=ttyS0 root=/dev/a"]);
}

#[test]
fn settings_of_the_running_kernel_stand_on_the_line() {
    let text =
        "linux /vmlinuz sysctl.kernel.panic=10 sysctl.net/ipv4/ip_forward=1 init=/a init=/b\n";
    let found = read(&with(&[("/boot/grub/grub.cfg", text)]));
    let settings: Vec<(String, String, bool)> = found
        .sysctl()
        .into_iter()
        .map(|one| (one.name, one.value, one.sure))
        .collect();
    assert_eq!(
        settings[0],
        ("kernel.panic".to_string(), "10".to_string(), true)
    );
    assert_eq!(settings[1].0, "net.ipv4.ip_forward");
    assert_eq!(found.last("init").unwrap().text, "/b");
}

#[test]
fn whatever_the_disk_says_it_comes_to_an_end() {
    let mut state = 5u32;
    let mut next = |most: usize| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (state >> 16) as usize % most
    };
    let paths = [
        "/boot/grub/grub.cfg",
        "/boot/grub/grubenv",
        "/boot/grub/menu.lst",
        "/boot/loader/entries/a.conf",
        "/boot/loader/loader.conf",
        "/boot/extlinux/extlinux.conf",
        "/boot/limine.conf",
        "/boot/cmdline.txt",
        "/boot/config.txt",
        "/boot/boot.scr",
        "/boot/uEnv.txt",
        "/boot/x.dtb",
        "/efi/EFI/Linux/x.efi",
        "/boot/refind_linux.conf",
        "/boot/config-1",
    ];
    let program = make::program(&[(".cmdline", "a"), (".osrel", "ID=x")]);
    let (tree, script) = (make::device_tree("a"), make::wrapped("booti 1"));
    for _ in 0..60 {
        let little = Little::new();
        for path in paths {
            let base: &[u8] = match path.rsplit('.').next() {
                Some("efi") => &program,
                Some("dtb") => &tree,
                Some("scr") => &script,
                _ => b"default 1\nlabel /a\nAPPEND: x=y\n\"a\" \"b\"\nCONFIG_CMDLINE=\"",
            };
            let mut bytes = base.to_vec();
            for _ in 0..next(6) {
                let at = next(bytes.len());
                bytes[at] = next(256) as u8;
            }
            little.file(path, 0o644, bytes);
        }
        read(&little);
    }
}

#[test]
fn whoever_looks_for_the_root_finds_it_taken_apart() {
    let text = "set default=0\nmenuentry 'Any' { linux /vmlinuz root=/dev/a ro rootflags=subvol=root root=UUID=1 }\n";
    let line = read(&with(&[("/boot/grub2/grub.cfg", text)]))
        .told()
        .remove(0);
    assert_eq!(line.loader, "grub");
    assert_eq!(line.root.as_deref(), Some("UUID=1"));
    assert_eq!(line.root_flags.as_deref(), Some("subvol=root"));
    let line = read(&with(&[("/boot/cmdline.txt", "quiet\n")]))
        .told()
        .remove(0);
    assert_eq!(
        (line.loader.as_str(), line.root, line.root_flags),
        ("firmware", None, None)
    );
}

#[test]
fn the_firmwares_partition_makes_no_difference_between_large_and_small_letters() {
    for path in [
        "/efi/openwrt/grub.cfg",
        "/boot/efi/EFI/OpenWrt/GRUB.CFG",
        "/boot/GRUB/grub.cfg",
    ] {
        assert_eq!(all(&with(&[(path, &menu("0"))])).len(), 2, "{path}");
    }
    let entry = "title A\nlinux /vmlinuz\noptions root=/dev/a\n";
    for path in ["/boot/LOADER/ENTRIES/A.CONF", "/loader/entries/a.conf"] {
        assert_eq!(
            all(&with(&[(path, entry)])),
            ["* A|/vmlinuz|root=/dev/a"],
            "{path}"
        );
    }
}

/// A boot loader may have its files on a partition the system never mounts. An
/// entry there for another system is no doubt about what starts this one.
#[test]
fn what_lies_beside_the_system_counts_like_its_own() {
    let menu = "if keystatus --shift; then set default=1; fi\n\
                menuentry 'One' { linux /vmlinuz root=/dev/a quiet }\n\
                menuentry 'Two' { linux /vmlinuz root=/dev/b single }\n";
    let there = with(&[("/boot/grub/grub.cfg", menu)]);
    let beside = |another: fn(&KernelLine) -> bool| {
        KernelLines::beside(&there.tree, "partition 1: ", another)
    };
    let started = |own: &KernelLines, beside: &KernelLines| {
        let both = KernelLines::together([own, beside].into_iter()).told();
        let started = both.into_iter().filter(|line| line.default);
        started.map(|line| (line.by, line.sure)).collect::<Vec<_>>()
    };
    let none = read(&Little::new());
    assert!(none.nothing_is_known().is_some());
    let by = "partition 1: /boot/grub/grub.cfg".to_string();
    assert_eq!(
        started(&none, &beside(|_| false)),
        [(by.clone(), false), (by.clone(), false)]
    );
    let one = beside(|line| line.root.as_deref() == Some("/dev/b"));
    assert_eq!(started(&none, &one), [(by.clone(), true)]);
    assert_eq!(one.kernels(), ["/vmlinuz"]);

    // The system's own boot loader says something else, or the same.
    for (text, sure) in [("root=/dev/a", false), ("root=/dev/a quiet", true)] {
        let own = read(&with(&[("/boot/cmdline.txt", text)]));
        let own_file = "/boot/cmdline.txt".to_string();
        assert_eq!(
            started(&own, &one),
            [(own_file, sure), (by.clone(), sure)],
            "{text}"
        );
    }
}

/// A root whose content is sure by its hash is found by that hash.
#[test]
fn a_root_is_known_by_its_hash() {
    let hash = "00112233445566778899aabbccddeeff0123456789abcdef0123456789abcdef";
    let by_hash = "PARTUUID=00112233-4455-6677-8899-aabbccddeeff";
    for (words, root) in [
        (format!("roothash={hash}"), Some(by_hash)),
        (
            format!("root=/dev/mapper/root roothash={hash}"),
            Some(by_hash),
        ),
        (
            format!("roothash={hash} systemd.verity_root_data=/dev/a"),
            Some("/dev/a"),
        ),
        (format!("root=/dev/b roothash={hash}"), Some("/dev/b")),
        (
            "root=/dev/mapper/root".to_string(),
            Some("/dev/mapper/root"),
        ),
        ("roothash=short".to_string(), None),
        ("quiet".to_string(), None),
    ] {
        let little = with(&[("/boot/grub/grub.cfg", &format!("linux /k {words}\n"))]);
        let told = read(&little).told();
        assert_eq!(told[0].root.as_deref(), root, "{words}");
    }
}
