//! `index` (design 938): the whole catalogue as JSON lines, for a tool
//! that lists, searches and walks it elsewhere (the hosted service's
//! item index). A header line, one line per item in ID order, then one
//! line of the faults that name no item. It goes to a file so neither
//! side holds 100,000 items as one value.

use crate::Plm;
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::load::Catalogue;
use crate::reps::{At, Reps};
use crate::session::Session;
use crate::source::Source;
use ryupdm::history::Releases;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

pub const KIND: &str = "ryuplm.index";

/// What an index is rendered from.
pub struct Parts<'a> {
    pub cat: &'a Catalogue,
    /// The catalogue's files at the revision indexed.
    pub src: &'a dyn Source,
    pub releases: &'a Releases,
    pub has_repo: bool,
    /// Every finding: the files' own, links, joined BOMs.
    pub faults: &'a [Fault],
    /// The revision as asked (`working` for the working files).
    pub rev: &'a str,
    pub commit: Option<&'a str>,
    /// The rollup, when the catalogue declares regulations (design
    /// 1028): each line's `compliance` is then its standing, and the
    /// declarations as written are under `declared`.
    pub rollup: Option<&'a crate::rollup::Rollup>,
    /// When costs are in use (design 1028): each item's `cost` as the
    /// index gives it, `{recorded?, unit_cost?, rolled?}`.
    pub costs: Option<&'a BTreeMap<Id, Value>>,
    /// When costs are in use: each item's lines' costs, in the order of
    /// its joined lines (`costing::LineCost::put`'s fields).
    pub line_costs: Option<&'a BTreeMap<Id, Vec<Value>>>,
}

/// How much was written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Written {
    pub items: usize,
    pub lines: usize,
    pub bytes: usize,
}

fn put(out: &mut dyn Write, v: &Value, n: &mut Written) -> std::io::Result<()> {
    let s = serde_json::to_string(v).expect("JSON values always serialize");
    out.write_all(s.as_bytes())?;
    out.write_all(b"\n")?;
    n.bytes += s.len() + 1;
    Ok(())
}

