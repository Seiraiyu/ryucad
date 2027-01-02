//! A write that meets a file somebody saved since it was read (#2747):
//! the person's file is kept, what the try wrote is taken back, and the
//! request runs again on top, at most [`TRIES`] times. The files are
//! judged as each is written, by `ryu_doc::source::expect_under`; each
//! product's server holds the loop round its one try.

use ryu_doc::error::{Code, Error};
use ryu_doc::source;
use std::path::{Path, PathBuf};

/// How many times a request is tried before it gives up.
pub const TRIES: u32 = 3;

/// What a try did, as two tries must agree on it: its error, and each
/// file it changed, as its product shows it with what differs each time
/// (a new ID, the time) left out.
#[derive(Debug, PartialEq)]
pub struct Did {
    pub code: Option<Code>,
    pub files: Vec<(String, String)>,
}

/// Runs a write twice, the first time taken back, where that is asked
/// for, and panics unless both do the same: what makes running one again
/// safe.
pub struct Twice {
    method: String,
    on: bool,
    first: Option<Did>,
}

impl Twice {
    pub fn new(method: &str, on: bool) -> Twice {
        Twice {
            method: method.to_owned(),
            on,
            first: None,
        }
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// Whether the try under `root` is to be taken back: `Some` with the
    /// file it met changed, or with none for the first of two.
    pub fn met(&mut self, root: &Path, did: impl FnOnce() -> Did) -> Option<Option<PathBuf>> {
        if let Some(path) = source::changed_under(root) {
            // The next try starts from other files.
            self.first = None;
            return Some(Some(path));
        }
        if !self.on {
            return None;
        }
        let did = did();
        let Some(first) = &self.first else {
            self.first = Some(did);
            return Some(None);
        };
        assert_eq!(
            *first, did,
            "{} run again doesn't do what it did (#2747)",
            self.method
        );
        None
    }
}

/// Reads the project again with `read` once a try is taken back. One that
/// met a file saved meanwhile (`met`) waits as before a request
/// ([`crate::fresh::before_request`]): its tool may have deleted it to
/// write it again (#2779). The first of two met none, and waits for none:
/// the files it made are gone for good.
pub fn read_again<T>(met: bool, read: impl FnOnce() -> T) -> T {
    match met {
        true => crate::fresh::before_request(read),
        false => read(),
    }
}

/// Whether `var` (`<NAME>_CHECK_TWICE`) asks for every write to be run
/// twice.
pub fn asked(var: &str) -> bool {
    std::env::var_os(var).is_some_and(|v| v == "1")
}

/// The answer once every try met a change, the last at `path`.
pub fn conflict(root: &Path, path: &Path) -> Error {
    let file = source::relative(root, path);
    Error::new(
        Code::Conflict,
        format!(
            "Changed since you read it: {file}. Each of {TRIES} tries found it, or another file, saved meanwhile, so what was saved is kept and nothing of this request is. Ask again once nobody is saving the project's files"
        ),
    )
    .with("path", file)
    .with("tries", TRIES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn did(code: Option<Code>, files: &[(&str, &str)]) -> Did {
        Did {
            code,
            files: files
                .iter()
                .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn a_write_checked_is_run_twice_and_any_other_once() {
        let root = Path::new("/nowhere/2747");
        let mut once = Twice::new("x.add", false);
        assert_eq!(once.met(root, || unreachable!()), None);
        let mut twice = Twice::new("x.add", true);
        assert_eq!(twice.met(root, || did(None, &[("a", "1")])), Some(None));
        assert_eq!(twice.met(root, || did(None, &[("a", "1")])), None);
    }

    #[test]
    #[should_panic(expected = "x.add run again doesn't do what it did")]
    fn a_write_that_does_something_else_the_second_time_is_caught() {
        let root = Path::new("/nowhere/2747");
        let mut twice = Twice::new("x.add", true);
        twice.met(root, || did(None, &[("a", "1")]));
        twice.met(root, || did(None, &[("a", "2")]));
    }
}
