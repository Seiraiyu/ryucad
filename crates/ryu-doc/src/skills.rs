//! Agent skills a product's binary ships (ryueda 15.F, ryucad 49): the
//! Agent Skills format (`<name>/SKILL.md` with `name` and `description`
//! frontmatter, and `<name>/references/*.md`), embedded by the product's
//! build script as `FILES` and `HASH`, printed by `<product> docs` and
//! installed by `<product> skills install`. Product neutral and std only:
//! the hash is the build script's, so this crate gains no dependency.

use crate::error::{Code, Error, Result};
use serde::Serialize;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What a binary ships.
#[derive(Clone, Copy, Debug)]
pub struct Shipped {
    /// `ryueda`, `ryucad`: the skills' prefix and the marker's name.
    pub product: &'static str,
    pub version: &'static str,
    pub commit: &'static str,
    /// Paths relative to the skills folder, always with `/`, sorted, and
    /// each file's text: `ryueda-start/SKILL.md`,
    /// `ryueda-start/references/loop.md`. A top-level file starting with
    /// `_` (`_agents.md`) is a template, not a skill.
    pub files: &'static [(&'static str, &'static str)],
    /// The first 12 hex digits of SHA-256 over the sorted paths and bytes,
    /// a 0 byte between path and contents and between entries (build.rs).
    pub hash: &'static str,
}

impl Shipped {
    /// The skills' names: top-level folders holding a SKILL.md, sorted.
    pub fn skills(&self) -> Vec<String> {
        names(self.files)
    }
}

/// The template variables [`render`] substitutes; any other `{{…}}` is a
/// fault [`check`] reports.
pub const VARIABLES: [&str; 3] = ["version", "commit", "pip_version"];

/// `version` in PEP 440's form, as `scripts/stamp-version.sh` writes it:
/// `X.Y.Z-pre.N` is `X.Y.ZrcN`, `X.Y.Z` itself; a build from a checkout
/// (`0.0.0`, `0.0.0-dev`) has none.
pub fn pip_version(version: &str) -> Option<String> {
    if version == "0.0.0" || version.starts_with("0.0.0-") {
        return None;
    }
    match version.split_once("-pre.") {
        Some((v, n)) => Some(format!("{v}rc{n}")),
        None if !version.contains('-') => Some(version.to_owned()),
        None => None,
    }
}

/// `text` with `{{version}}`, `{{commit}}` and `{{pip_version}}` filled in.
/// A build with no PEP 440 version drops `=={{pip_version}}` whole, so a
/// checkout's skill says `pip install ryucad`, unpinned.
pub fn render(text: &str, s: &Shipped) -> String {
    let text = text
        .replace("{{version}}", s.version)
        .replace("{{commit}}", s.commit);
    match pip_version(s.version) {
        Some(v) => text.replace("{{pip_version}}", &v),
        None => text
            .replace("=={{pip_version}}", "")
            .replace("{{pip_version}}", ""),
    }
}

/// Every `{{name}}` in `text` that isn't one of [`VARIABLES`].
pub fn unknown_variables(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        let after = &rest[i + 2..];
        let Some(j) = after.find("}}") else { break };
        let name = &after[..j];
        if !VARIABLES.contains(&name) {
            out.push(name.to_owned());
        }
        rest = &after[j + 2..];
    }
    out
}

/// A skill, or one of its references, as `docs` lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Topic {
    /// `ryueda-board`, or `ryueda-board/routing` for a reference.
    pub name: String,
    /// The skill's frontmatter description; a reference's first heading.
    pub description: String,
    /// Its path in [`Shipped::files`].
    pub path: String,
}

/// The top-level `key: value` lines of a SKILL.md's frontmatter (quotes
/// dropped), and the body after it.
pub fn frontmatter(text: &str) -> (Vec<(String, String)>, &str) {
    let Some(rest) = text.strip_prefix("---\n") else {
        return (Vec::new(), text);
    };
    let Some(end) = rest.find("\n---\n") else {
        return (Vec::new(), text);
    };
    let fields = rest[..end]
        .lines()
        .filter(|l| !l.starts_with(' '))
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().trim_matches('"').to_owned()))
        .collect();
    (fields, &rest[end + 5..])
}

fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// Skills, then each one's references, sorted by name.
pub fn topics(files: &[(&str, &str)]) -> Vec<Topic> {
    let mut out = Vec::new();
    for (path, text) in files {
        let mut parts = path.split('/');
        let (Some(skill), Some(second)) = (parts.next(), parts.next()) else {
            continue;
        };
        if second == "SKILL.md" && parts.next().is_none() {
            let (f, _) = frontmatter(text);
            out.push(Topic {
                name: skill.to_owned(),
                description: field(&f, "description").unwrap_or_default().to_owned(),
                path: (*path).to_owned(),
            });
        } else if second == "references"
            && let Some(file) = parts.next()
            && parts.next().is_none()
        {
            let heading = text
                .lines()
                .find_map(|l| l.strip_prefix("# "))
                .unwrap_or_default();
            out.push(Topic {
                name: format!("{skill}/{}", file.trim_end_matches(".md")),
                description: heading.to_owned(),
                path: (*path).to_owned(),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// A template's text: `_<words>.md`, named by its words with `-`
/// (`_agents.md` is `agents-md`, or `agents`).
fn template<'a>(files: &'a [(&str, &str)], name: &str) -> Option<&'a str> {
    let stem = name.trim_end_matches("-md").replace('-', "_");
    files
        .iter()
        .find(|(p, _)| *p == format!("_{stem}.md"))
        .map(|(_, t)| *t)
}

/// One topic's text, rendered: a skill by name (`ryueda-board`, or `board`
/// without the product's prefix), a reference as `skill/reference`
/// (`board/routing` too) or by its bare name when only one skill has it,
/// or a template by its name (`_agents.md` as `agents-md`). `Ok(None)`
/// when nothing matches; `not_found` with `candidates` when several do.
pub fn topic(s: &Shipped, name: &str) -> Result<Option<String>> {
    let prefix = format!("{}-", s.product);
    let wanted = if name.starts_with(&prefix) {
        name.to_owned()
    } else {
        format!("{prefix}{name}")
    };
    let all = topics(s.files);
    if let Some(t) = all.iter().find(|t| t.name == wanted || t.name == name) {
        return Ok(Some(text_of(s, &t.path)));
    }
    if let Some(text) = template(s.files, name) {
        return Ok(Some(render(text, s)));
    }
    let bare: Vec<&Topic> = all
        .iter()
        .filter(|t| t.name.rsplit_once('/').is_some_and(|(_, r)| r == name))
        .collect();
    match bare.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(text_of(s, &one.path))),
        many => Err(Error::new(
            Code::NotFound,
            format!("{name:?} names several guides: give one in full"),
        )
        .with(
            "candidates",
            many.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
        )),
    }
}

fn text_of(s: &Shipped, path: &str) -> String {
    let text = s
        .files
        .iter()
        .find(|(p, _)| *p == path)
        .map_or("", |(_, t)| t);
    render(text, s)
}

/// A SKILL.md with `metadata` (the product's version, commit and skills
/// hash) added to its frontmatter, as installed copies carry it. Agent
/// Skills allows a `metadata` map, so `name` and `description` stay as
/// written.
pub fn stamp(skill_md: &str, s: &Shipped) -> String {
    let Some(rest) = skill_md.strip_prefix("---\n") else {
        return skill_md.to_owned();
    };
    let Some(end) = rest.find("\n---\n") else {
        return skill_md.to_owned();
    };
    let p = s.product;
    format!(
        "---\n{}\nmetadata:\n  {p}-version: \"{}\"\n  {p}-commit: \"{}\"\n  {p}-skills: \"{}\"\n---\n{}",
        &rest[..end],
        s.version,
        s.commit,
        s.hash,
        &rest[end + 5..]
    )
}

/// The most lines a SKILL.md may have; detail goes to references.
pub const MAX_SKILL_LINES: usize = 150;

/// What the Agent Skills format and these rules refuse in `product`'s
/// skills tree, one `path: fault` line each (empty when the tree is good):
///
/// - a SKILL.md whose `name` isn't its folder's, isn't `[a-z0-9-]{1,64}`
///   or lacks the `<product>-` prefix; with no `description` or one over
///   1024 characters; or over [`MAX_SKILL_LINES`] lines;
/// - a link to a reference that isn't shipped;
/// - a reference no SKILL.md links, or that doesn't start with `# `;
/// - an unknown `{{variable}}`.
pub fn check(files: &[(&str, &str)], product: &str) -> Vec<String> {
    let mut out = Vec::new();
    let paths: Vec<&str> = files.iter().map(|(p, _)| *p).collect();
    for (path, text) in files {
        for v in unknown_variables(text) {
            out.push(format!("{path}: unknown template variable {{{{{v}}}}}"));
        }
        let Some((skill, "SKILL.md")) = path.split_once('/') else {
            continue;
        };
        let (f, body) = frontmatter(text);
        if field(&f, "name") != Some(skill) {
            out.push(format!(
                "{path}: name {} is not its folder's",
                field(&f, "name").unwrap_or("(none)")
            ));
        }
        let good = !skill.is_empty()
            && skill.len() <= 64
            && skill
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !good || !skill.starts_with(&format!("{product}-")) {
            out.push(format!(
                "{path}: a skill's name is {product}-… in [a-z0-9-], 64 characters at most"
            ));
        }
        match field(&f, "description") {
            None | Some("") => out.push(format!("{path}: no description")),
            Some(d) if d.chars().count() > 1024 => {
                out.push(format!("{path}: description over 1024 characters"));
            }
            Some(_) => {}
        }
        let lines = text.lines().count();
        if lines > MAX_SKILL_LINES {
            out.push(format!(
                "{path}: {lines} lines; keep SKILL.md under {MAX_SKILL_LINES} and move detail to references"
            ));
        }
        let mut rest = body;
        while let Some(i) = rest.find("references/") {
            let link: String = rest[i..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || "/._-".contains(*c))
                .collect();
            let link = link.trim_end_matches('.');
            if !paths.contains(&format!("{skill}/{link}").as_str()) {
                out.push(format!("{path}: links {link}, which isn't shipped"));
            }
            rest = &rest[i + link.len()..];
        }
    }
    for (path, text) in files {
        if let Some((skill, r)) = path.split_once("/references/") {
            if !text.starts_with("# ") {
                out.push(format!("{path}: a reference starts with its `# ` title"));
            }
            let linked = files.iter().any(|(p, t)| {
                *p == format!("{skill}/SKILL.md") && t.contains(&format!("references/{r}"))
            });
            if !linked {
                out.push(format!("{path}: {r} is linked from no SKILL.md"));
            }
        }
    }
    out
}

/// What [`install`] did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub dir: PathBuf,
    /// Skills written, new or replaced.
    pub installed: Vec<String>,
    /// Folders of ours whose skill is no longer shipped, removed.
    pub removed: Vec<String>,
    /// Skills not written, and why: a folder of that name we didn't write.
    pub skipped: Vec<(String, String)>,
}

