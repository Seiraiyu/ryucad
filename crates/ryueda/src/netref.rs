//! One reading of the net text every command takes (ryueda 18.B, design
//! 1362): a flattened net's ID, with or without `<design>:` (`sda`,
//! `ch_a/sda`, `rail:vutgvrxr72`); `rail:` and a rail's ID, its exact
//! name, or its name in any case, in that order (`rail:GND`); or a flattened name, a rail's included (`GND`,
//! `ch_a/SDA`), exact case first, then any case. A name more than one
//! net has is `net_ambiguous`, listing each; text naming none is
//! `None`, which each command refuses with its own code (boards
//! `board_net_not_found`, schematics `net_not_found`, simulation
//! `sim_net_not_found`).

use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::netlist::Netlist;
use serde_json::json;
use std::collections::BTreeMap;

/// A net as every command names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRef {
    /// Its flattened ID (`<design>:…`).
    pub id: String,
    /// The ID less `<design>:`, as boards store it.
    pub local: String,
    /// Its flattened name.
    pub name: String,
    pub rail: Option<Id>,
}

/// A design's nets, for reading net text.
#[derive(Clone, Debug, Default)]
pub struct Index {
    design: String,
    nets: Vec<NetRef>,
    by_local: BTreeMap<String, usize>,
    exact: BTreeMap<String, Vec<usize>>,
    folded: BTreeMap<String, Vec<usize>>,
    /// A rail's ID, to its net.
    rail_ids: BTreeMap<String, usize>,
    /// A rail's name, exactly, to its nets.
    rail_names: BTreeMap<String, Vec<usize>>,
    /// A rail's lower-cased name, to its nets.
    rail_folded: BTreeMap<String, Vec<usize>>,
    /// Each block's occurrence paths (`""` for the root), for a block
    /// reference to a net (`breakout/sda`, ryueda 15.D).
    blocks: BTreeMap<String, Vec<String>>,
}

fn push(map: &mut BTreeMap<String, Vec<usize>>, k: String, i: usize) {
    let v = map.entry(k).or_default();
    if !v.contains(&i) {
        v.push(i);
    }
}

impl Index {
    /// The nets of a flattened design.
    pub fn of(nl: &Netlist) -> Index {
        let mut out = Index::from_nets(
            nl.design.as_str(),
            nl.nets
                .iter()
                .map(|n| (n.id.clone(), n.name.clone(), n.rail.clone())),
        );
        let prefix = format!("{}:", nl.design);
        out.blocks
            .entry(nl.root.to_string())
            .or_default()
            .push(String::new());
        for o in &nl.occurrences {
            let local = o.reference.strip_prefix(&prefix).unwrap_or(&o.reference);
            let path = local.rsplit_once('/').map_or("", |(p, _)| p).to_owned();
            let v = out.blocks.entry(o.block.to_string()).or_default();
            if !v.contains(&path) {
                v.push(path);
            }
        }
        out
    }

    /// The nets `(flattened ID, flattened name, rail)` of design `design`.
    pub fn from_nets(
        design: &str,
        nets: impl IntoIterator<Item = (String, String, Option<Id>)>,
    ) -> Index {
        let mut out = Index {
            design: design.to_owned(),
            ..Index::default()
        };
        let prefix = format!("{design}:");
        for (id, name, rail) in nets {
            let i = out.nets.len();
            let local = id.strip_prefix(&prefix).unwrap_or(&id).to_owned();
            out.by_local.insert(local.clone(), i);
            if let Some(r) = &rail {
                out.rail_ids.insert(r.as_str().to_owned(), i);
                push(&mut out.rail_names, name.clone(), i);
                push(&mut out.rail_folded, name.to_lowercase(), i);
            }
            push(&mut out.exact, name.clone(), i);
            push(&mut out.folded, name.to_lowercase(), i);
            out.nets.push(NetRef {
                id,
                local,
                name,
                rail,
            });
        }
        out
    }

    pub fn design(&self) -> &str {
        &self.design
    }

    pub fn nets(&self) -> &[NetRef] {
        &self.nets
    }

