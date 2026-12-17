//! Feature results as the disk cache holds them: ryucad's own data
//! around ryukei's encodings of each body, its journal and every place a
//! join, cut or hole applied its body (see [`ryukei::codec`]).
//!
//! A body-making feature's entry is its [`Made`]: each solid's founder
//! and [`Built`] (the body, the journal, the origins as JSON, the hash),
//! the hash, what it applied, if anything, a feature's report (an
//! import's, a fill's, a draft's angles), and an unfold's flat, written only when it has one (so every other entry keeps
//! its bytes), and a hole's other tools, after its places, only when it
//! has any; then, only for a placed import, its solids' sources (#813).
//! A tool's entry is its own
//! body's `Built`. Integers are little-endian, byte strings length-first.
//! Anything that doesn't read back exactly is `None`: a miss.

use crate::doc::id::Id;
use crate::doc::solid::Operation;
use crate::rebuild::{Applied, Built, Flat, FlatBend, Made};
use ryukei::name::Name;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(&(b.len() as u64).to_le_bytes());
        self.0.extend_from_slice(b);
    }

    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }

    fn flag(&mut self, f: bool) {
        self.0.push(u8::from(f));
    }

    fn built(&mut self, b: &Built) {
        self.bytes(&ryukei::codec::encode_body(&b.body));
        self.bytes(&ryukei::codec::encode_journal(&b.journal));
        self.bytes(&serde_json::to_vec(b.origins.as_ref()).expect("JSON values serialize"));
        self.str(&b.hash);
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let (n, rest) = self.0.split_first_chunk::<8>()?;
        let n = usize::try_from(u64::from_le_bytes(*n)).ok()?;
        if rest.len() < n {
            return None;
        }
        let (b, rest) = rest.split_at(n);
        self.0 = rest;
        Some(b)
    }

    fn str(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.bytes()?).ok()
    }

    fn id(&mut self) -> Option<Id> {
        Id::parse(self.str()?, "feature").ok()
    }

    fn byte(&mut self) -> Option<u8> {
        let (&b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(b)
    }

    fn flag(&mut self) -> Option<bool> {
        let (&f, rest) = self.0.split_first()?;
        self.0 = rest;
        match f {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn count(&mut self) -> Option<usize> {
        let (n, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        let n = u32::from_le_bytes(*n) as usize;
        // Every item takes at least eight bytes.
        (n.saturating_mul(8) <= self.0.len()).then_some(n)
    }

    /// A u32 as it is (an index, not a count of items to follow).
    fn count_value(&mut self) -> Option<usize> {
        let (n, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*n) as usize)
    }

    fn name(&mut self) -> Option<Name> {
        let (n, rest) = self.0.split_first_chunk::<16>()?;
        self.0 = rest;
        Some(Name::from_u128(u128::from_le_bytes(*n)))
    }

    fn names(&mut self) -> Option<Vec<Name>> {
        let n = self.count()?;
        (0..n).map(|_| self.name()).collect()
    }

    fn flat(&mut self) -> Option<Flat> {
        let unfold = self.id()?;
        let map = ryukei::codec::decode_flat_map(self.bytes()?).ok()?;
        let pattern = ryukei::codec::decode_flat_pattern(self.bytes()?).ok()?;
        let n = self.count()?;
        let mut bends = Vec::with_capacity(n);
        for _ in 0..n {
            bends.push(FlatBend {
                name: self.name()?,
                inner: self.names()?,
                outer: self.names()?,
                allowance: self.str()?.to_owned(),
            });
        }
        let partial = self.flag()?;
        Some(Flat {
            unfold,
            map,
            pattern,
            bends,
            partial,
        })
    }

    fn built(&mut self) -> Option<Built> {
        let body = ryukei::codec::decode_body(self.bytes()?).ok()?;
        let journal = ryukei::codec::decode_journal(self.bytes()?).ok()?;
        let origins: BTreeMap<String, &serde_json::value::RawValue> =
            serde_json::from_slice(self.bytes()?).ok()?;
        Some(Built {
            body,
            journal,
            origins: Arc::new(crate::rebuild::Origins::from_raw(origins)?),
            hash: self.str()?.to_owned(),
            reference: false,
            moved: None,
        })
    }

    fn end(&self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

impl Writer {
    fn count(&mut self, n: usize) {
        self.0
            .extend_from_slice(&u32::try_from(n).expect("fewer than 2^32").to_le_bytes());
    }

    fn name(&mut self, n: Name) {
        self.0.extend_from_slice(&n.to_u128().to_le_bytes());
    }

    fn names(&mut self, ns: &[Name]) {
        self.count(ns.len());
        for n in ns {
            self.name(*n);
        }
    }

    fn flat(&mut self, f: &Flat) {
        self.str(f.unfold.as_str());
        self.bytes(&ryukei::codec::encode_flat_map(&f.map));
        self.bytes(&ryukei::codec::encode_flat_pattern(&f.pattern));
        self.count(f.bends.len());
        for b in &f.bends {
            self.name(b.name);
            self.names(&b.inner);
            self.names(&b.outer);
            self.str(&b.allowance);
        }
        self.flag(f.partial);
    }
}

/// What a failure's payload starts with: a count no `encode_made` writes
/// (a feature's solids number fewer than 2^32 - 1, and every item takes
/// eight bytes), so `decode_made` refuses it and an earlier build, which
/// never shares an identity with this one anyway, reads it as a bad entry.
const FAILURE: &[u8] = b"\xff\xff\xff\xffryucad.failure.1\n";

/// A feature's refusal as an entry's payload: the error as JSON (#503).
pub fn encode_failure(e: &crate::error::Error) -> Vec<u8> {
    let mut out = FAILURE.to_vec();
    out.extend(serde_json::to_vec(e).expect("an error writes as JSON"));
    out
}

/// A refusal [`encode_failure`] wrote, or `None` for anything else.
pub fn decode_failure(bytes: &[u8]) -> Option<crate::error::Error> {
    serde_json::from_slice(bytes.strip_prefix(FAILURE)?).ok()
}

/// What starts the sources a placed import's solids are meshed from
/// (#813), after everything else: eight bytes of 0xff, which no length
/// is, so a flat (whose first field is its unfold's ID, length first)
/// can't start so, and an older ryucad reads an entry carrying them as a
/// miss.
const SOURCES: &[u8] = b"\xff\xff\xff\xff\xff\xff\xff\xffryucad.sources.1\n";

/// What starts a feature's warnings (ryucad 36), after everything else
/// and only when there are some: eight bytes of 0xfe, which no length
/// is, so a flat can't start so, and an entry without warnings keeps its
/// bytes.
const WARNINGS: &[u8] = b"\xfe\xfe\xfe\xfe\xfe\xfe\xfe\xferyucad.warnings.1\n";

/// A feature's solids as an entry's payload.
pub fn encode_made(m: &Made) -> Vec<u8> {
    let mut w = Writer::default();
    w.count(m.solids.len());
    for (id, b) in &m.solids {
        w.str(id.as_str());
        w.built(b);
    }
    w.str(&m.hash);
    match &m.applied {
        None => w.flag(false),
        Some(a) => {
            w.flag(true);
            w.built(&a.body);
            w.str(a.operation.as_str());
            w.count(a.places.len());
            for (i, (point, r)) in a.places.iter().enumerate() {
                // Bit 1: a point follows; bit 2: the place has a tool of
                // its own, after the places (never set before 28.B); bit
                // 4: the place is claimed (never set before 46.B).
                let other = a.others.iter().any(|(j, _)| *j == i);
                let claimed = a.claimed.contains(&i);
                w.0.push(
                    u8::from(point.is_some())
                        | if other { 2 } else { 0 }
                        | if claimed { 4 } else { 0 },
                );
                if let Some(p) = point {
                    w.str(p.as_str());
                }
                w.bytes(&ryukei::codec::encode_rigid(r));
            }
            for (_, b) in &a.others {
                w.built(b);
            }
            w.str(&a.hash);
        }
    }
    match &m.report {
        None => w.flag(false),
        Some(v) => {
            w.flag(true);
            w.bytes(&serde_json::to_vec(v.as_ref()).expect("JSON values serialize"));
        }
    }
    // A flat only where there is one: every other entry keeps its bytes.
    if let Some(f) = &m.flat {
        w.flat(f);
    }
    // The sources of moved solids, only where there are any: every other
    // entry keeps its bytes. Inserts are never on disk, so only a placed
    // import's solids have one.
    let moved: Vec<(usize, &crate::rebuild::Moved)> = m
        .solids
        .iter()
        .enumerate()
        .filter_map(|(k, (_, b))| Some((k, b.moved.as_deref()?)))
        .collect();
    if !moved.is_empty() {
        w.0.extend_from_slice(SOURCES);
        w.count(moved.len());
        for (k, mv) in moved {
            w.count(k);
            w.bytes(&ryukei::codec::encode_body(&mv.source.body));
            w.str(&mv.source.hash);
            w.bytes(&ryukei::codec::encode_rigid(&mv.pose));
        }
    }
    if !m.warnings.is_empty() {
        w.0.extend_from_slice(WARNINGS);
        w.bytes(&serde_json::to_vec(&m.warnings).expect("JSON values serialize"));
    }
    w.0
}

/// A moved solid's source as an entry holds it: the solid's index, the
/// unplaced body, its shape hash and the pose.
type Source = (usize, ryukei::topo::Body, String, ryukei::geom::Rigid);

/// The solids an entry's payload holds, or `None` if it doesn't decode.
/// Moved solids' sources are read and left (see [`decode_made_for`]).
pub fn decode_made(bytes: &[u8]) -> Option<Made> {
    decode(bytes).map(|(m, _)| m)
}

/// [`decode_made`] for `feature`'s entry, its solids' sources joined
/// again (#813): a placed import's solids are moved from the file's
/// bodies, sized by `feature`. A placed import's entry with no sources
/// (an older ryucad's) is `None`, a miss, so it is healed once again
/// rather than meshed whole.
pub fn decode_made_for(bytes: &[u8], feature: &crate::doc::files::Feature) -> Option<Made> {
    let (mut m, sources) = decode(bytes)?;
    let placed = feature.import().is_some_and(|i| i.place.is_some());
    if placed && sources.len() != m.solids.len() {
        return None;
    }
    let shared = Arc::new(feature.clone());
    for (k, body, hash, pose) in sources {
        let (_, b) = m.solids.get_mut(k)?;
        let mut placed_body = (**b).clone();
        placed_body.moved = Some(Arc::new(crate::rebuild::Moved {
            source: Arc::new(Built {
                body,
                journal: Default::default(),
                origins: Default::default(),
                hash,
                reference: placed_body.reference,
                moved: None,
            }),
            feature: Arc::clone(&shared),
            pose,
        }));
        *b = Arc::new(placed_body);
    }
    Some(m)
}

fn decode(bytes: &[u8]) -> Option<(Made, Vec<Source>)> {
    let mut r = Reader(bytes);
    let n = r.count()?;
    let mut solids = Vec::with_capacity(n);
    for _ in 0..n {
        let id = r.id()?;
        solids.push((id, Arc::new(r.built()?)));
    }
    let hash = r.str()?.to_owned();
    let applied = if r.flag()? {
        let body = Arc::new(r.built()?);
        let operation = Operation::parse(r.str()?)?;
        let n = r.count()?;
        let mut places = Vec::with_capacity(n);
        let mut marked = Vec::new();
        let mut claimed = Vec::new();
        for i in 0..n {
            let byte = r.byte()?;
            if byte > 7 {
                return None;
            }
            let point = if byte & 1 == 1 { Some(r.id()?) } else { None };
            if byte & 2 == 2 {
                marked.push(i);
            }
            if byte & 4 == 4 {
                claimed.push(i);
            }
            let rigid = ryukei::codec::decode_rigid(r.bytes()?).ok()?;
            places.push((point, rigid));
        }
        let mut others = Vec::with_capacity(marked.len());
        for i in marked {
            others.push((i, Arc::new(r.built()?)));
        }
        let hash = r.str()?.to_owned();
        Some(Arc::new(Applied {
            body,
            operation,
            places,
            others,
            claimed,
            hash,
        }))
    } else {
        None
    };
    let import: Option<Arc<serde_json::Value>> = if r.flag()? {
        Some(Arc::new(serde_json::from_slice(r.bytes()?).ok()?))
    } else {
        None
    };
    let flat = if r.0.is_empty() || r.0.starts_with(SOURCES) || r.0.starts_with(WARNINGS) {
        None
    } else {
        Some(Arc::new(r.flat()?))
    };
    let mut sources = Vec::new();
    if let Some(rest) = r.0.strip_prefix(SOURCES) {
        r.0 = rest;
        let n = r.count()?;
        for _ in 0..n {
            let k = r.count_value()?;
            let body = ryukei::codec::decode_body(r.bytes()?).ok()?;
            let hash = r.str()?.to_owned();
            let pose = ryukei::codec::decode_rigid(r.bytes()?).ok()?;
            sources.push((k, body, hash, pose));
        }
    }
    let mut warnings = Vec::new();
    if let Some(rest) = r.0.strip_prefix(WARNINGS) {
        r.0 = rest;
        warnings = serde_json::from_slice(r.bytes()?).ok()?;
    }
    r.end()?;
    // A reference's entry says so in its report; nothing else holds one
    // (nothing acts on a reference), so the bytes don't need to.
    let reference = import.as_ref().is_some_and(|v| v["mode"] == "reference");
    let solids = if reference {
        solids
            .into_iter()
            .map(|(id, b)| {
                let mut b = Arc::try_unwrap(b).unwrap_or_else(|b| (*b).clone());
                b.reference = true;
                (id, Arc::new(b))
            })
            .collect()
    } else {
        solids
    };
    Some((
        Made {
            solids,
            hash,
            applied,
            report: import,
            flat,
            encoded: Default::default(),
            inserted: None,
            warnings,
        },
        sources,
    ))
}

/// A tool's own body as an entry's payload.
pub fn encode_built(b: &Built) -> Vec<u8> {
    let mut w = Writer::default();
    w.built(b);
    w.0
}

/// The tool body an entry's payload holds, or `None`.
pub fn decode_built(bytes: &[u8]) -> Option<Built> {
    let mut r = Reader(bytes);
    let b = r.built()?;
    r.end()?;
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, fresh};
    use serde_json::json;

    #[test]
    fn an_entrys_warnings_come_back_and_none_adds_no_bytes() {
        let warned = Made {
            warnings: vec![json!({"code": "feature_no_effect", "part": "p",
                                  "feature": "c", "tool": "c", "target": "a"})],
            ..Made::new(Vec::new())
        };
        let back = decode_made(&encode_made(&warned)).expect("decodes");
        assert_eq!(back.warnings, warned.warnings);
        // Without warnings an entry keeps the bytes it had.
        let plain = encode_made(&Made::new(Vec::new()));
        assert!(!plain.windows(WARNINGS.len()).any(|w| w == WARNINGS));
        assert!(decode_made(&plain).expect("decodes").warnings.is_empty());
    }

    /// A plate with a hole and a row of three more: a solid, a hole that
    /// applied its own body at a point, and a pattern.
    fn made() -> Vec<Made> {
        let (_dir, mut s) = fresh();
        let add = |s: &mut crate::session::Session, v: serde_json::Value| {
            call(s, "feature.add", v).unwrap();
        };
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        add(
            &mut s,
            json!({"part": "p", "type": "box", "id": "plate",
                   "params": {"x": 40, "y": 30, "z": 5}}),
        );
        add(
            &mut s,
            json!({"part": "p", "type": "sketch", "id": "s",
                   "placement": {"origin": [0, 0, 5]}}),
        );
        let ops = json!([
            {"op": "add", "type": "point", "at": [10, 10]},
            {"op": "add", "type": "fix", "a": "p1"},
        ]);
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": ops}),
        )
        .unwrap();
        add(
            &mut s,
            json!({"part": "p", "type": "hole", "id": "h", "sketch": "s",
                   "diameter": 3, "depth": "through_all"}),
        );
        add(
            &mut s,
            json!({"part": "p", "type": "pattern", "id": "row", "features": ["h"],
                   "direction": "x", "spacing": 5, "count": 3}),
        );
        let r = s.rebuilt(&Id::parse("p", "part").unwrap()).unwrap();
        r.features
            .iter()
            .filter_map(|(id, o)| match o {
                Ok(crate::rebuild::Output::Solids(m)) => Some(m.as_ref().clone()),
                Ok(_) => None,
                Err(e) => panic!("{id}: {e:?}"),
            })
            .collect()
    }

    fn same(a: &Made, b: &Made) {
        assert_eq!(a.hash, b.hash);
        assert_eq!(a.solids.len(), b.solids.len());
        for ((ia, ba), (ib, bb)) in a.solids.iter().zip(&b.solids) {
            assert_eq!(ia, ib);
            assert_eq!(ba.body.dump(), bb.body.dump());
            assert_eq!(ba.journal, bb.journal);
            assert_eq!(ba.origins, bb.origins);
            assert_eq!(ba.hash, bb.hash);
        }
        match (&a.applied, &b.applied) {
            (None, None) => {}
            (Some(x), Some(y)) => {
                assert_eq!(x.body.body.dump(), y.body.body.dump());
                assert_eq!(x.operation, y.operation);
                assert_eq!(x.places, y.places);
                assert_eq!(x.claimed, y.claimed);
                assert_eq!(x.hash, y.hash);
                assert_eq!(x.others.len(), y.others.len());
                for ((i, a), (j, b)) in x.others.iter().zip(&y.others) {
                    assert_eq!(i, j);
                    assert_eq!(a.body.dump(), b.body.dump());
                    assert_eq!(a.hash, b.hash);
                }
            }
            _ => panic!("applied differs"),
        }
    }

    #[test]
    fn a_holes_other_tools_come_back_and_old_entries_read_as_before() {
        let made = made();
        // BLAKE3 of the bytes the writer gave these entries before 28.B:
        // an Applied with no other tools still writes exactly them, so
        // every entry written before reads back as it did.
        const OLD: [&str; 3] = [
            "9c2ed2263b1174e8830a3d88fb7cc25f4b0dfb2cb71ca1d0d55c7e001c27368b",
            "5e34c269d35631ce16378ec14dd1e762b219b08382155cddbebb914f63b884e6",
            "7c803faf03b4e2808624469cb0bc50a5c08efdc8857896ba7d2be0fcb937fbcc",
        ];
        for (m, old) in made.iter().zip(OLD) {
            let bytes = encode_made(m);
            assert_eq!(blake3::hash(&bytes).to_hex().as_str(), old);
            let back = decode_made(&bytes).unwrap();
            assert!(back.applied.as_ref().is_none_or(|a| a.others.is_empty()));
        }
        // A hole with a tool of its own at its second place.
        let mut m = made[1].clone();
        let a = m.applied.clone().unwrap();
        let mut places = a.places.clone();
        places.push(places[0].clone());
        let other = Arc::clone(&made[0].solids[0].1);
        m.applied = Some(Arc::new(Applied {
            places,
            others: vec![(1, other)],
            ..(*a).clone()
        }));
        let bytes = encode_made(&m);
        let back = decode_made(&bytes).unwrap();
        same(&m, &back);
        assert_eq!(back.applied.as_ref().unwrap().others.len(), 1);
        assert_eq!(encode_made(&back), bytes);
    }

    #[test]
    fn claimed_places_come_back() {
        // A hole whose place threads a bore already there (ryucad 46.B):
        // bit 4 of its place's byte, and its hash moved.
        let made = made();
        let mut m = made[1].clone();
        let a = m.applied.clone().unwrap();
        m.applied = Some(Arc::new((*a).clone().claiming(vec![0])));
        let bytes = encode_made(&m);
        let back = decode_made(&bytes).unwrap();
        same(&m, &back);
        let b = back.applied.as_ref().unwrap();
        assert_eq!(b.claimed, [0]);
        assert_eq!(b.hash, m.applied.as_ref().unwrap().hash);
        assert_ne!(b.hash, a.hash, "claiming moves the hash");
        assert_eq!(encode_made(&back), bytes);
    }

    #[test]
    fn solids_and_what_they_applied_come_back_exactly() {
        let made = made();
        assert_eq!(made.len(), 3, "the plate, the hole and the pattern");
        assert!(made[1].applied.is_some());
        for m in &made {
            let bytes = encode_made(m);
            let back = decode_made(&bytes).unwrap();
            same(m, &back);
            assert_eq!(encode_made(&back), bytes);
        }
        let tool = &made[1].applied.as_ref().unwrap().body;
        let back = decode_built(&encode_built(tool)).unwrap();
        assert_eq!(back.body.dump(), tool.body.dump());
        assert_eq!(back.hash, tool.hash);
    }

    #[test]
    fn a_drafts_entry_keeps_its_report_and_is_no_reference() {
        let body = ryukei::primitive::block(
            ryukei::name::OpKey::from_bytes(b"t"),
            0.01,
            0.01,
            0.01,
            &ryukei::geom::Rigid::IDENTITY,
        )
        .unwrap()
        .0;
        let id = Id::parse("d", "feature").unwrap();
        let b = crate::rebuild::finish(
            &id,
            "draft",
            (body, Default::default()),
            crate::rebuild::Origins::default(),
        )
        .unwrap();
        let rep = json!({"target": "b", "hinge": "parting",
            "angles": [{"face": "0123456789abcdef0123456789abcdef",
                        "least": 0.0349, "greatest": 0.0351, "asked": 0.0349}]});
        let made = Made {
            report: Some(Arc::new(rep.clone())),
            ..Made::new(vec![(Id::parse("b", "feature").unwrap(), Arc::new(b))])
        };
        let back = decode_made(&encode_made(&made)).unwrap();
        assert_eq!(back.report.as_deref(), Some(&rep));
        assert!(!back.solids[0].1.reference);
    }

    #[test]
    fn a_references_entry_comes_back_a_reference() {
        let body = ryukei::primitive::block(
            ryukei::name::OpKey::from_bytes(b"t"),
            0.01,
            0.01,
            0.01,
            &ryukei::geom::Rigid::IDENTITY,
        )
        .unwrap()
        .0;
        let id = Id::parse("i", "feature").unwrap();
        let mut b = crate::rebuild::finish_reference(
            &id,
            (body, Default::default()),
            crate::rebuild::Origins::default(),
        )
        .unwrap();
        assert!(b.reference);
        let made = Made {
            report: Some(Arc::new(json!({"mode": "reference"}))),
            ..Made::new(vec![(id.clone(), Arc::new(b.clone()))])
        };
        let back = decode_made(&encode_made(&made)).unwrap();
        assert!(back.solids[0].1.reference);
        // The same entry without the report's mode is a solid's.
        b.reference = false;
        let plain = Made::new(vec![(id, Arc::new(b))]);
        let back = decode_made(&encode_made(&plain)).unwrap();
        assert!(!back.solids[0].1.reference);
        // A reference's bytes are a solid's but for the report.
        assert_eq!(
            encode_built(&back.solids[0].1),
            encode_built(&made.solids[0].1)
        );
    }

    /// A placed import's solid, moved from the file's body: the source
    /// comes back exactly, with the feature the caller gives; an entry
    /// with no sources (an older ryucad's) is a miss for a placed import.
    #[test]
    fn a_moved_solids_source_comes_back() {
        let made = made();
        let mut m = made[0].clone();
        let (key, b) = m.solids[0].clone();
        let pose = ryukei::geom::Rigid::translation(ryukei::geom::Vector3::new(0.01, 0.0, 0.0));
        let feature = crate::doc::files::Feature::Import(crate::doc::import::Import {
            file: crate::doc::import::FileRef {
                path: "imports/f.step".into(),
                blake3: "00".repeat(32),
            },
            product: None,
            body: 0,
            mode: None,
            place: Some(crate::doc::import::Place {
                pose: crate::assembly::rigid_pose(&pose),
                via: Vec::new(),
            }),
        });
        let source = Built {
            hash: crate::import::shape_hash(&b.body),
            moved: None,
            ..(*b).clone()
        };
        let placed = Built {
            moved: Some(Arc::new(crate::rebuild::Moved {
                source: Arc::new(source),
                feature: Arc::new(feature.clone()),
                pose,
            })),
            ..(*b).clone()
        };
        m.solids[0] = (key, Arc::new(placed));
        let bytes = encode_made(&m);
        // Without the feature, the entry reads as before, the sources left.
        same(&m, &decode_made(&bytes).unwrap());
        let back = decode_made_for(&bytes, &feature).unwrap();
        let (want, got) = (
            m.solids[0].1.moved.as_ref().unwrap(),
            back.solids[0].1.moved.as_ref().unwrap(),
        );
        assert_eq!(got.source.body.dump(), want.source.body.dump());
        assert_eq!(got.source.hash, want.source.hash);
        assert_eq!(got.pose.rotation_matrix(), want.pose.rotation_matrix());
        assert_eq!(got.pose.translation_part(), want.pose.translation_part());
        assert_eq!(encode_made(&back), bytes);
        // An older entry, no sources: a miss for a placed import, read as
        // ever for anything else.
        let old = encode_made(&made[0]);
        assert!(decode_made_for(&old, &feature).is_none());
        let unplaced = crate::doc::files::Feature::Import(match &feature {
            crate::doc::files::Feature::Import(i) => crate::doc::import::Import {
                place: None,
                ..i.clone()
            },
            _ => unreachable!(),
        });
        assert!(decode_made_for(&old, &unplaced).is_some());
        // Cut short anywhere in the sources: a miss.
        for n in old.len()..bytes.len() {
            assert!(decode_made_for(&bytes[..n], &feature).is_none(), "{n}");
        }
    }

    #[test]
    fn anything_else_is_a_miss() {
        let m = &made()[1];
        let bytes = encode_made(m);
        for n in (0..bytes.len()).step_by(97) {
            assert!(decode_made(&bytes[..n]).is_none(), "{n}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(decode_made(&longer).is_none());
        assert!(decode_built(&bytes).is_none());
    }
}
