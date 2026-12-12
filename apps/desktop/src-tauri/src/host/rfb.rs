//! The remote framebuffer protocol as far as the emulator's display needs
//! it (design 0023 §4): version 3.8, no authentication (the way in is
//! guarded before this protocol starts), 32-bit pixels, and the encodings
//! raw, copy and ZRLE. Keys go by their position on the keyboard, the way
//! the emulator takes them.
//!
//! Everything here is plain bytes over a reader and a writer, so that it is
//! tested against a pretend server without any socket.

use std::io::{self, Read, Write};

use flate2::{Decompress, FlushDecompress, Status};

/// The largest screen that is taken: more is refused before any memory is
/// asked for.
pub const SIDE_MAX: u16 = 4096;

const ENCODING_RAW: i32 = 0;
const ENCODING_COPY: i32 = 1;
const ENCODING_ZRLE: i32 = 16;
const ENCODING_DESKTOP_SIZE: i32 = -223;
const ENCODING_EXT_KEY: i32 = -258;
const ENCODING_LED_STATE: i32 = -261;

/// The longest text the server may send as clipboard or name before the
/// connection is given up.
const TEXT_MAX: u32 = 1 << 20;

fn bad(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn read_exact<const N: usize>(from: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_u8(from: &mut impl Read) -> io::Result<u8> {
    Ok(read_exact::<1>(from)?[0])
}

fn read_u16(from: &mut impl Read) -> io::Result<u16> {
    Ok(u16::from_be_bytes(read_exact(from)?))
}

fn read_u32(from: &mut impl Read) -> io::Result<u32> {
    Ok(u32::from_be_bytes(read_exact(from)?))
}

fn read_i32(from: &mut impl Read) -> io::Result<i32> {
    Ok(i32::from_be_bytes(read_exact(from)?))
}

fn skip(from: &mut impl Read, count: u64) -> io::Result<()> {
    let copied = io::copy(&mut from.take(count), &mut io::sink())?;
    if copied == count {
        Ok(())
    } else {
        Err(io::ErrorKind::UnexpectedEof.into())
    }
}

/// A rectangle of the screen, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Rect {
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// The smallest rectangle that holds both.
    pub fn with(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = (self.x as u32 + self.width as u32).max(other.x as u32 + other.width as u32);
        let bottom = (self.y as u32 + self.height as u32).max(other.y as u32 + other.height as u32);
        Rect {
            x,
            y,
            width: (right - x as u32) as u16,
            height: (bottom - y as u32) as u16,
        }
    }
}

/// The picture: four bytes a pixel, red green blue and a full alpha, row
/// after row — what a canvas takes as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
}

impl Screen {
    pub fn new(width: u16, height: u16) -> io::Result<Self> {
        if width == 0 || height == 0 || width > SIDE_MAX || height > SIDE_MAX {
            return Err(bad(format!("a screen of {width}x{height} is not taken")));
        }
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        for alpha in rgba.iter_mut().skip(3).step_by(4) {
            *alpha = 255;
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    pub fn whole(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        }
    }

    fn holds(&self, rect: &Rect) -> bool {
        rect.x as u32 + rect.width as u32 <= self.width as u32
            && rect.y as u32 + rect.height as u32 <= self.height as u32
    }

    fn offset(&self, x: usize, y: usize) -> usize {
        (y * self.width as usize + x) * 4
    }

    fn put(&mut self, x: usize, y: usize, red: u8, green: u8, blue: u8) {
        let at = self.offset(x, y);
        self.rgba[at..at + 4].copy_from_slice(&[red, green, blue, 255]);
    }

    /// The pixels of `rect`, row after row.
    pub fn cut(&self, rect: &Rect) -> Vec<u8> {
        let mut out = Vec::with_capacity(rect.width as usize * rect.height as usize * 4);
        if !self.holds(rect) {
            return out;
        }
        for row in 0..rect.height as usize {
            let from = self.offset(rect.x as usize, rect.y as usize + row);
            out.extend_from_slice(&self.rgba[from..from + rect.width as usize * 4]);
        }
        out
    }

    fn copy_within(&mut self, from_x: u16, from_y: u16, to: &Rect) {
        let width = to.width as usize * 4;
        let rows: Vec<usize> = if from_y < to.y {
            (0..to.height as usize).rev().collect()
        } else {
            (0..to.height as usize).collect()
        };
        for row in rows {
            let from = self.offset(from_x as usize, from_y as usize + row);
            let dest = self.offset(to.x as usize, to.y as usize + row);
            self.rgba.copy_within(from..from + width, dest);
        }
    }
}

/// What the server said about itself at the start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub width: u16,
    pub height: u16,
    pub name: String,
}

