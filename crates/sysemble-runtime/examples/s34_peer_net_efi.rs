//! S34: are a peer target's guests intact, with and without a network card?
//!
//! In the first real-machine run of P1b, guests died with pages of kernel
//! code and libraries read back as zeros. S34b-S34e traced it: whole pages
//! zeroed in the guest's memory, with and without a card, when three guests
//! ran at once on a host short of memory (one alone was not hit). The
//! helper attached a peer target's disk with the framework's default
//! caching mode; an environment's disks have always been attached cached.
//! S34f checks the helper with the peer disk attached cached.
//!
//! Each round boots the same image once per variant, all at once, so
//! whatever else the host is doing falls on all alike. A variant's kind is
//! its name up to a dot (`none.a` and `none.b` are two of a kind):
//!
//! * `idle` — a card, the forwarder as the product has it, no traffic;
//! * `busy` — as `idle`, and once the guest has its address 32 MiB go each
//!   way, twice;
//! * `mute` — a card, nothing ever sent to the guest;
//! * `none` — no card.
//!
//! With a card the guest is told to take its address by DHCP. After the
//! shell is up, the guest hashes its programs and libraries, and a watcher
//! started then checks them every fifteen seconds as they are in memory
//! (S34d found pages of the same files changed in memory, the disk still
//! right, with and without a card). At the end the watcher says, for
//! every page that changed, its physical frame and the bytes in memory and
//! on the disk; it is already running, so a library broken in memory does
//! not stop it, and the end is typed into the running shell and uses its
//! built-in commands only until the watcher's lines are out. Then the
//! kernel log (its head too: the memory map and interrupt controller) and
//! the journal are read; everything between two markers is searched for
//! damage. With `--input`, keys and pointer moves go to every guest
//! every two seconds; with `--memcheck`, every guest fills 256 MiB with a
//! pattern and checks it every ten seconds. Every frame each way is written
//! to `trace.txt` with its time. The run keeps the host from idle sleep,
//! and says for each boot how long the host slept during it.
//!
//! ```text
//! cargo run --release -p sysemble-runtime --example s34_peer_net_efi -- \
//!     --helper engine/vm/macos/.build/release/sysemble-vm \
//!     --image <raw disk with a root shell on hvc0> --out <dir> \
//!     [--variants idle,busy,none] [--rounds 8] [--seconds 150] [--memory-mb 2048] \
//!     [--input] [--memcheck]
//! ```
//!
//! Writes `<out>/<variant>-<round>/{serial.log,trace.txt,helper.log,result.json}`,
//! `<out>/summary.txt` (a line a boot) and `<out>/host.txt` (the host's
//! memory at the end of each round). Each boot runs on its own clone
//! (`cp -c`), which is removed afterwards; the image itself is never
//! written.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;
use sha2::{Digest, Sha256};
use sysemble_runtime::supervisor::Helper;
use sysemble_runtime::target::peer::net::Forwarder;
use sysemble_runtime::target::peer::{PeerProcess, PeerSpec};

/// What damage looks like in a kernel log, a journal or a shell.
const MARKS: &[&str] = &[
    "Internal error",
    "Oops",
    "Unable to handle",
    "BUG:",
    "WARNING:",
    "Call trace",
    "Caught <",
    "segfault",
    "symbol lookup error",
    "Kernel panic",
    "general protection",
    "Freezing execution",
    "Illegal instruction",
    "error while loading",
    "Segmentation fault",
    "Bus error",
    "core dumped",
];

const PORT: u16 = 2222;
const CHUNK: usize = 32 << 20;

/// The guest's side of the traffic: take 32 MiB, answer their digest, send
/// 32 MiB of a known pattern.
const LISTENER: &str = "import socket,hashlib
s=socket.socket()
s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
s.bind(('0.0.0.0',2222))
s.listen(4)
b=bytes(range(256))*256
while True:
 c,_=s.accept()
 h=hashlib.sha256()
 n=0
 while n<33554432:
  d=c.recv(65536)
  if not d:break
  h.update(d)
  n+=len(d)
 c.sendall(h.hexdigest().encode()+b'\\n')
 for i in range(512):c.sendall(b)
 c.close()
";

/// The guest's memory check: 256 MiB of a pattern, checked every ten
/// seconds, what it finds written to /tmp/s34mem.log.
const MEMCHECK: &str = "import time
n=1<<28
b=bytearray(n)
p=bytes(range(256))*4096
for i in range(0,n,len(p)):b[i:i+len(p)]=p
f=open('/tmp/s34mem.log','w')
print('S34-MEM-READY',flush=True,file=f)
t=time.time()
while True:
 time.sleep(10)
 bad=0
 for i in range(0,n,len(p)):
  if b[i:i+len(p)]!=p:
   bad+=1
   if bad<5:print('S34-MEM-BAD',i,flush=True,file=f)
 print('S34-MEM-PASS',int(time.time()-t),bad,flush=True,file=f)
