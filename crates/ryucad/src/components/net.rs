//! HTTPS for component catalogues (ryucad 46.E): ureq on rustls, a
//! minute's quiet at most, the standard proxy environment, and a generic
//! User-Agent (`ryucad/<version>`: no user, machine or project). Every
//! failure is `parts_source_unreachable` naming the URL alone, which the
//! connector turns into `components_source_unreachable`.

use crate::error::Result;
use ryueda_parts::fetch::{Fetch, Method, Request, Response, unreachable};
use ryueda_parts::source::Call;
use std::time::Duration;

/// The most one page may be.
pub const MAX_BODY: u64 = 64 << 20;
/// A request this quiet fails.
pub const QUIET: Duration = Duration::from_secs(60);
/// What ryucad says it is.
pub const USER_AGENT: &str = concat!("ryucad/", env!("CARGO_PKG_VERSION"));

pub struct Https {
    agent: ureq::Agent,
}

impl Default for Https {
    fn default() -> Https {
        Https::new()
    }
}

impl Https {
    pub fn new() -> Https {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(QUIET))
            .timeout_recv_body(Some(QUIET))
            .user_agent(USER_AGENT)
            .build()
            .into();
        Https { agent }
    }
}

impl Fetch for Https {
    fn get(&self, url: &str, call: &Call) -> Result<Vec<u8>> {
        let r = self.send(&Request::get(url), call)?;
        if !r.ok() {
            return Err(
                unreachable(url, &format!("answered {}", r.status)).with("status", r.status)
            );
        }
        Ok(r.body)
    }

    fn send(&self, req: &Request, call: &Call) -> Result<Response> {
        call.go_on()?;
        let url = req.url.as_str();
        let sent = match req.method {
            Method::Get => {
                let mut r = self.agent.get(url);
                for (k, v) in &req.headers {
                    r = r.header(k.as_str(), v.as_str());
                }
                r.call()
            }
            Method::Post => {
                let mut r = self.agent.post(url);
                for (k, v) in &req.headers {
                    r = r.header(k.as_str(), v.as_str());
                }
                r.send(&req.body[..])
            }
        };
        let mut resp = sent.map_err(|e| unreachable(url, &e.to_string()))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        call.go_on()?;
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(|e| unreachable(url, &e.to_string()))?;
        Ok(Response {
            status,
            headers,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use std::io::{Read, Write};

    /// Answers one request with `head` and `body` on a thread, sending
    /// back the request line and headers it was asked.
    fn serve_once(
        head: &'static str,
        body: &'static [u8],
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/p", l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            // The whole request, body too, is read before answering:
            // closing a socket with bytes unread makes Windows send a
            // reset, which the client sees as os error 10053 (#1780).
            let mut got = Vec::new();
            let mut buf = [0u8; 8192];
            let end = loop {
                if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    break i + 4;
                }
                let n = s.read(&mut buf).unwrap();
                assert!(n > 0, "the request ended before its headers did");
                got.extend_from_slice(&buf[..n]);
            };
            let asked = String::from_utf8_lossy(&got[..end]).to_string();
            let length = asked
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            while got.len() < end + length {
                let n = s.read(&mut buf).unwrap();
                assert!(n > 0, "the request ended before its body did");
                got.extend_from_slice(&buf[..n]);
            }
            tx.send(asked).unwrap();
            let h = format!(
                "HTTP/1.1 {head}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(h.as_bytes()).unwrap();
            s.write_all(body).unwrap();
        });
        (at, rx)
    }

    #[test]
    fn https_fetches_says_who_it_is_and_why_it_cant() {
        let f = Https::new();
        let (at, rx) = serve_once("200 OK", b"hello");
        assert_eq!(f.get(&at, &Call::default()).unwrap(), b"hello");
        let asked = rx.recv().unwrap().to_ascii_lowercase();
        assert!(
            asked.contains(&format!("user-agent: {}", USER_AGENT.to_ascii_lowercase())),
            "{asked}"
        );
        let (at, _rx) = serve_once("503 Service Unavailable", b"");
        let e = f.get(&at, &Call::default()).unwrap_err();
        assert_eq!(
            (e.code, &e.details["status"]),
            (Code::PartsSourceUnreachable, &serde_json::json!(503))
        );
        let (at, rx) = serve_once("200 OK", b"{}");
        let r = f
            .send(
                &Request::post(&at, b"{\"pageNum\":2}".to_vec())
                    .header("Content-Type", "application/json"),
                &Call::default(),
            )
            .unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, &b"{}"[..]));
        assert!(rx.recv().unwrap().starts_with("POST /p HTTP/1.1"));
        // Nothing listening: the URL is named.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead = format!("http://{}/p", l.local_addr().unwrap());
        drop(l);
        let e = f.get(&dead, &Call::default()).unwrap_err();
        assert_eq!(
            (e.code, e.details["url"].as_str()),
            (Code::PartsSourceUnreachable, Some(dead.as_str()))
        );
    }
}
