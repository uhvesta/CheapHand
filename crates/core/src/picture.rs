//! What a file has to be for a model to take it as a picture. One that isn't would stay in the
//! conversation, and the provider would refuse every request from then on.

use std::fs;
use std::path::Path;

/// Most bytes of a picture that a message names.
pub(crate) const MOST_SENT: u64 = 20 << 20;
/// The most pixels that a picture may be wide or high.
const MOST_PIXELS: u32 = 8_000;

/// The picture in a file, and its type. Otherwise why no model would take it, as what follows its
/// name.
pub(crate) fn read_picture(path: &Path, most: u64) -> Result<(Vec<u8>, &'static str), String> {
    let gone = |e| format!("can't be read: {e}");
    let about = fs::metadata(path).map_err(gone)?;
    if !about.is_file() {
        return Err("is no ordinary file".to_owned());
    }
    if about.len() > most {
        return Err(format!("is larger than {} MB", most >> 20));
    }
    let bytes = fs::read(path).map_err(gone)?;
    let (kind, size) = kind_of(&bytes).ok_or("is no picture that a model can read")?;
    let (w, h) = size.ok_or("is damaged or not whole")?;
    if w.max(h) > MOST_PIXELS {
        return Err(format!(
            "is {w} × {h} pixels, and a model takes {MOST_PIXELS} at most"
        ));
    }
    Ok((bytes, kind))
}

fn be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn short(b: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?).into())
}

fn le(b: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?).into())
}

type Size = Option<(u32, u32)>;

/// What it is by its bytes, whatever its name says, and how large, if all of it is there.
fn kind_of(b: &[u8]) -> Option<(&'static str, Size)> {
    let some = |(w, h): &(u32, u32)| *w > 0 && *h > 0;
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", png(b).filter(some)))
    } else if b.starts_with(b"\xff\xd8\xff") {
        Some(("image/jpeg", jpeg(b).filter(some)))
    } else if b.starts_with(b"GIF8") {
        Some(("image/gif", le(b, 6).zip(le(b, 8)).filter(some)))
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some(("image/webp", webp(b).filter(some)))
    } else {
        None
    }
}

fn png(b: &[u8]) -> Size {
    let mut at = 8;
    while b.get(at + 4..at + 8)? != b"IEND" {
        at = at.checked_add(12)?.checked_add(be(b, at)? as usize)?;
    }
    be(b, 16).zip(be(b, 20))
}

fn jpeg(b: &[u8]) -> Size {
    let mut at = 2;
    let size = loop {
        let (mark, kind) = (*b.get(at)?, *b.get(at + 1)?);
        match kind {
            _ if mark != 0xff => return None,
            // Any number of these may stand before a mark.
            0xff => at += 1,
            0xc4 | 0xc8 | 0xcc => at += 2 + short(b, at + 2)? as usize,
            0xc0..=0xcf => break short(b, at + 7).zip(short(b, at + 5))?,
            0x01 | 0xd0..=0xd7 => at += 2,
            0xd9 | 0xda => return None,
            _ => at += 2 + short(b, at + 2)? as usize,
        }
    };
    let whole = b.windows(2).rev().any(|w| w == [0xff, 0xd9]);
    whole.then_some(size)
}

fn webp(b: &[u8]) -> Size {
    let says = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    let part = |at: usize| Some(le(b, at)? | (u32::from(*b.get(at + 2)?) << 16));
    let size = match b.get(12..16)? {
        b"VP8 " => (le(b, 26)? & 0x3fff, le(b, 28)? & 0x3fff),
        b"VP8L" => {
            let bits = le(b, 21)? | (le(b, 23)? << 16);
            ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1)
        }
        b"VP8X" => (part(24)? + 1, part(27)? + 1),
        _ => return None,
    };
    (b.len() >= says).then_some(size)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A PNG of this size, as far as anybody looks who doesn't unpack it.
    pub(crate) fn png_of(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        b.extend([w.to_be_bytes(), h.to_be_bytes()].concat());
        b.extend(b"\x08\x02\0\0\0crc.\0\0\0\x02IDATxxcrc.\0\0\0\0IENDcrc.");
        b
    }

    #[test]
    fn only_a_picture_that_a_model_takes_is_one() {
        let t = tempfile::tempdir().unwrap();
        let see = |bytes: &[u8]| {
            let at = t.path().join("a.png");
            fs::write(&at, bytes).unwrap();
            read_picture(&at, 1 << 20).map(|(_, kind)| kind)
        };
        let good = png_of(3, 2);
        assert_eq!(see(&good), Ok("image/png"));
        assert_eq!(see(&[&good[..], b"more"].concat()), Ok("image/png"));
        assert!(see(&good[..40]).unwrap_err().contains("not whole"));
        assert!(see(&png_of(20_000, 4)).unwrap_err().contains("20000 × 4"));
        for no in [&b""[..], b"text", b"<svg/>", b"BM\0\0"] {
            assert!(see(no).unwrap_err().contains("no picture"));
        }
        assert!(see(&vec![0; 2 << 20]).unwrap_err().contains("1 MB"));
        assert!(read_picture(t.path(), 9).unwrap_err().contains("ordinary"));

        let jpeg = b"\xff\xd8\xff\xe0\0\x04xx\xff\xff\xc4\0\x02\xff\xc2\0\x0b\x08\0\x10\0\x20\x01xxx\xff\xda\0\x02...";
        assert!(see(jpeg).unwrap_err().contains("not whole"));
        let whole = [&jpeg[..], b"\xff\xd9\n"].concat();
        assert_eq!(kind_of(&whole), Some(("image/jpeg", Some((32, 16)))));
        assert_eq!(kind_of(b"GIF89a\x01\0\x02\0;").unwrap().1, Some((1, 2)));
        for (rest, size) in [
            (
                &b"VP8 \0\0\0\0\0\0\0\x9d\x01\x2a\x20\0\x10\0"[..],
                Some((32, 16)),
            ),
            (b"VP8L\0\0\0\0\x2f\x1f\xc0\x03\0", Some((32, 16))),
            (b"VP8X\0\0\0\0\0\0\0\0\x1f\0\0\x0f\0\0", Some((32, 16))),
            (b"VP8?\0\0", None),
        ] {
            let webp = [&b"RIFF\x0a\0\0\0WEBP"[..], rest].concat();
            assert_eq!(kind_of(&webp), Some(("image/webp", size)));
        }
    }
}