/// A skill of ours found installed: its marker's version and commit.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Installed {
    pub name: String,
    pub version: String,
    pub commit: String,
}

/// The marker file in each skill folder a product installs; it holds
/// `<product> <version> <commit>`.
pub fn marker(product: &str) -> String {
    format!(".{product}-skill")
}

/// Where skills go by default: `$CLAUDE_CONFIG_DIR/skills` when that is
/// set, else `~/.claude/skills` (`$HOME`, or `%USERPROFILE%`). `None` with
/// no home folder: the caller asks for `--dir`.
pub fn default_dir() -> Option<PathBuf> {
    default_dir_from(
        std::env::var_os("CLAUDE_CONFIG_DIR"),
        std::env::var_os("HOME"),
        std::env::var_os("USERPROFILE"),
    )
}

fn default_dir_from(
    config: Option<OsString>,
    home: Option<OsString>,
    profile: Option<OsString>,
) -> Option<PathBuf> {
    if let Some(c) = config.filter(|c| !c.is_empty()) {
        return Some(PathBuf::from(c).join("skills"));
    }
    home.filter(|h| !h.is_empty())
        .or(profile.filter(|p| !p.is_empty()))
        .map(|h| PathBuf::from(h).join(".claude").join("skills"))
}

/// The skills' names in `files`: top-level folders holding a SKILL.md.
fn names(files: &[(&str, &str)]) -> Vec<String> {
    let mut v: Vec<String> = files
        .iter()
        .filter_map(|(p, _)| p.strip_suffix("/SKILL.md"))
        .filter(|n| !n.contains('/'))
        .map(str::to_owned)
        .collect();
    v.sort();
    v
}

