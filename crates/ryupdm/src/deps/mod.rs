//! Other projects' releases, fetched: the machine's dependency cache. Each
//! dependency's repository is a bare repository in the cache's folder,
//! one per URL, shared by every project on the machine that names it. A
//! fetch takes the remote's `HEAD`, the release branch of every project
//! asked for (named by its `ryupdm.json` at that `HEAD`, `main` by
//! default) and the `ryupdm/` tags, and nothing else; nothing is ever
//! pushed. Everything else here reads what was fetched, offline.

use crate::PDM_CONFIG;
use crate::config::Config;
use crate::history::git_error;
use ryu_doc::error::{Code, Error, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub mod headers;
pub mod http;
#[cfg(feature = "cad")]
pub mod lock;
pub mod parts;
pub mod read;
pub mod secret;

/// Where the cache keeps what a fetch found at the remote's `HEAD`.
pub const HEAD_REF: &str = "refs/ryucad/head";

/// The machine's dependency cache: a folder of bare repositories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cache {
    pub dir: PathBuf,
    /// How long a read or write over HTTP may wait before the fetch
    /// fails as stalled ([`http::STALL`] unless set).
    pub stall: Duration,
    /// The project fetched for: its repository's own configuration signs
    /// in too ([`headers::of`]).
    pub project: Option<PathBuf>,
}

/// What a fetch of one URL found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    pub url: String,
    /// The remote's `HEAD`, in hex.
    pub head: String,
    /// Each project folder asked for, with its release branch and that
    /// branch's tip (`None` when the remote has no such branch).
    pub branches: BTreeMap<String, (String, Option<String>)>,
    /// The branches' tips before the fetch, by branch, for those the cache
    /// already had.
    pub before: BTreeMap<String, String>,
}

/// `url` as Git reads it: a Windows path in its verbatim form,
/// `\\?\C:\cad\lib` (what `std::fs::canonicalize` gives there), is
/// `C:\cad\lib`, which Git otherwise takes for a host and a path (#2625).
/// Any other is as it was.
pub fn plain(url: &str) -> &str {
    match url.strip_prefix(r"\\?\") {
        Some(rest)
            if matches!(rest.as_bytes(), [drive, b':', b'\\', ..]
                if drive.is_ascii_alphabetic()) =>
        {
            rest
        }
        _ => url,
    }
}

/// The URL as the cache keys it: [`plain`], without a trailing `/` or `.git`, and
/// with an `http(s)://` URL's scheme and host in lower case, so the
/// spellings of one repository share its folder.
pub fn normalize(url: &str) -> String {
    let mut u = plain(url.trim()).trim_end_matches('/').to_owned();
    if let Some(s) = u.strip_suffix(".git") {
        u = s.to_owned();
    }
    for scheme in ["https://", "http://"] {
        if u.len() >= scheme.len() && u[..scheme.len()].eq_ignore_ascii_case(scheme) {
            let rest = &u[scheme.len()..];
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            u = format!("{scheme}{}{path}", host.to_ascii_lowercase());
        }
    }
    u
}

/// The folder name of `url`'s repository in the cache.
pub fn folder(url: &str) -> String {
    let h = blake3::hash(normalize(url).as_bytes());
    format!("{}.git", &h.to_hex()[..32])
}

impl Cache {
    pub fn new(dir: impl Into<PathBuf>) -> Cache {
        Cache {
            dir: dir.into(),
            stall: http::STALL,
            project: None,
        }
    }

    /// This cache, fetching for the project at `root` (#2740).
    pub fn with_project(mut self, root: &Path) -> Cache {
        self.project = Some(root.to_owned());
        self
    }

    /// This cache, its HTTP fetches failing when a read or write waits
    /// longer than `stall`.
    pub fn with_stall(mut self, stall: Duration) -> Cache {
        self.stall = stall;
        self
    }

    /// A reader of what this cache holds.
    pub fn reader(&self) -> read::Reader {
        read::Reader::new(self.clone())
    }

    /// The bare repository `url`'s fetches go to.
    pub fn path(&self, url: &str) -> PathBuf {
        self.dir.join(folder(url))
    }

    /// `url`'s repository, `None` when nothing was fetched from it yet.
    pub fn open(&self, url: &str) -> Result<Option<gix::Repository>> {
        let path = self.path(url);
        if !path.join("HEAD").is_file() {
            return Ok(None);
        }
        gix::open(&path).map(Some).map_err(git_error)
    }

