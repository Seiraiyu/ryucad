//! Opening a URL in the browser, for `ryueda libcomp datasheet --open`
//! (ryueda 19.E) and the links of every product's window (#1967). A URL
//! can come from a project's data, which anyone may have written, so only `http` and
//! `https` URLs whose every character a URL may hold are opened, and
//! never through a shell: the URL is one argument of a program that
//! opens it (#1953 review round 1: `cmd /C start` ran `&calc.exe`).

use std::ffi::OsString;

/// Why a URL isn't opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not `http://` or `https://` (`file:`, `javascript:`, none).
    Scheme,
    /// No host after the scheme.
    Host,
    /// A character no URL holds unescaped (a space, `"`, `|`, `<`,
    /// `\`, a control), or a `%` not followed by two hex digits.
    Character(char),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Scheme => write!(f, "only http and https URLs are opened"),
            Refused::Host => write!(f, "the URL names no host"),
            Refused::Character(c) => write!(f, "the URL holds {c:?}, which a URL can't"),
        }
    }
}

/// `url` when it is an `http` or `https` URL that parses: a host, and
/// only the characters RFC 3986 allows (unreserved, reserved and `%`
/// escapes). `&`, `?` and `=` are allowed, as queries use them; nothing
/// here is a shell's.
pub fn checked(url: &str) -> Result<&str, Refused> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url[8..]
    } else if lower.starts_with("http://") {
        &url[7..]
    } else {
        return Err(Refused::Scheme);
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    if host.is_empty() || host.starts_with(':') {
        return Err(Refused::Host);
    }
    let bytes = url.as_bytes();
    for (i, c) in url.char_indices() {
        let fine = c.is_ascii_alphanumeric()
            || "-._~:/?#[]@!$&'()*+,;=".contains(c)
            || (c == '%'
                && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit));
        if !fine {
            return Err(Refused::Character(c));
        }
    }
    Ok(url)
}

/// The platform a command is built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Other,
}

impl Os {
    pub const HERE: Os = if cfg!(windows) {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::Mac
    } else {
        Os::Other
    };
}

/// The program and arguments that open checked `url`: `browser` when
/// given (a product's variable, such as `RYUEDA_BROWSER`), else the platform's opener, the URL always
/// one argument. Windows' is `rundll32 url.dll,FileProtocolHandler`,
/// which takes the URL as it is; `cmd /C start` would read `&` and `|`.
pub fn command(url: &str, browser: Option<OsString>, os: Os) -> (OsString, Vec<OsString>) {
    let url = OsString::from(url);
    match (browser, os) {
        (Some(b), _) => (b, vec![url]),
        (None, Os::Windows) => (
            "rundll32".into(),
            vec!["url.dll,FileProtocolHandler".into(), url],
        ),
        (None, Os::Mac) => ("open".into(), vec![url]),
        (None, Os::Other) => ("xdg-open".into(), vec![url]),
    }
}

/// Why `open` didn't.
#[derive(Debug)]
pub enum OpenError {
    Refused(Refused),
    Spawn(std::io::Error),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Refused(r) => r.fmt(f),
            OpenError::Spawn(e) => e.fmt(f),
        }
    }
}

/// Opens `url` in the browser, not waiting for it, once [`checked`]
/// passes it. The environment's `variable`, the product's own
/// (`RYUEDA_BROWSER`, `RYUCAD_BROWSER`, `RYUPLM_BROWSER`), names the
/// program when set.
pub fn open(url: &str, variable: &str) -> Result<(), OpenError> {
    let url = checked(url).map_err(OpenError::Refused)?;
    let browser = std::env::var_os(variable).filter(|v| !v.is_empty());
    let (program, args) = command(url, browser, Os::HERE);
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .map_err(OpenError::Spawn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_urls_pass_and_queries_keep_their_ampersands() {
        for u in [
            "https://www.ti.com/lit/ds/symlink/tps54331.pdf",
            "http://maker.example/r47k.pdf",
            "HTTPS://Maker.Example/a.pdf",
            "https://x.example/get?id=1&type=pdf#page=2",
            "https://x.example/a%20b.pdf",
            "https://user@x.example:8443/a.pdf",
        ] {
            assert_eq!(checked(u), Ok(u), "{u}");
        }
    }

    #[test]
    fn other_schemes_and_shell_characters_are_refused() {
        for (u, why) in [
            ("file:///etc/passwd", Refused::Scheme),
            ("javascript:alert(1)", Refused::Scheme),
            ("ftp://x.example/a.pdf", Refused::Scheme),
            ("x.example/a.pdf", Refused::Scheme),
            ("https://", Refused::Host),
            ("https:///a.pdf", Refused::Host),
            ("https://x/a.pdf\"&calc.exe", Refused::Character('"')),
            ("https://x/a.pdf|calc.exe", Refused::Character('|')),
            ("https://x/a.pdf calc.exe", Refused::Character(' ')),
            ("https://x/a.pdf\n", Refused::Character('\n')),
            ("https://x/a^b", Refused::Character('^')),
            ("https://x/a%zz", Refused::Character('%')),
            ("https://x/a<b>", Refused::Character('<')),
            ("https://x\\a", Refused::Character('\\')),
        ] {
            assert_eq!(checked(u), Err(why), "{u:?}");
        }
    }

    #[test]
    fn the_url_is_one_argument_and_no_shell_reads_it() {
        // `&` is a URL's, and `cmd /C start` ran what followed it.
        let u = "https://x/a.pdf&calc.exe";
        assert_eq!(checked(u), Ok(u));
        let (p, a) = command(u, None, Os::Windows);
        assert_eq!(p, "rundll32");
        assert_eq!(a, ["url.dll,FileProtocolHandler", u]);
        for os in [Os::Windows, Os::Mac, Os::Other] {
            let (p, a) = command(u, None, os);
            assert_ne!(p, "cmd", "{os:?}");
            assert_eq!(a.last().map(|s| s.as_os_str()), Some(u.as_ref()), "{os:?}");
        }
        assert_eq!(command(u, None, Os::Mac).0, "open");
        assert_eq!(command(u, None, Os::Other).0, "xdg-open");
        assert_eq!(
            command(u, Some("my-browser".into()), Os::Windows),
            ("my-browser".into(), vec![u.into()])
        );
    }

    #[test]
    fn open_refuses_before_it_spawns() {
        assert!(matches!(
            open("javascript:alert(1)", "RYU_SESSION_NO_BROWSER"),
            Err(OpenError::Refused(Refused::Scheme))
        ));
    }
}
