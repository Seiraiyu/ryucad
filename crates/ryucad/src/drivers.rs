//! Registering ryucad with Git, so that `git diff` reads feature files as
//! values and `git merge` merges them value by value: the project's
//! `.gitattributes`, which says which files Git hands to ryucad; the driver
//! entries in Git's config, which say how; and, per clone, the hooks that
//! refuse a merge commit while a project's merge is unresolved:
//! `pre-merge-commit`, which Git runs before committing a merge itself, and
//! `pre-commit`, which it runs when someone commits a merge it stopped
//! (and a cherry-pick or revert it stopped), and where the check costs
//! nothing outside a merge. The attributes are a project file, committed;
//! the config and the hooks are each clone's or user's, written by the
//! installers and `ryucad git install`. These are, with nothing else, the
//! Git config ryucad writes.
//!
//! Git's merge follows renames by default, and feature files are small and
//! alike, so a feature deleted on one side and another added there looks
//! like a rename: the merge driver never sees the real three-way merge, an
//! edit is lost and an ID collision goes unseen. Each clone therefore gets
//! `merge.renames=false` (Git 2.47 ignored it; 2.50 honours it), never the
//! user's global config, which every other repository reads too; `merge
//! status` still reports a merge that followed a rename.

use crate::error::{Error, Result};
use serde_json::Value;
use std::path::Path;

/// The project's attributes file, beside its manifest; its patterns are
/// relative to the project folder.
pub use crate::doc::project::ATTRIBUTES;

/// The lines ryucad needs in it: its own files (the material library
/// among them) and ryupdm's, and the
/// attributes file itself, which ryucad writes too. `eol=lf` keeps them
/// canonical in every checkout: Git for Windows would otherwise check them
/// out with CRLF.
pub const LINES: [&str; 13] = [
    "ryucad.json merge=ryucad diff=ryucad text eol=lf",
    "ryupdm.json merge=ryucad diff=ryucad text eol=lf",
    "materials.json merge=ryucad diff=ryucad text eol=lf",
    "hole_standards.json merge=ryucad diff=ryucad text eol=lf",
    "components.json merge=ryucad diff=ryucad text eol=lf",
    "ryucad.lock merge=ryucad diff=ryucad text eol=lf",
    // The project's parameters, at its root only: a part's are under
    // `parts/`.
    "/parameters.json merge=ryucad diff=ryucad text eol=lf",
    "parts/**/*.json merge=ryucad diff=ryucad text eol=lf",
    "releases/**/*.json merge=ryucad diff=ryucad text eol=lf",
    "annotations/*.json merge=ryucad diff=ryucad text eol=lf",
    "measures/*.json merge=ryucad diff=ryucad text eol=lf",
    "templates/*.json merge=ryucad diff=ryucad text eol=lf",
    ".gitattributes text eol=lf",
];

/// Lines an earlier ryucad wrote, which [`LINES`] replace.
const OLD_LINES: [&str; 6] = [
    "ryucad.json diff=ryucad",
    "parts/**/*.json diff=ryucad",
    "ryucad.json merge=ryucad diff=ryucad",
    "ryupdm.json merge=ryucad diff=ryucad",
    "parts/**/*.json merge=ryucad diff=ryucad",
    "releases/**/*.json merge=ryucad diff=ryucad",
];

/// The comment that heads ryucad's lines.
const HEADER: &str = "# ryucad: Git reads these files through ryucad (`ryucad git install`)";

/// The config entry Git's diff runs.
pub const TEXTCONV: &str = "diff.ryucad.textconv";

/// The config entry naming the merge driver, for Git's messages.
pub const MERGE_NAME: &str = "merge.ryucad.name";

/// The config entry Git's merge runs.
pub const MERGE_DRIVER: &str = "merge.ryucad.driver";

/// The line a project needs once it imports STEP files: Git must keep
/// their bytes exactly (no line endings converted, no line merges, no text
/// diffs), since import features name them by their hash.
pub const IMPORT_LINE: &str = "imports/** binary";

/// The lines of [`LINES`] that `text` doesn't have.
pub fn missing(text: &str) -> Vec<&'static str> {
    missing_for(text, false)
}

