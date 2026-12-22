//! A pattern term's text (ryueda 18.D): a checklist glob (`*` any run,
//! `#` digits, ASCII case aside), or `/…/`, a regex compiled once by
//! regex-lite (pure Rust, so the same matches on every platform) within
//! 1 MiB.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The compiled size a regex may take.
pub const REGEX_LIMIT: usize = 1 << 20;

/// How deep a regex may nest.
const NEST_LIMIT: u32 = 64;

/// Compiled regexes kept, by their text; cleared when full.
const CACHED: usize = 4096;

#[derive(Clone, Debug)]
pub enum Pattern {
    Glob(String),
    Regex(Arc<regex_lite::Regex>),
}

/// The regex body of `text` when it is written `/…/`.
fn regex_body(text: &str) -> Option<&str> {
    (text.len() >= 2)
        .then(|| text.strip_prefix('/')?.strip_suffix('/'))
        .flatten()
}

impl Pattern {
    /// The pattern `text` writes, or why it isn't one.
    pub fn read(text: &str) -> Result<Pattern, String> {
        let Some(body) = regex_body(text) else {
            return Ok(Pattern::Glob(text.to_owned()));
        };
        regex_lite::RegexBuilder::new(body)
            .size_limit(REGEX_LIMIT)
            .nest_limit(NEST_LIMIT)
            .build()
            .map(|r| Pattern::Regex(Arc::new(r)))
            .map_err(|e| {
                let m = e.to_string();
                if m.contains("size limit") || m.contains("exceeds") || m.contains("too big") {
                    format!("the regex /{body}/ compiles past 1 MiB")
                } else {
                    format!("/{body}/ isn't a regex: {m}")
                }
            })
    }

    /// Whether `name` matches: a glob whole, a regex anywhere unless it
    /// anchors itself.
    pub fn is_match(&self, name: &str) -> bool {
        match self {
            Pattern::Glob(g) => crate::standards::matches_whole(g, name),
            Pattern::Regex(r) => r.is_match(name),
        }
    }
}

static COMPILED: Mutex<BTreeMap<String, Arc<regex_lite::Regex>>> = Mutex::new(BTreeMap::new());

/// Whether `name` matches the pattern `text`; a regex that doesn't read
/// matches nothing (rule files report it at load, never per subject).
pub fn matches(text: &str, name: &str) -> bool {
    let Some(_) = regex_body(text) else {
        return crate::standards::matches_whole(text, name);
    };
    let cached = COMPILED.lock().ok().and_then(|m| m.get(text).cloned());
    let regex = match cached {
        Some(r) => r,
        None => match Pattern::read(text) {
            Ok(Pattern::Regex(r)) => {
                if let Ok(mut m) = COMPILED.lock() {
                    if m.len() >= CACHED {
                        m.clear();
                    }
                    m.insert(text.to_owned(), r.clone());
                }
                r
            }
            _ => return false,
        },
    };
    regex.is_match(name)
}

/// Why `text` isn't a pattern, when it isn't.
pub fn fault(text: &str) -> Option<String> {
    regex_body(text).and_then(|_| Pattern::read(text).err())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_is_a_glob_or_a_slashed_regex() {
        let g = Pattern::read("LED#").unwrap();
        assert!(g.is_match("LED12") && !g.is_match("LEDX"));
        let r = Pattern::read("/^[A-Z]+_N$/").unwrap();
        assert!(r.is_match("RESET_N") && !r.is_match("RESET"));
        // A regex matches anywhere unless it anchors itself.
        assert!(Pattern::read("/_N/").unwrap().is_match("A_N_B"));
        assert!(matches("/^[A-Z]+_N$/", "RESET_N") && !matches("/^[A-Z]+_N$/", "reset"));
        assert!(matches("led#", "LED3"));
        // A lone slash is a glob.
        assert!(matches("/", "/"));
    }

    #[test]
    fn a_regex_too_large_or_broken_is_refused_once() {
        let e = Pattern::read("/(/").unwrap_err();
        assert!(e.contains("regex"), "{e}");
        let huge = format!("/{}/", "(a|b)".repeat(60_000));
        let e = Pattern::read(&huge).unwrap_err();
        assert!(e.contains("1 MiB"), "{e}");
        assert!(fault("/(/").is_some() && fault("A*").is_none());
        assert!(!matches("/(/", "("));
    }
}
