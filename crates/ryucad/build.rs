//! Records the git commit and target triple for `ryucad version`.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
}

fn main() {
    // Release builds set RYUCAD_COMMIT; local builds ask git, and a build
    // from a source archive reports `unknown`.
    let commit = std::env::var("RYUCAD_COMMIT")
        .ok()
        .or_else(|| git(&["rev-parse", "--short=12", "HEAD"]))
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=RYUCAD_COMMIT={commit}");
    // A commit the release workflow gave, not one read from a checkout:
    // with a stamped version, what makes a build a release whose cache
    // entries other machines share (`cache::build_identity`).
    let given = std::env::var("RYUCAD_COMMIT").is_ok_and(|c| !c.is_empty());
    println!(
        "cargo:rustc-env=RYUCAD_COMMIT_GIVEN={}",
        if given { "1" } else { "0" }
    );
    println!(
        "cargo:rustc-env=RYUCAD_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
    println!("cargo:rerun-if-env-changed=RYUCAD_COMMIT");
    // Rerun when HEAD moves: a checkout changes HEAD, a commit changes the
    // branch's ref (loose or packed).
    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={head}");
    }
    if let Some(r) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) = git(&["rev-parse", "--git-path", &r])
    {
        println!("cargo:rerun-if-changed={path}");
    }
    // Only if it exists: Cargo reruns a build script whose watched file is
    // missing on every build, and a fresh fetch (actions/checkout) has no
    // packed-refs, so each app test's `cargo build -p ryucad` rebuilt
    // ryucad. Packing a loose ref deletes it, which the watch above sees.
    if let Some(packed) = git(&["rev-parse", "--git-path", "packed-refs"])
        && std::path::Path::new(&packed).exists()
    {
        println!("cargo:rerun-if-changed={packed}");
    }
    skills();
}

/// Embeds `skills/` for `ryucad::skills` (design 1436): `FILES`, every
/// file's relative path (always `/`) and text, sorted, and `HASH`, the
/// first 12 hex digits of SHA-256 over each path, a 0 byte, its bytes and
/// a 0 byte: ryueda's build.rs's rule, so the two products hash alike.
fn skills() {
    use sha2::{Digest, Sha256};
    use std::path::{Path, PathBuf};
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for p in entries {
            println!("cargo:rerun-if-changed={}", p.display());
            if p.is_dir() {
                walk(root, &p, out);
            } else if p.extension().is_some_and(|e| e == "md") {
                let rel: Vec<String> = p
                    .strip_prefix(root)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.push((rel.join("/"), p));
            }
        }
    }
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("skills");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    files.sort();
    let mut h = Sha256::new();
    let mut src = String::from("pub static FILES: &[(&str, &str)] = &[\n");
    for (rel, abs) in &files {
        h.update(rel.as_bytes());
        h.update([0]);
        h.update(std::fs::read(abs).unwrap());
        h.update([0]);
        src += &format!(
            "    ({rel:?}, include_str!({:?})),\n",
            abs.to_str().unwrap()
        );
    }
    src += "];\n";
    let hex: String = h
        .finalize()
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect();
    src += &format!("pub const HASH: &str = {hex:?};\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("skills.rs");
    std::fs::write(out, src).unwrap();
}
