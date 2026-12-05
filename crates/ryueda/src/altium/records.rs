//! Altium's record framing (AltiumSharp `SchLibReader.cs` 624–678 and
//! `Serialization/Binary/BinaryFormatReader.cs` 16–20 and 178–344, MIT):
//! each record a u32 whose low 24 bits are its length and whose high byte
//! is 0 for a text record (`|KEY=VALUE|…`, NUL-ended) or 1 for a binary
//! one. Text is the author's ANSI code page, read as Windows-1252; a
//! `%UTF8%KEY` twin, where Altium wrote one, wins (python-altium
//! `format.md` 103–117, 700–716; AltiumSharp `SchLibReader.cs` 963–964).

use super::Bad;
use std::collections::BTreeMap;

/// One record of a stream.
pub struct Record<'a> {
    pub binary: bool,
    pub bytes: &'a [u8],
    /// The record's header's offset in its stream.
    pub at: usize,
}

/// A stream's records, back to back to its last byte.
pub fn records<'a>(stream: &str, s: &'a [u8]) -> Result<Vec<Record<'a>>, Bad> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < s.len() {
        let Some(h) = s.get(at..at + 4) else {
            return Err(Bad::new(
                stream,
                at,
                "record",
                "a record's header runs past the stream",
            ));
        };
        let h = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
        let len = (h & 0x00FF_FFFF) as usize;
        let body = at + 4;
        let Some(bytes) = s.get(body..body + len) else {
            return Err(Bad::new(
                stream,
                at,
                "record",
                format!("a record of {len} bytes runs past the stream"),
            ));
        };
        let binary = match h >> 24 {
            0 => false,
            1 => true,
            f => {
                return Err(Bad::new(
                    stream,
                    at,
                    "record",
                    format!("a record's flag is {f}, not 0 or 1"),
                ));
            }
        };
        out.push(Record { binary, bytes, at });
        at = body + len;
    }
    Ok(out)
}

/// What decoding a file's text found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    /// Values outside ASCII read as Windows-1252, with no UTF-8 twin.
    pub assumed: usize,
}

/// Windows-1252's 0x80–0x9F; `None` where it defines nothing.
const CP1252_HIGH: [Option<char>; 32] = [
    Some('€'),
    None,
    Some('‚'),
    Some('ƒ'),
    Some('„'),
    Some('…'),
    Some('†'),
    Some('‡'),
    Some('ˆ'),
    Some('‰'),
    Some('Š'),
    Some('‹'),
    Some('Œ'),
    None,
    Some('Ž'),
    None,
    None,
    Some('‘'),
    Some('’'),
    Some('“'),
    Some('”'),
    Some('•'),
    Some('–'),
    Some('—'),
    Some('˜'),
    Some('™'),
    Some('š'),
    Some('›'),
    Some('œ'),
    None,
    Some('ž'),
    Some('Ÿ'),
];

/// `bytes` as Windows-1252; `Err` at the first byte it leaves undefined.
pub fn cp1252(bytes: &[u8]) -> Result<String, usize> {
    bytes
        .iter()
        .enumerate()
        .map(|(i, &b)| match b {
            0x80..=0x9F => CP1252_HIGH[usize::from(b - 0x80)].ok_or(i),
            _ => Ok(char::from(b)),
        })
        .collect()
}

/// A text record's properties, keys uppercased.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Props(pub BTreeMap<String, String>);

impl Props {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(&key.to_ascii_uppercase()).map(String::as_str)
    }

    /// An integer value, 0 when absent or unreadable (Altium leaves zeros
    /// out: python-altium `format.md` 137–144).
    pub fn int(&self, key: &str) -> i64 {
        self.get(key)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    }

    /// A real value (angles), 0 when absent or unreadable.
    pub fn real(&self, key: &str) -> f64 {
        self.get(key)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    }

    /// `T` or `TRUE`, any case.
    pub fn yes(&self, key: &str) -> bool {
        self.get(key)
            .is_some_and(|v| v.eq_ignore_ascii_case("T") || v.eq_ignore_ascii_case("TRUE"))
    }
}

/// `|K=V|K=V…` up to its NUL, the record at `at` in `stream`. Empty
/// segments are skipped; a key repeated keeps its last value; `%UTF8%K`
/// replaces `K` whatever the order.
pub fn props(stream: &str, at: usize, bytes: &[u8], text: &mut Text) -> Result<Props, Bad> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let mut plain: BTreeMap<String, (String, bool)> = BTreeMap::new();
    let mut utf8: BTreeMap<String, String> = BTreeMap::new();
    let mut offset = 0;
    for seg in bytes[..end].split(|&b| b == b'|') {
        let here = at + offset;
        offset += seg.len() + 1;
        let Some(eq) = seg.iter().position(|&b| b == b'=') else {
            continue;
        };
        let (k, v) = (&seg[..eq], &seg[eq + 1..]);
        let bad = |i: usize| {
            Bad::new(
                stream,
                here + i,
                "text",
                "a byte Windows-1252 leaves undefined",
            )
        };
        let key = cp1252(k).map_err(bad)?.to_ascii_uppercase();
        if let Some(k) = key.strip_prefix("%UTF8%") {
            let v = String::from_utf8(v.to_vec()).map_err(|_| {
                Bad::new(stream, here, "text", format!("{k}'s UTF-8 doesn't decode"))
            })?;
            utf8.insert(k.to_owned(), v);
        } else {
            let value = cp1252(v).map_err(|i| bad(eq + 1 + i))?;
            plain.insert(key, (value, !v.is_ascii()));
        }
    }
    let mut out = BTreeMap::new();
    for (k, (v, wide)) in plain {
        match utf8.remove(&k) {
            Some(u) => out.insert(k, u),
            None => {
                if wide {
                    text.assumed += 1;
                }
                out.insert(k, v)
            }
        };
    }
    out.extend(utf8);
    Ok(Props(out))
}