/// Say hello both ways, ask for our pixel layout and encodings, and ask for
/// the first whole picture.
pub fn handshake(reader: &mut impl Read, writer: &mut impl Write) -> io::Result<Hello> {
    let version: [u8; 12] = read_exact(reader)?;
    if &version[..4] != b"RFB " || version[11] != b'\n' {
        return Err(bad("the other side does not speak the display protocol"));
    }
    let major = std::str::from_utf8(&version[4..7])
        .ok()
        .and_then(|text| text.parse::<u32>().ok());
    let minor = std::str::from_utf8(&version[8..11])
        .ok()
        .and_then(|text| text.parse::<u32>().ok());
    if !matches!((major, minor), (Some(3), Some(minor)) if minor >= 8) {
        return Err(bad("the display speaks a version older than 3.8"));
    }
    writer.write_all(b"RFB 003.008\n")?;
    writer.flush()?;

    let count = read_u8(reader)?;
    if count == 0 {
        let length = read_u32(reader)?.min(TEXT_MAX);
        let mut reason = vec![0u8; length as usize];
        reader.read_exact(&mut reason)?;
        return Err(bad(format!(
            "the display refused: {}",
            String::from_utf8_lossy(&reason)
        )));
    }
    let mut kinds = vec![0u8; count as usize];
    reader.read_exact(&mut kinds)?;
    if !kinds.contains(&1) {
        return Err(bad("the display wants a password, which is not given"));
    }
    writer.write_all(&[1])?;
    writer.flush()?;
    if read_u32(reader)? != 0 {
        return Err(bad("the display refused the connection"));
    }

    // Shared: whoever else looks is not thrown out by us.
    writer.write_all(&[1])?;
    writer.flush()?;
    let width = read_u16(reader)?;
    let height = read_u16(reader)?;
    let _their_pixels: [u8; 16] = read_exact(reader)?;
    let length = read_u32(reader)?;
    if length > TEXT_MAX {
        return Err(bad("the display's name is too long"));
    }
    let mut name = vec![0u8; length as usize];
    reader.read_exact(&mut name)?;

    // 32 bits a pixel, 24 used, little-endian, blue lowest.
    let mut message = vec![0u8, 0, 0, 0, 32, 24, 0, 1];
    for max in [255u16, 255, 255] {
        message.extend_from_slice(&max.to_be_bytes());
    }
    message.extend_from_slice(&[16, 8, 0, 0, 0, 0]);
    let encodings = [
        ENCODING_ZRLE,
        ENCODING_COPY,
        ENCODING_RAW,
        ENCODING_DESKTOP_SIZE,
        ENCODING_EXT_KEY,
        ENCODING_LED_STATE,
    ];
    message.extend_from_slice(&[2, 0]);
    message.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
    for encoding in encodings {
        message.extend_from_slice(&encoding.to_be_bytes());
    }
    writer.write_all(&message)?;
    request(writer, false, width, height)?;
    Ok(Hello {
        width,
        height,
        name: String::from_utf8_lossy(&name).into_owned(),
    })
}

/// Ask for the picture: all of it, or what changed since the last answer.
pub fn request(
    writer: &mut impl Write,
    incremental: bool,
    width: u16,
    height: u16,
) -> io::Result<()> {
    let mut message = vec![3u8, u8::from(incremental), 0, 0, 0, 0];
    message.extend_from_slice(&width.to_be_bytes());
    message.extend_from_slice(&height.to_be_bytes());
    writer.write_all(&message)?;
    writer.flush()
}

/// What one message of the server did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Change {
    /// Where the picture changed (empty: nowhere).
    pub dirty: Rect,
    /// The screen has another size now: the picture starts over.
    pub resized: bool,
    /// The message was a picture update: the next one is asked for.
    pub update: bool,
}

