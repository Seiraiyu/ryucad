//! `parts.search` (design 347): parts found by category and typed
//! parameters. This plan searches the project's own library and its
//! aliases' library components, from files alone, so an answer is the
//! same on every machine; 6.B and 6.C add outside sources behind the same
//! request (`in`).

use crate::error::{Code, Error, Result};
use crate::fault::{self, Fault, Severity};
use crate::libcomp::{Category, LibComp};
use crate::library::ObjKind;
use crate::project::{Project, SELF, ref_text};
use ryueda_parts::library::Library;
use ryueda_parts::query::{Condition, Hit, LIMIT, Query};
use ryueda_parts::record::Record;
use ryueda_parts::source::{Call, Source};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The sources this ryueda searches: the library, each catalogue, then
/// each distributor.
pub fn sources_known() -> Vec<&'static str> {
    std::iter::once(Library::NAME)
        .chain(catalogues())
        .chain(crate::distributors::names())
        .collect()
}

/// `parts.max_age`'s default: 7 days.
pub const MAX_AGE: u64 = 7 * 24 * 3600;

type Shared = ryueda_parts::catalogue::Shared;

/// This machine's catalogues as a request reads them: where the parts
/// cache is, now, and `parts.max_age`. Cheap to clone (a loaded catalogue
/// is shared); `Default` reads no catalogue at all.
#[derive(Clone, Default)]
pub struct Catalogues {
    /// The parts cache; `None` for none.
    pub root: Option<std::path::PathBuf>,
    pub now: u64,
    pub max_age: u64,
    /// Each connector's catalogue once opened, by name (`None`: not synced).
    loaded: std::sync::Arc<std::sync::Mutex<BTreeMap<&'static str, Option<Shared>>>>,
    /// This machine's distributors (6.C): `Default` has no keys, no
    /// kept records and no network.
    pub live: crate::distributors::Distributors,
}

impl Catalogues {
    pub fn at(root: &std::path::Path, now: u64, max_age: u64) -> Catalogues {
        Catalogues {
            root: Some(root.to_path_buf()),
            now,
            max_age,
            loaded: Default::default(),
            live: Default::default(),
        }
    }

    /// This, with `live` its distributors.
    pub fn with_live(self, live: crate::distributors::Distributors) -> Catalogues {
        Catalogues { live, ..self }
    }

    /// The machine's: the parts cache, now, and `parts.max_age` from the
    /// preferences (or `RYUEDA_PARTS_MAX_AGE`).
    /// With no cache folder to be found (no home), no catalogue.
    pub fn here() -> Result<Catalogues> {
        let live = crate::distributors::Distributors::here();
        Ok(match cache_root() {
            Ok(root) => Catalogues::at(&root, now(), max_age()).with_live(live),
            Err(_) => Catalogues {
                now: now(),
                max_age: max_age(),
                live,
                ..Default::default()
            },
        })
    }

    /// This, as of `now`, letting go of each catalogue synced again since
    /// it was opened (reading only what says when).
    pub fn refreshed(&self, now: u64) -> Catalogues {
        let mut loaded = self.loaded.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(root) = &self.root {
            loaded.retain(|name, c| {
                let Some(conn) = ryueda_parts::catalogue::connector(name) else {
                    return false;
                };
                (conn.fetched_at)(&root.join(conn.name)) == c.as_ref().map(|c| c.fetched_at())
            });
        }
        drop(loaded);
        Catalogues {
            now,
            ..self.clone()
        }
    }

    /// Connector `name`'s catalogue, if this machine has synced it.
    pub fn get(&self, name: &str) -> Result<Option<Shared>> {
        let Some(conn) = ryueda_parts::catalogue::connector(name) else {
            return Ok(None);
        };
        let mut loaded = self.loaded.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(c) = loaded.get(conn.name) {
            return Ok(c.clone());
        }
        let c = match &self.root {
            Some(r) => (conn.open)(&r.join(conn.name))?,
            None => None,
        };
        loaded.insert(conn.name, c.clone());
        Ok(c)
    }

    /// The synced catalogues whose keys an offer of `supplier` names.
    pub fn for_supplier(&self, supplier: &str) -> Result<Vec<Shared>> {
        let mut out = Vec::new();
        for conn in ryueda_parts::catalogue::for_supplier(supplier) {
            out.extend(self.get(conn.name)?);
        }
        Ok(out)
    }

    /// A catalogue's state (`{name, kind, state, fetched_at, age_s, stale,
    /// parts, created, attribution, sync}`), and a `parts_cache_stale`
    /// warning where it is missing or past `max_age`.
    pub fn state(&self, name: &str) -> Result<(Value, Option<Value>)> {
        let sync = format!("ryueda parts sync {name}");
        let attribution = ryueda_parts::catalogue::connector(name).map_or("", |c| c.attribution);
        let Some(c) = self.get(name)? else {
            return Ok((
                json!({"name": name, "kind": "catalogue", "state": "missing", "sync": sync}),
                Some(json!({
                    "code": Code::PartsCacheStale, "source": name, "reason": "missing",
                    "message": format!("this machine has no {name} catalogue; run {sync}"),
                    "command": sync,
                })),
            ));
        };
        let age = self.now.saturating_sub(c.fetched_at());
        let stale = age > self.max_age;
        let v = json!({
            "name": name, "kind": "catalogue", "state": "synced",
            "fetched_at": c.fetched_at(), "age_s": age, "stale": stale, "parts": c.parts(),
            "created": c.created(), "attribution": attribution, "sync": sync,
        });
        let warn = stale.then(|| {
            json!({
                "code": Code::PartsCacheStale, "source": name, "reason": "old",
                "age_s": age, "max_age_s": self.max_age,
                "message": format!("the {name} catalogue is {} days old; run {sync}", age / 86_400),
                "command": sync,
            })
        });
        Ok((v, warn))
    }
}

/// `parts.max_age` (seconds): `RYUEDA_PARTS_MAX_AGE`, else the
/// preferences, else [`MAX_AGE`].
pub fn max_age() -> u64 {
    std::env::var("RYUEDA_PARTS_MAX_AGE")
        .ok()
        .and_then(|v| v.parse().ok())
        .or_else(|| {
            ryu_session::prefs::Preferences::<crate::Eda>::load()
                .ok()?
                .values
                .get("parts.max_age")?
                .as_u64()
        })
        .unwrap_or(MAX_AGE)
}

/// The most results an answer gives, however many are asked for.
pub const MAX_LIMIT: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Search {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// `name=value`, `name>=value`, `name<=value`, `name~text`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<String>,
    /// Which sources, in order (`library` by default).
    #[serde(default, rename = "in", skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub basic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    /// A library component (`<id>`, `lib/<alias>/libcomp/<id>`) or a placed
    /// one (`<block>/<component>`) whose category and typed parameters to
    /// search with; conditions given replace its own of the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub like: Option<String>,
    /// Stay off the network: the library never fetches, so it changes
    /// nothing yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offline: bool,
}

/// A library component as a record of the `library` source: its
/// identifiers, category (inferred where left out), parameters and
/// offers, and no supply fields.
pub fn record(alias: &str, id: &crate::id::Id, c: &LibComp) -> Record {
    let at = ref_text(alias, ObjKind::Libcomp, id);
    let mut r = Record::new(Library::NAME, &at);
    r.component = Some(at);
    r.manufacturer = c.manufacturer.clone();
    r.mpn = c.mpn.clone();
    r.description = c.description.clone();
    r.datasheet = c.datasheet.clone();
    r.category = Some(c.category().0);
    r.parameters = c.parameters.clone();
    r.offers = c.offers.clone();
    r
}

