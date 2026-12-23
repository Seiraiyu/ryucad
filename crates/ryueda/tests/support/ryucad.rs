//! The `ryucad` beside the tests' `ryueda`, the mesher of the 3D board
//! (ryueda 19.F), for the tests that run it.

/// The `ryucad` beside this test's `ryueda` (ryueda 19.F): CI's archive
/// holds it (`RYUCAD_TEST_PREBUILT`); otherwise it is built once a run.
/// ryueda never depends on ryucad, so it is a program here, as it is
/// installed beside ryueda.
pub fn ryucad_exe() -> std::path::PathBuf {
    static BUILT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            let exe = std::path::Path::new(env!("CARGO_BIN_EXE_ryueda"))
                .with_file_name(format!("ryucad{}", std::env::consts::EXE_SUFFIX));
            if std::env::var("RYUCAD_TEST_PREBUILT").is_ok_and(|v| !v.is_empty()) {
                assert!(
                    exe.is_file(),
                    "RYUCAD_TEST_PREBUILT, but no {}",
                    exe.display()
                );
                return exe;
            }
            let profile = exe.parent().unwrap();
            let mut cmd = std::process::Command::new(env!("CARGO"));
            cmd.args(["build", "-p", "ryucad", "--bin", "ryucad"]);
            match profile.file_name().and_then(|n| n.to_str()) {
                Some("debug") | None => {}
                Some("release") => {
                    cmd.arg("--release");
                }
                Some(other) => {
                    cmd.args(["--profile", other]);
                }
            }
            for (k, _) in std::env::vars() {
                if k.starts_with("CARGO_PKG_")
                    || k.starts_with("CARGO_MANIFEST_")
                    || k.starts_with("CARGO_BIN_EXE_")
                    || [
                        "CARGO_CRATE_NAME",
                        "CARGO_PRIMARY_PACKAGE",
                        "CARGO_TARGET_TMPDIR",
                    ]
                    .contains(&k.as_str())
                {
                    cmd.env_remove(k);
                }
            }
            assert!(cmd.status().unwrap().success(), "cargo build -p ryucad");
            exe
        })
        .clone()
}
