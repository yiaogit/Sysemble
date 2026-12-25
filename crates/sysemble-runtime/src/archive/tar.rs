//! As much of tar as the archives need: plain files, and GNU sparse files in
//! format 1.0 (a pax header, then the map of the data, then the data).

use std::io::{self, Read, Write};

pub const BLOCK: usize = 512;
pub const FILE: u8 = b'0';
const PAX: u8 = b'x';
const SPARSE_DIR: &str = "GNUSparseFile.0/";
/// The largest length eleven octal digits can say.
const OCTAL_MAX: u64 = 0o77_777_777_777;
/// The pax records of a sparse file are far shorter than this.
const PAX_MAX_BYTES: u64 = 4096;

/// A header, checked for being one.
#[derive(Debug)]
pub struct Header {
    pub kind: u8,
    pub path: String,
    /// Bytes that follow, padding not counted.
    pub size: u64,
    /// The unpacked length, when the member is sparse.
    pub real_size: Option<u64>,
}

/// Something read, or what is wrong with it.
type Read1<T> = io::Result<Result<T, String>>;

fn checksum(block: &[u8; BLOCK]) -> u64 {
    block
        .iter()
        .enumerate()
        .map(|(at, byte)| {
            if (148..156).contains(&at) {
                u64::from(b' ')
            } else {
                u64::from(*byte)
            }
        })
        .sum()
}

pub fn write_header(out: &mut impl Write, kind: u8, path: &str, size: u64) -> io::Result<()> {
    let mut block = [0u8; BLOCK];
    if path.len() > 100 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a member's path is too long",
        ));
    }
    block[..path.len()].copy_from_slice(path.as_bytes());
    block[100..108].copy_from_slice(b"0000644\0");
    block[108..116].copy_from_slice(b"0000000\0");
    block[116..124].copy_from_slice(b"0000000\0");
    if size <= OCTAL_MAX {
        block[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
    } else {
        // Base 256: the first bit set, the number at the end.
        block[124] = 0x80;
        block[128..136].copy_from_slice(&size.to_be_bytes());
    }
    block[136..148].copy_from_slice(b"00000000000\0");
    block[156] = kind;
    block[257..265].copy_from_slice(b"ustar\x0000");
    let sum = checksum(&block);
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    out.write_all(&block)
}

/// Fill up to the next block after `size` bytes.
pub fn pad(out: &mut impl Write, size: u64) -> io::Result<()> {
    let over = (size % BLOCK as u64) as usize;
    if over > 0 {
        out.write_all(&[0u8; BLOCK][over..])?;
    }
    Ok(())
}

/// `<length> <key>=<value>\n`, where the length counts itself.
fn pax_record(key: &str, value: &str) -> String {
    let rest = key.len() + value.len() + 3;
    let mut length = rest + 1;
    while length != rest + length.to_string().len() {
        length = rest + length.to_string().len();
    }
    format!("{length} {key}={value}\n")
}

/// The two headers of a sparse file: `size` bytes (map and data) follow.
pub fn write_sparse_header(
    out: &mut impl Write,
    path: &str,
    real_size: u64,
    size: u64,
) -> io::Result<()> {
    let records = [
        pax_record("GNU.sparse.major", "1"),
        pax_record("GNU.sparse.minor", "0"),
        pax_record("GNU.sparse.name", path),
        pax_record("GNU.sparse.realsize", &real_size.to_string()),
    ]
    .concat();
    write_header(out, PAX, "PaxHeaders/sparse", records.len() as u64)?;
    out.write_all(records.as_bytes())?;
    pad(out, records.len() as u64)?;
    write_header(out, FILE, &format!("{SPARSE_DIR}{path}"), size)
}

/// The map before a sparse file's data, padded to a block. A file that ends
/// in a hole has an empty stretch at its end.
pub fn sparse_map(stretches: &[(u64, u64)], real_size: u64) -> Vec<u8> {
    let ends_in_a_hole = stretches
        .last()
        .is_none_or(|(start, length)| start + length < real_size);
    let count = stretches.len() + usize::from(ends_in_a_hole);
    let mut map = format!("{count}\n");
    for (start, length) in stretches {
        map.push_str(&format!("{start}\n{length}\n"));
    }
    if ends_in_a_hole {
        map.push_str(&format!("{real_size}\n0\n"));
    }
    let mut map = map.into_bytes();
    map.resize(map.len().div_ceil(BLOCK) * BLOCK, 0);
    map
}

fn number(field: &[u8]) -> Option<u64> {
    if field[0] & 0x80 != 0 {
        let (high, low) = field.split_at(field.len() - 8);
        if high[0] != 0x80 || high[1..].iter().any(|byte| *byte != 0) {
            return None;
        }
        return Some(u64::from_be_bytes(low.try_into().ok()?));
    }
    let text = std::str::from_utf8(field).ok()?;
    let text = text.trim_matches(['\0', ' ']);
    if text.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(text, 8).ok()
}

