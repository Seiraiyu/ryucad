//! The local cache of documents' bytes (design 937): service-stored bytes
//! by their BLAKE3, so a command reads them without the network once one
//! has fetched or written them. Derived data, never committed: deleting it
//! loses nothing the service holds.
//! Written whole (a temporary file, then a rename), and read only after
//! the hash is checked or, copied out, renamed into place only once it is.
//! Bytes go in and out in pieces, never held whole (#1059).

use crate::error::{Code, Error, Result};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Moves ryuplm's cache folder (documents are `documents/` under it).
pub const DIR_VAR: &str = "RYUPLM_CACHE_DIR";

/// ryuplm's cache folder: `RYUPLM_CACHE_DIR`, else the OS's
/// (`%LOCALAPPDATA%\ryuplm\cache`, `~/Library/Caches/ryuplm`,
/// `$XDG_CACHE_HOME/ryuplm`), as ryueda's is found.
pub fn dir() -> Result<PathBuf> {
    dir_from(|k| std::env::var_os(k), std::env::consts::OS)
}

/// [`dir`] from an environment and an OS name, for tests.
pub fn dir_from(env: impl Fn(&str) -> Option<OsString>, os: &str) -> Result<PathBuf> {
    let get = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = get(DIR_VAR) {
        return Ok(d);
    }
    let none = || {
        Error::new(
            Code::Io,
            "can't find the user's cache folder; set RYUPLM_CACHE_DIR",
        )
    };
    match os {
        "windows" => get("LOCALAPPDATA")
            .map(|d| d.join("ryuplm").join("cache"))
            .ok_or_else(none),
        "macos" => get("HOME")
            .map(|h| h.join("Library/Caches/ryuplm"))
            .ok_or_else(none),
        _ => get("XDG_CACHE_HOME")
            .or_else(|| get("HOME").map(|h| h.join(".cache")))
            .map(|d| d.join("ryuplm"))
            .ok_or_else(none),
    }
}

/// Documents' bytes under a cache folder.
#[derive(Clone, Debug)]
pub struct Cache {
    root: PathBuf,
}

