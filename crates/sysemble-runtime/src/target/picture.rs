//! Pictures: reading a frame, cutting a region out of it, enlarging it and
//! writing it again (design 0009 §2 and §5).
//!
//! A frame is bytes that came back from inside a workspace, so it is
//! untrusted: the size it claims is checked before anything is allocated
//! for it, and a frame that cannot be read is an error, never a crash.

use std::io::Cursor;

/// The longest side of a frame that is read at all. Screens of emulated
/// machines are far smaller; a frame that claims more is not a screen.
pub const MAX_FRAME_SIDE: u32 = 4096;

/// The longest side of a picture this module produces.
pub const MAX_RESULT_SIDE: u32 = 8192;

/// The most pixels of a picture this module produces: what its pixels may
/// take in memory (three bytes each) before it is written as a PNG. Four
/// times a 1920×1200 screen in each direction still fits.
pub const MAX_RESULT_PIXELS: u64 = 128 * 1024 * 1024 / 3;

/// What the decoder may allocate for one frame: the pixels of the largest
/// frame with a fourth channel, and room for its own buffers.
const DECODE_LIMIT_BYTES: usize = 96 * 1024 * 1024;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Why bytes could not be read as a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PictureError {
    /// Not a PNG, or one that is cut short or damaged.
    Unreadable(String),
    /// A PNG that claims a size no screen has.
    TooLarge { width: u32, height: u32 },
}

impl std::fmt::Display for PictureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PictureError::Unreadable(why) => write!(f, "the frame cannot be read: {why}"),
            PictureError::TooLarge { width, height } => write!(
                f,
                "the frame claims to be {width}x{height}; no side may exceed {MAX_FRAME_SIDE}"
            ),
        }
    }
}

/// A picture: rows of pixels from the top, three bytes a pixel (red, green,
/// blue).
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

/// The width and height a PNG's header claims, without reading further.
pub fn claimed_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || png[..8] != SIGNATURE || &png[12..16] != b"IHDR" {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    Some((number(16), number(20)))
}