/// Every library component of every library that loaded, and the faults
/// of the libraries and components that didn't.
fn library_records(p: &Project) -> (Vec<Record>, Vec<Fault>) {
    let (mut out, mut faults) = (Vec::new(), Vec::new());
    for (alias, lib) in p.libraries.iter() {
        let lib = match lib {
            Ok(l) => l,
            Err(e) => {
                faults.push(Fault {
                    severity: Severity::Error,
                    error: e.clone().with("alias", alias),
                });
                continue;
            }
        };
        for (id, l) in &lib.components {
            match &l.item {
                Ok(c) => out.push(record(alias, id, c)),
                Err(e) => faults.push(Fault {
                    severity: Severity::Error,
                    error: e.clone(),
                }),
            }
        }
    }
    (out, faults)
}

fn category(text: &str) -> Result<Category> {
    Category::parse(text).ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            format!("{text} isn't a category: {}", Category::names().join(", ")),
        )
        .with("param", "category")
    })
}

/// What `like` searches with: the component's category, and each
/// vocabulary parameter it gives a value that reads (a placed one's own
/// over its library component's), as `name=value`.
fn like_of(p: &Project, text: &str) -> Result<(Category, Vec<Condition>)> {
    let not_found = |what: String| Error::new(Code::NotFound, what).with("reference", text);
    let (c, own): (&LibComp, Option<&BTreeMap<String, String>>) =
        if text.starts_with("lib/") || !text.contains('/') {
            let (alias, id) = crate::libcmd::target(text, ObjKind::Libcomp)?;
            let l = p
                .library(&alias)?
                .components
                .get(&id)
                .ok_or_else(|| not_found(format!("{text} isn't in the library")))?;
            (
                l.item
                    .as_ref()
                    .map_err(|e| e.clone().with("reference", text))?,
                None,
            )
        } else {
            let (b, id) = crate::write::in_block(p, text, "component")?;
            let placed = b
                .components
                .get(&id)
                .ok_or_else(|| not_found(format!("block {} has no component {id}", b.id)))?
                .item
                .as_ref()
                .map_err(|e| e.clone().with("reference", text))?;
            (p.libcomp(SELF, &placed.of)?, Some(&placed.parameters))
        };
    let mut params = c.parameters.clone();
    if let Some(own) = own {
        params.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    let conditions = params
        .iter()
        .filter(|(k, v)| matches!(ryueda_parts::param::read(k, v), Some(Ok(_))))
        .map(|(k, v)| Condition::parse(&format!("{k}={v}")))
        .collect::<Result<_>>()?;
    Ok((c.category().0, conditions))
}

/// A search worked out under the lock: the query, the sources in order,
/// what the library and catalogues found, and which distributors are
/// still to ask (called by [`finish`], with the lock released).
pub struct Planned {
    pub q: Query,
    query: Value,
    sources: Vec<String>,
    found: BTreeMap<String, Vec<Hit>>,
    states: Vec<Value>,
    warnings: Vec<Value>,
    notes: Vec<Value>,
    faults: Value,
    offline: bool,
}

impl Planned {
    /// The distributors it is to ask (none when offline).
    pub fn live(&self) -> Vec<&'static ryueda_parts::distributor::Distributor> {
        if self.offline {
            return Vec::new();
        }
        self.sources
            .iter()
            .filter_map(|n| ryueda_parts::distributor::distributor(n))
            .collect()
    }
}

/// `parts.search`'s work under the lock: everything but the distributors.
pub fn plan(p: &Project, s: &Search, cats: &Catalogues) -> Result<Planned> {
    let known = sources_known();
    let default = default_sources(p);
    let asked: Vec<&str> = if s.sources.is_empty() {
        default.iter().map(String::as_str).collect()
    } else {
        s.sources.iter().map(String::as_str).collect()
    };
    let mut sources: Vec<String> = Vec::new();
    for name in asked {
        if !known.contains(&name) {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "{name} isn't a source this ryueda searches: {}",
                    known.join(", ")
                ),
            )
            .with("param", "in")
            .with("sources", &known));
        }
        if !sources.iter().any(|x| x == name) {
            sources.push(name.to_owned());
        }
    }
    // The library first: its answers are the project's own.
    sources.sort_by_key(|n| n != Library::NAME);
    let mut cat = s.category.as_deref().map(category).transpose()?;
    let mut conditions: Vec<Condition> = s
        .conditions
        .iter()
        .map(|t| Condition::parse(t))
        .collect::<Result<_>>()?;
    if let Some(like) = &s.like {
        let (c, from) = like_of(p, like)?;
        cat.get_or_insert(c);
        for x in from {
            if !conditions.iter().any(|y| y.name == x.name) {
                conditions.push(x);
            }
        }
    }
    let q = Query {
        category: cat,
        conditions,
        stock: s.stock,
        basic: s.basic,
        limit: s.limit.unwrap_or(LIMIT).clamp(1, MAX_LIMIT),
    };
    let (records, faults) = library_records(p);
    let library = Library::new(records);
    let mut found = BTreeMap::new();
    let (mut states, mut warnings) = (Vec::new(), Vec::new());
    for name in &sources {
        if name == Library::NAME {
            found.insert(name.clone(), library.search(&q, &Call::default())?);
            states.push(json!({"name": Library::NAME, "kind": "files"}));
        } else if let Some(d) = ryueda_parts::distributor::distributor(name) {
            states.push(cats.live.state(d, cats.now));
        } else {
            let (state, warn) = cats.state(name)?;
            states.push(state);
            warnings.extend(warn);
            if let Some(c) = cats.get(name)? {
                found.insert(name.clone(), c.search(&q, &Call::default())?);
            }
        }
    }
    let query = json!({
        "category": q.category,
        "conditions": q.conditions.iter().map(Condition::to_text).collect::<Vec<_>>(),
        "in": sources,
        "stock": q.stock,
        "basic": q.basic,
        "limit": q.limit,
        "like": s.like,
    });
    Ok(Planned {
        q,
        query,
        sources,
        found,
        states,
        warnings,
        notes: Vec::new(),
        faults: fault::list(&faults),
        offline: s.offline,
    })
}

/// A distributor's failure as a search's or show's warning: its code,
/// message and details (never a key). A cancel isn't one.
fn failed(name: &str, e: Error) -> Result<Value> {
    if e.code == Code::Cancelled {
        return Err(e);
    }
    Ok(json!({"code": e.code, "source": name, "message": e.message, "details": e.details}))
}

/// `parts.search`'s distributors, called under `job` (a source a step in
/// phase `fetch`), then the answer: each source's results in order, at
/// most `limit` in all. A distributor that fails, or has no keys, is a
/// warning; the others answer.
pub fn finish(mut pl: Planned, cats: &Catalogues, job: &ryu_session::job::Job) -> Result<Value> {
    let live = pl.live();
    if pl.offline {
        for name in &pl.sources {
            if ryueda_parts::distributor::distributor(name).is_some() {
                pl.notes.push(json!({"source": name, "reason": "offline",
                    "message": format!("{name} is searched live; --offline left it out")}));
            }
        }
    }
    let stage = (!live.is_empty())
        .then(|| job.begin(ryu_session::job::Phase::Fetch, "sources", live.len()));
    let call = Call {
        cancel: job.kernel_cancel(),
        deadline: None,
    };
    for d in live {
        if let Some(s) = &stage {
            s.step(|| d.name.to_owned())?;
        }
        match cats.live.open(d) {
            Ok(Some(src)) => match src.search(&pl.q, &call) {
                Ok(hits) => {
                    let records: Vec<Record> = hits.iter().map(|h| h.record.clone()).collect();
                    cats.live.keep(d, &records);
                    pl.found.insert(d.name.to_owned(), hits);
                }
                Err(e) => pl.warnings.push(failed(d.name, e)?),
            },
            Ok(None) => pl
                .warnings
                .push(failed(d.name, crate::distributors::not_configured(d))?),
            Err(e) => pl.warnings.push(failed(d.name, e)?),
        }
    }
    drop(stage);
    let mut results: Vec<Hit> = Vec::new();
    for name in &pl.sources {
        results.extend(pl.found.remove(name).unwrap_or_default());
    }
    results.truncate(pl.q.limit);
    let mut v = json!({
        "query": pl.query,
        "results": results,
        "sources": pl.states,
        "warnings": pl.warnings,
        "faults": pl.faults,
    });
    if !pl.notes.is_empty() {
        v["notes"] = json!(pl.notes);
    }
    Ok(v)
}

