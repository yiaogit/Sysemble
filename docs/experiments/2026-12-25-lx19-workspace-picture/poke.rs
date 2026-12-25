//! LX19: drive a screen with the app's own client, one command a line; one
//! JSON line back for each. The first line is the token.
//!
//! Built outside the repository's workspaces, with `serde`, `serde_json` and
//! `flate2` in the versions of apps/desktop/src-tauri/Cargo.lock. The two
//! files of the client are taken as they are; `SRC` in the paths stands for
//! apps/desktop/src-tauri/src.
#![allow(dead_code)]

mod host {
    #[path = "SRC/host/display.rs"]
    pub mod display;
    #[path = "SRC/host/rfb.rs"]
    pub mod rfb;
}

use host::display::{Display, Packet, Touch};
use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

struct Copy {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
    serial: Option<u32>,
    pieces: u64,
    pixels: u64,
}

impl Copy {
    /// Take what is new within `wait`; whether there was anything.
    fn poll(&mut self, display: &Display, wait: Duration) -> Result<bool, String> {
        match display.poll(self.serial, wait) {
            Packet::Same { serial } => {
                self.serial = Some(serial);
                Ok(false)
            }
            Packet::Closed { reason } => Err(reason),
            Packet::Piece {
                serial,
                width,
                height,
                rect,
                rgba,
                ..
            } => {
                let (width, height) = (width as usize, height as usize);
                if (self.width, self.height) != (width, height) {
                    self.width = width;
                    self.height = height;
                    self.rgba = vec![0; width * height * 4];
                }
                let row = rect.width as usize * 4;
                for line in 0..rect.height as usize {
                    let at = ((rect.y as usize + line) * width + rect.x as usize) * 4;
                    self.rgba[at..at + row].copy_from_slice(&rgba[line * row..(line + 1) * row]);
                }
                self.serial = Some(serial);
                self.pieces += 1;
                self.pixels += rect.width as u64 * rect.height as u64;
                Ok(true)
            }
        }
    }
}

fn code_of(c: char) -> (String, bool) {
    match c {
        'a'..='z' => (format!("Key{}", c.to_ascii_uppercase()), false),
        'A'..='Z' => (format!("Key{c}"), true),
        '0'..='9' => (format!("Digit{c}"), false),
        ' ' => ("Space".into(), false),
        '\n' => ("Enter".into(), false),
        '-' => ("Minus".into(), false),
        '_' => ("Minus".into(), true),
        '/' => ("Slash".into(), false),
        '.' => ("Period".into(), false),
        '>' => ("Period".into(), true),
        '|' => ("Backslash".into(), true),
        '=' => ("Equal".into(), false),
        ',' => ("Comma".into(), false),
        ';' => ("Semicolon".into(), false),
        '!' => ("Digit1".into(), true),
        other => panic!("no key for {other:?}"),
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("socket");
    let mut lines = std::io::stdin().lock().lines();
    let token = lines.next().unwrap().unwrap();
    let begun = Instant::now();
    let display = Display::connect(std::path::Path::new(&path), &token).expect("connect");
    println!(
        "{}",
        serde_json::json!({"connected_ms": begun.elapsed().as_millis() as u64, "size": display.size()})
    );
    let mut copy = Copy {
        width: 0,
        height: 0,
        rgba: vec![],
        serial: None,
        pieces: 0,
        pixels: 0,
    };
    for line in lines {
        let line = line.unwrap();
        let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
        let args: Vec<&str> = rest.split(' ').collect();
        let number = |at: usize| args[at].parse::<i64>().unwrap();
        let answer = (|| -> Result<serde_json::Value, String> {
            Ok(match word {
                "key" => {
                    display.touch(&[Touch::Key {
                        code: args[0].into(),
                        down: args[1] == "down",
                    }])?;
                    serde_json::json!({})
                }
                "type" => {
                    let begun = Instant::now();
                    // As fast as the page would hand over events typed without a pause, or with one.
                    let (pause, text) = rest.split_once(' ').unwrap();
                    let pause = Duration::from_millis(pause.parse().unwrap());
                    for c in text.replace("\\n", "\n").chars() {
                        let (code, shift) = code_of(c);
                        let mut events = vec![];
                        if shift {
                            events.push(Touch::Key {
                                code: "ShiftLeft".into(),
                                down: true,
                            });
                        }
                        events.push(Touch::Key {
                            code: code.clone(),
                            down: true,
                        });
                        events.push(Touch::Key { code, down: false });
                        if shift {
                            events.push(Touch::Key {
                                code: "ShiftLeft".into(),
                                down: false,
                            });
                        }
                        display.touch(&events)?;
                        if !pause.is_zero() {
                            std::thread::sleep(pause);
                        }
                    }
                    serde_json::json!({"ms": begun.elapsed().as_millis() as u64})
                }
                "pointer" => {
                    display.touch(&[Touch::Pointer {
                        x: number(0) as u32,
                        y: number(1) as u32,
                        buttons: number(2) as u8,
                    }])?;
                    serde_json::json!({})
                }
                "wheel" => {
                    display.touch(&[Touch::Wheel {
                        x: number(0) as u32,
                        y: number(1) as u32,
                        lines: number(2) as i32,
                    }])?;
                    serde_json::json!({})
                }
                "watch" => {
                    while copy.poll(&display, Duration::from_millis(30))? {}
                    let from = (copy.pieces, copy.pixels, copy.serial);
                    let begun = Instant::now();
                    let whole = Duration::from_millis(number(0) as u64);
                    while begun.elapsed() < whole {
                        copy.poll(&display, Duration::from_millis(50))?;
                    }
                    serde_json::json!({"ms": begun.elapsed().as_millis() as u64, "pieces": copy.pieces - from.0,
                    "pixels": copy.pixels - from.1, "updates": copy.serial.unwrap_or(0) - from.2.unwrap_or(0)})
                }
                "dump" => {
                    while copy.poll(&display, Duration::from_millis(100))? {}
                    let mut out = format!("P6 {} {} 255\n", copy.width, copy.height).into_bytes();
                    for pixel in copy.rgba.chunks(4) {
                        out.extend_from_slice(&pixel[..3]);
                    }
                    std::fs::File::create(rest)
                        .unwrap()
                        .write_all(&out)
                        .unwrap();
                    serde_json::json!({"size": [copy.width, copy.height]})
                }
                other => return Err(format!("no command {other}")),
            })
        })();
        match answer {
            Ok(value) => println!("{value}"),
            Err(error) => {
                println!("{}", serde_json::json!({"error": error}));
                if word != "watch" && word != "dump" {
                    continue;
                }
            }
        }
    }
}
