//! Git's smart HTTP protocol over ureq, for fetching dependencies over
//! `https://` and `http://`: gix's own HTTP backends are curl (C) or
//! reqwest (tokio and aws-lc-rs), and the binary already carries ureq on
//! rustls with ring for `ryucad review`. A request is made when its
//! response is first read, after gix has written any body it posts, so
//! nothing here needs a thread. A 401 is gix's authentication error, so
//! gix asks Git's credential helpers and tries again.

use super::headers::{Extra, Header, redirected};
use gix::bstr::BString;
use gix::protocol::transport::client::AuthenticationRequired;
use gix::protocol::transport::client::blocking_io::http::{
    GetResponse, Http, PostBodyDataKind, PostResponse,
};
use std::io::{self, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// An HTTP client for gix's transport.
pub struct Ureq {
    agent: ureq::Agent,
    /// What Git's configuration has sent with each request to the
    /// repository's own server (`http.extraHeader`, #2689).
    extra: Option<Arc<Extra>>,
    /// The base URL a redirect moved the repository to.
    base: Arc<Mutex<Option<String>>>,
}

/// How long one read or write may wait before a fetch fails as stalled:
/// a remote that takes the connection and stops answering (a proxy, a
/// half-dead host) would otherwise hold the fetch, and with it every
/// request waiting on the daemon, forever. Git's servers send progress
/// while they work, so a healthy fetch is never this quiet.
pub const STALL: Duration = Duration::from_secs(60);

impl Default for Ureq {
    fn default() -> Ureq {
        Ureq::stalling_after(STALL)
    }
}

impl Ureq {
    /// A client whose reads and writes fail after waiting `stall`.
    pub fn stalling_after(stall: Duration) -> Ureq {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(stall))
            .timeout_per_write(Some(stall))
            .user_agent(concat!("git/2.0 (ryupdm/", env!("CARGO_PKG_VERSION"), ")"))
            .build()
            .into();
        Ureq {
            agent,
            extra: None,
            base: Arc::new(Mutex::new(None)),
        }
    }

    /// This client, sending `extra` too.
    pub fn with_headers(mut self, extra: Option<Extra>) -> Ureq {
        self.extra = extra.map(Arc::new);
        self
    }
}

/// One request, made when its response is first read.
struct Call {
    agent: ureq::Agent,
    url: String,
    /// What follows the base URL in `url`, so a redirected base can be
    /// read off the final URL.
    tail: String,
    headers: Vec<Header>,
    /// Sent too, to their own server alone.
    extra: Option<Arc<Extra>>,
    /// The body to post; `None` for a `GET`.
    post: Option<Vec<u8>>,
    base: Arc<Mutex<Option<String>>>,
    done: Option<Done>,
}

enum Done {
    Ok {
        headers: io::Cursor<Vec<u8>>,
        body: Box<dyn Read + Send>,
    },
    /// The error, given once; then the readers are at their end.
    Err(Option<io::Error>),
}

impl Call {
    fn run(&mut self) {
        if self.done.is_some() {
            return;
        }
        let url = match self.base.lock().expect("not poisoned").as_deref() {
            Some(b) => format!("{b}{}", self.tail),
            None => self.url.clone(),
        };
        self.done = Some(match self.sent(&url) {
            Err(e) => Done::Err(Some(e)),
            Ok(res) => {
                use ureq::ResponseExt;
                let status = res.status().as_u16();
                let at = res.get_uri().to_string();
                if at != url
                    && let Some(base) = at.strip_suffix(&self.tail)
                {
                    *self.base.lock().expect("not poisoned") = Some(base.to_owned());
                }
                if status == 401 {
                    let www_authenticate: Vec<BString> = res
                        .headers()
                        .get_all("www-authenticate")
                        .iter()
                        .map(|v| v.as_bytes().into())
                        .collect();
                    Done::Err(Some(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        AuthenticationRequired { www_authenticate },
                    )))
                } else if !(200..300).contains(&status) {
                    // Not its URL: a redirect's may hold a token.
                    Done::Err(Some(io::Error::other(format!(
                        "the server answered HTTP {status}"
                    ))))
                } else {
                    let mut text = Vec::new();
                    for (name, value) in res.headers() {
                        text.extend_from_slice(name.as_str().as_bytes());
                        text.push(b':');
                        text.extend_from_slice(value.as_bytes());
                        text.push(b'\n');
                    }
                    Done::Ok {
                        headers: io::Cursor::new(text),
                        body: Box::new(res.into_body().into_reader()),
                    }
                }
            }
        });
    }
}

