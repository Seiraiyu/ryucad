//! Three-way merges of ryueda's files, value by value (design 518), over
//! `ryu_git::value`'s walk: the rules of each file kind, what Git's merge
//! driver writes ([`bytes`]), and one conflict of a record settled
//! ([`settle`]).
//!
//! - A component's `of`, `footprint` and each pin's node are one value
//!   each, so one side connecting pin 3 while the other leaves it alone
//!   takes it, and both connecting it differently conflict at `/pins/3`.
//!   Its `parameters` merge by name; its `tags` (and nets' and rails',
//!   and `style.json`'s `locks`) as a set: added by either, removed by
//!   either.
//! - A net's `pair`, an instance's `ports/<p>` and `refdes`, `erc.json`'s
//!   `waivers/<id>`, `style.json`'s `palette/<name>`, a symbol's
//!   `pins/<n>` and `graphics/<id>`, a footprint's `pads/<id>`,
//!   `graphics/<id>` and `keepouts/<id>`, a library component's `symbol`
//!   and `category` are one value each.
//! - A library component's `footprints` merge by footprint, in order
//!   ([`ryu_git::value::order`] at `/footprints`), each one's pin map by
//!   pin.
//! - Every other key merges per key, an array being one value (a bus's
//!   `nets`, `style.json`'s `rules`, `offers`, `alternates`, `models`).
//! - A file added on both sides is one value (`id_collision` when they
//!   differ); a file whose `kind` changed is one value.
//!
//! The result is written at the lowest format that holds it.

use crate::conn;
use ryu_git::value::{self, Conflict, Kind, Merged, Rules, Walk};
use std::collections::BTreeMap;

pub use ryu_git::value::Outcome;
use serde_json::{Map, Value, json};

/// The segments of a JSON pointer, as written.
fn segs(at: &str) -> Vec<&str> {
    at.split('/').skip(1).collect()
}

fn component_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["of"] | ["footprint"] | ["pins", _])
}

fn net_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["pair"])
}

fn instance_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["ports", _] | ["refdes"])
}

fn erc_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["waivers", _])
}

fn style_atom(at: &str) -> bool {
    matches!(
        segs(at).as_slice(),
        ["palette", _] | ["lint", "board", "scoped", _]
    )
}

/// A scoped lint preference is one value (ryueda 16.I): two edits of one
/// never interleave a scope with a threshold.
fn lint_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["scoped", _] | ["board", "scoped", _])
}

fn symbol_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["pins", _] | ["graphics", _])
}

fn footprint_atom(at: &str) -> bool {
    matches!(
        segs(at).as_slice(),
        ["pads", _] | ["graphics", _] | ["keepouts", _]
    )
}

/// A board's stackup is one value: two stackups never interleave; nor do
/// two envelopes' marks (ryueda 9.C).
fn board_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["stackup"] | ["mcad"])
}

/// A waiver is one value; a via rule is one value; so are a pair's,
/// length and meander rules and each layer of a class's `layers` (8.C),
/// a fanout rule (17.C) and each scoped rule whole (16.A).
fn rules_atom(at: &str) -> bool {
    matches!(
        segs(at).as_slice(),
        ["waivers", _]
            | [_, "via"]
            | [_, "via_styles"]
            | ["classes", _, "via_styles"]
            | ["defaults", "pair" | "length" | "tune" | "fanout"]
            | ["classes", _, "via" | "pair" | "length" | "tune" | "fanout"]
            | ["classes", _, "layers", _]
            | ["scoped", _]
            | ["part_classes", _]
    )
}

/// A placement's constraint list is one promise; each field's place one
/// value.
fn placement_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["constraints"] | ["fields", _])
}

/// A keepout's contour is one value, and its envelope's mark (ryueda 9.C).
fn keepout_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["contour"] | ["mcad"])
}

/// A room's contour and its parts query are each one value (ryueda 16.E).
fn room_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["contour"] | ["parts"])
}

/// A hole's envelope mark is one value (ryueda 9.C).
fn hole_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["mcad"])
}

/// A pour's contour, cutouts and thermal are each one value.
fn pour_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["contour"] | ["cutouts"] | ["thermal"])
}

/// A channel's pad lists and loss limits are each one value (ryueda
/// 12.D): an end's pads name one place, and a limit list is one spec.
fn channel_atom(at: &str) -> bool {
    matches!(
        segs(at).as_slice(),
        [_, "pads"] | ["limits", "return_loss"] | ["limits", "insertion_loss"]
    )
}

/// A track's path is one value (ryueda 8.A): two edits of one track's
/// geometry conflict whole, never interleave their edges.
fn track_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["path"])
}

fn libcomp_atom(at: &str) -> bool {
    matches!(
        segs(at).as_slice(),
        ["symbol"] | ["category"] | ["jumper"] | ["footprints", _, "footprint"] | ["pin_data", _]
    )
}

/// A comment's state (status, claim and resolution), its pins, its
/// suggestion and its view are each one value (ryueda 19.A): two
/// branches never interleave a claim with a resolution. Replies merge by
/// their IDs.
fn comment_atom(at: &str) -> bool {
    matches!(
        segs(at).as_slice(),
        ["state"] | ["pins"] | ["suggest"] | ["view"]
    )
}

/// A review's verdict is one judgement, and an adopted finding's source
/// one link (ryueda 22.F).
fn review_atom(at: &str) -> bool {
    matches!(segs(at).as_slice(), ["verdict"] | ["findings", _, "from"])
}

fn no_atom(_: &str) -> bool {
    false
}

/// The pointers a file of `kind` merges as one value.
fn atoms(kind: &str) -> fn(&str) -> bool {
    match kind {
        conn::COMPONENT_KIND => component_atom,
        conn::NET_KIND => net_atom,
        conn::INSTANCE_KIND => instance_atom,
        crate::erc::KIND => erc_atom,
        crate::style::KIND => style_atom,
        crate::lint::KIND | crate::board::lint::KIND => lint_atom,
        crate::symbol::KIND => symbol_atom,
        crate::footprint::KIND => footprint_atom,
        crate::libcomp::KIND => libcomp_atom,
        crate::board::BOARD_KIND => board_atom,
        crate::board::RULES_KIND => rules_atom,
        crate::board::PLACEMENT_KIND => placement_atom,
        crate::board::file::KEEPOUT_KIND => keepout_atom,
        crate::board::file::ROOM_KIND => room_atom,
        crate::board::HOLE_KIND => hole_atom,
        crate::board::file::POUR_KIND => pour_atom,
        crate::board::TRACK_KIND => track_atom,
        crate::si::channel::KIND => channel_atom,
        crate::project::LOCK_KIND => ryupdm::git::lock_atom,
        crate::comment::KIND => comment_atom,
        crate::dreview::record::KIND => review_atom,
        _ => no_atom,
    }
}

/// The members a file of `kind` keeps as sorted sets of strings.
fn sets(kind: &str) -> &'static [&'static str] {
    match kind {
        conn::COMPONENT_KIND | conn::NET_KIND | conn::RAIL_KIND => &["tags"],
        crate::style::KIND => &["locks"],
        crate::board::file::KEEPOUT_KIND => &["keeps", "layers"],
        crate::board::file::ROOM_KIND => &["sides"],
        _ => &[],
    }
}

