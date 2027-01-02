//! The declared detail keys, printed from the table (design 698): a change
//! to what a code's details hold is reviewed here like any golden.
//! `UPDATE_GOLDEN=1 cargo test -p ryu-doc --test details` after a
//! deliberate change, then review the diff.

use ryu_doc::error::details;
use std::path::PathBuf;

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

#[test]
fn the_details_golden() {
    let text = details::golden();
    let path = golden("details.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        want == text,
        "tests/golden/details.txt is out of step with the table: run \
         UPDATE_GOLDEN=1 cargo test -p ryu-doc --test details and review the diff"
    );
}
/// How many codes may be undeclared: the list's length when 33.E wrote
/// it. It only goes down. A new code declares its keys in
/// `crates/ryu-doc/src/error/details.rs`, never gets a line here, and
/// declaring an old one takes its line out and this down with it (design
/// 698, question 1014).
const MOST: usize = 363;

#[test]
fn the_undeclared_list_only_shrinks() {
    use ryu_doc::error::Code;
    let undeclared: Vec<String> = Code::ALL
        .iter()
        .filter(|c| c.keys().is_none())
        .map(|c| details::name(*c))
        .collect();
    let path = golden("undeclared.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        let text: String = undeclared.iter().map(|c| format!("{c}\n")).collect();
        std::fs::write(&path, text).unwrap();
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let listed: Vec<String> = text.lines().map(str::to_owned).collect();
    let new: Vec<&String> = undeclared.iter().filter(|c| !listed.contains(c)).collect();
    assert!(
        new.is_empty(),
        "new codes declare their detail keys in crates/ryu-doc/src/error/details.rs: {new:?}"
    );
    let gone: Vec<&String> = listed.iter().filter(|c| !undeclared.contains(c)).collect();
    assert!(
        gone.is_empty(),
        "declared now: take their lines out of tests/golden/undeclared.txt and lower MOST: {gone:?}"
    );
    assert_eq!(listed, undeclared, "undeclared.txt is in Code::ALL's order");
    assert!(
        listed.len() <= MOST,
        "{} codes undeclared, at most {MOST}: the list only shrinks",
        listed.len()
    );
}

/// Where the bracket opening at `open` closes, strings, characters and
/// comments skipped.
fn close(s: &[u8], open: usize) -> usize {
    let (mut i, mut depth) = (open, 0usize);
    while i < s.len() {
        match s[i] {
            b'"' => {
                // `r"…"` and `r#"…"#` end at a quote with as many hashes.
                let hashes = s[..i].iter().rev().take_while(|c| **c == b'#').count();
                let raw = i > hashes && s[i - hashes - 1] == b'r';
                i += 1;
                while i < s.len() {
                    if !raw && s[i] == b'\\' {
                        i += 1;
                    } else if s[i] == b'"'
                        && (!raw || s[i + 1..].iter().take(hashes).all(|c| *c == b'#'))
                    {
                        break;
                    }
                    i += 1;
                }
            }
            b'/' if s.get(i + 1) == Some(&b'/') => {
                while i < s.len() && s[i] != b'\n' {
                    i += 1;
                }
            }
            b'\'' => {
                // A character, not a lifetime: `'x'`, `'\n'`, `'é'`.
                let rest = &s[i + 1..];
                let end = if rest.first() == Some(&b'\\') {
                    rest.iter().skip(2).position(|c| *c == b'\'').map(|n| n + 2)
                } else {
                    let n = std::str::from_utf8(&rest[..rest.len().min(4)])
                        .or_else(|e| std::str::from_utf8(&rest[..e.valid_up_to()]))
                        .ok()
                        .and_then(|t| t.chars().next())
                        .map_or(1, char::len_utf8);
                    (rest.get(n) == Some(&b'\'')).then_some(n)
                };
                i += end.map_or(0, |n| n + 1);
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    panic!("a bracket never closes");
}

/// Past white space and line comments.
fn skip(s: &[u8], mut i: usize) -> usize {
    loop {
        while s.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if !s[i..].starts_with(b"//") {
            return i;
        }
        while i < s.len() && s[i] != b'\n' {
            i += 1;
        }
    }
}

/// Each call in `text` that makes an error or a finding of a code it names
/// (`Error::new(if a { Code::X } else { Code::Y }, …)`, and any call whose
/// first argument is a code: `Fault::warning(Code::X, …)`, a helper's
/// `fail(Code::X, …)`), with the literal keys its own chain of
/// `.with("…", …)` adds: the line, the codes and the keys.
fn sent(text: &str) -> Vec<(usize, Vec<String>, Vec<String>)> {
    let s = text.as_bytes();
    let word = |t: &str| -> String {
        t.chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect()
    };
    // Every `(` right after a name, once, with its first argument.
    let calls = text.match_indices('(').filter_map(|(open, _)| {
        let before = open.checked_sub(1).map(|i| s[i])?;
        if !(before.is_ascii_alphanumeric() || before == b'_') {
            return None;
        }
        let at = skip(s, open + 1);
        let first = if text[..open].ends_with("Error::new") {
            text[at..].split(',').next()?
        } else {
            let end =
                text[at..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))?;
            s[skip(s, at + end)..].starts_with(b",").then_some(())?;
            &text[at..at + end]
        };
        let codes: Vec<String> = first.split("Code::").skip(1).map(word).collect();
        (!codes.is_empty()).then_some((open, codes))
    });
    let mut out = Vec::new();
    for (open, codes) in calls {
        let mut keys = Vec::new();
        let mut i = skip(s, close(s, open) + 1);
        while s[i..].starts_with(b".with(") {
            let open = i + ".with".len();
            let k = skip(s, open + 1);
            if s[k] == b'"' {
                keys.push(word(&text[k + 1..]));
            }
            i = skip(s, close(s, open) + 1);
        }
        if !keys.is_empty() {
            out.push((text[..open].matches('\n').count() + 1, codes, keys));
        }
    }
    out
}

#[test]
fn the_scan_reads_a_chain() {
    let text = r##"
        // one
        Error::new(Code::NotFound, format!("a ) {x:?} \" ("))
            // why
            .with("part", f(')', "b)", 'é'))
            .with(
                "near",
                r#"a " ) "#,
            )
            .with(key, 1)
            .with("step", x::<'static>()),
        ryu_doc::Error::new(if a { Code::Io } else { Code::Usage }, "m").with("path", p);
        Error::new(code, "m").with("unread", 1);
        fail(crate::Code::Io, "m").with("path", p); f(Code::Io).with("none", 1);
        Note::warning(
            Code::Usage, // why
            "m").with("hint", 1);
        match x { Code::Io => Error::new(Code::Io, "bare"), }
    "##;
    let codes = |c: &[&str]| c.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        sent(text),
        [
            (3, codes(&["NotFound"]), codes(&["part", "near", "step"])),
            (12, codes(&["Io", "Usage"]), codes(&["path"])),
            (14, codes(&["Io"]), codes(&["path"])),
            (15, codes(&["Usage"]), codes(&["hint"])),
        ]
    );
}

/// Every key an error is made with in the sources is one its code declares
/// (#2848): a test may never raise that error, and a debug build panics on
/// it. This reads the chains of [`sent`]; a code or key held in a variable,
/// or a key added later, is checked by `Error::with` as a test makes the
/// error.
#[test]
fn every_key_the_sources_send_is_declared() {
    use ryu_doc::error::Code;
    let of: std::collections::HashMap<String, Code> =
        Code::ALL.iter().map(|c| (format!("{c:?}"), *c)).collect();
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&crates)
        .unwrap()
        .map(|e| e.unwrap().path().join("src"))
        .filter(|p| p.is_dir())
        .collect();
    let (mut read, mut bad) = (0, Vec::new());
    while let Some(folder) = folders.pop() {
        for e in std::fs::read_dir(&folder).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().is_none_or(|x| x != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (line, codes, keys) in sent(&text) {
                read += keys.len();
                for c in codes.iter().filter_map(|c| of.get(c)) {
                    for k in &keys {
                        if c.keys().is_some() && details::find(*c, k).is_none() {
                            let file = path.strip_prefix(&crates).unwrap().display();
                            bad.push(format!("{} `{k}` at {file}:{line}", details::name(*c)));
                        }
                    }
                }
            }
        }
    }
    bad.sort();
    assert!(
        bad.is_empty(),
        "declare each in crates/ryu-doc/src/error/details.rs, or fix the call:\n{}",
        bad.join("\n")
    );
    assert!(
        read > 2000,
        "only {read} keys read: the scan has gone blind"
    );
}