/// Reads the server's messages into a [`Screen`].
pub struct Decoder {
    inflate: Decompress,
    /// Whether the server said it takes keys by their position.
    pub keys_by_position: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            inflate: Decompress::new(true),
            keys_by_position: false,
        }
    }

    /// Read one message and apply it.
    pub fn message(&mut self, reader: &mut impl Read, screen: &mut Screen) -> io::Result<Change> {
        let mut change = Change::default();
        match read_u8(reader)? {
            0 => {
                let _ = read_u8(reader)?;
                let count = read_u16(reader)?;
                change.update = true;
                for _ in 0..count {
                    let rect = Rect {
                        x: read_u16(reader)?,
                        y: read_u16(reader)?,
                        width: read_u16(reader)?,
                        height: read_u16(reader)?,
                    };
                    let encoding = read_i32(reader)?;
                    match encoding {
                        ENCODING_DESKTOP_SIZE => {
                            *screen = Screen::new(rect.width, rect.height)?;
                            change.resized = true;
                            change.dirty = screen.whole();
                            continue;
                        }
                        ENCODING_EXT_KEY => {
                            self.keys_by_position = true;
                            continue;
                        }
                        ENCODING_LED_STATE => {
                            let _ = read_u8(reader)?;
                            continue;
                        }
                        _ => {}
                    }
                    if !screen.holds(&rect) {
                        return Err(bad("the display drew outside its screen"));
                    }
                    match encoding {
                        ENCODING_RAW => self.raw(reader, screen, &rect)?,
                        ENCODING_COPY => {
                            let from_x = read_u16(reader)?;
                            let from_y = read_u16(reader)?;
                            let from = Rect {
                                x: from_x,
                                y: from_y,
                                ..rect
                            };
                            if !screen.holds(&from) {
                                return Err(bad("the display copied from outside its screen"));
                            }
                            screen.copy_within(from_x, from_y, &rect);
                        }
                        ENCODING_ZRLE => self.zrle(reader, screen, &rect)?,
                        other => {
                            return Err(bad(format!(
                                "the display used encoding {other}, which was not asked for"
                            )))
                        }
                    }
                    change.dirty = change.dirty.with(&rect);
                }
            }
            1 => {
                // A colour map, which true colour never uses: read past it.
                let _ = read_u8(reader)?;
                let _first = read_u16(reader)?;
                let count = read_u16(reader)?;
                skip(reader, count as u64 * 6)?;
            }
            2 => {}
            3 => {
                skip(reader, 3)?;
                let length = read_u32(reader)?;
                if length > TEXT_MAX {
                    return Err(bad("the display sent a clipboard that is too long"));
                }
                skip(reader, length as u64)?;
            }
            other => {
                return Err(bad(format!(
                    "the display sent message {other}, which is not known"
                )))
            }
        }
        Ok(change)
    }

    fn raw(&mut self, reader: &mut impl Read, screen: &mut Screen, rect: &Rect) -> io::Result<()> {
        let mut row = vec![0u8; rect.width as usize * 4];
        for y in 0..rect.height as usize {
            reader.read_exact(&mut row)?;
            for x in 0..rect.width as usize {
                // Blue, green, red and an unused byte as they come.
                let pixel = &row[x * 4..x * 4 + 3];
                screen.put(
                    rect.x as usize + x,
                    rect.y as usize + y,
                    pixel[2],
                    pixel[1],
                    pixel[0],
                );
            }
        }
        Ok(())
    }

    fn zrle(&mut self, reader: &mut impl Read, screen: &mut Screen, rect: &Rect) -> io::Result<()> {
        let length = read_u32(reader)? as usize;
        // No picture of the largest screen takes more, however badly it
        // packs.
        if length > SIDE_MAX as usize * SIDE_MAX as usize * 5 {
            return Err(bad("the display sent a packed picture that is too long"));
        }
        let mut packed = vec![0u8; length];
        reader.read_exact(&mut packed)?;
        let pixels = rect.width as usize * rect.height as usize;
        let tiles = rect.width.div_ceil(64) as usize * rect.height.div_ceil(64) as usize;
        // The most a rectangle can unpack to: every pixel a run of its own.
        let limit = pixels * 4 + tiles * (1 + 127 * 3) + 64;
        let mut data = Vec::with_capacity((pixels * 3 + tiles).min(limit) + 64);
        let start = self.inflate.total_in();
        loop {
            if data.len() == data.capacity() {
                if data.len() >= limit {
                    return Err(bad("the display's packed picture unpacks to too much"));
                }
                data.reserve(64 * 1024);
            }
            let used = (self.inflate.total_in() - start) as usize;
            let before = (self.inflate.total_in(), data.len());
            let status = self
                .inflate
                .decompress_vec(&packed[used..], &mut data, FlushDecompress::Sync)
                .map_err(|error| {
                    bad(format!("the display's packed picture is damaged: {error}"))
                })?;
            let used = (self.inflate.total_in() - start) as usize;
            // All of it is read, and what it unpacks to had room to spare.
            if status == Status::StreamEnd || (used >= packed.len() && data.len() < data.capacity())
            {
                break;
            }
            if before == (self.inflate.total_in(), data.len()) && data.len() < data.capacity() {
                return Err(bad("the display's packed picture does not unpack"));
            }
        }
        let mut tiles = Tiles { data: &data, at: 0 };
        let mut top = 0u16;
        while top < rect.height {
            let tile_height = (rect.height - top).min(64);
            let mut left = 0u16;
            while left < rect.width {
                let tile_width = (rect.width - left).min(64);
                tiles.tile(
                    screen,
                    rect.x as usize + left as usize,
                    rect.y as usize + top as usize,
                    tile_width as usize,
                    tile_height as usize,
                )?;
                left += tile_width;
            }
            top += tile_height;
        }
        Ok(())
    }
}

/// The unpacked tiles of one ZRLE rectangle.
struct Tiles<'a> {
    data: &'a [u8],
    at: usize,
}

type Colour = [u8; 3];