/// `v` with each of `sets` that is an array of strings as an object of
/// its items, so the walk merges item by item. An absent set is an empty
/// one: writers leave an empty set out, and a side that removed its last
/// member must still merge member by member with one that added another.
fn set_objects(v: &Value, sets: &[&str]) -> Value {
    let mut v = v.clone();
    for s in sets {
        if let Some(o) = v.as_object_mut()
            && !o.contains_key(*s)
        {
            o.insert((*s).to_owned(), Value::Object(Map::new()));
            continue;
        }
        if let Some(items) = v.get(*s).and_then(Value::as_array)
            && items.iter().all(Value::is_string)
        {
            let o: Map<String, Value> = items
                .iter()
                .filter_map(|i| Some((i.as_str()?.to_owned(), Value::Bool(true))))
                .collect();
            v[*s] = Value::Object(o);
        }
    }
    v
}

/// [`set_objects`] undone: each set's items sorted, an empty set left out
/// (as every writer skips it).
fn set_arrays(v: &mut Value, sets: &[&str]) {
    for s in sets {
        let Some(items) = v
            .get(*s)
            .and_then(Value::as_object)
            .map(|o| o.keys().map(|k| json!(k)).collect::<Vec<_>>())
        else {
            continue;
        };
        if items.is_empty() {
            if let Some(o) = v.as_object_mut() {
                o.remove(*s);
            }
        } else {
            v[*s] = Value::Array(items);
        }
    }
}

/// The text naming a library reference: `<library>/<id>`, or `<id>` in
/// the file's own library.
fn ref_key(r: &Value) -> Option<String> {
    let id = r.get("id")?.as_str()?;
    Some(match r.get("library").and_then(Value::as_str) {
        Some(l) => format!("{l}/{id}"),
        None => id.to_owned(),
    })
}

/// A library component's `footprints` as an object by footprint and
/// their order; `None` unless the list is of distinct footprints. No
/// list is an empty one.
fn keyed(list: Option<&Value>) -> Option<(Map<String, Value>, Vec<String>)> {
    keyed_by(list, |u| ref_key(u.get("footprint")?))
}

/// A list as an object by each entry's key and their order; `None`
/// unless every entry has a key and no two share one.
fn keyed_by(
    list: Option<&Value>,
    key: impl Fn(&Value) -> Option<String>,
) -> Option<(Map<String, Value>, Vec<String>)> {
    let mut map = Map::new();
    let mut order = Vec::new();
    let Some(list) = list else {
        return Some((map, order));
    };
    for u in list.as_array()? {
        let k = key(u)?;
        if map.insert(k.clone(), u.clone()).is_some() {
            return None;
        }
        order.push(k);
    }
    Some((map, order))
}

/// `footprints` again from [`keyed`]'s form: the entries `map` has, in
/// `order` and then any `order` doesn't name; `None` for none.
fn unkeyed(map: &Map<String, Value>, order: &[String]) -> Option<Value> {
    let mut order = order.to_vec();
    for k in map.keys() {
        if !order.contains(k) {
            order.push(k.clone());
        }
    }
    let list: Vec<Value> = order.iter().filter_map(|k| map.get(k).cloned()).collect();
    (!list.is_empty()).then_some(Value::Array(list))
}

/// A library component: per key, its `footprints` by footprint in order.
fn libcomp(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    by_identity(walk, base, ours, theirs, "footprints", |u| {
        ref_key(u.get("footprint")?)
    })
}

/// A testbench: per key, its `nodes` by ID in order (22.E).
fn bench(walk: &mut Walk, base: &Value, ours: &Value, theirs: &Value) -> Value {
    by_identity(walk, base, ours, theirs, "nodes", |u| {
        Some(u.get("id")?.as_str()?.to_owned())
    })
}

/// An object merged per key, its list `field` by each entry's `key` in
/// order ([`value::order`]); a list that isn't one of distinct keys is
/// one value.
fn by_identity(
    walk: &mut Walk,
    base: &Value,
    ours: &Value,
    theirs: &Value,
    field: &str,
    key: impl Fn(&Value) -> Option<String> + Copy,
) -> Value {
    let obj = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let (b, o, t) = (obj(base), obj(ours), obj(theirs));
    let mut out = walk.object("", &b, &o, &t, &[field]);
    let at = format!("/{field}");
    let lists = (
        keyed_by(b.get(field), key),
        keyed_by(o.get(field), key),
        keyed_by(t.get(field), key),
    );
    let merged = match lists {
        (Some((bm, bl)), Some((om, ol)), Some((tm, tl))) => {
            let list = value::order(walk, &at, &bl, &ol, &tl);
            let map = walk
                .value(
                    &at,
                    Some(&Value::Object(bm)),
                    Some(&Value::Object(om)),
                    Some(&Value::Object(tm)),
                )
                .and_then(|m| m.as_object().cloned())
                .unwrap_or_default();
            unkeyed(&map, &list)
        }
        _ => walk.value(&at, b.get(field), o.get(field), t.get(field)),
    };
    if let Some(f) = merged {
        out.insert(field.to_owned(), f);
    }
    Value::Object(out)
}

/// The lowest format of `kind` that holds `v`, as each writer chooses it;
/// the greater of the sides' for a kind with no such rule.
fn format_of(kind: &str, v: &Value, ours: &Value, theirs: &Value) -> u64 {
    let f = |x: &Value| x["format"].as_u64().unwrap_or(1);
    match kind {
        conn::DESIGN_KIND
        | conn::BLOCK_KIND
        | conn::COMPONENT_KIND
        | conn::NET_KIND
        | conn::INSTANCE_KIND
        | conn::RAIL_KIND
        | conn::CLASS_KIND
        | crate::board::lint::KIND
        | crate::lint::KIND
        | crate::style::KIND
        | crate::rulelang::rule::KIND
        | crate::sim::bench::KIND
        | crate::board::BOARD_KIND
        | crate::board::file::DRAWING_KIND => conn::format_of(kind, v),
        crate::symbol::KIND => {
            if v.get("class").is_some() {
                2
            } else {
                1
            }
        }
        crate::libcomp::KIND => {
            if v.get("category").is_some()
                || v["alternates"].as_array().is_some_and(|a| !a.is_empty())
            {
                2
            } else {
                1
            }
        }
        crate::project::KIND => {
            let pins = v["libraries"].as_object().is_some_and(|o| {
                o.values().any(|a| {
                    a.get("url").is_some()
                        || a.get("project").is_some()
                        || a["labels"].as_object().is_some_and(|l| !l.is_empty())
                })
            });
            if v.get("forked_from").is_some_and(|f| !f.is_null()) || pins {
                crate::project::FORMAT_3
            } else if v["properties"].as_object().is_some_and(|o| !o.is_empty())
                || v.get("schematic").is_some()
            {
                crate::project::FORMAT_2
            } else {
                crate::project::FORMAT
            }
        }
        _ => f(ours).max(f(theirs)),
    }
}