    /// Fetches `url`: its `HEAD`, the release branch of each project folder
    /// in `paths` (`""` for the repository's root) and the `ryupdm/` tags,
    /// incrementally, holding the repository's lock file so two daemons
    /// don't fetch into it at once. `dependency_fetch_failed` (exit 4) with
    /// the URL and Git's reason when the remote can't be read.
    pub fn fetch(&self, url: &str, paths: &[&str]) -> Result<Fetched> {
        std::fs::create_dir_all(&self.dir).map_err(|e| Error::io(&self.dir, &e))?;
        let path = self.path(url);
        let lock_path = self.dir.join(format!("{}.lock", folder(url)));
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(|e| Error::io(&lock_path, &e))?;
        lock.lock().map_err(|e| Error::io(&lock_path, &e))?;
        let r = self.fetch_locked(url, &path, paths);
        let _ = lock.unlock();
        r
    }

    fn fetch_locked(&self, url: &str, path: &Path, paths: &[&str]) -> Result<Fetched> {
        let repo = match self.open(url)? {
            Some(r) => r,
            None => gix::init_bare(path).map_err(git_error)?,
        };
        let mut branches: BTreeSet<String> = local_branches(&repo)?;
        let before: BTreeMap<String, String> = branches
            .iter()
            .filter_map(|b| Some((b.clone(), tip(&repo, b).ok()??)))
            .collect();
        let mut repo = fetch_into(repo, url, &branches, self)?;
        // The release branches the projects name at HEAD; fetched again
        // when one is new.
        let mut wanted = BTreeMap::new();
        for p in paths {
            let config = config_at(&repo, HEAD_REF, p)?;
            wanted.insert((*p).to_owned(), config.release_branch);
        }
        let new: BTreeSet<String> = wanted
            .values()
            .filter(|b| !branches.contains(*b))
            .cloned()
            .collect();
        if !new.is_empty() {
            branches.extend(new);
            repo = fetch_into(repo, url, &branches, self)?;
        }
        let head = tip_of(&repo, HEAD_REF)?.unwrap_or_default();
        let branches = wanted
            .into_iter()
            .map(|(p, b)| {
                let t = tip(&repo, &b)?;
                Ok((p, (b, t)))
            })
            .collect::<Result<_>>()?;
        Ok(Fetched {
            url: url.to_owned(),
            head,
            branches,
            before,
        })
    }
}

/// The branches the cache's repository holds.
fn local_branches(repo: &gix::Repository) -> Result<BTreeSet<String>> {
    let refs = repo.references().map_err(git_error)?;
    let mut out = BTreeSet::new();
    for r in refs.prefixed("refs/heads/").map_err(git_error)? {
        let r = r.map_err(git_error)?;
        let name = r.name().as_bstr().to_string();
        if let Some(b) = name.strip_prefix("refs/heads/") {
            out.insert(b.to_owned());
        }
    }
    Ok(out)
}

/// The tip of branch `b` in the cache's repository, in hex.
pub fn tip(repo: &gix::Repository, b: &str) -> Result<Option<String>> {
    tip_of(repo, &format!("refs/heads/{b}"))
}

fn tip_of(repo: &gix::Repository, full: &str) -> Result<Option<String>> {
    match repo.try_find_reference(full).map_err(git_error)? {
        None => Ok(None),
        Some(mut r) => Ok(Some(r.peel_to_commit().map_err(git_error)?.id.to_string())),
    }
}

/// ryupdm's settings of the project at `prefix` (`""` or `a/b`) in the
/// commit `rev` names; the defaults when it has none.
pub fn config_at(repo: &gix::Repository, rev: &str, prefix: &str) -> Result<Config> {
    let prefix = prefix_of(prefix);
    let Ok(id) = repo.rev_parse_single(rev) else {
        return Ok(Config::default());
    };
    let commit = id
        .object()
        .map_err(git_error)?
        .peel_to_commit()
        .map_err(git_error)?;
    let tree = commit.tree_id().map_err(git_error)?.detach();
    let mut files = BTreeMap::new();
    if let Some(b) = crate::history::entry(repo, tree, &prefix, PDM_CONFIG)? {
        let data = repo.find_object(b).map_err(git_error)?.data.clone();
        files.insert(PDM_CONFIG.to_owned(), data);
    }
    Config::read(&files)
}