    /// The net `text` names: `None` for none, `net_ambiguous` for more
    /// than one.
    pub fn find(&self, text: &str) -> Result<Option<&NetRef>> {
        let local = text
            .strip_prefix(&format!("{}:", self.design))
            .unwrap_or(text);
        if let Some(&i) = self.by_local.get(local) {
            return Ok(Some(&self.nets[i]));
        }
        // A rail's ID, then its exact name, then its name in any case,
        // each its own map: an ID and a folded name never collide (#1757).
        if let Some(r) = local.strip_prefix("rail:") {
            if let Some(&i) = self.rail_ids.get(r) {
                return Ok(Some(&self.nets[i]));
            }
            if let Some(v) = self.rail_names.get(r) {
                return self.one(text, v);
            }
            let v = self.rail_folded.get(&r.to_lowercase());
            if let Some(n) = self.one(text, v.map_or(&[][..], Vec::as_slice))? {
                return Ok(Some(n));
            }
            // A rail's ID in another case (ryueda 15.D).
            let folded: Vec<usize> = self
                .rail_ids
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(r))
                .map(|(_, &i)| i)
                .collect();
            let got = self.one(text, &folded)?;
            if let Some(n) = got {
                spelled(text, n);
            }
            return Ok(got);
        }
        if let Some(v) = self.exact.get(local) {
            return self.one(text, v);
        }
        let v = self.folded.get(&local.to_lowercase());
        if let Some(n) = self.one(text, v.map_or(&[][..], Vec::as_slice))? {
            return Ok(Some(n));
        }
        self.other_form(text, local)
    }

    /// Net text in another form ryueda prints (ryueda 15.D, #1555):
    /// `rail/<id>` (how output writes a pin's rail), `<block>/rail:<id
    /// or name>`, a block reference (`breakout/sda`, `sensor/SDA` where
    /// the block is placed once), or an ID in another case (with a
    /// `ref_spelling` warning). What it was read as is answered as
    /// `resolved`.
    fn other_form(&self, text: &str, local: &str) -> Result<Option<&NetRef>> {
        let found = |n: &NetRef, w: Option<Error>| {
            crate::refs::note(text, &n.local, w);
        };
        if let Some(id) = local.strip_prefix("rail/") {
            let got = self.find(&format!("rail:{id}"))?;
            if let Some(n) = got {
                found(n, None);
            }
            return Ok(got);
        }
        if let Some((blk, rest)) = local.split_once('/') {
            if let Some(r) = rest.strip_prefix("rail:")
                && self.blocks.contains_key(blk)
            {
                let got = self.find(&format!("rail:{r}"))?;
                if let Some(n) = got {
                    found(n, None);
                }
                return Ok(got);
            }
            if let Some(paths) = self.blocks.get(blk)
                && !rest.contains('/')
            {
                let mut hits = Vec::new();
                for path in paths {
                    let key = if path.is_empty() {
                        rest.to_owned()
                    } else {
                        format!("{path}/{rest}")
                    };
                    let one = match self.by_local.get(&key) {
                        Some(&i) => vec![i],
                        None => match self.exact.get(&key) {
                            Some(v) => v.clone(),
                            None => self
                                .folded
                                .get(&key.to_lowercase())
                                .cloned()
                                .unwrap_or_default(),
                        },
                    };
                    for i in one {
                        if !hits.contains(&i) {
                            hits.push(i);
                        }
                    }
                }
                let got = self.one(text, &hits)?;
                if let Some(n) = got {
                    found(n, None);
                }
                return Ok(got);
            }
        }
        // An ID in another case.
        let folded: Vec<usize> = self
            .by_local
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(local))
            .map(|(_, &i)| i)
            .collect();
        let got = self.one(text, &folded)?;
        if let Some(n) = got {
            spelled(text, n);
        }
        Ok(got)
    }

    /// [`find`](Self::find), with `none` the refusal for text naming no net.
    pub fn resolve(&self, text: &str, none: impl FnOnce() -> Error) -> Result<&NetRef> {
        self.find(text)?.ok_or_else(none)
    }

    /// The name of the net whose ID (flattened or local) is `id`.
    pub fn name_of(&self, id: &str) -> Option<&str> {
        let local = id.strip_prefix(&format!("{}:", self.design)).unwrap_or(id);
        self.by_local
            .get(local)
            .map(|&i| self.nets[i].name.as_str())
    }

    /// Each net's name by its local ID.
    pub fn names(&self) -> BTreeMap<String, String> {
        self.nets
            .iter()
            .map(|n| (n.local.clone(), n.name.clone()))
            .collect()
    }

    fn one(&self, text: &str, hits: &[usize]) -> Result<Option<&NetRef>> {
        match hits {
            [] => Ok(None),
            [i] => Ok(Some(&self.nets[*i])),
            many => {
                let nets: Vec<&NetRef> = many.iter().map(|i| &self.nets[*i]).collect();
                Err(ambiguous(text, &nets).with("design", &self.design))
            }
        }
    }
}

/// Records that `text` was read as `n` by an ID in another case, with
/// the `ref_spelling` warning naming the exact spelling.
fn spelled(text: &str, n: &NetRef) {
    let w = Error::new(
        Code::RefSpelling,
        format!(
            "{text} is read as {}: net IDs are matched in any case, the exact spelling is {}",
            n.local, n.local
        ),
    )
    .with("given", text)
    .with("canonical", &n.local);
    crate::refs::note(text, &n.local, Some(w));
}

