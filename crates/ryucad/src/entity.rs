//! Entity references: one text form for a face, edge or vertex everywhere
//! (selections, highlights, renders, the app's "copy reference"):
//! `<part>/<feature>/<name>`, with `<name>` the 32 hex digits of the
//! entity's stable name, as `inspect` prints it. In a sketch, which has no
//! body, the third part is a sketch entity's ID: `<part>/<sketch>/<entity>`.
//!
//! In an assembly an entity is reached through the instances that place
//! it: `<assembly>/<instance>[/<instance>…]/<solid>/<name>`, and a whole
//! occurrence (or every occurrence a subassembly's instance places) is
//! `<assembly>/<instance>[/<instance>…]`. A path may start at an instance
//! pattern's copy, `<pattern>:<i>` (`<pattern>:<i>:<j>` past its first
//! row), followed by the seed it copies.

use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use serde::{Serialize, Serializer};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityRef {
    pub part: Id,
    /// In an assembly, the instances that reach the entity, from the
    /// assembly's own; empty in a part.
    pub path: Vec<Id>,
    /// The solid's founder, or the sketch; for a whole occurrence, the
    /// last instance of the path.
    pub feature: Id,
    /// 32 lowercase hex digits, or a sketch entity's ID; empty for a whole
    /// occurrence.
    pub name: String,
}

/// What kind of entity a reference resolved to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityKind {
    Face,
    Edge,
    Vertex,
}

impl EntityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EntityKind::Face => "face",
            EntityKind::Edge => "edge",
            EntityKind::Vertex => "vertex",
        }
    }
}

/// What a reference resolved to: an entity of a feature's body, a
/// sketch's entity (`point`, `line`, `arc` or `circle`), or occurrences of
/// an assembly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Body(EntityKind),
    Sketch(&'static str),
    Occurrence,
    /// A part's datum, path or helix (`<part>/<feature>`): `plane`,
    /// `axis`, `point`, `path` or `helix`.
    Datum(&'static str),
}

impl Target {
    /// `face`, `edge` or `vertex`, the sketch entity's type, or
    /// `occurrence`.
    pub fn as_str(self) -> &'static str {
        match self {
            Target::Body(k) => k.as_str(),
            Target::Sketch(t) => t,
            Target::Occurrence => "occurrence",
            Target::Datum(_) => "datum",
        }
    }
}

/// A part's reference read against the solid keys its model shows
/// (#1700): `<part>/<key>` is that inserted solid whole, and
/// `<part>/<key>/<name>` one of its faces, edges or vertices. The longest
/// key wins. `None` when no inserted solid's key fits: a founder's key
/// reads as [`EntityRef::parse`] always read it.
pub fn solid_in_part<'a>(
    reference: &str,
    keys: impl IntoIterator<Item = &'a Id>,
) -> Option<(Id, Option<String>)> {
    let (_, rest) = reference.split_once('/')?;
    let mut best: Option<(Id, Option<String>)> = None;
    for k in keys.into_iter().filter(|k| k.is_path()) {
        let name = if rest == k.as_str() {
            None
        } else {
            match rest
                .strip_prefix(k.as_str())
                .and_then(|t| t.strip_prefix('/'))
            {
                Some(n) if is_name(n) => Some(n.to_owned()),
                _ => continue,
            }
        };
        if best
            .as_ref()
            .is_none_or(|(b, _)| b.as_str().len() < k.as_str().len())
        {
            best = Some((k.clone(), name));
        }
    }
    best
}