/// The lines of [`LINES`], and with `imports` [`IMPORT_LINE`], that
/// `text` doesn't have.
pub fn missing_for(text: &str, imports: bool) -> Vec<&'static str> {
    ATTRS.missing(text, imports.then_some(IMPORT_LINE))
}

/// Whether the project at `root` holds a file under `imports/`.
pub fn has_imports(root: &Path) -> bool {
    std::fs::read_dir(root.join(crate::doc::project::IMPORTS))
        .is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.path().is_file())))
}

/// `text` (the attributes file as it is, or empty) with every missing line
/// added at its end, and the lines an earlier ryucad wrote taken out.
pub fn with_lines(text: &str) -> String {
    with_lines_for(text, false)
}

/// [`with_lines`], with [`IMPORT_LINE`] too when `imports`.
pub fn with_lines_for(text: &str, imports: bool) -> String {
    ATTRS.with_lines(text, imports.then_some(IMPORT_LINE))
}

/// Writes the project's attributes file with ryucad's lines (and the
/// imports' when it has any), keeping whatever else it holds. Writes
/// nothing when they are all there.
pub fn write_attributes(root: &Path) -> Result<()> {
    let path = root.join(ATTRIBUTES);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(Error::io(&path, &e)),
    };
    let new = with_lines_for(&text, has_imports(root));
    if new != text {
        crate::doc::project::write_atomic(&path, new)?;
    }
    Ok(())
}

pub use ryu_git::drivers::{HOOKS, Hook, RENAMES, Setup};

/// ryucad's lines, as ryu-git writes them.
const ATTRS: ryu_git::drivers::Attributes = ryu_git::drivers::Attributes {
    header: HEADER,
    lines: &LINES,
    old: &OLD_LINES,
};

/// What ryucad registers with Git: its diff and merge drivers, and its
/// line in the clone's shared hook.
pub const DRIVERS: ryu_git::drivers::Drivers = ryu_git::drivers::Drivers {
    product: "ryucad",
    textconv: TEXTCONV,
    merge: Some((MERGE_NAME, MERGE_DRIVER)),
    hook: true,
};

/// The repository's setup for ryucad, or `None` outside one. Unit tests
/// read only the repository's own config: the user's global config (where
/// the installers put the drivers) and the system's must not decide what
/// they see.
pub fn setup(root: &Path) -> Option<Setup> {
    ryu_git::drivers::setup(root, &DRIVERS, cfg!(test))
}

/// The command Git runs for the diff driver.
pub fn textconv_command() -> Result<String> {
    ryu_git::drivers::textconv_command("ryucad")
}

/// The command Git runs for the merge driver: base, ours, theirs and the
/// path.
pub fn merge_command() -> Result<String> {
    ryu_git::drivers::merge_command("ryucad")
}

/// The line that runs ryucad's check from a hook.
pub fn hook_line() -> Result<String> {
    ryu_git::drivers::hook_line("ryucad")
}

