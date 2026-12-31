//! The file layer of appearance (design 448, plan 24.B): the colours and
//! transparencies an imported part's committed STEP files give its
//! bodies, faces and occurrences, read from the bytes and never written
//! anywhere, so a re-import's new bytes bring their own colours and
//! nothing can collide with a person's entries. A session keeps each
//! part's while the bodies its imports made are the same ([`Kept`]). A layer has `appearance.json`'s shape: a part's `solids` by
//! the founder an import feature founds and `faces` by
//! `<founder>/<name>`; an imported assembly's `occurrences` by instance
//! path ([`crate::appearance`] interleaves it with the entries).

use crate::doc::appearance::{AppearanceFile, Look, face_key};
use crate::doc::files::Feature;
use crate::doc::id::Id;
use crate::doc::import::Via;
use crate::doc::project::{ImportFile, Part};
use crate::rebuild::{Built, Output, PartResult};
use ryustep::Opened;
use ryustep::styles::{OccurrenceStyle, Style, Target};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

/// The parts' file layers a session has worked out, each with what it was
/// made from. Reading a large assembly's looks found the colours of each
/// part's faces again every time, though an edit moves one part (#2612).
#[derive(Default)]
pub struct Kept(BTreeMap<Id, (Vec<MadeFrom>, Option<Arc<AppearanceFile>>)>);

/// All [`of_part`] reads of an import feature: the feature, its file's
/// bytes (by their hash), and the very bodies it made. A body's hash
/// doesn't cover which STEP instance each face came from, so the bodies
/// are told apart by identity; they are not kept alive.
struct MadeFrom {
    feature: Id,
    import: crate::doc::import::Import,
    file: String,
    solids: Vec<(Id, Weak<Built>)>,
}

impl MadeFrom {
    fn same(&self, now: &MadeFrom) -> bool {
        // An allocation a `Weak` still points at is never another's.
        self.feature == now.feature
            && self.file == now.file
            && self.import == now.import
            && self.solids.len() == now.solids.len()
            && (self.solids.iter().zip(&now.solids)).all(|(a, b)| a.0 == b.0 && a.1.ptr_eq(&b.1))
    }
}

fn made_from(part: &Part, result: &PartResult) -> Vec<MadeFrom> {
    let imports = result.features.iter().filter_map(|(fid, r)| {
        let Some(Ok(Feature::Import(i))) = part.features.get(fid) else {
            return None;
        };
        let Ok(Output::Solids(made)) = r else {
            return None;
        };
        Some(MadeFrom {
            feature: fid.clone(),
            import: i.clone(),
            file: part.imports.get(&i.file.path)?.blake3.clone(),
            solids: (made.solids.iter())
                .map(|(f, b)| (f.clone(), Arc::downgrade(b)))
                .collect(),
        })
    });
    imports.collect()
}

impl Kept {
    /// `part`'s layer ([`of_part`]; `None` for an empty one), worked out
    /// again only when something it is made from isn't what it was.
    pub fn part(&mut self, part: &Part, result: &PartResult) -> Option<Arc<AppearanceFile>> {
        let now = made_from(part, result);
        if let Some((from, layer)) = self.0.get(&part.id)
            && from.len() == now.len()
            && from.iter().zip(&now).all(|(a, b)| a.same(b))
        {
            return layer.clone();
        }
        #[cfg(test)]
        tests::WORKED_OUT.with(|n| n.set(n.get() + 1));
        let layer = Some(of_part(part, result)).filter(|f| !f.is_empty());
        let layer = layer.map(Arc::new);
        self.0.insert(part.id.clone(), (now, layer.clone()));
        layer
    }

    /// How many colours it holds, for the memory budget
    /// ([`crate::budget::Fixed`]).
    pub fn looks(&self) -> u64 {
        let layers = self.0.values().filter_map(|(_, l)| l.as_ref());
        layers
            .map(|l| (l.solids.len() + l.faces.len()) as u64)
            .sum()
    }

    /// Lets go of the parts `there` says are gone.
    pub fn retain(&mut self, there: impl Fn(&Id) -> bool) {
        self.0.retain(|id, _| there(id));
    }
}