impl Picture {
    /// A picture from its pixels. `None` unless there are exactly
    /// `width * height` of them and neither side is zero.
    pub fn from_rgb(width: u32, height: u32, rgb: Vec<u8>) -> Option<Picture> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(3)?;
        (width > 0 && height > 0 && rgb.len() == expected).then_some(Picture { width, height, rgb })
    }

    /// Read a frame.
    pub fn decode(png: &[u8]) -> Result<Picture, PictureError> {
        let (width, height) = claimed_size(png)
            .ok_or_else(|| PictureError::Unreadable("it is not a PNG".to_string()))?;
        if width == 0 || height == 0 {
            return Err(PictureError::Unreadable(
                "it claims to have no pixels".to_string(),
            ));
        }
        if width > MAX_FRAME_SIDE || height > MAX_FRAME_SIDE {
            return Err(PictureError::TooLarge { width, height });
        }
        let unreadable = |error: png::DecodingError| PictureError::Unreadable(error.to_string());
        let mut decoder = png::Decoder::new_with_limits(
            Cursor::new(png),
            png::Limits {
                bytes: DECODE_LIMIT_BYTES,
            },
        );
        // Palettes and narrow or wide samples all become eight bits a
        // channel, so four layouts are left to handle below.
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(unreadable)?;
        let size = reader
            .output_buffer_size()
            .filter(|size| *size <= DECODE_LIMIT_BYTES)
            .ok_or(PictureError::TooLarge { width, height })?;
        let mut buffer = vec![0_u8; size];
        let frame = reader.next_frame(&mut buffer).map_err(unreadable)?;
        if frame.width != width || frame.height != height {
            return Err(PictureError::Unreadable(
                "its header and its pixels disagree".to_string(),
            ));
        }
        let channels = match (frame.color_type, frame.bit_depth) {
            (png::ColorType::Grayscale, png::BitDepth::Eight) => 1,
            (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => 2,
            (png::ColorType::Rgb, png::BitDepth::Eight) => 3,
            (png::ColorType::Rgba, png::BitDepth::Eight) => 4,
            (color, depth) => {
                return Err(PictureError::Unreadable(format!(
                    "pixels of an unexpected kind ({color:?}, {depth:?})"
                )))
            }
        };
        let pixels = width as usize * height as usize;
        let data = buffer.get(..pixels * channels).ok_or_else(|| {
            PictureError::Unreadable("it has fewer pixels than it claims".to_string())
        })?;
        let mut rgb = Vec::with_capacity(pixels * 3);
        for pixel in data.chunks_exact(channels) {
            match channels {
                // Grey, with or without transparency. Transparency means
                // nothing on a screen and is dropped.
                1 | 2 => rgb.extend_from_slice(&[pixel[0], pixel[0], pixel[0]]),
                _ => rgb.extend_from_slice(&pixel[..3]),
            }
        }
        Ok(Picture { width, height, rgb })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The pixel in column `x` of row `y`. `None` outside the picture.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 3]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = (y as usize * self.width as usize + x as usize) * 3;
        Some([self.rgb[at], self.rgb[at + 1], self.rgb[at + 2]])
    }

    /// The rectangle `width`×`height` whose top left corner is `(x, y)`.
    /// `None` when it is empty or does not lie inside the picture.
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Option<Picture> {
        let right = x.checked_add(width)?;
        let bottom = y.checked_add(height)?;
        if width == 0 || height == 0 || right > self.width || bottom > self.height {
            return None;
        }
        let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
        for row in y..bottom {
            let start = (row as usize * self.width as usize + x as usize) * 3;
            rgb.extend_from_slice(&self.rgb[start..start + width as usize * 3]);
        }
        Some(Picture { width, height, rgb })
    }

    /// The picture `factor` times as wide and as high, every pixel repeated:
    /// pixel `(i, j)` of the result is pixel `(i / factor, j / factor)` of
    /// this one. `None` when `factor` is zero, a side of the result would
    /// exceed [`MAX_RESULT_SIDE`], or the result would have more than
    /// [`MAX_RESULT_PIXELS`] pixels — decided before anything is allocated.
    pub fn enlarge(&self, factor: u32) -> Option<Picture> {
        let width = self.width.checked_mul(factor)?;
        let height = self.height.checked_mul(factor)?;
        if factor == 0
            || width > MAX_RESULT_SIDE
            || height > MAX_RESULT_SIDE
            || u64::from(width) * u64::from(height) > MAX_RESULT_PIXELS
        {
            return None;
        }
        if factor == 1 {
            return Some(self.clone());
        }
        let factor = factor as usize;
        let source_row = self.width as usize * 3;
        let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
        let mut wide = Vec::with_capacity(width as usize * 3);
        for row in self.rgb.chunks_exact(source_row) {
            wide.clear();
            for pixel in row.as_chunks::<3>().0 {
                for _ in 0..factor {
                    wide.extend_from_slice(pixel);
                }
            }
            for _ in 0..factor {
                rgb.extend_from_slice(&wide);
            }
        }
        Some(Picture { width, height, rgb })
    }

    /// The picture as a PNG.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            // Writing into memory: the only failures are sizes that do not
            // match, and the constructors rule those out.
            let mut writer = encoder
                .write_header()
                .expect("writing a PNG header into memory");
            writer
                .write_image_data(&self.rgb)
                .expect("writing PNG pixels into memory");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    /// A picture in which every pixel says where it is.
    fn numbered(width: u32, height: u32) -> Picture {
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgb.extend_from_slice(&[x as u8, y as u8, (x ^ y) as u8]);
            }
        }
        Picture::from_rgb(width, height, rgb).expect("picture")
    }

    fn fixture(text: &str) -> Vec<u8> {
        let joined: String = text.split_whitespace().collect();
        base64::engine::general_purpose::STANDARD
            .decode(joined)
            .expect("fixture is base64")
    }

    /// A PNG of the given kind, written with the library directly.
    fn png_of(
        width: u32,
        height: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        palette: Option<&[u8]>,
        data: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if let Some(palette) = palette {
                encoder.set_palette(palette.to_vec());
            }
            let mut writer = encoder.write_header().expect("header");
            writer.write_image_data(data).expect("data");
        }
        out
    }

    #[test]
    fn what_is_written_reads_back_pixel_for_pixel() {
        let picture = numbered(37, 23);
        let png = picture.encode();
        assert_eq!(claimed_size(&png), Some((37, 23)));
        assert_eq!(Picture::decode(&png).expect("decode"), picture);
    }

    #[test]
    fn real_frames_from_an_emulator_are_read() {
        // Legacy firmware, a system at its login prompt: text mode.
        let bios = fixture(include_str!(
            "../../tests/fixtures/frame-bios-login-720x400.png.b64"
        ));
        let picture = Picture::decode(&bios).expect("bios frame");
        assert_eq!((picture.width(), picture.height()), (720, 400));
        // UEFI, the same prompt: a graphical console.
        let uefi = fixture(include_str!(
            "../../tests/fixtures/frame-uefi-login-800x600.png.b64"
        ));
        let picture = Picture::decode(&uefi).expect("uefi frame");
        assert_eq!((picture.width(), picture.height()), (800, 600));
        // Mostly black, with some text that is not.
        let lit = (0..800)
            .flat_map(|x| (0..600).map(move |y| (x, y)))
            .filter(|&(x, y)| picture.pixel(x, y) != Some([0, 0, 0]))
            .count();
        assert!(lit > 200 && lit < 800 * 600 / 20, "{lit} lit pixels");
        // The bottom right corner is empty.
        assert_eq!(picture.pixel(799, 599), Some([0, 0, 0]));
    }

    #[test]
    fn every_kind_of_png_becomes_the_same_three_bytes_a_pixel() {
        // 2x1: a dark pixel, then a light one.
        let grey = png_of(
            2,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &[10, 200],
        );
        let grey_alpha = png_of(
            2,
            1,
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Eight,
            None,
            &[10, 0, 200, 255],
        );
        let rgba = png_of(
            2,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &[10, 10, 10, 7, 200, 200, 200, 255],
        );
        let wide = png_of(
            2,
            1,
            png::ColorType::Rgb,
            png::BitDepth::Sixteen,
            None,
            &[10, 99, 10, 99, 10, 99, 200, 1, 200, 1, 200, 1],
        );
        let palette = png_of(
            2,
            1,
            png::ColorType::Indexed,
            png::BitDepth::Eight,
            Some(&[200, 200, 200, 10, 10, 10]),
            &[1, 0],
        );
        let one_bit = png_of(
            8,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::One,
            None,
            &[0b1000_0001],
        );
        for (name, png) in [
            ("grey", grey),
            ("grey with alpha", grey_alpha),
            ("rgba", rgba),
            ("sixteen bits", wide),
            ("palette", palette),
        ] {
            let picture = Picture::decode(&png).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(picture.pixel(0, 0), Some([10, 10, 10]), "{name}");
            assert_eq!(picture.pixel(1, 0), Some([200, 200, 200]), "{name}");
        }
        let picture = Picture::decode(&one_bit).expect("one bit");
        assert_eq!(picture.pixel(0, 0), Some([255, 255, 255]));
        assert_eq!(picture.pixel(1, 0), Some([0, 0, 0]));
        assert_eq!(picture.pixel(7, 0), Some([255, 255, 255]));
    }

    #[test]
    fn cut_then_enlarged_every_pixel_is_the_one_the_rule_names() {
        // The rule of acceptance item 13: pixel (i, j) of the result is
        // pixel (i / factor, j / factor) of the region.
        let frame = numbered(40, 30);
        let (x, y, width, height) = (7, 5, 11, 9);
        let region = frame.crop(x, y, width, height).expect("crop");
        assert_eq!((region.width(), region.height()), (width, height));
        for factor in 1..=4 {
            let result = region.enlarge(factor).expect("enlarge");
            assert_eq!(
                (result.width(), result.height()),
                (width * factor, height * factor)
            );
            for j in 0..result.height() {
                for i in 0..result.width() {
                    assert_eq!(
                        result.pixel(i, j),
                        frame.pixel(x + i / factor, y + j / factor),
                        "factor {factor}, pixel ({i}, {j})"
                    );
                }
            }
            // And it survives being written and read.
            assert_eq!(Picture::decode(&result.encode()).expect("decode"), result);
        }
    }

    #[test]
    fn the_whole_frame_is_a_region_and_so_is_one_pixel() {
        let frame = numbered(6, 4);
        assert_eq!(frame.crop(0, 0, 6, 4).expect("whole"), frame);
        let corner = frame.crop(5, 3, 1, 1).expect("corner");
        assert_eq!(corner.pixel(0, 0), frame.pixel(5, 3));
        assert_eq!(corner.pixel(1, 0), None);
    }

    #[test]
    fn a_region_that_is_empty_or_reaches_outside_is_refused() {
        let frame = numbered(6, 4);
        for (x, y, width, height) in [
            (0, 0, 0, 4),
            (0, 0, 6, 0),
            (0, 0, 7, 4),
            (0, 0, 6, 5),
            (6, 0, 1, 1),
            (0, 4, 1, 1),
            (5, 3, 2, 1),
            (u32::MAX, 0, 2, 1),
            (0, u32::MAX, 1, 2),
            (1, 1, u32::MAX, 1),
        ] {
            assert!(
                frame.crop(x, y, width, height).is_none(),
                "{x},{y},{width},{height}"
            );
        }
    }

    #[test]
    fn a_result_longer_than_the_limit_on_a_side_is_refused() {
        // 1280x800 four times over is inside the limit …
        let screen = Picture::from_rgb(1280, 2, vec![0; 1280 * 2 * 3]).expect("picture");
        assert_eq!(screen.enlarge(4).expect("enlarge").width(), 5120);
        // … 2049 four times over is one pixel past it, either way round.
        let wide = Picture::from_rgb(2049, 1, vec![0; 2049 * 3]).expect("picture");
        assert!(wide.enlarge(4).is_none());
        assert_eq!(wide.enlarge(3).expect("enlarge").width(), 6147);
        let tall = Picture::from_rgb(1, 2049, vec![0; 2049 * 3]).expect("picture");
        assert!(tall.enlarge(4).is_none());
        assert!(tall.enlarge(0).is_none());
        assert!(tall.enlarge(u32::MAX).is_none());
        // Both sides inside the limit, but too many pixels together: this
        // would be 8192x8192, 201 MiB of pixels. Refused without allocating.
        let square = Picture::from_rgb(2048, 2048, vec![0; 2048 * 2048 * 3]).expect("picture");
        assert!(square.enlarge(4).is_none());
        assert_eq!(square.enlarge(3).expect("enlarge").width(), 6144);
        // A large real screen four times over still fits.
        assert!(u64::from(1920_u32 * 4) * u64::from(1200_u32 * 4) <= MAX_RESULT_PIXELS);
    }

    #[test]
    fn pixels_that_do_not_fill_the_size_are_not_a_picture() {
        assert!(Picture::from_rgb(2, 2, vec![0; 11]).is_none());
        assert!(Picture::from_rgb(2, 2, vec![0; 13]).is_none());
        assert!(Picture::from_rgb(0, 2, Vec::new()).is_none());
        assert!(Picture::from_rgb(2, 0, Vec::new()).is_none());
        assert!(Picture::from_rgb(u32::MAX, u32::MAX, Vec::new()).is_none());
    }

    #[test]
    fn bytes_that_are_not_a_frame_are_an_error_and_never_a_crash() {
        let good = numbered(9, 7).encode();
        let not_frames: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"not a picture at all".to_vec(),
            good[..8].to_vec(),
            good[..30].to_vec(),
            good[..good.len() - 13].to_vec(),
            // The right start, then nonsense.
            [&good[..33], &[0xaa_u8; 64][..]].concat(),
            // A JPEG's first bytes.
            vec![0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F'],
        ];
        for bytes in not_frames {
            assert!(
                matches!(Picture::decode(&bytes), Err(PictureError::Unreadable(_))),
                "{} bytes",
                bytes.len()
            );
        }
        // Every single byte damaged in turn: an error or a picture of the
        // same size, never anything else.
        for at in 0..good.len() {
            let mut damaged = good.clone();
            damaged[at] ^= 0x55;
            if let Ok(picture) = Picture::decode(&damaged) {
                assert_eq!((picture.width(), picture.height()), (9, 7), "byte {at}");
            }
        }
    }

    #[test]
    fn a_frame_that_claims_an_impossible_size_is_refused_before_it_is_read() {
        // A valid PNG whose header is then made to claim more. Nothing of
        // that size is ever allocated: this returns at once.
        let mut png = numbered(4, 4).encode();
        png[16..20].copy_from_slice(&60_000_u32.to_be_bytes());
        png[20..24].copy_from_slice(&60_000_u32.to_be_bytes());
        assert_eq!(
            Picture::decode(&png),
            Err(PictureError::TooLarge {
                width: 60_000,
                height: 60_000
            })
        );
        // One past the limit on one side only.
        let mut png = numbered(4, 4).encode();
        png[16..20].copy_from_slice(&(MAX_FRAME_SIDE + 1).to_be_bytes());
        assert!(matches!(
            Picture::decode(&png),
            Err(PictureError::TooLarge { .. })
        ));
        // No pixels at all.
        let mut png = numbered(4, 4).encode();
        png[20..24].copy_from_slice(&0_u32.to_be_bytes());
        assert!(matches!(
            Picture::decode(&png),
            Err(PictureError::Unreadable(_))
        ));
        // The limit itself is a size that is read (the header alone is
        // looked at here).
        assert_eq!(
            claimed_size(&{
                let mut png = numbered(4, 4).encode();
                png[16..20].copy_from_slice(&MAX_FRAME_SIDE.to_be_bytes());
                png
            }),
            Some((MAX_FRAME_SIDE, 4))
        );
    }
}