/// Whether `s` is a stable name as references write it: 32 lowercase hex
/// digits.
fn is_name(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl EntityRef {
    /// Reads a reference. `<a>/<b>/<c>` is read as a part's entity; in an
    /// assembly, [`EntityRef::resolve`] reads it as the occurrence
    /// `b/c` instead ([`EntityRef::in_assembly`]).
    pub fn parse(s: &str) -> Result<EntityRef> {
        let bad = |why: &str| {
            Error::new(
                Code::InvalidParam,
                format!(
                    "bad entity reference {s:?}: {why}; use <part>/<feature>/<name>, \
                     <part>/<sketch>/<entity>, <assembly>/<instance>/…/<solid>/<name> \
                     or <assembly>/<instance>/…"
                ),
            )
            .with("entity", s)
        };
        let segments: Vec<&str> = s.split('/').collect();
        if segments.len() < 2 {
            return Err(bad("expected at least two parts separated by /"));
        }
        let part = Id::parse(segments[0], "part")?;
        // An instance, or (first in a path) a pattern's copy.
        let step = |x: &str| -> Result<Id> {
            let step = crate::doc::mate::parse_step(x, "").map_err(|mut e| {
                e.code = Code::InvalidParam;
                e.with("entity", s)
            })?;
            match step {
                (id, None) => Ok(id),
                (pattern, Some(key)) => Ok(Id::copy(&pattern, &key)),
            }
        };
        let ids = |xs: &[&str]| -> Result<Vec<Id>> { xs.iter().map(|x| step(x)).collect() };
        let rest = &segments[1..];
        match rest {
            // A pattern's copy and its seed: an occurrence.
            [copy, seed] if copy.contains(':') => Ok(EntityRef {
                part,
                path: ids(rest)?,
                feature: Id::parse(seed, "instance")?,
                name: String::new(),
            }),
            // An occurrence: an instance of an assembly.
            [one] => Ok(EntityRef {
                part,
                path: ids(rest)?,
                feature: Id::parse(one, "instance")?,
                name: String::new(),
            }),
            // A part's entity (or, in an assembly, an occurrence two deep).
            [feature, name] => {
                // A stable name's hex digits are a valid ID too: which it
                // is depends on whether the feature is a sketch.
                if Id::parse(name, "entity").is_err() {
                    return Err(bad(
                        "the name is 32 lowercase hex digits, or a sketch entity's ID",
                    ));
                }
                Ok(EntityRef {
                    part,
                    path: Vec::new(),
                    feature: Id::parse(feature, "feature")?,
                    name: (*name).to_owned(),
                })
            }
            // An entity of an occurrence, or a deeper occurrence.
            [path @ .., solid, name] if is_name(name) => Ok(EntityRef {
                part,
                path: ids(path)?,
                feature: Id::parse(solid, "feature")?,
                name: (*name).to_owned(),
            }),
            _ => Ok(EntityRef {
                part,
                path: ids(rest)?,
                feature: Id::parse(rest[rest.len() - 1], "instance")?,
                name: String::new(),
            }),
        }
    }

    /// Whether it names a whole occurrence rather than an entity.
    pub fn is_occurrence(&self) -> bool {
        self.name.is_empty()
    }

    /// The reference as an assembly reads it: `<a>/<b>/<c>` is the
    /// occurrence `b/c`, since an entity in an assembly is always reached
    /// through an instance and a solid.
    pub fn in_assembly(&self) -> EntityRef {
        if !self.path.is_empty() || self.is_occurrence() {
            return self.clone();
        }
        match Id::parse(&self.name, "instance") {
            Ok(last) => EntityRef {
                part: self.part.clone(),
                path: vec![self.feature.clone(), last.clone()],
                feature: last,
                name: String::new(),
            },
            Err(_) => self.clone(),
        }
    }

    /// The reference as a part reads it: `<part>/<a>/<b>/<name>` is the
    /// entity `<name>` of solid `a/b` (an inserted solid's key), since a
    /// part has no instances.
    pub fn in_part(&self) -> EntityRef {
        if self.path.is_empty() || self.is_occurrence() {
            return self.clone();
        }
        let mut key: Vec<&str> = self.path.iter().map(Id::as_str).collect();
        key.push(self.feature.as_str());
        match Id::solid_key(&key.join("/"), "feature") {
            Ok(feature) => EntityRef {
                part: self.part.clone(),
                path: Vec::new(),
                feature,
                name: self.name.clone(),
            },
            Err(_) => self.clone(),
        }
    }

    /// What the reference names in the current rebuild, or `not_found` with
    /// how far it resolved. Never a nearest match.
    pub fn resolve(&self, session: &mut Session) -> Result<Target> {
        let missing = |what: &str| {
            Error::new(Code::NotFound, format!("{self} doesn't resolve: {what}"))
                .with("entity", self.to_string())
        };
        let Some(p) = session.project().parts.get(&self.part) else {
            return Err(missing("no such part"));
        };
        if crate::part::part_kind(p) == crate::doc::files::PartKind::Assembly {
            return self.in_assembly().resolve_in_assembly(session);
        }
        // An inserted solid's entity: its key is the path and the solid.
        if !self.path.is_empty() && !self.is_occurrence() {
            let r = self.in_part();
            if r.path.is_empty() {
                return r.resolve(session);
            }
        }
        // A datum, path or helix of the part, by its ID alone.
        if self.is_occurrence() && self.path == [self.feature.clone()] {
            let ty = match p.features.get(&self.feature) {
                Some(Ok(crate::doc::files::Feature::Datum(d))) => Some(d.type_name()),
                Some(Ok(crate::doc::files::Feature::Path(p))) => Some(p.type_name()),
                _ => None,
            };
            if let Some(ty) = ty {
                let built = session.rebuilt(&self.part)?;
                let ok = built
                    .features
                    .iter()
                    .any(|(id, r)| *id == self.feature && r.is_ok());
                return if ok {
                    Ok(Target::Datum(ty))
                } else {
                    Err(missing(&format!("the {ty} failed to rebuild")).with("part", &self.part))
                };
            }
        }
        if !self.path.is_empty() || self.is_occurrence() {
            return Err(
                missing("the part is no assembly, so nothing in it is placed")
                    .with("part", &self.part),
            );
        }
        let solids = crate::solid::Solids::of(p);
        let built = session.rebuilt(&self.part)?;
        // An inserted solid's key names no feature of its own: its shown
        // solid is looked for below (ryucad 25.B).
        let feature = match self.feature.is_path() {
            true => None,
            false => match built.features.iter().find(|(id, _)| *id == self.feature) {
                Some((_, f)) => Some(f),
                None => return Err(missing("no such feature").with("part", &self.part)),
            },
        };
        if let Some(Ok(b)) = feature
            && let Some(sk) = b.sketch()
        {
            let e = Id::parse(&self.name, "entity")
                .ok()
                .and_then(|id| sk.sketch.entities.get(&id));
            return match e {
                Some(e) => Ok(Target::Sketch(e.geometry.type_name())),
                None => Err(missing("no such entity in the sketch")
                    .with("part", &self.part)
                    .with("feature", &self.feature)),
            };
        }
        // A face, edge or vertex is named by its solid's founder, and found
        // in the solid as the model shows it.
        let shown = built.shown(&solids);
        let Some(shown) = shown.iter().find(|s| *s.solid == self.feature) else {
            // An insert's own ID names no solid: its solids are keyed
            // `<insert>/<source key>` (#1700).
            let inserted: Vec<&str> = shown
                .iter()
                .map(|s| s.solid)
                .filter(|k| k.is_path() && k.founder_str() == self.feature.as_str())
                .map(|k| k.as_str())
                .collect();
            if !inserted.is_empty() {
                return Err(missing(&format!(
                    "{} inserts solids {}; name one as <part>/<key>, its entity as <part>/<key>/<name>",
                    self.feature,
                    inserted.join(", ")
                ))
                .with("part", &self.part)
                .with("feature", &self.feature)
                .with("solids", inserted));
            }
            let what = match solids.consumer(&self.feature) {
                Some(by) => format!("{by} consumed its solid"),
                None => "the feature founds no solid; name a solid by the feature that founded it"
                    .to_owned(),
            };
            return Err(missing(&what)
                .with("part", &self.part)
                .with("feature", &self.feature)
                .with("solids", solids.solids_of(&self.feature)));
        };
        let Some((_, b)) = shown.state else {
            return Err(missing("the feature failed to rebuild")
                .with("part", &self.part)
                .with("feature", &self.feature));
        };
        if let Some(k) = kind_of(&b.body, &self.name) {
            return Ok(Target::Body(k));
        }
        Err(missing("no such entity in the feature's body")
            .with("part", &self.part)
            .with("feature", &self.feature))
    }
}

impl EntityRef {
    /// [`EntityRef::resolve`] in an assembly: the occurrences whose path
    /// starts with the reference's, or the entity of the one occurrence at
    /// its path.
    fn resolve_in_assembly(&self, session: &mut Session) -> Result<Target> {
        let missing = |what: &str| {
            Error::new(Code::NotFound, format!("{self} doesn't resolve: {what}"))
                .with("entity", self.to_string())
                .with("part", &self.part)
        };
        let model = session.model(&self.part, &crate::doc::assembly::Rev::Working)?;
        if self.is_occurrence() {
            return if model
                .occurrences
                .iter()
                .any(|o| o.path.starts_with(&self.path))
            {
                Ok(Target::Occurrence)
            } else {
                Err(missing("no instance at that path places anything"))
            };
        }
        // The occurrence deepest along the path: the steps after it and the
        // solid are the key of a solid its part inserted (design 521).
        let Some(o) = model
            .occurrences
            .iter()
            .filter(|o| !o.path.is_empty() && self.path.starts_with(&o.path))
            .max_by_key(|o| o.path.len())
        else {
            return Err(missing("no occurrence at that path"));
        };
        let key = if o.path.len() == self.path.len() {
            self.feature.clone()
        } else {
            let mut key: Vec<&str> = self.path[o.path.len()..].iter().map(Id::as_str).collect();
            key.push(self.feature.as_str());
            Id::solid_key(&key.join("/"), "feature")
                .map_err(|_| missing("no occurrence at that path"))?
        };
        let Some(solid) = o.solids.iter().find(|s| s.founder == key) else {
            return Err(missing("its part shows no such solid").with(
                "solids",
                o.solids.iter().map(|s| &s.founder).collect::<Vec<_>>(),
            ));
        };
        match kind_of(&solid.built.body, &self.name) {
            Some(k) => Ok(Target::Body(k)),
            None => Err(missing("no such entity in the solid")),
        }
    }
}

/// What `name` names in `body`, if anything.
pub fn kind_of(body: &ryukei::topo::Body, name: &str) -> Option<EntityKind> {
    let hit = |n: String| n == name;
    if body
        .faces()
        .any(|f| hit(body.face(f).expect("live").name.to_string()))
    {
        return Some(EntityKind::Face);
    }
    if body
        .edges()
        .any(|e| hit(body.edge(e).expect("live").name.to_string()))
    {
        return Some(EntityKind::Edge);
    }
    if body
        .vertices()
        .any(|v| hit(body.vertex(v).expect("live").name.to_string()))
    {
        return Some(EntityKind::Vertex);
    }
    None
}

impl fmt::Display for EntityRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.part)?;
        for i in &self.path {
            write!(f, "/{i}")?;
        }
        if !self.is_occurrence() {
            write!(f, "/{}/{}", self.feature, self.name)?;
        }
        Ok(())
    }
}