/// A reader of little-endian binary fields, each bounded by its bytes.
pub struct Cursor<'a> {
    pub stream: &'a str,
    pub bytes: &'a [u8],
    pub at: usize,
    /// Where `bytes` starts in its stream, for errors.
    pub base: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(stream: &'a str, bytes: &'a [u8], base: usize) -> Cursor<'a> {
        Cursor {
            stream,
            bytes,
            at: 0,
            base,
        }
    }

    pub fn done(&self) -> bool {
        self.at >= self.bytes.len()
    }

    pub fn bad(&self, message: impl Into<String>) -> Bad {
        Bad::new(self.stream, self.base + self.at, "record", message)
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Bad> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.bytes.len())
            .ok_or_else(|| self.bad(format!("{n} bytes run past the record")))?;
        let s = &self.bytes[self.at..end];
        self.at = end;
        Ok(s)
    }

    pub fn u8(&mut self) -> Result<u8, Bad> {
        Ok(self.take(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16, Bad> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn i16(&mut self) -> Result<i16, Bad> {
        Ok(self.u16()? as i16)
    }

    pub fn u32(&mut self) -> Result<u32, Bad> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn i32(&mut self) -> Result<i32, Bad> {
        Ok(self.u32()? as i32)
    }

    pub fn f64(&mut self) -> Result<f64, Bad> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(f64::from_le_bytes(a))
    }

    /// A Pascal string: a u8 length and that many Windows-1252 bytes.
    pub fn pstr(&mut self) -> Result<String, Bad> {
        let n = usize::from(self.u8()?);
        let at = self.base + self.at;
        let b = self.take(n)?;
        cp1252(b).map_err(|i| {
            Bad::new(
                self.stream,
                at + i,
                "text",
                "a byte Windows-1252 leaves undefined",
            )
        })
    }

    /// A block: a u32 (its low 24 bits the length) and that many bytes,
    /// with the block's offset in the stream.
    pub fn block(&mut self) -> Result<(&'a [u8], usize), Bad> {
        let n = (self.u32()? & 0x00FF_FFFF) as usize;
        let at = self.base + self.at;
        Ok((self.take(n)?, at))
    }

    /// A string block: a block holding a Pascal string.
    pub fn string_block(&mut self) -> Result<String, Bad> {
        let (b, at) = self.block()?;
        if b.is_empty() {
            return Ok(String::new());
        }
        let mut c = Cursor::new(self.stream, b, at);
        c.pstr()
    }

    /// A parameter block: a block holding a NUL-ended `|K=V|` text.
    pub fn params(&mut self, text: &mut Text) -> Result<Props, Bad> {
        let (b, at) = self.block()?;
        props(self.stream, at, b, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_are_framed_by_24_bit_lengths_and_a_flag() {
        let mut s = Vec::new();
        s.extend_from_slice(&5u32.to_le_bytes());
        s.extend_from_slice(b"|A=1\0");
        s.extend_from_slice(&0x0100_0002u32.to_le_bytes());
        s.extend_from_slice(&[9, 9]);
        let r = records("C/Data", &s).unwrap();
        assert_eq!((r[0].binary, r[0].bytes), (false, &b"|A=1\0"[..]));
        assert_eq!((r[1].binary, r[1].at), (true, 9));
        s.push(1);
        let e = records("C/Data", &s).err().unwrap();
        assert_eq!((e.reason, e.offset), ("record", 15));
        let mut f = 0x0200_0000u32.to_le_bytes().to_vec();
        f.push(0);
        assert_eq!(records("C/Data", &f).err().unwrap().reason, "record");
    }

    #[test]
    fn properties_are_case_free_keys_with_utf8_twins_preferred() {
        let mut t = Text::default();
        let p = props(
            "C/Data",
            0,
            b"|RECORD=41|Name=Temp||%UTF8%Text=-35\xC2\xB0C|Text=-35?C|LOC=\x80\0ignored",
            &mut t,
        )
        .unwrap();
        assert_eq!(p.get("record"), Some("41"));
        assert_eq!(p.int("record"), 41);
        assert_eq!(p.get("NAME"), Some("Temp"));
        assert_eq!(p.get("text"), Some("-35°C"));
        assert_eq!(p.get("loc"), Some("€"));
        assert_eq!(t.assumed, 1, "one value outside ASCII with no UTF-8 twin");
        let e = props("C/Data", 4, b"|A=\x81\0", &mut t).err().unwrap();
        assert_eq!((e.reason, e.offset), ("text", 7));
    }

    #[test]
    fn a_cursor_never_reads_past_its_bytes() {
        let b = [3, b'a', b'b'];
        let mut c = Cursor::new("S", &b, 100);
        let e = c.pstr().err().unwrap();
        assert_eq!((e.reason, e.offset), ("record", 101));
        let blk = [4, 0, 0, 0, 2, b'h', b'i', 0];
        let mut c = Cursor::new("S", &blk, 0);
        assert_eq!(c.string_block().unwrap(), "hi");
    }
}