/// Merges three versions of one ryueda file of one kind (not a layout:
/// see [`bytes`]); `base` is `None` when both sides added it.
pub fn merge(base: Option<&Value>, ours: &Value, theirs: &Value) -> Merged {
    let kind = ours["kind"].as_str().unwrap_or_default().to_owned();
    let sets = sets(&kind);
    let prep = |v: &Value| {
        let mut v = set_objects(v, sets);
        if let Some(o) = v.as_object_mut() {
            o.remove("format");
        }
        v
    };
    let (b, o, t) = (base.map(prep), prep(ours), prep(theirs));
    let mut walk = Walk::new(Rules {
        atom: atoms(&kind),
        ..Rules::default()
    });
    let mut value = match &b {
        None => walk.whole(None, &o, &t),
        // A release or obsolete record is one value: two at one path conflict whole.
        Some(b) if ryupdm::git::whole(&kind) => walk.whole(Some(b), &o, &t),
        Some(b) if kind == crate::libcomp::KIND => libcomp(&mut walk, b, &o, &t),
        Some(b) if kind == crate::sim::bench::KIND => bench(&mut walk, b, &o, &t),
        Some(b) => walk
            .value("", Some(b), Some(&o), Some(&t))
            .unwrap_or_else(|| o.clone()),
    };
    set_arrays(&mut value, sets);
    let format = format_of(&kind, &value, ours, theirs);
    if let Some(m) = value.as_object_mut() {
        m.insert("format".to_owned(), json!(format));
    }
    // A whole file's sides are whole files, as written.
    if let Some(c) = walk.conflicts.get_mut("") {
        c.base = base.cloned();
        c.ours = Some(ours.clone());
        c.theirs = Some(theirs.clone());
    }
    Merged {
        value,
        conflicts: walk.conflicts,
    }
}

/// The newest format of each file kind this build reads; kinds it
/// doesn't know merge by the generic rule at any format.
pub fn newest(kind: &str) -> Option<u64> {
    Some(match kind {
        conn::DESIGN_KIND
        | conn::BLOCK_KIND
        | conn::COMPONENT_KIND
        | conn::NET_KIND
        | conn::INSTANCE_KIND
        | conn::RAIL_KIND
        | conn::CLASS_KIND => conn::newest(kind),
        crate::project::KIND => crate::project::FORMAT_3,
        crate::erc::KIND => crate::erc::FORMAT,
        crate::lint::KIND => crate::lint::FORMAT,
        crate::style::KIND => crate::style::FORMAT,
        crate::standards::KIND => crate::standards::FORMAT,
        crate::sourcing::KIND => crate::sourcing::FORMAT,
        crate::symbol::KIND => crate::symbol::FORMAT,
        crate::footprint::KIND => crate::footprint::FORMAT,
        crate::libcomp::KIND => crate::libcomp::FORMAT,
        crate::harness::KIND => crate::harness::FORMAT,
        crate::schem::LAYOUT_KIND => crate::schem::LAYOUT_FORMAT,
        ryupdm::config::KIND => ryupdm::config::FORMAT,
        ryupdm::props::KIND => ryupdm::props::FORMAT,
        ryupdm::record::RELEASE_KIND => ryupdm::record::PRODUCT_FORMAT,
        ryupdm::record::OBSOLETE_KIND => ryupdm::record::FORMAT,
        crate::project::LOCK_KIND => ryu_doc::lock::FORMAT,
        crate::board::BOARD_KIND => crate::board::file::BOARD_NEWEST,
        crate::board::PLACEMENT_KIND => crate::board::file::PLACEMENT_NEWEST,
        crate::board::TRACK_KIND => crate::board::file::NEWEST,
        crate::board::VIA_KIND => crate::board::file::VIA_NEWEST,
        crate::board::HOLE_KIND => crate::board::file::HOLE_NEWEST,
        crate::board::file::KEEPOUT_KIND => crate::board::file::NEWEST_ITEM,
        crate::board::file::DRAWING_KIND => crate::board::file::DRAWING_NEWEST,
        crate::board::file::POUR_KIND => crate::board::FORMAT,
        crate::board::file::ROOM_KIND => crate::board::room::ROOM_FORMAT,
        crate::board::preset::KIND => crate::board::preset::FORMAT,
        crate::import::record::KIND => crate::import::record::FORMAT,
        crate::sim::bench::KIND => crate::sim::bench::FORMAT,
        crate::si::channel::KIND => crate::si::channel::FORMAT,
        crate::board::document::DOCUMENT_KIND => crate::board::document::FORMAT,
        crate::board::RULES_KIND => crate::board::rules::FORMAT,
        crate::board::lint::KIND => crate::board::lint::FORMAT,
        crate::dreview::record::KIND => crate::dreview::record::FORMAT,
        crate::dreview::checklist::KIND => crate::dreview::checklist::FORMAT,
        crate::comment::KIND => crate::comment::FORMAT,
        crate::rulelang::rule::KIND => crate::rulelang::rule::FORMAT,
        _ => return None,
    })
}

/// A file's JSON if ryueda can merge it by value: UTF-8 JSON, an object
/// with a `kind` and a `format`, no conflict record, no format newer than
/// this build reads. It needn't be canonical: the merge compares values
/// and writes the result canonical.
fn readable(bytes: &[u8]) -> Option<Value> {
    let v = crate::canonical::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    if v.get(value::CONFLICTS).is_some() {
        return None;
    }
    let kind = v.get("kind")?.as_str()?;
    let format = v.get("format")?.as_u64()?;
    if newest(kind).is_some_and(|n| format > n) {
        return None;
    }
    Some(v)
}

/// A layout, which only `merge status` can merge (it needs the merged
/// connectivity): one side's when only it changed, or both alike; else
/// ours' with a whole-file `layout_pending` entry holding all three.
fn layout(base: Option<&Value>, ours: &Value, theirs: &Value) -> Merged {
    let one = if ours == theirs || Some(theirs) == base {
        Some(ours)
    } else if Some(ours) == base {
        Some(theirs)
    } else {
        None
    };
    let mut conflicts = BTreeMap::new();
    if one.is_none() {
        conflicts.insert(
            String::new(),
            Conflict {
                kind: Kind::LayoutPending,
                base: base.cloned(),
                ours: Some(ours.clone()),
                theirs: Some(theirs.clone()),
            },
        );
    }
    Merged {
        value: one.unwrap_or(ours).clone(),
        conflicts,
    }
}