/// Writes the index of `p` to `out`.
///
/// - Header: `{schema, kind, project, rev, commit, items, classes,
///   schemes}`.
/// - Each item: `id`, the item's fields as its file has them (`number`,
///   `previous_numbers`, `name`, `description`, `class`, `unit`,
///   `make_buy`, `properties`, `aml`, `documents`), `links` (`{product,
///   project, part, resolved, why?}`), `lines` (the joined BOM at depth
///   1 as `bom show` gives a line, plus `child`, the child item as
///   `<catalogue>:<item>` whichever catalogue holds it), `state`,
///   `labels` (its release records as `release list` gives them), and
///   its `errors` and `warnings` counted, with `findings`, only when
///   there are any: each `bom_unread` and `bom_uncounted` as `check`
///   gives it, so a reader can say what the lines are missing (#2550).
///   They stay counted; `schema` stays 1.
/// - Last: `{faults}`, those naming no item.
pub fn render(
    p: &Parts,
    reps: &mut dyn Reps,
    at: &At,
    out: &mut dyn Write,
) -> std::io::Result<Written> {
    let cat = p.cat;
    let mut n = Written::default();
    let config = ryupdm::config::Config::read_in(p.src, crate::catalogue::NAME).ok();
    let classes: BTreeMap<&String, Value> = cat
        .manifest
        .classes
        .iter()
        .map(|(name, c)| {
            (
                name,
                match &c.properties {
                    Some(list) => json!({"properties": list}),
                    None => json!({}),
                },
            )
        })
        .collect();
    let mut header = json!({
        "schema": crate::OUTPUT_SCHEMA,
        "kind": KIND,
        "project": cat.manifest.project,
        "rev": p.rev,
        "commit": p.commit,
        "items": cat.items.len(),
        "classes": classes,
        "schemes": config.iter().flat_map(|c| c.schemes.iter()).map(|s| s.to_json()).collect::<Vec<_>>(),
    });
    // Only when regulations are declared, so an index without them is
    // byte for byte as before.
    if let Some(r) = cat.manifest.compliance.to_json().get("regulations") {
        header["regulations"] = r.clone();
        header["warn_days"] = json!(cat.manifest.compliance.warn_days());
    }
    if let Some(c) = &cat.manifest.cost.currency {
        header["currency"] = json!(c);
    }
    put(out, &header, &mut n)?;
    // Faults by the item they name: counts, and why a link didn't resolve.
    let mut counts: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    let mut unresolved: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    let mut short: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    let mut loose = Vec::new();
    for f in p.faults {
        let Some(item) = f.error.details["item"].as_str() else {
            loose.push(f.to_json());
            continue;
        };
        let c = counts.entry(item).or_default();
        if f.is_error() {
            c.0 += 1;
        } else {
            c.1 += 1;
        }
        if matches!(f.error.code, Code::BomUnread | Code::BomUncounted) {
            short.entry(item).or_default().push(f.to_json());
        }
        if f.error.code == Code::ItemLinkUnresolved
            && let Some(product) = f.error.details["product"].as_str()
        {
            unresolved
                .entry((item, product))
                .or_insert(f.error.message.as_str());
        }
    }
    let states = ryupdm::state::derive_all_for::<Plm>(p.src, p.releases);
    let mut labels: BTreeMap<Id, Vec<Value>> = BTreeMap::new();
    if let Ok(records) = ryupdm::record::Records::read_in(p.src, crate::catalogue::NAME) {
        for e in &records.entries {
            labels
                .entry(e.part.clone())
                .or_default()
                .push(ryupdm::release::listed(e, p.releases, p.has_repo));
        }
    }
    let linked = crate::links::linked(cat);
    let own = &cat.manifest.project;
    for (id, item) in &cat.items {
        let mut v = item.to_json();
        let o = v.as_object_mut().expect("an item is an object");
        for k in ["format", "kind", "bom", "links", "source", "extra"] {
            o.remove(k);
        }
        o.insert("id".into(), json!(id));
        if let Some(r) = p.rollup {
            if let Some(d) = o.remove("compliance") {
                o.insert("declared".into(), d);
            }
            let mut c = serde_json::Map::new();
            for (i, k) in r.regulations.iter().enumerate() {
                let s = r.standing(id, i);
                let mut x =
                    json!({"effective": s.effective.as_str(), "unknown": s.causes.len() + s.more});
                if let Some(v) = s.own {
                    x["own"] = json!(v.as_str());
                }
                if let Some(v) = s.supplied {
                    x["supplied"] = json!(v.as_str());
                }
                if let Some(v) = s.rolled {
                    x["rolled"] = json!(v.as_str());
                }
                // Why it is unknown, at most `rollup::CAUSES`, then how
                // many more (ryuplm 7.D: the hosted item page links them).
                if !s.causes.is_empty() {
                    x["causes"] = s
                        .causes
                        .iter()
                        .map(|c| json!({"child": c.child, "why": c.why.as_str()}))
                        .collect();
                    if s.more > 0 {
                        x["more"] = json!(s.more);
                    }
                }
                c.insert(k.clone(), x);
            }
            o.insert("compliance".into(), Value::Object(c));
        }
        if let Some(cm) = p.costs {
            o.remove("cost");
            if let Some(c) = cm.get(id) {
                o.insert("cost".into(), c.clone());
            }
        }
        let links: Vec<Value> = item
            .links
            .iter()
            .map(|l| {
                let mut x = json!({"product": l.product, "project": l.project, "part": l.part});
                match unresolved.get(&(id.as_str(), l.product.as_str())) {
                    Some(why) => {
                        x["resolved"] = json!(false);
                        x["why"] = json!(why);
                    }
                    None => x["resolved"] = json!(true),
                }
                x
            })
            .collect();
        o.insert("links".into(), json!(links));
        let (joined, _) = crate::bom::of(cat, &linked, id, reps, at);
        let priced = p.line_costs.and_then(|m| m.get(id));
        let lines: Vec<Value> = joined
            .iter()
            .enumerate()
            .map(|(n, j)| {
                let mut x = crate::bom::line_json(cat, j);
                // The walk reads the same lines in the same order
                // (`bom::tree`), so the n-th cost is this line's.
                if let Some(c) = priced.and_then(|v| v.get(n)).and_then(Value::as_object) {
                    for (k, v) in c {
                        x[k.as_str()] = v.clone();
                    }
                }
                if let Some(r) = &j.item {
                    x["child"] = json!(format!(
                        "{}:{}",
                        r.catalogue.as_ref().unwrap_or(own),
                        r.item
                    ));
                }
                x
            })
            .collect();
        n.lines += lines.len();
        o.insert("lines".into(), json!(lines));
        o.insert(
            "state".into(),
            states.get(id).map_or(Value::Null, |s| s.to_json()),
        );
        o.insert(
            "labels".into(),
            json!(labels.remove(id).unwrap_or_default()),
        );
        let (errors, warnings) = counts.get(id.as_str()).copied().unwrap_or((0, 0));
        o.insert("errors".into(), json!(errors));
        o.insert("warnings".into(), json!(warnings));
        if let Some(f) = short.remove(id.as_str()) {
            o.insert("findings".into(), json!(f));
        }
        let ecos = crate::items::ecos_of(cat, id);
        if !ecos.is_empty() {
            o.insert("ecos".into(), json!(ecos));
        }
        put(out, &v, &mut n)?;
        n.items += 1;
    }
    put(out, &json!({"faults": loose}), &mut n)?;
    Ok(n)
}

