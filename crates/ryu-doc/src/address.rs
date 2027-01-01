//! Credentials in the address of a Git repository (#2687): whether one
//! holds any, the address with them written `***`, and every credential
//! this process has met, taken out of what it says. The manifest and the
//! lock are committed, so a credential in one is read by everyone who can
//! read the repository; the files keep an address as it was written.
//!
//! An address is `scheme://[user[:password]@]host[:port]/path`, Git's
//! short `[user@]host:path`, or a path.

use crate::error::{Code, Error};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::RwLock;

/// What an address holds beside where the repository is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// A password, an empty one too.
    Password,
    /// An HTTP user name alone. Several hosts take an access token there,
    /// and nothing tells one from a name.
    User,
    /// A token in an HTTP query, told by its parameter's name.
    Query,
}

/// The query parameters whose value is a credential, in lower case and
/// with `_` for `-`. Only names that mean nothing else: a warning about a
/// harmless one would teach people to pass over it.
const TOKENS: [&str; 13] = [
    "access_token",
    "api_key",
    "apikey",
    "auth_token",
    "client_secret",
    "job_token",
    "oauth_token",
    "passwd",
    "password",
    "personal_access_token",
    "private_token",
    "secret",
    "token",
];

/// Whether the HTTP URL `url` has one of [`TOKENS`] in its query.
fn has_token(url: &str) -> bool {
    let query = url.split_once('?').map_or("", |(_, q)| q);
    query.split(['&', ';', '#']).any(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or_default();
        let name = name.to_ascii_lowercase().replace('-', "_");
        !value.is_empty() && TOKENS.contains(&name.as_str())
    })
}

pub fn is_http(url: &str) -> bool {
    let scheme = url.split("://").next().unwrap_or_default();
    scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
}

/// Where the `@` ending `url`'s user and password is, counted from after
/// its `://`. As Git reads a URL, its host ends at the first `/`, and a
/// `?` or `#` before the `@` is part of a password. A password holding a
/// bare `/` moves the `@` past the first one: what stands before it is
/// then no host, as it holds a `?` or `#`, or its port is no number.
pub fn user_part(url: &str) -> Option<usize> {
    let rest = &url[url.find("://")? + 3..];
    let authority = rest.split('/').next().unwrap_or_default();
    authority.rfind('@').or_else(|| {
        let port = |p: &str| p.ends_with(']') || p.bytes().all(|b| b.is_ascii_digit());
        let no_host = authority.contains(['?', '#'])
            || authority.rsplit_once(':').is_some_and(|(_, p)| !port(p));
        rest.rfind('@').filter(|_| no_host)
    })
}

/// Where the password of a short address (`user:password@host:path`) is.
/// Git itself takes `user` for the host there. `user@host:path` has none,
/// nor has a path.
fn short_password(url: &str) -> Option<std::ops::Range<usize>> {
    let head = url.split(['/', '\\']).next().unwrap_or_default();
    let colon = head.find(':')?;
    if colon == 0 || head.starts_with('[') || head[..colon].contains('@') {
        return None;
    }
    let host = head.rfind(':').filter(|i| *i > colon)?;
    let at = head[..host].rfind('@').filter(|i| *i > colon)?;
    Some(colon + 1..at)
}

/// What `url` holds that may be a credential. A user name alone in an
/// `ssh://` or short address (`git@host:path`) is how those are written.
pub fn held(url: &str) -> Option<Held> {
    if !url.contains("://") {
        return short_password(url).map(|_| Held::Password);
    }
    let start = url.find("://")? + 3;
    let user = user_part(url).map_or("", |at| &url[start..start + at]);
    if user.contains(':') {
        Some(Held::Password)
    } else if !is_http(url) {
        None
    } else if !user.is_empty() {
        Some(Held::User)
    } else {
        has_token(url).then_some(Held::Query)
    }
}