/// The next header as it stands; `None` at the end of the archive.
pub fn read_header(input: &mut impl Read) -> Read1<Option<Header>> {
    let mut block = [0u8; BLOCK];
    input.read_exact(&mut block)?;
    if block.iter().all(|byte| *byte == 0) {
        input.read_exact(&mut block)?;
        return Ok(if block.iter().all(|byte| *byte == 0) {
            Ok(None)
        } else {
            Err("the archive's end is damaged".to_string())
        });
    }
    if number(&block[148..156]) != Some(checksum(&block)) {
        return Ok(Err(
            "a member's header is damaged, or this is not such an archive".to_string(),
        ));
    }
    // A path in two parts (the ustar prefix) is never written.
    let name = &block[..100];
    let end = name.iter().position(|byte| *byte == 0).unwrap_or(100);
    let (Ok(path), Some(size)) = (std::str::from_utf8(&name[..end]), number(&block[124..136]))
    else {
        return Ok(Err("a member's header cannot be read".to_string()));
    };
    if block[345..500].iter().any(|byte| *byte != 0) {
        return Ok(Err(format!(
            "`{path}` has a path such an archive does not have"
        )));
    }
    Ok(Ok(Some(Header {
        kind: if block[156] == 0 { FILE } else { block[156] },
        path: path.to_string(),
        size,
        real_size: None,
    })))
}

pub fn skip_padding(input: &mut impl Read, size: u64) -> io::Result<()> {
    let over = (size % BLOCK as u64) as usize;
    if over > 0 {
        input.read_exact(&mut [0u8; BLOCK][over..])?;
    }
    Ok(())
}

fn pax_value<'a>(records: &'a str, key: &str) -> Option<&'a str> {
    records
        .lines()
        .filter_map(|line| line.split_once(' ')?.1.split_once('='))
        .find(|(name, _)| *name == key)
        .map(|(_, value)| value)
}

/// The next file, plain or sparse; `None` at the end of the archive.
/// Anything else a tar can hold (links, directories, devices) is refused.
pub fn read_member(input: &mut impl Read) -> Read1<Option<Header>> {
    let header = match read_header(input)? {
        Ok(Some(header)) => header,
        other => return Ok(other),
    };
    match header.kind {
        FILE => Ok(Ok(Some(header))),
        PAX if header.size <= PAX_MAX_BYTES => {
            let mut records = vec![0u8; header.size as usize];
            input.read_exact(&mut records)?;
            skip_padding(input, header.size)?;
            let records = String::from_utf8(records).unwrap_or_default();
            let (Some("1"), Some("0"), Some(path), Some(real_size)) = (
                pax_value(&records, "GNU.sparse.major"),
                pax_value(&records, "GNU.sparse.minor"),
                pax_value(&records, "GNU.sparse.name"),
                pax_value(&records, "GNU.sparse.realsize").and_then(|text| text.parse().ok()),
            ) else {
                return Ok(Err(
                    "an extended header is not that of a sparse file".to_string()
                ));
            };
            let file = match read_header(input)? {
                Ok(Some(file)) => file,
                Ok(None) => return Ok(Err("a sparse file is missing".to_string())),
                Err(what) => return Ok(Err(what)),
            };
            if file.kind != FILE || file.path != format!("{SPARSE_DIR}{path}") {
                return Ok(Err(format!("`{path}` is not after its own header")));
            }
            Ok(Ok(Some(Header {
                path: path.to_string(),
                real_size: Some(real_size),
                ..file
            })))
        }
        _ => Ok(Err(format!(
            "`{}` is not a plain file, and such an archive holds nothing else",
            header.path
        ))),
    }
}

/// Read a sparse file's map: the stretches of data in it, and how many bytes
/// the map took. At most `limit` bytes are read for it.
#[allow(clippy::type_complexity)]
pub fn read_sparse_map(
    input: &mut impl Read,
    limit: u64,
    real_size: u64,
) -> Read1<(Vec<(u64, u64)>, u64)> {
    let mut block = [0u8; BLOCK];
    let mut at = BLOCK;
    let mut taken = 0u64;
    let mut next = |input: &mut dyn Read| -> Read1<u64> {
        let mut value: Option<u64> = None;
        loop {
            if at == BLOCK {
                if taken + BLOCK as u64 > limit {
                    return Ok(Err("its map does not end".to_string()));
                }
                input.read_exact(&mut block)?;
                taken += BLOCK as u64;
                at = 0;
            }
            let byte = block[at];
            at += 1;
            match (byte, value) {
                (b'\n', Some(value)) => return Ok(Ok(value)),
                (b'0'..=b'9', so_far) => {
                    value = so_far
                        .unwrap_or(0)
                        .checked_mul(10)
                        .and_then(|value| value.checked_add(u64::from(byte - b'0')));
                    if value.is_none() {
                        return Ok(Err("its map has a number too large".to_string()));
                    }
                }
                _ => return Ok(Err("its map is damaged".to_string())),
            }
        }
    };
    let mut stretches = Vec::new();
    let count = match next(input)? {
        Ok(count) => count,
        Err(what) => return Ok(Err(what)),
    };
    if count > super::STRETCHES_MAX as u64 + 1 {
        return Ok(Err("it is in too many pieces".to_string()));
    }
    let mut end = 0u64;
    for _ in 0..count {
        let (start, length) = match (next(input)?, next(input)?) {
            (Ok(start), Ok(length)) => (start, length),
            (Err(what), _) | (_, Err(what)) => return Ok(Err(what)),
        };
        let stop = start.saturating_add(length);
        if start < end || stop > real_size {
            return Ok(Err("its map leads out of the file".to_string()));
        }
        end = stop;
        stretches.push((start, length));
    }
    Ok(Ok((stretches, taken)))
}
