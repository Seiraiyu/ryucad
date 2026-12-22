//! A stand-in for the hosted review service, for products' tests (feature
//! `testing`): fixed answers by method and path (query included), answers
//! a handler makes, the ledger's routes kept in memory (`Ledger`), a
//! document store with a Drive (`Store`), and a record of every request.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub auth: Option<String>,
    pub body: String,
    /// The body as sent, byte for byte (`body` is it as lossy UTF-8).
    pub bytes: Vec<u8>,
}

/// An answer: method, path, status, content type, body.
pub type Route = (&'static str, String, u16, &'static str, Vec<u8>);

/// What a handler answers: status, content type, body.
pub type Reply = (u16, &'static str, Vec<u8>);

/// `not_found`, as the service answers a path it hasn't.
pub fn not_found() -> Reply {
    (
        404,
        "application/json",
        br#"{"error":{"code":"not_found","message":"no such route"}}"#.to_vec(),
    )
}

pub struct Fake {
    pub url: String,
    pub seen: Arc<Mutex<Vec<Seen>>>,
}

impl Fake {
    /// Fixed answers by method and path (query included).
    pub fn start(routes: Vec<Route>) -> Fake {
        Fake::serve(move |s| {
            routes
                .iter()
                .find(|(m, p, ..)| *m == s.method && *p == s.path)
                .map(|(_, _, st, t, b)| (*st, *t, b.clone()))
                .unwrap_or_else(not_found)
        })
    }

    /// Answers made by `handler` from each request, one at a time, in the
    /// order they come: a stand-in that keeps state (`Ledger`).
    pub fn serve(mut handler: impl FnMut(&Seen) -> Reply + Send + 'static) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if r.read_line(&mut line).is_err() {
                    continue;
                }
                let mut words = line.split_whitespace();
                let method = words.next().unwrap_or("").to_owned();
                let path = words.next().unwrap_or("").to_owned();
                let (mut len, mut auth) = (0usize, None);
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 {
                        break;
                    }
                    let h = h.trim_end();
                    if h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        match k.to_ascii_lowercase().as_str() {
                            "content-length" => len = v.trim().parse().unwrap_or(0),
                            "authorization" => auth = Some(v.trim().to_owned()),
                            _ => {}
                        }
                    }
                }
                let mut body = vec![0; len];
                let _ = r.read_exact(&mut body);
                let s = Seen {
                    method,
                    path,
                    auth,
                    body: String::from_utf8_lossy(&body).into_owned(),
                    bytes: body,
                };
                let (status, ty, bytes) = handler(&s);
                log.lock().unwrap().push(s);
                let head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: {ty}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&bytes);
            }
        });
        Fake { url, seen }
    }
}

/// An HTTP/1.0 stand-in for `POST …/documents/has` and
/// `PUT …/documents/<blake3>` (#1452), answering as Python's
/// `BaseHTTPRequestHandler` does: HTTP/1.0, no `Connection` header unless
/// `close`, and the connection closed after each answer. After a `has` it
/// holds the socket open `linger` without reading, so a client that
/// pooled the connection sends its next request on one that is closing.
/// `seen` is each request's method and path, as read.
pub struct Http10 {
    pub url: String,
    pub seen: Arc<Mutex<Vec<(String, String)>>>,
}

impl Http10 {
    pub fn start(close: bool, linger: Duration) -> Http10 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let log = Arc::clone(&log);
                // A connection each: one lingering never holds up the next.
                std::thread::spawn(move || {
                    let mut r = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut words = line.split_whitespace();
                    let method = words.next().unwrap_or("").to_owned();
                    let path = words.next().unwrap_or("").to_owned();
                    let mut len = 0usize;
                    loop {
                        let mut h = String::new();
                        if r.read_line(&mut h).unwrap_or(0) == 0 {
                            break;
                        }
                        let h = h.trim_end();
                        if h.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = h.split_once(':')
                            && k.eq_ignore_ascii_case("content-length")
                        {
                            len = v.trim().parse().unwrap_or(0);
                        }
                    }
                    let mut body = vec![0; len];
                    let _ = r.read_exact(&mut body);
                    let has = path.ends_with("/has");
                    let out = if has {
                        json!({"schema": 1, "held": []})
                    } else {
                        json!({"schema": 1, "stored": true})
                    }
                    .to_string();
                    log.lock().unwrap().push((method, path));
                    let mut head = format!(
                        "HTTP/1.0 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
                        if has { 200 } else { 201 },
                        out.len()
                    );
                    if close {
                        head.push_str("Connection: close\r\n");
                    }
                    head.push_str("\r\n");
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(out.as_bytes());
                    let _ = stream.flush();
                    if has {
                        std::thread::sleep(linger);
                    }
                    // Dropped here, whatever was sent after the answer
                    // unread: the close HTTP/1.0 implies.
                });
            }
        });
        Http10 { url, seen }
    }
}

