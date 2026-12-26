//! The window's end of the fast path to a target's screen (design 0023
//! §4): one connection that says the token, then speaks the display
//! protocol; a picture the page asks for piece by piece; keys and the
//! pointer sent as they come.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::rfb::{self, Decoder, Rect, Screen};

/// How long the other side has for its part of the greeting.
const GREETING: Duration = Duration::from_secs(10);

/// The longest a question for the picture waits for a change.
pub const WAIT_MAX: Duration = Duration::from_millis(1000);

/// The most wheel steps one event makes.
const WHEEL_MAX: u32 = 20;

/// What the page gets when it asks for the picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Packet {
    /// Nothing changed while the question waited.
    Same { serial: u32 },
    /// A piece of the picture (`full`: all of it; draw it over everything).
    Piece {
        serial: u32,
        full: bool,
        width: u16,
        height: u16,
        rect: Rect,
        rgba: Vec<u8>,
    },
    /// The connection is over, and why.
    Closed { reason: String },
}

impl Packet {
    /// As bytes for the page: a head of 20 bytes, little-endian — kind (0
    /// same, 1 piece, 2 closed), whether it is the whole picture, two
    /// unused, the serial, the screen's width and height, the piece's
    /// left, top, width and height — then the piece's pixels, or the reason
    /// as text.
    pub fn bytes(&self) -> Vec<u8> {
        let mut head = [0u8; 20];
        let mut body: &[u8] = &[];
        match self {
            Packet::Same { serial } => {
                head[4..8].copy_from_slice(&serial.to_le_bytes());
            }
            Packet::Piece {
                serial,
                full,
                width,
                height,
                rect,
                rgba,
            } => {
                head[0] = 1;
                head[1] = u8::from(*full);
                head[4..8].copy_from_slice(&serial.to_le_bytes());
                for (index, value) in [*width, *height, rect.x, rect.y, rect.width, rect.height]
                    .into_iter()
                    .enumerate()
                {
                    head[8 + index * 2..10 + index * 2].copy_from_slice(&value.to_le_bytes());
                }
                body = rgba;
            }
            Packet::Closed { reason } => {
                head[0] = 2;
                body = reason.as_bytes();
            }
        }
        let mut bytes = Vec::with_capacity(20 + body.len());
        bytes.extend_from_slice(&head);
        bytes.extend_from_slice(body);
        bytes
    }
}

/// One thing the person did at the picture.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Touch {
    /// A key going down or up, named as a page names the physical key.
    Key { code: String, down: bool },
    /// The pointer at a pixel, with the buttons that are held (1 left,
    /// 2 middle, 4 right).
    Pointer { x: u32, y: u32, buttons: u8 },
    /// The wheel at a pixel: lines down, or up when negative.
    Wheel { x: u32, y: u32, lines: i32 },
}

struct Picture {
    screen: Screen,
    /// Goes up with every change.
    serial: u32,
    /// Where it changed since the page last got a piece.
    dirty: Rect,
    /// The serial the page was last given.
    delivered: Option<u32>,
    keys_by_position: bool,
    closed: Option<String>,
}

struct Shared {
    picture: Mutex<Picture>,
    changed: Condvar,
    writer: Mutex<Box<dyn Write + Send>>,
    closer: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn picture(&self) -> MutexGuard<'_, Picture> {
        self.picture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let mut writer = self
            .writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        writer.write_all(bytes)?;
        writer.flush()
    }

    fn end(&self, reason: String) {
        let mut picture = self.picture();
        if picture.closed.is_none() {
            picture.closed = Some(reason);
        }
        drop(picture);
        self.changed.notify_all();
        (self.closer)();
    }
}

/// An open display: the picture as it is now, and the way to touch it.
pub struct Display {
    shared: Arc<Shared>,
}

impl Display {
    /// Connect to the socket the runtime named, say the token, and start.
    pub fn connect(socket: &Path, token: &str) -> io::Result<Display> {
        let mut stream = UnixStream::connect(socket)?;
        // Before anything is said: a socket the other side has closed
        // takes no more settings on some systems.
        stream.set_read_timeout(Some(GREETING))?;
        stream.write_all(format!("{token}\n").as_bytes())?;
        stream.flush()?;
        Display::greet(stream)
    }

    /// Start on a connection that is there already (design 0037 §6.3).
    pub fn over(stream: UnixStream) -> io::Result<Display> {
        stream.set_read_timeout(Some(GREETING))?;
        Display::greet(stream)
    }

