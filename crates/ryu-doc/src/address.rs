//! Credentials in the address of a Git repository (#2687): whether one
//! holds any, the address with them written `***`, and every credential
//! this process has met, taken out of what it says. The manifest and the
//! lock are committed, so a credential in one is read by everyone who can
//! read the repository; the files keep an address as it was written.
//!
//! An address is `scheme://[user[:password]@]host[:port]/path`, Git's
//! short `[user@]host:path`, or a path.

use crate::error::{Code, Error};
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
    let user = &url[start..start + user_part(url)?];
    if user.contains(':') {
        Some(Held::Password)
    } else {
        (is_http(url) && !user.is_empty()).then_some(Held::User)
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
        Held::User => {
            "the address holds a user name, committed with the project, and some hosts take an access token there: if it is one, revoke it, write the address without it and use Git's stored login instead (a credential helper)"
        }
    };
    Some(Error::new(Code::DependencyUrlCredential, why))
}

/// Each address, or start of one, met with a credential in it, and what to
/// write for it.
static MET: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());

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
        let q = serde_json::Value::from(s).to_string();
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
