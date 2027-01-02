//! `http.extraHeader` from Git's configuration, for the fetches
//! [`super::http`] makes (#2689): the plain setting and
//! `http.<url>.extraHeader`, matched and combined as Git does, which was
//! measured against Git itself. A header goes to the repository's own
//! server alone: [`Extra::go_to`].

use std::cmp::Ordering;
use std::path::Path;

/// A header's name and value.
pub type Header = (String, String);

/// The headers for a server, and that server: the one the fetch was asked
/// of, whatever a redirect has gix ask later.
pub struct Extra {
    home: Address,
    pub headers: Vec<Header>,
}

impl Extra {
    /// Whether they go with a request to `url`.
    pub fn go_to(&self, url: &str) -> bool {
        Address::parse(url).is_some_and(|u| self.home.same_server(&u))
    }
}

/// An `http(s)://` address in the form Git compares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    https: bool,
    user: Option<String>,
    host: String,
    port: u16,
    /// From its `/`, a query with it; `/` for none.
    path: String,
}

/// How well a setting's URL matches the one fetched, the better the
/// greater: a longer host, then a longer path, then the user named.
type Match = (usize, usize, bool);

impl Address {
    /// `None` for what isn't an `http(s)://` address, or can be read more
    /// than one way: no header is sent for one.
    pub fn parse(url: &str) -> Option<Address> {
        let (scheme, rest) = url.split_once("://")?;
        let https = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => return None,
        };
        if rest.contains('#') {
            return None;
        }
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        let (user, server) = match authority.rsplit_once('@') {
            Some((who, server)) => {
                let user = who.split(':').next().unwrap_or_default();
                if who.contains(['@', '\\']) {
                    return None;
                }
                (Some(escaped(user)?), server)
            }
            None => (None, authority),
        };
        // An IPv6 address holds colons, within its brackets.
        let after = server.rfind(']').map_or(0, |i| i + 1);
        let (host, port) = match server[after..].rfind(':') {
            Some(i) => (&server[..after + i], &server[after + i + 1..]),
            None => (server, ""),
        };
        let port = match port {
            "" if https => 443,
            "" => 80,
            p if p.bytes().all(|b| b.is_ascii_digit()) => p.parse().ok()?,
            _ => return None,
        };
        let host = host.to_ascii_lowercase();
        let known = |b: u8| b.is_ascii_alphanumeric() || b"-_.*:[]".contains(&b);
        if host.is_empty() || !host.bytes().all(known) {
            return None;
        }
        Some(Address {
            https,
            user,
            host,
            port,
            path: settled(&escaped(path)?, true)?,
        })
    }

    /// Whether `other` is on the same server: scheme, host and port.
    fn same_server(&self, other: &Address) -> bool {
        (self.https, &self.host, self.port) == (other.https, &other.host, other.port)
    }

    /// How well `self`, a setting's URL, matches `url`; `None` if not. Git
    /// takes `h.x.` and `h.x` for one host, which may be two servers (a
    /// resolver may add a domain to the second alone), so that counts only
    /// for a setting that `clears`.
    fn matches(&self, url: &Address, clears: bool) -> Option<Match> {
        let named = match &self.user {
            Some(u) if url.user.as_ref() != Some(u) => return None,
            u => u.is_some(),
        };
        if (self.https, self.port) != (url.https, url.port) {
            return None;
        }
        // `*` stands for one whole label.
        let labels = |host| match clears {
            true => str::strip_suffix(host, '.').unwrap_or(host).split('.'),
            false => str::split(host, '.'),
        };
        let (mut ours, mut theirs) = (labels(&self.host), labels(&url.host));
        loop {
            match (ours.next(), theirs.next()) {
                (None, None) => break,
                (Some(a), Some(b)) if a == "*" || a == b => {}
                _ => return None,
            }
        }
        // A path stands for itself and what is under it.
        let path = self.path.strip_suffix('/').unwrap_or(&self.path);
        let rest = url.path.strip_prefix(path)?;
        (rest.is_empty() || rest.starts_with(['/', '?'])).then_some((
            self.host.len(),
            path.len(),
            named,
        ))
    }
}

