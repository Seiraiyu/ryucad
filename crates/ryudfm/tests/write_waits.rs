//! A command working by itself (`--no-daemon`) says on stderr what its
//! write waits for, and its answer is the same (#2686). Alone in its file:
//! it sets the environment of its own process.

use serde_json::Value;

const JOB: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/corpus/minimal-clean.tgz"
);

#[test]
fn a_write_without_a_daemon_says_what_it_waits_for() {
    let dir = tempfile::tempdir().unwrap();
    let (root, run) = (dir.path().join("p"), dir.path().join("run"));
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let ryudfm = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ryudfm"))
            .args(args)
            .arg("--no-daemon")
            .current_dir(&root)
            .env("RYUDFM_RUNTIME_DIR", &run)
            .env("RYUDFM_CONFIG_DIR", dir.path().join("config"))
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            // Past the 5 s after which it says so.
            .env(ryu_session::lock::TEST_WAIT_VAR, "7000")
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        let said = String::from_utf8(out.stderr).unwrap();
        (out.status.code().unwrap(), v, said)
    };
    let (code, v, said) = ryudfm(&["init"]);
    assert_eq!((code, said.as_str()), (0, ""), "{v}");

    // SAFETY: the only test in this process.
    unsafe { std::env::set_var("RYUDFM_RUNTIME_DIR", &run) };
    let held = ryu_session::lock::try_take::<ryudfm::Dfm>(&root, "import").unwrap();
    assert!(held.is_some());
    let (code, v, said) = ryudfm(&["import", JOB, "--board", "mc"]);
    assert_eq!(
        (code, &v["error"]["code"]),
        (4, &Value::from("busy")),
        "{v}"
    );
    let line = format!(
        "ryudfm: waiting for process {} (`import`) to finish writing to the project",
        std::process::id()
    );
    assert_eq!(said.lines().collect::<Vec<_>>(), [line], "{v}");

    // Nothing in the way, nothing to say.
    drop(held);
    let (code, v, said) = ryudfm(&["import", JOB, "--board", "mc"]);
    assert_eq!((code, said.as_str()), (0, ""), "{v}");
}