impl Serialize for EntityRef {
    fn serialize<S: Serializer>(&self, s: S) -> core::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// Parses every reference, then checks that each resolves: the error lists
/// every one that doesn't.
pub fn parse_all(session: &mut Session, refs: &[String]) -> Result<Vec<EntityRef>> {
    // A hole's reference (`p/h/p1`) stands for its faces.
    let mut expanded = Vec::new();
    for r in refs {
        match crate::holes::face_refs(session, r)? {
            Some(faces) => expanded.extend(faces),
            None => expanded.push(r.clone()),
        }
    }
    let parsed = expanded
        .iter()
        .map(|s| EntityRef::parse(s))
        .collect::<Result<Vec<_>>>()?;
    let (unresolved, errors): (Vec<String>, Vec<Error>) = parsed
        .iter()
        .filter_map(|r| Some((r.to_string(), r.resolve(session).err()?)))
        .unzip();
    if !unresolved.is_empty() {
        return Err(Error::new(
            Code::NotFound,
            format!("{} reference(s) don't resolve", unresolved.len()),
        )
        .with("unresolved", unresolved)
        .with("errors", errors));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, fresh};
    use serde_json::json;

    #[test]
    fn inserted_solid_keys_read_whole_or_with_a_name() {
        let keys: Vec<Id> = ["blade", "b/blade", "brkt/b/blade", "brkt/b/blade2"]
            .iter()
            .map(|k| Id::solid_key(k, "solid").unwrap())
            .collect();
        let name = "0123456789abcdef0123456789abcdef";
        let got = |r: &str| solid_in_part(r, &keys).map(|(k, n)| (k.to_string(), n));
        assert_eq!(got("r/b/blade"), Some(("b/blade".into(), None)));
        assert_eq!(got("s/brkt/b/blade"), Some(("brkt/b/blade".into(), None)));
        assert_eq!(
            got(&format!("s/brkt/b/blade/{name}")),
            Some(("brkt/b/blade".into(), Some(name.into())))
        );
        assert_eq!(got("s/brkt/b/blade2"), Some(("brkt/b/blade2".into(), None)));
        // A founder's key reads as it always has; a prefix alone is no key.
        assert_eq!(got("q/blade"), None);
        assert_eq!(got("r/b"), None);
        assert_eq!(got("s/brkt/b/blade/notaname"), None);
    }

    const NAME: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn a_parts_reference_may_name_an_inserted_solid() {
        let n = "0123456789abcdef0123456789abcdef";
        let r = EntityRef::parse(&format!("enc/board/u1/{n}"))
            .unwrap()
            .in_part();
        assert!(r.path.is_empty());
        assert_eq!(r.feature.as_str(), "board/u1");
        assert_eq!(r.to_string(), format!("enc/board/u1/{n}"));
    }

    /// ryucad 25.B: a face of an inserted solid, picked in the window as
    /// `<part>/<insert>/<key>/<name>`, resolves (a selection, a pin).
    #[test]
    fn an_inserted_solids_face_resolves() {
        let (_dir, mut s) = crate::insert::tests::boarded();
        let part = Id::parse("enclosure", "part").unwrap();
        let built = s.rebuilt(&part).unwrap().clone();
        let out = built.output(&Id::parse("pcb", "feature").unwrap()).unwrap();
        let (_, b) = out
            .solids()
            .iter()
            .find(|(k, _)| k.as_str() == "pcb/u1")
            .unwrap();
        let f = b.body.faces().next().unwrap();
        let name = b.body.face(f).unwrap().name.to_string();
        let r = EntityRef::parse(&format!("enclosure/pcb/u1/{name}")).unwrap();
        assert!(matches!(r.resolve(&mut s), Ok(Target::Body(_))));
        let e = EntityRef::parse(&format!("enclosure/pcb/nope/{NAME}"))
            .unwrap()
            .resolve(&mut s)
            .unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e:?}");
        let e = EntityRef::parse(&format!("enclosure/pcb/u1/{NAME}"))
            .unwrap()
            .resolve(&mut s)
            .unwrap_err();
        assert_eq!(e.code, Code::NotFound, "{e:?}");
    }