/// `text` with every character a URL can write plainly written so, and
/// any other as `%XX`; `None` where a `%` starts no such pair.
fn escaped(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        let (b, plain) = if b == b'%' {
            let digit = |b: Option<u8>| (b? as char).to_digit(16);
            let b = (digit(bytes.next())? * 16 + digit(bytes.next())?) as u8;
            (b, b.is_ascii_alphanumeric() || b"-._~".contains(&b))
        } else {
            (b, b.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&b))
        };
        if plain {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Some(out)
}

/// `path` with its `.` and `..` parts taken, those written `%2e` too. One
/// that climbs past its root is `None` if `strict`, as Git has it, else
/// stays at the root, as the URL standard has it.
fn settled(path: &str, strict: bool) -> Option<String> {
    let (path, query) = path.split_at(path.find('?').unwrap_or(path.len()));
    let mut out: Vec<&str> = Vec::new();
    let mut parts = path.split('/').skip(1).peekable();
    while let Some(p) = parts.next() {
        let last = parts.peek().is_none();
        let dots = p.to_ascii_lowercase().replace("%2e", ".");
        match p {
            _ if dots == "." || dots == ".." => {
                if dots == ".." && out.pop().is_none() && strict {
                    return None;
                }
                if last {
                    out.push("");
                }
            }
            p => out.push(p),
        }
    }
    Some(format!("/{}{query}", out.join("/")))
}

/// One `extraHeader` line as curl reads it: `Name: value`, or `Name;` for
/// one with no value. Anything else sends nothing.
fn header(line: &str) -> Option<Header> {
    let line = line.trim();
    let (name, value) = match line.split_once(':') {
        Some((n, v)) if !v.trim().is_empty() => (n, v.trim()),
        None => (line.strip_suffix(';')?, ""),
        _ => return None,
    };
    let name = name.trim();
    (!name.is_empty()).then(|| (name.to_owned(), value.to_owned()))
}

/// The headers for `url` of `settings`, each a setting's URL (`None` for
/// the plain one) and its value, in the order Git reads them. One that
/// matches worse than one before it is passed over, whatever it says; an
/// empty value takes back those so far.
pub fn chosen<'a>(
    url: &Address,
    settings: impl IntoIterator<Item = (Option<&'a str>, &'a str)>,
) -> Vec<Header> {
    let mut best: Match = (0, 0, false);
    let mut out = Vec::new();
    for (of, value) in settings {
        let how = match of {
            None => (0, 0, false),
            Some(u) => match Address::parse(u).and_then(|a| a.matches(url, value.is_empty())) {
                Some(m) => m,
                None => continue,
            },
        };
        if how.cmp(&best) == Ordering::Less {
            continue;
        }
        best = how;
        if value.is_empty() {
            out.clear();
        } else {
            out.extend(header(value));
        }
    }
    out
}

/// The headers `repo`'s configuration (the system's, the user's, the
/// environment's and its own) has for `url`; `None` for no header.
///
/// Fetching for a `project` in a repository, they are that repository's
/// (#2740): a CI checkout keeps its login there. What it includes from its
/// own work tree doesn't count: that could be a committed file, and a
/// project must not choose what a reader's machine sends.
pub fn of(repo: &gix::Repository, project: Option<&Path>, url: &str) -> Option<Extra> {
    let url = Address::parse(url)?;
    let project = project.and_then(|p| ryu_git::discover_upwards(p, false));
    let repo = project.as_ref().unwrap_or(repo);
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let (tree, git) = (repo.workdir().map(real), real(repo.common_dir()));
    let own = real(repo.git_dir());
    let committed = |p: &Path| {
        let p = real(p);
        tree.as_ref().is_some_and(|t| p.starts_with(t))
            && !p.starts_with(&git)
            && !p.starts_with(&own)
    };
    let config = repo.config_snapshot();
    // A repository's own settings count only where gix trusts it.
    let sections = config.plumbing().sections_by_name_and_filter("http", |m| {
        m.source.kind() != gix::config::source::Kind::Repository
            || m.trust == gix::sec::Trust::Full && !m.path.as_deref().is_some_and(committed)
    });
    let settings: Vec<(Option<String>, String)> = sections
        .into_iter()
        .flatten()
        .flat_map(|s| {
            let of = s.header().subsection_name().map(|n| n.to_string());
            let values = s.body().values("extraHeader");
            let each = values.into_iter().map(|v| (of.clone(), v.to_string()));
            each.collect::<Vec<_>>()
        })
        .collect();
    let settings = settings.iter().map(|(u, v)| (u.as_deref(), v.as_str()));
    let headers = chosen(&url, settings);
    (!headers.is_empty()).then_some(Extra { home: url, headers })
}