/// Merges three versions of a file as Git hands them to the driver; an
/// empty base means both sides added it. Files ryueda reads merge by
/// value and come out canonical: by [`merge`] when all are of one kind,
/// as one value when a side changed the kind, by [`layout`] when any is a
/// layout. If any version can't be read they merge as lines, as `git
/// merge-file` does.
pub fn bytes(base: &[u8], ours: &[u8], theirs: &[u8]) -> (Vec<u8>, Outcome) {
    let b = if base.is_empty() {
        Some(None)
    } else {
        readable(base).map(Some)
    };
    if let (Some(b), Some(o), Some(t)) = (b, readable(ours), readable(theirs)) {
        let kinds = [Some(&o), Some(&t), b.as_ref()].map(|v| v.map(|v| v["kind"].clone()));
        let is_layout = kinds
            .iter()
            .any(|k| k.as_ref().is_some_and(|k| *k == crate::schem::LAYOUT_KIND));
        let one_kind = kinds.iter().flatten().all(|k| *k == o["kind"]);
        let m = if is_layout && one_kind {
            layout(b.as_ref(), &o, &t)
        } else if !one_kind {
            let mut walk = Walk::default();
            let value = walk.whole(b.as_ref(), &o, &t);
            Merged {
                value,
                conflicts: walk.conflicts,
            }
        } else {
            merge(b.as_ref(), &o, &t)
        };
        let outcome = match m.conflicts.len() {
            0 => Outcome::Clean,
            n => Outcome::Conflicts(n),
        };
        return (
            crate::canonical::to_string(&m.to_json()).into_bytes(),
            outcome,
        );
    }
    let (out, n) = value::text(base, ours, theirs);
    (out, Outcome::Text(n))
}

