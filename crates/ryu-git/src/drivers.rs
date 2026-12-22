//! Registering a ryu product with Git: the project's `.gitattributes`
//! lines (each product's own), the driver entries in Git's config, which
//! say how Git reads and merges its files, `merge.renames=false` in each
//! clone (feature and design files are small and alike, so Git takes a
//! deleted file and an added one for a rename and merges past the driver;
//! never written globally, which every repository reads), and the shared
//! hook (see [`hook_script`]) that refuses a merge commit while any
//! product's merge is unresolved.

use ryu_doc::error::{Code, Error, Result};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What one product registers with Git.
#[derive(Clone, Copy, Debug)]
pub struct Drivers {
    /// `ryucad`, `ryueda`: in messages and as its line's mark in the hook.
    pub product: &'static str,
    /// The textconv entry, `diff.<product>.textconv`.
    pub textconv: &'static str,
    /// The merge driver's name and command entries
    /// (`merge.<product>.name`, `merge.<product>.driver`), once the
    /// product has a driver.
    pub merge: Option<(&'static str, &'static str)>,
    /// Whether the product's check runs from the shared hook.
    pub hook: bool,
}

/// A product's lines in a project's `.gitattributes`.
#[derive(Clone, Copy, Debug)]
pub struct Attributes {
    /// The comment above them.
    pub header: &'static str,
    pub lines: &'static [&'static str],
    /// Lines an earlier build wrote, which `lines` replace.
    pub old: &'static [&'static str],
}