/// Where a redirect from `from` to `location` goes, its dots settled as
/// the URL standard settles them: a server may take a path as it stands.
/// `None` for one that isn't read.
pub fn redirected(from: &str, location: &str) -> Option<String> {
    let (scheme, rest) = from.split_once("://")?;
    let to = location.split('#').next().unwrap_or_default();
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (server, path) = rest.split_at(end);
    let scheme_of = |u: &str| u.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    let next = if to.is_empty() {
        return None;
    } else if matches!(scheme_of(to).as_deref(), Some("http" | "https")) {
        to.to_owned()
    } else if to.split(['/', '?']).next()?.contains(':') {
        return None;
    } else if to.starts_with("//") {
        format!("{scheme}:{to}")
    } else if to.starts_with('/') {
        format!("{scheme}://{server}{to}")
    } else {
        let path = path.split('?').next().unwrap_or_default();
        let kept = match to.starts_with('?') {
            true => path,
            false => &path[..path.rfind('/').map_or(0, |i| i + 1)],
        };
        let slash = if kept.is_empty() { "/" } else { "" };
        format!("{scheme}://{server}{kept}{slash}{to}")
    };
    let (scheme, rest) = next.split_once("://")?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (server, path) = rest.split_at(end);
    let next = match path.starts_with('/') {
        true => format!("{scheme}://{server}{}", settled(path, false)?),
        false => next,
    };
    Address::parse(&next).map(|_| next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(url: &str, settings: &[(&str, &str)]) -> String {
        let url = Address::parse(url).unwrap();
        let settings = settings.iter().map(|&(u, v)| {
            let of = (!u.is_empty()).then_some(u);
            (of, v)
        });
        let got = chosen(&url, settings);
        got.iter()
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Each row as Git 2.39 sent the headers to a server of its own.
    #[test]
    fn settings_are_chosen_as_git_chooses_them() {
        const U: &str = "http://127.0.0.1:81";
        let u = |p: &str| format!("{U}{p}");
        let url = u("/acme/x.git");
        let rows: &[(&[(&str, &str)], &str)] = &[
            (&[("", "X: a"), ("", "X: b")], "a b"),
            (&[("", "X: a"), ("", ""), ("", "X: b")], "b"),
            (&[("", "X: a"), ("", "")], ""),
            (&[("", "X: p"), (U, "X: u")], "p u"),
            (&[(U, "X: u"), ("", "X: p")], "u"),
            (&[("", "X: p"), (U, ""), (U, "X: u")], "u"),
            (&[(U, "X: u"), ("", ""), ("", "X: p")], "u"),
            (&[("", "X: z"), (&u("/acme"), "X: l"), (U, "X: s")], "z l"),
            (&[("", "X: z"), (U, "X: s"), (&u("/acme"), "X: l")], "z s l"),
            (&[(&u("/acme/"), "X: a"), (&u("/acme"), "X: b")], "a b"),
            (&[(U, "X: e"), ("http://127.0.0.*:81", "X: w")], "e w"),
            (&[(U, "X: e"), ("http://*.*.*.*:81", "X: w")], "e"),
            (&[("http://127.0.0.*:81/acme", "X: w"), (U, "X: e")], "w"),
            (&[("", "X:"), ("", "junk")], ""),
        ];
        for (settings, want) in rows {
            assert_eq!(names(&url, settings), *want, "{settings:?}");
        }
        let bob = "http://bob@127.0.0.1:81";
        let of = format!("{bob}/acme/x.git");
        let rows: &[(&[(&str, &str)], &str)] = &[
            (&[(bob, "X: u"), (U, "X: h")], "u"),
            (&[(U, "X: h"), (bob, "X: u")], "h u"),
            (&[(&u("/acme"), "X: p"), (bob, "X: u")], "p"),
            (&[("http://al@127.0.0.1:81", "X: u")], ""),
            (&[("http://bob:pw@127.0.0.1:81", "X: u")], "u"),
        ];
        for (settings, want) in rows {
            assert_eq!(names(&of, settings), *want, "{settings:?}");
        }
        assert_eq!(names(&url, &[(bob, "X: u")]), "");
        assert_eq!(header("X;"), Some(("X".into(), String::new())));
    }

    /// Each row as `git config --get-urlmatch` answers it.
    #[test]
    fn a_settings_url_matches_what_git_matches() {
        for (of, url, want) in [
            ("http://h.x:80", "http://h.x/a", true),
            ("http://h.x", "http://h.x:80/a", true),
            ("https://h.x:0443", "https://h.x/a", true),
            ("https://h.x:80", "http://h.x/a", false),
            ("https://h.x:8443", "https://h.x/a", false),
            ("http://h.x", "https://h.x/a", false),
            ("HTTPS://H.X", "https://h.x/a", true),
            ("https://*.x", "https://h.x/a", true),
            ("https://*.x", "https://a.h.x/a", false),
            ("https://*.x", "https://x/a", false),
            ("https://h*.x", "https://hh.x/a", false),
            ("https://h.x", "https://h.x.evil/a", false),
            ("https://[::1]:8", "https://[::1]:8/a", true),
            ("https://h.x/a/../b", "https://h.x/b", true),
            ("https://h.x/a/.", "https://h.x/a/b", true),
            ("https://h.x/..", "https://h.x/a", false),
            ("https://h.x/acm", "https://h.x/acme", false),
            ("https://h.x/ACME", "https://h.x/acme", false),
            ("https://h.x/a#f", "https://h.x/a", false),
            ("https://h.x/a?q", "https://h.x/a?q", true),
            ("https://h.x", "https://h.x?q", true),
            ("https://h.x/%zz", "https://h.x/a", false),
            ("https://h.x/a%2fb", "https://h.x/a%2Fb", true),
            ("https://h.x/a%2Fb", "https://h.x/a/b", false),
            ("https://h.x/A%41", "https://h.x/AA", true),
            ("https://h.x/a b", "https://h.x/a%20b", true),
            ("https://bob@h.x", "https://BOB@h.x/a", false),
            ("https://bob%40c@h.x", "https://bob%40c@h.x/a", true),
            ("h.x", "https://h.x/a", false),
        ] {
            let url = Address::parse(url).unwrap();
            let got = Address::parse(of).and_then(|a| a.matches(&url, false));
            assert_eq!(got.is_some(), want, "{of} {url:?}");
        }
        // Git sends both: a header goes to the host as named, and to no
        // other, but is taken back for either.
        for (of, url) in [
            ("https://h.x.", "https://h.x/a"),
            ("https://h.x", "https://h.x./a"),
        ] {
            assert_eq!(names(url, &[(of, "X: a")]), "", "{of}");
            assert_eq!(names(url, &[("", "X: a"), (of, "")]), "", "{of}");
        }
    }

    #[test]
    fn an_address_read_two_ways_is_no_address() {
        for u in [
            r"https://good.x\@evil.x/a",
            "https://good.x@evil.x@good.x/a",
            "https:///a",
            "https://h.x:80x/a",
            "https://h x/a",
            "ssh://h.x/a",
        ] {
            assert_eq!(Address::parse(u), None, "{u}");
        }
    }

    #[test]
    fn a_redirect_is_read_against_where_it_came_from() {
        let from = "https://h.x:8/a/b/info/refs?service=s";
        for (to, want) in [
            ("https://o.x/c?d", Some("https://o.x/c?d")),
            ("//o.x/c", Some("https://o.x/c")),
            ("/c#f", Some("https://h.x:8/c")),
            ("c", Some("https://h.x:8/a/b/info/c")),
            ("?q", Some("https://h.x:8/a/b/info/refs?q")),
            ("../../c?d/../e", Some("https://h.x:8/a/c?d/../e")),
            (".././%2E%2e/c%2Fd", Some("https://h.x:8/a/c%2Fd")),
            ("../../../../../c", Some("https://h.x:8/c")),
            ("..", Some("https://h.x:8/a/b/")),
            ("/c/../../d", Some("https://h.x:8/d")),
            ("https://o.x/c/../d", Some("https://o.x/d")),
            ("https://o.x", Some("https://o.x")),
            ("/..//o.x/c", Some("https://h.x:8//o.x/c")),
            ("file:///etc/passwd", None),
            ("https:evil", None),
            ("", None),
        ] {
            assert_eq!(redirected(from, to).as_deref(), want, "{to}");
        }
        let bare = |to| redirected("https://h.x", to);
        assert_eq!(bare("c").as_deref(), Some("https://h.x/c"));
        assert_eq!(bare("?q").as_deref(), Some("https://h.x/?q"));
    }
}
