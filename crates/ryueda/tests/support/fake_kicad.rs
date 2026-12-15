//! KiCad's libraries' site as `ryueda_parts::kicad::testing` writes it
//! (our own fixture, in GitLab's archive shapes), and the fixture's models
//! at GitLab's raw path, over HTTP on a local port (`RYUEDA_KICAD_URL`,
//! with `RYUEDA_KICAD_SHA256` the fixture's hashes). Every path served is
//! counted, so a scenario sees a model fetched once.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct Site {
    pub base: String,
    /// `RYUEDA_KICAD_SHA256`'s value for the fixture's archives.
    pub sha256: String,
    /// How many times each path was served.
    pub served: Arc<Mutex<BTreeMap<String, usize>>>,
}

pub fn start() -> Site {
    start_slow(std::time::Duration::ZERO)
}

/// [`start`], each model answered only after `delay`.
pub fn start_slow(delay: std::time::Duration) -> Site {
    let (archives, pins) = ryueda_parts::kicad::testing::archives();
    let mut files: Vec<(String, Vec<u8>)> = archives
        .into_iter()
        .map(|(a, b)| (format!("/{a}"), b))
        .collect();
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad-lib/3dmodels");
    for lib in std::fs::read_dir(&models).unwrap().flatten() {
        for m in std::fs::read_dir(lib.path()).unwrap().flatten() {
            files.push((
                format!(
                    "/kicad-packages3D/-/raw/{}/{}/{}",
                    ryueda_parts::kicad::VERSION,
                    lib.file_name().to_str().unwrap(),
                    m.file_name().to_str().unwrap()
                ),
                std::fs::read(m.path()).unwrap(),
            ));
        }
    }
    let files = Arc::new(files);
    let served: Arc<Mutex<BTreeMap<String, usize>>> = Arc::default();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let count = served.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (files, count) = (files.clone(), count.clone());
            std::thread::spawn(move || {
                let Ok(read) = s.try_clone() else { return };
                let mut r = BufReader::new(read);
                let mut line = String::new();
                if r.read_line(&mut line).is_err() {
                    return;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).is_err() || h.trim().is_empty() {
                        break;
                    }
                }
                let path = path.strip_prefix("/libraries").unwrap_or(&path).to_owned();
                *count.lock().unwrap().entry(path.clone()).or_default() += 1;
                if path.contains(".3dshapes/") {
                    std::thread::sleep(delay);
                }
                let mut s = s;
                match files.iter().find(|(n, _)| *n == path) {
                    Some((_, body)) => {
                        let _ = write!(
                            s,
                            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = s.write_all(body);
                    }
                    None => {
                        let _ = s.write_all(
                            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        );
                    }
                }
            });
        }
    });
    Site {
        base: format!("http://{addr}/libraries"),
        sha256: ryueda_parts::kicad::testing::sha_var(&pins),
        served,
    }
}