    #[test]
    fn parses_and_prints() {
        let r = EntityRef::parse(&format!("p/b/{NAME}")).unwrap();
        assert_eq!((r.part.as_str(), r.feature.as_str()), ("p", "b"));
        assert_eq!(r.to_string(), format!("p/b/{NAME}"));
        assert_eq!(json!(r), json!(format!("p/b/{NAME}")));
        // A sketch entity's ID.
        assert_eq!(EntityRef::parse("p/s/l1").unwrap().name, "l1");
        // In an assembly: occurrences, and entities reached through them.
        for (text, path, occurrence) in [
            ("a/i1".to_owned(), vec!["i1"], true),
            ("a/i1/i2/i3".to_owned(), vec!["i1", "i2", "i3"], true),
            (format!("a/i1/s/{NAME}"), vec!["i1"], false),
            (format!("a/i1/i2/s/{NAME}"), vec!["i1", "i2"], false),
            // A pattern's copy, then the seed it copies.
            ("a/ring:2/pin".to_owned(), vec!["ring:2", "pin"], true),
            (
                format!("a/ring:2:1/pin/s/{NAME}"),
                vec!["ring:2:1", "pin"],
                false,
            ),
        ] {
            let r = EntityRef::parse(&text).unwrap();
            assert_eq!(
                r.path.iter().map(Id::as_str).collect::<Vec<_>>(),
                path,
                "{text}"
            );
            assert_eq!(r.is_occurrence(), occurrence, "{text}");
            assert_eq!(r.to_string(), text);
        }
        // Three parts read as a part's entity, or in an assembly as an
        // occurrence two deep.
        let r = EntityRef::parse("a/i1/i2").unwrap();
        assert!(r.path.is_empty());
        let r = r.in_assembly();
        assert_eq!((r.path.len(), r.is_occurrence()), (2, true));
        assert_eq!(r.to_string(), "a/i1/i2");
        assert_eq!(
            EntityRef::parse("a/ring:2/pin").unwrap().path[0].copy_of(),
            Some((
                Id::parse("ring", "feature").unwrap(),
                crate::doc::id::CopyKey::Index([2, 0])
            ))
        );
        for bad in ["a/ring:0/pin", "a/ring:2:0/pin"] {
            assert_eq!(
                EntityRef::parse(bad).unwrap_err().code,
                Code::InvalidParam,
                "{bad}"
            );
        }
        for bad in ["p", &format!("p/b/{}", NAME.to_uppercase()), "p/b/-x"] {
            assert_eq!(
                EntityRef::parse(bad).unwrap_err().code,
                Code::InvalidParam,
                "{bad}"
            );
        }
        let e = EntityRef::parse(&format!("P/b/{NAME}")).unwrap_err();
        assert_eq!(e.code, Code::InvalidId);
    }