/// A file's style as an entry: `#rrggbb` and the opacity; `None` for
/// one that sets neither.
pub fn look(s: &Style) -> Option<Look> {
    let l = Look {
        colour: s.colour.map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}")),
        opacity: s.opacity,
        ..Default::default()
    };
    (!l.is_empty()).then_some(l)
}

/// The usages of `path` (definition, usage index) as a flattened import's
/// `place.via` names them.
pub fn via_of(opened: &Opened, path: &[(usize, usize)]) -> Vec<Via> {
    path.iter()
        .map(|&(k, n)| {
            let c = &opened.products.definitions[k].children[n];
            Via {
                usage: c.id.to_string(),
                product: crate::import::product_of(opened, c.definition),
                ordinal: crate::import::usage_ordinal(opened, k, n),
            }
        })
        .collect()
}

/// A part's file layer: for each import feature that built, its body's
/// style under its founder and its faces' under `<founder>/<name>`, each
/// face found through its origin's STEP instance. A flattened import's
/// body and faces take the styles the file gives the occurrence its
/// `place.via` names, over their own. A feature whose file doesn't open
/// or whose body isn't there gives nothing: the rebuild says why.
pub fn of_part(part: &Part, result: &PartResult) -> AppearanceFile {
    let mut out = AppearanceFile::default();
    for (fid, r) in &result.features {
        let Some(Ok(Feature::Import(i))) = part.features.get(fid) else {
            continue;
        };
        let Ok(Output::Solids(made)) = r else {
            continue;
        };
        let Some(file) = part.imports.get(&i.file.path) else {
            continue;
        };
        let Ok(opened) = crate::import::opened(file) else {
            continue;
        };
        let Ok(k) = crate::import::select(fid, i, &opened) else {
            continue;
        };
        let styles = opened.body_styles(k);
        let mut body = styles.body;
        let mut faces = styles.faces;
        if let Some(place) = &i.place {
            for o in opened.occurrence_styles() {
                if o.path.is_empty() || via_of(&opened, &o.path) != place.via {
                    continue;
                }
                match o.target {
                    Target::Body(h) if h == k => body = Some(o.style.over(body)),
                    Target::Face { held, face } if held == k => {
                        let s = o.style.over(faces.get(&face).copied());
                        faces.insert(face, s);
                    }
                    _ => {}
                }
            }
        }
        for (founder, built) in made.solids.iter().filter(|(f, _)| f == fid) {
            if let Some(l) = body.as_ref().and_then(look) {
                out.solids.insert(founder.to_string(), l);
            }
            if faces.is_empty() {
                continue;
            }
            for (name, origin) in built.origins.iter() {
                if origin["feature"] != fid.as_str() {
                    continue;
                }
                let Some(n) = origin["step"]
                    .as_str()
                    .and_then(|s| s.strip_prefix('#'))
                    .and_then(|s| s.parse::<u64>().ok())
                else {
                    continue;
                };
                if let Some(l) = faces.get(&n).and_then(look) {
                    out.faces.insert(face_key(founder.as_str(), name), l);
                }
            }
        }
    }
    out
}

/// An imported assembly's file layer: each occurrence style its files
/// give in a usage path that starts at the assembly's own product, under
/// the instance path its imported instances make of those usages —
/// `<path>` for a style on the product at its end, `<path>/<founder>` for
/// one on a body, the founder of the import that reads that body. A style
/// whose path no instance stands for, or on a face (an assembly colours
/// occurrences, not faces), is left out: the import's transfer report
/// counts it `retained`. `parts` finds a placed part's files; `files` an
/// import file by path.
pub fn of_assembly<'a>(
    part: &'a Part,
    parts: &dyn Fn(&Id) -> Option<&'a Part>,
    files: &dyn Fn(&str) -> Option<&'a ImportFile>,
) -> AppearanceFile {
    let mut out = AppearanceFile::default();
    let mut sources = std::collections::BTreeSet::new();
    for fid in part.order() {
        if let Some(Ok(Feature::Instance(i))) = part.features.get(fid)
            && let Some(u) = &i.import
        {
            sources.insert((u.file.clone(), u.product.clone()));
        }
    }
    for (path, product) in sources {
        let Some(file) = files(&path) else {
            continue;
        };
        let Ok(opened) = crate::import::opened(file) else {
            continue;
        };
        let Some(root) = definition_of(&opened, &product) else {
            continue;
        };
        let mut walk = Walk::new(&opened, &path, parts);
        for o in opened.occurrence_styles() {
            if o.path.first().map(|x| x.0) != Some(root) {
                continue;
            }
            let (Some(key), Some(l)) = (walk.key_of(part, o), look(&o.style)) else {
                continue;
            };
            out.occurrences.entry(key).or_insert(l);
        }
    }
    out
}