/// A JSON answer.
pub fn json(method: &'static str, path: &str, status: u16, body: serde_json::Value) -> Route {
    (
        method,
        path.to_owned(),
        status,
        "application/json",
        body.to_string().into_bytes(),
    )
}

/// When every reservation the fake ledger makes expires.
pub const EXPIRES: &str = "2027-01-01T00:00:00Z";
/// Who the fake ledger says reserved a number.
pub const BY: &str = "alice";

/// One organization's ledger as ryupdm-service answers it (design 936,
/// ryuplm plan 2.A's routes), kept in memory for products' tests: under
/// `/api/v1/repos/<slug>/numbers`, `POST next`, `POST reserve`, `GET
/// {number}` and `GET ?catalogue=`. A sequence is keyed by its template
/// and never goes back; it starts above the floor and above every number
/// held that reads back through it. Every number handed out or reserved is
/// held for its catalogue, and a `bound` number (a test sets it) for an
/// item. Expiry isn't modelled: every reservation is live.
#[derive(Debug, Default)]
pub struct Ledger {
    slug: String,
    /// Template → the next sequence to hand out.
    pub sequences: BTreeMap<String, u64>,
    /// Number → the catalogue it is reserved to.
    pub reserved: BTreeMap<String, String>,
    /// Number → the (catalogue, item) a release branch holds it for.
    pub bound: BTreeMap<String, (String, String)>,
    /// When set, every call is refused with this status and service code.
    pub refuse: Option<(u16, String)>,
    /// How many `next` calls were answered.
    pub next_calls: usize,
}

impl Ledger {
    /// A stand-in answering `slug`'s (`acme/widgets`) numbers routes from
    /// one ledger, and that ledger, for a test to read and change.
    pub fn start(slug: &str) -> (Fake, Arc<Mutex<Ledger>>) {
        let ledger = Arc::new(Mutex::new(Ledger {
            slug: slug.to_owned(),
            ..Ledger::default()
        }));
        let state = Arc::clone(&ledger);
        let base = format!("/api/v1/repos/{slug}/numbers");
        let fake = Fake::serve(move |s| {
            let Some(rest) = s.path.strip_prefix(&base) else {
                return not_found();
            };
            let mut l = state.lock().unwrap();
            if let Some((status, code)) = &l.refuse {
                return reply(*status, &error(code, &format!("refused: {code}")));
            }
            let (status, body) = l.answer(&s.method, rest, &s.body);
            reply(status, &body)
        });
        (fake, ledger)
    }

    fn answer(&mut self, method: &str, rest: &str, body: &str) -> (u16, Value) {
        let b: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        match (method, rest) {
            ("POST", "/next") => self.next(&b),
            ("POST", "/reserve") => self.reserve(&b),
            ("GET", r) if r.is_empty() || r.starts_with('?') => {
                self.list(r.trim_start_matches('?'))
            }
            ("GET", r) if r.len() > 1 && r.starts_with('/') => {
                let n = unescape(&r[1..]);
                (
                    200,
                    json!({"schema": 1, "number": n, "holders": self.holders(&n)}),
                )
            }
            _ => (404, error("not_found", "no such API route")),
        }
    }