/// `url`, the whole of it one address, with its credentials written `***`:
/// an HTTP URL's user, password and query, and any other's password.
pub fn masked(url: &str) -> String {
    let Some(start) = url.find("://").map(|i| i + 3) else {
        return match short_password(url) {
            Some(p) => format!("{}***{}", &url[..p.start], &url[p.end..]),
            None => url.to_owned(),
        };
    };
    let (scheme, rest) = url.split_at(start);
    let (user, rest) = match user_part(url) {
        None => (String::new(), rest),
        Some(i) => (masked_user(url, &rest[..i]), &rest[i..]),
    };
    let rest = match rest.find(['?', '#']).filter(|_| is_http(url)) {
        Some(i) => format!("{}***", &rest[..=i]),
        None => rest.to_owned(),
    };
    format!("{scheme}{user}{rest}")
}

/// [`masked`] for an address that may be mistyped, as one a fetch failed
/// for: wherever a credential could then be is written `***` too, at the
/// cost of some of a rare address's path. With what was taken out.
pub fn guarded(url: &str) -> (String, Vec<&str>) {
    let b = url.as_bytes();
    let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b"/\\".contains(&b[2]);
    let file = b.len() > 4 && b[..5].eq_ignore_ascii_case(b"file:");
    if drive || file || url.starts_with(['/', '\\', '.']) {
        return (masked(url), Vec::new());
    }
    let at = url.rfind('@');
    // The user's place, as `from..to`.
    let user = match url.split_once("://") {
        Some((scheme, rest)) => {
            let start = scheme.len() + 3;
            let ssh = ["ssh", "git", "git+ssh", "ssh+git"].contains(&scheme);
            // No server first, or a second scheme: read no further.
            let odd = rest.starts_with('/') || rest.contains("://") || !(ssh || is_http(url));
            match user_part(url).map(|i| start + i) {
                _ if odd => at.filter(|at| *at > start).map(|at| (start, at)),
                Some(at) if ssh => {
                    let user = &url[start..at];
                    let name = user.find(':').map_or(start, |i| start + i + 1);
                    let holds = name > start || user.to_ascii_lowercase().contains("%3a");
                    holds.then_some((name, at))
                }
                at => at.map(|at| (start, at)),
            }
        }
        None => at.and_then(|at| match url.find([':', '/', '\\']) {
            Some(i) if b[i] == b':' && i < at => Some((i + 1, at)),
            // `user@host:path`, as those are written.
            Some(i) if b[i] == b':' => None,
            _ => Some((0, at)),
        }),
    };
    let (from, to) = user.unwrap_or((0, 0));
    let mut shown = url[..from].to_owned();
    let mut out = Vec::new();
    if to > from {
        shown.push_str("***");
        out.push(&url[from..to]);
    }
    match url[to..].find(['?', '#']).map(|i| to + i + 1) {
        Some(i) => {
            shown.push_str(&url[to..i]);
            shown.push_str("***");
            out.push(&url[i..]);
        }
        None => shown.push_str(&url[to..]),
    }
    (shown, out)
}

/// The user part `user` of `url`, masked.
fn masked_user(url: &str, user: &str) -> String {
    match user.split_once(':') {
        _ if is_http(url) => "***".to_owned(),
        Some((name, _)) => format!("{name}:***"),
        None => user.to_owned(),
    }
}

/// Why `url` can't be added to a project, if it holds a password. It never
/// repeats the password.
pub fn password_fault(url: &str) -> Option<&'static str> {
    (held(url) == Some(Held::Password)).then_some(
        "the address holds a password, which would be committed with the project: leave the password out and use Git's stored login instead (a credential helper, or an SSH key)",
    )
}

/// `dependency_url_credential`, a warning: what the address `url` of a
/// project's dependency or library holds that shouldn't be committed.
pub fn warning(url: &str) -> Option<Error> {
    let why = match held(url)? {
        Held::Password => {
            "the address holds a password, committed with the project: change that password, as it stays in Git's history, then write the address without it and use Git's stored login instead (a credential helper, or an SSH key)"
        }
        Held::Query => {
            "the address holds an access token in its query, committed with the project: revoke that token, as it stays in Git's history, then write the address without it and use Git's stored login instead (a credential helper)"
        }
        Held::User => {
            "the address holds a user name, committed with the project, and some hosts take an access token there: if it is one, revoke it, write the address without it and use Git's stored login instead (a credential helper)"
        }
    };
    Some(Error::new(Code::DependencyUrlCredential, why))
}

/// Each address, or start of one, met with a credential in it, and what to
/// write for it.
static MET: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());

