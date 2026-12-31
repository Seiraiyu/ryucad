//! Credentials kept out of what a fetch says (#2186). A URL can carry one
//! as `user:password@`, in its query, or in the path of a redirect, and a
//! cause under gix's own error can quote any URL the fetch met. Errors
//! reach agents, logs and issue reports, so URLs in them go through here.

/// `url` with its credentials written `***`: an HTTP URL's user and
/// password, another scheme's password (`ssh://git@host` names no secret),
/// and any query.
pub fn url(url: &str) -> String {
    each_url(url, hidden)
}

/// `text`, a failed fetch's words, with `own`, the URL asked for, as
/// [`url()`] writes it, and every other HTTP URL (a redirect's, or one Git's
/// configuration put in its place) cut to its scheme and host: any part of
/// such a URL may be a token.
pub(super) fn reason(text: &str, own: &str) -> String {
    each_url(text, |u| {
        let asked = u
            .strip_prefix(own)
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
    })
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
        let end = rest[at..]
            .find(|c: char| c.is_whitespace() || c.is_control() || "\"'`<>".contains(c))
            .map_or(rest.len(), |i| at + i);
        out.push_str(&rest[..scheme]);
        out.push_str(&with(&rest[scheme..end]));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// One URL as [`url()`] writes it.
fn hidden(url: &str) -> String {
    let start = url.find("://").expect("a URL") + 3;
    let (scheme, rest) = url.split_at(start);
    let (rest, more) = match rest.find(['?', '#']) {
        Some(i) => (&rest[..i], format!("{}***", &rest[i..=i])),
        None => (rest, String::new()),
    };
    let slash = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..slash];
    // Where `user:password` ends. A password holding a bare `/` moves the
    // `@` past the first one: what stands before it is then no host, as
    // its port is no number.
    let at = authority.rfind('@').or_else(|| {
        let (_, port) = authority.rsplit_once(':')?;
        let port = port.bytes().all(|b| b.is_ascii_digit());
        rest.rfind('@').filter(|_| !port)
    });
    let rest = match at {
        Some(i) if is_http(url) => format!("***{}", &rest[i..]),
        Some(i) => match rest[..i].split_once(':') {
            Some((user, _)) => format!("{user}:***{}", &rest[i..]),
            None => rest.to_owned(),
        },
        None => rest.to_owned(),
    };
    format!("{scheme}{rest}{more}")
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
            ("ssh://git@h/a", "ssh://git@h/a"),
            ("ssh://git:p@h/a", "ssh://git:***@h/a"),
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
}