    fn next(&mut self, b: &Value) -> (u16, Value) {
        let (Some(cat), Some(text)) = (b["catalogue"].as_str(), b["template"].as_str()) else {
            return (
                400,
                error("invalid_request", "catalogue and template are required"),
            );
        };
        let Some(t) = Template::new(text) else {
            return (
                400,
                error("invalid_request", "template needs one {seq:N}, N 1 to 12"),
            );
        };
        let count = b["count"].as_u64().unwrap_or(1);
        if !(1..=100_000).contains(&count) {
            return (400, error("invalid_request", "count is 1 to 100000"));
        }
        let floor = b["floor"].as_u64().unwrap_or(0);
        let held = self
            .reserved
            .keys()
            .chain(self.bound.keys())
            .filter_map(|n| t.read(n))
            .max()
            .unwrap_or(0);
        let start = self
            .sequences
            .get(text)
            .copied()
            .unwrap_or(1)
            .max(floor + 1)
            .max(held + 1);
        let numbers: Vec<String> = (start..start + count).map(|s| t.fill(s)).collect();
        self.sequences.insert(text.to_owned(), start + count);
        for n in &numbers {
            self.reserved.insert(n.clone(), cat.to_owned());
        }
        self.next_calls += 1;
        (
            200,
            json!({"schema": 1, "catalogue": cat, "template": text, "numbers": numbers, "expires_at": EXPIRES}),
        )
    }

    fn reserve(&mut self, b: &Value) -> (u16, Value) {
        let Some(cat) = b["catalogue"].as_str() else {
            return (400, error("invalid_request", "catalogue is required"));
        };
        let mut numbers: Vec<String> = b["numbers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str().map(str::to_owned))
            .collect();
        numbers.sort();
        numbers.dedup();
        if numbers.is_empty() || numbers.len() > 1000 {
            return (400, error("invalid_request", "numbers holds 1 to 1000"));
        }
        let taken: Vec<Value> = numbers
            .iter()
            .filter_map(|n| {
                let holders: Vec<Value> = self
                    .holders(n)
                    .into_iter()
                    .filter(|h| h["catalogue"] != cat)
                    .collect();
                (!holders.is_empty()).then(|| json!({"number": n, "holders": holders}))
            })
            .collect();
        if !taken.is_empty() {
            let mut e = error(
                "part_number_taken",
                &format!(
                    "{} of these numbers are held for something else",
                    taken.len()
                ),
            );
            e["error"]["details"] = json!({"taken": taken});
            return (409, e);
        }
        for n in &numbers {
            self.reserved.insert(n.clone(), cat.to_owned());
        }
        (
            200,
            json!({"schema": 1, "catalogue": cat, "numbers": numbers, "expires_at": EXPIRES}),
        )
    }

    /// Who holds `n`: its binding, then its reservation.
    fn holders(&self, n: &str) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some((cat, item)) = self.bound.get(n) {
            out.push(
                json!({"kind": "bound", "repo": self.slug, "path": "", "catalogue": cat,
                            "item": item, "state": "bound"}),
            );
        }
        if let Some(cat) = self.reserved.get(n) {
            out.push(
                json!({"kind": "reserved", "catalogue": cat, "by": BY, "expires_at": EXPIRES}),
            );
        }
        out
    }

    /// The live reservations, of one catalogue when the query names it,
    /// 1,000 a page from `after`.
    fn list(&self, query: &str) -> (u16, Value) {
        let arg = |k: &str| {
            query
                .split('&')
                .filter_map(|kv| kv.split_once('='))
                .find(|(key, _)| *key == k)
                .map(|(_, v)| unescape(v))
        };
        let (cat, after) = (arg("catalogue"), arg("after").unwrap_or_default());
        let rows: Vec<Value> = self
            .reserved
            .iter()
            .filter(|(n, c)| n.as_str() > after.as_str() && cat.as_ref().is_none_or(|x| x == *c))
            .take(1000)
            .map(|(n, c)| json!({"number": n, "catalogue": c, "by": BY, "expires_at": EXPIRES}))
            .collect();
        let next = (rows.len() == 1000).then(|| rows[999]["number"].clone());
        (
            200,
            json!({"schema": 1, "reservations": rows, "after": next}),
        )
    }
}