/// The manifest of the project at `prefix` (`""` or `a/b`) in the commit
/// `rev` names; `None` when there is no project there or it doesn't read.
#[cfg(feature = "cad")]
pub fn manifest_at(
    repo: &gix::Repository,
    rev: &str,
    prefix: &str,
) -> Result<Option<ryucad_doc::doc::files::Manifest>> {
    use ryucad_doc::doc::project::MANIFEST;
    let prefix = prefix_of(prefix);
    let Ok(id) = repo.rev_parse_single(rev) else {
        return Ok(None);
    };
    let commit = id
        .object()
        .map_err(git_error)?
        .peel_to_commit()
        .map_err(git_error)?;
    let tree = commit.tree_id().map_err(git_error)?.detach();
    let Some(b) = crate::history::entry(repo, tree, &prefix, MANIFEST)? else {
        return Ok(None);
    };
    let data = repo.find_object(b).map_err(git_error)?.data.clone();
    Ok(std::str::from_utf8(&data)
        .ok()
        .and_then(|t| ryu_doc::canonical::parse(t).ok())
        .and_then(|v| ryucad_doc::doc::files::Manifest::from_json(&v).ok()))
}

/// A project's folder as [`crate::history`] takes it: `""`, or ending in
/// `/`.
pub fn prefix_of(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    }
}