/// `parts.search` in one go: the asked sources' results in order, each
/// source's ranked by conditions met, stock and key, at most `limit` in
/// all, with the faults of what didn't load.
pub fn search(p: &Project, s: &Search, cats: &Catalogues) -> Result<Value> {
    finish(plan(p, s, cats)?, cats, &ryu_session::job::Job::default())
}

/// The catalogues the placed parts' offers draw on (a connector claims an
/// offer by its supplier), over every design that flattens, by name.
pub fn catalogues_placed(p: &Project) -> Vec<&'static str> {
    let mut used = std::collections::BTreeSet::new();
    for design in p.conn.designs.keys() {
        let Ok(n) = crate::netlist::flatten(p, design) else {
            continue;
        };
        for (_, c, _) in crate::erc::placed_by_libcomp(p, &n) {
            for o in c
                .offers
                .iter()
                .chain(c.alternates.iter().flat_map(|a| &a.offers))
            {
                used.extend(ryueda_parts::catalogue::for_supplier(&o.supplier).map(|k| k.name));
            }
        }
    }
    used.into_iter().collect()
}

/// The distributors the placed parts' offers draw on, over every design
/// that flattens, by name.
pub fn distributors_placed(p: &Project) -> Vec<&'static ryueda_parts::distributor::Distributor> {
    let mut used: Vec<&'static ryueda_parts::distributor::Distributor> = Vec::new();
    for design in p.conn.designs.keys() {
        let Ok(n) = crate::netlist::flatten(p, design) else {
            continue;
        };
        for (_, c, _) in crate::erc::placed_by_libcomp(p, &n) {
            for o in c
                .offers
                .iter()
                .chain(c.alternates.iter().flat_map(|a| &a.offers))
            {
                for d in ryueda_parts::distributor::for_supplier(&o.supplier) {
                    if !used.iter().any(|u| u.name == d.name) {
                        used.push(d);
                    }
                }
            }
        }
    }
    used.sort_by_key(|d| d.name);
    used
}

/// `parts.sources`: every source this ryueda has, the library's count of
/// library components and each catalogue's state on this machine, with
/// the parts cache's folder (`null` where there is none).
pub fn sources(p: &Project, cats: &Catalogues) -> Result<Value> {
    let (records, faults) = library_records(p);
    let mut list = vec![json!({
        "name": Library::NAME, "kind": "files",
        "components": records.len(), "faults": faults.len(),
    })];
    for name in catalogues() {
        list.push(cats.state(name)?.0);
    }
    for d in ryueda_parts::distributor::DISTRIBUTORS {
        list.push(cats.live.state(d, cats.now));
    }
    Ok(json!({
        "sources": list,
        "libraries": libraries_state(cats),
        "max_age_s": cats.max_age,
        "cache": cats.root,
    }))
}

/// The sources a key's `<source>:` names: `library`; a catalogue or a
/// distributor, by its name or a supplier it claims (so `lcsc:` names the
/// catalogue keyed by LCSC numbers); or `mpn` for every source.
fn named(source: &str) -> Option<Vec<&'static str>> {
    match source {
        "library" => Some(vec![Library::NAME]),
        "mpn" => Some(sources_known()),
        s => {
            let found: Vec<&'static str> = ryueda_parts::catalogue::for_supplier(s)
                .map(|c| c.name)
                .chain(ryueda_parts::distributor::for_supplier(s).map(|d| d.name))
                .collect();
            (!found.is_empty()).then_some(found)
        }
    }
}

/// Every record `key` names, in source order, the warnings of catalogues
/// missing or stale, and the sources searched.
pub fn records_of(
    p: &Project,
    key: &str,
    cats: &Catalogues,
) -> Result<(Vec<Record>, Vec<Value>, Vec<&'static str>)> {
    let k = ryueda_parts::source::Key::parse(key)?;
    let names = named(&k.source).ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            format!(
                "{} isn't a source to look parts up in: library, mpn, a catalogue or a distributor ({})",
                k.source,
                catalogues()
                    .into_iter()
                    .chain(crate::distributors::names())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
        .with("param", "key")
        .with("key", key)
    })?;
    let (mut out, mut warnings) = (Vec::new(), Vec::new());
    for name in &names {
        if *name == Library::NAME {
            let want = ryueda_parts::record::squash(&k.key);
            out.extend(library_records(p).0.into_iter().filter(|r| {
                if k.is_mpn() {
                    !r.mpn.is_empty() && ryueda_parts::record::squash(&r.mpn) == want
                } else {
                    r.key == k.key
                }
            }));
            continue;
        }
        // A distributor's records as kept on this machine: calling it is
        // `parts show`'s, with the lock released.
        if let Some(d) = ryueda_parts::distributor::distributor(name) {
            if !k.is_mpn() {
                out.extend(cats.live.cached(d, &k.key, cats.now));
            }
            continue;
        }
        let (_, warn) = cats.state(name)?;
        warnings.extend(warn);
        if let Some(c) = cats.get(name)? {
            if k.is_mpn() {
                out.extend(c.by_mpn(&k.key)?);
            } else {
                out.extend(c.get(k.key.trim(), &Call::default())?);
            }
        }
    }
    Ok((out, warnings, names))
}

/// A `parts.show` worked out under the lock: the records the library,
/// catalogues and kept distributor records give, and the distributors
/// still to call.
pub struct ShowPlan {
    key: String,
    k: ryueda_parts::source::Key,
    refresh: bool,
    offline: bool,
    records: Vec<Record>,
    warnings: Vec<Value>,
    searched: Vec<&'static str>,
    live: Vec<&'static ryueda_parts::distributor::Distributor>,
}

impl ShowPlan {
    pub fn calls(&self) -> bool {
        !self.live.is_empty()
    }
}

/// `parts.show`'s work under the lock. A distributor is called when it
/// has no record kept for the key (always for `mpn:`), or with
/// `refresh`, unless `offline`.
pub fn show_plan(
    p: &Project,
    key: &str,
    refresh: bool,
    offline: bool,
    cats: &Catalogues,
) -> Result<ShowPlan> {
    let (mut records, warnings, searched) = records_of(p, key, cats)?;
    let k = ryueda_parts::source::Key::parse(key)?;
    let mut live = Vec::new();
    for name in &searched {
        let Some(d) = ryueda_parts::distributor::distributor(name) else {
            continue;
        };
        let kept = records.iter().any(|r| r.source == d.name);
        if refresh {
            records.retain(|r| r.source != d.name);
        }
        if !offline && (refresh || k.is_mpn() || !kept) {
            live.push(d);
        }
    }
    Ok(ShowPlan {
        key: key.to_owned(),
        k,
        refresh,
        offline,
        records,
        warnings,
        searched,
        live,
    })
}