    #[test]
    fn resolves_exactly_or_not_at_all() {
        let (_dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 2, "z": 3}}),
        )
        .unwrap();
        let body = call(&mut s, "inspect", json!({"part": "p"})).unwrap()["bodies"][0].clone();
        for (kind, key) in [
            (EntityKind::Face, "faces"),
            (EntityKind::Edge, "edges"),
            (EntityKind::Vertex, "vertices"),
        ] {
            let name = body[key][0]["name"].as_str().unwrap();
            let r = EntityRef::parse(&format!("p/b/{name}")).unwrap();
            assert_eq!(r.resolve(&mut s).unwrap(), Target::Body(kind));
        }
        for missing in [
            format!("q/b/{NAME}"),
            format!("p/c/{NAME}"),
            format!("p/b/{NAME}"),
        ] {
            let e = EntityRef::parse(&missing)
                .unwrap()
                .resolve(&mut s)
                .unwrap_err();
            assert_eq!(e.code, Code::NotFound, "{missing}");
        }
        let face = format!("p/b/{}", body["faces"][0]["name"].as_str().unwrap());
        let e = parse_all(&mut s, &[face.clone(), format!("p/b/{NAME}")]).unwrap_err();
        assert_eq!(e.details["unresolved"], json!([format!("p/b/{NAME}")]));
        assert_eq!(parse_all(&mut s, &[face]).unwrap().len(), 1);
    }

    #[test]
    fn assemblies_resolve_occurrences_and_their_entities() {
        let (dir, mut s) = crate::assembly::tests::project();
        let r = dir.path();
        call(
            &mut s,
            "part.create",
            json!({"part": "pair", "kind": "assembly"}),
        )
        .unwrap();
        crate::assembly::tests::place_in(r, "pair", "left", "bolt", json!("working"), [0.0; 3]);
        crate::assembly::tests::place_in(
            r,
            "frame",
            "p1",
            "pair",
            json!("working"),
            [0.05, 0.0, 0.0],
        );
        crate::assembly::tests::place_in(r, "frame", "b1", "bolt", json!("working"), [0.0; 3]);
        s.refresh().unwrap();
        let body = call(&mut s, "inspect", json!({"part": "bolt"})).unwrap()["bodies"][0].clone();
        let face = body["faces"][0]["name"].as_str().unwrap().to_owned();
        let resolve = |s: &mut Session, text: &str| EntityRef::parse(text).unwrap().resolve(s);
        assert_eq!(resolve(&mut s, "frame/b1").unwrap(), Target::Occurrence);
        assert_eq!(resolve(&mut s, "frame/p1").unwrap(), Target::Occurrence);
        assert_eq!(
            resolve(&mut s, "frame/p1/left").unwrap(),
            Target::Occurrence
        );
        assert_eq!(
            resolve(&mut s, &format!("frame/b1/shank/{face}")).unwrap(),
            Target::Body(EntityKind::Face)
        );
        assert_eq!(
            resolve(&mut s, &format!("frame/p1/left/shank/{face}")).unwrap(),
            Target::Body(EntityKind::Face)
        );
        for missing in [
            "frame/b9".to_owned(),
            "frame/p1/right".to_owned(),
            format!("frame/b1/slab/{face}"),
            format!("frame/b1/shank/{NAME}"),
            format!("frame/p1/shank/{face}"),
            "bolt/b1".to_owned(),
        ] {
            assert_eq!(
                resolve(&mut s, &missing).unwrap_err().code,
                Code::NotFound,
                "{missing}"
            );
        }
        // Framing an occurrence frames it where the assembly puts it.
        let pts = crate::scene::model_points(&mut s, &[EntityRef::parse("frame/p1/left").unwrap()])
            .unwrap();
        assert!(pts.iter().all(|p| (p[0] - 0.05).abs() <= 0.0031));
        // A selection takes them.
        let mut live = crate::live::Live::new();
        let v = crate::testing::call_live(
            &mut s,
            &mut live,
            None,
            "selection.set",
            json!({"entities": ["frame/p1", format!("frame/b1/shank/{face}")]}),
        )
        .unwrap();
        assert_eq!(v["selection"][0], "frame/p1");
    }
}