/// Fetches `url` into `repo`: `HEAD`, the `ryupdm/` tags and `branches`,
/// each to the same name; returns the repository opened again, so it
/// sees the new refs. `cache` says how long a read or write over HTTP may
/// wait, and for which project it is.
fn fetch_into(
    mut repo: gix::Repository,
    url: &str,
    branches: &BTreeSet<String>,
    cache: &Cache,
) -> Result<gix::Repository> {
    let failed = |e: &(dyn std::error::Error + 'static)| failure(url, e);
    let mut specs = vec![
        format!("+HEAD:{HEAD_REF}"),
        "+refs/tags/ryupdm/*:refs/tags/ryupdm/*".to_owned(),
    ];
    specs.extend(
        branches
            .iter()
            .map(|b| format!("+refs/heads/{b}:refs/heads/{b}")),
    );
    // Credentials come from Git's helpers only: never ask on a terminal,
    // where a daemon or an agent's CLI would wait for an answer forever.
    {
        let mut config = repo.config_snapshot_mut();
        config
            .set_value(
                &gix::config::tree::gitoxide::Credentials::TERMINAL_PROMPT,
                "false",
            )
            .map_err(|e| failed(&e))?;
        config.commit().map_err(|e| failed(&e))?;
    }
    let remote = repo
        .remote_at(plain(url))
        .map_err(|e| failed(&e))?
        .with_refspecs(
            specs.iter().map(String::as_str),
            gix::remote::Direction::Fetch,
        )
        .map_err(|e| failed(&e))?
        // Only ryupdm's tags, which the refspecs name: no others follow.
        .with_fetch_tags(gix::remote::fetch::Tags::None);
    if url.starts_with("https://") || url.starts_with("http://") {
        let parsed = gix::Url::try_from(url).map_err(|e| failed(&e))?;
        let transport = gix::protocol::transport::client::blocking_io::http::connect_http(
            http::Ureq::stalling_after(cache.stall).with_headers(headers::of(
                &repo,
                cache.project.as_deref(),
                url,
            )),
            parsed,
            gix::protocol::transport::Protocol::V2,
            false,
        );
        receive(remote.to_connection_with_transport(transport)).map_err(|e| failed(&e))?;
    } else {
        let connection = remote
            .connect(gix::remote::Direction::Fetch)
            .map_err(|e| failed(&e))?;
        receive(connection).map_err(|e| failed(&e))?;
    }
    let path = repo.path().to_owned();
    drop(repo);
    gix::open(path).map_err(git_error)
}

/// `dependency_fetch_failed` for `url` and what stopped the fetch: the
/// error's own words first, then each cause under it (#2186), and never a
/// credential ([`secret::reason`]).
fn failure(url: &str, e: &(dyn std::error::Error + 'static)) -> Error {
    let causes = causes(e);
    let first = causes[0].to_lowercase();
    // Credential helpers never prompt (#382): say how to sign in. A bare
    // number counts only in the error's own words: a cause holds ports
    // and system error numbers.
    let sign_in = ["credential", "authenticat", "401", "403"]
        .iter()
        .any(|w| first.contains(w))
        || causes[1..].iter().any(|c| {
            let c = c.to_lowercase();
            ["credential", "authenticat", "http 403", "http status 401"]
                .iter()
                .any(|w| c.contains(w))
        });
    let reason = secret::reason(&causes.join(": "), url);
    let shown = ryu_doc::address::guarded(url).0;
    let hint = if sign_in {
        format!(
            "; sign in once with `git ls-remote {shown}` in a terminal, and Git's \
             credential helper keeps it"
        )
    } else {
        String::new()
    };
    Error::new(
        Code::DependencyFetchFailed,
        format!("fetching {shown} failed: {reason}{hint}"),
    )
    .with("url", shown)
    .with("reason", reason)
}

/// `e`'s text on one line, without the request to a credential helper
/// that gix ends one with (`Could not obtain identity for context: …`):
/// it names the user, which may be a token.
fn own_words(e: &dyn std::error::Error) -> String {
    let text = e.to_string();
    let own = text.split(" for context:").next().unwrap_or_default();
    own.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `e` in its own words, then those of each error under it, leaving out
/// what an earlier one already says. gix keeps its causes beside the
/// error it displays, so its own are asked for.
fn causes(e: &(dyn std::error::Error + 'static)) -> Vec<String> {
    let mut out = vec![own_words(e)];
    let mut add = |e: &dyn std::error::Error| {
        let text = own_words(e);
        if !text.is_empty() && !out.iter().any(|had| had.contains(&text)) {
            out.push(text);
        }
    };
    if let Some(g) = e.downcast_ref::<gix::Error>() {
        for e in g.iter_errors() {
            add(e);
        }
    } else {
        let mut next = e.source();
        while let Some(e) = next {
            add(e);
            next = e.source();
        }
    }
    out
}

/// Negotiates and receives a pack over `connection`, whatever carries it.
fn receive<T: gix::protocol::transport::client::blocking_io::Transport>(
    connection: gix::remote::Connection<'_, '_, '_, T>,
) -> gix::Result<()> {
    connection
        .prepare_fetch(gix::progress::Discard, Default::default())?
        .receive(
            gix::progress::Discard,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::history::tests::git;

    /// A repository at `dir` holding a project at `path` whose settings
    /// name `branch` as the release branch, on `main`, committed.
    pub(crate) fn upstream(dir: &Path, path: &str, branch: &str) {
        git(dir, &["init", "-q"]);
        let root = dir.join(path);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("ryucad.json"),
            "{\"default_unit\": \"mm\", \"format\": 1, \"kind\": \"ryucad.project\"}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("ryupdm.json"),
            format!(
                "{{\"format\": 1, \"kind\": \"ryupdm.config\", \"release_branch\": \"{branch}\", \"revisions\": \"letters\"}}\n"
            ),
        )
        .unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", "project"]);
    }

    pub(crate) fn url(dir: &Path) -> String {
        format!("file://{}", dir.display())
    }

    #[test]
    fn urls_are_keyed_as_one_repository() {
        assert_eq!(
            normalize("HTTPS://GitHub.com/Acme/Fasteners.git/"),
            "https://github.com/Acme/Fasteners"
        );
        assert_eq!(
            folder("https://github.com/acme/x"),
            folder("https://GITHUB.com/acme/x.git")
        );
        assert_ne!(
            folder("https://github.com/acme/x"),
            folder("https://github.com/acme/y")
        );
        assert_eq!(folder("file:///srv/x").len(), 36);
    }

    #[test]
    fn a_verbatim_windows_path_is_its_plain_one() {
        assert_eq!(plain(r"\\?\C:\cad\lib"), r"C:\cad\lib");
        assert_eq!(normalize(r"\\?\C:\cad\lib"), normalize(r"C:\cad\lib"));
        assert_eq!(folder(r"\\?\C:\cad\lib"), folder(r"C:\cad\lib"));
        // No drive's path, and nothing else, is read otherwise.
        for u in [
            r"\\?\UNC\server\share\lib",
            r"\\?\C:",
            r"\\server\share\lib",
            r"C:\cad\lib",
            "/srv/git/lib",
            "https://example.com/lib",
        ] {
            assert_eq!(plain(u), u);
        }
    }

    /// #2625: what `canonicalize` gives on Windows is fetched.
    #[cfg(windows)]
    #[test]
    fn a_fetch_reads_a_verbatim_windows_path() {
        let up = tempfile::tempdir().unwrap();
        upstream(up.path(), "lib", "main");
        let path = up.path().canonicalize().unwrap();
        let u = path.to_str().unwrap();
        assert!(u.starts_with(r"\\?\"), "{u}");
        let cached = tempfile::tempdir().unwrap();
        let cache = Cache::new(cached.path());
        let f = cache.fetch(u, &["lib"]).unwrap();
        assert_eq!(f.head, git(up.path(), &["rev-parse", "HEAD"]).trim());
        assert!(cache.open(plain(u)).unwrap().is_some());
    }

    #[test]
    fn a_fetch_takes_head_the_release_branch_and_tags_incrementally() {
        let up = tempfile::tempdir().unwrap();
        upstream(up.path(), "lib", "release");
        git(up.path(), &["branch", "release"]);
        git(up.path(), &["branch", "other"]);
        git(up.path(), &["tag", "ryupdm/p/A"]);
        git(up.path(), &["tag", "v1"]);
        let cached = tempfile::tempdir().unwrap();
        let cache = Cache::new(cached.path());
        let u = url(up.path());
        assert!(cache.open(&u).unwrap().is_none());
        let f = cache.fetch(&u, &["lib"]).unwrap();
        let head = git(up.path(), &["rev-parse", "HEAD"]).trim().to_owned();
        assert_eq!(f.head, head);
        assert_eq!(
            f.branches["lib"],
            ("release".to_owned(), Some(head.clone()))
        );
        assert!(f.before.is_empty());
        let repo = cache.open(&u).unwrap().unwrap();
        assert!(repo.is_bare());
        // Only what was asked for: the release branch and ryupdm's tags.
        assert_eq!(
            local_branches(&repo).unwrap(),
            BTreeSet::from(["release".to_owned()])
        );
        assert!(
            repo.try_find_reference("refs/tags/ryupdm/p/A")
                .unwrap()
                .is_some()
        );
        assert!(repo.try_find_reference("refs/tags/v1").unwrap().is_none());
        // Again, after the branch moves on: what was there is `before`.
        std::fs::write(up.path().join("lib/x"), "x").unwrap();
        git(up.path(), &["add", "-A"]);
        git(up.path(), &["commit", "-q", "-m", "x"]);
        git(up.path(), &["branch", "-f", "release"]);
        let f = cache.fetch(&u, &["lib"]).unwrap();
        assert_eq!(f.before["release"], head);
        let now = git(up.path(), &["rev-parse", "HEAD"]).trim().to_owned();
        assert_eq!(f.branches["lib"].1.as_deref(), Some(now.as_str()));
        // A project with no settings reads `main`.
        let f = cache.fetch(&u, &[""]).unwrap();
        assert_eq!(f.branches[""], ("main".to_owned(), Some(now)));
    }

    #[test]
    fn a_fetch_reads_git_over_http() {
        let served = tempfile::tempdir().unwrap();
        let up = served.path().join("lib");
        std::fs::create_dir(&up).unwrap();
        upstream(&up, "", "main");
        git(&up, &["tag", "ryupdm/p/A"]);
        let base = http::tests::serve(served.path());
        let cached = tempfile::tempdir().unwrap();
        let cache = Cache::new(cached.path());
        let u = format!("{base}/lib/.git");
        let f = cache.fetch(&u, &[""]).unwrap();
        let head = git(&up, &["rev-parse", "HEAD"]).trim().to_owned();
        assert_eq!(f.branches[""], ("main".to_owned(), Some(head.clone())));
        let repo = cache.open(&u).unwrap().unwrap();
        assert!(
            repo.try_find_reference("refs/tags/ryupdm/p/A")
                .unwrap()
                .is_some()
        );
        // Nothing new to take: the same tip, from what is there.
        let f = cache.fetch(&u, &[""]).unwrap();
        assert_eq!(f.before["main"], head);
        // A server asking for credentials nobody gives fails the fetch, and
        // the error is Git's reason, never a credential.
        let private = format!("{base}/private/x.git");
        let e = cache.fetch(&private, &[""]).unwrap_err();
        assert_eq!(e.code, Code::DependencyFetchFailed);
        // It says how to sign in (#382).
        assert!(
            e.message.contains(&format!("git ls-remote {private}")),
            "{e}"
        );
    }

    #[test]
    fn a_fetch_from_a_server_that_stalls_fails() {
        // A server that takes the connection and never answers.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming() {
                held.push(stream);
            }
        });
        let cached = tempfile::tempdir().unwrap();
        let cache = Cache::new(cached.path()).with_stall(Duration::from_millis(300));
        let u = format!("http://127.0.0.1:{port}/lib.git");
        let started = std::time::Instant::now();
        let e = cache.fetch(&u, &[""]).unwrap_err();
        assert_eq!(e.code, Code::DependencyFetchFailed, "{e:?}");
        assert_eq!(e.code.exit_code(), 4);
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    /// Every secret the tests below hide in what a fetch is given starts
    /// with `s3cret`.
    fn no_secret(e: &Error) {
        let all = format!("{} {} {e:?} {e}", e.message, e.details);
        assert!(!all.contains("s3cret"), "{all}");
    }

    /// Fetches `url` into a fresh cache, which fails.
    fn refused(url: &str) -> Error {
        let cached = tempfile::tempdir().unwrap();
        let cache = Cache::new(cached.path());
        let e = cache.fetch(url, &[""]).unwrap_err();
        assert_eq!(e.code, Code::DependencyFetchFailed, "{e:?}");
        let reason = e.details["reason"].as_str().unwrap();
        assert!(e.message.contains(reason), "{e:?}");
        no_secret(&e);
        e
    }

    fn reason(e: &Error) -> &str {
        e.details["reason"].as_str().unwrap()
    }

    /// A failed fetch says what is under Git's own words (#2186).
    #[test]
    fn a_failed_fetch_gives_the_cause_under_gits_words() {
        let (base, _) = http::tests::answering(&["HTTP/1.1 503 Unavailable"]);
        let e = refused(&format!("{base}/lib.git"));
        assert!(
            reason(&e).starts_with("Transport handshake failed: "),
            "{e:?}"
        );
        assert!(
            reason(&e).ends_with("the server answered HTTP 503"),
            "{e:?}"
        );
        assert!(!e.message.contains("git ls-remote"), "{e:?}");
        // Nobody listens: the system's words, whatever they are here.
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let e = refused(&format!("http://127.0.0.1:{port}/lib.git"));
        assert!(reason(&e).contains("handshake failed: "), "{e:?}");
        assert!(reason(&e).contains("io: "), "{e:?}");
        // No right to it: how to sign in.
        let (base, _) = http::tests::answering(&["HTTP/1.1 403 Forbidden"]);
        let e = refused(&format!("{base}/lib.git"));
        assert!(e.message.contains("git ls-remote"), "{e:?}");
    }

    /// A credential in the URL reaches neither message nor details, sent
    /// or not.
    #[test]
    fn a_failed_fetch_hides_a_credential_in_its_url() {
        let (base, _) = http::tests::answering(&["HTTP/1.1 503 Unavailable"]);
        let host = base.strip_prefix("http://").unwrap();
        for who in [
            "s3cret-user@",
            "s3cret-user:s3cret-pass@",
            "s3cret-user:s3cret/s3cret-pass@",
        ] {
            let e = refused(&format!("http://{who}{host}/lib.git"));
            assert_eq!(e.details["url"], format!("http://***@{host}/lib.git"));
        }
        let e = refused(&format!("{base}/lib.git?token=s3cret-query"));
        assert_eq!(e.details["url"], format!("{base}/lib.git?***"));
        let e = refused(&format!("{base}/lib.git"));
        assert_eq!(e.details["url"], format!("{base}/lib.git"));
    }

    /// A 401 has gix ask Git's credential helpers for the URL's user, and
    /// where they have no login its error names that user, a token's place.
    #[test]
    fn a_refused_login_hides_the_user_it_was_for() {
        let (base, seen) = http::tests::answering(&[
            "HTTP/1.1 401 Unauthorized",
            "WWW-Authenticate: Basic realm=\"x\"",
        ]);
        let host = base.strip_prefix("http://").unwrap();
        for who in ["s3cret-user@", "s3cret'user@", "s3cret%27user@"] {
            let e = refused(&format!("http://{who}{host}/lib.git"));
            assert_eq!(e.details["url"], format!("http://***@{host}/lib.git"));
            assert!(e.message.contains("git ls-remote"), "{e:?}");
            assert!(!e.message.contains('\n'), "{e:?}");
        }
        assert!(seen.lock().unwrap().len() >= 3, "each was sent");
    }

    /// A credential in a header, as gix sends one a helper gave: the server
    /// gets it, and the error doesn't. (Over `http://` gix never sends one,
    /// so the client is asked as gix would ask it.)
    #[test]
    fn a_failed_fetch_hides_a_credential_in_a_header() {
        use gix::protocol::transport::client::blocking_io::http::Http;
        use std::io::Read;
        let (base, seen) = http::tests::answering(&["HTTP/1.1 503 Unavailable"]);
        let base = format!("{base}/lib.git");
        // The second is one no request can carry.
        for header in [
            "Authorization: Basic s3cret-pass",
            "Authorization: Basic s3cret-pass\u{1}",
        ] {
            let mut client = http::Ureq::default();
            let mut got = client
                .get(&format!("{base}/info/refs"), &base, [header])
                .unwrap();
            let e = got.headers.read(&mut [0; 8]).unwrap_err();
            let e = failure(&base, &e);
            no_secret(&e);
            assert!(!reason(&e).is_empty(), "{e:?}");
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert!(
            seen[0].contains("s3cret-pass"),
            "the header was sent: {seen:?}"
        );
    }

    /// A credential in where a server redirects to: the host is told,
    /// nothing else of it.
    #[test]
    fn a_failed_fetch_hides_a_credential_in_a_redirect() {
        let (there, seen) = http::tests::answering(&["HTTP/1.1 503 Unavailable"]);
        let host = there.strip_prefix("http://").unwrap();
        let to = format!(
            "http://s3cret-user:s3cret-pass@{host}/s3cret-path/lib.git/info/refs?service=git-upload-pack&t=s3cret-query"
        );
        let (base, _) = http::tests::answering(&["HTTP/1.1 302 Found", &format!("Location: {to}")]);
        refused(&format!("{base}/lib.git"));
        let seen = seen.lock().unwrap().join("\n");
        assert!(
            seen.contains("s3cret-path"),
            "the redirect was followed: {seen}"
        );
        // One that can't be read: ureq's error quotes it.
        let (base, _) = http::tests::answering(&["HTTP/1.1 302 Found", "Location: s3cret-path-é"]);
        refused(&format!("{base}/lib.git"));
    }

    /// Fetches `url` into a fresh repository whose configuration ends with
    /// `config`.
    fn fetched_with(config: &str, url: &str) -> Result<()> {
        use std::io::Write;
        let folder = tempfile::tempdir().unwrap();
        gix::init_bare(folder.path()).unwrap();
        let file = folder.path().join("config");
        let mut file = std::fs::OpenOptions::new().append(true).open(file).unwrap();
        file.write_all(config.as_bytes()).unwrap();
        let repo = gix::open(folder.path()).unwrap();
        fetch_into(repo, url, &BTreeSet::new(), &Cache::new(folder.path())).map(drop)
    }

    /// A served repository, its server's URL and the requests it gets.
    fn served() -> (tempfile::TempDir, String, Arc<Mutex<Vec<String>>>) {
        let folder = tempfile::tempdir().unwrap();
        let up = folder.path().join("lib");
        std::fs::create_dir(&up).unwrap();
        upstream(&up, "", "main");
        let (base, seen) = http::tests::serve_seen(folder.path());
        (folder, base, seen)
    }

    /// `http.extraHeader`, plain and for a URL, goes with every request of
    /// a fetch to the repository's server, after a move on it too (#2689).
    #[test]
    fn a_fetch_sends_the_headers_git_is_set_to() {
        let (_folder, base, seen) = served();
        let config = format!(
            "[http]\n\textraHeader = X-Plain: one\n\
             [http \"{base}/\"]\n\textraHeader = \"Authorization: Basic s3cret\"\n\
             [http \"https://other.invalid/\"]\n\textraHeader = X-Other: no\n"
        );
        for path in ["/lib/.git", "/moved/lib/.git"] {
            seen.lock().unwrap().clear();
            fetched_with(&config, &format!("{base}{path}")).unwrap();
            let seen = seen.lock().unwrap();
            assert!(seen.iter().any(|h| h.starts_with("POST ")), "{seen:?}");
            for h in seen.iter() {
                assert!(h.contains("x-plain: one\n"), "{h}");
                assert!(h.contains("authorization: Basic s3cret\n"), "{h}");
                assert!(!h.contains("x-other"), "{h}");
            }
        }
        // An empty value takes them back.
        seen.lock().unwrap().clear();
        let config = "[http]\n\textraHeader = X-Plain: one\n\textraHeader =\n";
        fetched_with(config, &format!("{base}/lib/.git")).unwrap();
        assert!(!seen.lock().unwrap().join("").contains("x-plain"));
    }

    /// The other server a redirect leads to gets none of them, in the
    /// request redirected or those after it.
    #[test]
    fn a_redirect_to_another_server_takes_no_header_with_it() {
        let (_folder, there, seen) = served();
        let to = format!("Location: {there}/lib/.git/info/refs?service=git-upload-pack");
        let (base, first) = http::tests::answering(&["HTTP/1.1 302 Found", &to]);
        let config = "[http]\n\textraHeader = X-Token: s3cret\n\
                      \textraHeader = \"Authorization: Basic s3cret\"\n";
        fetched_with(config, &format!("{base}/lib/.git")).unwrap();
        let first = first.lock().unwrap().join("").to_lowercase();
        assert!(first.contains("x-token: s3cret"), "{first}");
        assert!(first.contains("authorization: basic s3cret"), "{first}");
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|h| h.starts_with("POST ")), "{seen:?}");
        assert!(!seen.join("").contains("s3cret"), "{seen:?}");
    }

    /// The project's own repository configuration signs in, where a CI
    /// checkout puts its header (#2740), and in a file it includes from
    /// elsewhere; one included from the checkout itself, which could be a
    /// committed file, doesn't.
    #[test]
    fn a_fetch_reads_the_projects_own_repository_configuration() {
        let (_folder, base, seen) = served();
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().join("checkout");
        std::fs::create_dir_all(project.join("cad")).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        let header = |n: &str| format!("[http \"{base}/\"]\n\textraHeader = \"{n}: s3cret\"\n");
        std::fs::write(folder.path().join("beside"), header("X-Beside")).unwrap();
        std::fs::write(project.join("committed"), header("X-Committed")).unwrap();
        let own = project.join(".git/config");
        let mut config = std::fs::read_to_string(&own).unwrap();
        config += &header("X-Own");
        config += "[include]\n\tpath = ../../beside\n\tpath = ../committed\n";
        std::fs::write(&own, config).unwrap();
        let cached = tempfile::tempdir().unwrap();
        let cache = Cache::new(cached.path());
        let heads = || {
            let heads = seen.lock().unwrap().join("");
            seen.lock().unwrap().clear();
            heads
        };
        let u = format!("{base}/lib/.git");
        cache.fetch(&u, &[""]).unwrap();
        assert!(!heads().contains("s3cret"), "no project was named");
        let cache = cache.with_project(&project.join("cad"));
        cache.fetch(&u, &[""]).unwrap();
        let sent = heads();
        assert!(sent.contains("x-own: s3cret"), "{sent}");
        assert!(sent.contains("x-beside: s3cret"), "{sent}");
        assert!(!sent.contains("x-committed"), "{sent}");
        // Only to the server it is set for, and never told.
        let (other, seen) = http::tests::answering(&["HTTP/1.1 503 Unavailable"]);
        let e = cache.fetch(&format!("{other}/lib.git"), &[""]).unwrap_err();
        no_secret(&e);
        assert!(!seen.lock().unwrap().join("").contains("s3cret"));
    }

    /// A redirect that climbs, from a server that takes a path as it
    /// stands, is followed with a header set as without.
    #[test]
    fn a_redirect_with_dots_in_it_is_followed_with_a_header_set() {
        let (_folder, base, seen) = served();
        for config in ["", "[http]\n\textraHeader = X-Token: one\n"] {
            fetched_with(config, &format!("{base}/up/lib/.git")).unwrap();
        }
        let seen = seen.lock().unwrap();
        let sent = seen.iter().filter(|h| h.contains("x-token: one"));
        assert!(
            sent.clone().any(|h| h.starts_with("POST /lib/")),
            "{seen:?}"
        );
        assert!(!seen.join("").contains(".."), "{seen:?}");
    }

    /// No refusal says what a header held, sent or not.
    #[test]
    fn a_failed_fetch_hides_the_headers_git_is_set_to() {
        let config = "[http]\n\textraHeader = \"Authorization: Basic s3cret\"\n";
        let unsendable = "[http]\n\textraHeader = \"X-Token: s3cret\\b\"\n";
        let badly_named = "[http]\n\textraHeader = \"s3cret name: s3cret\"\n";
        let refusals: [&[&str]; 4] = [
            &["HTTP/1.1 503 Unavailable"],
            &[
                "HTTP/1.1 401 Unauthorized",
                "WWW-Authenticate: Basic realm=\"x\"",
            ],
            &["HTTP/1.1 302 Found", "Location: /round"],
            &[
                "HTTP/1.1 302 Found",
                "Location: ssh://s3cret@h.invalid/s3cret",
            ],
        ];
        for refusal in refusals {
            let (base, seen) = http::tests::answering(refusal);
            let u = format!("{base}/lib.git");
            let e = fetched_with(config, &u).unwrap_err();
            assert_eq!(e.code, Code::DependencyFetchFailed);
            no_secret(&e);
            let sent = seen.lock().unwrap().len();
            assert!(sent > 0 && seen.lock().unwrap()[0].contains("s3cret"));
            for config in [unsendable, badly_named] {
                no_secret(&fetched_with(config, &u).unwrap_err());
            }
            assert_eq!(seen.lock().unwrap().len(), sent, "neither can be sent");
        }
    }

    #[test]
    fn a_fetch_that_fails_says_where_and_why() {
        let cached = tempfile::tempdir().unwrap();
        let cache = Cache::new(cached.path());
        let gone = tempfile::tempdir().unwrap();
        let u = url(&gone.path().join("nothing"));
        let e = cache.fetch(&u, &[""]).unwrap_err();
        assert_eq!(e.code, Code::DependencyFetchFailed);
        assert_eq!(e.code.exit_code(), 4);
        assert_eq!(e.details["url"], u);
    }
}