/// `parts.show`'s distributors called under `job`, then the answer: the
/// records in source order, `parts_not_found` where there are none.
pub fn show_finish(
    mut pl: ShowPlan,
    cats: &Catalogues,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    let stage = pl
        .calls()
        .then(|| job.begin(ryu_session::job::Phase::Fetch, "sources", pl.live.len()));
    let call = Call {
        cancel: job.kernel_cancel(),
        deadline: None,
    };
    for d in std::mem::take(&mut pl.live) {
        if let Some(s) = &stage {
            s.step(|| d.name.to_owned())?;
        }
        let got = match cats.live.open(d) {
            Ok(Some(src)) if pl.k.is_mpn() => src.by_mpn(&pl.k.key, &call),
            Ok(Some(src)) => src.get(&pl.k.key, &call).map(|r| r.into_iter().collect()),
            Ok(None) if pl.k.is_mpn() => Ok(Vec::new()),
            Ok(None) => Err(crate::distributors::not_configured(d)),
            Err(e) => Err(e),
        };
        match got {
            Ok(rs) => {
                cats.live.keep(d, &rs);
                pl.records.extend(rs);
            }
            Err(e) => pl.warnings.push(failed(d.name, e)?),
        }
    }
    drop(stage);
    // The part number asked for before one like it, then source order, as
    // the key named them.
    let near = |r: &Record| pl.k.is_mpn() && !r.is_mpn(&pl.k.key);
    let order = |r: &Record| (near(r), pl.searched.iter().position(|n| *n == r.source));
    pl.records.sort_by_key(|r| order(r));
    if pl.records.is_empty() {
        return Err(Error::new(
            Code::PartsNotFound,
            format!("no source here has {}", pl.key),
        )
        .with("key", &pl.key)
        .with("searched", &pl.searched)
        .with("warnings", &pl.warnings));
    }
    let mut notes: Vec<Value> = Vec::new();
    for r in pl.records.iter().filter(|r| near(r)) {
        notes.push(
            json!({"source": r.source, "reason": "inexact", "key": r.key_text(),
            "message": format!("{}'s part number is {}, not {}: only its letters and digits match",
                r.key_text(), r.mpn, pl.k.key)}),
        );
    }
    for n in &pl.searched {
        if pl.refresh && catalogues().contains(n) {
            notes.push(json!({"source": n, "reason": "catalogue",
                "message": format!("{n} is a catalogue: run ryueda parts sync {n} to refresh it")}));
        }
        if pl.offline && ryueda_parts::distributor::distributor(n).is_some() {
            notes.push(json!({"source": n, "reason": "offline",
                "message": format!("{n} is called live; --offline gave only what this machine keeps")}));
        }
    }
    Ok(json!({"key": pl.key, "records": pl.records, "warnings": pl.warnings, "notes": notes}))
}

/// `parts.show` in one go.
pub fn show(
    p: &Project,
    key: &str,
    refresh: bool,
    offline: bool,
    cats: &Catalogues,
) -> Result<Value> {
    show_finish(
        show_plan(p, key, refresh, offline, cats)?,
        cats,
        &ryu_session::job::Job::default(),
    )
}

/// The sources a search without `in` asks: `parts.json`'s, else the
/// library.
fn default_sources(p: &Project) -> Vec<String> {
    let c = crate::sourcing::config(p);
    if c.sources.is_empty() {
        vec![Library::NAME.to_owned()]
    } else {
        c.sources
    }
}

/// UTC seconds now; `RYUEDA_NOW` sets it, for tests.
pub fn now() -> u64 {
    if let Some(n) = crate::rerun::now() {
        return n;
    }
    if let Some(n) = std::env::var("RYUEDA_NOW")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return n;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The parts cache's folder on this machine.
pub fn cache_root() -> Result<std::path::PathBuf> {
    Ok(ryueda_parts::cache::Cache::open()?.root().to_path_buf())
}

/// Every catalogue of parts this ryueda can sync: each parts connector's
/// name.
pub fn catalogues() -> Vec<&'static str> {
    ryueda_parts::catalogue::parts().map(|c| c.name).collect()
}

/// Every connector of libraries this ryueda can sync (`kicad`).
pub fn libraries() -> Vec<&'static str> {
    ryueda_parts::catalogue::CONNECTORS
        .iter()
        .filter(|c| c.holds == ryueda_parts::catalogue::Holds::Libraries)
        .map(|c| c.name)
        .collect()
}

/// `parts.sync` of a libraries connector (`kicad`) checked against
/// `pins` (tests give the fixture's).
pub fn sync_libraries_with(
    fetch: &dyn ryueda_parts::fetch::Fetch,
    base: &str,
    cache: &std::path::Path,
    source: &str,
    now: u64,
    pins: &[ryueda_parts::kicad::Pin],
) -> Result<Value> {
    debug_assert_eq!(source, ryueda_parts::kicad::NAME);
    let out = ryueda_parts::kicad::sync::sync_pinned(
        fetch,
        base,
        &cache.join(source),
        now,
        &Call::default(),
        &mut |_, _, _| Ok(()),
        pins,
    )?;
    let mut v = serde_json::to_value(&out).expect("a sync's answer serializes");
    v["source"] = json!(source);
    v["attribution"] = json!(ryueda_parts::kicad::ATTRIBUTION);
    Ok(v)
}

/// Each libraries connector's state here: where KiCad's libraries are
/// found (`from`: variables, install, cache), or `missing` with the sync
/// command.
pub fn libraries_state(cats: &Catalogues) -> Vec<Value> {
    libraries_state_of(cats, crate::kicadlib::Libraries::here(cats.root.as_deref()))
}

/// [`libraries_state`] of libraries already looked for.
pub fn libraries_state_of(
    cats: &Catalogues,
    found: Result<crate::kicadlib::Libraries>,
) -> Vec<Value> {
    libraries()
        .into_iter()
        .map(|name| {
            let sync = format!("ryueda parts sync {name}");
            match &found {
                Ok(l) => {
                    let mut v = json!({
                        "name": name, "kind": "libraries", "state": "synced",
                        "version": ryueda_parts::kicad::VERSION,
                        "attribution": ryueda_parts::kicad::ATTRIBUTION,
                        "sync": sync,
                    });
                    if let (Value::Object(o), Value::Object(more)) = (&mut v, l.json()) {
                        o.extend(more);
                    }
                    if l.from == crate::kicadlib::From::Cache {
                        v["fetched_at"] = json!(
                            cats.root
                                .as_ref()
                                .and_then(|r| ryueda_parts::kicad::fetched_at(&r.join(name)))
                        );
                    } else {
                        // An install is the machine's own KiCad, whatever its version.
                        v["version"] = Value::Null;
                    }
                    v
                }
                Err(_) => {
                    json!({"name": name, "kind": "libraries", "state": "missing", "sync": sync})
                }
            }
        })
        .collect()
}

/// Where connector `name` downloads from (`""` for none).
pub fn base_of(name: &str) -> String {
    ryueda_parts::catalogue::connector(name).map_or_else(String::new, |c| (c.base)())
}

/// `parts.sync` of catalogue `source` from `base` through `fetch` into the
/// parts cache at `cache`, as of `now`, under `job` (phase `fetch`, a file
/// a step). A sync stopped or failed leaves the catalogue there was.
pub fn sync_with(
    fetch: &dyn ryueda_parts::fetch::Fetch,
    base: &str,
    cache: &std::path::Path,
    source: &str,
    now: u64,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    let Some(conn) = ryueda_parts::catalogue::connector(source) else {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "{source} isn't a catalogue to sync: {}",
                catalogues()
                    .into_iter()
                    .chain(libraries())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
        .with("param", "source")
        .with("catalogues", catalogues())
        .with("libraries", libraries()));
    };
    let call = Call {
        cancel: job.kernel_cancel(),
        deadline: None,
    };
    let mut stage: Option<ryu_session::job::Stage<'_>> = None;
    let out = (conn.sync)(
        fetch,
        base,
        &cache.join(conn.name),
        now,
        &call,
        &mut |_, total, item| {
            if stage.is_none() && total > 0 {
                stage = Some(job.begin(ryu_session::job::Phase::Fetch, "files", total));
            }
            match &stage {
                Some(s) => s.step(|| item.to_owned()),
                None => job.check(),
            }
        },
    )?;
    drop(stage);
    let mut v = serde_json::to_value(&out).expect("a sync's answer serializes");
    v["source"] = json!(conn.name);
    v["attribution"] = json!(conn.attribution);
    Ok(v)
}

/// `parts.sync` from the connector's own site over HTTPS, into this
/// machine's parts cache.
pub fn sync(source: &str, job: &ryu_session::job::Job) -> Result<Value> {
    sync_with(
        &crate::net::Https::new(),
        &base_of(source),
        &cache_root()?,
        source,
        now(),
        job,
    )
}