/// `net_ambiguous`: `text` names each of `nets`.
pub fn ambiguous(text: &str, nets: &[&NetRef]) -> Error {
    let mut nets: Vec<&NetRef> = nets.to_vec();
    nets.sort_by(|a, b| a.id.cmp(&b.id));
    let list: Vec<String> = nets
        .iter()
        .map(|n| format!("{} ({})", n.name, n.id))
        .collect();
    Error::new(
        Code::NetAmbiguous,
        format!(
            "{text} names {} nets: {}; give one by its ID",
            nets.len(),
            list.join(", ")
        ),
    )
    .with("reference", text)
    .with(
        "nets",
        nets.iter()
            .map(|n| json!({"id": n.id, "name": n.name}))
            .collect::<Vec<_>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;

    fn index() -> Index {
        let r = |s: &str| Some(Id::parse(s, "rail").unwrap());
        Index::from_nets(
            "d",
            [
                ("d:rail:vutgvrxr72".into(), "GND".into(), r("vutgvrxr72")),
                ("d:rail:i5wsvrhnoy".into(), "+5V".into(), r("i5wsvrhnoy")),
                ("d:a0".into(), "A0".into(), None),
                ("d:ch_a/sda".into(), "ch_a/SDA".into(), None),
                ("d:ch_b/sda".into(), "ch_b/SDA".into(), None),
                ("d:k1".into(), "SDA".into(), None),
                ("d:k2".into(), "SDA".into(), None),
                ("d:k3".into(), "en".into(), None),
                ("d:k4".into(), "EN".into(), None),
            ],
        )
    }

    #[test]
    fn ids_rails_then_names() {
        let x = index();
        let id = |t: &str| x.find(t).unwrap().map(|n| n.local.clone());
        assert_eq!(id("a0").as_deref(), Some("a0"));
        assert_eq!(id("d:a0").as_deref(), Some("a0"));
        assert_eq!(id("rail:vutgvrxr72").as_deref(), Some("rail:vutgvrxr72"));
        assert_eq!(id("d:rail:i5wsvrhnoy").as_deref(), Some("rail:i5wsvrhnoy"));
        assert_eq!(id("rail:+5V").as_deref(), Some("rail:i5wsvrhnoy"));
        assert_eq!(id("rail:gnd").as_deref(), Some("rail:vutgvrxr72"));
        // A rail by its bare name: its flattened name (departure 1).
        assert_eq!(id("GND").as_deref(), Some("rail:vutgvrxr72"));
        assert_eq!(id("A0").as_deref(), Some("a0"));
        assert_eq!(id("ch_a/SDA").as_deref(), Some("ch_a/sda"));
        // Exact case first: `en` and `EN` are two nets.
        assert_eq!(id("en").as_deref(), Some("k3"));
        assert_eq!(id("EN").as_deref(), Some("k4"));
        assert_eq!(id("ch_b/sda").as_deref(), Some("ch_b/sda"));
        assert_eq!(id("nope"), None);
        // `rail:` searches rails only.
        assert_eq!(id("rail:A0"), None);
        assert_eq!(x.name_of("k1"), Some("SDA"));
        assert_eq!(x.name_of("d:k1"), Some("SDA"));
    }

    #[test]
    fn a_rail_named_like_another_rails_id_is_found_by_name() {
        // Rail "GND" (ID gnd) renamed "AGND", then a new rail "GND" (ID
        // gnd-2): `rail:GND` is the new one, not ambiguous (#1757).
        let r = |s: &str| Some(Id::parse(s, "rail").unwrap());
        let x = Index::from_nets(
            "d",
            [
                ("d:rail:gnd".into(), "AGND".into(), r("gnd")),
                ("d:rail:gnd-2".into(), "GND".into(), r("gnd-2")),
            ],
        );
        let id = |t: &str| x.find(t).unwrap().map(|n| n.local.clone());
        assert_eq!(id("rail:GND").as_deref(), Some("rail:gnd-2"));
        assert_eq!(id("rail:gnd").as_deref(), Some("rail:gnd"), "an ID first");
        assert_eq!(id("rail:agnd").as_deref(), Some("rail:gnd"), "names fold");
        assert_eq!(id("rail:Gnd").as_deref(), Some("rail:gnd-2"));
    }

    #[test]
    fn a_shared_name_is_ambiguous_listing_each() {
        let e = index().find("SDA").unwrap_err();
        assert_eq!(e.code, Code::NetAmbiguous);
        assert!(
            e.message.contains("d:k1") && e.message.contains("d:k2"),
            "{}",
            e.message
        );
        let nets = &e.details["nets"];
        assert_eq!(nets.as_array().unwrap().len(), 2);
        assert_eq!(nets[0]["id"], "d:k1");
        assert_eq!(nets[0]["name"], "SDA");
        assert_eq!(e.details["design"], "d");
        // `Sda` matches no exact name and two folded ones.
        assert_eq!(index().find("Sda").unwrap_err().code, Code::NetAmbiguous);
    }
}