/// `{seq:N}` as ryupdm's `config::Template` reads it, for the fake alone
/// (ryu-review doesn't depend on ryupdm).
struct Template {
    before: String,
    width: usize,
    after: String,
}

impl Template {
    fn new(text: &str) -> Option<Template> {
        let start = text.find("{seq:")?;
        let rest = &text[start + 5..];
        let close = rest.find('}')?;
        let width: usize = rest[..close]
            .parse()
            .ok()
            .filter(|w| (1..=12).contains(w))?;
        Some(Template {
            before: text[..start].to_owned(),
            width,
            after: rest[close + 1..].to_owned(),
        })
    }

    fn fill(&self, n: u64) -> String {
        format!("{}{:0w$}{}", self.before, n, self.after, w = self.width)
    }

    fn read(&self, number: &str) -> Option<u64> {
        let d = number
            .strip_prefix(&self.before)?
            .strip_suffix(&self.after)?;
        (d.len() >= self.width && d.bytes().all(|c| c.is_ascii_digit()))
            .then(|| d.parse().ok())
            .flatten()
    }
}

/// One revision of a fake Drive file: what the pin route stores.
#[derive(Clone, Debug)]
pub struct Revision {
    pub revision: String,
    pub name: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
}

impl Revision {
    pub fn file(revision: &str, name: &str, media_type: &str, bytes: &[u8]) -> Revision {
        Revision {
            revision: revision.into(),
            name: name.into(),
            media_type: media_type.into(),
            bytes: bytes.to_vec(),
        }
    }
}

/// One repository's document store and Drive connection as ryupdm-service
/// answers them (ryuplm 3.B's contract; plan 3.C serves it), kept in
/// memory: `POST documents/has`, `PUT documents/{blake3}`, `GET
/// documents/{blake3}` (a signed link under `/links/`), and `POST
/// drive/files/{id}/pin`. `tamper` serves the wrong bytes behind every
/// link; `refuse` refuses every call.
#[derive(Debug, Default)]
pub struct Store {
    pub blobs: BTreeMap<String, Vec<u8>>,
    /// Drive file ID → its revisions, the last the head.
    pub drive: BTreeMap<String, Vec<Revision>>,
    pub connected: bool,
    /// Bytes over this are `413 limit_exceeded`.
    pub limit: Option<usize>,
    pub tamper: bool,
    pub refuse: Option<(u16, String)>,
    /// How many PUTs were answered.
    pub puts: usize,
}

impl Store {
    pub fn start(slug: &str) -> (Fake, Arc<Mutex<Store>>) {
        let store = Arc::new(Mutex::new(Store {
            connected: true,
            ..Store::default()
        }));
        let state = Arc::clone(&store);
        let base = format!("/api/v1/repos/{slug}");
        let fake = Fake::serve(move |s| {
            let mut st = state.lock().unwrap();
            if let Some(h) = s.path.strip_prefix("/links/") {
                return match st.blobs.get(h) {
                    Some(b) if st.tamper => (
                        200,
                        "application/octet-stream",
                        [b.as_slice(), b"!"].concat(),
                    ),
                    Some(b) => (200, "application/octet-stream", b.clone()),
                    None => not_found(),
                };
            }
            let Some(rest) = s.path.strip_prefix(&base) else {
                return not_found();
            };
            if let Some((status, code)) = &st.refuse {
                return reply(*status, &error(code, &format!("refused: {code}")));
            }
            let (status, body) = st.answer(&s.method, rest, &s.bytes);
            reply(status, &body)
        });
        (fake, store)
    }

