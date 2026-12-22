//! A JSON-valued flag's text, shared by every product's CLI (ryueda 15.C,
//! #1196): ryueda's reader and ryuplm's copy made one.

use crate::error::{Code, Error, Result};
use std::path::Path;

/// A JSON-valued flag's text: `@FILE` reads FILE relative to `here` (the
/// folder the command runs as: `-C`'s, else the current one); `-` reads
/// stdin, once a command (`stdin` says whether a flag already has);
/// anything else is the text itself. So no shell's quoting matters:
/// Windows PowerShell 5.1 drops a value's inner quotes and splits it at
/// its spaces.
pub fn json_text(flag: &str, given: &str, here: &Path, stdin: &mut bool) -> Result<String> {
    let bytes = if given == "-" {
        if std::mem::replace(stdin, true) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{flag} -: only one flag of a command can read stdin"),
            )
            .with("flag", flag));
        }
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin().lock(), &mut b)
            .map_err(|e| Error::io(Path::new("-"), &e))?;
        b
    } else if let Some(file) = given.strip_prefix('@') {
        let p = here.join(file);
        std::fs::read(&p).map_err(|e| Error::io(&p, &e))?
    } else {
        return Ok(given.to_owned());
    };
    decode(&bytes).map_err(|m| {
        Error::new(Code::InvalidJson, format!("{flag} {given}: {m}")).with("flag", flag)
    })
}

/// A file's or stdin's text: UTF-8 (its byte order mark dropped), UTF-16
/// with its byte order mark (Windows PowerShell 5.1's `>` and `Out-File`
/// write UTF-16LE), else Windows-1252, as ryuplm's import reader reads a
/// file it isn't told the encoding of. Text holding a control character
/// but tab, CR and LF (NUL, C0, C1) is refused, whatever it decoded as:
/// it is no text file (a PNG, UTF-16 without its byte order mark), and
/// a flag that keeps its text as a string would store it silently.
pub fn decode(b: &[u8]) -> std::result::Result<String, String> {
    let text = decode_any(b)?;
    match text
        .char_indices()
        .find(|(_, c)| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        Some((at, c)) => Err(format!(
            "isn't text: it holds the control character U+{:04X} at character {}; save it as UTF-8 (or UTF-16 with its byte order mark)",
            u32::from(c),
            text[..at].chars().count()
        )),
        None => Ok(text),
    }
}

/// [`decode`] before its check for control characters.
fn decode_any(b: &[u8]) -> std::result::Result<String, String> {
    fn utf16(b: &[u8], le: bool) -> std::result::Result<String, String> {
        let (pairs, rest) = b.as_chunks::<2>();
        if !rest.is_empty() {
            return Err("UTF-16 text with an odd number of bytes".to_owned());
        }
        let units = pairs.iter().map(|&c| {
            if le {
                u16::from_le_bytes(c)
            } else {
                u16::from_be_bytes(c)
            }
        });
        char::decode_utf16(units)
            .collect::<std::result::Result<String, _>>()
            .map_err(|e| format!("not UTF-16: {e}"))
    }
    /// Windows-1252's 0x80 to 0x9F; the five it leaves undefined are the C1 controls.
    const CP1252: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{8D}',
        '\u{017D}', '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}',
        '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}',
        '\u{9D}', '\u{017E}', '\u{0178}',
    ];
    match b {
        [0xEF, 0xBB, 0xBF, rest @ ..] => {
            String::from_utf8(rest.to_vec()).map_err(|e| format!("not UTF-8: {e}"))
        }
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => Ok(match std::str::from_utf8(b) {
            Ok(s) => s.to_owned(),
            Err(_) => b
                .iter()
                .map(|&c| {
                    if (0x80..0xA0).contains(&c) {
                        CP1252[usize::from(c - 0x80)]
                    } else {
                        char::from(c)
                    }
                })
                .collect(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_from_here_and_decoded() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.json"), b"\xEF\xBB\xBF[1]").unwrap();
        let mut le = vec![0xFF, 0xFE];
        for u in "[2]".encode_utf16() {
            le.extend(u.to_le_bytes());
        }
        std::fs::write(dir.path().join("b.json"), le).unwrap();
        std::fs::write(dir.path().join("c.json"), b"[\"\x80\"]").unwrap();
        let mut stdin = false;
        assert_eq!(
            json_text("--ops", "@a.json", dir.path(), &mut stdin).unwrap(),
            "[1]"
        );
        assert_eq!(
            json_text("--ops", "@b.json", dir.path(), &mut stdin).unwrap(),
            "[2]"
        );
        assert_eq!(
            json_text("--ops", "@c.json", dir.path(), &mut stdin).unwrap(),
            "[\"\u{20AC}\"]"
        );
        assert_eq!(
            json_text("--ops", "[3]", dir.path(), &mut stdin).unwrap(),
            "[3]"
        );
        let e = json_text("--ops", "@missing.json", dir.path(), &mut stdin).unwrap_err();
        assert_eq!(e.code, Code::Io, "{e:?}");
        assert!(!stdin);
    }

    #[test]
    fn stdin_is_read_once_a_command() {
        let mut stdin = true;
        let e = json_text("--pins", "-", Path::new("."), &mut stdin).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["flag"], "--pins");
    }

    #[test]
    fn odd_utf16_is_refused() {
        assert!(decode(&[0xFF, 0xFE, 0x41]).is_err());
    }

    /// The review of #1947: bytes that aren't text are refused, not read
    /// as Windows-1252 (a PNG's head), and so is UTF-16 without its byte
    /// order mark, which reads as UTF-8 with NULs; tabs, CRs and LFs stay.
    #[test]
    fn bytes_that_are_not_text_are_refused() {
        let png = [0x89, b'P', b'N', b'G', 0, 0xFF, 0x81];
        let e = decode(&png).unwrap_err();
        assert!(e.contains("U+0000") && e.contains("character 4"), "{e}");
        let mut le = Vec::new();
        for u in "dark".encode_utf16() {
            le.extend(u.to_le_bytes());
        }
        assert!(decode(&le).unwrap_err().contains("U+0000"));
        // A C1 control Windows-1252 leaves undefined (0x81), alone.
        assert!(decode(b"[\"\x81\"]").unwrap_err().contains("U+0081"));
        assert!(decode(b"\x1b[0m").unwrap_err().contains("U+001B"));
        assert_eq!(decode(b"{\"a\":\t1}\r\n").unwrap(), "{\"a\":\t1}\r\n");
        // Through the reader: a fault names the flag.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("p.png"), png).unwrap();
        let e = json_text("--value", "@p.png", dir.path(), &mut false).unwrap_err();
        assert_eq!(e.code, Code::InvalidJson, "{e:?}");
        assert_eq!(e.details["flag"], "--value");
    }
}
