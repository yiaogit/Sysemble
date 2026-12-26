use super::make::Make;
use super::*;

fn read(make: &Make) -> Elf {
    Elf::read(&make.bytes()[..]).unwrap()
}

fn dynamic() -> Make {
    Make {
        interpreter: Some("/lib/ld-linux.so.2".to_string()),
        needed: vec!["libc.so.6".to_string(), "libm.so.6".to_string()],
        runpath: Some("$ORIGIN/../lib".to_string()),
        rpath: Some("/opt/lib".to_string()),
        wanted: vec![
            ("libc.so.6".to_string(), "GLIBC_2.38".to_string()),
            ("libm.so.6".to_string(), "GLIBC_2.2.5".to_string()),
        ],
        offers: vec!["prog".to_string(), "prog_1.0".to_string()],
        ..Make::program(X86_64)
    }
}

#[test]
fn what_a_file_says_is_read_for_every_kind_of_machine() {
    for (machine, wide, big_endian) in [
        (X86_64, true, false),
        (AARCH64, true, false),
        (X86, false, false),
        (22, true, true),
        (8, false, true),
    ] {
        let make = Make {
            machine,
            wide,
            big_endian,
            ..dynamic()
        };
        let elf = read(&make);
        assert_eq!((elf.machine, elf.wide), (machine, wide));
        assert_eq!(elf.big_endian, big_endian);
        assert_eq!(elf.class, Class::Anywhere);
        assert_eq!(elf.interpreter.as_deref(), Some(&b"/lib/ld-linux.so.2"[..]));
        assert_eq!(elf.needed, [b"libc.so.6", b"libm.so.6"]);
        assert_eq!(elf.runpath.as_deref(), Some(&b"$ORIGIN/../lib"[..]));
        assert_eq!(elf.rpath.as_deref(), Some(&b"/opt/lib"[..]));
        assert_eq!(elf.wanted.len(), 2);
        assert_eq!(elf.wanted[0].library, b"libc.so.6");
        assert_eq!(elf.wanted[0].version, b"GLIBC_2.38");
        assert_eq!(elf.offers, [&b"prog"[..], b"prog_1.0"]);
        assert_eq!(elf.stack, Stack::ForData);
        assert!(elf.relro && elf.bind_now && elf.says_program && !elf.is_library());
    }
}

#[test]
fn protections_that_are_missing_are_seen() {
    let bare = read(&Make {
        class: Class::Fixed,
        stack: Some(7),
        relro: false,
        bind_now: false,
        ..Make::program(X86_64)
    });
    assert_eq!((bare.class, bare.stack), (Class::Fixed, Stack::ForCode));
    assert!(!bare.relro && !bare.bind_now && !bare.dynamic && bare.interpreter.is_none());
    let silent = read(&Make {
        stack: None,
        ..Make::program(X86_64)
    });
    assert_eq!(silent.stack, Stack::Unsaid);
    let library = read(&Make {
        soname: Some("libx.so.1".to_string()),
        ..Make::program(X86_64)
    });
    assert!(library.is_library());
    assert_eq!(library.soname.as_deref(), Some(&b"libx.so.1"[..]));
}

#[test]
fn a_file_cut_short_is_damaged() {
    let whole = dynamic().bytes();
    assert!(Elf::read(&whole[..]).is_ok());
    for end in 4..whole.len() {
        assert!(Elf::read(&whole[..end]).is_err(), "{end}");
    }
}

/// Every byte of a file can be anything.
#[test]
fn garbage_is_read_without_a_panic() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut any = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for wide in [true, false] {
        let whole = Make { wide, ..dynamic() }.bytes();
        for at in 4..whole.len() {
            for value in [0, 1, 0x7f, 0x80, 0xff] {
                let mut bytes = whole.clone();
                bytes[at] = value;
                let _ = Elf::read(&bytes[..]);
            }
        }
        for _ in 0..20_000 {
            let mut bytes = whole.clone();
            for _ in 0..1 + any() % 8 {
                let at = 4 + any() as usize % (bytes.len() - 4);
                bytes[at] = any() as u8;
            }
            let _ = Elf::read(&bytes[..]);
        }
    }
    for length in 4..400 {
        let mut bytes: Vec<u8> = (0..length).map(|_| any() as u8).collect();
        bytes[..4].copy_from_slice(MAGIC);
        let _ = Elf::read(&bytes[..]);
    }
}

/// The programs of the machine the tests run on, when it has any of this kind.
#[cfg(target_os = "linux")]
#[test]
fn a_real_program_is_read_from_the_disk() {
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    let own = std::env::current_exe().unwrap();
    let tree = crate::tree::Tree::at(own.parent().unwrap());
    let name = [b"/", own.file_name().unwrap().as_bytes()].concat();
    let mut file = tree.open(&name).unwrap();
    let mut head = vec![0; 4096];
    file.read_exact(&mut head).unwrap();
    let elf = Elf::read(&OnDisk {
        file: &file,
        length: tree.entry(&name).unwrap().size,
        head: &head,
    })
    .unwrap();
    assert_eq!(elf.class, Class::Anywhere);
    assert_eq!(elf.wide, cfg!(target_pointer_width = "64"));
}