    fn answer(&mut self, method: &str, rest: &str, body: &[u8]) -> (u16, Value) {
        match (method, rest) {
            ("POST", "/documents/has") => {
                let b: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                let held: Vec<&str> = b["blake3"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|h| self.blobs.contains_key(*h))
                    .collect();
                (200, json!({"schema": 1, "held": held}))
            }
            ("PUT", r) if r.starts_with("/documents/") => {
                let h = &r["/documents/".len()..];
                self.puts += 1;
                if self.limit.is_some_and(|l| body.len() > l) {
                    return (
                        413,
                        error(
                            "limit_exceeded",
                            "the file is over the organization's limit",
                        ),
                    );
                }
                if blake3::hash(body).to_hex().as_str() != h {
                    return (
                        400,
                        error("invalid_request", "the body's BLAKE3 isn't the key"),
                    );
                }
                let held = self.blobs.insert(h.to_owned(), body.to_vec()).is_some();
                (
                    if held { 200 } else { 201 },
                    json!({"schema": 1, "blake3": h, "size": body.len(), "held": held}),
                )
            }
            ("GET", r) if r.starts_with("/documents/") => {
                let h = &r["/documents/".len()..];
                match self.blobs.get(h) {
                    Some(b) => (
                        200,
                        json!({"schema": 1, "blake3": h, "size": b.len(),
                        "url": format!("/links/{h}"), "expires_at": EXPIRES}),
                    ),
                    None => (404, error("not_found", "no such document bytes")),
                }
            }
            ("POST", r) if r.starts_with("/drive/files/") && r.ends_with("/pin") => {
                let id = &r["/drive/files/".len()..r.len() - "/pin".len()];
                if !self.connected {
                    return (
                        409,
                        error(
                            "drive_not_connected",
                            "the organization has no Drive connection",
                        ),
                    );
                }
                let Some(head) = self.drive.get(id).and_then(|v| v.last()).cloned() else {
                    return (
                        404,
                        error(
                            "drive_file_unavailable",
                            "the connection can't read that file",
                        ),
                    );
                };
                let h = blake3::hash(&head.bytes).to_hex().to_string();
                self.blobs.insert(h.clone(), head.bytes.clone());
                (
                    200,
                    json!({"schema": 1, "drive_id": id, "revision": head.revision,
                    "name": head.name, "media_type": head.media_type,
                    "size": head.bytes.len(), "blake3": h}),
                )
            }
            _ => (404, error("not_found", "no such API route")),
        }
    }
}

/// BLAKE3 of `b` in hex, as the stores key bytes.
pub fn blake3_hex(b: &[u8]) -> String {
    blake3::hash(b).to_hex().to_string()
}

/// [`Store`]'s document routes with the bytes kept as files in a folder
/// and every body moved in pieces, never held whole, for tests that
/// bound a client's memory (ryuplm 9): `POST documents/has`, `PUT
/// documents/{blake3}`, `GET documents/{blake3}` and its `/links/`. No
/// Drive and no switches; one request per connection.
pub struct Spool {
    pub url: String,
}

impl Spool {
    /// Serves `slug`'s documents from `dir`, a file per BLAKE3.
    pub fn start(slug: &str, dir: &std::path::Path) -> Spool {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let base = format!("/api/v1/repos/{slug}/documents/");
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = spool_one(&dir, &base, stream);
            }
        });
        Spool { url }
    }
}

fn spool_json(w: &mut TcpStream, status: u16, v: &Value) -> std::io::Result<()> {
    let b = v.to_string();
    write!(
        w,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
        b.len()
    )
}

