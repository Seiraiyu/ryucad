//! ryueda 15.A: a project's files are written in one place, so every
//! write can be dry and judged. Every other write to disk in the crate's
//! code (outside tests) is in a file listed here with why it isn't a
//! project file.

use std::path::Path;

/// Files allowed to write to disk, and why.
const ALLOWED: &[(&str, &str)] = &[
    ("write.rs", "the one write path: put_files and keep"),
    (
        "activity.rs",
        "undo and redo put files back (ryu-session's log)",
    ),
    (
        "validate.rs",
        "a merge whose manifest holds a conflict record: no session",
    ),
    (
        "server.rs",
        "init: the project made before any session can serve it",
    ),
    (
        "cli.rs",
        "outputs where --out names (exports, renders, the PCBA and its models), and the merge driver's result file Git names",
    ),
    (
        "drivers.rs",
        "git install: the repository's .gitattributes, Git's setup",
    ),
    (
        "pdm/package.rs",
        "a release package written where --out names",
    ),
    (
        "parts.rs",
        "the parts cache: a downloaded model that doesn't parse is removed from it",
    ),
    (
        "client.rs",
        "`open`'s file of what the app says on stderr, in the run folder (#1904)",
    ),
    ("si/cache.rs", "the SI results cache, outside the project"),
    (
        "board/meshcache.rs",
        "the models' mesh cache, in the parts cache outside the project (19.F)",
    ),
    (
        "sim/cache.rs",
        "the simulation results cache, outside the project",
    ),
];

#[test]
fn one_place_writes_project_files() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let pats = [
        "write_atomic(",
        "fs::write(",
        "remove_file(",
        "fs::rename(",
        ".reload()",
    ];
    let mut found = Vec::new();
    walk(&src, &mut |path, text| {
        // A module's tests in a file of their own are tests.
        if path.file_name().is_some_and(|n| n == "tests.rs") {
            return;
        }
        // Only the code before the file's tests.
        let code = text.split("#[cfg(test)]").next().unwrap_or(text);
        let name = path
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for (n, line) in code.lines().enumerate() {
            let l = line.trim_start();
            if l.starts_with("//") || l.starts_with("use ") || l.starts_with("pub use") {
                continue;
            }
            if pats.iter().any(|p| l.contains(p)) && !ALLOWED.iter().any(|(f, _)| *f == name) {
                found.push(format!("{name}:{}: {}", n + 1, l));
            }
        }
    });
    assert!(
        found.is_empty(),
        "write project files through write::commit (15.A), or add the file to ALLOWED with why:\n{}",
        found.join("\n")
    );
}

fn walk(dir: &Path, f: &mut dyn FnMut(&Path, &str)) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk(&p, f);
        } else if p.extension().is_some_and(|x| x == "rs") {
            f(&p, &std::fs::read_to_string(&p).unwrap());
        }
    }
}
