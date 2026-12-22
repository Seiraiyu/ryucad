//! The client against the stand-in service.

use ryu_review::testing::Http10;
use ryu_review::testing::{Fake, json};
use ryu_review::{Client, Product};
use serde_json::json as j;
use std::time::Duration;

#[test]
fn a_product_names_itself_and_finds_its_service() {
    let fake = Fake::start(vec![json("GET", "/api/v1/x", 200, j!({"ok": 1}))]);
    // A variable only this test sets: no machine's token or preference.
    static P: Product = Product {
        name: "ryutest",
        version: "1.2.3",
        url_var: "RYU_REVIEW_TEST_URL",
        token_var: "RYU_REVIEW_TEST_TOKEN",
        url_pref: || None,
    };
    // SAFETY: this test binary sets only its own variables, before any
    // thread reads them.
    unsafe {
        std::env::set_var("RYU_REVIEW_TEST_URL", &fake.url);
        std::env::set_var("RYU_REVIEW_TEST_TOKEN", "tok");
    }
    assert_eq!(P.client().unwrap().get("/x").unwrap(), j!({"ok": 1}));
    assert_eq!(
        fake.seen.lock().unwrap()[0].auth.as_deref(),
        Some("Bearer tok")
    );
    let c = Client::new(&fake.url, "tok");
    assert_eq!(c.get("/x").unwrap(), j!({"ok": 1}));
}

struct Toy;
impl ryu_git::Layout for Toy {
    const NAME: &'static str = "toy";
    const MANIFEST: &'static str = "toy.json";
    const ROOT_FILES: &'static [&'static str] = &["toy.json"];
    const FOLDERS: &'static [&'static str] = &[];
    fn project_file(rel: &str) -> bool {
        rel == "toy.json"
    }
}