fn hex_ok(h: &str) -> bool {
    h.len() == 64
        && h.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What [`Cache::receive`] got when it wasn't the bytes asked for.
#[derive(Debug, PartialEq, Eq)]
pub struct Mismatch {
    pub size: u64,
    pub blake3: String,
}

/// A writer that hashes and counts what passes into `inner`.
struct Hashing<W> {
    inner: W,
    hash: blake3::Hasher,
    size: u64,
}

impl<W> Hashing<W> {
    fn new(inner: W) -> Hashing<W> {
        Hashing {
            inner,
            hash: blake3::Hasher::new(),
            size: 0,
        }
    }

    /// Whether what passed is `size` bytes hashing to `blake3`, and if not
    /// what it was.
    fn judge(&self, blake3: &str, size: u64) -> std::result::Result<(), Mismatch> {
        let got = self.hash.finalize().to_hex();
        if self.size == size && got.as_str() == blake3 {
            Ok(())
        } else {
            Err(Mismatch {
                size: self.size,
                blake3: got.to_string(),
            })
        }
    }
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(b)?;
        self.hash.update(&b[..n]);
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl Cache {
    /// The cache in [`dir`].
    pub fn open() -> Result<Cache> {
        Ok(Cache::at(&dir()?))
    }

    pub fn at(root: &Path) -> Cache {
        Cache {
            root: root.to_path_buf(),
        }
    }

    /// Where the bytes of `blake3` are, there or not.
    pub fn path(&self, blake3: &str) -> PathBuf {
        self.root.join("documents").join(blake3)
    }

    /// Whether an entry of `size` bytes is there (its hash unchecked:
    /// [`Cache::get`] checks it).
    pub fn has(&self, blake3: &str, size: u64) -> bool {
        hex_ok(blake3) && std::fs::metadata(self.path(blake3)).is_ok_and(|m| m.len() == size)
    }

    /// Copies `src` into the cache, hashing as it goes: its BLAKE3 and
    /// length. Never holds the file whole in memory.
    pub fn put_file(&self, src: &Path) -> Result<(String, u64)> {
        let mut f = std::fs::File::open(src).map_err(|e| Error::io(src, &e))?;
        self.put_from(&mut f, src)
    }

    pub fn put_bytes(&self, bytes: &[u8]) -> Result<String> {
        self.put_from(&mut &bytes[..], &self.root).map(|(h, _)| h)
    }

    fn put_from(&self, r: &mut dyn Read, named: &Path) -> Result<(String, u64)> {
        let dir = self.root.join("documents");
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| Error::io(&dir, &e))?;
        let mut h = blake3::Hasher::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut size = 0u64;
        loop {
            let n = r.read(&mut buf).map_err(|e| Error::io(named, &e))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            tmp.write_all(&buf[..n])
                .map_err(|e| Error::io(tmp.path(), &e))?;
            size += n as u64;
        }
        tmp.as_file()
            .sync_all()
            .map_err(|e| Error::io(tmp.path(), &e))?;
        let hex = h.finalize().to_hex().to_string();
        let at = self.path(&hex);
        // Always over whatever is there: an entry of the right length with
        // the wrong bytes is replaced by the bytes just hashed.
        tmp.persist(&at).map_err(|e| Error::io(&at, &e.error))?;
        Ok((hex, size))
    }

    /// The bytes of `blake3` (`size` bytes), which `fill` writes in
    /// pieces, hashed and counted on the way into a temporary file in the
    /// cache. They are kept (synced, then renamed over any entry there)
    /// only when they are those bytes; otherwise nothing is kept and the
    /// answer is what came. Nothing is kept when `fill` fails either.
    /// Never holds them whole (#1059).
    pub fn receive(
        &self,
        blake3: &str,
        size: u64,
        fill: impl FnOnce(&mut dyn Write) -> Result<u64>,
    ) -> Result<std::result::Result<(), Mismatch>> {
        let dir = self.root.join("documents");
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
        let tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| Error::io(&dir, &e))?;
        let mut w = Hashing::new(tmp);
        fill(&mut w)?;
        if let Err(m) = w.judge(blake3, size) {
            return Ok(Err(m));
        }
        let tmp = w.inner;
        tmp.as_file()
            .sync_all()
            .map_err(|e| Error::io(tmp.path(), &e))?;
        let at = self.path(blake3);
        tmp.persist(&at).map_err(|e| Error::io(&at, &e.error))?;
        Ok(Ok(()))
    }

    /// Whether the entry of `blake3` is there and is `size` bytes hashing
    /// to it, read in pieces, never whole; a bad entry is removed.
    pub fn verify(&self, blake3: &str, size: u64) -> Result<bool> {
        if !self.has(blake3, size) {
            return Ok(false);
        }
        let at = self.path(blake3);
        let mut f = std::fs::File::open(&at).map_err(|e| Error::io(&at, &e))?;
        let mut h = blake3::Hasher::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf).map_err(|e| Error::io(&at, &e))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        if h.finalize().to_hex().as_str() != blake3 {
            drop(f);
            let _ = std::fs::remove_file(&at);
            return Ok(false);
        }
        Ok(true)
    }

    /// Copies the entry of `blake3` to `out` in pieces, never whole,
    /// hashing on the way, as `write_atomic` writes: a temporary file
    /// beside `out`, renamed into place only once the copy is `size`
    /// bytes hashing to `blake3` (#1059). `false` when the entry isn't
    /// there or isn't those bytes: a bad entry is removed, and `out` is
    /// left as it was.
    pub fn copy_to(&self, blake3: &str, size: u64, out: &Path) -> Result<bool> {
        if !self.has(blake3, size) {
            return Ok(false);
        }
        let at = self.path(blake3);
        let mut f = std::fs::File::open(&at).map_err(|e| Error::io(&at, &e))?;
        let mut bad = false;
        let copied = crate::source::write_atomic_with(out, |w| {
            let mut w = Hashing::new(w);
            let mut piece = vec![0u8; 1 << 20];
            loop {
                let n = f.read(&mut piece)?;
                if n == 0 {
                    break;
                }
                w.write_all(&piece[..n])?;
            }
            if w.judge(blake3, size).is_err() {
                bad = true;
                return Err(std::io::Error::other("the cache's entry isn't its bytes"));
            }
            Ok(())
        });
        match copied {
            Ok(()) => Ok(true),
            Err(_) if bad => {
                drop(f);
                let _ = std::fs::remove_file(&at);
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// The bytes of `blake3`, `None` when they aren't there or aren't
    /// `size` bytes hashing to it (a bad entry is removed). Read whole:
    /// only for bytes Git will hold (at most `documents::TOO_LARGE`);
    /// [`Cache::copy_to`] writes any size out.
    pub fn get(&self, blake3: &str, size: u64) -> Result<Option<Arc<[u8]>>> {
        if !self.has(blake3, size) {
            return Ok(None);
        }
        let at = self.path(blake3);
        let b = std::fs::read(&at).map_err(|e| Error::io(&at, &e))?;
        if b.len() as u64 != size || blake3::hash(&b).to_hex().as_str() != blake3 {
            let _ = std::fs::remove_file(&at);
            return Ok(None);
        }
        Ok(Some(Arc::from(b)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn the_cache_folder_is_the_variables_or_the_oss() {
        assert_eq!(
            dir_from(env(&[(DIR_VAR, "/c")]), "linux").unwrap(),
            Path::new("/c")
        );
        assert_eq!(
            dir_from(env(&[("XDG_CACHE_HOME", "/x"), ("HOME", "/h")]), "linux").unwrap(),
            Path::new("/x/ryuplm")
        );
        assert_eq!(
            dir_from(env(&[("HOME", "/h")]), "linux").unwrap(),
            Path::new("/h/.cache/ryuplm")
        );
        assert_eq!(
            dir_from(env(&[("HOME", "/h")]), "macos").unwrap(),
            Path::new("/h/Library/Caches/ryuplm")
        );
        assert_eq!(
            dir_from(env(&[("LOCALAPPDATA", "C:/L")]), "windows").unwrap(),
            Path::new("C:/L/ryuplm/cache")
        );
    }

    #[test]
    fn entries_are_written_whole_and_read_only_when_their_hash_holds() {
        let d = tempfile::tempdir().unwrap();
        let c = Cache::at(d.path());
        let src = d.path().join("src.pdf");
        std::fs::write(&src, b"%PDF one").unwrap();
        let (h, size) = c.put_file(&src).unwrap();
        assert_eq!(
            (h.as_str(), size),
            (blake3::hash(b"%PDF one").to_hex().as_str(), 8)
        );
        assert_eq!(&*c.get(&h, 8).unwrap().unwrap(), b"%PDF one");
        assert!(c.has(&h, 8));
        assert_eq!(
            c.put_bytes(b"%PDF one").unwrap(),
            h,
            "putting again is the same entry"
        );
        // A corrupt entry is dropped, never answered.
        std::fs::write(c.path(&h), b"tampered").unwrap();
        assert!(c.get(&h, 8).unwrap().is_none());
        assert!(!c.path(&h).exists());
        assert!(c.get(&"0".repeat(64), 1).unwrap().is_none());
        // An entry of the right length with the wrong bytes: putting the
        // bytes again replaces it, and verify drops it.
        std::fs::write(c.path(&h), b"%PDF onE").unwrap();
        assert!(c.has(&h, 8), "has looks at the length only");
        assert!(!c.verify(&h, 8).unwrap());
        assert!(!c.path(&h).exists());
        std::fs::write(c.path(&h), b"%PDF onE").unwrap();
        assert_eq!(c.put_file(&src).unwrap().0, h);
        assert!(c.verify(&h, 8).unwrap(), "the good bytes replaced the bad");
        // Nothing but finished entries is ever there.
        let names: Vec<String> = std::fs::read_dir(d.path().join("documents"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| n.len() == 64), "{names:?}");
    }

    #[test]
    fn received_bytes_are_kept_only_when_they_are_the_ones_asked_for() {
        let d = tempfile::tempdir().unwrap();
        let c = Cache::at(d.path());
        let give = |b: &'static [u8]| {
            move |w: &mut dyn Write| -> Result<u64> {
                w.write_all(b)
                    .map_err(|e| Error::io(Path::new("link"), &e))?;
                Ok(b.len() as u64)
            }
        };
        let h = blake3::hash(b"%PDF one").to_hex().to_string();
        // Short, long or other bytes: nothing kept, and what came said.
        let short = c.receive(&h, 8, give(b"%PDF on")).unwrap();
        assert_eq!(
            short,
            Err(Mismatch {
                size: 7,
                blake3: blake3::hash(b"%PDF on").to_hex().to_string()
            })
        );
        assert!(c.receive(&h, 8, give(b"%PDF one!")).unwrap().is_err());
        assert!(c.receive(&h, 8, give(b"%PDF onE")).unwrap().is_err());
        assert!(!c.path(&h).exists());
        // A fill that fails keeps nothing.
        let e = c
            .receive(&h, 8, |_: &mut dyn Write| -> Result<u64> {
                Err(Error::new(Code::ReviewUnreachable, "dropped"))
            })
            .unwrap_err();
        assert_eq!(e.code, Code::ReviewUnreachable);
        assert!(!c.path(&h).exists());
        // The bytes asked for are kept, over a bad entry of their length.
        std::fs::write(c.path(&h), b"%PDF onE").unwrap();
        assert_eq!(c.receive(&h, 8, give(b"%PDF one")).unwrap(), Ok(()));
        assert!(c.verify(&h, 8).unwrap());
        let names: Vec<String> = std::fs::read_dir(d.path().join("documents"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [h]);
    }

    #[test]
    fn an_entry_is_copied_out_in_pieces_and_only_when_its_hash_holds() {
        let d = tempfile::tempdir().unwrap();
        let c = Cache::at(d.path());
        let h = c.put_bytes(b"%PDF one").unwrap();
        let out = d.path().join("out").join("got.pdf");
        assert!(c.copy_to(&h, 8, &out).unwrap());
        assert_eq!(std::fs::read(&out).unwrap(), b"%PDF one");
        // A bad entry of the right length: false, removed, and the
        // earlier `out` left as it was.
        std::fs::write(&out, b"earlier").unwrap();
        std::fs::write(c.path(&h), b"%PDF onE").unwrap();
        assert!(!c.copy_to(&h, 8, &out).unwrap());
        assert!(!c.path(&h).exists());
        assert_eq!(std::fs::read(&out).unwrap(), b"earlier");
        // No entry, or one of another length: false, nothing touched.
        assert!(!c.copy_to(&h, 8, &out).unwrap());
        c.put_bytes(b"%PDF one").unwrap();
        assert!(!c.copy_to(&h, 9, &out).unwrap());
        assert!(
            c.path(&h).exists(),
            "the wrong size asked isn't the entry's fault"
        );
        // Nothing but `out` in its folder: no temporaries left.
        let names: Vec<String> = std::fs::read_dir(d.path().join("out"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["got.pdf"]);
    }
}