/// `parts.refresh` of catalogues `names`: each synced again (from `base`,
/// else its own site) when missing, past `max_age` or `force`d; the rest
/// listed as fresh.
#[allow(clippy::too_many_arguments)]
pub fn refresh_these(
    names: &[&str],
    fetch: &dyn ryueda_parts::fetch::Fetch,
    base: &str,
    cache: &std::path::Path,
    now: u64,
    max_age: u64,
    force: bool,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    let cats = Catalogues::at(cache, now, max_age);
    let (mut synced, mut fresh) = (Vec::new(), Vec::new());
    for name in names {
        let (state, stale) = cats.state(name)?;
        if force || stale.is_some() {
            let from = if base.is_empty() {
                base_of(name)
            } else {
                base.to_owned()
            };
            synced.push(sync_with(fetch, &from, cache, name, now, job)?);
        } else {
            fresh.push(
                json!({"source": name, "fetched_at": state["fetched_at"], "age_s": state["age_s"]}),
            );
        }
    }
    Ok(json!({"synced": synced, "fresh": fresh, "force": force}))
}

/// `parts.refresh` of the catalogues the placed parts' offers draw on.
#[allow(clippy::too_many_arguments)]
pub fn refresh_with(
    p: &Project,
    fetch: &dyn ryueda_parts::fetch::Fetch,
    base: &str,
    cache: &std::path::Path,
    now: u64,
    max_age: u64,
    force: bool,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    refresh_these(
        &catalogues_placed(p),
        fetch,
        base,
        cache,
        now,
        max_age,
        force,
        job,
    )
}

/// `parts.refresh` on this machine: each connector from its own site.
pub fn refresh(names: &[&str], force: bool, job: &ryu_session::job::Job) -> Result<Value> {
    refresh_these(
        names,
        &crate::net::Https::new(),
        "",
        &cache_root()?,
        now(),
        max_age(),
        force,
        job,
    )
}

/// The placed parts' offers a distributor claims, each once, by
/// distributor and key: those with no record kept on this machine, or
/// every one with `force`.
pub fn offers_placed_live(
    p: &Project,
    cats: &Catalogues,
    force: bool,
) -> Vec<(&'static str, String)> {
    let mut out = std::collections::BTreeSet::new();
    for design in p.conn.designs.keys() {
        let Ok(n) = crate::netlist::flatten(p, design) else {
            continue;
        };
        for (_, c, _) in crate::erc::placed_by_libcomp(p, &n) {
            for o in c
                .offers
                .iter()
                .chain(c.alternates.iter().flat_map(|a| &a.offers))
            {
                for d in ryueda_parts::distributor::for_supplier(&o.supplier) {
                    let key = o.sku.trim().to_owned();
                    if force || cats.live.cached(d, &key, cats.now).is_none() {
                        out.insert((d.name, key));
                    }
                }
            }
        }
    }
    out.into_iter().collect()
}