";

/// What the guest hashes at the start and checks at the end.
const HASHED: &str = "/usr/bin /usr/sbin /usr/lib/aarch64-linux-gnu /usr/lib/systemd";

/// The watcher, started once the hashes are made (see the module's text).
const FINDER: &str = include_str!("s34find.py");

/// The end of a boot, sourced by the running shell: the watcher's lines
/// with built-in commands only, then the logs, between markers (written
/// split, so that the script's own text, echoed when it is typed, is never
/// taken for them).
const ENDING: &str = "echo S34-BE\"\"GIN
: > /root/s34-go
exec 9<>/root/s34-fifo
n=0; while [ ! -e /root/s34-done ] && [ $n -lt 200 ]; do read -t 1 -u 9 _; n=$((n+1)); done
while IFS= read -r l; do echo \"$l\"; done < /root/s34-out
while IFS= read -r l; do echo \"$l\"; done < /tmp/s34mem.log
dmesg | head -n 200
dmesg | tail -n 120
journalctl -b --no-pager -p warning | tail -n 60
echo S34-E\"\"ND
";

fn value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|at| args.get(at + 1).cloned())
}

/// The serial log as text: carriage returns and terminal control
/// sequences (the shell's bracketed-paste switches among them) taken out.
fn serial_text(path: &Path) -> String {
    let raw = String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).replace('\r', "");
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                for c in chars.by_ref() {
                    if c == '\u{7}' {
                        break;
                    }
                }
            }
            _ => {
                chars.next();
            }
        }
    }
    out
}