impl Tiles<'_> {
    fn short() -> io::Error {
        bad("the display's packed picture ends early")
    }

    fn byte(&mut self) -> io::Result<u8> {
        let byte = *self.data.get(self.at).ok_or_else(Self::short)?;
        self.at += 1;
        Ok(byte)
    }

    /// One pixel: blue, green, red as they come; kept as red, green, blue.
    fn colour(&mut self) -> io::Result<Colour> {
        let bytes = self
            .data
            .get(self.at..self.at + 3)
            .ok_or_else(Self::short)?;
        self.at += 3;
        Ok([bytes[2], bytes[1], bytes[0]])
    }

    fn run(&mut self) -> io::Result<usize> {
        let mut length = 1usize;
        loop {
            let byte = self.byte()?;
            length += byte as usize;
            if byte != 255 {
                return Ok(length);
            }
        }
    }

    fn tile(
        &mut self,
        screen: &mut Screen,
        left: usize,
        top: usize,
        width: usize,
        height: usize,
    ) -> io::Result<()> {
        let kind = self.byte()?;
        let count = width * height;
        let mut put = |index: usize, colour: Colour| {
            screen.put(
                left + index % width,
                top + index / width,
                colour[0],
                colour[1],
                colour[2],
            );
        };
        match kind {
            0 => {
                for index in 0..count {
                    put(index, self.colour()?);
                }
            }
            1 => {
                let colour = self.colour()?;
                for index in 0..count {
                    put(index, colour);
                }
            }
            2..=16 => {
                let palette = self.palette(kind as usize)?;
                let bits = match kind {
                    2 => 1,
                    3..=4 => 2,
                    _ => 4,
                };
                for row in 0..height {
                    let mut have = 0u32;
                    let mut held = 0u8;
                    for column in 0..width {
                        if have == 0 {
                            held = self.byte()?;
                            have = 8;
                        }
                        have -= bits;
                        let index = ((held >> have) & ((1 << bits) - 1)) as usize;
                        let colour = *palette
                            .get(index)
                            .ok_or_else(|| bad("the display used a colour it did not list"))?;
                        put(row * width + column, colour);
                    }
                }
            }
            128 => {
                let mut index = 0;
                while index < count {
                    let colour = self.colour()?;
                    let length = self.run()?;
                    if index + length > count {
                        return Err(bad("the display's run goes past its tile"));
                    }
                    for offset in 0..length {
                        put(index + offset, colour);
                    }
                    index += length;
                }
            }
            130..=255 => {
                let palette = self.palette(kind as usize - 128)?;
                let mut index = 0;
                while index < count {
                    let entry = self.byte()?;
                    let length = if entry & 128 != 0 { self.run()? } else { 1 };
                    let colour = *palette
                        .get((entry & 127) as usize)
                        .ok_or_else(|| bad("the display used a colour it did not list"))?;
                    if index + length > count {
                        return Err(bad("the display's run goes past its tile"));
                    }
                    for offset in 0..length {
                        put(index + offset, colour);
                    }
                    index += length;
                }
            }
            other => {
                return Err(bad(format!(
                    "the display packed a tile as {other}, which is not known"
                )))
            }
        }
        Ok(())
    }

    fn palette(&mut self, size: usize) -> io::Result<Vec<Colour>> {
        (0..size).map(|_| self.colour()).collect()
    }
}