fn spool_one(dir: &std::path::Path, base: &str, stream: TcpStream) -> std::io::Result<()> {
    let mut r = BufReader::new(stream.try_clone()?);
    let mut w = stream;
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or("").to_owned();
    let path = words.next().unwrap_or("").to_owned();
    let mut len = 0u64;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = (&mut r).take(len);
    if let Some(h) = path.strip_prefix("/links/") {
        let Ok(mut f) = std::fs::File::open(dir.join(h)) else {
            return spool_json(&mut w, 404, &error("not_found", "no such document bytes"));
        };
        let size = f.metadata()?.len();
        write!(
            w,
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n"
        )?;
        std::io::copy(&mut f, &mut w)?;
        return Ok(());
    }
    let Some(rest) = path.strip_prefix(base) else {
        return spool_json(&mut w, 404, &error("not_found", "no such route"));
    };
    match (method.as_str(), rest) {
        ("POST", "has") => {
            let mut b = Vec::new();
            body.read_to_end(&mut b)?;
            let asked: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
            let held: Vec<&str> = asked["blake3"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|h| dir.join(h).is_file())
                .collect();
            spool_json(&mut w, 200, &json!({"schema": 1, "held": held}))
        }
        ("PUT", h) => {
            let part = dir.join(format!(".{h}.part"));
            let mut f = std::fs::File::create(&part)?;
            let mut hash = blake3::Hasher::new();
            let mut piece = vec![0u8; 64 << 10];
            let mut size = 0u64;
            loop {
                let n = body.read(&mut piece)?;
                if n == 0 {
                    break;
                }
                hash.update(&piece[..n]);
                f.write_all(&piece[..n])?;
                size += n as u64;
            }
            drop(f);
            if hash.finalize().to_hex().as_str() != h {
                std::fs::remove_file(&part)?;
                return spool_json(
                    &mut w,
                    400,
                    &error("invalid_request", "the body's BLAKE3 isn't the key"),
                );
            }
            let held = dir.join(h).is_file();
            std::fs::rename(&part, dir.join(h))?;
            spool_json(
                &mut w,
                if held { 200 } else { 201 },
                &json!({"schema": 1, "blake3": h, "size": size, "held": held}),
            )
        }
        ("GET", h) => match std::fs::metadata(dir.join(h)) {
            Ok(m) if m.is_file() => spool_json(
                &mut w,
                200,
                &json!({"schema": 1, "blake3": h, "size": m.len(),
                    "url": format!("/links/{h}"), "expires_at": EXPIRES}),
            ),
            _ => spool_json(&mut w, 404, &error("not_found", "no such document bytes")),
        },
        _ => spool_json(&mut w, 404, &error("not_found", "no such route")),
    }
}

fn reply(status: u16, v: &Value) -> Reply {
    (status, "application/json", v.to_string().into_bytes())
}

fn error(code: &str, message: &str) -> Value {
    json!({"error": {"code": code, "message": message}})
}

/// `%XX` decoded, as a path segment or query value arrives.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(x) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(x);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_holds_bytes_by_hash_and_links_them() {
        let (fake, store) = Store::start("acme/w");
        let c = crate::Client::new(&fake.url, "t");
        let h = blake3::hash(b"pdf").to_hex().to_string();
        let v = c
            .post(
                "/repos/acme/w/documents/has",
                &json!({"schema": 1, "blake3": [h]}),
            )
            .unwrap();
        assert_eq!(v["held"], json!([]));
        let v = c
            .put_bytes(&format!("/repos/acme/w/documents/{h}"), b"pdf")
            .unwrap();
        assert_eq!(v["held"], false);
        assert_eq!(
            c.put_bytes(&format!("/repos/acme/w/documents/{h}"), b"pdf")
                .unwrap()["held"],
            true
        );
        // The wrong bytes under a key are refused.
        let e = c
            .put_bytes(&format!("/repos/acme/w/documents/{h}"), b"PDF")
            .unwrap_err();
        assert_eq!(e.code, ryu_doc::error::Code::ReviewInvalidRequest);
        let v = c.get(&format!("/repos/acme/w/documents/{h}")).unwrap();
        assert_eq!(
            c.download_up_to(v["url"].as_str().unwrap(), 4).unwrap(),
            b"pdf"
        );
        // A Drive file pins its head revision into the store.
        store.lock().unwrap().drive.insert(
            "f1".into(),
            vec![Revision::file("r1", "Spec.pdf", "application/pdf", b"one")],
        );
        let p = c
            .post("/repos/acme/w/drive/files/f1/pin", &json!({"schema": 1}))
            .unwrap();
        assert_eq!(
            (p["revision"].as_str(), p["size"].as_u64()),
            (Some("r1"), Some(3))
        );
        assert!(
            store
                .lock()
                .unwrap()
                .blobs
                .contains_key(p["blake3"].as_str().unwrap())
        );
        store.lock().unwrap().connected = false;
        let e = c
            .post("/repos/acme/w/drive/files/f1/pin", &json!({"schema": 1}))
            .unwrap_err();
        assert_eq!(e.code, ryu_doc::error::Code::DriveNotConnected);
    }
}