/// [`note`]s every address in `v`, a file read as JSON, if it is a
/// product's manifest or lock: this project's, or another revision's or
/// side's in a diff or a merge, whose conflicts hold values of their own.
pub(crate) fn note_file(v: &Value) {
    let kind = v.get("kind").and_then(Value::as_str).unwrap_or_default();
    if kind.ends_with(".project") || kind.ends_with(".lock") {
        note_in("", v);
    }
}

fn note_in(key: &str, v: &Value) {
    match v {
        Value::String(s) if is_address(key, s) => note(s),
        Value::Array(a) => a.iter().for_each(|x| note_in(key, x)),
        Value::Object(o) => o.iter().for_each(|(k, x)| note_in(under(key, k), x)),
        _ => {}
    }
}

/// Whether `s`, at `key` of a manifest or a lock, is an address to mask:
/// by its place, or by what it holds wherever it stands.
fn is_address(key: &str, s: &str) -> bool {
    key == "url" || held(s).is_some()
}

/// What stands for the member `k` of the object at `key`: a conflict over
/// an address is kept at a pointer ending in `/url`, and its sides, under
/// names of their own, are addresses too.
fn under<'a>(key: &'a str, k: &'a str) -> &'a str {
    if key == "url" || k.ends_with("/url") {
        "url"
    } else {
        k
    }
}

/// Every address in `v`, the member `key` of a manifest or a lock, as
/// [`noted`] writes it.
pub fn note_all(key: &str, v: &mut Value, product: &str) {
    match v {
        Value::String(s) if is_address(key, s) => *s = noted(s, product),
        Value::Array(a) => a.iter_mut().for_each(|x| note_all(key, x, product)),
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                note_all(under(key, k), x, product);
            }
        }
        _ => {}
    }
}

/// `text`, a file that isn't JSON (a manifest with a slip in it, or with
/// Git's conflict markers), with every address in its strings as
/// [`noted`] writes it: whatever could be one, as its place isn't known. Any other product's file is left as it is.
pub fn noted_text(text: &str, product: &str) -> String {
    if ![".project\"", ".lock\""].iter().any(|k| text.contains(k)) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        while let Some(open) = rest.find('"') {
            let inside = &rest[open + 1..];
            let mut escaped = false;
            let close = inside.find(|c| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            });
            // One left open goes on to the end of its line.
            let end = close.map_or(rest.trim_end().len(), |i| open + i + 2);
            let body = &rest[open + 1..close.map_or(end, |i| open + 1 + i)];
            let s = serde_json::from_str(&format!("\"{body}\"")).unwrap_or(body.to_owned());
            out.push_str(&rest[..open]);
            if masked(&s) != s {
                out.push_str(&Value::from(noted(&s, product)).to_string());
            } else {
                out.push_str(&rest[open..end]);
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
    }
    out
}

/// What to say of a change at the pointer `at` of a manifest, from `a` to
/// `b`, that looks like none once both are masked.
pub fn credential_changed(at: &str, a: &Value, b: &Value) -> Option<&'static str> {
    let of_repository = at.starts_with("/dependencies/") || at.starts_with("/libraries/");
    let (a, b) = (a.as_str()?, b.as_str()?);
    (of_repository && at.ends_with("/url") && a != b && masked(a) == masked(b))
        .then_some("the credential in the address changed; neither one is shown")
}

/// `url` for `git diff`, which is given one side at a time and so can't
/// say that the credential changed: masked, with a note that `product`'s
/// own `diff` can. Nothing derived from the credential is shown.
pub fn noted(url: &str, product: &str) -> String {
    let shown = masked(url);
    if shown == url {
        return shown;
    }
    format!("{shown} (credential hidden; `{product} diff` says whether it changed)")
}

/// Has [`redact`] mask `url` from now on, if it holds a credential: every
/// address read from a manifest, a lock or a request comes here.
pub fn note(url: &str) {
    let shown = masked(url);
    if shown == url {
        return;
    }
    let mut met = vec![(url.to_owned(), shown)];
    // Its start alone, as the address may be written another way after it.
    if held(url).is_some()
        && let Some(start) = url.find("://").map(|i| i + 3)
        && let Some(at) = user_part(url)
    {
        let user = masked_user(url, &url[start..start + at]);
        met.push((
            url[..=start + at].to_owned(),
            format!("{}{user}@", &url[..start]),
        ));
    }
    // As JSON writes them.
    let json = |s: &str| {
        let q = Value::from(s).to_string();
        q[1..q.len() - 1].to_owned()
    };
    for (from, to) in met.clone() {
        met.push((json(&from), json(&to)));
    }
    let known = |m: &BTreeMap<String, String>| met.iter().all(|(from, _)| m.contains_key(from));
    if !known(&MET.read().unwrap_or_else(|p| p.into_inner())) {
        MET.write().unwrap_or_else(|p| p.into_inner()).extend(met);
    }
}