/// The position of a key on the keyboard, as the emulator numbers it, from
/// the name a web page gives the physical key (`KeyA`, `ShiftLeft`, …).
/// Keys with a two-byte code have the high bit set. `None`: not a key that
/// is sent (the command keys among them, which belong to this computer).
pub fn key_position(code: &str) -> Option<u32> {
    const LETTERS: [u32; 26] = [
        0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x19, 0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c,
    ];
    if let Some(letter) = code.strip_prefix("Key") {
        let &[byte] = letter.as_bytes() else {
            return None;
        };
        return byte
            .is_ascii_uppercase()
            .then(|| LETTERS[(byte - b'A') as usize]);
    }
    if let Some(digit) = code.strip_prefix("Digit") {
        let &[byte] = digit.as_bytes() else {
            return None;
        };
        return match byte {
            b'1'..=b'9' => Some(0x02 + (byte - b'1') as u32),
            b'0' => Some(0x0b),
            _ => None,
        };
    }
    if let Some(number) = code.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        return match number {
            1..=10 => Some(0x3b + number - 1),
            11 => Some(0x57),
            12 => Some(0x58),
            _ => None,
        };
    }
    if let Some(digit) = code.strip_prefix("Numpad") {
        return Some(match digit {
            "7" => 0x47,
            "8" => 0x48,
            "9" => 0x49,
            "4" => 0x4b,
            "5" => 0x4c,
            "6" => 0x4d,
            "1" => 0x4f,
            "2" => 0x50,
            "3" => 0x51,
            "0" => 0x52,
            "Decimal" => 0x53,
            "Multiply" => 0x37,
            "Subtract" => 0x4a,
            "Add" => 0x4e,
            "Enter" => 0x1c | 0x80,
            "Divide" => 0x35 | 0x80,
            _ => return None,
        });
    }
    Some(match code {
        "Escape" => 0x01,
        "Minus" => 0x0c,
        "Equal" => 0x0d,
        "Backspace" => 0x0e,
        "Tab" => 0x0f,
        "BracketLeft" => 0x1a,
        "BracketRight" => 0x1b,
        "Enter" => 0x1c,
        "ControlLeft" => 0x1d,
        "Semicolon" => 0x27,
        "Quote" => 0x28,
        "Backquote" => 0x29,
        "ShiftLeft" => 0x2a,
        "Backslash" => 0x2b,
        "Comma" => 0x33,
        "Period" => 0x34,
        "Slash" => 0x35,
        "ShiftRight" => 0x36,
        "AltLeft" => 0x38,
        "Space" => 0x39,
        "CapsLock" => 0x3a,
        "NumLock" => 0x45,
        "ScrollLock" => 0x46,
        "IntlBackslash" => 0x56,
        "ControlRight" => 0x1d | 0x80,
        "AltRight" => 0x38 | 0x80,
        "Home" => 0x47 | 0x80,
        "ArrowUp" => 0x48 | 0x80,
        "PageUp" => 0x49 | 0x80,
        "ArrowLeft" => 0x4b | 0x80,
        "ArrowRight" => 0x4d | 0x80,
        "End" => 0x4f | 0x80,
        "ArrowDown" => 0x50 | 0x80,
        "PageDown" => 0x51 | 0x80,
        "Insert" => 0x52 | 0x80,
        "Delete" => 0x53 | 0x80,
        "ContextMenu" => 0x5d | 0x80,
        _ => return None,
    })
}

/// A key going down or up, by its position.
pub fn key_message(position: u32, down: bool) -> Vec<u8> {
    let mut message = vec![255u8, 0, 0, u8::from(down)];
    // No symbol with it: the emulator would guess at the lock keys from one.
    message.extend_from_slice(&0u32.to_be_bytes());
    message.extend_from_slice(&position.to_be_bytes());
    message
}

/// The buttons that are held, as the protocol counts them.
pub const BUTTON_LEFT: u8 = 1;
pub const BUTTON_MIDDLE: u8 = 2;
pub const BUTTON_RIGHT: u8 = 4;
pub const WHEEL_UP: u8 = 8;
pub const WHEEL_DOWN: u8 = 16;