fn wait_for(path: &Path, needle: &str, timeout: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < timeout {
        if serial_text(path).contains(needle) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

fn type_serial(helper: &mut Helper, text: &str) {
    let _ = helper.ask(
        &json!({"cmd": "serial", "data": sysemble_api::base64_encode(text.as_bytes())}),
        Duration::from_secs(120),
    );
}

/// Type a file into the guest and wait for the line after it.
fn type_file(helper: &mut Helper, serial: &Path, path: &str, body: &str, then: &str) -> bool {
    let mut script = format!("cat > {path} <<'S34EOF'\n");
    script.push_str(body);
    script.push_str("S34EOF\necho S34-TY\"\"PED\n");
    let before = serial_text(serial).matches("\nS34-TYPED").count();
    type_serial(helper, &script);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(120) {
        if serial_text(serial).matches("\nS34-TYPED").count() > before {
            if !then.is_empty() {
                type_serial(helper, then);
            }
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

/// One exchange through the forwarder's socket file: 32 MiB out and their
/// digest back, 32 MiB of the pattern in. `Err` says what went wrong.
fn exchange(socket: &Path) -> Result<f64, String> {
    let started = Instant::now();
    let mut stream = UnixStream::connect(socket).map_err(|error| format!("connect: {error}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(60)))
        .map_err(|error| error.to_string())?;
    let pattern: Vec<u8> = (0..=255u8).cycle().take(65536).collect();
    let mut digest = Sha256::new();
    let mut writer = stream.try_clone().map_err(|error| error.to_string())?;
    let sender = std::thread::spawn(move || -> Result<String, String> {
        let mut digest = Sha256::new();
        let mut sent = 0;
        while sent < CHUNK {
            let block: Vec<u8> = (0..65536).map(|i| ((sent + i) * 7 % 251) as u8).collect();
            writer
                .write_all(&block)
                .map_err(|error| format!("send: {error}"))?;
            digest.update(&block);
            sent += block.len();
        }
        Ok(format!("{:x}", digest.finalize()))
    });
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while byte[0] != b'\n' {
        stream
            .read_exact(&mut byte)
            .map_err(|error| format!("the digest: {error}"))?;
        line.push(byte[0]);
    }
    let sent = sender
        .join()
        .map_err(|_| "the sender failed".to_string())??;
    let answered = String::from_utf8_lossy(&line).trim().to_string();
    if answered != sent {
        return Err(format!("the guest got other bytes: {answered} != {sent}"));
    }
    let mut got = 0;
    let mut buffer = vec![0u8; 65536];
    while got < CHUNK {
        let n = stream
            .read(&mut buffer)
            .map_err(|error| format!("receive at {got}: {error}"))?;
        if n == 0 {
            return Err(format!("the guest ended at {got}"));
        }
        for (i, byte) in buffer[..n].iter().enumerate() {
            if *byte != pattern[(got + i) % 65536] {
                return Err(format!("byte {} differs", got + i));
            }
        }
        digest.update(&buffer[..n]);
        got += n;
    }
    Ok(started.elapsed().as_secs_f64())
}

struct Boot {
    variant: String,
    kind: String,
    dir: PathBuf,
    disk: PathBuf,
    socket: PathBuf,
    forwarder: Option<Forwarder>,
    helper: Option<Helper>,
    started: Instant,
    started_wall: SystemTime,
    notes: Vec<String>,
    hashed: Option<usize>,
}

fn kind_of(variant: &str) -> String {
    variant.split('.').next().unwrap_or(variant).to_string()
}

fn start(
    program: &Path,
    image: &Path,
    out: &Path,
    variant: &str,
    round: u32,
    memory_mb: u64,
) -> Boot {
    let kind = kind_of(variant);
    assert!(
        ["idle", "busy", "mute", "none"].contains(&kind.as_str()),
        "no such kind: {kind}"
    );
    let dir = out.join(format!("{variant}-{round}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let disk = dir.join("disk.img");
    let cloned = std::process::Command::new("cp")
        .arg("-c")
        .arg(image)
        .arg(&disk)
        .status()
        .is_ok_and(|status| status.success());
    if !cloned {
        fs::copy(image, &disk).unwrap();
    }
    let socket = PathBuf::from(format!(
        "/tmp/s34-{}-{variant}-{round}.sock",
        std::process::id()
    ));
    let (forwarder, card) = if kind == "none" {
        (None, None)
    } else {
        let trace = fs::File::create(dir.join("trace.txt")).unwrap();
        let (forwarder, card) =
            Forwarder::start_diagnosing(&socket, PORT, Some(Box::new(trace)), kind == "mute")
                .unwrap();
        (Some(forwarder), Some(card))
    };
    let spec = PeerSpec {
        dir: dir.clone(),
        name: format!("s34.{}{round}", variant.replace('.', "")),
        disk: disk.clone(),
        cpus: 2,
        memory_mb,
        display: (1280, 800),
        log: dir.join("helper.log"),
        network: card.is_some(),
        window: None,
        devices: Default::default(),
        restore: None,
        disc: None,
        extras: Vec::new(),
    };
    let mut boot = Boot {
        variant: variant.to_string(),
        kind,
        dir,
        disk,
        socket,
        forwarder,
        helper: None,
        started: Instant::now(),
        started_wall: SystemTime::now(),
        notes: Vec::new(),
        hashed: None,
    };
    match Helper::launch_target(program, &spec, card, None) {
        Ok(mut helper) => match helper.wait_started(Duration::from_secs(60)) {
            Ok(_) => boot.helper = Some(helper),
            Err(error) => {
                boot.notes.push(format!("did not start: {error}"));
                PeerProcess::stop(&mut helper);
            }
        },
        Err(error) => boot.notes.push(format!("not launched: {error}")),
    }
    boot
}

/// Set the guest up: a shell, the hashes, the ending script, the memory
/// check when asked, and for a card its DHCP and (busy) the listener.
fn prepare(boot: &mut Boot, memcheck: bool) {
    let serial = boot.dir.join("serial.log");
    let Some(helper) = boot.helper.as_mut() else {
        return;
    };
    if !wait_for(&serial, "root@", Duration::from_secs(90)) {
        boot.notes.push("no shell on the serial port".to_string());
        return;
    }
    if !type_file(helper, &serial, "/root/s34-end.sh", ENDING, "") {
        boot.notes
            .push("the ending script was not typed".to_string());
    }
    if !type_file(
        helper,
        &serial,
        "/root/s34find.py",
        FINDER,
        "rm -f /root/s34-go /root/s34-done /root/s34-out; mkfifo /root/s34-fifo; : > /tmp/s34mem.log\n",
    ) {
        boot.notes.push("the watcher was not typed".to_string());
    }
    type_serial(
        helper,
        &format!(
            "find {HASHED} -xdev -type f -size -64M -print0 2>/dev/null | sort -z | xargs -0 sha256sum > /root/s34-h0 2>/dev/null; echo \"S34-HA\"\"SHED $(wc -l < /root/s34-h0)\"\n"
        ),
    );
    if wait_for(&serial, "\nS34-HASHED ", Duration::from_secs(300)) {
        boot.hashed = serial_text(&serial)
            .lines()
            .find_map(|line| line.strip_prefix("S34-HASHED "))
            .and_then(|count| count.trim().parse().ok());
        type_serial(
            helper,
            "nohup python3 /root/s34find.py >/root/s34find.err 2>&1 &\n",
        );
    } else {
        boot.notes.push("the hashes were not made".to_string());
    }
    if memcheck
        && !type_file(
            helper,
            &serial,
            "/tmp/s34mem.py",
            MEMCHECK,
            "nohup python3 /tmp/s34mem.py >/dev/null 2>&1 &\n",
        )
    {
        boot.notes
            .push("the memory check did not start".to_string());
    }
    if boot.kind != "none" {
        type_serial(
            helper,
            "printf '[Match]\\nMACAddress=02:33:00:00:00:02\\n[Network]\\nDHCP=ipv4\\n' > /run/systemd/network/05-s34.network; systemctl restart systemd-networkd; echo S34-NET\"\"WORK\n",
        );
        if !wait_for(&serial, "\nS34-NETWORK", Duration::from_secs(120)) {
            boot.notes.push("the network was not set up".to_string());
        }
    }
    if boot.kind == "busy"
        && !type_file(
            helper,
            &serial,
            "/tmp/s34.py",
            LISTENER,
            "nohup python3 /tmp/s34.py >/dev/null 2>&1 &\n",
        )
    {
        boot.notes.push("the listener did not start".to_string());
    }
}

fn host_memory() -> String {
    let run = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).to_string())
            .unwrap_or_default()
    };
    format!(
        "{}{}",
        run("vm_stat", &[]),
        run("sysctl", &["vm.swapusage", "kern.memorystatus_level"])
    )
}

fn count_after(report: &str, prefix: &str) -> Option<u64> {
    report
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .and_then(|rest| rest.trim().parse().ok())
}

fn finish(mut boot: Boot, seconds: u64) -> serde_json::Value {
    let serial = boot.dir.join("serial.log");
    let remaining = Duration::from_secs(seconds).saturating_sub(boot.started.elapsed());
    std::thread::sleep(remaining);
    let mut asked = false;
    if let Some(helper) = boot.helper.as_mut() {
        type_serial(helper, ". /root/s34-end.sh\n");
        asked = wait_for(&serial, "\nS34-END", Duration::from_secs(240));
    }
    let stats = boot.forwarder.as_ref().map(Forwarder::stats);
    if let Some(mut helper) = boot.helper.take() {
        PeerProcess::stop(&mut helper);
    }
    drop(boot.forwarder.take());
    let _ = fs::remove_file(&boot.socket);
    let _ = fs::remove_file(&boot.disk);
    let text = serial_text(&serial);
    // Only what the guest printed between the markers.
    let report = text
        .rfind("\nS34-BEGIN")
        .map(|start| {
            let rest = &text[start..];
            rest.find("\nS34-END")
                .map_or(rest, |end| &rest[..end])
                .to_string()
        })
        .unwrap_or_default();
    let marks: Vec<&str> = MARKS
        .iter()
        .copied()
        .filter(|mark| report.contains(mark) || text.contains(&format!("systemd[1]: {mark}")))
        .collect();
    let lines: Vec<&str> = report
        .lines()
        .filter(|line| {
            MARKS.iter().any(|mark| line.contains(mark))
                || line.starts_with("S34-MEM-BAD")
                || line.starts_with("S34-PAGE")
                || line.starts_with("S34-TIME")
                || line.starts_with("S34-ERROR")
        })
        .take(40)
        .collect();
    let memory_passes = report
        .lines()
        .filter(|line| line.starts_with("S34-MEM-PASS"))
        .count();
    let memory_bad = report
        .lines()
        .filter(|line| line.starts_with("S34-MEM-PASS"))
        .filter(|line| !line.trim_end().ends_with(" 0"))
        .count()
        + report
            .lines()
            .filter(|line| line.starts_with("S34-MEM-BAD"))
            .count();
    let hash_cached = count_after(&report, "S34-HASH-CACHED ");
    let hash_disk = count_after(&report, "S34-HASH-DISK ");
    let slept = boot
        .started_wall
        .elapsed()
        .unwrap_or_default()
        .saturating_sub(boot.started.elapsed())
        .as_secs();
    let silent = stats.is_some_and(|stats| stats.frames_in == 0);
    let damaged = !marks.is_empty()
        || memory_bad > 0
        || hash_cached.is_some_and(|count| count > 0)
        || hash_disk.is_some_and(|count| count > 0)
        || !asked;
    let result = json!({
        "variant": boot.variant,
        "kind": boot.kind,
        "damaged": damaged,
        "asked": asked,
        "marks": marks,
        "lines": lines,
        "hashed": boot.hashed,
        "hash_cached_bad": hash_cached,
        "hash_disk_bad": hash_disk,
        "memory_passes": memory_passes,
        "memory_bad": memory_bad,
        "card_silent": silent,
        "slept_s": slept,
        "notes": boot.notes,
        "address_given": stats.map(|stats| stats.address_given),
        "frames_in": stats.map(|stats| stats.frames_in),
        "frames_out": stats.map(|stats| stats.frames_out),
        "bytes_to_guest": stats.map(|stats| stats.bytes_to_guest),
        "bytes_to_host": stats.map(|stats| stats.bytes_to_host),
    });
    fs::write(
        boot.dir.join("result.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
    result
}

/// One key and one pointer move for each running guest.
fn poke(boots: &mut [Boot], step: u32) {
    let letters = ["a", "s", "d", "f", "j", "k", "l"];
    let letter = letters[step as usize % letters.len()].to_string();
    let press = sysemble_runtime::target::peer::keymap::press_on_the_wire(&[letter]).unwrap();
    let (x, y) = ((step * 97) % 1280, (step * 53) % 800);
    for boot in boots.iter_mut() {
        if let Some(helper) = boot.helper.as_mut() {
            let _ = helper.ask(
                &json!({"cmd": "keys", "presses": [press.clone()], "hold_ms": 50, "gap_ms": 50}),
                Duration::from_secs(10),
            );
            let _ = helper.ask(
                &json!({"cmd": "pointer", "actions": [{"action": "move", "x": x, "y": y}], "gap_ms": 10}),
                Duration::from_secs(10),
            );
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let program = PathBuf::from(value(&args, "--helper").expect("--helper"));
    let image = PathBuf::from(value(&args, "--image").expect("--image"));
    let out = PathBuf::from(value(&args, "--out").expect("--out"));
    let variants = value(&args, "--variants").unwrap_or_else(|| "idle,busy,none".to_string());
    let rounds: u32 = value(&args, "--rounds").map_or(8, |text| text.parse().unwrap());
    let seconds: u64 = value(&args, "--seconds").map_or(150, |text| text.parse().unwrap());
    let memory_mb: u64 = value(&args, "--memory-mb").map_or(2048, |text| text.parse().unwrap());
    let input = args.iter().any(|arg| arg == "--input");
    let memcheck = args.iter().any(|arg| arg == "--memcheck");
    fs::create_dir_all(&out).unwrap();
    // No idle sleep while this runs (the assertion ends with the process).
    let _awake = std::process::Command::new("caffeinate")
        .args(["-i", "-w", &std::process::id().to_string()])
        .spawn();
    let mut summary = fs::File::create(out.join("summary.txt")).unwrap();
    let mut host = fs::File::create(out.join("host.txt")).unwrap();
    for round in 1..=rounds {
        let mut boots: Vec<Boot> = variants
            .split(',')
            .map(|variant| start(&program, &image, &out, variant, round, memory_mb))
            .collect();
        for boot in &mut boots {
            prepare(boot, memcheck);
        }
        // The busy ones: an address, then two exchanges.
        for boot in &mut boots {
            if boot.kind != "busy" {
                continue;
            }
            let given = (0..120).any(|_| {
                std::thread::sleep(Duration::from_millis(500));
                boot.forwarder
                    .as_ref()
                    .is_some_and(|forwarder| forwarder.stats().address_given)
            });
            if !given {
                boot.notes.push("no address by DHCP in 60 s".to_string());
                continue;
            }
            for _ in 0..2 {
                match exchange(&boot.socket) {
                    Ok(seconds) => boot
                        .notes
                        .push(format!("32 MiB each way in {seconds:.1} s")),
                    Err(error) => boot.notes.push(format!("exchange failed: {error}")),
                }
            }
        }
        if input {
            let until = boots
                .iter()
                .map(|boot| boot.started + Duration::from_secs(seconds))
                .min()
                .unwrap_or_else(Instant::now);
            let mut step = 0;
            while Instant::now() + Duration::from_secs(3) < until {
                poke(&mut boots, step);
                step += 1;
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        let memory = host_memory();
        let _ = writeln!(host, "== round {round}\n{memory}");
        for boot in boots {
            let mut result = finish(boot, seconds);
            result["round"] = json!(round);
            let line = format!("{result}\n");
            print!("{line}");
            let _ = summary.write_all(line.as_bytes());
        }
    }
}