impl Attributes {
    /// The lines, and `extra`, that `text` doesn't have (each compared
    /// trimmed, so CRLF and spaces don't hide one).
    pub fn missing(&self, text: &str, extra: Option<&'static str>) -> Vec<&'static str> {
        self.lines
            .iter()
            .copied()
            .chain(extra)
            .filter(|l| !text.lines().any(|t| t.trim() == *l))
            .collect()
    }

    /// `text` with every missing line added at its end under the header,
    /// and the old lines taken out; `text` itself when nothing is missing.
    pub fn with_lines(&self, text: &str, extra: Option<&'static str>) -> String {
        let lines = self.missing(text, extra);
        if lines.is_empty() {
            return text.to_owned();
        }
        let kept: Vec<&str> = text
            .lines()
            .filter(|l| !self.old.contains(&l.trim()))
            .collect();
        let mut out = kept.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        if !out.lines().any(|l| l == self.header) {
            out.push_str(self.header);
            out.push('\n');
        }
        for l in lines {
            out.push_str(l);
            out.push('\n');
        }
        out
    }
}

/// The config entry that stops Git's merge following renames, so every
/// file reaches the merge driver as itself.
pub const RENAMES: &str = "merge.renames";

/// The hooks that run the products' checks: before Git records a merge
/// commit itself, and before any commit (one that concludes a merge Git
/// stopped for conflicts runs only this one).
pub const HOOKS: [&str; 2] = ["pre-merge-commit", "pre-commit"];

/// What every hook line that runs a product's check runs.
pub const HOOK_CHECK: &str = "merge status --hook";

/// The repository holding `here`, if any; with `isolated`, reading only
/// its own config (tests: the user's global config, where installers put
/// the drivers, must not decide what they see).
pub fn discover(here: &Path, isolated: bool) -> Option<gix::Repository> {
    // Found from `here` made absolute: from a relative folder gix gives a
    // linked worktree the work tree `""`, which every path starts with
    // (#1447, #1676).
    let here = std::path::absolute(here).unwrap_or_else(|_| here.to_path_buf());
    crate::discover_upwards(&here, isolated)
}

/// How Git, as configured for the repository at `root`, is set up for a
/// product.
pub struct Setup {
    /// The driver entries Git doesn't have, and [`RENAMES`] where it isn't
    /// false.
    pub missing: Vec<&'static str>,
    /// Each of [`HOOKS`] as it stands; empty for a product with no hook
    /// line.
    pub hooks: Vec<(&'static str, Hook)>,
}

/// The repository's setup for `d`, or `None` outside one.
pub fn setup(root: &Path, d: &Drivers, isolated: bool) -> Option<Setup> {
    let repo = discover(root, isolated)?;
    let snapshot = repo.config_snapshot();
    let mut missing: Vec<&str> = std::iter::once(d.textconv)
        .chain(d.merge.map(|(_, driver)| driver))
        .filter(|k| snapshot.string(*k).is_none())
        .collect();
    if snapshot.boolean(RENAMES) != Some(false) {
        missing.push(RENAMES);
    }
    let hooks = if d.hook {
        HOOKS
            .into_iter()
            .map(|h| (h, hook(&repo, h, d.product)))
            .collect()
    } else {
        Vec::new()
    };
    Some(Setup { missing, hooks })
}

/// This binary's path, canonical where it can be.
fn exe_path(product: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe()
        .map_err(|e| Error::new(Code::Io, format!("finding the {product} binary: {e}")))?;
    Ok(canonical(&exe))
}

/// `p` canonical, without Windows' `\\?\` prefix: its nearest folder that
/// exists made canonical, and the rest joined on, so a path not made yet
/// compares with one that is (`/private/var` for macOS's `/var`, a
/// Windows long name for an 8.3 one).
fn canonical(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = p;
    loop {
        if let Ok(c) = at.canonicalize() {
            let mut out = ryu_doc::source::plain(c);
            out.extend(rest.iter().rev());
            return out;
        }
        match (at.parent(), at.file_name()) {
            (Some(up), Some(name)) => {
                rest.push(name.to_owned());
                at = up;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// `exe` quoted for the shell Git runs commands in, with forward slashes
/// even on Windows.
fn quoted(exe: &Path) -> String {
    let path = exe
        .to_string_lossy()
        .replace('\\', "/")
        .replace('\'', r"'\''");
    format!("'{path}'")
}

/// This binary, quoted for the shell Git runs commands in, with forward
/// slashes even on Windows.
pub fn exe(product: &str) -> Result<String> {
    Ok(quoted(&exe_path(product)?))
}

/// The command Git runs for the diff driver.
pub fn textconv_command(product: &str) -> Result<String> {
    Ok(textconv_with(&exe(product)?))
}

fn textconv_with(exe: &str) -> String {
    format!("{exe} git textconv")
}

/// The command Git runs for the merge driver: base, ours, theirs and the
/// path.
pub fn merge_command(product: &str) -> Result<String> {
    Ok(merge_with(&exe(product)?))
}

fn merge_with(exe: &str) -> String {
    format!("{exe} git merge-driver %O %A %B %P")
}

/// The line that runs this binary's check from someone's own hook.
pub fn hook_line(product: &str) -> Result<String> {
    Ok(hook_line_with(&exe(product)?))
}

fn hook_line_with(exe: &str) -> String {
    format!("{exe} {HOOK_CHECK} || exit 1")
}

/// The trees of `repo`'s clone: its own work tree, the main one and every
/// linked worktree's (#920).
fn trees(repo: &gix::Repository) -> Vec<PathBuf> {
    let mut trees: Vec<PathBuf> = repo.workdir().map(Path::to_path_buf).into_iter().collect();
    if let Ok(main) = repo.main_repo() {
        trees.extend(main.workdir().map(Path::to_path_buf));
    }
    if let Ok(linked) = repo.worktrees() {
        trees.extend(linked.iter().filter_map(|w| w.base().ok()));
    }
    trees
}

/// The first of `trees` holding `exe` (#920). A tree counts only when it
/// is absolute and is there, and holds `exe` by whole components, each
/// compared as given and canonical (macOS's `/private/var`). A relative
/// tree would hold every path: `Path::starts_with("")` is true (#1447,
/// #1676). The tree is answered canonical: a relative `gitdir`'s base
/// holds `..` until then.
fn holding(trees: &[PathBuf], exe: &Path) -> Option<PathBuf> {
    let exes = [exe.to_path_buf(), canonical(exe)];
    trees
        .iter()
        .filter(|t| t.is_absolute() && t.exists())
        .find(|t| {
            [(*t).clone(), canonical(t)]
                .iter()
                .any(|t| exes.iter().any(|e| e.starts_with(t)))
        })
        .map(|t| canonical(t))
}

/// Runs `git config` with `args` in `dir` (any folder for `--global`).
fn git_config(dir: Option<&Path>, args: &[&str]) -> Result<()> {
    // In a folder: that folder's repository, never one the environment
    // names (#721).
    let mut git = if dir.is_some() {
        crate::git_env::here()
    } else {
        std::process::Command::new("git")
    };
    if let Some(d) = dir {
        git.current_dir(d);
    }
    let out = git
        .arg("config")
        .args(args)
        .output()
        .map_err(|e| Error::new(Code::Io, format!("running git: {e}; is Git installed?")))?;
    if !out.status.success() {
        return Err(Error::new(
            Code::Io,
            format!(
                "git config failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ));
    }
    Ok(())
}

/// `git install` for `d`: the driver entries in the user's global config,
/// or with `local` in the config of the repository at `here`, with
/// [`RENAMES`] off and, for a product with a hook line, the clone's
/// hooks (someone else's is left alone and reported with the line to add).
pub fn install(here: &Path, local: bool, d: &Drivers, isolated: bool) -> Result<Value> {
    install_with(here, local, d, isolated, &exe_path(d.product)?)
}

/// [`install`] for the binary at `exe`. With `local`, a binary inside a
/// checkout of the repository writes nothing: its path would be in the
/// config and hooks every worktree of the clone shares, and goes when that
/// checkout's build does (#920). It says so as `skipped:
/// binary_in_checkout`, with `tree`, the checkout that holds it, and a
/// warning.
pub fn install_with(
    here: &Path,
    local: bool,
    d: &Drivers,
    isolated: bool,
    exe: &Path,
) -> Result<Value> {
    let q = quoted(&canonical(exe));
    let mut entries = vec![(d.textconv, textconv_with(&q))];
    if let Some((name, driver)) = d.merge {
        entries.push((name, d.product.to_owned()));
        entries.push((driver, merge_with(&q)));
    }
    let mut config = Map::new();
    if !local {
        for (k, v) in &entries {
            git_config(None, &["--global", k, v])?;
            config.insert((*k).to_owned(), json!(v));
        }
        return Ok(json!({"scope": "global", "config": config}));
    }
    let repo = discover(here, isolated).ok_or_else(|| {
        Error::new(
            Code::NotAGitRepo,
            format!("{} is not in a Git repository", here.display()),
        )
        .with("path", here)
    })?;
    if let Some(tree) = holding(&trees(&repo), exe) {
        return Ok(json!({
            "scope": "local",
            "skipped": "binary_in_checkout",
            "tree": tree,
            "warning": format!(
                "{} is inside {}, a checkout of this repository, so its drivers and hooks, which every worktree of the clone shares, would point at a build that goes away (#920); nothing was written. Run git install from an installed {}.",
                exe.display(),
                tree.display(),
                d.product
            ),
        }));
    }
    let dir = repo.workdir().unwrap_or(repo.git_dir()).to_path_buf();
    // Only what differs is written: a clone already set up takes no lock,
    // so projects made side by side in one repository don't collide.
    let snapshot = repo.config_snapshot();
    for (k, v) in &entries {
        if snapshot.string(*k).map(|s| s.to_string()) != Some(v.clone()) {
            git_config(Some(&dir), &["--local", k, v])?;
        }
        config.insert((*k).to_owned(), json!(v));
    }
    if snapshot.boolean(RENAMES) != Some(false) {
        git_config(Some(&dir), &["--local", RENAMES, "false"])?;
    }
    config.insert(RENAMES.to_owned(), json!("false"));
    let hooks = if d.hook {
        install_hooks(&repo, d.product, &q)?
    } else {
        Map::new()
    };
    Ok(json!({"scope": "local", "config": config, "hooks": hooks}))
}

/// Every ryu product that writes a line in the shared hook: a line of
/// someone's own hook whose program is one of them is that product's.
pub const PRODUCTS: [&str; 3] = ["ryucad", "ryueda", "ryuplm"];

/// The line that marks the shared hook.
const HEADER: &str = "# ryu: refuse a merge commit while a ryu project's merge is unresolved (`ryucad git install`, `ryueda git install`, `ryuplm git install`)";

/// The line that marked the shared hook before ryuplm joined it: a clone
/// installed then still has its hook read as the shared one.
const TWO_HEADER: &str = "# ryu: refuse a merge commit while a ryu project's merge is unresolved (`ryucad git install`, `ryueda git install`)";

/// The line that marked ryucad's own hook before the shared one.
const RYUCAD_HEADER: &str = "# ryucad: refuse a merge commit while a ryucad project's merge is unresolved (`ryucad git install`)";

/// A clone's hook as it stands for one product.
#[derive(Clone, Debug, PartialEq)]
pub enum Hook {
    /// The shared hook with the product's line, or one that runs its check.
    Installed(PathBuf),
    /// None at all, or the shared hook without the product's line.
    Missing(PathBuf),
    /// Someone else's, which doesn't run the product's check: left alone.
    Foreign(PathBuf),
    /// `core.hooksPath` points elsewhere and its hook doesn't run the
    /// check: no product writes into a folder others share or commit.
    HooksPath(PathBuf),
}

/// Where Git looks for the clone's hooks, and whether that is
/// `core.hooksPath` rather than the repository's own folder.
fn hooks_dir(repo: &gix::Repository) -> (PathBuf, bool) {
    let snapshot = repo.config_snapshot();
    match snapshot.string("core.hooksPath") {
        Some(p) => {
            let p = PathBuf::from(p.to_string());
            let base = repo.workdir().unwrap_or(repo.git_dir());
            (if p.is_absolute() { p } else { base.join(p) }, true)
        }
        None => (repo.common_dir().join("hooks"), false),
    }
}

/// The product lines of a shared hook (or of ryucad's own, before it),
/// product to the command naming its binary as the hook has it; `None`
/// for a hook that is neither.
fn managed(text: &str) -> Option<BTreeMap<String, String>> {
    let lines: Vec<&str> = text.lines().collect();
    let command = |l: &str| {
        let l = l.trim();
        let l = l.strip_prefix("exec ").unwrap_or(l);
        let l = l.strip_suffix(" || exit 1").unwrap_or(l);
        l.strip_suffix(&format!(" {HOOK_CHECK}")).map(str::to_owned)
    };
    if lines.contains(&HEADER) || lines.contains(&TWO_HEADER) {
        let mut out = BTreeMap::new();
        for w in lines.windows(2) {
            if let Some(p) = w[0].strip_prefix("# ")
                && PRODUCTS.contains(&p)
                && let Some(exe) = command(w[1])
            {
                out.insert(p.to_owned(), exe);
            }
        }
        return Some(out);
    }
    if lines.contains(&RYUCAD_HEADER) {
        let exe = lines.iter().find_map(|l| command(l));
        return Some(exe.map(|e| ("ryucad".to_owned(), e)).into_iter().collect());
    }
    None
}

/// The program a hook line runs: its first word, unquoted, as a file
/// name without `.exe`.
fn program(line: &str) -> String {
    let l = line.trim();
    let l = l.strip_prefix("exec ").unwrap_or(l);
    let word = match l.chars().next() {
        Some(q @ ('\'' | '"')) => l[1..].split(q).next().unwrap_or_default(),
        _ => l.split_whitespace().next().unwrap_or_default(),
    };
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
    name.strip_suffix(".exe").unwrap_or(name).to_owned()
}

/// Whether someone's own hook runs `product`'s check: a line running
/// [`HOOK_CHECK`] whose program isn't another ryu product.
fn runs_check(text: &str, product: &str) -> bool {
    text.lines().any(|l| {
        l.contains(HOOK_CHECK) && {
            let p = program(l);
            p == product || !PRODUCTS.contains(&p.as_str())
        }
    })
}

/// The hook `name` of `repo`, as it stands for `product`.
fn hook(repo: &gix::Repository, name: &str, product: &str) -> Hook {
    let (dir, shared) = hooks_dir(repo);
    let path = dir.join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => match managed(&text) {
            Some(lines) if lines.contains_key(product) => Hook::Installed(path),
            Some(_) if shared => Hook::HooksPath(path),
            Some(_) => Hook::Missing(path),
            None if runs_check(&text, product) => Hook::Installed(path),
            None if shared => Hook::HooksPath(path),
            None => Hook::Foreign(path),
        },
        Err(_) if shared => Hook::HooksPath(path),
        Err(_) => Hook::Missing(path),
    }
}

/// The shared hook holding `lines` (product to its command), in name
/// order: every line but the last stops the hook on failure, and the last
/// is `exec`'d.
fn script(lines: &BTreeMap<String, String>) -> String {
    let mut out = format!("#!/bin/sh\n{HEADER}\n");
    let n = lines.len();
    for (i, (product, exe)) in lines.iter().enumerate() {
        out.push_str(&format!("# {product}\n"));
        if i + 1 == n {
            out.push_str(&format!("exec {exe} {HOOK_CHECK}\n"));
        } else {
            out.push_str(&format!("{exe} {HOOK_CHECK} || exit 1\n"));
        }
    }
    out
}

/// The shared hook a clone with no hook gets from `product`'s install.
pub fn hook_script(product: &str) -> Result<String> {
    Ok(script(
        &[(product.to_owned(), exe(product)?)].into_iter().collect(),
    ))
}

/// Writes a hook at `path`, executable.
fn write_hook(path: &Path, text: &str) -> Result<()> {
    ryu_doc::source::write_atomic(path, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| Error::io(path, &e))?;
    }
    Ok(())
}

/// Puts `product`'s line in each of the clone's [`HOOKS`]: the shared hook
/// written or brought up to date (another product's lines kept, ryucad's
/// old hook taken in), someone else's left alone with the line to add.
fn install_hooks(repo: &gix::Repository, product: &str, exe: &str) -> Result<Map<String, Value>> {
    let mut hooks = Map::new();
    for name in HOOKS {
        let v = match hook(repo, name, product) {
            Hook::Installed(p) | Hook::Missing(p) => {
                let text = std::fs::read_to_string(&p).ok();
                // Only the shared hook (or none) is written: someone's own
                // that runs the check stays as it is.
                let ours = match text.as_deref() {
                    None => Some(BTreeMap::new()),
                    Some(t) => managed(t),
                };
                if let Some(mut lines) = ours {
                    lines.insert(product.to_owned(), exe.to_owned());
                    let new = script(&lines);
                    if text.as_deref() != Some(new.as_str()) {
                        write_hook(&p, &new)?;
                    }
                }
                json!({"path": p, "status": "installed"})
            }
            Hook::Foreign(p) => {
                json!({"path": p, "status": "foreign", "line": hook_line_with(exe)})
            }
            Hook::HooksPath(p) => {
                json!({"path": p, "status": "hooks_path", "line": hook_line_with(exe)})
            }
        };
        hooks.insert(name.to_owned(), v);
    }
    Ok(hooks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::git;

    const LINES: [&str; 2] = [
        "toy.json merge=toy diff=toy text eol=lf",
        ".gitattributes text eol=lf",
    ];
    const OLD: [&str; 1] = ["toy.json diff=toy"];
    const ATTRS: Attributes = Attributes {
        header: "# toy: Git reads these files through toy",
        lines: &LINES,
        old: &OLD,
    };
    const TEXT_ONLY: Drivers = Drivers {
        product: "toy",
        textconv: "diff.toy.textconv",
        merge: None,
        hook: false,
    };
    const FULL: Drivers = Drivers {
        product: "toy",
        textconv: "diff.toy.textconv",
        merge: Some(("merge.toy.name", "merge.toy.driver")),
        hook: true,
    };

    #[test]
    fn lines_are_added_once_others_kept_and_old_ones_replaced() {
        assert_eq!(ATTRS.missing("", None), LINES);
        let ours = ATTRS.with_lines("", None);
        assert_eq!(ours, format!("{}\n{}\n", ATTRS.header, LINES.join("\n")));
        assert_eq!(ATTRS.with_lines(&ours, None), ours);
        let old = format!("*.png binary\n{}\ntoy.json diff=toy\n", ATTRS.header);
        assert_eq!(
            ATTRS.with_lines(&old, None),
            format!("*.png binary\n{}\n{}\n", ATTRS.header, LINES.join("\n"))
        );
        assert_eq!(ATTRS.missing(&ours, Some("x/** binary")), ["x/** binary"]);
    }

    /// #920: `install` run by a binary inside a linked worktree (a
    /// `target/` under it) writes no driver entries into the shared config
    /// and no hook into the shared hooks, and says why; nor does one in the
    /// main checkout's own tree. A binary elsewhere installs as before.
    /// The answer names the tree that holds it (`tree`).
    #[test]
    fn a_binary_inside_a_checkout_installs_nothing_shared() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("main");
        std::fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "x"]);
        let wt = d.path().join("wt");
        git(&main, &["worktree", "add", "-q", wt.to_str().unwrap()]);
        for (at, exe, tree) in [
            (&wt, wt.join("target/debug/toy"), "wt"),
            (&wt, main.join("target/debug/toy"), "main"),
            (&main, wt.join("target/debug/toy"), "wt"),
        ] {
            let v = install_with(at, true, &FULL, true, &exe).unwrap();
            assert_eq!(v["skipped"], "binary_in_checkout", "{v}");
            assert!(v["warning"].as_str().unwrap().contains("#920"), "{v}");
            assert!(
                Path::new(v["tree"].as_str().unwrap()).ends_with(tree),
                "{v}"
            );
            let config = std::fs::read_to_string(main.join(".git/config")).unwrap();
            assert!(!config.contains("toy"), "{config}");
            assert!(!main.join(".git/hooks/pre-commit").exists());
        }
        let outside = d.path().join("bin/toy");
        let v = install_with(&wt, true, &FULL, true, &outside).unwrap();
        assert_eq!(v["scope"], "local", "{v}");
        let config = std::fs::read_to_string(main.join(".git/config")).unwrap();
        assert!(config.contains("bin/toy"), "{config}");
    }

    /// #1447, #1676: a relative tree holds nothing (`""` among them: gix's
    /// work tree for a linked worktree found from a relative folder, which
    /// every path starts with), nor does one that isn't there; an absolute
    /// one that is holds what is under it, by whole components.
    #[test]
    fn only_absolute_trees_that_are_there_hold_a_binary() {
        let d = tempfile::tempdir().unwrap();
        let top = canonical(d.path());
        let wt = top.join("wt");
        std::fs::create_dir(&wt).unwrap();
        let inside = wt.join("target/debug/toy");
        for relative in ["", ".", "wt"] {
            assert_eq!(
                holding(&[PathBuf::from(relative)], &inside),
                None,
                "{relative:?}"
            );
        }
        assert_eq!(holding(&[top.join("gone")], &top.join("gone/toy")), None);
        assert_eq!(
            holding(std::slice::from_ref(&wt), &top.join("wt2/toy")),
            None
        );
        assert_eq!(holding(&[PathBuf::new(), wt.clone()], &inside), Some(wt));
    }

    /// #1447: the design's other suspects hold nothing they shouldn't. A
    /// linked worktree that is gone (prunable) holds no binary, and one
    /// registered with relative paths (Git 2.48's
    /// `worktree.useRelativePaths`, written here by hand so every Git
    /// reads it) is found where it is: a binary inside it is skipped, one
    /// outside installs.
    #[test]
    fn gone_and_relative_worktrees_are_where_they_are() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("main");
        std::fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "x"]);
        let (wt, gone) = (d.path().join("wt"), d.path().join("gone"));
        git(&main, &["worktree", "add", "-q", wt.to_str().unwrap()]);
        git(&main, &["worktree", "add", "-q", gone.to_str().unwrap()]);
        std::fs::remove_dir_all(&gone).unwrap();
        std::fs::write(
            main.join(".git/worktrees/wt/gitdir"),
            "../../../../wt/.git\n",
        )
        .unwrap();
        std::fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt\n").unwrap();
        let v = install_with(&wt, true, &FULL, true, &gone.join("toy")).unwrap();
        assert_eq!(v["scope"], "local", "{v}");
        assert!(v.get("skipped").is_none(), "{v}");
        let v = install_with(&main, true, &FULL, true, &wt.join("target/toy")).unwrap();
        assert_eq!(v["skipped"], "binary_in_checkout", "{v}");
        assert!(
            Path::new(v["tree"].as_str().unwrap()).ends_with("wt"),
            "{v}"
        );
    }

    #[test]
    fn setup_and_install_with_and_without_a_merge_driver() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        git(r, &["init", "-q"]);
        assert_eq!(
            setup(r, &TEXT_ONLY, true).unwrap().missing,
            ["diff.toy.textconv", RENAMES]
        );
        assert!(setup(r, &TEXT_ONLY, true).unwrap().hooks.is_empty());
        let out = install(r, true, &TEXT_ONLY, true).unwrap();
        assert_eq!(out["scope"], "local");
        assert_eq!(out["hooks"], serde_json::json!({}));
        assert!(
            out["config"]["diff.toy.textconv"]
                .as_str()
                .unwrap()
                .ends_with("' git textconv")
        );
        assert!(setup(r, &TEXT_ONLY, true).unwrap().missing.is_empty());
        assert_eq!(setup(r, &FULL, true).unwrap().missing, ["merge.toy.driver"]);
        assert!(
            std::fs::read_to_string(r.join(".git/config"))
                .unwrap()
                .contains("renames = false")
        );
    }