/// The pointer at a pixel of the screen with these buttons held.
pub fn pointer_message(buttons: u8, x: u16, y: u16) -> Vec<u8> {
    let mut message = vec![5u8, buttons];
    message.extend_from_slice(&x.to_be_bytes());
    message.extend_from_slice(&y.to_be_bytes());
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compress, Compression, FlushCompress};
    use std::io::Cursor;

    /// What a server says up to the end of its part of the handshake.
    fn server_hello(width: u16, height: u16, name: &str) -> Vec<u8> {
        let mut bytes = b"RFB 003.008\n".to_vec();
        bytes.extend_from_slice(&[1, 1]);
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[0u8; 16]);
        bytes.extend_from_slice(&(name.len() as u32).to_be_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes
    }

    fn update(rects: &[(Rect, i32, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = vec![0u8, 0];
        bytes.extend_from_slice(&(rects.len() as u16).to_be_bytes());
        for (rect, encoding, body) in rects {
            for value in [rect.x, rect.y, rect.width, rect.height] {
                bytes.extend_from_slice(&value.to_be_bytes());
            }
            bytes.extend_from_slice(&encoding.to_be_bytes());
            bytes.extend_from_slice(body);
        }
        bytes
    }

    fn rect(x: u16, y: u16, width: u16, height: u16) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn pixel(screen: &Screen, x: usize, y: usize) -> [u8; 4] {
        let at = screen.offset(x, y);
        screen.rgba[at..at + 4].try_into().unwrap()
    }

    /// One zlib stream for a whole connection, as the server keeps it.
    struct Packer(Compress);

    impl Packer {
        fn new() -> Self {
            Self(Compress::new(Compression::default(), true))
        }

        fn pack(&mut self, tiles: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(tiles.len() + 1024);
            self.0
                .compress_vec(tiles, &mut out, FlushCompress::Sync)
                .unwrap();
            let mut body = (out.len() as u32).to_be_bytes().to_vec();
            body.extend_from_slice(&out);
            body
        }
    }

    #[test]
    fn the_handshake_asks_for_our_pixels_our_encodings_and_the_whole_picture() {
        let mut from_server = Cursor::new(server_hello(800, 600, "QEMU (target)"));
        let mut to_server = Vec::new();
        let hello = handshake(&mut from_server, &mut to_server).unwrap();
        assert_eq!(
            hello,
            Hello {
                width: 800,
                height: 600,
                name: "QEMU (target)".to_string()
            }
        );
        let mut expected = b"RFB 003.008\n".to_vec();
        expected.push(1); // no authentication
        expected.push(1); // shared
        expected.extend_from_slice(&[0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0]);
        expected.extend_from_slice(&[0, 0, 0]);
        expected.extend_from_slice(&[2, 0, 0, 6]);
        for encoding in [16i32, 1, 0, -223, -258, -261] {
            expected.extend_from_slice(&encoding.to_be_bytes());
        }
        expected.extend_from_slice(&[3, 0, 0, 0, 0, 0, 3, 32, 2, 88]);
        assert_eq!(to_server, expected);
    }

    #[test]
    fn a_server_that_wants_a_password_or_is_too_old_or_refuses_is_not_talked_to() {
        let mut wants_password = b"RFB 003.008\n".to_vec();
        wants_password.extend_from_slice(&[1, 2]);
        let error = handshake(&mut Cursor::new(wants_password), &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains("password"), "{error}");

        let old = b"RFB 003.003\n".to_vec();
        let error = handshake(&mut Cursor::new(old), &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains("older"), "{error}");

        let mut refuses = b"RFB 003.008\n".to_vec();
        refuses.push(0);
        refuses.extend_from_slice(&4u32.to_be_bytes());
        refuses.extend_from_slice(b"full");
        let error = handshake(&mut Cursor::new(refuses), &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains("full"), "{error}");

        let error =
            handshake(&mut Cursor::new(b"HTTP/1.1 200".to_vec()), &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains("does not speak"), "{error}");
    }

    #[test]
    fn raw_pixels_and_a_copy_land_where_they_are_sent() {
        let mut screen = Screen::new(8, 6).unwrap();
        let mut decoder = Decoder::new();
        // Two pixels: blue-green-red-unused as they come.
        let body = vec![10, 20, 30, 0, 40, 50, 60, 0];
        let bytes = update(&[(rect(1, 2, 2, 1), ENCODING_RAW, body)]);
        let change = decoder
            .message(&mut Cursor::new(bytes), &mut screen)
            .unwrap();
        assert!(change.update && !change.resized);
        assert_eq!(change.dirty, rect(1, 2, 2, 1));
        assert_eq!(pixel(&screen, 1, 2), [30, 20, 10, 255]);
        assert_eq!(pixel(&screen, 2, 2), [60, 50, 40, 255]);
        assert_eq!(pixel(&screen, 3, 2), [0, 0, 0, 255]);

        // Copy them two to the right and one down; then onto themselves,
        // shifted by one, which must not smear.
        let bytes = update(&[
            (rect(3, 3, 2, 1), ENCODING_COPY, vec![0, 1, 0, 2]),
            (rect(2, 2, 2, 1), ENCODING_COPY, vec![0, 1, 0, 2]),
        ]);
        let change = decoder
            .message(&mut Cursor::new(bytes), &mut screen)
            .unwrap();
        assert_eq!(change.dirty, rect(2, 2, 3, 2));
        assert_eq!(pixel(&screen, 3, 3), [30, 20, 10, 255]);
        assert_eq!(pixel(&screen, 4, 3), [60, 50, 40, 255]);
        assert_eq!(pixel(&screen, 2, 2), [30, 20, 10, 255]);
        assert_eq!(pixel(&screen, 3, 2), [60, 50, 40, 255]);
    }

    #[test]
    fn rows_copied_downwards_onto_themselves_keep_their_order() {
        let mut screen = Screen::new(2, 4).unwrap();
        for y in 0..4 {
            screen.put(0, y, y as u8 + 1, 0, 0);
        }
        // Rows 0..3 go to rows 1..4.
        let bytes = update(&[(rect(0, 1, 2, 3), ENCODING_COPY, vec![0, 0, 0, 0])]);
        Decoder::new()
            .message(&mut Cursor::new(bytes), &mut screen)
            .unwrap();
        let reds: Vec<u8> = (0..4).map(|y| pixel(&screen, 0, y)[0]).collect();
        assert_eq!(reds, [1, 1, 2, 3]);
    }

    #[test]
    fn every_kind_of_packed_tile_unpacks_and_the_stream_goes_on_between_rectangles() {
        let mut screen = Screen::new(70, 4).unwrap();
        let mut decoder = Decoder::new();
        let mut packer = Packer::new();

        // A rectangle 70 wide: one tile of 64 and one of 6.
        let mut tiles = vec![1u8, 3, 2, 1]; // solid: blue 3, green 2, red 1
        tiles.push(0); // raw, 6x4
        for index in 0..24u8 {
            tiles.extend_from_slice(&[index, 100, 200]);
        }
        let bytes = update(&[(rect(0, 0, 70, 4), ENCODING_ZRLE, packer.pack(&tiles))]);
        let change = decoder
            .message(&mut Cursor::new(bytes), &mut screen)
            .unwrap();
        assert_eq!(change.dirty, rect(0, 0, 70, 4));
        assert_eq!(pixel(&screen, 0, 0), [1, 2, 3, 255]);
        assert_eq!(pixel(&screen, 63, 3), [1, 2, 3, 255]);
        assert_eq!(pixel(&screen, 64, 0), [200, 100, 0, 255]);
        assert_eq!(pixel(&screen, 69, 3), [200, 100, 23, 255]);

        // The same stream, next rectangle: a palette of two, one bit each,
        // rows padded to a byte (5 wide, 2 high).
        let tiles = vec![
            2u8,
            0,
            0,
            255,
            255,
            0,
            0, // red, then blue
            0b1010_0000,
            0b0101_1000,
        ];
        let bytes = update(&[(rect(0, 0, 5, 2), ENCODING_ZRLE, packer.pack(&tiles))]);
        decoder
            .message(&mut Cursor::new(bytes), &mut screen)
            .unwrap();
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let row = |y| (0..5).map(|x| pixel(&screen, x, y)).collect::<Vec<_>>();
        assert_eq!(row(0), [blue, red, blue, red, red]);
        assert_eq!(row(1), [red, blue, red, blue, blue]);

        // A palette of three (two bits each) and of five (four bits each).
        let tiles = vec![
            3u8,
            1,
            1,
            1,
            2,
            2,
            2,
            3,
            3,
            3,             //
            0b00_01_10_00, //
            5,
            1,
            1,
            1,
            2,
            2,
            2,
            3,
            3,
            3,
            4,
            4,
            4,
            5,
            5,
            5, //
            0x04,
            0x30,
        ];
        let bytes = update(&[
            (rect(0, 0, 3, 1), ENCODING_ZRLE, packer.pack(&tiles[..11])),
            (rect(0, 1, 3, 1), ENCODING_ZRLE, packer.pack(&tiles[11..])),
        ]);
        decoder
            .message(&mut Cursor::new(bytes), &mut screen)
            .unwrap();
        assert_eq!(
            [
                pixel(&screen, 0, 0)[0],
                pixel(&screen, 1, 0)[0],
                pixel(&screen, 2, 0)[0]
            ],
            [1, 2, 3]
        );
        assert_eq!(
            [
                pixel(&screen, 0, 1)[0],
                pixel(&screen, 1, 1)[0],
                pixel(&screen, 2, 1)[0]
            ],
            [1, 5, 4]
        );

        // Runs: plain (a run of 256 needs two length bytes), and with a
        // palette (a single pixel, then a run).
        let mut tiles = vec![128u8, 9, 9, 9, 255, 0]; // 64x4 = 256 pixels of one colour
        tiles.extend_from_slice(&[130, 7, 7, 7, 8, 8, 8, 0, 129, 22]); // 6x4: one of the first, 23 of the second
        let bytes = update(&[(rect(0, 0, 70, 4), ENCODING_ZRLE, packer.pack(&tiles))]);
        decoder
            .message(&mut Cursor::new(bytes), &mut screen)
            .unwrap();
        assert_eq!(pixel(&screen, 63, 3), [9, 9, 9, 255]);
        assert_eq!(pixel(&screen, 64, 0), [7, 7, 7, 255]);
        assert_eq!(pixel(&screen, 65, 0), [8, 8, 8, 255]);
        assert_eq!(pixel(&screen, 69, 3), [8, 8, 8, 255]);
    }

    #[test]
    fn what_does_not_fit_or_is_damaged_ends_the_connection_and_never_writes_outside() {
        let mut screen = Screen::new(4, 4).unwrap();
        let mut decoder = Decoder::new();
        let outside = update(&[(rect(3, 3, 2, 1), ENCODING_RAW, vec![0; 8])]);
        assert!(decoder
            .message(&mut Cursor::new(outside), &mut screen)
            .is_err());
        let copy_from_outside = update(&[(rect(0, 0, 2, 2), ENCODING_COPY, vec![0, 3, 0, 3])]);
        assert!(decoder
            .message(&mut Cursor::new(copy_from_outside), &mut screen)
            .is_err());
        let unknown = update(&[(rect(0, 0, 1, 1), 5, vec![])]);
        assert!(decoder
            .message(&mut Cursor::new(unknown), &mut screen)
            .is_err());

        // A run that goes past its tile; a colour that is not in the
        // palette; a tile cut short; bytes that are no zlib stream.
        for tiles in [
            vec![128u8, 1, 1, 1, 200],
            vec![130u8, 1, 1, 1, 2, 2, 2, 5],
            vec![0u8, 1, 1, 1],
        ] {
            let mut decoder = Decoder::new();
            let mut packer_for_one = Packer::new();
            let bytes = update(&[(rect(0, 0, 4, 4), ENCODING_ZRLE, packer_for_one.pack(&tiles))]);
            assert!(
                decoder
                    .message(&mut Cursor::new(bytes), &mut screen)
                    .is_err(),
                "{tiles:?}"
            );
        }
        let mut body = 4u32.to_be_bytes().to_vec();
        body.extend_from_slice(&[1, 2, 3, 4]);
        let bytes = update(&[(rect(0, 0, 4, 4), ENCODING_ZRLE, body)]);
        assert!(Decoder::new()
            .message(&mut Cursor::new(bytes), &mut screen)
            .is_err());
        assert!(Screen::new(0, 10).is_err());
        assert!(Screen::new(SIDE_MAX + 1, 10).is_err());
        let unknown_message = vec![9u8];
        assert!(Decoder::new()
            .message(&mut Cursor::new(unknown_message), &mut screen)
            .is_err());
    }

    #[test]
    fn a_new_size_starts_the_picture_over_and_the_side_notes_are_read_past() {
        let mut screen = Screen::new(4, 4).unwrap();
        screen.put(0, 0, 9, 9, 9);
        let mut decoder = Decoder::new();
        assert!(!decoder.keys_by_position);
        let bytes = update(&[
            (rect(0, 0, 0, 0), ENCODING_EXT_KEY, vec![]),
            (rect(0, 0, 0, 0), ENCODING_LED_STATE, vec![2]),
            (rect(0, 0, 6, 3), ENCODING_DESKTOP_SIZE, vec![]),
            (rect(5, 2, 1, 1), ENCODING_RAW, vec![1, 2, 3, 0]),
        ]);
        let change = decoder
            .message(&mut Cursor::new(bytes), &mut screen)
            .unwrap();
        assert!(decoder.keys_by_position);
        assert!(change.resized);
        assert_eq!((screen.width, screen.height), (6, 3));
        assert_eq!(change.dirty, rect(0, 0, 6, 3));
        assert_eq!(pixel(&screen, 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&screen, 5, 2), [3, 2, 1, 255]);

        // A bell, a clipboard and a colour map change nothing.
        let mut bytes = vec![2u8];
        bytes.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0, 2, b'h', b'i']);
        bytes.extend_from_slice(&[1, 0, 0, 0, 0, 1, 1, 2, 3, 4, 5, 6]);
        let mut reader = Cursor::new(bytes);
        for _ in 0..3 {
            let change = decoder.message(&mut reader, &mut screen).unwrap();
            assert_eq!(change, Change::default());
        }
        assert_eq!(reader.position() as usize, reader.get_ref().len());
    }

    #[test]
    fn keys_go_by_position_and_the_pointer_by_pixel() {
        assert_eq!(key_position("KeyA"), Some(0x1e));
        assert_eq!(key_position("KeyQ"), Some(0x10));
        assert_eq!(key_position("KeyZ"), Some(0x2c));
        assert_eq!(key_position("Digit1"), Some(0x02));
        assert_eq!(key_position("Digit0"), Some(0x0b));
        assert_eq!(key_position("F1"), Some(0x3b));
        assert_eq!(key_position("F10"), Some(0x44));
        assert_eq!(key_position("F12"), Some(0x58));
        assert_eq!(key_position("ShiftLeft"), Some(0x2a));
        assert_eq!(key_position("ArrowUp"), Some(0xc8));
        assert_eq!(key_position("Delete"), Some(0xd3));
        assert_eq!(key_position("NumpadEnter"), Some(0x9c));
        assert_eq!(key_position("Numpad5"), Some(0x4c));
        // The command keys are this computer's; what is no key is none.
        for not_sent in [
            "MetaLeft",
            "MetaRight",
            "Keyä",
            "KeyAB",
            "Digit",
            "F13",
            "F",
            "",
            "Fn",
        ] {
            assert_eq!(key_position(not_sent), None, "{not_sent}");
        }
        assert_eq!(
            key_message(0xc8, true),
            [255, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0xc8]
        );
        assert_eq!(key_message(0x1e, false)[3], 0);
        assert_eq!(
            pointer_message(BUTTON_LEFT | BUTTON_RIGHT, 799, 599),
            [5, 5, 3, 31, 2, 87]
        );
    }

    #[test]
    fn rectangles_join_into_the_smallest_that_holds_both() {
        let none = Rect::default();
        assert_eq!(none.with(&rect(1, 2, 3, 4)), rect(1, 2, 3, 4));
        assert_eq!(rect(1, 2, 3, 4).with(&none), rect(1, 2, 3, 4));
        assert_eq!(
            rect(10, 10, 5, 5).with(&rect(0, 12, 2, 10)),
            rect(0, 10, 15, 12)
        );
        let screen = Screen::new(4, 2).unwrap();
        assert_eq!(screen.cut(&rect(1, 0, 2, 2)).len(), 16);
        assert_eq!(screen.cut(&rect(3, 0, 2, 2)).len(), 0);
    }
}