/// `parts.refresh`'s distributor records: each of `wanted` fetched again
/// under `job` (phase `fetch`, a record a step) and kept. A distributor
/// with no keys is listed, not called; a key it doesn't have is `missing`;
/// a rate limit stops the refresh as `parts_rate_limited`, saying what was
/// fetched and what remains (run it again later: what was kept stays).
pub fn refresh_records(
    wanted: &[(&'static str, String)],
    cats: &Catalogues,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    let (mut fetched, mut missing, mut not_configured) = (Vec::new(), Vec::new(), Vec::new());
    let stage = (!wanted.is_empty())
        .then(|| job.begin(ryu_session::job::Phase::Fetch, "records", wanted.len()));
    let call = Call {
        cancel: job.kernel_cancel(),
        deadline: None,
    };
    let mut opened: BTreeMap<&'static str, Option<Box<dyn ryueda_parts::distributor::Live>>> =
        BTreeMap::new();
    for (i, (name, key)) in wanted.iter().enumerate() {
        if let Some(s) = &stage {
            s.step(|| format!("{name}:{key}"))?;
        }
        let d = ryueda_parts::distributor::distributor(name).expect("a distributor's name");
        if !opened.contains_key(name) {
            opened.insert(name, cats.live.open(d)?);
        }
        let Some(src) = &opened[name] else {
            if !not_configured.contains(name) {
                not_configured.push(*name);
            }
            continue;
        };
        match src.get(key, &call) {
            Ok(Some(r)) => {
                cats.live.keep(d, std::slice::from_ref(&r));
                fetched.push(json!({"source": name, "key": key}));
            }
            Ok(None) => missing.push(json!({"source": name, "key": key})),
            Err(e) if e.code == Code::PartsRateLimited => {
                let remaining: Vec<Value> = wanted[i..]
                    .iter()
                    .map(|(n, k)| json!({"source": n, "key": k}))
                    .collect();
                return Err(e.with("fetched", &fetched).with("remaining", &remaining));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(json!({"fetched": fetched, "missing": missing, "not_configured": not_configured}))
}

/// `parts.refresh`: the catalogues `names`, then the distributor records
/// `wanted`.
pub fn refresh_all(
    names: &[&str],
    wanted: &[(&'static str, String)],
    cats: &Catalogues,
    force: bool,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    let mut v = refresh(names, force, job)?;
    v["records"] = refresh_records(wanted, cats, job)?;
    Ok(v)
}

/// The KiCad model a making `libcomp.create` needs and the cache doesn't
/// keep, fetched (from `RYUEDA_KICAD_URL`, else KiCad's site) and parsed
/// as STEP before a library may take it; `None` when none is needed.
pub fn fetch_model_for(
    p: &Project,
    fields: &crate::libcmd::CompFields,
    make: &crate::libcmd::Make,
    cats: &Catalogues,
    job: &ryu_session::job::Job,
) -> Option<Result<Value>> {
    let (rel, cache) = model_to_fetch(p, fields, make, cats)?;
    Some(fetch_model(&rel, &cache, job))
}

/// The model a making `libcomp.create` would fetch, and the cache's
/// `kicad/` it goes into.
fn model_to_fetch(
    p: &Project,
    fields: &crate::libcmd::CompFields,
    make: &crate::libcmd::Make,
    cats: &Catalogues,
) -> Option<(String, std::path::PathBuf)> {
    if !make.ask.model {
        return None;
    }
    let key = fields.from.as_deref()?;
    let libs = crate::kicadlib::Libraries::here(cats.root.as_deref()).ok()?;
    let cache = libs.cache.clone()?;
    let mut r = crate::libcmd::record_from(p, key, cats).ok()?;
    if let Some(m) = &fields.mpn {
        r.mpn = m.clone();
    }
    let d = crate::partmake::decide(&r, &make.ask, &libs).ok()?;
    match d.model {
        crate::partmake::ModelPlan::Fetch(rel) => Some((rel, cache)),
        _ => None,
    }
}

fn fetch_model(rel: &str, cache: &std::path::Path, job: &ryu_session::job::Job) -> Result<Value> {
    let call = Call {
        cancel: job.kernel_cancel(),
        deadline: None,
    };
    let path = ryueda_parts::kicad::model::fetch_model(
        &crate::net::Https::new(),
        &ryueda_parts::kicad::base(),
        cache,
        rel,
        &call,
    )?;
    let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, &e))?;
    // Parsed before a library takes it; a file that doesn't is removed.
    if let Err(e) = ryu_part21::parse(&bytes) {
        let _ = std::fs::remove_file(&path);
        return Err(Error::new(
            Code::PartsSourceRefused,
            format!("{rel} doesn't parse as STEP: {e}"),
        )
        .with("source", ryueda_parts::kicad::NAME)
        .with("reason", "not_step"));
    }
    Ok(json!({"model": rel}))
}

/// The lock-free work of a long parts request, if `req` is one.
pub fn prepare(
    session: &mut crate::session::Session,
    req: &crate::proto::Request,
    job: &ryu_session::job::Job,
) -> Option<Box<dyn FnOnce() -> Result<Value> + Send>> {
    match req {
        crate::proto::Request::PartsSync { source } => {
            let (source, job) = (source.clone(), job.clone());
            Some(Box::new(move || sync(&source, &job)))
        }
        // What the placed parts draw on is found under the lock; the
        // syncs and calls run without it.
        crate::proto::Request::PartsRefresh { force } => {
            let cats = session.catalogues().ok()?;
            let names = catalogues_placed(session.project());
            let wanted = offers_placed_live(session.project(), &cats, *force);
            let (force, job) = (*force, job.clone());
            Some(Box::new(move || {
                refresh_all(&names, &wanted, &cats, force, &job)
            }))
        }
        // The library and catalogues are searched under the lock; the
        // distributors are called without it.
        crate::proto::Request::PartsSearch { search } => {
            let cats = session.catalogues().ok()?;
            let planned = match plan(session.project(), search, &cats) {
                Ok(pl) if !pl.live().is_empty() => pl,
                // Nothing to call, or a refusal: answered under the lock.
                _ => return None,
            };
            let job = job.clone();
            Some(Box::new(move || finish(planned, &cats, &job)))
        }
        // Decided under the lock; the model fetched without it.
        crate::proto::Request::LibcompCreate {
            fields,
            make: Some(m),
            ..
        } => {
            let cats = session.catalogues().ok()?;
            let (rel, cache) = model_to_fetch(session.project(), fields, m, &cats)?;
            let job = job.clone();
            Some(Box::new(move || fetch_model(&rel, &cache, &job)))
        }
        crate::proto::Request::PartsShow {
            key,
            refresh,
            offline,
        } => {
            let cats = session.catalogues().ok()?;
            let planned = match show_plan(session.project(), key, *refresh, *offline, &cats) {
                Ok(pl) if pl.calls() => pl,
                _ => return None,
            };
            let job = job.clone();
            Some(Box::new(move || show_finish(planned, &cats, &job)))
        }
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_library_component_is_a_record_of_the_library() {
        let c = crate::libcomp::tests::r_100k();
        let r = record(SELF, &crate::id::Id::parse("r_100k", "c").unwrap(), &c);
        assert_eq!(
            (r.source.as_str(), r.key.as_str(), r.component.as_deref()),
            (
                "library",
                "lib/self/libcomp/r_100k",
                Some("lib/self/libcomp/r_100k")
            )
        );
        assert_eq!(
            (r.category, r.mpn.as_str()),
            (Some(Category::Resistor), "RC0402FR-07100KL")
        );
        assert_eq!((r.stock, r.basic, r.fetched_at), (None, None, None));
        let v = serde_json::to_value(&r).unwrap();
        assert!(v.get("stock").is_none() && v.get("price_breaks").is_none());
    }

    #[test]
    fn searches_parse_their_request() {
        let r = crate::proto::Request::from_rpc(
            "parts.search",
            Some(json!({"category": "capacitor", "conditions": ["capacitance=100nF"], "in": ["library"], "limit": 5})),
        )
        .unwrap();
        let crate::proto::Request::PartsSearch { search } = r else {
            panic!("parts.search")
        };
        assert_eq!(search.sources, ["library"]);
        assert_eq!(search.limit, Some(5));
        let e = crate::proto::Request::from_rpc("parts.search", Some(json!({"colour": "red"})))
            .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
    }

    #[test]
    fn a_sync_fills_the_catalogue_and_reports_its_progress() {
        let dir = tempfile::tempdir().unwrap();
        let fake = ryueda_parts::jlc::testing::fake("2026-11-06T11:33:30+00:00");
        let base = ryueda_parts::jlc::testing::BASE;
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let job = ryu_session::job::Job::new("t", "agent", "parts.sync", Default::default())
            .with_line(Box::new(move |v: &Value| {
                let _ = tx.lock().unwrap().send(v.clone());
            }))
            .unthrottled();
        let v = sync_with(&fake, base, dir.path(), "jlc", 5_000, &job).unwrap();
        assert_eq!(
            (
                v["source"].as_str(),
                v["parts"].as_u64(),
                v["files"].as_u64()
            ),
            (Some("jlc"), Some(5), Some(5))
        );
        assert_eq!(v["attribution"], ryueda_parts::jlc::ATTRIBUTION);
        assert_eq!(v["fetched_at"], 5_000);
        assert!(dir.path().join("jlc/current/meta.json").exists());
        let lines: Vec<Value> = rx.try_iter().collect();
        assert!(
            lines.iter().any(|l| {
                let t = l.to_string();
                t.contains("\"fetch\"") && t.contains("\"files\"")
            }),
            "{lines:?}"
        );
        let e = sync_with(&fake, base, dir.path(), "library", 5_000, &job).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        let stop = ryu_session::job::Job::cancelled_at(1);
        let e = sync_with(&fake, base, dir.path(), "jlc", 6_000, &stop).unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        let root = dir.path().join("jlc");
        assert_eq!(
            ryueda_parts::jlc::index::read(&root)
                .unwrap()
                .unwrap()
                .meta
                .fetched_at,
            5_000
        );
    }

    /// A catalogue synced from the fixture site into `dir`, at 5,000.
    #[test]
    fn kicad_is_synced_and_listed_as_libraries() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, pins) = ryueda_parts::kicad::testing::site();
        let v = sync_libraries_with(
            &fake,
            ryueda_parts::kicad::testing::BASE,
            dir.path(),
            "kicad",
            11,
            &pins,
        )
        .unwrap();
        assert_eq!(
            (v["source"].as_str(), v["files"].as_u64()),
            (Some("kicad"), Some(2))
        );
        let cats = Catalogues::at(dir.path(), 12, MAX_AGE);
        let cache = dir.path().join("kicad");
        let found = crate::kicadlib::Libraries::find(&|_: &str| None, &[], Some(&cache));
        let l = libraries_state_of(&cats, found);
        assert_eq!(l[0]["name"], "kicad");
        assert_eq!(l[0]["state"], "synced");
        assert_eq!(l[0]["from"], "cache");
        assert_eq!(l[0]["version"], "9.0.9");
        assert_eq!(l[0]["fetched_at"], 11);
        let none = crate::kicadlib::Libraries::find(&|_: &str| None, &[], None);
        assert_eq!(libraries_state_of(&cats, none)[0]["state"], "missing");
        // Not a source of parts: no search or lookup names it.
        assert!(!sources_known().contains(&"kicad"));
    }

    pub(crate) fn synced(dir: &std::path::Path) {
        let fake = ryueda_parts::jlc::testing::fake("2026-11-06T11:33:30+00:00");
        sync_with(
            &fake,
            ryueda_parts::jlc::testing::BASE,
            dir,
            "jlc",
            5_000,
            &Default::default(),
        )
        .unwrap();
    }

    #[test]
    fn searches_take_the_catalogue_after_the_library_and_say_how_old_it_is() {
        let dir = tempfile::tempdir().unwrap();
        synced(dir.path());
        let (_p, p) = crate::netlist::tests::project(&[]);
        let fresh = Catalogues::at(dir.path(), 5_100, MAX_AGE);
        let s = Search {
            category: Some("capacitor".into()),
            conditions: vec!["capacitance=100nF".into()],
            sources: vec!["jlc".into(), "library".into()],
            stock: Some(10),
            ..Default::default()
        };
        let v = search(&p, &s, &fresh).unwrap();
        assert_eq!(
            v["query"]["in"],
            json!(["library", "jlc"]),
            "the library first"
        );
        assert_eq!(v["results"][0]["key"], "C1525");
        assert_eq!(
            v["results"][0]["attribution"],
            ryueda_parts::jlc::ATTRIBUTION
        );
        assert_eq!(v["sources"][0]["name"], "library");
        assert_eq!(v["sources"][1]["fetched_at"], 5_000);
        assert!(v["warnings"].as_array().unwrap().is_empty());
        let old = Catalogues::at(dir.path(), 5_000 + MAX_AGE + 1, MAX_AGE);
        let w = &search(&p, &s, &old).unwrap()["warnings"][0];
        assert_eq!(
            (w["code"].as_str(), w["reason"].as_str()),
            (Some("parts_cache_stale"), Some("old"))
        );
        let none = Catalogues::at(&dir.path().join("empty"), 5_000, MAX_AGE);
        let v = search(&p, &s, &none).unwrap();
        assert_eq!(v["warnings"][0]["reason"], "missing");
        assert_eq!(v["warnings"][0]["command"], "ryueda parts sync jlc");
        assert!(
            v["results"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["source"] == "library")
        );
        let e = search(
            &p,
            &Search {
                sources: vec!["acme".into()],
                ..Default::default()
            },
            &fresh,
        )
        .unwrap_err();
        assert_eq!(e.details["sources"], json!(["library", "jlc", "digikey"]));
        // The library alone, as 6.A searched: no catalogue read, no warning.
        let v = search(&p, &Search::default(), &Catalogues::default()).unwrap();
        assert!(v["warnings"].as_array().unwrap().is_empty());
        // A new sync is seen by a refreshed copy.
        let kept = fresh.clone();
        assert!(kept.get("jlc").unwrap().is_some());
        sync_with(
            &ryueda_parts::jlc::testing::fake("x"),
            ryueda_parts::jlc::testing::BASE,
            dir.path(),
            "jlc",
            7_000,
            &Default::default(),
        )
        .unwrap();
        let again = kept.refreshed(7_001);
        assert_eq!(again.state("jlc").unwrap().0["fetched_at"], 7_000);
    }

    #[test]
    fn sources_say_what_this_machine_has() {
        let dir = tempfile::tempdir().unwrap();
        let (_p, p) = crate::netlist::tests::project(&[]);
        let v = sources(&p, &Catalogues::at(dir.path(), 9, MAX_AGE)).unwrap();
        assert_eq!(v["sources"][0]["name"], "library");
        assert!(v["sources"][0]["components"].as_u64().unwrap() > 0);
        assert_eq!(
            (
                v["sources"][1]["name"].as_str(),
                v["sources"][1]["state"].as_str()
            ),
            (Some("jlc"), Some("missing"))
        );
        assert_eq!(v["max_age_s"], MAX_AGE);
        synced(dir.path());
        let v = sources(&p, &Catalogues::at(dir.path(), 5_009, MAX_AGE)).unwrap();
        assert_eq!(
            (
                v["sources"][1]["parts"].as_u64(),
                v["sources"][1]["age_s"].as_u64()
            ),
            (Some(5), Some(9))
        );
    }

    /// #1902: sources compare part numbers by letters and digits; an
    /// exact one comes first and the others are said.
    #[test]
    fn an_exact_part_number_comes_first_and_an_inexact_one_is_said() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("jlc");
        let (_p, p) = crate::netlist::tests::project(&[]);
        let ask = || {
            let cats = Catalogues::at(dir.path(), 5_000, MAX_AGE);
            show(&p, "mpn:2.54-1*2P针", false, true, &cats).unwrap()
        };
        let inexact = |v: &Value| -> Vec<Value> {
            v["notes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["reason"] == "inexact")
                .cloned()
                .collect()
        };
        let female = ("C49661", "2.54-1*2P母", 5, false);
        ryueda_parts::jlc::testing::catalogue_of(&root, &[female], 5_000);
        let v = ask();
        assert_eq!(inexact(&v).len(), 1, "{v}");
        let m = inexact(&v)[0]["message"].as_str().unwrap().to_owned();
        assert!(
            m.contains("2.54-1*2P母") && m.contains("2.54-1*2P针"),
            "{m}"
        );
        let male = ("C49662", "2.54-1*2P针", 5, false);
        ryueda_parts::jlc::testing::catalogue_of(&root, &[female, male], 5_000);
        let v = ask();
        assert_eq!(v["records"][0]["key"], "C49662", "{v}");
        assert_eq!(inexact(&v)[0]["key"], "lcsc:C49661");
        // Case and outer spaces are nothing.
        synced(dir.path());
        let cats = Catalogues::at(dir.path(), 5_000, MAX_AGE);
        let v = show(&p, "mpn:cl05b104ko5nnnc", false, true, &cats).unwrap();
        assert!(inexact(&v).is_empty(), "{v}");
    }

    #[test]
    fn a_part_is_shown_by_key_or_part_number() {
        let dir = tempfile::tempdir().unwrap();
        synced(dir.path());
        let cats = Catalogues::at(dir.path(), 5_000, MAX_AGE);
        let (_p, p) = crate::netlist::tests::project(&[]);
        for key in ["lcsc:C1525", "jlc:C1525", "mpn:cl05b104ko5nnnc"] {
            let v = show(&p, key, false, false, &cats).unwrap();
            assert_eq!(v["records"][0]["mpn"], "CL05B104KO5NNNC", "{key}");
            assert_eq!(
                v["records"][0]["attribution"],
                ryueda_parts::jlc::ATTRIBUTION
            );
        }
        let e = show(&p, "lcsc:C9", false, false, &cats).unwrap_err();
        assert_eq!(
            (e.code, &e.details["searched"]),
            (Code::PartsNotFound, &json!(["jlc"]))
        );
        assert_eq!(
            show(&p, "acme:1-ND", false, false, &cats).unwrap_err().code,
            Code::InvalidParam
        );
        // A distributor with no keys here: not found, saying why.
        let e = show(&p, "digikey:1-ND", false, false, &cats).unwrap_err();
        assert_eq!(
            (e.code, &e.details["warnings"][0]["details"]["reason"]),
            (Code::PartsNotFound, &json!("not_configured"))
        );
        assert_eq!(
            show(&p, "C1525", false, false, &cats).unwrap_err().code,
            Code::InvalidParam
        );
        let v = show(&p, "lcsc:C1525", true, false, &cats).unwrap();
        assert_eq!(
            v["notes"][0]["reason"], "catalogue",
            "a catalogue refreshes by parts sync"
        );
        let none = Catalogues::at(&dir.path().join("x"), 5_000, MAX_AGE);
        let e = show(&p, "lcsc:C1525", false, false, &none).unwrap_err();
        assert_eq!(e.details["warnings"][0]["reason"], "missing");
        // The library by its key, and by a part number it names.
        let lib = library_records(&p).0;
        let first = lib
            .iter()
            .find(|r| !r.mpn.is_empty())
            .expect("a library component with a part number");
        let v = show(&p, &format!("library:{}", first.key), false, false, &cats).unwrap();
        assert_eq!(v["records"][0]["key"], first.key);
        let v = show(&p, &format!("mpn:{}", first.mpn), false, false, &cats).unwrap();
        assert_eq!(v["records"][0]["source"], "library");
    }

    #[test]
    fn refresh_syncs_only_what_the_placed_parts_need() {
        // The test library's r_100k, placed, has an LCSC offer.
        let (_d, p) = crate::netlist::tests::project(&[]);
        assert_eq!(catalogues_placed(&p), ["jlc"]);
        let cache = tempfile::tempdir().unwrap();
        let fake = ryueda_parts::jlc::testing::fake("2026-11-06T11:33:30+00:00");
        let base = ryueda_parts::jlc::testing::BASE;
        let job = ryu_session::job::Job::default();
        let v = refresh_with(&p, &fake, base, cache.path(), 5_000, MAX_AGE, false, &job).unwrap();
        assert_eq!(v["synced"][0]["source"], "jlc", "missing: synced");
        let v = refresh_with(&p, &fake, base, cache.path(), 5_100, MAX_AGE, false, &job).unwrap();
        assert_eq!(
            (
                v["synced"].as_array().unwrap().len(),
                v["fresh"][0]["source"].as_str()
            ),
            (0, Some("jlc"))
        );
        let v = refresh_with(
            &p,
            &fake,
            base,
            cache.path(),
            5_000 + MAX_AGE + 1,
            MAX_AGE,
            false,
            &job,
        )
        .unwrap();
        assert_eq!(
            v["synced"][0]["fetched_at"],
            5_000 + MAX_AGE + 1,
            "old: synced"
        );
        let v = refresh_with(
            &p,
            &fake,
            base,
            cache.path(),
            9_999_999,
            MAX_AGE,
            true,
            &job,
        )
        .unwrap();
        assert_eq!(v["synced"][0]["fetched_at"], 9_999_999, "--force");
        let bare_r = json!({"kind": "ryueda.libcomp", "format": 1, "symbol": {"id": "r"}, "prefix": "R",
                            "footprints": [{"footprint": {"id": "r_0402_1005metric"}}]});
        let (_e, bare) =
            crate::netlist::tests::project(&[("library/components/r_100k.json", bare_r)]);
        let v = refresh_with(&bare, &fake, base, cache.path(), 9_000, MAX_AGE, true, &job).unwrap();
        assert_eq!(
            v["synced"],
            json!([]),
            "nothing placed draws on a catalogue"
        );
    }

    /// A project, distributors over a fake DigiKey with keys, and the
    /// catalogues the search reads (none synced), at 1,000.
    fn live() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        std::sync::Arc<ryueda_parts::fetch::Fake>,
        Catalogues,
    ) {
        let (cfg, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        crate::distributors::tests::logged_in(cfg.path());
        let fake = std::sync::Arc::new(ryueda_parts::digikey::testing::fake());
        let ds = crate::distributors::tests::fake(cfg.path(), cache.path(), fake.clone(), 1_000);
        let cats = Catalogues::at(cache.path(), 1_000, MAX_AGE).with_live(ds);
        (cfg, cache, fake, cats)
    }

    #[test]
    fn a_distributor_is_searched_live_and_its_records_kept() {
        let (_c, _k, fake, cats) = live();
        let (_p, p) = crate::netlist::tests::project(&[]);
        let s = Search {
            category: Some("capacitor".into()),
            conditions: vec!["capacitance=100nF".into(), "voltage_rating>=10V".into()],
            sources: vec!["digikey".into(), "library".into()],
            ..Default::default()
        };
        let v = search(&p, &s, &cats).unwrap();
        assert_eq!(v["query"]["in"], json!(["library", "digikey"]));
        let dk: Vec<&Value> = v["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["source"] == "digikey")
            .collect();
        assert_eq!(dk.len(), 1);
        assert_eq!(
            (dk[0]["key"].as_str(), dk[0]["attribution"].as_str()),
            (Some("1276-1001-1-ND"), Some("Data from DigiKey"))
        );
        assert_eq!(v["sources"][1]["state"], "configured");
        // Kept: a show needs no call.
        let calls = fake.sent().len();
        let v = show(&p, "digikey:1276-1001-1-ND", false, false, &cats).unwrap();
        assert_eq!(v["records"][0]["mpn"], "CL05B104KO5NNNC");
        assert_eq!(fake.sent().len(), calls);
        // Offline: left out, with a note.
        let v = search(
            &p,
            &Search {
                offline: true,
                ..s.clone()
            },
            &cats,
        )
        .unwrap();
        assert!(
            v["results"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["source"] != "digikey")
        );
        assert_eq!(v["notes"][0]["reason"], "offline");
        assert_eq!(fake.sent().len(), calls);
        // No keys: a warning, and the library still answers.
        let none = Catalogues::at(_k.path(), 1_000, MAX_AGE);
        let v = search(&p, &s, &none).unwrap();
        assert_eq!(
            (
                v["warnings"][0]["code"].as_str(),
                v["warnings"][0]["details"]["reason"].as_str()
            ),
            (Some("parts_source_refused"), Some("not_configured"))
        );
        // DigiKey down: a warning naming it.
        fake.set(
            ryueda_parts::fetch::Method::Post,
            &ryueda_parts::digikey::testing::keyword_url(),
            ryueda_parts::fetch::Response::new(503, ""),
        );
        let v = search(
            &p,
            &Search {
                category: Some("resistor".into()),
                ..s
            },
            &cats,
        )
        .unwrap();
        assert_eq!(
            (
                v["warnings"][0]["code"].as_str(),
                v["warnings"][0]["source"].as_str()
            ),
            (Some("parts_source_unreachable"), Some("digikey"))
        );
    }

    #[test]
    fn a_distributors_part_is_shown_kept_and_shown_again_on_refresh() {
        let (_c, _k, fake, cats) = live();
        let (_p, p) = crate::netlist::tests::project(&[]);
        let calls = |f: &ryueda_parts::fetch::Fake| {
            f.sent()
                .iter()
                .filter(|r| r.url.contains("productdetails"))
                .count()
        };
        let v = show(&p, "digikey:296-1234-1-ND", false, false, &cats).unwrap();
        assert_eq!(
            (v["records"][0]["lifecycle"].as_str(), calls(&fake)),
            (Some("not_recommended"), 1)
        );
        show(&p, "digikey:296-1234-1-ND", false, false, &cats).unwrap();
        assert_eq!(calls(&fake), 1, "kept a day");
        show(&p, "digikey:296-1234-1-ND", true, false, &cats).unwrap();
        assert_eq!(calls(&fake), 2, "refresh calls again");
        // Offline: what is kept, with a note.
        let v = show(&p, "digikey:296-1234-1-ND", true, true, &cats).unwrap_err();
        assert_eq!(
            v.code,
            Code::PartsNotFound,
            "refresh offline drops the kept record and calls nothing"
        );
        let v = show(&p, "digikey:296-1234-1-ND", false, true, &cats).unwrap();
        assert_eq!(v["notes"][0]["reason"], "offline");
        // A part number asks DigiKey live.
        let v = show(&p, "mpn:CL05B104KO5NNNC", false, false, &cats).unwrap();
        assert!(
            v["records"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["source"] == "digikey")
        );
        assert!(show(&p, "digikey:nothing-ND", false, false, &cats).is_err());
    }

    #[test]
    fn a_refresh_fetches_each_placed_offers_record_and_stops_at_a_limit() {
        let (_c, _k, fake, cats) = live();
        let wanted = vec![
            ("digikey", "1276-1001-1-ND".to_owned()),
            ("digikey", "gone-ND".to_owned()),
        ];
        let job = ryu_session::job::Job::default();
        let v = refresh_records(&wanted, &cats, &job).unwrap();
        assert_eq!(
            v["fetched"],
            json!([{"source": "digikey", "key": "1276-1001-1-ND"}])
        );
        assert_eq!(
            v["missing"],
            json!([{"source": "digikey", "key": "gone-ND"}])
        );
        let dk = ryueda_parts::distributor::distributor("digikey").unwrap();
        assert!(cats.live.cached(dk, "1276-1001-1-ND", 1_000).is_some());
        // DigiKey says to wait: what was fetched and what remains.
        fake.set(
            ryueda_parts::fetch::Method::Get,
            &ryueda_parts::digikey::testing::details_url("gone-ND"),
            ryueda_parts::fetch::Response::new(429, "").with_header("Retry-After", "9"),
        );
        let e = refresh_records(&wanted, &cats, &job).unwrap_err();
        assert_eq!(e.code, Code::PartsRateLimited);
        assert_eq!(e.details["fetched"][0]["key"], "1276-1001-1-ND");
        assert_eq!(
            e.details["remaining"],
            json!([{"source": "digikey", "key": "gone-ND"}])
        );
        // No keys: listed, not called.
        let none = Catalogues::at(_k.path(), 1_000, MAX_AGE);
        assert_eq!(
            refresh_records(&wanted, &none, &job).unwrap()["not_configured"],
            json!(["digikey"])
        );
    }
}