/// The definition a product reference names: its id and name, the
/// `ordinal`th of those.
pub fn definition_of(opened: &Opened, p: &crate::doc::import::ProductRef) -> Option<usize> {
    opened
        .products
        .definitions
        .iter()
        .enumerate()
        .filter(|(_, d)| *d.product_id == p.id && *d.name == p.name)
        .nth(p.ordinal as usize)
        .map(|(k, _)| k)
}

/// The index among definition `k`'s usages of the one an imported
/// instance stands for: its id, and its ordinal among the usages with
/// that id and child.
pub fn usage_index(
    opened: &Opened,
    k: usize,
    u: &crate::doc::assembly::ImportUsage,
) -> Option<usize> {
    let usage = u.usage.as_deref()?;
    let children = &opened.products.definitions.get(k)?.children;
    (0..children.len()).find(|&n| {
        &*children[n].id == usage && crate::import::usage_ordinal(opened, k, n) == u.ordinal
    })
}

/// The walk from a file's usages down the instances imported from them,
/// each step worked out once: the styles of a large assembly pass the
/// same few instances, and looking each up among all of them took most of
/// an `appearance.get` (issue #2612).
struct Walk<'a, 'o> {
    opened: &'o Opened,
    file: &'o str,
    parts: &'o dyn Fn(&Id) -> Option<&'a Part>,
    /// An assembly's instances imported from a definition's usages, by
    /// the usage's index, in list order.
    instances: BTreeMap<(&'a Id, usize), BTreeMap<usize, Vec<&'a Id>>>,
    /// The instance of an assembly a definition's usage stands for, and
    /// the part it places.
    steps: BTreeMap<(&'a Id, usize, usize), Option<Step<'a>>>,
    /// The import feature of a part that reads a body of the file.
    founders: BTreeMap<(&'a Id, usize), Option<&'a Id>>,
}

/// An instance, and the part it places.
type Step<'a> = (&'a Id, &'a Part);

impl<'a, 'o> Walk<'a, 'o> {
    fn new(
        opened: &'o Opened,
        file: &'o str,
        parts: &'o dyn Fn(&Id) -> Option<&'a Part>,
    ) -> Walk<'a, 'o> {
        Walk {
            opened,
            file,
            parts,
            instances: BTreeMap::new(),
            steps: BTreeMap::new(),
            founders: BTreeMap::new(),
        }
    }

    /// The key occurrence style `o` takes in assembly `asm`'s layer.
    fn key_of(&mut self, asm: &'a Part, o: &OccurrenceStyle) -> Option<String> {
        let mut at = asm;
        let mut steps: Vec<Id> = Vec::new();
        for &(k, n) in &o.path {
            let (fid, placed) = self.step(at, k, n)?;
            steps.push(fid.clone());
            at = placed;
        }
        let path = crate::assembly::path_text(&steps);
        match o.target {
            Target::Product => Some(path),
            Target::Body(h) => {
                let founder = self.founder(at, h).filter(|_| !steps.is_empty())?;
                Some(format!("{path}/{founder}"))
            }
            Target::Face { .. } | Target::Unplaced => None,
        }
    }

    /// The instance of `at` that usage `n` of definition `k` stands for,
    /// and the part it places.
    fn step(&mut self, at: &'a Part, k: usize, n: usize) -> Option<Step<'a>> {
        if let Some(s) = self.steps.get(&(&at.id, k, n)) {
            return *s;
        }
        let (opened, file) = (self.opened, self.file);
        let instances = self
            .instances
            .entry((&at.id, k))
            .or_insert_with(|| instances_of(opened, file, at, k));
        let found = instances.get(&n).and_then(|fids| {
            // Usages are told apart by id and ordinal per child, so the
            // instance's part must be the usage's child's product too.
            let child = crate::import::product_of(
                opened,
                opened.products.definitions[k].children[n].definition,
            );
            fids.iter().find_map(|fid| {
                let Some(Ok(Feature::Instance(i))) = at.features.get(*fid) else {
                    return None;
                };
                let placed = (self.parts)(&i.part);
                placed
                    .and_then(crate::export::imported)
                    .is_none_or(|p| p == child)
                    .then_some((*fid, placed))
            })
        });
        let found = found.and_then(|(fid, placed)| Some((fid, placed?)));
        self.steps.insert((&at.id, k, n), found);
        found
    }

    /// The import feature of `leaf` that reads body `h`.
    fn founder(&mut self, leaf: &'a Part, h: usize) -> Option<&'a Id> {
        let (opened, file) = (self.opened, self.file);
        *self.founders.entry((&leaf.id, h)).or_insert_with(|| {
            leaf.order().iter().find(|fid| {
                matches!(leaf.features.get(*fid), Some(Ok(Feature::Import(i)))
                    if i.file.path == file
                        && crate::import::select(fid, i, opened).ok() == Some(h))
            })
        })
    }
}

/// `at`'s instances imported from the usages of definition `k` of `file`,
/// by the index of the usage each names ([`usage_index`]), in list order.
fn instances_of<'a>(
    opened: &Opened,
    file: &str,
    at: &'a Part,
    k: usize,
) -> BTreeMap<usize, Vec<&'a Id>> {
    // Each usage by its id and ordinal, the first where two children
    // share both.
    let mut usages: BTreeMap<(&str, u32), usize> = BTreeMap::new();
    let mut counts: BTreeMap<(&str, usize), u32> = BTreeMap::new();
    let children = opened.products.definitions.get(k).map(|d| &d.children);
    for (n, c) in children.into_iter().flatten().enumerate() {
        let ordinal = counts.entry((&*c.id, c.definition)).or_default();
        usages.entry((&*c.id, *ordinal)).or_insert(n);
        *ordinal += 1;
    }
    let mut out: BTreeMap<usize, Vec<&'a Id>> = BTreeMap::new();
    for fid in at.order() {
        if let Some(Ok(Feature::Instance(i))) = at.features.get(fid)
            && let Some(u) = i.import.as_ref().filter(|u| u.file == file)
            && let Some(usage) = u.usage.as_deref()
            && let Some(&n) = usages.get(&(usage, u.ordinal))
        {
            out.entry(n).or_default().push(fid);
        }
    }
    out
}

/// What an import interprets of a file's styles (design 448): every
/// instance of the styles of each body it read (`bodies`, indices into
/// `held`), and of each occurrence style whose usages an instance stands
/// for (`made`: (definition, usage index)) or a flattened import's
/// `place.via` names (`vias`); the rest are `unplaced`, each with its
/// styled item and the usages it names (`#n`).
pub fn interpreted(
    opened: &Opened,
    bodies: &std::collections::BTreeSet<usize>,
    made: &std::collections::BTreeSet<(usize, usize)>,
    vias: &std::collections::BTreeSet<Vec<Via>>,
) -> (Vec<u64>, Vec<Value>) {
    let mut instances = Vec::new();
    for &k in bodies {
        instances.extend(opened.body_styles(k).instances);
    }
    let mut unplaced = Vec::new();
    for o in opened.occurrence_styles() {
        let placed = !o.path.is_empty()
            && match o.target {
                Target::Body(h) | Target::Face { held: h, .. }
                    if vias.contains(&via_of(opened, &o.path)) =>
                {
                    bodies.contains(&h)
                }
                Target::Body(h) => bodies.contains(&h) && o.path.iter().all(|u| made.contains(u)),
                Target::Product => o.path.iter().all(|u| made.contains(u)),
                Target::Face { .. } | Target::Unplaced => false,
            };
        if placed {
            instances.extend(&o.instances);
        } else {
            unplaced.push(serde_json::json!({
                "step": format!("#{}", o.instance),
                "usages": o.usages.iter().map(|u| format!("#{u}")).collect::<Vec<_>>(),
            }));
        }
    }
    instances.sort_unstable();
    instances.dedup();
    (instances, unplaced)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::session::Session;
    use crate::testing::{call, fresh};
    use serde_json::json;

    thread_local! {
        /// How many parts' layers this thread has worked out.
        pub(super) static WORKED_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A file of ryustep's styled fixtures (`painted.stp`,
    /// `painted_assembly.stp`), by path.
    pub(crate) fn fixture(name: &str) -> String {
        format!(
            "{}/../ryustep/tests/data/styles/{name}",
            env!("CARGO_MANIFEST_DIR")
        )
    }

    /// `name` imported as solids into a fresh project, with `extra`
    /// laid over the request; the import's answer.
    pub(crate) fn imported(name: &str, extra: Value) -> (tempfile::TempDir, Session, Value) {
        let (dir, mut s) = fresh();
        let mut p = json!({"path": fixture(name), "solid": true});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        let v = call(&mut s, "import", p).unwrap();
        (dir, s, v)
    }

    /// The answer's part of `kind` (`part` or `assembly`), `n`th.
    pub(crate) fn part_of(v: &Value, kind: &str, n: usize) -> Id {
        let p = v["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["kind"] == kind)
            .nth(n)
            .unwrap_or_else(|| panic!("no {kind} {n} in {v}"));
        Id::parse(p["part"].as_str().unwrap(), "part").unwrap()
    }

    fn layer(s: &mut Session, part: &Id) -> AppearanceFile {
        let r = s.rebuilt(part).unwrap().clone();
        of_part(s.project().part(part).unwrap(), &r)
    }

    #[test]
    fn a_parts_layer_takes_its_bodys_and_faces_styles() {
        let (_d, mut s, v) = imported("painted.stp", json!({}));
        let part = part_of(&v, "part", 0);
        let l = layer(&mut s, &part);
        assert_eq!(l.solids.len(), 1, "{l:?}");
        let (founder, look) = l.solids.iter().next().unwrap();
        assert_eq!(look.colour.as_deref(), Some("#ff0000"));
        assert_eq!(l.faces.len(), 1, "{l:?}");
        let (key, face) = l.faces.iter().next().unwrap();
        assert!(key.starts_with(&format!("{founder}/")), "{key}");
        assert_eq!(face.colour.as_deref(), Some("#0000ff"));
        assert!(l.part.is_none() && l.occurrences.is_empty());
    }

    #[test]
    fn a_flattened_body_takes_its_occurrences_style_over_its_own() {
        let (_d, mut s, v) = imported("painted_assembly.stp", json!({"flatten": true}));
        let part = part_of(&v, "part", 0);
        let l = layer(&mut s, &part);
        let mut looks: Vec<(Option<&str>, Option<f64>)> = l
            .solids
            .values()
            .map(|x| (x.colour.as_deref(), x.opacity))
            .collect();
        looks.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
        assert_eq!(
            looks,
            [
                (Some("#0000ff"), Some(0.5)),
                // An occurrence's colour is taken whole, as OCCT writes
                // it: opaque, over the block's own.
                (Some("#00ff00"), Some(1.0)),
                (Some("#ff0000"), None)
            ]
        );
    }

    #[test]
    fn a_part_with_no_import_has_no_layer() {
        let (_d, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 1, "z": 1}}),
        )
        .unwrap();
        let p = Id::parse("p", "part").unwrap();
        assert!(layer(&mut s, &p).is_empty());
    }

    #[test]
    fn an_assemblys_layer_names_the_instance_its_usage_made() {
        let (_d, s, v) = imported("painted_assembly.stp", json!({}));
        let rack = part_of(&v, "assembly", 0);
        let project = s.project();
        let p = project.part(&rack).unwrap();
        let l = of_assembly(p, &|id| project.parts.get(id), &|path| {
            project.imports.get(path)
        });
        assert_eq!(l.occurrences.len(), 1, "{l:?}");
        let (key, look) = l.occurrences.iter().next().unwrap();
        assert_eq!(look.colour.as_deref(), Some("#00ff00"));
        // `<instance>/<founder>`: the instance the file's usage `2` made.
        let (instance, founder) = key.split_once('/').unwrap();
        let Some(Ok(Feature::Instance(i))) =
            p.features.get(&Id::parse(instance, "feature").unwrap())
        else {
            panic!("{key}")
        };
        assert_eq!(i.import.as_ref().unwrap().usage.as_deref(), Some("2"));
        let block = project.part(&i.part).unwrap();
        assert!(matches!(
            block.features.get(&Id::parse(founder, "feature").unwrap()),
            Some(Ok(Feature::Import(_)))
        ));
    }

    /// The occurrence layer of `rack` in `s`'s project.
    fn occurrences(s: &Session, rack: &Id) -> Vec<(String, Option<String>)> {
        let project = s.project();
        let l = of_assembly(
            project.part(rack).unwrap(),
            &|id| project.parts.get(id),
            &|path| project.imports.get(path),
        );
        l.occurrences
            .into_iter()
            .map(|(k, l)| (k, l.colour))
            .collect()
    }

    /// Two instances of one usage (one copied by hand, say): the file's
    /// colour is the first's in the assembly's list, whichever that is.
    #[test]
    fn an_instance_named_twice_colours_the_first_listed() {
        let (_d, mut s, v) = imported("painted_assembly.stp", json!({}));
        let rack = part_of(&v, "assembly", 0);
        let (key, colour) = occurrences(&s, &rack).remove(0);
        let (instance, founder) = key.split_once('/').unwrap();
        let dir = s.root().join(format!("parts/{rack}"));
        let file = |id: &str| dir.join(format!("features/{id}.json"));
        std::fs::copy(file(instance), file("twin")).unwrap();
        let list = dir.join("part.json");
        let was: Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
        for first in [false, true] {
            let mut now = was.clone();
            let features = now["features"].as_array_mut().unwrap();
            let at = if first { 0 } else { features.len() };
            features.insert(at, json!("twin"));
            std::fs::write(&list, crate::doc::canonical::to_string(&now)).unwrap();
            s.reload().unwrap();
            let takes = if first { "twin" } else { instance };
            assert_eq!(
                occurrences(&s, &rack),
                [(format!("{takes}/{founder}"), colour.clone())],
                "twin first: {first}"
            );
        }
    }

    /// A file whose root places two products under one usage id: a
    /// colour goes to the instance of the product it is on.
    #[test]
    fn usages_sharing_an_id_are_told_apart_by_product() {
        let block = |key: u128, x: f64| {
            ryukei::primitive::block(
                ryukei::name::OpKey(key),
                x,
                0.02,
                0.03,
                &ryukei::geom::Rigid::IDENTITY,
            )
            .unwrap()
            .0
        };
        let child = |product: usize, x: f64| ryustep::Child {
            product,
            place: ryukei::geom::Rigid::translation(ryukei::geom::Vector3::new(x, 0.0, 0.0)),
            id: "same".into(),
        };
        let leaf = |id: &str, body| ryustep::Product {
            id: id.into(),
            name: id.into(),
            bodies: vec![body],
            names: vec!["body".into()],
            ..Default::default()
        };
        let model = ryustep::WriteModel {
            products: vec![
                ryustep::Product {
                    id: "rack".into(),
                    name: "rack".into(),
                    children: vec![child(1, 0.0), child(2, 0.1)],
                    ..Default::default()
                },
                leaf("long", block(1, 0.04)),
                leaf("short", block(2, 0.01)),
            ],
        };
        let paints = ryustep::Paints {
            bodies: Vec::new(),
            occurrences: vec![ryustep::OccurrencePaint {
                path: vec![(0, 0)],
                body: 0,
                paint: ryustep::Paint {
                    colour: [0, 255, 0],
                    opacity: 1.0,
                },
            }],
        };
        let bytes = ryustep::write_styled(&model, &[], &paints, &Default::default())
            .unwrap()
            .bytes;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rack.stp");
        std::fs::write(&path, bytes).unwrap();
        let (_d, mut s) = fresh();
        let v = call(&mut s, "import", json!({"path": path, "solid": true})).unwrap();
        let rack = part_of(&v, "assembly", 0);
        // The other product's instance listed first.
        let list = s.root().join(format!("parts/{rack}/part.json"));
        let mut part: Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
        for _ in 0..2 {
            let got = occurrences(&s, &rack);
            assert_eq!(got.len(), 1, "{got:?}");
            let (instance, _) = got[0].0.split_once('/').unwrap();
            let p = s.project().part(&rack).unwrap();
            let Some(Ok(Feature::Instance(i))) =
                p.features.get(&Id::parse(instance, "feature").unwrap())
            else {
                panic!("{got:?}")
            };
            assert_eq!(i.part.as_str(), "long");
            part["features"].as_array_mut().unwrap().reverse();
            std::fs::write(&list, crate::doc::canonical::to_string(&part)).unwrap();
            s.reload().unwrap();
        }
    }

    fn appearance(v: &Value) -> Value {
        v["transfer"]["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["category"] == "appearance")
            .cloned()
            .unwrap_or_else(|| panic!("no appearance in {v}"))
    }

    #[test]
    fn an_imports_styles_are_interpreted_and_its_containers_retained() {
        // Two styled items of eight instances each; the presentation
        // representation holding them is retained.
        let (_d, mut s, v) = imported("painted.stp", json!({}));
        let a = appearance(&v);
        assert_eq!(a["interpreted"]["count"], 16, "{a}");
        assert_eq!(a["retained"]["count"], 1, "{a}");
        assert!(a.get("unplaced").is_none());
        // import.report says the same of the committed file.
        let path = v["file"]["path"].as_str().unwrap().to_owned();
        let r = call(&mut s, "import.report", json!({"file": path})).unwrap();
        assert_eq!(appearance(&r)["interpreted"], a["interpreted"]);
        // The assembly: the block's, the pin's (transparent: ten) and the
        // override's; three presentation representations.
        let (_d, _s, v) = imported("painted_assembly.stp", json!({}));
        let a = appearance(&v);
        assert_eq!(a["interpreted"]["count"], 26, "{a}");
        assert_eq!(a["retained"]["count"], 3, "{a}");
    }

    #[test]
    fn an_occurrence_style_no_instance_stands_for_is_unplaced() {
        let bytes = std::fs::read(fixture("painted_assembly.stp")).unwrap();
        let opened = ryustep::open(&bytes).unwrap();
        let none = std::collections::BTreeSet::new();
        let (instances, unplaced) =
            interpreted(&opened, &none, &Default::default(), &Default::default());
        assert!(instances.is_empty());
        assert_eq!(unplaced.len(), 1);
        let u = &unplaced[0];
        assert!(u["step"].as_str().unwrap().starts_with('#'));
        assert_eq!(u["usages"].as_array().unwrap().len(), 1);
    }

    /// `painted.stp`'s block, its body `colour` and no face styled: the
    /// same geometry, so an update keeps every name.
    fn repainted(colour: [u8; 3]) -> Vec<u8> {
        let b = ryukei::primitive::block(
            ryukei::name::OpKey(1),
            0.01,
            0.02,
            0.03,
            &ryukei::geom::Rigid::IDENTITY,
        )
        .unwrap()
        .0;
        let model = ryustep::WriteModel {
            products: vec![ryustep::Product {
                id: "block".into(),
                name: "block".into(),
                bodies: vec![b],
                names: vec!["body".into()],
                ..Default::default()
            }],
        };
        let paints = ryustep::Paints {
            bodies: vec![ryustep::BodyPaint {
                product: 0,
                body: 0,
                base: Some(ryustep::Paint {
                    colour,
                    opacity: 1.0,
                }),
                faces: Vec::new(),
            }],
            occurrences: Vec::new(),
        };
        let opts = ryustep::WriteOptions {
            unit: ryustep::LengthUnit::Millimeter,
            ..Default::default()
        };
        ryustep::write_styled(&model, &[], &paints, &opts)
            .unwrap()
            .bytes
    }

    #[test]
    fn an_update_brings_the_new_files_colours_and_keeps_a_persons() {
        let (_d, mut s, v) = imported("painted.stp", json!({}));
        let part = part_of(&v, "part", 0);
        let stored = v["file"]["path"].as_str().unwrap().to_owned();
        let get = |s: &mut Session| {
            call(s, "appearance.get", json!({"part": part.as_str()})).unwrap()["solids"][0].clone()
        };
        let before = get(&mut s);
        let blue = before["faces"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        // A person's face entry on another face.
        let solid = before["solid"].as_str().unwrap().to_owned();
        let names = crate::appearance::tests::face_names(&mut s, part.as_str(), &solid);
        let other = names.iter().find(|n| **n != blue).unwrap().clone();
        call(
            &mut s,
            "appearance.set",
            json!({"entities": [format!("{part}/{solid}/{other}")], "colour": "#ffffff"}),
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let next = dir.path().join("painted.stp");
        std::fs::write(&next, repainted([0, 255, 0])).unwrap();
        call(
            &mut s,
            "import",
            json!({"path": next, "solid": true, "update": stored}),
        )
        .unwrap();
        let after = get(&mut s);
        assert_eq!(after["colour"], "#00ff00", "{after}");
        assert_eq!(after["source"]["colour"], "file");
        // The old file's blue face is gone with it; the person's stays.
        assert!(after["faces"].get(&blue).is_none(), "{after}");
        assert_eq!(after["faces"][&other]["colour"], "#ffffff");
    }

    /// #2612: every reading of an assembly's looks found each part's file
    /// colours again. They are found again only for a part whose file or
    /// bodies changed, and every answer is a new session's.
    #[test]
    fn a_parts_file_colours_are_worked_out_once() {
        let (dir, mut s, v) = imported("painted_assembly.stp", json!({}));
        let rack = part_of(&v, "assembly", 0);
        let block = part_of(&v, "part", 0);
        let stored = v["file"]["path"].as_str().unwrap().to_owned();
        let read = |s: &mut Session| {
            WORKED_OUT.with(|n| n.set(0));
            let now = appearance_of(s, &rack);
            let worked_out = WORKED_OUT.with(|n| n.get());
            let mut fresh = Session::open(dir.path()).unwrap();
            assert_eq!(now, appearance_of(&mut fresh, &rack));
            (now, worked_out)
        };
        let (first, n) = read(&mut s);
        assert!(n > 0);
        assert_eq!(read(&mut s), (first.clone(), 0));
        // What is kept counts against the memory budget.
        s = s.with_budget(1 << 30);
        s.trim();
        let fixed = s.budget_status()["fixed"].clone();
        assert!(fixed["file_looks"].as_u64().unwrap() > 0, "{fixed}");
        // A colour moves its part's revision, not what its file gives it.
        let blue = json!({"entities": [block.as_str()], "colour": "#0000ff"});
        call(&mut s, "appearance.set", blue).unwrap();
        assert_eq!(read(&mut s).1, 0);
        // Turned off and on again.
        for off in [true, false] {
            let p = block.as_str();
            let v = json!({"entities": [p], "file_styles": !off});
            call(&mut s, "appearance.set", v).unwrap();
            assert_eq!(read(&mut s).1, 0, "off: {off}");
        }
        // The same shapes in other colours, under the same name: the
        // file's bytes say so.
        let file = dir.path().join(&stored);
        let old = std::fs::read_to_string(&file).unwrap();
        let new = old.replace("COLOUR_RGB('',1.,0.,0.)", "COLOUR_RGB('',0.,1.,1.)");
        assert_ne!(old, new, "{old}");
        let next = dir.path().join("next.stp");
        std::fs::write(&next, new).unwrap();
        let update = json!({"path": next, "solid": true, "update": stored});
        call(&mut s, "import", update).unwrap();
        let (now, n) = read(&mut s);
        assert!(n > 0);
        assert_ne!(now, first);
    }

    fn appearance_of(s: &mut Session, part: &Id) -> Value {
        call(s, "appearance.get", json!({"part": part.as_str()})).unwrap()
    }
}
