//! Credentials kept out of what a fetch says (#2186). A URL can carry one
//! as `user:password@`, in its query, or in the path of a redirect, and a
//! cause under gix's own error can quote any URL the fetch met. Errors
//! reach agents, logs and issue reports, so URLs in them go through here.

/// `url`, the whole of it one URL, with its credentials written `***`: an
/// HTTP URL's user and password, another scheme's password
/// (`ssh://git@host` names no secret), and any query.
pub fn url(url: &str) -> String {
    match url.contains("://") {
        true => hidden(url),
        false => url.to_owned(),
    }
}

/// `text`, a failed fetch's words, without the credentials of `own`, the
/// URL asked for: `own` as [`url()`] writes it, and what it holds taken
/// out wherever else it stands. Every other HTTP URL (a redirect's, or one
/// Git's configuration put in its place) is cut to its scheme and host:
/// any part of such a URL may be a token.
pub(super) fn reason(text: &str, own: &str) -> String {
    let shown = url(own);
    // First, as written: it may hold what ends a URL in a text.
    let text = if shown == own {
        text.to_owned()
    } else {
        text.replace(own, &shown)
    };
    let text = each_url(&text, |u| {
        let asked = u
            .strip_prefix(shown.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']));
        let hidden = hidden(u);
        if asked || !is_http(u) {
            return hidden;
        }
        let start = hidden.find("://").expect("a URL") + 3;
        match hidden[start..].find(['/', '?', '#']) {
            Some(i) => format!("{}/***", &hidden[..start + i]),
            None => hidden,
        }
    });
    secrets(own)
        .iter()
        .fold(text, |text, s| without_word(&text, s))
}

/// The shortest user name or query value taken out of a text wherever it stands: a token
/// is longer, and a name such as `git` is a word of the text's own.
const TOKEN: usize = 12;

/// What in `url` may be a secret, as written and percent-decoded, longest
/// first: its password, its query, and an HTTP URL's user name and the
/// query's values where long enough for a token ([`TOKEN`]).
fn secrets(url: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(start) = url.find("://").map(|i| i + 3) else {
        return out;
    };
    let rest = &url[start..];
    let at = user_part(url);
    if let Some(at) = at {
        let (user, password) = rest[..at].split_once(':').unwrap_or((&rest[..at], ""));
        out.push(password.to_owned());
        if is_http(url) && user.len() >= TOKEN {
            out.push(user.to_owned());
        }
    }
    let after = &rest[at.map_or(0, |i| i + 1)..];
    if let Some((_, query)) = after.split_once(['?', '#']) {
        out.push(query.to_owned());
        out.extend(
            query
                .split(['&', '#'])
                .filter_map(|q| Some(q.split_once('=')?.1.to_owned()))
                .filter(|v| v.len() >= TOKEN),
        );
    }
    let decoded: Vec<String> = out.iter().map(|s| decoded(s)).collect();
    out.extend(decoded);
    out.retain(|s| !s.is_empty());
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out.dedup();
    out
}

/// `s` with each `%XX` the byte it writes.
fn decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `text` with `***` for each `word` that isn't part of a longer one.
fn without_word(text: &str, word: &str) -> String {
    let mut out = String::new();
    let mut done = 0;
    for (i, _) in text.match_indices(word) {
        let end = i + word.len();
        let inside = text[..i].ends_with(char::is_alphanumeric)
            && word.starts_with(char::is_alphanumeric)
            || text[end..].starts_with(char::is_alphanumeric)
                && word.ends_with(char::is_alphanumeric);
        if !inside {
            out.push_str(&text[done..i]);
            out.push_str("***");
            done = end;
        }
    }
    out.push_str(&text[done..]);
    out
}

fn is_http(url: &str) -> bool {
    let scheme = url.split("://").next().unwrap_or_default();
    scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
}

/// `text` with each `scheme://…` in it, up to a space or a quote, as
/// `with` writes it.
fn each_url(text: &str, with: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let scheme = rest[..at]
            .rfind(|c: char| !c.is_ascii_alphanumeric() && !"+-.".contains(c))
            .map_or(0, |i| {
                i + rest[i..].chars().next().map_or(1, char::len_utf8)
            });
        let ends = |c: char| c.is_whitespace() || c.is_control() || "\"'`<>".contains(c);
        let end = |from: usize| rest[from..].find(ends).map_or(rest.len(), |i| from + i);
        // A user or password may hold a quote: the URL then goes on past
        // it to its `@`, before any space or `/`.
        let host = at + 3;
        let user = rest[host..]
            .find(|c: char| c == '/' || c.is_whitespace() || c.is_control())
            .map_or(&rest[host..], |i| &rest[host..host + i])
            .rfind('@');
        let end = end(user.map_or(at, |i| host + i));
        out.push_str(&rest[..scheme]);
        out.push_str(&with(&rest[scheme..end]));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Where the `@` ending `url`'s user and password is, counted from after
/// its `://`. As Git reads a URL, its host ends at the first `/`, and a
/// `?` or `#` before the `@` is part of a password. A password holding a
/// bare `/` moves the `@` past the first one: what stands before it is
/// then no host, as it holds a `?` or `#`, or its port is no number.
fn user_part(url: &str) -> Option<usize> {
    let rest = &url[url.find("://")? + 3..];
    let authority = rest.split('/').next().unwrap_or_default();
    authority.rfind('@').or_else(|| {
        let port = |p: &str| p.ends_with(']') || p.bytes().all(|b| b.is_ascii_digit());
        let no_host = authority.contains(['?', '#'])
            || authority.rsplit_once(':').is_some_and(|(_, p)| !port(p));
        rest.rfind('@').filter(|_| no_host)
    })
}

/// One URL as [`url()`] writes it.
fn hidden(url: &str) -> String {
    let (scheme, rest) = url.split_at(url.find("://").expect("a URL") + 3);
    let (user, rest) = match user_part(url) {
        None => (String::new(), rest),
        Some(i) => {
            let user = match rest[..i].split_once(':') {
                _ if is_http(url) => "***".to_owned(),
                Some((name, _)) => format!("{name}:***"),
                None => rest[..i].to_owned(),
            };
            (user, &rest[i..])
        }
    };
    let rest = match rest.find(['?', '#']) {
        Some(i) => format!("{}***", &rest[..=i]),
        None => rest.to_owned(),
    };
    format!("{scheme}{user}{rest}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn urls_lose_their_credentials_and_nothing_else() {
        for (from, to) in [
            (
                "https://github.com/acme/lib.git",
                "https://github.com/acme/lib.git",
            ),
            ("https://tok@github.com/a/b", "https://***@github.com/a/b"),
            ("https://u:p@h:8443/a@b", "https://***@h:8443/a@b"),
            ("https://u:p@q@h/a", "https://***@h/a"),
            ("https://u:p/q@h/a", "https://***@h/a"),
            ("HTTPS://u:p@h/a", "HTTPS://***@h/a"),
            ("http://127.0.0.1:80/a@b", "http://127.0.0.1:80/a@b"),
            ("https://h/a?token=x#y", "https://h/a?***"),
            // What ends a URL in a text is part of this one.
            ("https://t'k@h/a", "https://***@h/a"),
            ("https://u:p'q@h/a", "https://***@h/a"),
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
            ("/srv/lib", "/srv/lib"),
            ("", ""),
        ] {
            assert_eq!(super::url(from), to, "{from}");
        }
    }

    #[test]
    fn a_reason_keeps_the_url_asked_for_and_only_the_host_of_others() {
        let own = "https://t@h/a";
        for (from, to) in [
            (
                "no \"https://t@h/a/info/refs?x=t\", no",
                "no \"https://***@h/a/info/refs?***\", no",
            ),
            ("é https://t@h/ab", "é https://***@h/***"),
            (
                "to https://k@o.example/t/x then http://z",
                "to https://***@o.example/*** then http://z",
            ),
            ("over ssh://git@h/a", "over ssh://git@h/a"),
        ] {
            assert_eq!(super::reason(from, own), to, "{from}");
        }
    }

    /// What the URL asked for holds, out of any URL: as written, decoded,
    /// and past what ends a URL in a text. A short user name is a word.
    #[test]
    fn a_reason_loses_what_the_url_asked_for_holds() {
        for (own, from, to) in [
            (
                "https://longtoken-1234@h/a",
                "username=longtoken-1234 at h",
                "username=*** at h",
            ),
            (
                "https://long%27token-1@h/a",
                "for long'token-1, long%27token-1",
                "for ***, ***",
            ),
            ("https://me:p%40q@h/a", "p@q or p%40q", "*** or ***"),
            (
                "https://git:pw@h/a",
                "git says pw, not pws",
                "git says ***, not pws",
            ),
            (
                "https://h/a?t=longtoken-1234&v=2",
                "2: longtoken-1234; t=longtoken-1234&v=2",
                "2: ***; ***",
            ),
            ("ssh://git:pw@h/a", "git: pw", "git: ***"),
            (
                "https://t'k@h/a",
                "no \"https://t'k@h/a/info/refs\"",
                "no \"https://***@h/a/info/refs\"",
            ),
            (
                "https://h/a",
                "to 'https://u:p'q@h/b' now",
                "to 'https://***@h/***' now",
            ),
            ("", "as it was", "as it was"),
            ("/srv/a", "/srv/a isn't there", "/srv/a isn't there"),
        ] {
            assert_eq!(super::reason(from, own), to, "{own}: {from}");
        }
    }
}
