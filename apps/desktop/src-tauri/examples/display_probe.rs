//! Measure the fast path to a target's screen with the window's own client
//! (design 0023 §6): how long a key takes to show, and how many updates a
//! second arrive while the screen keeps changing.
//!
//! ```text
//! display_probe <socket> [--keys N] [--key CODE] [--gap-ms MS] [--watch SECONDS] [--dump FILE]
//! ```
//!
//! `--dump` writes the picture as it is at the end, as a binary PPM file.
//!
//! The token is read from the first line of standard input, so that it is
//! on no command line. One JSON object is printed.
//!
//! A key is timed to the first picture that was not there before it: the
//! screen is watched at rest for the gap before every key (700 ms unless
//! said otherwise — longer than a blink of the cursor), and a picture that
//! was seen then is the cursor blinking, not the key.

use std::io::BufRead;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use sysemble_desktop_lib::host::display::{Display, Packet, Touch};
use sysemble_desktop_lib::host::rfb::Rect;

struct Arguments {
    socket: PathBuf,
    keys: usize,
    key: String,
    gap: Duration,
    watch: Duration,
    dump: Option<PathBuf>,
}

fn arguments() -> Result<Arguments, String> {
    let mut args = std::env::args().skip(1);
    let socket = args.next().ok_or(
        "usage: display_probe <socket> [--keys N] [--key CODE] [--gap-ms MS] [--watch SECONDS] [--dump FILE]",
    )?;
    let mut parsed = Arguments {
        socket: PathBuf::from(socket),
        keys: 0,
        key: "KeyA".to_string(),
        gap: Duration::from_millis(700),
        watch: Duration::ZERO,
        dump: None,
    };
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        let number = || {
            value
                .parse::<u64>()
                .map_err(|_| format!("{flag}: not a number: {value}"))
        };
        match flag.as_str() {
            "--keys" => parsed.keys = number()? as usize,
            "--key" => parsed.key = value,
            "--gap-ms" => parsed.gap = Duration::from_millis(number()?),
            "--watch" => parsed.watch = Duration::from_secs(number()?),
            "--dump" => parsed.dump = Some(PathBuf::from(value)),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(parsed)
}

/// The picture as the pieces make it up.
#[derive(Default)]
struct Copy {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Copy {
    fn take(&mut self, width: u16, height: u16, rect: &Rect, piece: &[u8]) {
        let (width, height) = (width as usize, height as usize);
        if (self.width, self.height) != (width, height) {
            self.width = width;
            self.height = height;
            self.rgba = vec![0; width * height * 4];
        }
        let row = rect.width as usize * 4;
        for line in 0..rect.height as usize {
            let at = ((rect.y as usize + line) * width + rect.x as usize) * 4;
            self.rgba[at..at + row].copy_from_slice(&piece[line * row..(line + 1) * row]);
        }
    }

    /// A number that is the same for the same picture.
    fn mark(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.rgba.hash(&mut hasher);
        hasher.finish()
    }
}

fn millis(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 10_000.0).round() / 10.0
}

/// The value below which `part` of the sorted samples lie.
fn at(sorted: &[f64], part: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let index = ((sorted.len() as f64 - 1.0) * part).round() as usize;
    Some(sorted[index])
}

fn run() -> Result<serde_json::Value, String> {
    let arguments = arguments()?;
    let mut token = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut token)
        .map_err(|error| format!("cannot read the token: {error}"))?;
    let token = token.trim();
    if token.is_empty() {
        return Err("no token on standard input".to_string());
    }

    let started = Instant::now();
    let display = Display::connect(&arguments.socket, token)
        .map_err(|error| format!("cannot connect: {error}"))?;
    let connected = started.elapsed();
    let mut serial = match display.poll(None, Duration::from_secs(1)) {
        Packet::Piece { serial, .. } => serial,
        Packet::Same { serial } => serial,
        Packet::Closed { reason } => return Err(format!("closed at once: {reason}")),
    };
    // The first picture is drawn when the first change after the blank one
    // arrives; give it a moment, then let the screen come to rest.
    let mut first_picture = None;
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_secs(2) {
        match display.poll(Some(serial), Duration::from_millis(200)) {
            Packet::Piece { serial: next, .. } => {
                first_picture.get_or_insert(started.elapsed());
                serial = next;
            }
            Packet::Same { .. } => {
                if first_picture.is_some() {
                    break;
                }
            }
            Packet::Closed { reason } => return Err(format!("closed: {reason}")),
        }
    }
    let (width, height) = display.size();
    let mut report = serde_json::json!({
        "width": width,
        "height": height,
        "connect_ms": millis(connected),
        "first_picture_ms": first_picture.map(millis),
    });

    if arguments.keys > 0 {
        let press = |down| Touch::Key {
            code: arguments.key.clone(),
            down,
        };
        // A copy of the picture, to tell the change a key makes from the
        // blinking of the cursor: the cursor only goes between pictures
        // that were there before the key; what the key does is new.
        let mut copy = Copy::default();
        if let Packet::Piece {
            serial: next,
            width,
            height,
            rect,
            rgba,
            ..
        } = display.poll(None, Duration::ZERO)
        {
            copy.take(width, height, &rect, &rgba);
            serial = next;
        }
        let mut samples = Vec::new();
        let mut unanswered = 0;
        for _ in 0..arguments.keys {
            // Watch the screen at rest for the whole gap, so that every
            // picture the blinking goes through has been seen.
            let mut seen = std::collections::HashSet::new();
            seen.insert(copy.mark());
            let resting = Instant::now();
            while let Some(left) = arguments.gap.checked_sub(resting.elapsed()) {
                match display.poll(Some(serial), left) {
                    Packet::Piece {
                        serial: next,
                        width,
                        height,
                        rect,
                        rgba,
                        ..
                    } => {
                        copy.take(width, height, &rect, &rgba);
                        seen.insert(copy.mark());
                        serial = next;
                    }
                    Packet::Same { .. } => {}
                    Packet::Closed { reason } => return Err(format!("closed: {reason}")),
                }
            }
            let sent = Instant::now();
            display.touch(&[press(true), press(false)])?;
            let mut answered = None;
            while let Some(left) = Duration::from_millis(1000).checked_sub(sent.elapsed()) {
                match display.poll(Some(serial), left) {
                    Packet::Piece {
                        serial: next,
                        width,
                        height,
                        rect,
                        rgba,
                        ..
                    } => {
                        let arrived = sent.elapsed();
                        copy.take(width, height, &rect, &rgba);
                        serial = next;
                        if !seen.contains(&copy.mark()) {
                            answered = Some(arrived);
                            break;
                        }
                    }
                    Packet::Same { .. } => {}
                    Packet::Closed { reason } => return Err(format!("closed: {reason}")),
                }
            }
            match answered {
                Some(arrived) => samples.push(millis(arrived)),
                None => unanswered += 1,
            }
        }
        let mut sorted = samples.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        report["key"] = serde_json::json!({
            "code": arguments.key,
            "sent": arguments.keys,
            "answered": samples.len(),
            "unanswered": unanswered,
            "gap_ms": arguments.gap.as_millis() as u64,
            "median_ms": at(&sorted, 0.5),
            "p95_ms": at(&sorted, 0.95),
            "min_ms": sorted.first(),
            "max_ms": sorted.last(),
            "samples_ms": samples,
        });
    }

    if !arguments.watch.is_zero() {
        while let Packet::Piece { serial: next, .. } =
            display.poll(Some(serial), Duration::from_millis(30))
        {
            serial = next;
        }
        let from = serial;
        let watching = Instant::now();
        let mut pieces = 0u64;
        let mut pixels = 0u64;
        while watching.elapsed() < arguments.watch {
            match display.poll(Some(serial), Duration::from_millis(250)) {
                Packet::Piece {
                    serial: next, rect, ..
                } => {
                    pieces += 1;
                    pixels += rect.width as u64 * rect.height as u64;
                    serial = next;
                }
                Packet::Same { .. } => {}
                Packet::Closed { reason } => return Err(format!("closed: {reason}")),
            }
        }
        let seconds = watching.elapsed().as_secs_f64();
        // The serial goes up once for every update of the server that
        // changed something; a piece may hold several of them.
        let updates = serial.wrapping_sub(from) as f64;
        report["watch"] = serde_json::json!({
            "seconds": (seconds * 100.0).round() / 100.0,
            "server_updates": updates,
            "server_updates_per_second": (updates / seconds * 10.0).round() / 10.0,
            "pieces": pieces,
            "pieces_per_second": (pieces as f64 / seconds * 10.0).round() / 10.0,
            "pixels_per_piece": pixels.checked_div(pieces).unwrap_or(0),
        });
    }
    if let Some(path) = &arguments.dump {
        // Asking as one who has nothing gets the whole picture.
        let Packet::Piece {
            width,
            height,
            rgba,
            ..
        } = display.poll(None, Duration::ZERO)
        else {
            return Err("closed before the picture was written".to_string());
        };
        let mut file = format!("P6\n{width} {height}\n255\n").into_bytes();
        for pixel in 0..rgba.len() / 4 {
            file.extend_from_slice(&rgba[pixel * 4..pixel * 4 + 3]);
        }
        std::fs::write(path, file).map_err(|error| format!("cannot write the picture: {error}"))?;
        report["dump"] = serde_json::json!(path.display().to_string());
    }
    display.close();
    Ok(report)
}

fn main() {
    match run() {
        Ok(report) => println!("{report}"),
        Err(message) => {
            eprintln!("display_probe: {message}");
            std::process::exit(1);
        }
    }
}