/// `ryucad git install`: writes the driver entries to the user's global
/// Git config, or with `local` to the config of the repository at `here`,
/// with [`RENAMES`] off and ryucad's line in the clone's shared hooks
/// (except where someone else's is there, which is left alone and reported
/// with the line to add).
pub fn install(here: &Path, local: bool) -> Result<Value> {
    ryu_git::drivers::install(here, local, &DRIVERS, cfg!(test))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotations_merge_through_ryucad() {
        assert!(LINES.contains(&"annotations/*.json merge=ryucad diff=ryucad text eol=lf"));
    }

    #[test]
    fn drawing_templates_merge_through_ryucad() {
        assert!(LINES.contains(&"templates/*.json merge=ryucad diff=ryucad text eol=lf"));
    }

    #[test]
    fn lines_are_added_once_and_others_kept() {
        assert_eq!(missing(""), LINES);
        let ours = with_lines("");
        assert!(missing(&ours).is_empty());
        assert_eq!(with_lines(&ours), ours);
        let theirs = "*.png binary";
        let both = with_lines(theirs);
        assert!(both.starts_with("*.png binary\n# ryucad"), "{both}");
        assert_eq!(both.lines().count(), 15);
        // One line already there, written by hand with spaces.
        let one = with_lines("  ryucad.json merge=ryucad diff=ryucad text eol=lf  \n");
        assert_eq!(missing(&one), Vec::<&str>::new());
        assert_eq!(one.matches("ryucad.json").count(), 1);
        // A project that imports also keeps its STEP files' bytes.
        assert_eq!(missing_for(&ours, true), [IMPORT_LINE]);
        let with = with_lines_for(&ours, true);
        assert!(with.ends_with("imports/** binary\n"), "{with}");
        assert!(missing_for(&with, true).is_empty());
        assert_eq!(with_lines_for(&with, true), with);
    }

    #[test]
    fn imported_files_are_written_down_once_there_are_any() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_attributes(root).unwrap();
        let text = std::fs::read_to_string(root.join(ATTRIBUTES)).unwrap();
        assert!(!text.contains(IMPORT_LINE));
        assert!(!has_imports(root));
        std::fs::create_dir_all(root.join("imports")).unwrap();
        assert!(!has_imports(root));
        std::fs::write(root.join("imports/a.step"), "x").unwrap();
        assert!(has_imports(root));
        write_attributes(root).unwrap();
        let text = std::fs::read_to_string(root.join(ATTRIBUTES)).unwrap();
        assert_eq!(text.matches(IMPORT_LINE).count(), 1);
    }

    #[test]
    fn checkouts_keep_canonical_files_lf() {
        // Git for Windows checks text out with CRLF by default; canonical
        // files must come out as they went in.
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let git = |args: &[&str]| crate::git::tests::git(r, args);
        git(&["init", "-q"]);
        git(&["config", "core.autocrlf", "true"]);
        write_attributes(r).unwrap();
        std::fs::create_dir_all(r.join("parts/p/features")).unwrap();
        let text = "{\n  \"kind\": \"ryucad.feature\"\n}\n";
        for f in [
            "ryucad.json",
            "parts/p/part.json",
            "parts/p/features/a.json",
        ] {
            std::fs::write(r.join(f), text).unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-q", "--no-verify", "-m", "one"]);
        for f in [
            "ryucad.json",
            "parts/p/part.json",
            "parts/p/features/a.json",
        ] {
            std::fs::remove_file(r.join(f)).unwrap();
        }
        git(&["checkout", "--", "."]);
        for f in [
            "ryucad.json",
            "parts/p/part.json",
            "parts/p/features/a.json",
        ] {
            assert_eq!(std::fs::read_to_string(r.join(f)).unwrap(), text, "{f}");
        }
        // Issue #101: the attributes file itself too, or every `git add`
        // after ryucad writes it warns that LF will become CRLF.
        let attributes = std::fs::read_to_string(r.join(ATTRIBUTES)).unwrap();
        std::fs::remove_file(r.join(ATTRIBUTES)).unwrap();
        git(&["checkout", "--", "."]);
        let back = std::fs::read_to_string(r.join(ATTRIBUTES)).unwrap();
        assert_eq!(back, attributes);
        assert!(!back.contains('\r'));
    }

    #[test]
    fn a_file_without_its_own_line_gets_it_in_lf() {
        // Issue #101: what an earlier ryucad wrote, checked out with CRLF.
        let before: String = LINES
            .iter()
            .filter(|l| !l.starts_with(".gitattributes"))
            .map(|l| format!("{l}\r\n"))
            .collect();
        let before = format!("*.png binary\r\n{HEADER}\r\n{before}");
        assert_eq!(missing(&before), [".gitattributes text eol=lf"]);
        let after = with_lines(&before);
        assert_eq!(
            after,
            format!("*.png binary\n{HEADER}\n{}\n", LINES.join("\n"))
        );
    }

    #[test]
    fn an_earlier_ryucads_lines_are_replaced() {
        let old = format!(
            "*.png binary\n{HEADER}\nryucad.json diff=ryucad\nparts/**/*.json diff=ryucad\n"
        );
        let new = with_lines(&old);
        assert_eq!(
            new,
            format!("*.png binary\n{HEADER}\n{}\n", LINES.join("\n"))
        );
        assert!(missing(&new).is_empty());
    }

    #[test]
    fn commands_are_quoted_with_forward_slashes() {
        for (c, tail) in [
            (textconv_command().unwrap(), "' git textconv"),
            (merge_command().unwrap(), "' git merge-driver %O %A %B %P"),
            (hook_line().unwrap(), "' merge status --hook || exit 1"),
        ] {
            assert!(c.starts_with('\'') && c.ends_with(tail), "{c}");
            assert!(!c.contains('\\'), "{c}");
        }
        let script = ryu_git::drivers::hook_script("ryucad").unwrap();
        assert!(script.starts_with("#!/bin/sh\n# ryu: "), "{script}");
        assert!(script.ends_with("' merge status --hook\n"), "{script}");
    }

    #[test]
    fn writing_keeps_the_file_when_nothing_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        write_attributes(dir.path()).unwrap();
        let path = dir.path().join(ATTRIBUTES);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(missing(&text).is_empty());
        std::fs::write(&path, format!("{text}*.bin binary\n")).unwrap();
        write_attributes(dir.path()).unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .ends_with("*.bin binary\n")
        );
        assert!(setup(dir.path()).is_none());
    }

    #[test]
    fn a_clones_hook_is_found_and_judged() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        crate::git::tests::git(r, &["init", "-q"]);
        let s = setup(r).unwrap();
        assert_eq!(s.missing, [TEXTCONV, MERGE_DRIVER, RENAMES]);
        let hooks = r.join(".git/hooks");
        let path = hooks.join(HOOKS[0]);
        let first = |r: &Path| setup(r).unwrap().hooks[0].1.clone();
        assert_eq!(s.hooks[0], (HOOKS[0], Hook::Missing(path.clone())));
        assert_eq!(
            s.hooks[1],
            (HOOKS[1], Hook::Missing(hooks.join("pre-commit")))
        );
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::write(&path, "#!/bin/sh\necho mine\n").unwrap();
        assert_eq!(first(r), Hook::Foreign(path.clone()));
        // Someone's own hook that runs the check counts.
        std::fs::write(
            &path,
            format!("#!/bin/sh\necho mine\n{}\n", hook_line().unwrap()),
        )
        .unwrap();
        assert_eq!(first(r), Hook::Installed(path.clone()));
        std::fs::write(&path, ryu_git::drivers::hook_script("ryucad").unwrap()).unwrap();
        assert_eq!(first(r), Hook::Installed(path.clone()));
        crate::git::tests::git(r, &["config", MERGE_DRIVER, "x"]);
        assert_eq!(setup(r).unwrap().missing, [TEXTCONV, RENAMES]);
        crate::git::tests::git(r, &["config", RENAMES, "true"]);
        assert_eq!(setup(r).unwrap().missing, [TEXTCONV, RENAMES]);
        crate::git::tests::git(r, &["config", RENAMES, "false"]);
        assert_eq!(setup(r).unwrap().missing, [TEXTCONV]);
        // A hooks folder of the user's choosing is never written to.
        crate::git::tests::git(r, &["config", "core.hooksPath", "githooks"]);
        assert_eq!(first(r), Hook::HooksPath(r.join("githooks").join(HOOKS[0])));
    }

    #[test]
    fn install_keeps_someones_own_hook_that_runs_the_check() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        crate::git::tests::git(r, &["init", "-q"]);
        let hooks = r.join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        // The line `install` asks for, added to a hook of their own.
        let mine = format!("#!/bin/sh\necho mine\n{}\n", hook_line().unwrap());
        let path = hooks.join(HOOKS[0]);
        std::fs::write(&path, &mine).unwrap();
        let out = install(r, true).unwrap();
        assert_eq!(out["hooks"][HOOKS[0]]["status"], "installed");
        assert_eq!(out["config"][RENAMES], "false");
        assert!(setup(r).unwrap().missing.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
        // Ours is still brought up to date, and a missing one written.
        let theirs = hooks.join(HOOKS[1]);
        assert_eq!(
            std::fs::read_to_string(theirs).unwrap(),
            ryu_git::drivers::hook_script("ryucad").unwrap()
        );
    }

    #[test]
    fn saved_measurements_merge_and_diff_with_ryucad() {
        assert!(LINES.contains(&"measures/*.json merge=ryucad diff=ryucad text eol=lf"));
    }
}