/// `index`: writes the index of the catalogue at `rev` (the working files
/// by default) to the file `out`, an absolute path, and answers
/// `{schema, out, project, rev, commit, items, lines, bytes}`. Faults are
/// `check`'s, read at that revision; representations are looked for as
/// `check` does (`within`, `pdm.dependents`).
pub fn write(
    session: &mut Session,
    out: &str,
    rev: Option<&str>,
    within: &[String],
) -> Result<Value> {
    let path = Path::new(out);
    if !path.is_absolute() {
        return Err(Error::new(
            Code::InvalidParam,
            format!("--out {out:?} must be an absolute path"),
        )
        .with("param", "out"));
    }
    let working = session.files();
    let old: BTreeMap<String, Vec<u8>>;
    let (cat, at, src): (Catalogue, At, &dyn Source) = match rev {
        None => (
            session.catalogue().clone(),
            At::Working,
            &*working as &dyn Source,
        ),
        Some(r) => {
            let commit = crate::release::commit_of(session, r, None)?;
            let (repo, _) = crate::release::history(session)?;
            old = ryupdm::history::files_for::<Plm>(repo.gix(), &commit, repo.prefix())?;
            (
                Catalogue::load(&old)?,
                At::Commit(commit),
                &old as &dyn Source,
            )
        }
    };
    let (has_repo, releases) = match crate::release::history(session) {
        Ok((_, r)) => (true, r),
        Err(e) if e.code == Code::NotAGitRepo => (false, Releases::default()),
        Err(e) => return Err(e),
    };
    let cx = crate::judge::Context {
        elsewhere: crate::check::elsewhere(within),
        here: Some(session.root().to_path_buf()),
    };
    let mut faults = crate::judge::all(src, &cat, &cx);
    let mut reps = crate::bom::disk(session, within);
    let index = reps.index.clone();
    let others = crate::numbers::others(session.root(), &cx.elsewhere);
    faults.extend(crate::bom::findings(&cat, &index, &mut reps, &others, &at));
    let rolled = (!cat.manifest.compliance.regulations.is_empty()).then(|| {
        let world = crate::rollup::World::load(&cat, &others);
        crate::rollup::of(&world, &mut reps, &at)
    });
    if let Some(r) = &rolled {
        faults.extend(crate::rollup::findings(&cat, r));
    }
    type Costs = (BTreeMap<Id, Value>, BTreeMap<Id, Vec<Value>>);
    let costs: Option<Costs> = crate::costing::in_use(&cat).then(|| {
        let world = crate::rollup::World::load(&cat, &others);
        let mut walk = crate::costing::Walk::new(&world, true);
        let mut out = BTreeMap::new();
        let mut lines_out = BTreeMap::new();
        for (id, item) in &cat.items {
            let mut v = json!({});
            if let Some(c) = &item.cost {
                v["recorded"] = c.to_json();
                if let Some(u) = crate::cost::unit_json(c, &cat) {
                    v["unit_cost"] = u;
                }
            }
            if !item.bom.is_empty() || !item.links.is_empty() {
                let key = (cat.manifest.project.clone(), id.clone());
                let (lc, s) = walk.bom(&key, &mut reps, &at);
                if walk.has_lines(&key) {
                    v["rolled"] = s.to_json();
                    lines_out.insert(
                        id.clone(),
                        lc.iter()
                            .map(|c| {
                                let mut x = json!({});
                                c.put(&mut x);
                                x
                            })
                            .collect(),
                    );
                }
            }
            if v.as_object().is_some_and(|o| !o.is_empty()) {
                out.insert(id.clone(), v);
            }
        }
        (out, lines_out)
    });
    let commit = match &at {
        At::Commit(c) => Some(c.clone()),
        At::Working => None,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, &e))?;
    }
    let file = std::fs::File::create(path).map_err(|e| Error::io(path, &e))?;
    let mut w = std::io::BufWriter::with_capacity(1 << 20, file);
    let n = render(
        &Parts {
            cat: &cat,
            src,
            releases: &releases,
            has_repo,
            faults: &faults,
            rev: rev.unwrap_or("working"),
            commit: commit.as_deref(),
            rollup: rolled.as_ref(),
            costs: costs.as_ref().map(|c| &c.0),
            line_costs: costs.as_ref().map(|c| &c.1),
        },
        &mut reps,
        &at,
        &mut w,
    )
    .and_then(|n| w.flush().map(|()| n))
    .map_err(|e| Error::io(path, &e))?;
    Ok(json!({
        "schema": crate::OUTPUT_SCHEMA,
        "out": out,
        "project": cat.manifest.project,
        "rev": rev.unwrap_or("working"),
        "commit": commit,
        "items": n.items,
        "lines": n.lines,
        "bytes": n.bytes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue};
    use serde_json::{Value, json};

    #[test]
    fn index_lines_carry_costs_when_costs_are_in_use() {
        let (_d, root) = catalogue();
        for n in ["KIT", "SCREW"] {
            crate::server::tests::create(&root, n);
        }
        ask(
            &root,
            Request::BomAdd {
                item: "KIT".into(),
                fields: crate::bom::LineFields {
                    child: Some("SCREW".into()),
                    quantity: Some("4".into()),
                    ..Default::default()
                },
                expected_revision: None,
            },
        )
        .unwrap();
        let outdir = tempfile::tempdir().unwrap();
        let out = outdir.path().join("plain.jsonl");
        let index = |out: &std::path::Path| -> Vec<Value> {
            ask(
                &root,
                Request::Index {
                    out: out.display().to_string(),
                    rev: None,
                    within: vec![],
                },
            )
            .unwrap();
            std::fs::read_to_string(out)
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        };
        let plain = index(&out);
        assert!(
            plain
                .iter()
                .all(|l| l.get("cost").is_none() && l.get("currency").is_none()),
            "no costs, no fields"
        );
        assert!(
            plain
                .iter()
                .flat_map(|l| l["lines"].as_array().into_iter().flatten())
                .all(|b| b.get("no_cost").is_none() && b.get("unit_cost").is_none()),
            "no costs, no line costs"
        );
        ask(
            &root,
            crate::costing::tests::set(&["SCREW"], "12.50", Some("USD"), Some("100")),
        )
        .unwrap();
        let lines = index(&outdir.path().join("priced.jsonl"));
        let by = |n: &str| lines.iter().find(|l| l["number"] == n).unwrap().clone();
        assert_eq!(by("SCREW")["cost"]["recorded"]["amount"], "12.50");
        assert_eq!(
            by("SCREW")["cost"]["unit_cost"],
            json!({"amount": "0.125", "currency": "USD"})
        );
        assert_eq!(
            by("KIT")["cost"],
            json!({"rolled": {"currencies": {"USD": "0.5"}, "no_cost": 0}})
        );
        // Each line's cost, as `bom show --cost --rolled` gives it.
        let kit_line = &by("KIT")["lines"][0];
        assert_eq!(
            (
                kit_line["unit_cost"].clone(),
                kit_line["extended"].clone(),
                kit_line["currency"].clone()
            ),
            (json!("0.125"), json!("0.5"), json!("USD"))
        );
    }

    #[test]
    fn index_lines_carry_compliance() {
        let (_d, root) = crate::complying::tests::declared();
        ask(
            &root,
            Request::ComplianceDeclare {
                items: vec!["A-1".into()],
                regulation: "rohs".into(),
                declaration: crate::complying::Declare {
                    status: "exempt".into(),
                    exemptions: vec!["7(a)".into()],
                    ..Default::default()
                },
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let (d2, _) = (tempfile::tempdir().unwrap(), ());
        let out = d2.path().join("i.jsonl");
        ask(
            &root,
            Request::Index {
                out: out.display().to_string(),
                rev: None,
                within: vec![],
            },
        )
        .unwrap();
        let lines: Vec<serde_json::Value> = std::fs::read_to_string(&out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines[0]["regulations"]["rohs"]["required"], true);
        let a1 = lines.iter().find(|l| l["number"] == "A-1").unwrap();
        assert_eq!(
            a1["compliance"]["rohs"],
            json!({"effective": "exempt", "own": "exempt", "unknown": 0})
        );
    }

    #[test]
    fn index_lines_say_why_a_status_is_unknown() {
        let (_d, root) = crate::complying::tests::declared();
        crate::server::tests::create(&root, "KIT");
        ask(
            &root,
            Request::BomAdd {
                item: "KIT".into(),
                fields: crate::bom::LineFields {
                    child: Some("A-1".into()),
                    quantity: Some("1".into()),
                    ..Default::default()
                },
                expected_revision: None,
            },
        )
        .unwrap();
        let d2 = tempfile::tempdir().unwrap();
        let out = d2.path().join("i.jsonl");
        ask(
            &root,
            Request::Index {
                out: out.display().to_string(),
                rev: None,
                within: vec![],
            },
        )
        .unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(&out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines[0]["warn_days"], 30, "the default window");
        let kit = lines.iter().find(|l| l["number"] == "KIT").unwrap();
        let a1 = lines.iter().find(|l| l["number"] == "A-1").unwrap();
        // A-1 declares nothing: unknown, and KIT through it.
        assert_eq!(kit["compliance"]["rohs"]["effective"], "unknown");
        assert_eq!(
            kit["compliance"]["rohs"]["causes"],
            json!([{"child": a1["id"], "why": "undeclared"}])
        );
        assert_eq!(kit["compliance"]["rohs"]["unknown"], 1);
        assert!(kit["compliance"]["rohs"].get("more").is_none());
    }

    fn index_of(root: &std::path::Path) -> Vec<Value> {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("i.jsonl");
        ask(
            root,
            Request::Index {
                out: out.display().to_string(),
                rev: None,
                within: vec![],
            },
        )
        .unwrap();
        std::fs::read_to_string(&out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    /// ryuplm 7.D (review of #1232): the header gives the catalogue's own
    /// window when it sets one.
    #[test]
    fn index_gives_the_catalogues_warn_days() {
        let (_d, root) = crate::complying::tests::declared();
        ask(
            &root,
            Request::SettingsEdit {
                change: crate::settings::Change {
                    compliance_warn_days: Some(45),
                    ..Default::default()
                },
                expected_revision: None,
            },
        )
        .unwrap();
        assert_eq!(index_of(&root)[0]["warn_days"], 45);
    }

    /// ryuplm 7.D (review of #1232): past `rollup::CAUSES` causes, the rest
    /// are counted in `more`.
    #[test]
    fn index_counts_causes_past_the_ones_it_lists() {
        let (_d, root) = crate::complying::tests::declared();
        crate::server::tests::create(&root, "KIT");
        let n = crate::rollup::CAUSES + 2;
        for i in 0..n {
            let leaf = format!("LEAF-{i:02}");
            crate::server::tests::create(&root, &leaf);
            ask(
                &root,
                Request::BomAdd {
                    item: "KIT".into(),
                    fields: crate::bom::LineFields {
                        child: Some(leaf),
                        quantity: Some("1".into()),
                        ..Default::default()
                    },
                    expected_revision: None,
                },
            )
            .unwrap();
        }
        let lines = index_of(&root);
        let kit = &lines.iter().find(|l| l["number"] == "KIT").unwrap()["compliance"]["rohs"];
        assert_eq!(
            kit["causes"].as_array().unwrap().len(),
            crate::rollup::CAUSES
        );
        assert_eq!(kit["more"], 2);
        assert_eq!(kit["unknown"], n);
    }

    #[test]
    fn the_seeded_structure_is_one_line_an_item() {
        let (files, mut reps) = crate::testing::structure("index", 40);
        let cat = Catalogue::load(&files).unwrap();
        let at = At::Working;
        let mut faults = crate::judge::all(&files, &cat, &Default::default());
        faults.extend(crate::bom::joined(&cat, &mut reps, &at));
        let mut out = Vec::new();
        let n = render(
            &Parts {
                cat: &cat,
                src: &files,
                releases: &Default::default(),
                has_repo: false,
                faults: &faults,
                rev: "working",
                commit: None,
                rollup: None,
                costs: None,
                line_costs: None,
            },
            &mut reps,
            &at,
            &mut out,
        )
        .unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(text.ends_with('\n'));
        assert_eq!(lines.len(), cat.items.len() + 2);
        assert_eq!(n.items, cat.items.len());
        let head = &lines[0];
        assert_eq!(
            (
                head["schema"].clone(),
                head["kind"].clone(),
                head["items"].clone(),
                head["commit"].clone()
            ),
            (
                json!(1),
                json!("ryuplm.index"),
                json!(cat.items.len()),
                Value::Null
            )
        );
        assert_eq!(head["project"], json!(cat.manifest.project));
        // Items in ID order, each with what the pages show.
        let ids: Vec<&str> = lines[1..lines.len() - 1]
            .iter()
            .map(|l| l["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            cat.items.keys().map(|i| i.as_str()).collect::<Vec<_>>()
        );
        let own = cat.manifest.project.to_string();
        let mut read_lines = 0;
        for l in &lines[1..lines.len() - 1] {
            assert_eq!(l["state"]["state"], "in_work");
            assert_eq!(l["labels"], json!([]));
            assert!(l["errors"].is_u64() && l["warnings"].is_u64());
            for line in l["lines"].as_array().unwrap() {
                read_lines += 1;
                // A child is always named whole: <catalogue>:<item>.
                if let Some(c) = line["child"].as_str() {
                    assert!(c.contains(':'), "{c}");
                }
                if line["from"] == "own" {
                    assert!(
                        line["child"].as_str().unwrap().starts_with(&own)
                            || line["item"].as_str().unwrap().contains(':')
                    );
                }
            }
            for link in l["links"].as_array().unwrap() {
                assert!(link["resolved"].is_boolean());
            }
        }
        assert_eq!(n.lines, read_lines);
        assert!(read_lines > 0);
        // The last line: the faults that name no item.
        assert!(lines.last().unwrap()["faults"].is_array());
        // The same bytes every time.
        let mut again = Vec::new();
        render(
            &Parts {
                cat: &cat,
                src: &files,
                releases: &Default::default(),
                has_repo: false,
                faults: &faults,
                rev: "working",
                commit: None,
                rollup: None,
                costs: None,
                line_costs: None,
            },
            &mut reps,
            &at,
            &mut again,
        )
        .unwrap();
        assert_eq!(text.as_bytes(), again);
    }

    #[test]
    fn index_writes_the_file_it_is_asked_for() {
        let (d, root) = catalogue();
        ask(
            &root,
            Request::ItemCreate {
                fields: serde_json::from_value(json!({"name": "Label"})).unwrap(),
                number: Some("LBL-1".into()),
                next: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let out = d.path().join("out").join("index.jsonl");
        let v = ask(
            &root,
            Request::Index {
                out: out.display().to_string(),
                rev: None,
                within: vec![],
            },
        )
        .unwrap();
        assert_eq!(
            (v["schema"].clone(), v["items"].clone(), v["rev"].clone()),
            (json!(1), json!(1), json!("working"))
        );
        let text = std::fs::read_to_string(&out).unwrap();
        assert_eq!(v["bytes"], json!(text.len()));
        let item: Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
        assert_eq!(
            (item["number"].clone(), item["name"].clone()),
            (json!("LBL-1"), json!("Label"))
        );
        assert!(
            item.get("source").is_none()
                && item.get("extra").is_none()
                && item.get("bom").is_none()
        );
        // A relative path would be the daemon's folder, not the agent's.
        let e = ask(
            &root,
            Request::Index {
                out: "index.jsonl".into(),
                rev: None,
                within: vec![],
            },
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidParam);
        assert_eq!(e.details["param"], "out");
    }
}