/// Writes every shipped skill into `dir`, rendered, its SKILL.md stamped,
/// each with its marker. A folder of a skill's name without our marker is
/// skipped, never touched; a marked folder whose skill isn't shipped any
/// more is removed. Each skill is written beside its folder as
/// `.<name>.new` and swapped in by rename, so a failure leaves the old one
/// whole.
pub fn install(dir: &Path, s: &Shipped) -> Result<Report> {
    let io = |p: &Path, e: std::io::Error| Error::io(p, &e);
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let mark = marker(s.product);
    let mut report = Report {
        dir: dir.to_owned(),
        ..Report::default()
    };
    let shipped = names(s.files);
    for name in &shipped {
        let target = dir.join(name);
        if target.exists() && !target.join(&mark).is_file() {
            report.skipped.push((
                name.clone(),
                format!(
                    "{} holds a skill {} didn't install; remove it, or install with --dir",
                    target.display(),
                    s.product
                ),
            ));
            continue;
        }
        let new = dir.join(format!(".{name}.new"));
        if new.exists() {
            std::fs::remove_dir_all(&new).map_err(|e| io(&new, e))?;
        }
        let own = format!("{name}/");
        for (path, text) in s.files.iter().filter(|(p, _)| p.starts_with(&own)) {
            let rel = &path[own.len()..];
            let to = new.join(rel);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
            }
            let body = if rel == "SKILL.md" {
                stamp(&render(text, s), s)
            } else {
                render(text, s)
            };
            std::fs::write(&to, body).map_err(|e| io(&to, e))?;
        }
        let m = new.join(&mark);
        std::fs::write(&m, format!("{} {} {}\n", s.product, s.version, s.commit))
            .map_err(|e| io(&m, e))?;
        // Windows can't rename onto a folder: the old one steps aside first.
        let old = dir.join(format!(".{name}.old"));
        if old.exists() {
            std::fs::remove_dir_all(&old).map_err(|e| io(&old, e))?;
        }
        if target.exists() {
            std::fs::rename(&target, &old).map_err(|e| io(&target, e))?;
        }
        std::fs::rename(&new, &target).map_err(|e| io(&new, e))?;
        if old.exists() {
            std::fs::remove_dir_all(&old).map_err(|e| io(&old, e))?;
        }
        report.installed.push(name.clone());
    }
    for found in installed(dir, s.product) {
        if !shipped.contains(&found.name) {
            let p = dir.join(&found.name);
            std::fs::remove_dir_all(&p).map_err(|e| io(&p, e))?;
            report.removed.push(found.name);
        }
    }
    Ok(report)
}