type Answer = ureq::http::Response<ureq::Body>;

/// How many redirects are followed, as ureq follows.
const REDIRECTS: usize = 10;

impl Call {
    /// What `url` answers. ureq takes only an `Authorization` header off a
    /// request it redirects, so where Git's configuration adds headers the
    /// redirects are followed here: they are sent again on the
    /// repository's own server, and never to another one.
    fn sent(&mut self, url: &str) -> io::Result<Answer> {
        let post = self.post.take();
        let signs = |(k, _): &&Header| k.eq_ignore_ascii_case("authorization");
        let mut at = url.to_owned();
        for hop in 0..=REDIRECTS {
            // gix's own login goes no further than where it was sent.
            let ours = self.headers.iter().filter(|h| hop == 0 || !signs(h));
            let Some(extra) = self.extra.as_ref().filter(|e| e.go_to(&at)) else {
                return self.ask(&at, ours, post.as_deref(), true);
            };
            // The configuration's login is sent in place of gix's.
            let theirs = extra.headers.iter().any(|h| signs(&h));
            let ours = ours.filter(|h| !theirs || !signs(h));
            let headers = ours.chain(&extra.headers);
            let res = self.ask(&at, headers, post.as_deref(), false)?;
            if post.is_some() || !matches!(res.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                return Ok(res);
            }
            let to = res.headers().get("location").and_then(|v| v.to_str().ok());
            at = to.and_then(|to| redirected(&at, to)).ok_or_else(|| {
                io::Error::other("the server redirected to an address that can't be read")
            })?;
        }
        Err(io::Error::other("the server redirected too many times"))
    }

    /// One request, ureq following its redirects if `follow`.
    fn ask<'a>(
        &self,
        url: &str,
        headers: impl Iterator<Item = &'a Header>,
        post: Option<&[u8]>,
        follow: bool,
    ) -> io::Result<Answer> {
        let redirects = if follow { REDIRECTS as u32 } else { 0 };
        let sent = match post {
            Some(body) => {
                let req = self.agent.post(url).config();
                let req = req.max_redirects(redirects).build();
                headers.fold(req, |r, (k, v)| r.header(k, v)).send(body)
            }
            None => {
                let req = self.agent.get(url).config();
                let req = req.max_redirects(redirects).build();
                headers.fold(req, |r, (k, v)| r.header(k, v)).call()
            }
        };
        sent.map_err(|e| io::Error::other(told(&e)))
    }
}

/// What ureq says of `e`, less what it quotes of a URL, a header or a
/// proxy, any of which may hold a credential (#2186).
fn told(e: &ureq::Error) -> String {
    let text = e.to_string();
    // The parts of the text that are ureq's own words.
    let own = match e {
        ureq::Error::BadUri(_)
        | ureq::Error::RequireHttpsOnly(_)
        | ureq::Error::ConnectProxyFailed(_)
        | ureq::Error::Other(_) => 1,
        // `protocol: location header is malformed: <the header>`.
        ureq::Error::Protocol(_) => 2,
        _ => return text,
    };
    text.split(": ").take(own).collect::<Vec<_>>().join(": ")
}

/// A response's headers, one `name:value` line each.
pub struct Headers(Arc<Mutex<Call>>);

/// A response's body.
pub struct Body(Arc<Mutex<Call>>);

/// What gix posts, gathered until it reads the response.
pub struct Post(Arc<Mutex<Call>>);

impl Read for Headers {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut c = self.0.lock().expect("not poisoned");
        c.run();
        match c.done.as_mut().expect("run") {
            Done::Ok { headers, .. } => headers.read(buf),
            Done::Err(e) => e.take().map_or(Ok(0), Err),
        }
    }
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut c = self.0.lock().expect("not poisoned");
        c.run();
        match c.done.as_mut().expect("run") {
            Done::Ok { body, .. } => body.read(buf).map_err(|e| {
                match e.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()) {
                    Some(u) => io::Error::new(e.kind(), told(u)),
                    None => e,
                }
            }),
            Done::Err(e) => e.take().map_or(Ok(0), Err),
        }
    }
}