/// `text`, plain or JSON, with each address [`note`]d in it masked: what
/// every answer, notification and line on a terminal goes through.
pub fn redact(text: &str) -> Cow<'_, str> {
    let met = MET.read().unwrap_or_else(|p| p.into_inner());
    if met.is_empty() {
        return Cow::Borrowed(text);
    }
    // The longest first: a whole address, then the start of one.
    let mut here: Vec<_> = met
        .iter()
        .filter(|(from, _)| text.contains(*from))
        .collect();
    here.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    let mut out = Cow::Borrowed(text);
    for (from, to) in here {
        out = Cow::Owned(out.replace(from, to));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_told_from_a_port_a_path_and_a_user() {
        use Held::*;
        for (url, want) in [
            ("https://github.com/acme/lib.git", None),
            ("https://h:8443/a", None),
            ("https://me@h/a", Some(User)),
            ("https://me@h:8443/a", Some(User)),
            ("HTTPS://me@h/a", Some(User)),
            ("https://me%3Ax@h/a", Some(User)),
            ("https://me:p@h/a", Some(Password)),
            ("https://me:p@h:8443/a@b", Some(Password)),
            ("https://me:@h/a", Some(Password)),
            ("https://:p@h/a", Some(Password)),
            ("https://me:p%40q%2F@h/a", Some(Password)),
            ("https://me:p/q@h/a", Some(Password)),
            ("https://me:p?q@h/a", Some(Password)),
            ("https://h/a@b:c", None),
            ("http://[::1]/a@b", None),
            ("http://[::1]:80/a@b", None),
            ("http://me@[::1]:80/a", Some(User)),
            ("ssh://git@h/a", None),
            ("ssh://git@h:22/a", None),
            ("ssh://git:22@h/a", Some(Password)),
            ("ssh://git:@h/a", Some(Password)),
            ("git://me:p@h/a", Some(Password)),
            ("git@github.com:acme/lib.git", None),
            ("git@h:a@b:c", None),
            ("git@[::1]:a", None),
            ("[::1]:a@b:c", None),
            ("host:lib.git", None),
            ("host:lib@2/a:b", None),
            ("git:p@h:lib.git", Some(Password)),
            ("file:///srv/a:b@c", None),
            ("file://C:/a@b", None),
            ("C:/git/a@b:c", None),
            ("C:\\git\\a@b:c", None),
            ("/srv/git/a:b@c:d", None),
            ("", None),
        ] {
            assert_eq!(held(url), want, "{url}");
            assert_eq!(password_fault(url).is_some(), want == Some(Password));
            assert_eq!(warning(url).is_some(), want.is_some());
        }
    }

    #[test]
    fn addresses_lose_their_credentials_and_nothing_else() {
        for (from, to) in [
            ("https://github.com/a/b.git", "https://github.com/a/b.git"),
            ("https://tok@h/a", "https://***@h/a"),
            ("https://u:p@h:8443/a@b", "https://***@h:8443/a@b"),
            ("https://u:p@q@h/a", "https://***@h/a"),
            ("https://u:p/q@h/a", "https://***@h/a"),
            ("HTTPS://u:p@h/a", "HTTPS://***@h/a"),
            ("http://127.0.0.1:80/a@b", "http://127.0.0.1:80/a@b"),
            ("https://h/a?token=x#y", "https://h/a?***"),
            // What ends a URL in a text is part of this one.
            ("https://t'k@h/a", "https://***@h/a"),
            ("https://u:p\"q@h/a", "https://***@h/a"),
            ("https://u:p`<q>@h/a", "https://***@h/a"),
            ("https://u:p q@h/a", "https://***@h/a"),
            ("https://u:p?q@h/a", "https://***@h/a"),
            ("https://u:p#q@h/a", "https://***@h/a"),
            ("https://u:p#q/r@h/a", "https://***@h/a"),
            ("https://u?p/r@h/a", "https://***@h/a"),
            ("https://h/a?t=x'y z", "https://h/a?***"),
            ("https://u%27:p%40q@h/a", "https://***@h/a"),
            ("http://[::1]:80/a@b", "http://[::1]:80/a@b"),
            ("http://[::1]/a@b", "http://[::1]/a@b"),
            ("ssh://git@h/a", "ssh://git@h/a"),
            ("ssh://git:p@h/a", "ssh://git:***@h/a"),
            ("ssh://git:p'q r@h/a", "ssh://git:***@h/a"),
            ("ssh://git:p?q@h/a", "ssh://git:***@h/a"),
            ("git@github.com:acme/lib.git", "git@github.com:acme/lib.git"),
            ("git:p@h:lib.git", "git:***@h:lib.git"),
            ("file:///srv/a#b", "file:///srv/a#b"),
            ("/srv/lib", "/srv/lib"),
            ("", ""),
        ] {
            assert_eq!(masked(from), to, "{from}");
        }
    }

    #[test]
    fn a_token_in_a_query_is_told_by_its_name() {
        for (url, want) in [
            ("https://h/a.git?token=x", true),
            ("https://h/a.git?ref=main&Access-Token=x", true),
            ("HTTP://h/a?private_token=x#y", true),
            ("https://h/a?token=", false),
            ("https://h/a?tokens=3&tokenizer=x", false),
            ("https://h/a?service=git-upload-pack&ref=token", false),
            ("https://h/token=x", false),
            ("ssh://git@h/a?token=x", false),
        ] {
            assert_eq!(held(url) == Some(Held::Query), want, "{url}");
            assert_eq!(warning(url).is_some(), want, "{url}");
            assert_eq!(password_fault(url), None, "{url}");
        }
    }

    /// Mistyped, each could hold a credential where it says `pw`.
    #[test]
    fn a_mistyped_address_is_guarded() {
        for (from, to) in [
            ("me:pw@host/path", "me:***@host/path"),
            ("me:p/pw@host:path", "me:***@host:path"),
            ("me:p\\pw@host:path", "me:***@host:path"),
            (":pw@host:path", ":***@host:path"),
            (
                "me@corp.example:pw@host:path",
                "me@corp.example:***@host:path",
            ),
            ("pw@host/path", "***@host/path"),
            ("ssh://me%3Apw@host/x", "ssh://***@host/x"),
            ("ssh://me:pw@host/x", "ssh://me:***@host/x"),
            ("https:/me:pw@host/x", "https:***@host/x"),
            ("https:me:pw@host/x", "https:***@host/x"),
            ("https:///me:pw@host/x", "https://***@host/x"),
            ("https://https://me:pw@host/x", "https://***@host/x"),
            ("https//me:pw@host/x", "***@host/x"),
            ("htps://pw@host/x?t=pw", "htps://***@host/x?***"),
            ("host/a?token=pw", "host/a?***"),
            ("https://pw@host/x?t=pw", "https://***@host/x?***"),
        ] {
            let (shown, out) = guarded(from);
            assert_eq!(shown, to, "{from}");
            assert!(out.iter().any(|s| s.contains("pw")), "{from}: {out:?}");
        }
        for as_it_is in [
            "https://h:8443/a@b",
            "ssh://git@h:22/a",
            "git@h:a/b.git",
            "host:lib.git",
            "file:///srv/a:b@c",
            "C:/git/a:b@c",
            "/srv/a:b@c?d",
            "../a:b@c",
            "",
        ] {
            assert_eq!(guarded(as_it_is), (as_it_is.to_owned(), vec![]));
        }
    }

    /// A conflict keeps each side's address under a name of its own.
    #[test]
    fn a_manifests_addresses_are_masked_wherever_they_stand() {
        let side = |n: &str| format!("https://h/a?key=s3cret-{n}");
        let mut v = serde_json::json!({
            "libraries": {"a": {"url": "https://s3cret@h/a"}},
            "conflicts": {
                "/libraries/a/url": {"base": side("b"), "ours": side("o"), "theirs": side("t")},
                "/libraries/b": {"ours": {"url": side("w")}},
                "/title": {"ours": "git:s3cret@h:a", "theirs": "https://h/?page=2"},
            },
        });
        note_all("", &mut v, "ryux");
        let said = v.to_string();
        assert!(!said.contains("s3cret"), "{said}");
        assert!(said.contains("?page=2"), "{said}");
        assert_eq!(said.matches("`ryux diff`").count(), 6, "{said}");
    }

    #[test]
    fn a_manifest_that_isnt_json_is_masked_as_text() {
        let text = concat!(
            "{\"kind\": \"ryux.project\",\r\n<<<<<<< ours\n",
            "\"url\": \"https://h/a?k=s3cret\", \"path\": \"a\\\"b\"\n=======\n",
            "\"url\": \"https://me:s3cret\\\"s3cret@h/a\"\n>>>>>>> theirs\n",
            "\"base\": \"https://h/a?key=s3cret\", \"url\": \"ssh://git:s3cret@h/a\n",
        );
        let said = noted_text(text, "ryux");
        assert!(!said.contains("s3cret"), "{said}");
        assert_eq!(said.lines().count(), text.lines().count());
        assert!(said.contains("\"path\": \"a\\\"b\"\n=="), "{said}");
        for same in [
            "{\"kind\": \"ryux.project\", \"url\": \"git@h:a\",\n",
            "é\n",
        ] {
            assert_eq!(noted_text(same, "ryux"), same);
        }
        let other = "{\"kind\": \"ryux.part\", \"url\": \"https://h/?a=b\",";
        assert_eq!(noted_text(other, "ryux"), other);
    }

    #[test]
    fn a_manifests_addresses_are_noted_as_it_is_read() {
        let v = serde_json::json!({
            "kind": "ryux.project",
            "dependencies": {"a": {"url": "ssh://git:file-pw@h/a"}},
            "conflicts": {"c1": {"ours": "https://file-user@h/a", "at": "/x"}},
            "properties": {"site": "https://h/file?page=2"},
        });
        let read = |v: &Value| crate::canonical::parse(&v.to_string()).unwrap();
        let other = serde_json::json!({"kind": "ryux.part", "url": "ssh://git:part-pw@h/a"});
        for (v, told) in [(&v, "https://h/file?page=2"), (&other, "part-pw")] {
            let text = read(v).to_string();
            let said = redact(&text);
            assert!(
                !said.contains("file-pw") && !said.contains("file-user"),
                "{said}"
            );
            assert!(said.contains(told), "{said}");
        }
    }

    #[test]
    fn a_change_of_the_credential_alone_is_told_and_not_shown() {
        let (a, b) = ("https://u:one@h/a", "https://u:two@h/a");
        let told = |at: &str, a: &str, b: &str| credential_changed(at, &a.into(), &b.into());
        assert!(told("/dependencies/x/url", a, b).is_some());
        assert!(told("/libraries/x/url", a, b).is_some());
        assert_eq!(told("/libraries/x/url", a, a), None);
        assert_eq!(told("/libraries/x/url", a, "https://h/a"), None);
        assert_eq!(
            told("/properties/x", "https://h/a?p=1", "https://h/a?p=2"),
            None
        );
        assert_eq!(
            noted(a, "ryux"),
            "https://***@h/a (credential hidden; `ryux diff` says whether it changed)"
        );
        assert_eq!(noted(a, "ryux"), noted(b, "ryux"));
        assert_eq!(noted("ssh://git@h/a", "ryux"), "ssh://git@h/a");
    }

    #[test]
    fn a_noted_address_is_masked_in_what_is_said() {
        let url = "https://noted\"user@noted.example/a?k=v";
        let said = format!("at {url}, and {}/b", &url[..url.len() - 6]);
        assert!(matches!(redact(&said), Cow::Borrowed(_)));
        for plain in ["https://noted.example/a", "ssh://git@noted.example/a"] {
            note(plain);
            assert_eq!(redact(plain), plain);
        }
        note(url);
        let want = "at https://***@noted.example/a?***, and https://***@noted.example/b";
        assert_eq!(redact(&said), want);
        let json = serde_json::json!({"url": said}).to_string();
        assert_eq!(redact(&json), serde_json::json!({"url": want}).to_string());
    }
}