/// `product`'s skills in `dir`, by their markers, sorted by name.
pub fn installed(dir: &Path, product: &str) -> Vec<Installed> {
    let mark = marker(product);
    let mut out: Vec<Installed> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            let text = std::fs::read_to_string(e.path().join(&mark)).ok()?;
            let mut w = text.split_whitespace();
            if w.next()? != product {
                return None;
            }
            Some(Installed {
                name,
                version: w.next()?.to_owned(),
                commit: w.next().unwrap_or_default().to_owned(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// What the products' drift tests read from skills: fenced blocks with
/// their attributes, the command lines in them, and the codes in errors
/// tables. Shared, so ryucad's and ryueda's tests read skills alike.
pub mod testing {
    use std::collections::BTreeMap;

    /// A fenced block: ```` ```sh run=divider ```` is `lang` `sh` with
    /// `attrs` `{run: divider}`; `line` is the opening fence's, from 1.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Block {
        pub lang: String,
        pub attrs: BTreeMap<String, String>,
        pub body: String,
        pub line: usize,
    }

    /// Every fenced block in `md`, in order.
    pub fn blocks(md: &str) -> Vec<Block> {
        let mut out = Vec::new();
        let mut open: Option<Block> = None;
        for (i, line) in md.lines().enumerate() {
            match (&mut open, line.trim_start().strip_prefix("```")) {
                (None, Some(info)) => {
                    let mut words = info.split_whitespace();
                    let lang = words.next().unwrap_or_default().to_owned();
                    let attrs = words
                        .map(|w| match w.split_once('=') {
                            Some((k, v)) => (k.to_owned(), v.to_owned()),
                            None => (w.to_owned(), String::new()),
                        })
                        .collect();
                    open = Some(Block {
                        lang,
                        attrs,
                        body: String::new(),
                        line: i + 1,
                    });
                }
                (Some(_), Some(_)) => out.extend(open.take()),
                (Some(b), None) => {
                    b.body.push_str(line);
                    b.body.push('\n');
                }
                (None, None) => {}
            }
        }
        out
    }

    /// The command lines of a `sh` block, each split into words as a POSIX
    /// shell would: `\` continuations joined, blank lines and `#` comments
    /// dropped. Refused, so every line can be pasted and run as it is: a
    /// line that isn't `program …`, a `<placeholder>`, `$` expansion,
    /// backticks, and pipes, redirections, `;` and `&` outside quotes.
    pub fn commands(body: &str, program: &str) -> Result<Vec<Vec<String>>, String> {
        let mut out = Vec::new();
        let mut joined = String::new();
        for line in body.lines() {
            if let Some(head) = line.strip_suffix('\\') {
                joined.push_str(head);
                continue;
            }
            joined.push_str(line);
            let whole = std::mem::take(&mut joined);
            let l = whole.trim();
            let l = l.strip_prefix("$ ").unwrap_or(l);
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let w = words(l)?;
            if w.first().map(String::as_str) != Some(program) {
                return Err(format!("not a {program} command: {l}"));
            }
            out.push(w);
        }
        Ok(out)
    }

    /// `line` split into words: '…' literal, "…" with \" \\ \$ \`, and a
    /// backslash outside quotes escaping the next character.
    pub fn words(line: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        let mut word: Option<String> = None;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                ' ' | '\t' => out.extend(word.take()),
                '\'' => {
                    let w = word.get_or_insert_with(String::new);
                    loop {
                        match chars.next() {
                            Some('\'') => break,
                            Some(c) => w.push(c),
                            None => return Err(format!("unclosed ' in: {line}")),
                        }
                    }
                }
                '"' => {
                    let w = word.get_or_insert_with(String::new);
                    loop {
                        match chars.next() {
                            Some('"') => break,
                            Some('\\') if matches!(chars.peek(), Some('"' | '\\' | '$' | '`')) => {
                                w.extend(chars.next());
                            }
                            Some('$' | '`') => return Err(format!("expansion in \"…\": {line}")),
                            Some(c) => w.push(c),
                            None => return Err(format!("unclosed \" in: {line}")),
                        }
                    }
                }
                '\\' => word.get_or_insert_with(String::new).extend(chars.next()),
                '$' | '`' => return Err(format!("expansion: {line}")),
                '|' | '>' | ';' | '&' => return Err(format!("{c} outside quotes: {line}")),
                '<' => return Err(format!("a <placeholder> or redirection: {line}")),
                c => word.get_or_insert_with(String::new).push(c),
            }
        }
        out.extend(word);
        Ok(out)
    }

    /// The issue numbers `(#NNNN)` in `md`, in order: a pitfall line's.
    pub fn issues(md: &str) -> Vec<u32> {
        md.split("(#")
            .skip(1)
            .filter_map(|rest| rest.split_once(')'))
            .filter_map(|(n, _)| n.parse().ok())
            .collect()
    }

    /// The codes in Markdown tables: every backticked snake_case word in a
    /// row's first cell, when that cell starts with one (`| \`a\`, \`b\` |`).
    pub fn codes(md: &str) -> Vec<String> {
        let code = |c: &str| {
            !c.is_empty()
                && c.contains('_')
                && c.chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
        };
        let mut out = Vec::new();
        for l in md.lines() {
            let Some(rest) = l.trim().strip_prefix("| `") else {
                continue;
            };
            let cell = rest.split('|').next().unwrap_or_default();
            out.extend(
                format!("`{cell}")
                    .split('`')
                    .skip(1)
                    .step_by(2)
                    .filter(|c| code(c))
                    .map(str::to_owned),
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) static FILES: &[(&str, &str)] = &[
        (
            "_agents.md",
            "# AGENTS\n\nThis is a demo {{version}} project.\n",
        ),
        (
            "demo-board/SKILL.md",
            "---\nname: demo-board\ndescription: Use when laying out a demo board.\n---\n\n# Board\n\nSee [routing](references/routing.md).\n",
        ),
        (
            "demo-board/references/routing.md",
            "# Routing by intent\n\nBody.\n",
        ),
        (
            "demo-start/SKILL.md",
            "---\nname: demo-start\ndescription: Use when starting demo work.\n---\n\n# Demo\n\nRun `demo {{version}}` ({{commit}}); pip {{pip_version}}.\nSee [the loop](references/loop.md).\n",
        ),
        (
            "demo-start/references/loop.md",
            "# The loop: write, check, look\n\nBody.\n",
        ),
    ];

    pub(super) fn shipped(version: &'static str) -> Shipped {
        Shipped {
            product: "demo",
            version,
            commit: "0123456789ab",
            files: FILES,
            hash: "abcdefabcdef",
        }
    }

    #[test]
    fn templates_take_the_version_commit_and_pip_version() {
        let s = shipped("1.2.0-pre.3");
        assert_eq!(
            render("v{{version}} c{{commit}} p{{pip_version}}", &s),
            "v1.2.0-pre.3 c0123456789ab p1.2.0rc3"
        );
        assert_eq!(render("{{pip_version}}", &shipped("1.2.0")), "1.2.0");
        assert_eq!(render("[{{pip_version}}]", &shipped("0.0.0")), "[]");
        assert_eq!(render("[{{pip_version}}]", &shipped("0.0.0-dev")), "[]");
        assert_eq!(
            render("pip install demo=={{pip_version}}", &shipped("0.0.0")),
            "pip install demo"
        );
        assert_eq!(
            render("pip install demo=={{pip_version}}", &shipped("2.0.0")),
            "pip install demo==2.0.0"
        );
    }

    #[test]
    fn unknown_template_variables_are_found() {
        assert_eq!(
            unknown_variables("a {{version}} b {{nope}} {{ x }}"),
            vec!["nope".to_owned(), " x ".to_owned()]
        );
        assert!(unknown_variables("{{version}}{{commit}}{{pip_version}}").is_empty());
    }

    #[test]
    fn topics_list_skills_then_their_references() {
        let t = topics(FILES);
        let names: Vec<&str> = t.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "demo-board",
                "demo-board/routing",
                "demo-start",
                "demo-start/loop"
            ]
        );
        assert_eq!(t[0].description, "Use when laying out a demo board.");
        assert_eq!(t[1].description, "Routing by intent");
        assert_eq!(t[1].path, "demo-board/references/routing.md");
    }

    #[test]
    fn a_topic_is_found_by_name_short_name_or_reference() {
        let s = shipped("1.0.0");
        for name in ["demo-start", "start"] {
            let t = topic(&s, name).unwrap().unwrap();
            assert!(t.contains("Run `demo 1.0.0`"), "{name}: {t}");
        }
        for name in ["demo-board/routing", "board/routing", "routing"] {
            let t = topic(&s, name).unwrap().unwrap();
            assert!(t.starts_with("# Routing"), "{name}: {t}");
        }
        for name in ["agents-md", "agents"] {
            assert_eq!(
                topic(&s, name).unwrap().unwrap(),
                "# AGENTS\n\nThis is a demo 1.0.0 project.\n"
            );
        }
        assert!(topic(&s, "nope").unwrap().is_none());
    }

    #[test]
    fn a_bare_reference_two_skills_have_is_ambiguous() {
        static TWO: &[(&str, &str)] = &[
            (
                "demo-a/SKILL.md",
                "---\nname: demo-a\ndescription: a\n---\nreferences/x.md\n",
            ),
            ("demo-a/references/x.md", "# X\n"),
            (
                "demo-b/SKILL.md",
                "---\nname: demo-b\ndescription: b\n---\nreferences/x.md\n",
            ),
            ("demo-b/references/x.md", "# X\n"),
        ];
        let s = Shipped {
            files: TWO,
            ..shipped("1.0.0")
        };
        let e = topic(&s, "x").unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        assert_eq!(
            e.details["candidates"],
            serde_json::json!(["demo-a/x", "demo-b/x"])
        );
    }

    #[test]
    fn stamping_adds_metadata_and_keeps_name_and_description() {
        let s = shipped("1.0.0");
        let out = stamp(FILES[3].1, &s);
        assert!(
            out.starts_with(
                "---\nname: demo-start\ndescription: Use when starting demo work.\nmetadata:\n  demo-version: \"1.0.0\"\n  demo-commit: \"0123456789ab\"\n  demo-skills: \"abcdefabcdef\"\n---\n"
            ),
            "{out}"
        );
        assert!(
            out.ends_with("See [the loop](references/loop.md).\n"),
            "{out}"
        );
    }

    #[test]
    fn check_finds_what_agent_skills_refuse() {
        assert!(
            check(FILES, "demo").is_empty(),
            "{:?}",
            check(FILES, "demo")
        );
        static BAD: &[(&str, &str)] = &[
            (
                "demo-x/SKILL.md",
                "---\nname: demo-y\n---\n\n# X\n\nSee references/gone.md. {{oops}}\n",
            ),
            ("demo-x/references/orphan.md", "Orphan\n"),
            (
                "other_x/SKILL.md",
                "---\nname: other_x\ndescription: d\n---\n",
            ),
        ];
        let found = check(BAD, "demo").join("\n");
        for want in [
            "name demo-y is not its folder's",
            "no description",
            "links references/gone.md, which isn't shipped",
            "orphan.md is linked from no SKILL.md",
            "orphan.md: a reference starts with its `# ` title",
            "other_x/SKILL.md: a skill's name is demo-…",
            "{{oops}}",
        ] {
            assert!(found.contains(want), "{want}: {found}");
        }
    }

    #[test]
    fn install_writes_stamped_skills_with_a_marker_and_replaces_only_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        // Someone else's skill with one of ours' names, and one of their own.
        std::fs::create_dir_all(d.join("demo-board")).unwrap();
        std::fs::write(d.join("demo-board/SKILL.md"), "theirs").unwrap();
        std::fs::create_dir_all(d.join("other")).unwrap();
        // One of ours from an older version that no longer ships.
        std::fs::create_dir_all(d.join("demo-gone")).unwrap();
        std::fs::write(d.join("demo-gone/.demo-skill"), "demo 0.9.0 aaaaaaaaaaaa\n").unwrap();
        let r = install(d, &shipped("1.0.0")).unwrap();
        assert_eq!(r.installed, ["demo-start"]);
        assert_eq!(r.removed, ["demo-gone"]);
        assert_eq!(r.skipped.len(), 1);
        assert_eq!(r.skipped[0].0, "demo-board");
        assert_eq!(
            std::fs::read_to_string(d.join("demo-board/SKILL.md")).unwrap(),
            "theirs"
        );
        assert!(d.join("other").is_dir());
        let md = std::fs::read_to_string(d.join("demo-start/SKILL.md")).unwrap();
        assert!(
            md.contains("demo-version: \"1.0.0\"") && md.contains("Run `demo 1.0.0`"),
            "{md}"
        );
        assert_eq!(
            std::fs::read_to_string(d.join("demo-start/.demo-skill")).unwrap(),
            "demo 1.0.0 0123456789ab\n"
        );
        assert!(d.join("demo-start/references/loop.md").is_file());
        // Templates are not skills.
        assert!(!d.join("_agents.md").exists());
        // Again, a newer version: replaced whole, nothing left beside it.
        std::fs::write(d.join("demo-start/stray.md"), "x").unwrap();
        install(d, &shipped("1.1.0")).unwrap();
        assert!(!d.join("demo-start/stray.md").exists());
        let names: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");
        assert_eq!(
            installed(d, "demo"),
            vec![Installed {
                name: "demo-start".into(),
                version: "1.1.0".into(),
                commit: "0123456789ab".into()
            }]
        );
    }

    #[test]
    fn the_default_folder_is_claude_configs_or_homes() {
        assert_eq!(
            default_dir_from(Some("/c".into()), Some("/h".into()), None),
            Some(PathBuf::from("/c").join("skills"))
        );
        assert_eq!(
            default_dir_from(None, Some("/h".into()), None),
            Some(PathBuf::from("/h").join(".claude").join("skills"))
        );
        assert_eq!(
            default_dir_from(Some("".into()), None, Some("C:\\Users\\a".into())),
            Some(PathBuf::from("C:\\Users\\a").join(".claude").join("skills"))
        );
        assert_eq!(default_dir_from(Some("".into()), None, None), None);
    }

    #[test]
    fn blocks_carry_their_language_attributes_and_line() {
        let md = "# T\n\n```sh run=divider\nryueda check\n```\n\ntext\n\n```json op=board.place\n{\"board\": \"main\"}\n```\n\n```sh expect-error=not_found\nryueda board show nope\n```\n";
        let b = testing::blocks(md);
        assert_eq!(b.len(), 3);
        assert_eq!(
            (
                b[0].lang.as_str(),
                b[0].attrs.get("run").map(String::as_str),
                b[0].line
            ),
            ("sh", Some("divider"), 3)
        );
        assert_eq!(b[0].body, "ryueda check\n");
        assert_eq!(
            b[1].attrs.get("op").map(String::as_str),
            Some("board.place")
        );
        assert_eq!(
            b[2].attrs.get("expect-error").map(String::as_str),
            Some("not_found")
        );
    }

    #[test]
    fn commands_join_continuations_drop_comments_and_split_words() {
        let body = "# a comment\nryueda board place main R1 \\\n  --at 3,3\n\nryueda place top 'beside R2 R1 right' \"net OUT label\"\nryueda board edit main --stackup '{\"layers\": []}'\n";
        let c = testing::commands(body, "ryueda").unwrap();
        assert_eq!(
            c[0],
            ["ryueda", "board", "place", "main", "R1", "--at", "3,3"]
        );
        assert_eq!(
            c[1],
            [
                "ryueda",
                "place",
                "top",
                "beside R2 R1 right",
                "net OUT label"
            ]
        );
        assert_eq!(c[2][4], "{\"layers\": []}");
        for bad in [
            "ryueda board show <BOARD>",
            "ryueda render --out $(pwd)/x.png",
            "ryueda check | jq .",
            "ryueda x `y`",
            "ryueda parts search capacitance>=100nF",
            "ls",
        ] {
            assert!(testing::commands(bad, "ryueda").is_err(), "{bad}");
        }
    }

    #[test]
    fn issues_are_read_from_pitfall_lines() {
        let md = "- **A** (#1488): x; y.\n- **B** (#1476): x (see #12); y.\n(#nope)\n";
        assert_eq!(testing::issues(md), [1488, 1476]);
    }

    #[test]
    fn codes_are_read_from_tables() {
        let md = "| Code | Fix |\n|---|---|\n| `not_found` | Look it up |\n| `route_blocked`, `route_crosses` | Move it `x_y` |\n| `ryueda docs` | not a code |\n\nprose `dry_run`\n";
        assert_eq!(
            testing::codes(md),
            ["not_found", "route_blocked", "route_crosses"]
        );
    }
}