impl Write for Post {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut c = self.0.lock().expect("not poisoned");
        match c.post.as_mut() {
            Some(body) => body.extend_from_slice(buf),
            None => return Err(io::Error::other("the request was already sent")),
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Ureq {
    fn call(
        &self,
        url: &str,
        base_url: &str,
        headers: impl IntoIterator<Item = impl AsRef<str>>,
        post: Option<Vec<u8>>,
    ) -> Arc<Mutex<Call>> {
        let pair = |h: &str| {
            let (k, v) = h.split_once(':')?;
            Some((k.trim().to_owned(), v.trim().to_owned()))
        };
        Arc::new(Mutex::new(Call {
            agent: self.agent.clone(),
            url: url.to_owned(),
            tail: url.strip_prefix(base_url).unwrap_or_default().to_owned(),
            headers: headers
                .into_iter()
                .filter_map(|h| pair(h.as_ref()))
                .collect(),
            extra: self.extra.clone(),
            post,
            base: Arc::clone(&self.base),
            done: None,
        }))
    }
}

impl Http for Ureq {
    type Headers = BufReader<Headers>;
    type ResponseBody = BufReader<Body>;
    type PostBody = Post;

    fn get(
        &mut self,
        url: &str,
        base_url: &str,
        headers: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> gix::Result<GetResponse<Self::Headers, Self::ResponseBody>> {
        let c = self.call(url, base_url, headers, None);
        Ok(GetResponse {
            headers: BufReader::new(Headers(Arc::clone(&c))),
            body: BufReader::new(Body(c)),
        })
    }

    fn post(
        &mut self,
        url: &str,
        base_url: &str,
        headers: impl IntoIterator<Item = impl AsRef<str>>,
        _body: PostBodyDataKind,
    ) -> gix::Result<PostResponse<Self::Headers, Self::ResponseBody, Self::PostBody>> {
        let c = self.call(url, base_url, headers, Some(Vec::new()));
        Ok(PostResponse {
            post_body: Post(Arc::clone(&c)),
            headers: BufReader::new(Headers(Arc::clone(&c))),
            body: BufReader::new(Body(c)),
        })
    }

    /// gix reads Git's `http` settings only for its own clients, so it has
    /// none to give: [`super::headers::of`] reads those honoured here.
    fn configure(&mut self, _config: &dyn std::any::Any) -> gix::Result<()> {
        Ok(())
    }

    fn redirected_base_url(&self) -> Option<String> {
        self.base.lock().expect("not poisoned").clone()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::sync::{Arc, Mutex};

    /// Serves the repositories under `root` over Git's smart HTTP on a
    /// loopback port, through `git http-backend`, until the test ends;
    /// returns the base URL. A path under `/private/` answers 401.
    pub(crate) fn serve(root: &Path) -> String {
        serve_seen(root).0
    }

    /// [`serve`], with the requests' heads, each line's name in lower
    /// case. A path under `/moved/` is redirected to the one after it, and
    /// so is one under `/up/`, by climbing: its dots are never settled.
    pub(crate) fn serve_seen(root: &Path) -> (String, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let heads = Arc::clone(&seen);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let root: PathBuf = root.to_owned();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let root = root.clone();
                let heads = Arc::clone(&heads);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let mut parts = line.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_owned();
                    let target = parts.next().unwrap_or_default().to_owned();
                    let mut length = 0usize;
                    let mut headers: Vec<(String, String)> = Vec::new();
                    loop {
                        let mut h = String::new();
                        reader.read_line(&mut h).unwrap();
                        let h = h.trim_end();
                        if h.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = h.split_once(':') {
                            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
                            if k == "content-length" {
                                length = v.parse().unwrap();
                            }
                            headers.push((k, v));
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    let mut head = format!("{method} {target}\n");
                    for (k, v) in &headers {
                        head.push_str(&format!("{k}: {v}\n"));
                    }
                    heads.lock().unwrap().push(head);
                    let climbed = target.strip_prefix("/up/").map(|to| {
                        let path = to.split('?').next().unwrap_or_default();
                        format!("{}{to}", "../".repeat(path.matches('/').count() + 1))
                    });
                    let moved = target.strip_prefix("/moved").map(str::to_owned);
                    if let Some(to) = moved.or(climbed) {
                        let head = "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nConnection: close";
                        let msg = format!("{head}\r\nLocation: {to}\r\n\r\n");
                        stream.write_all(msg.as_bytes()).unwrap();
                        return;
                    }
                    if target.starts_with("/private/") {
                        stream
                            .write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .unwrap();
                        return;
                    }
                    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
                    let header = |k: &str| {
                        headers
                            .iter()
                            .find(|(n, _)| n == k)
                            .map(|(_, v)| v.clone())
                            .unwrap_or_default()
                    };
                    let mut child = crate::git_env::isolated()
                        .arg("http-backend")
                        .env("GIT_PROJECT_ROOT", &root)
                        .env("GIT_HTTP_EXPORT_ALL", "1")
                        .env("REQUEST_METHOD", &method)
                        .env("PATH_INFO", path)
                        .env("QUERY_STRING", query)
                        .env("CONTENT_TYPE", header("content-type"))
                        .env("CONTENT_LENGTH", length.to_string())
                        .env("GIT_PROTOCOL", header("git-protocol"))
                        .env("HTTP_GIT_PROTOCOL", header("git-protocol"))
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .spawn()
                        .unwrap();
                    child.stdin.take().unwrap().write_all(&body).unwrap();
                    let out = child.wait_with_output().unwrap().stdout;
                    let split = out
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                        .map(|i| (i, 4))
                        .or_else(|| out.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2)))
                        .unwrap();
                    let (head, rest) = (&out[..split.0], &out[split.0 + split.1..]);
                    let head = String::from_utf8_lossy(head);
                    let mut status = "200 OK".to_owned();
                    let mut reply = String::new();
                    for h in head.lines() {
                        match h.strip_prefix("Status:") {
                            Some(s) => status = s.trim().to_owned(),
                            None => reply.push_str(&format!("{h}\r\n")),
                        }
                    }
                    let msg = format!(
                        "HTTP/1.1 {status}\r\n{reply}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        rest.len()
                    );
                    stream.write_all(msg.as_bytes()).unwrap();
                    stream.write_all(rest).unwrap();
                });
            }
        });
        (format!("http://127.0.0.1:{port}"), seen)
    }

    /// What ureq quotes of a URL, a proxy or a header stays out by itself,
    /// before any URL in the text is masked (#2186).
    #[test]
    fn ureqs_errors_are_told_without_what_they_quote() {
        for (e, told) in [
            (ureq::Error::BadUri("s3cret".into()), "bad uri"),
            (
                ureq::Error::RequireHttpsOnly("s3cret".into()),
                "configured for https only",
            ),
            (
                ureq::Error::ConnectProxyFailed("407: s3cret".into()),
                "CONNECT proxy failed",
            ),
            (ureq::Error::Other("s3cret".into()), "other"),
            (ureq::Error::HostNotFound, "host not found"),
        ] {
            assert_eq!(super::told(&e), told);
        }
        // A redirect ureq can't read: its error quotes the header.
        let (base, _) = answering(&["HTTP/1.1 302 Found", "Location: s3cret-é"]);
        let e = ureq::get(&base).call().unwrap_err();
        assert!(e.to_string().contains("s3cret"), "{e}");
        assert!(!super::told(&e).contains("s3cret"), "{e}");
    }

    /// Answers every request on a loopback port with `head`'s lines and no
    /// body, until the test ends; returns the base URL and the requests'
    /// heads.
    pub(crate) fn answering(head: &[&str]) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let answer = format!(
            "{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            head.join("\r\n")
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let heads = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut head = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                while !head.ends_with("\r\n\r\n") {
                    if reader.read_line(&mut head).unwrap_or(0) == 0 {
                        break;
                    }
                }
                heads.lock().unwrap().push(head);
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        (format!("http://127.0.0.1:{port}"), seen)
    }
}