    fn hook_at(r: &Path) -> PathBuf {
        r.join(".git/hooks/pre-merge-commit")
    }

    fn cad() -> Drivers {
        Drivers {
            product: "ryucad",
            textconv: "diff.ryucad.textconv",
            merge: None,
            hook: true,
        }
    }

    fn eda() -> Drivers {
        Drivers {
            product: "ryueda",
            textconv: "diff.ryueda.textconv",
            merge: None,
            hook: true,
        }
    }

    #[test]
    fn one_hook_holds_every_products_line() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        git(r, &["init", "-q"]);
        let (cad, eda) = (cad(), eda());
        install(r, true, &cad, true).unwrap();
        let one = std::fs::read_to_string(hook_at(r)).unwrap();
        assert_eq!(one, hook_script("ryucad").unwrap());
        assert!(
            one.starts_with(&format!("#!/bin/sh\n{HEADER}\n# ryucad\nexec '")),
            "{one}"
        );
        assert!(one.ends_with("' merge status --hook\n"), "{one}");
        assert!(matches!(
            setup(r, &eda, true).unwrap().hooks[0].1,
            Hook::Missing(_)
        ));
        install(r, true, &eda, true).unwrap();
        let both = std::fs::read_to_string(hook_at(r)).unwrap();
        let lines: Vec<&str> = both.lines().collect();
        assert_eq!(lines[2], "# ryucad");
        assert!(
            lines[3].ends_with("' merge status --hook || exit 1"),
            "{both}"
        );
        assert_eq!(lines[4], "# ryueda");
        assert!(
            lines[5].starts_with("exec '") && lines[5].ends_with("' merge status --hook"),
            "{both}"
        );
        for d in [&cad, &eda] {
            assert!(matches!(
                setup(r, d, true).unwrap().hooks[0].1,
                Hook::Installed(_)
            ));
        }
        // Installing again changes nothing.
        install(r, true, &cad, true).unwrap();
        assert_eq!(std::fs::read_to_string(hook_at(r)).unwrap(), both);
    }