/// `v` (a file without its record) with the conflict at `pointer`
/// settled by `x` (`None` removes what is there): a library component's
/// footprint by footprint, an `order` conflict by the place `x` gives,
/// anything else by pointer; then at the lowest format that holds it.
pub fn settle(v: &Value, pointer: &str, kind: Kind, x: Option<Value>) -> Value {
    let mut v = v.clone();
    let listed = v["kind"] == crate::libcomp::KIND && pointer.starts_with("/footprints/");
    match keyed(v.get("footprints")).filter(|_| listed) {
        Some((map, mut list)) => {
            let rest = &pointer["/footprints".len()..];
            let mut m = Value::Object(map);
            if kind == Kind::Order {
                let id = value::unescape(rest.trim_start_matches('/'));
                value::put(&mut list, &id, x.as_ref().filter(|p| !p.is_null()));
            } else {
                value::set_at(&mut m, rest, x);
            }
            let map = m.as_object().cloned().unwrap_or_default();
            match unkeyed(&map, &list) {
                Some(f) => v["footprints"] = f,
                None => {
                    if let Some(o) = v.as_object_mut() {
                        o.remove("footprints");
                    }
                }
            }
        }
        None => value::set_at(&mut v, pointer, x),
    }
    let kind = v["kind"].as_str().unwrap_or_default().to_owned();
    let format = format_of(&kind, &v, &v, &v);
    if let Some(o) = v.as_object_mut() {
        o.insert("format".to_owned(), json!(format));
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_scoped_rule_is_one_value_and_severities_merge_by_code() {
        assert!(rules_atom("/scoped/fine"));
        assert!(!rules_atom("/scoped/fine/priority"));
        assert!(!rules_atom("/severity/drc_keepout"));
    }

    use super::*;

    #[test]
    fn a_newer_board_merges_as_text() {
        assert_eq!(
            newest(crate::board::TRACK_KIND),
            Some(crate::board::file::NEWEST)
        );
        // A field's or a drawing's own mirror (#1814).
        assert_eq!(
            newest(crate::board::PLACEMENT_KIND),
            Some(crate::board::file::PLACEMENT_NEWEST)
        );
        assert_eq!(
            newest(crate::board::file::DRAWING_KIND),
            Some(crate::board::file::DRAWING_NEWEST)
        );
        assert_eq!(
            newest(crate::board::VIA_KIND),
            Some(crate::board::file::VIA_NEWEST)
        );
        // An envelope's board, hole and keepout marks (ryueda 9.C).
        assert_eq!(
            newest(crate::board::BOARD_KIND),
            Some(crate::board::file::BOARD_NEWEST)
        );
        // A plated hole (#1383).
        assert_eq!(
            newest(crate::board::HOLE_KIND),
            Some(crate::board::file::HOLE_NEWEST)
        );
    }

    /// #2331: one branch takes out an outline, or the board's mark of one,
    /// and the other moves the text or renames the board: merged, neither
    /// holds it, so neither keeps the format that only it needs.
    #[test]
    fn a_merge_that_drops_an_outline_drops_its_format() {
        let outlined = json!({"kind": crate::board::file::DRAWING_KIND, "format": 4,
            "type": "text", "layer": "silk.top", "at": [0, 0], "rotation_mdeg": 0,
            "text": "REV A", "size_nm": [1, 1], "thickness_nm": 1,
            "outline": {"text": "REV A", "size_nm": [1, 1], "thickness_nm": 1,
                "polygons": [[[[0, 0], [9, 0], [0, 9]]]]}});
        let marked = json!({"kind": crate::board::BOARD_KIND, "format": 7, "name": "Main",
            "outlined_texts": true});
        for (base, held, key, other, was) in [
            (outlined, "outline", "at", json!([5, 5]), 4),
            (marked, "outlined_texts", "name", json!("Ours"), 7),
        ] {
            let mut without = base.clone();
            without.as_object_mut().unwrap().remove(held);
            without["format"] = json!(1);
            let mut moved = base.clone();
            moved[key] = other.clone();
            for (ours, theirs) in [(&without, &moved), (&moved, &without)] {
                let m = merge(Some(&base), ours, theirs);
                assert_eq!(m.value["format"], 1, "{}", m.value);
                assert_eq!(m.value[key], other);
                assert!(m.value.get(held).is_none());
            }
            let m = merge(Some(&base), &moved, &base);
            assert_eq!(m.value["format"], was, "{}", m.value);
        }
    }

    /// ryueda 25.B: a merge writes a hole at 4 only when it is tented; the
    /// rest keep the format they had.
    #[test]
    fn a_merged_hole_is_format_4_only_when_tented() {
        let holes = [
            (1, json!({"at": [0, 0], "drill_nm": 300})),
            (
                2,
                json!({"at": [0, 0], "drill_nm": 300, "mcad": {"item": "h1"}}),
            ),
            (
                3,
                json!({"at": [0, 0], "drill_nm": 300, "pad_nm": 600, "plated": true}),
            ),
        ];
        for (format, mut base) in holes {
            base["kind"] = json!(crate::board::HOLE_KIND);
            base["format"] = json!(format);
            let mut ours = base.clone();
            ours["at"] = json!([5, 0]);
            let m = merge(Some(&base), &ours, &base);
            assert!(m.conflicts.is_empty());
            assert_eq!(m.value, ours, "kept at {format}");
            if format == 3 {
                let mut theirs = base.clone();
                theirs["tented"] = json!(true);
                theirs["format"] = json!(4);
                let m = merge(Some(&base), &ours, &theirs);
                assert_eq!(
                    (&m.value["format"], &m.value["at"]),
                    (&json!(4), &json!([5, 0]))
                );
            }
        }
    }

    #[test]
    fn reviews_merge_by_finding() {
        let f = |status: &str| {
            json!({"code": "review_note", "severity": "warning", "refs": ["top/r1"],
                   "message": "m", "status": status})
        };
        let review = |findings: Value| {
            json!({"format": 1, "kind": crate::dreview::record::KIND, "author": "a",
                   "design": "main", "findings": findings})
        };
        let base = review(json!({"f1": f("open")}));
        let ours = review(json!({"f1": f("resolved"), "f2": f("open")}));
        let theirs = review(json!({"f1": f("open"), "f3": f("open")}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            m.value,
            review(json!({"f1": f("resolved"), "f2": f("open"), "f3": f("open")}))
        );
        // One finding resolved on one side and waived on the other conflicts.
        let theirs = review(json!({"f1": f("waived")}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(!m.conflicts.is_empty());
        // Two verdicts are one value each: never a mix of the two
        // (ryueda 22.F).
        let verdict = |value: &str, summary: &str| {
            let mut r = review(json!({"f1": f("open")}));
            r["format"] = json!(2);
            r["verdict"] = json!({"value": value, "summary": summary,
                                  "revision": {"project": "r1"}});
            r
        };
        let base = verdict("ready", "fine");
        let ours = verdict("not_ready", "fine");
        let theirs = verdict("ready", "ship it");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(!m.conflicts.is_empty(), "{:?}", m.value);
    }

    #[test]
    fn comments_merge_by_reply_and_state() {
        let reply = |text: &str| json!({"by": {"participant": "a", "kind": "agent"}, "at": 2, "text": text});
        let comment = |replies: Value, state: Value| {
            json!({"format": 1, "kind": crate::comment::KIND, "type": "comment",
                   "by": {"participant": "ann", "kind": "human"}, "at": 1, "text": "t",
                   "pins": [{"ref": "b:via/v1"}], "replies": replies, "state": state})
        };
        let open = json!({"status": "open"});
        let base = comment(json!({}), open.clone());
        let ours = comment(json!({"r1": reply("one")}), open.clone());
        let claimed = json!({"status": "claimed", "claimed_by": "agent"});
        let theirs = comment(json!({"r2": reply("two")}), claimed.clone());
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            m.value,
            comment(
                json!({"r1": reply("one"), "r2": reply("two")}),
                claimed.clone()
            )
        );
        // Claimed on one side and resolved on the other conflicts whole.
        let resolved = json!({"status": "resolved", "resolution":
            {"by": {"participant": "ann", "kind": "human"}, "at": 3}});
        let ours = comment(json!({}), resolved.clone());
        let m = merge(Some(&base), &ours, &theirs);
        assert!(!m.conflicts.is_empty());
        // Claimed by another on one side, resolved on the other: the state
        // is one value, so this conflicts rather than resolving it with
        // someone else's claim left on it.
        let base = comment(json!({}), claimed.clone());
        let ours = comment(json!({}), json!({"status": "claimed", "claimed_by": "bob"}));
        let theirs = comment(
            json!({}),
            json!({"status": "resolved", "claimed_by": "agent", "resolution":
                {"by": {"participant": "agent", "kind": "agent"}, "at": 3}}),
        );
        let m = merge(Some(&base), &ours, &theirs);
        assert!(!m.conflicts.is_empty(), "{}", m.value);
    }

    #[test]
    fn a_lock_merges_per_label() {
        let lock = |labels: Value| {
            json!({"format": 1, "kind": "ryueda.lock", "projects": {
                "11111111111111111111111111111111": {"labels": labels, "path": "", "release_branch": "main", "url": "file:///l", "via": []}}})
        };
        let c = |x: char| json!({"commit": x.to_string().repeat(40), "content": "c".repeat(64)});
        let base = lock(json!({"r/A": c('a')}));
        let ours = lock(json!({"r/A": c('a'), "s/A": c('b')}));
        let theirs = lock(json!({"r/A": c('a'), "t/B": c('d')}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        let labels = &m.value["projects"]["11111111111111111111111111111111"]["labels"];
        assert_eq!(labels.as_object().unwrap().len(), 3, "{labels}");
        let read = ryu_doc::lock::Lock::from_json_as(&m.value, crate::project::LOCK_KIND);
        assert!(read.is_ok(), "{read:?}");
        // One label moved both ways: one conflict, the label whole.
        let both = merge(
            Some(&base),
            &lock(json!({"r/A": c('e')})),
            &lock(json!({"r/A": c('f')})),
        );
        assert_eq!(both.conflicts.len(), 1, "one label, one conflict");
        assert_eq!(newest(crate::project::LOCK_KIND), Some(1));
    }

    #[test]
    fn pdm_files_merge_as_ryupdm_says() {
        let rec = |label: &str, note: &str| {
            json!({"built_with": {"commit": "c", "product": "ryueda", "version": "0"},
                   "content": "0".repeat(64), "format": 2, "kind": "ryupdm.release",
                   "label": label, "note": note, "part": "d", "project": "01".repeat(16),
                   "properties": {}, "released_by": {"participant": "agent"},
                   "results": {}, "supersedes": null})
        };
        // Two different records at one path are one conflict, whole,
        // whether both sides added it or a base had one.
        let m = merge(None, &rec("A", "ours"), &rec("A", "theirs"));
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), [""], "{m:?}");
        let m = merge(
            Some(&rec("A", "base")),
            &rec("A", "ours"),
            &rec("A", "theirs"),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), [""], "{m:?}");
        // Settings merge per key: two keys added on two sides both stay.
        let base = json!({"format": 4, "kind": "ryupdm.config"});
        let mut ours = base.clone();
        ours["approvals"] = json!({"keys": {"k1": "aa"}, "rules": []});
        let mut theirs = base.clone();
        theirs["approvals"] = json!({"keys": {"k2": "bb"}, "rules": []});
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{m:?}");
        assert_eq!(
            m.value["approvals"]["keys"],
            json!({"k1": "aa", "k2": "bb"})
        );
        assert_eq!(newest("ryupdm.release"), Some(2));
        assert_eq!(newest("ryupdm.config"), Some(ryupdm::config::FORMAT));
    }

    fn comp(extra: Value) -> Value {
        let mut v = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_0402"},
                           "refdes": "R1", "pins": {"1": "n1", "2": "n2"}});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    #[test]
    fn a_components_pins_merge_by_pin_and_its_tags_as_a_set() {
        let base = comp(json!({"tags": ["a", "b"]}));
        let ours =
            comp(json!({"pins": {"1": "n1", "2": "n2", "3": "n1"}, "tags": ["a", "b", "c"]}));
        let theirs =
            comp(json!({"pins": {"1": "n1", "2": {"rail": "gnd"}}, "tags": ["b"], "value": "10k"}));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            m.value["pins"],
            json!({"1": "n1", "2": {"rail": "gnd"}, "3": "n1"})
        );
        // Added by either, removed by either.
        assert_eq!(m.value["tags"], json!(["b", "c"]));
        assert_eq!(
            (m.value["value"].clone(), m.value["format"].clone()),
            (json!("10k"), json!(2))
        );
        // One pin connected differently on each side: one conflict there.
        let ours = comp(json!({"pins": {"1": "n1", "2": "n2", "3": "n1"}}));
        let theirs = comp(json!({"pins": {"1": "n1", "2": "n2", "3": {"port": "p1"}}}));
        let m = merge(Some(&comp(json!({}))), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/pins/3"]);
        assert_eq!(m.value["pins"]["3"], "n1");
        assert_eq!(m.value["format"], 1);
        // A reference is one value: never one side's library with the other's ID.
        let ours = comp(json!({"of": {"library": "lib", "id": "r_0402"}}));
        let theirs = comp(json!({"of": {"id": "r_0603"}}));
        let m = merge(Some(&comp(json!({}))), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/of"]);
    }

    #[test]
    fn nodes_pairs_waivers_palettes_and_symbol_pins_are_one_value() {
        let cases = [
            (
                "ryueda.instance",
                "/ports/p1",
                json!({"ports": {"p1": {"rail": "a"}}}),
                json!({"ports": {"p1": {"rail": "b"}}}),
                json!({"ports": {"p1": "n2"}}),
            ),
            (
                "ryueda.net",
                "/pair",
                json!({"pair": {"with": "x", "polarity": "p"}}),
                json!({"pair": {"with": "y", "polarity": "p"}}),
                json!({"pair": {"with": "x", "polarity": "n"}}),
            ),
            (
                "ryueda.erc",
                "/waivers/f1",
                json!({"waivers": {"f1": {"reason": "r", "by": "a"}}}),
                json!({"waivers": {"f1": {"reason": "s", "by": "a"}}}),
                json!({"waivers": {"f1": {"reason": "r", "by": "b"}}}),
            ),
            (
                "ryueda.style",
                "/palette/accent",
                json!({"palette": {"accent": {"light": "#000000", "dark": "#ffffff"}}}),
                json!({"palette": {"accent": {"light": "#111111", "dark": "#ffffff"}}}),
                json!({"palette": {"accent": {"light": "#000000", "dark": "#eeeeee"}}}),
            ),
            (
                "ryueda.symbol",
                "/pins/1",
                json!({"pins": {"1": {"name": "A", "at": [0, 0]}}}),
                json!({"pins": {"1": {"name": "B", "at": [0, 0]}}}),
                json!({"pins": {"1": {"name": "A", "at": [1, 0]}}}),
            ),
            (
                "ryueda.board-rules",
                "/defaults/pair",
                json!({"defaults": {"pair": {"gap_nm": 1}}}),
                json!({"defaults": {"pair": {"gap_nm": 1, "skew_max_nm": 2}}}),
                json!({"defaults": {"pair": {"gap_nm": 3}}}),
            ),
            (
                "ryueda.board-rules",
                "/classes/hs/length",
                json!({"classes": {"hs": {"length": {"max_nm": 1}}}}),
                json!({"classes": {"hs": {"length": {"max_nm": 1, "match_nm": 2}}}}),
                json!({"classes": {"hs": {"length": {"max_nm": 3}}}}),
            ),
            (
                "ryueda.board-rules",
                "/classes/hs/tune",
                json!({"classes": {"hs": {"tune": {"amplitude_nm": 1}}}}),
                json!({"classes": {"hs": {"tune": {"amplitude_nm": 2}}}}),
                json!({"classes": {"hs": {"tune": {"amplitude_nm": 1, "spacing_nm": 2}}}}),
            ),
            (
                "ryueda.board-rules",
                "/classes/hs/layers/top",
                json!({"classes": {"hs": {"layers": {"top": {"track_width_nm": 1}}}}}),
                json!({"classes": {"hs": {"layers": {"top": {"track_width_nm": 2}}}}}),
                json!({"classes": {"hs": {"layers": {"top": {"track_width_nm": 1, "pair": {"gap_nm": 2}}}}}}),
            ),
            (
                "ryueda.footprint",
                "/pads/p1",
                json!({"pads": {"p1": {"at": [0, 0], "size": [1, 1]}}}),
                json!({"pads": {"p1": {"at": [1, 0], "size": [1, 1]}}}),
                json!({"pads": {"p1": {"at": [0, 0], "size": [2, 2]}}}),
            ),
        ];
        for (kind, at, base, ours, theirs) in cases {
            let file = |x: Value| {
                let mut v = x;
                v["kind"] = json!(kind);
                v["format"] = json!(1);
                v
            };
            let m = merge(Some(&file(base)), &file(ours), &file(theirs));
            assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), [at], "{kind}");
        }
        // A block's ports merge per field; a bus's nets are one value.
        let block = |x: Value| {
            let mut v = json!({"kind": "ryueda.block", "format": 1, "name": "B"});
            for (k, y) in x.as_object().unwrap() {
                v[k] = y.clone();
            }
            v
        };
        let m = merge(
            Some(&block(
                json!({"ports": {"p": {"name": "SDA", "direction": "in"}}, "buses": {"b": {"name": "I2C", "nets": ["x"]}}}),
            )),
            &block(
                json!({"ports": {"p": {"name": "SDA2", "direction": "in"}}, "buses": {"b": {"name": "I2C", "nets": ["x", "y"]}}}),
            ),
            &block(
                json!({"ports": {"p": {"name": "SDA", "direction": "out"}}, "buses": {"b": {"name": "I2C", "nets": ["z"]}}}),
            ),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/buses/b/nets"]);
        assert_eq!(
            m.value["ports"]["p"],
            json!({"name": "SDA2", "direction": "out"})
        );
    }

    #[test]
    fn documents_merge_by_member_and_a_place_is_one_value() {
        let base = json!({"kind": "ryueda.board-document", "format": 1, "name": "F", "type": "fabrication",
            "sheets": {"s1": {"size": "ansi_b"}},
            "views": {"v1": {"sheet": "s1", "at": [1, 1], "content": "fabrication"}}});
        let mut ours = base.clone();
        ours["views"]["v1"]["at"] = json!([5, 1]);
        ours["fields"] = json!({"finish": "ENIG"});
        let mut theirs = base.clone();
        theirs["views"]["v1"]["scale"] = json!("2:1");
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(m.value["views"]["v1"]["at"], json!([5, 1]));
        assert_eq!(m.value["views"]["v1"]["scale"], "2:1");
        assert_eq!(m.value["fields"]["finish"], "ENIG");
        // Both sides moving a view conflict at its place, whole.
        theirs["views"]["v1"]["at"] = json!([1, 9]);
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/views/v1/at"]);
        assert_eq!(newest(crate::board::document::DOCUMENT_KIND), Some(1));
    }

    fn libcomp(footprints: Value) -> Value {
        json!({"kind": "ryueda.libcomp", "format": 1, "symbol": {"id": "r"}, "prefix": "R",
               "footprints": footprints})
    }

    /// Testbench nodes merge by ID (22.E): one side's `drv` and the
    /// other's `mid` are both kept, in base's order then ours, and the
    /// result is at format 2.
    #[test]
    fn testbench_nodes_merge_by_id() {
        let bench = |nodes: Value| {
            let mut v = crate::sim::bench::tests::i2c();
            if !nodes.as_array().unwrap().is_empty() {
                v["format"] = json!(2);
                v["nodes"] = nodes;
            }
            v
        };
        let base = bench(json!([]));
        let ours = bench(json!([{"id": "drv"}]));
        let theirs = bench(json!([{"id": "mid"}]));
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            m.value["nodes"],
            json!([{"id": "drv"}, {"id": "mid"}]),
            "{}",
            m.value
        );
        assert_eq!(m.value["format"], 2);
    }

    #[test]
    fn a_library_components_footprints_merge_by_footprint_in_order() {
        let base = libcomp(json!([{"footprint": {"id": "a"}}, {"footprint": {"id": "b"}}]));
        let ours = libcomp(
            json!([{"footprint": {"id": "a"}, "pins": {"1": ["2"]}}, {"footprint": {"id": "b"}}]),
        );
        let theirs = libcomp(
            json!([{"footprint": {"id": "a"}}, {"footprint": {"id": "b"}}, {"footprint": {"library": "l", "id": "c"}}]),
        );
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            m.value["footprints"],
            json!([{"footprint": {"id": "a"}, "pins": {"1": ["2"]}}, {"footprint": {"id": "b"}},
                   {"footprint": {"library": "l", "id": "c"}}])
        );
        // One pin map changed differently on each side: a conflict at that pin.
        let theirs = libcomp(
            json!([{"footprint": {"id": "a"}, "pins": {"1": ["3"]}}, {"footprint": {"id": "b"}}]),
        );
        let m = merge(Some(&base), &ours, &theirs);
        assert_eq!(
            m.conflicts.keys().collect::<Vec<_>>(),
            ["/footprints/a/pins/1"]
        );
        // Settled by a value, the list keeps its order and the record its rest.
        let plain = m.value.clone();
        let settled = settle(
            &plain,
            "/footprints/a/pins/1",
            Kind::Value,
            Some(json!(["4"])),
        );
        assert_eq!(
            settled["footprints"][0],
            json!({"footprint": {"id": "a"}, "pins": {"1": ["4"]}})
        );
        // The default footprint moved differently by each side: an order conflict.
        let ours = libcomp(json!([{"footprint": {"id": "b"}}, {"footprint": {"id": "a"}}]));
        let theirs = libcomp(
            json!([{"footprint": {"id": "a"}}, {"footprint": {"id": "b"}}, {"footprint": {"id": "d"}}]),
        );
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            m.value["footprints"],
            json!([{"footprint": {"id": "b"}}, {"footprint": {"id": "a"}}, {"footprint": {"id": "d"}}])
        );
        let settled = settle(
            &m.value,
            "/footprints/d",
            Kind::Order,
            Some(json!({"first": true})),
        );
        assert_eq!(settled["footprints"][0], json!({"footprint": {"id": "d"}}));
    }

    #[test]
    fn style_locks_are_a_set_and_rules_one_value() {
        let style = |locks: Value, rules: Value| json!({"kind": "ryueda.style", "format": 1, "locks": locks, "rules": rules});
        let m = merge(
            Some(&style(
                json!(["colour"]),
                json!([{"select": {}, "set": {"emphasis": true}}]),
            )),
            &style(json!(["colour", "dash"]), json!([])),
            &style(
                json!([]),
                json!([{"select": {}, "set": {"emphasis": false}}]),
            ),
        );
        assert_eq!(m.value["locks"], json!(["dash"]));
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/rules"]);
    }

    #[test]
    fn a_rooms_contour_and_parts_are_one_value_its_sides_a_set() {
        let sq = |w: i64| {
            json!({"start": [0, 0], "edges": [{"type": "line", "to": [w, 0]},
            {"type": "line", "to": [w, w]}, {"type": "line", "to": [0, 0]}]})
        };
        let room = |extra: Value| {
            let mut v = json!({"kind": crate::board::file::ROOM_KIND, "format": 1,
                "contour": sq(10), "parts": {"part": "U*"}});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let base = room(json!({"sides": ["top"]}));
        // One side makes it strict, the other adds a side and moves no
        // contour: both kept.
        let m = merge(
            Some(&base),
            &room(json!({"sides": ["top"], "strict": true})),
            &room(json!({"sides": ["bottom", "top"]})),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["strict"], true);
        assert_eq!(m.value["sides"], json!(["bottom", "top"]));
        // Two contours, or two parts queries: one value each, so they
        // conflict whole.
        let m = merge(
            Some(&base),
            &room(json!({"sides": ["top"], "contour": sq(20)})),
            &room(json!({"sides": ["top"], "contour": sq(30)})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/contour"]);
        let m = merge(
            Some(&base),
            &room(json!({"sides": ["top"], "parts": {"part": "U1"}})),
            &room(json!({"sides": ["top"], "parts": {"category": "ic"}})),
        );
        assert_eq!(m.conflicts.keys().collect::<Vec<_>>(), ["/parts"]);
        assert_eq!(newest(crate::board::file::ROOM_KIND), Some(1));
    }

    #[test]
    fn a_set_emptied_on_one_side_merges_with_one_added_to_on_the_other() {
        // Writers leave an empty set out: ours removed the last tag, so its
        // file has no `tags`; theirs added one. Removed by either, added by
        // either, either way round.
        let base = comp(json!({"tags": ["a"]}));
        let emptied = comp(json!({}));
        let added = comp(json!({"tags": ["a", "b"]}));
        for (o, t) in [(&emptied, &added), (&added, &emptied)] {
            let m = merge(Some(&base), o, t);
            assert!(m.is_clean(), "{:?}", m.conflicts);
            assert_eq!(m.value["tags"], json!(["b"]));
        }
        // Both emptied it: no `tags` at all, as a writer leaves it.
        let m = merge(Some(&base), &emptied, &emptied);
        assert!(m.is_clean() && m.value.get("tags").is_none(), "{}", m.value);
        // A file whose kind has sets but that never had one: none appears.
        let m = merge(
            Some(&comp(json!({}))),
            &comp(json!({})),
            &comp(json!({"value": "1k"})),
        );
        assert!(m.value.get("tags").is_none(), "{}", m.value);
        // `style.json`'s locks likewise.
        let style = |locks: Option<Value>| {
            let mut v = json!({"kind": "ryueda.style", "format": 1});
            if let Some(l) = locks {
                v["locks"] = l;
            }
            v
        };
        let m = merge(
            Some(&style(Some(json!(["colour"])))),
            &style(None),
            &style(Some(json!(["colour", "dash"]))),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(m.value["locks"], json!(["dash"]));
    }

    /// ryueda 16.I: weights merge by rule, a scoped preference is one
    /// value, and the merged file is at the lowest format that holds it.
    #[test]
    fn lint_preferences_merge_by_rule_and_scope() {
        let pref =
            |w: u64| json!({"priority": 1, "rule": "pcb_jog", "scope": {"net": "A"}, "weight": w});
        let other =
            || json!({"priority": 2, "rule": "pcb_bends", "scope": {"net": "B"}, "weight": 1});
        // A board's own, a project's and an organisation's file alike.
        let own = |p: Value| {
            let mut v = p;
            v["kind"] = json!(crate::board::lint::KIND);
            v
        };
        let project = |p: Value| json!({"kind": crate::lint::KIND, "board": p});
        let org = |p: Value| json!({"kind": crate::style::KIND, "lint": {"board": p}});
        type File<'a> = (&'a dyn Fn(Value) -> Value, &'a str);
        for (file, at) in [
            (&own as &dyn Fn(Value) -> Value, ""),
            (&project, "/board"),
            (&org, "/lint/board"),
        ] as [File; 3]
        {
            let of = |p: Value| {
                let mut v = file(p);
                v["format"] = json!(crate::conn::format_of(v["kind"].as_str().unwrap(), &v));
                v
            };
            let base = of(json!({"weights": {"pcb_jog": 1}, "scoped": {"a": pref(1)}}));
            // One edits a weight, the other adds a scope: both stand.
            let m = merge(
                Some(&base),
                &of(json!({"weights": {"pcb_jog": 1, "pcb_bends": 2}, "scoped": {"a": pref(1)}})),
                &of(json!({"weights": {"pcb_jog": 1}, "scoped": {"a": pref(1), "b": other()}})),
            );
            assert!(m.is_clean(), "{at}: {:?}", m.conflicts);
            assert_eq!(
                m.value.pointer(&format!("{at}/weights/pcb_bends")),
                Some(&json!(2))
            );
            assert_eq!(m.value.pointer(&format!("{at}/scoped/b")), Some(&other()));
            assert_eq!(m.value["format"], 2);
            // Two edits of one scoped preference are one conflict.
            let m = merge(
                Some(&base),
                &of(json!({"weights": {"pcb_jog": 1}, "scoped": {"a": pref(2)}})),
                &of(json!({"weights": {"pcb_jog": 1}, "scoped": {"a": {
                    "priority": 1, "rule": "pcb_jog", "scope": {"net": "C"}, "weight": 1}}})),
            );
            assert_eq!(
                m.conflicts.keys().collect::<Vec<_>>(),
                [&format!("{at}/scoped/a")]
            );
        }
        // The last scope taken out on one side: format 1 again.
        let of = |p: Value, format: u64| {
            let mut v = own(p);
            v["format"] = json!(format);
            v
        };
        let m = merge(
            Some(&of(
                json!({"weights": {"pcb_jog": 1}, "scoped": {"a": pref(1)}}),
                2,
            )),
            &of(json!({"weights": {"pcb_jog": 1}}), 1),
            &of(
                json!({"weights": {"pcb_jog": 4}, "scoped": {"a": pref(1)}}),
                2,
            ),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (&m.value["format"], &m.value["weights"]["pcb_jog"]),
            (&json!(1), &json!(4))
        );
    }

    #[test]
    fn files_added_twice_and_formats() {
        let m = merge(None, &comp(json!({})), &comp(json!({"refdes": "R2"})));
        assert_eq!(m.conflicts[""].kind, Kind::IdCollision);
        assert_eq!(m.conflicts[""].theirs, Some(comp(json!({"refdes": "R2"}))));
        let m = merge(None, &comp(json!({})), &comp(json!({})));
        assert!(m.is_clean());
        // The lowest format that holds the result: a tag dropped on one
        // side, the only thing format 2 held, gives format 1.
        let m = merge(
            Some(&comp(json!({"format": 2, "tags": ["a"]}))),
            &comp(json!({"format": 2, "tags": ["a"], "value": "1k"})),
            &comp(json!({})),
        );
        assert!(m.is_clean(), "{:?}", m.conflicts);
        assert_eq!(
            (m.value.get("tags"), m.value["format"].clone()),
            (None, json!(1))
        );
        let manifest = |p: Value| json!({"kind": "ryueda.project", "format": 2, "project": "x", "default_unit": "mm", "properties": p});
        let m = merge(
            Some(&manifest(json!({"a": "1"}))),
            &manifest(json!({"a": "1", "b": "2"})),
            &manifest(json!({"a": "1"})),
        );
        assert_eq!(
            m.value["format"], 2,
            "properties: {}",
            m.value["properties"]
        );
    }

    fn text(v: &Value) -> Vec<u8> {
        crate::canonical::to_string(v).into_bytes()
    }

    #[test]
    fn layouts_both_sides_changed_wait_for_the_status() {
        let layout = |x: i64| json!({"kind": "ryueda.layout", "format": 1, "placed": {"r1": {"sheet": "s1", "at": [x, 0]}}});
        let (out, outcome) = bytes(&text(&layout(0)), &text(&layout(1)), &text(&layout(2)));
        assert_eq!(outcome, Outcome::Conflicts(1));
        let v: Value = serde_json::from_slice(&out).unwrap();
        let record = value::record(&v);
        assert_eq!(record[""].kind, Kind::LayoutPending);
        assert_eq!(record[""].theirs, Some(layout(2)));
        assert_eq!(v["placed"], layout(1)["placed"]);
        // Only one side changed it: that side, canonical.
        let (out, outcome) = bytes(&text(&layout(0)), &text(&layout(0)), &text(&layout(2)));
        assert_eq!((out, outcome), (text(&layout(2)), Outcome::Clean));
        // A file that loads refuses the record until it is settled.
        let e = crate::schem::read_layout(
            &bytes(&text(&layout(0)), &text(&layout(1)), &text(&layout(2))).0,
            "blocks/b/layout.json",
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::MergeConflict);
    }

    #[test]
    fn what_isnt_a_file_this_build_reads_merges_as_lines() {
        let c = comp(json!({}));
        let newer = comp(json!({"format": 99}));
        let (out, outcome) = bytes(
            &text(&c),
            &text(&comp(json!({"refdes": "R2"}))),
            &text(&newer),
        );
        // Merged as lines: the two changes are lines apart, so both stay.
        assert_eq!(outcome, Outcome::Text(0));
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("\"format\": 99") && out.contains("\"R2\""),
            "{out}"
        );
        // One written by hand on one line still merges by value, canonical.
        let one_line = serde_json::to_vec(&comp(json!({"refdes": "R2"}))).unwrap();
        let (out, outcome) = bytes(&text(&c), &one_line, &text(&comp(json!({"value": "1k"}))));
        assert_eq!(outcome, Outcome::Clean);
        assert_eq!(out, text(&comp(json!({"refdes": "R2", "value": "1k"}))));
        // A kind changed on a side is one value.
        let net = json!({"kind": "ryueda.net", "format": 1, "name": "X"});
        let (out, outcome) = bytes(&text(&c), &text(&net), &text(&comp(json!({"value": "1k"}))));
        assert_eq!(outcome, Outcome::Conflicts(1));
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(value::record(&v)[""].kind, Kind::Value);
        // Both sides added one file differently: an ID collision.
        let (_, outcome) = bytes(b"", &text(&c), &text(&comp(json!({"refdes": "R9"}))));
        assert_eq!(outcome, Outcome::Conflicts(1));
    }
}