/// `git` in `dir`, reading neither the user's config nor the system's.
fn git(dir: &std::path::Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .current_dir(dir)
        .env(
            "GIT_CONFIG_GLOBAL",
            std::env::temp_dir().join("ryu-review-no-gitconfig"),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn shared_actions_ask_the_service_about_the_clones_pull_request() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path();
    git(top, &["init", "-q", "-b", "feature/arm"]);
    std::fs::write(top.join("toy.json"), "{}\n").unwrap();
    git(top, &["add", "."]);
    git(top, &["commit", "-q", "-m", "toy"]);
    git(
        top,
        &["remote", "add", "origin", "git@github.com:acme/widget.git"],
    );
    let fake = Fake::start(vec![
        json(
            "GET",
            "/api/v1/repos/acme/widget/pulls?branch=feature%2Farm",
            200,
            j!({"pulls": [{"number": 7}]}),
        ),
        json(
            "GET",
            "/api/v1/repos/acme/widget/pulls/7",
            200,
            j!({"renders": [
                {"project": "", "part": "p", "side": "before", "url": "/api/v1/artifacts/k1"},
                {"project": "eda/board", "block": "breakout", "sheet": "s1", "side": "after",
                 "format": "svg", "url": "/api/v1/artifacts/k2"}]}),
        ),
        (
            "GET",
            "/api/v1/artifacts/k1".to_owned(),
            200,
            "image/png",
            vec![1],
        ),
        (
            "GET",
            "/api/v1/artifacts/k2".to_owned(),
            200,
            "image/svg+xml",
            b"<svg/>".to_vec(),
        ),
        json(
            "POST",
            "/api/v1/repos/acme/widget/pulls/7/threads",
            201,
            j!({"id": "t1"}),
        ),
    ]);
    static P: Product = Product {
        name: "ryutest",
        version: "0",
        url_var: "RYU_REVIEW_TEST2_URL",
        token_var: "RYU_REVIEW_TEST2_TOKEN",
        url_pref: || None,
    };
    // SAFETY: only this binary's own variables, each test its own.
    unsafe {
        std::env::set_var("RYU_REVIEW_TEST2_URL", &fake.url);
        std::env::set_var("RYU_REVIEW_TEST2_TOKEN", "tok");
    }
    use ryu_review::Action;
    let v = ryu_review::run::<Toy>(top, &P, Action::Status { pr: None }).unwrap();
    assert_eq!(
        (&v["repo"], &v["pull"]),
        (&j!("acme/widget"), &j!(7)),
        "{v}"
    );
    let out = top.join("renders");
    let v = ryu_review::run::<Toy>(
        top,
        &P,
        Action::Renders {
            pr: Some(7),
            out: out.clone(),
        },
    )
    .unwrap();
    assert_eq!(v["files"].as_array().unwrap().len(), 2, "{v}");
    assert_eq!(
        std::fs::read(out.join("root-p-before.png")).unwrap(),
        vec![1]
    );
    assert_eq!(
        std::fs::read(out.join("eda_board-breakout-s1-after.svg")).unwrap(),
        b"<svg/>"
    );
    let v = ryu_review::run::<Toy>(
        top,
        &P,
        Action::Comment {
            reference: "board:breakout/r1".into(),
            text: "why 10k?".into(),
            pr: Some(7),
            commit: None,
            project: None,
        },
    )
    .unwrap();
    assert_eq!(v["id"], "t1");
    let seen = fake.seen.lock().unwrap();
    let posted: serde_json::Value = serde_json::from_str(&seen.last().unwrap().body).unwrap();
    assert_eq!(posted, j!({"ref": "board:breakout/r1", "body": "why 10k?"}));
    drop(seen);
    // A part two projects share is named by its project (#1300).
    let v = ryu_review::run::<Toy>(
        top,
        &P,
        Action::Comment {
            reference: "board:breakout/r1".into(),
            text: "which one?".into(),
            pr: Some(7),
            commit: None,
            project: Some("packages".into()),
        },
    )
    .unwrap();
    assert_eq!(v["id"], "t1");
    let seen = fake.seen.lock().unwrap();
    let posted: serde_json::Value = serde_json::from_str(&seen.last().unwrap().body).unwrap();
    assert_eq!(
        posted,
        j!({"ref": "board:breakout/r1", "body": "which one?", "project": "packages"})
    );
}

#[test]
fn a_handler_answers_each_request_from_what_it_asked() {
    let fake = ryu_review::testing::Fake::serve(|s| {
        let body = serde_json::json!({"path": s.path, "method": s.method}).to_string();
        (200, "application/json", body.into_bytes())
    });
    let c = ryu_review::Client::new(&fake.url, "t");
    let v = c.get("/x?y=1").unwrap();
    assert_eq!(
        (v["path"].as_str(), v["method"].as_str()),
        (Some("/api/v1/x?y=1"), Some("GET"))
    );
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
}

#[test]
fn the_fake_ledger_hands_out_reserves_and_answers() {
    use ryu_doc::error::Code;
    use ryu_review::testing::Ledger;
    use serde_json::json;
    let (fake, ledger) = Ledger::start("acme/widgets");
    let c = ryu_review::Client::new(&fake.url, "t");
    let cat = "0123456789abcdef0123456789abcdef";
    let other = "fedcba9876543210fedcba9876543210";
    let base = "/repos/acme/widgets/numbers";
    // Above the floor, then on from where the sequence is.
    let v = c
        .post(
            &format!("{base}/next"),
            &json!({"catalogue": cat, "template": "M-{seq:3}", "count": 2, "floor": 7}),
        )
        .unwrap();
    assert_eq!(
        (v["schema"].clone(), v["numbers"].clone()),
        (json!(1), json!(["M-008", "M-009"]))
    );
    let v = c
        .post(
            &format!("{base}/next"),
            &json!({"catalogue": other, "template": "M-{seq:3}"}),
        )
        .unwrap();
    assert_eq!(v["numbers"], json!(["M-010"]));
    // All or none: one number held for another catalogue refuses the call.
    let e = c
        .post(
            &format!("{base}/reserve"),
            &json!({"catalogue": other, "numbers": ["M-008", "X 1"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, Code::PartNumberTaken);
    assert_eq!(e.details["service"]["taken"][0]["number"], "M-008");
    assert_eq!(
        e.details["service"]["taken"][0]["holders"][0]["catalogue"],
        cat
    );
    assert!(!ledger.lock().unwrap().reserved.contains_key("X 1"));
    c.post(
        &format!("{base}/reserve"),
        &json!({"catalogue": other, "numbers": ["X 1"]}),
    )
    .unwrap();
    let v = c
        .get(&format!("{base}/{}", ryu_review::escape("X 1")))
        .unwrap();
    assert_eq!(
        (v["number"].as_str(), v["holders"][0]["kind"].as_str()),
        (Some("X 1"), Some("reserved"))
    );
    let v = c.get(&format!("{base}?catalogue={other}")).unwrap();
    let listed: Vec<&str> = v["reservations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["number"].as_str().unwrap())
        .collect();
    assert_eq!(listed, ["M-010", "X 1"]);
    assert_eq!(v["after"], serde_json::Value::Null);
    // A bound number is held for its item; a refusal answers every call.
    ledger
        .lock()
        .unwrap()
        .bound
        .insert("B-1".into(), (other.into(), "k3v9q2m8x4c1p".into()));
    let v = c.get(&format!("{base}/B-1")).unwrap();
    assert_eq!(
        (
            v["holders"][0]["kind"].as_str(),
            v["holders"][0]["item"].as_str()
        ),
        (Some("bound"), Some("k3v9q2m8x4c1p"))
    );
    ledger.lock().unwrap().refuse = Some((403, "not_in_beta".into()));
    assert_eq!(
        c.get(&format!("{base}/B-1")).unwrap_err().code,
        Code::ReviewNotInBeta
    );
    assert_eq!(ledger.lock().unwrap().next_calls, 2);
}

#[test]
fn bytes_go_up_by_put_and_their_refusals_say_why() {
    use ryu_doc::error::Code;
    use ryu_review::testing::{Reply, not_found};
    let fake = Fake::serve(|s| -> Reply {
        match (s.method.as_str(), s.path.as_str()) {
            ("PUT", "/api/v1/repos/acme/w/documents/ok") => {
                assert_eq!(s.bytes, b"\x00\xffbytes");
                (
                    201,
                    "application/json",
                    br#"{"schema":1,"held":false}"#.to_vec(),
                )
            }
            ("PUT", _) => (
                413,
                "application/json",
                br#"{"error":{"code":"limit_exceeded","message":"over the limit"}}"#.to_vec(),
            ),
            ("POST", "/api/v1/repos/acme/w/drive/files/x/pin") => (
                409,
                "application/json",
                br#"{"error":{"code":"drive_not_connected","message":"no connection"}}"#.to_vec(),
            ),
            _ => not_found(),
        }
    });
    let c = Client::new(&fake.url, "t");
    let v = c
        .put_bytes("/repos/acme/w/documents/ok", b"\x00\xffbytes")
        .unwrap();
    assert_eq!(v["held"], false);
    let e = c
        .put_bytes("/repos/acme/w/documents/big", b"x")
        .unwrap_err();
    assert_eq!(
        (e.code, e.details["status"].clone()),
        (Code::ReviewLimitExceeded, j!(413))
    );
    let e = c
        .post("/repos/acme/w/drive/files/x/pin", &j!({"schema": 1}))
        .unwrap_err();
    assert_eq!(e.code, Code::DriveNotConnected);
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), b"\x00\xffbytes").unwrap();
    c.put_file("/repos/acme/w/documents/ok", file.path())
        .unwrap();
}

#[test]
fn a_download_streams_into_a_writer_up_to_its_limit() {
    use ryu_doc::error::Code;
    let bytes = || b"abcd".to_vec();
    let own = Fake::start(vec![(
        "GET",
        "/api/v1/links/x".into(),
        200,
        "application/octet-stream",
        bytes(),
    )]);
    let other = Fake::start(vec![(
        "GET",
        "/links/y".into(),
        200,
        "application/octet-stream",
        bytes(),
    )]);
    let c = Client::new(&own.url, "tok");
    // The body, written in pieces, and its count; the token to the
    // service itself only.
    let mut got = Vec::new();
    assert_eq!(c.download_to("/api/v1/links/x", 5, &mut got).unwrap(), 4);
    assert_eq!(got, b"abcd");
    assert_eq!(
        own.seen.lock().unwrap()[0].auth.as_deref(),
        Some("Bearer tok")
    );
    let mut got = Vec::new();
    let far = format!("{}/links/y", other.url);
    assert_eq!(c.download_to(&far, 5, &mut got).unwrap(), 4);
    assert_eq!(other.seen.lock().unwrap()[0].auth, None);
    // ureq's limit is exclusive: a body of the limit or more is the
    // bytes' fault, `review_failed` with `details.limit`.
    let e = c
        .download_to("/api/v1/links/x", 4, &mut Vec::new())
        .unwrap_err();
    assert_eq!((e.code, &e.details["limit"]), (Code::ReviewFailed, &j!(4)));
    // download_up_to is the same call into a Vec.
    assert_eq!(c.download_up_to("/api/v1/links/x", 5).unwrap(), b"abcd");
    // A writer that refuses is `io`, not the network's fault.
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("disk full"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let e = c.download_to("/api/v1/links/x", 5, &mut Full).unwrap_err();
    assert_eq!(e.code, Code::Io);
}

#[test]
fn the_spool_keeps_bytes_as_files_and_links_them() {
    use ryu_doc::error::Code;
    use ryu_review::testing::Spool;
    let d = tempfile::tempdir().unwrap();
    let s = Spool::start("acme/w", d.path());
    let c = Client::new(&s.url, "t");
    let h = blake3_hex(b"pdf");
    let has = |c: &Client| {
        c.post(
            "/repos/acme/w/documents/has",
            &j!({"schema": 1, "blake3": [&h]}),
        )
        .unwrap()["held"]
            .clone()
    };
    assert_eq!(has(&c), j!([]));
    let file = d.path().join("src.pdf");
    std::fs::write(&file, b"pdf").unwrap();
    let v = c
        .put_file(&format!("/repos/acme/w/documents/{h}"), &file)
        .unwrap();
    assert_eq!(
        (v["size"].as_u64(), v["held"].as_bool()),
        (Some(3), Some(false))
    );
    assert_eq!(std::fs::read(d.path().join(&h)).unwrap(), b"pdf");
    assert_eq!(has(&c), j!([&h]));
    // The wrong bytes under a key are refused and nothing is kept.
    let e = c
        .put_bytes(
            &format!("/repos/acme/w/documents/{}", blake3_hex(b"x")),
            b"y",
        )
        .unwrap_err();
    assert_eq!(e.code, Code::ReviewInvalidRequest);
    assert!(!d.path().join(blake3_hex(b"x")).exists());
    let v = c.get(&format!("/repos/acme/w/documents/{h}")).unwrap();
    let mut got = Vec::new();
    c.download_to(v["url"].as_str().unwrap(), 4, &mut got)
        .unwrap();
    assert_eq!(got, b"pdf");
    let e = c.get("/repos/acme/w/documents/nope").unwrap_err();
    assert_eq!(e.code, Code::ReviewNotFound);
}

fn blake3_hex(b: &[u8]) -> String {
    ryu_review::testing::blake3_hex(b)
}

/// #1452: an HTTP/1.0 server closes after each answer without saying so,
/// and holds the socket a moment after `has`. The `PUT` that follows goes
/// on the closing connection, fails before any answer, and goes again on
/// a fresh one, so it is stored once. With `Connection: close` it goes
/// on a new connection from the start.
#[test]
fn a_put_by_hash_survives_an_http_1_0_server_closing() {
    let h = "ab".repeat(32);
    for close in [false, true] {
        let s = Http10::start(close, Duration::from_millis(300));
        let c = Client::new(&s.url, "t");
        let has = c
            .post(
                "/repos/acme/w/documents/has",
                &j!({"schema": 1, "blake3": [h]}),
            )
            .unwrap();
        assert_eq!(has["held"], j!([]));
        let put = c
            .put_bytes(&format!("/repos/acme/w/documents/{h}"), b"pdf")
            .unwrap_or_else(|e| panic!("close {close}: {e}"));
        assert_eq!(put["schema"], 1, "{put}");
        let seen = s.seen.lock().unwrap().clone();
        assert_eq!(
            seen.iter().filter(|(m, _)| m == "PUT").count(),
            1,
            "{seen:?}"
        );
    }
}

/// #1452: a POST that only reads (`post_read`, `documents/has`) goes again
/// on a fresh connection when the pooled one is closing; one that isn't
/// read-only (`post`) is sent once and fails, as before.
#[test]
fn only_a_read_only_post_goes_twice() {
    let body = j!({"schema": 1, "blake3": []});
    let s = Http10::start(false, Duration::from_millis(300));
    let c = Client::new(&s.url, "t");
    for _ in 0..2 {
        assert_eq!(
            c.post_read("/repos/acme/w/documents/has", &body).unwrap()["held"],
            j!([])
        );
    }
    let s = Http10::start(false, Duration::from_millis(300));
    let c = Client::new(&s.url, "t");
    c.post("/repos/acme/w/documents/has", &body).unwrap();
    let e = c.post("/repos/acme/w/documents/has", &body).unwrap_err();
    assert_eq!(e.code, ryu_doc::error::Code::ReviewUnreachable, "{e}");
    assert_eq!(s.seen.lock().unwrap().len(), 1, "sent once");
}