    #[test]
    fn a_hook_from_before_ryuplm_is_still_the_shared_one() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        git(r, &["init", "-q"]);
        std::fs::create_dir_all(r.join(".git/hooks")).unwrap();
        let old = format!(
            "#!/bin/sh\n{TWO_HEADER}\n# ryucad\n'/opt/ryucad' merge status --hook || exit 1\n# ryueda\nexec '/opt/ryueda' merge status --hook\n"
        );
        std::fs::write(hook_at(r), &old).unwrap();
        let (cad, eda) = (cad(), eda());
        for d in [&cad, &eda] {
            assert!(matches!(
                setup(r, d, true).unwrap().hooks[0].1,
                Hook::Installed(_)
            ));
        }
        let lines = managed(&old).unwrap();
        assert_eq!(lines["ryueda"], "'/opt/ryueda'");
        assert!(PRODUCTS.contains(&"ryuplm"));
    }

    #[test]
    fn ryucads_own_hook_is_rewritten_into_the_block() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        git(r, &["init", "-q"]);
        std::fs::create_dir_all(r.join(".git/hooks")).unwrap();
        let old = format!("#!/bin/sh\n{RYUCAD_HEADER}\nexec '/opt/ryucad' merge status --hook\n");
        std::fs::write(hook_at(r), &old).unwrap();
        let (cad, eda) = (cad(), eda());
        assert!(matches!(
            setup(r, &cad, true).unwrap().hooks[0].1,
            Hook::Installed(_)
        ));
        assert!(matches!(
            setup(r, &eda, true).unwrap().hooks[0].1,
            Hook::Missing(_)
        ));
        install(r, true, &eda, true).unwrap();
        let text = std::fs::read_to_string(hook_at(r)).unwrap();
        assert!(
            text.contains(
                "# ryucad\n'/opt/ryucad' merge status --hook || exit 1\n# ryueda\nexec '"
            ),
            "{text}"
        );
    }

    #[test]
    fn someone_elses_hook_and_hooks_path_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        git(r, &["init", "-q"]);
        std::fs::create_dir_all(r.join(".git/hooks")).unwrap();
        let (cad, eda) = (cad(), eda());
        std::fs::write(hook_at(r), "#!/bin/sh\necho mine\n").unwrap();
        let out = install(r, true, &cad, true).unwrap();
        assert_eq!(out["hooks"]["pre-merge-commit"]["status"], "foreign");
        assert_eq!(
            std::fs::read_to_string(hook_at(r)).unwrap(),
            "#!/bin/sh\necho mine\n"
        );
        // A line of someone's own that runs a check counts for that product
        // only: a bare check counts as ryucad's, as it always did.
        std::fs::write(
            hook_at(r),
            "#!/bin/sh\n\"$HOME/.ryueda/bin/ryueda\" merge status --hook || exit 1\n",
        )
        .unwrap();
        assert!(matches!(
            setup(r, &eda, true).unwrap().hooks[0].1,
            Hook::Installed(_)
        ));
        assert!(matches!(
            setup(r, &cad, true).unwrap().hooks[0].1,
            Hook::Foreign(_)
        ));
        std::fs::write(hook_at(r), "#!/bin/sh\nmytool merge status --hook\n").unwrap();
        assert!(matches!(
            setup(r, &cad, true).unwrap().hooks[0].1,
            Hook::Installed(_)
        ));
        git(r, &["config", "core.hooksPath", "githooks"]);
        assert_eq!(
            setup(r, &cad, true).unwrap().hooks[0].1,
            Hook::HooksPath(r.join("githooks/pre-merge-commit"))
        );
    }

    #[test]
    fn a_hook_lines_program() {
        assert_eq!(program("exec '/a b/ryucad' merge status --hook"), "ryucad");
        assert_eq!(
            program("\"C:\\x\\ryueda.exe\" merge status --hook"),
            "ryueda"
        );
        assert_eq!(program("  mytool merge status --hook"), "mytool");
    }
}