    fn greet(stream: UnixStream) -> io::Result<Display> {
        let reader = stream.try_clone()?;
        let closer = stream.try_clone()?;
        let greeted = stream.try_clone()?;
        Display::start(
            reader,
            stream,
            move || {
                let _ = closer.shutdown(std::net::Shutdown::Both);
            },
            move || {
                let _ = greeted.set_read_timeout(None);
            },
        )
    }

    /// Greet the server over `reader` and `writer`, then keep reading on a
    /// thread. `closer` ends the connection from any thread; `greeted` is
    /// called once the greeting is over (the wait for it has a limit, the
    /// wait for the next change of the picture has none).
    pub fn start(
        mut reader: impl Read + Send + 'static,
        mut writer: impl Write + Send + 'static,
        closer: impl Fn() + Send + Sync + 'static,
        greeted: impl FnOnce(),
    ) -> io::Result<Display> {
        let hello = match rfb::handshake(&mut reader, &mut writer) {
            Ok(hello) => hello,
            Err(error) => {
                closer();
                return Err(error);
            }
        };
        greeted();
        let screen = match Screen::new(hello.width, hello.height) {
            Ok(screen) => screen,
            Err(error) => {
                closer();
                return Err(error);
            }
        };
        let shared = Arc::new(Shared {
            picture: Mutex::new(Picture {
                screen: screen.clone(),
                serial: 0,
                dirty: Rect::default(),
                delivered: None,
                keys_by_position: false,
                closed: None,
            }),
            changed: Condvar::new(),
            writer: Mutex::new(Box::new(writer)),
            closer: Box::new(closer),
        });
        let worker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("display-reader".to_string())
            .spawn(move || {
                let reason = match read_on(&worker, reader, screen) {
                    Ok(()) => "the display closed".to_string(),
                    Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                        "the display closed".to_string()
                    }
                    Err(error) => error.to_string(),
                };
                worker.end(reason);
            })?;
        Ok(Display { shared })
    }

    /// The size of the screen now.
    pub fn size(&self) -> (u16, u16) {
        let picture = self.shared.picture();
        (picture.screen.width, picture.screen.height)
    }

    /// Why it is over, once it is.
    pub fn closed(&self) -> Option<String> {
        self.shared.picture().closed.clone()
    }

    /// What changed since the page was given serial `known` — waiting up to
    /// `wait` for something to change when nothing has. A page that has
    /// nothing, or not what it was last given, gets the whole picture.
    pub fn poll(&self, known: Option<u32>, wait: Duration) -> Packet {
        let deadline = Instant::now() + wait.min(WAIT_MAX);
        let mut picture = self.shared.picture();
        loop {
            if let Some(reason) = &picture.closed {
                return Packet::Closed {
                    reason: reason.clone(),
                };
            }
            let in_step = known.is_some() && known == picture.delivered;
            if !in_step || picture.serial != known.unwrap_or(0) {
                let rect = if in_step {
                    picture.dirty
                } else {
                    picture.screen.whole()
                };
                let full = rect == picture.screen.whole();
                let packet = Packet::Piece {
                    serial: picture.serial,
                    full,
                    width: picture.screen.width,
                    height: picture.screen.height,
                    rect,
                    rgba: picture.screen.cut(&rect),
                };
                picture.delivered = Some(picture.serial);
                picture.dirty = Rect::default();
                return packet;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return Packet::Same {
                    serial: picture.serial,
                };
            };
            picture = self
                .shared
                .changed
                .wait_timeout(picture, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }

    /// Send what the person did, in order. The answer is how many of them
    /// were sent: a key that is no key of the target's keyboard is left
    /// out.
    pub fn touch(&self, touches: &[Touch]) -> Result<usize, String> {
        let (width, height, by_position) = {
            let picture = self.shared.picture();
            if let Some(reason) = &picture.closed {
                return Err(reason.clone());
            }
            (
                picture.screen.width,
                picture.screen.height,
                picture.keys_by_position,
            )
        };
        // One further than the pixel that is meant: the emulator makes an
        // absolute position of it and rounds down, and the guest's pointer
        // ends up one short otherwise (LX19).
        let inside = |x: u32, y: u32| {
            (
                x.min(width as u32 - 1) as u16 + 1,
                y.min(height as u32 - 1) as u16 + 1,
            )
        };
        let mut bytes = Vec::new();
        let mut sent = 0;
        for touch in touches {
            match touch {
                Touch::Key { code, down } => {
                    if !by_position {
                        return Err("this display does not take keys by their position".into());
                    }
                    let Some(position) = rfb::key_position(code) else {
                        continue;
                    };
                    bytes.extend_from_slice(&rfb::key_message(position, *down));
                }
                Touch::Pointer { x, y, buttons } => {
                    let (x, y) = inside(*x, *y);
                    let held =
                        buttons & (rfb::BUTTON_LEFT | rfb::BUTTON_MIDDLE | rfb::BUTTON_RIGHT);
                    bytes.extend_from_slice(&rfb::pointer_message(held, x, y));
                }
                Touch::Wheel { x, y, lines } => {
                    let (x, y) = inside(*x, *y);
                    let wheel = if *lines > 0 {
                        rfb::WHEEL_DOWN
                    } else {
                        rfb::WHEEL_UP
                    };
                    for _ in 0..lines.unsigned_abs().min(WHEEL_MAX) {
                        bytes.extend_from_slice(&rfb::pointer_message(wheel, x, y));
                        bytes.extend_from_slice(&rfb::pointer_message(0, x, y));
                    }
                }
            }
            sent += 1;
        }
        if !bytes.is_empty() {
            if let Err(error) = self.shared.write(&bytes) {
                let reason = format!("the display closed: {error}");
                self.shared.end(reason.clone());
                return Err(reason);
            }
        }
        Ok(sent)
    }

    /// A key going down or up, by its position on the keyboard.
    pub fn press(&self, position: u32, down: bool) -> Result<(), String> {
        {
            let picture = self.shared.picture();
            if let Some(reason) = &picture.closed {
                return Err(reason.clone());
            }
            if !picture.keys_by_position {
                return Err("this display does not take keys by their position".into());
            }
        }
        self.shared
            .write(&rfb::key_message(position, down))
            .map_err(|error| {
                let reason = format!("the display closed: {error}");
                self.shared.end(reason.clone());
                reason
            })
    }

    /// End it. Closing twice is closing once.
    pub fn close(&self) {
        self.shared.end("closed here".to_string());
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        self.close();
    }
}

/// Read the server's messages until the connection ends, keeping the
/// shared picture up to date and asking for the next change each time.
fn read_on(shared: &Shared, mut reader: impl Read, mut screen: Screen) -> io::Result<()> {
    let mut decoder = Decoder::new();
    loop {
        let change = decoder.message(&mut reader, &mut screen)?;
        {
            let mut picture = shared.picture();
            if picture.closed.is_some() {
                return Ok(());
            }
            picture.keys_by_position = decoder.keys_by_position;
            if change.resized {
                picture.screen = screen.clone();
                picture.dirty = screen.whole();
                // Whatever the page has is of the old size.
                picture.delivered = None;
                picture.serial = picture.serial.wrapping_add(1);
            } else if !change.dirty.is_empty() {
                let rect = change.dirty;
                let row = rect.width as usize * 4;
                for line in 0..rect.height as usize {
                    let at =
                        ((rect.y as usize + line) * screen.width as usize + rect.x as usize) * 4;
                    picture.screen.rgba[at..at + row].copy_from_slice(&screen.rgba[at..at + row]);
                }
                picture.dirty = picture.dirty.with(&rect);
                picture.serial = picture.serial.wrapping_add(1);
            }
        }
        if change.resized || !change.dirty.is_empty() {
            shared.changed.notify_all();
        }
        if change.update {
            let mut request = Vec::new();
            rfb::request(&mut request, !change.resized, screen.width, screen.height)?;
            shared.write(&request)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A pretend display at the far end of a socket pair.
    struct Server {
        stream: UnixStream,
    }

    impl Server {
        /// The server's side of the greeting; what the client said is read
        /// and dropped.
        fn greet(mut stream: UnixStream, width: u16, height: u16) -> Server {
            // Limited once, while the socket is new: one the other side has
            // closed takes no more settings on some systems.
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream.write_all(b"RFB 003.008\n").unwrap();
            let mut version = [0u8; 12];
            stream.read_exact(&mut version).unwrap();
            stream.write_all(&[1, 1]).unwrap();
            let mut kind = [0u8; 1];
            stream.read_exact(&mut kind).unwrap();
            stream.write_all(&0u32.to_be_bytes()).unwrap();
            let mut shared = [0u8; 1];
            stream.read_exact(&mut shared).unwrap();
            stream.write_all(&width.to_be_bytes()).unwrap();
            stream.write_all(&height.to_be_bytes()).unwrap();
            stream.write_all(&[0u8; 16]).unwrap();
            stream.write_all(&0u32.to_be_bytes()).unwrap();
            // Pixel layout (20), encodings (4 + 6 * 4), first request (10).
            let mut rest = [0u8; 58];
            stream.read_exact(&mut rest).unwrap();
            assert_eq!(&rest[48..54], &[3, 0, 0, 0, 0, 0]);
            Server { stream }
        }

        fn raw(&mut self, x: u16, y: u16, width: u16, height: u16, red: u8) {
            let mut bytes = vec![0u8, 0, 0, 1];
            for value in [x, y, width, height] {
                bytes.extend_from_slice(&value.to_be_bytes());
            }
            bytes.extend_from_slice(&0i32.to_be_bytes());
            for _ in 0..width as usize * height as usize {
                bytes.extend_from_slice(&[0, 0, red, 0]);
            }
            self.stream.write_all(&bytes).unwrap();
        }

        fn note(&mut self, width: u16, height: u16, encoding: i32) {
            let mut bytes = vec![0u8, 0, 0, 1, 0, 0, 0, 0];
            bytes.extend_from_slice(&width.to_be_bytes());
            bytes.extend_from_slice(&height.to_be_bytes());
            bytes.extend_from_slice(&encoding.to_be_bytes());
            self.stream.write_all(&bytes).unwrap();
        }

        fn read(&mut self, count: usize) -> Vec<u8> {
            let mut bytes = vec![0u8; count];
            self.stream.read_exact(&mut bytes).unwrap();
            bytes
        }
    }

    fn pair(width: u16, height: u16) -> (Display, Server) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (ready, server) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = ready.send(Server::greet(theirs, width, height));
        });
        let reader = ours.try_clone().unwrap();
        let closer = ours.try_clone().unwrap();
        let display = Display::start(
            reader,
            ours,
            move || {
                let _ = closer.shutdown(std::net::Shutdown::Both);
            },
            || {},
        )
        .unwrap();
        (
            display,
            server.recv_timeout(Duration::from_secs(5)).unwrap(),
        )
    }

    const SOON: Duration = Duration::from_millis(1000);

    /// Ask until a piece comes.
    fn piece(display: &Display, known: Option<u32>) -> Packet {
        for _ in 0..10 {
            let packet = display.poll(known, SOON);
            if !matches!(packet, Packet::Same { .. }) {
                return packet;
            }
        }
        panic!("no piece came");
    }

    #[test]
    fn the_first_answer_is_the_whole_picture_and_the_next_only_what_changed() {
        let (display, mut server) = pair(8, 4);
        assert_eq!(display.size(), (8, 4));
        let Packet::Piece {
            serial: first,
            full: true,
            width: 8,
            height: 4,
            rgba,
            ..
        } = display.poll(None, Duration::ZERO)
        else {
            panic!("the first answer is the whole picture");
        };
        assert_eq!(rgba.len(), 8 * 4 * 4);

        // Nothing changes: the question waits, then says so.
        let asked = Instant::now();
        assert_eq!(
            display.poll(Some(first), Duration::from_millis(50)),
            Packet::Same { serial: first }
        );
        assert!(asked.elapsed() >= Duration::from_millis(45));

        // A change ends the wait, and only its place is sent. After each
        // update the next one is asked for.
        server.raw(2, 1, 3, 2, 200);
        let Packet::Piece {
            serial: second,
            full: false,
            rect,
            rgba,
            ..
        } = piece(&display, Some(first))
        else {
            panic!("a piece");
        };
        assert_ne!(second, first);
        assert_eq!(
            rect,
            Rect {
                x: 2,
                y: 1,
                width: 3,
                height: 2
            }
        );
        assert_eq!(rgba.len(), 3 * 2 * 4);
        assert_eq!(&rgba[..4], &[200, 0, 0, 255]);
        assert_eq!(server.read(10), [3, 1, 0, 0, 0, 0, 0, 8, 0, 4]);

        // A page that lost its place (it names a serial it was not last
        // given) gets everything again.
        let Packet::Piece {
            full: true, rgba, ..
        } = display.poll(Some(first), Duration::ZERO)
        else {
            panic!("the whole picture again");
        };
        assert_eq!(&rgba[(8 + 2) * 4..(8 + 2) * 4 + 4], &[200, 0, 0, 255]);
    }

    #[test]
    fn two_changes_between_questions_come_as_one_piece_that_holds_both() {
        let (display, mut server) = pair(16, 16);
        let Packet::Piece { serial, .. } = display.poll(None, Duration::ZERO) else {
            panic!("a piece");
        };
        server.raw(1, 1, 1, 1, 10);
        server.read(10);
        server.raw(10, 12, 2, 2, 20);
        server.read(10);
        let Packet::Piece { rect, .. } = display.poll(Some(serial), SOON) else {
            panic!("a piece");
        };
        assert_eq!(
            rect,
            Rect {
                x: 1,
                y: 1,
                width: 11,
                height: 13
            }
        );
    }

    #[test]
    fn a_new_size_sends_the_whole_picture_and_asks_for_all_of_it() {
        let (display, mut server) = pair(8, 4);
        let Packet::Piece { serial, .. } = display.poll(None, Duration::ZERO) else {
            panic!("a piece");
        };
        server.note(20, 10, -223);
        let Packet::Piece {
            full: true,
            width: 20,
            height: 10,
            rgba,
            ..
        } = piece(&display, Some(serial))
        else {
            panic!("the whole new picture");
        };
        assert_eq!(rgba.len(), 20 * 10 * 4);
        assert_eq!(display.size(), (20, 10));
        // Not incremental this time.
        assert_eq!(server.read(10), [3, 0, 0, 0, 0, 0, 0, 20, 0, 10]);
    }

    #[test]
    fn keys_wait_for_the_servers_word_and_the_pointer_stays_on_the_screen() {
        let (display, mut server) = pair(100, 50);
        let key = |code: &str, down| Touch::Key {
            code: code.to_string(),
            down,
        };
        // The server has not said it takes keys by position.
        assert!(display.touch(&[key("KeyA", true)]).is_err());
        server.note(0, 0, -258);
        server.read(10);
        let deadline = Instant::now() + Duration::from_secs(5);
        while display.touch(&[]).is_ok() && !display.shared.picture().keys_by_position {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }

        let sent = display
            .touch(&[
                key("ShiftLeft", true),
                key("KeyA", true),
                key("MetaLeft", true),
                key("KeyA", false),
                key("ShiftLeft", false),
            ])
            .unwrap();
        assert_eq!(sent, 4);
        let bytes = server.read(48);
        let positions: Vec<(u8, u8)> = bytes.chunks(12).map(|m| (m[11], m[3])).collect();
        assert_eq!(positions, [(0x2a, 1), (0x1e, 1), (0x1e, 0), (0x2a, 0)]);

        let sent = display
            .touch(&[
                Touch::Pointer {
                    x: 10,
                    y: 20,
                    buttons: 1,
                },
                Touch::Pointer {
                    x: 5000,
                    y: 5000,
                    buttons: 0xff,
                },
                Touch::Wheel {
                    x: 3,
                    y: 4,
                    lines: -2,
                },
                Touch::Wheel {
                    x: 3,
                    y: 4,
                    lines: 1,
                },
            ])
            .unwrap();
        assert_eq!(sent, 4);
        assert_eq!(server.read(6), [5, 1, 0, 11, 0, 21]);
        // Off the screen is its edge; only the three buttons are buttons.
        assert_eq!(server.read(6), [5, 7, 0, 100, 0, 50]);
        let up = [5, 8, 0, 4, 0, 5, 5, 0, 0, 4, 0, 5];
        assert_eq!(server.read(24), [up, up].concat());
        assert_eq!(server.read(12), [5, 16, 0, 4, 0, 5, 5, 0, 0, 4, 0, 5]);
    }

    /// What the emulator and then the guest make of a position that was sent:
    /// 0 to 32767 over the screen's side, rounded down both times.
    #[test]
    fn a_position_that_is_sent_comes_out_as_the_pixel_that_was_meant() {
        for side in [640u16, 768, 800, 1024, 1080, 1280, 1366, 1920, 4096] {
            let (display, mut server) = pair(side, 8);
            for meant in (0..side).step_by(37).chain([1, side - 1]) {
                display
                    .touch(&[Touch::Pointer {
                        x: meant.into(),
                        y: 0,
                        buttons: 0,
                    }])
                    .unwrap();
                let bytes = server.read(6);
                let sent = u32::from(u16::from_be_bytes([bytes[2], bytes[3]]));
                let side = u32::from(side);
                let axis = sent * 32767 / side;
                assert_eq!(axis * side / 32768, u32::from(meant), "of {side}");
            }
        }
    }

    #[test]
    fn the_end_of_the_connection_is_told_to_whoever_asks_or_touches() {
        let (display, server) = pair(8, 4);
        let Packet::Piece { serial, .. } = display.poll(None, Duration::ZERO) else {
            panic!("a piece");
        };
        // A question that waits is answered when the server goes away.
        drop(server);
        let Packet::Closed { reason } = display.poll(Some(serial), SOON) else {
            panic!("closed");
        };
        assert_eq!(reason, "the display closed");
        assert_eq!(display.closed().as_deref(), Some("the display closed"));
        assert!(display
            .touch(&[Touch::Pointer {
                x: 1,
                y: 1,
                buttons: 0
            }])
            .is_err());

        // Closing here ends it for the server too.
        let (display, mut server) = pair(8, 4);
        display.close();
        display.close();
        assert!(matches!(display.poll(None, SOON), Packet::Closed { .. }));
        assert_eq!(server.stream.read(&mut [0u8; 1]).unwrap(), 0);
    }

    #[test]
    fn a_server_that_draws_nonsense_ends_the_connection_with_the_reason() {
        let (display, mut server) = pair(8, 4);
        server.raw(7, 3, 2, 2, 1);
        let deadline = Instant::now() + Duration::from_secs(5);
        let reason = loop {
            if let Some(reason) = display.closed() {
                break reason;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(reason.contains("outside its screen"), "{reason}");
    }

    #[test]
    fn the_packet_for_the_page_is_a_fixed_head_and_the_pixels() {
        assert_eq!(
            Packet::Same {
                serial: 0x0102_0304
            }
            .bytes(),
            [0, 0, 0, 0, 4, 3, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        let piece = Packet::Piece {
            serial: 7,
            full: true,
            width: 800,
            height: 600,
            rect: Rect {
                x: 1,
                y: 2,
                width: 1,
                height: 1,
            },
            rgba: vec![9, 8, 7, 255],
        };
        assert_eq!(
            piece.bytes(),
            [1, 1, 0, 0, 7, 0, 0, 0, 32, 3, 88, 2, 1, 0, 2, 0, 1, 0, 1, 0, 9, 8, 7, 255]
        );
        let closed = Packet::Closed {
            reason: "gone".to_string(),
        }
        .bytes();
        assert_eq!(closed[0], 2);
        assert_eq!(&closed[20..], b"gone");
    }

    #[test]
    fn what_the_page_sends_reads_as_touches_and_nothing_else_does() {
        let touches: Vec<Touch> = serde_json::from_value(serde_json::json!([
            {"kind": "key", "code": "KeyA", "down": true},
            {"kind": "pointer", "x": 1, "y": 2, "buttons": 1},
            {"kind": "wheel", "x": 1, "y": 2, "lines": -3},
        ]))
        .unwrap();
        assert_eq!(touches.len(), 3);
        for wrong in [
            serde_json::json!([{"kind": "text", "text": "ls"}]),
            serde_json::json!([{"kind": "key", "code": "KeyA"}]),
            serde_json::json!([{"kind": "key", "code": "KeyA", "down": true, "more": 1}]),
            serde_json::json!([{"kind": "pointer", "x": -1, "y": 2, "buttons": 1}]),
        ] {
            assert!(serde_json::from_value::<Vec<Touch>>(wrong).is_err());
        }
    }

    #[test]
    fn connecting_says_the_token_first() {
        // Under `/tmp`: the system's temporary directory can be most of
        // what a socket path may be.
        let dir = std::path::PathBuf::from(format!("/tmp/sx-dh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("d.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let (said, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            while stream.read_exact(&mut byte).is_ok() && byte[0] != b'\n' {
                line.push(byte[0]);
            }
            let _ = said.send(String::from_utf8(line).unwrap());
            let _server = Server::greet(stream, 4, 4);
            std::thread::sleep(Duration::from_millis(200));
        });
        let display = Display::connect(&socket, "abc123").unwrap();
        assert_eq!(
            heard.recv_timeout(Duration::from_secs(5)).unwrap(),
            "abc123"
        );
        assert_eq!(display.size(), (4, 4));
        assert!(Display::connect(&dir.join("none.sock"), "abc123").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
