#![allow(warnings)]
// Appearance: the colours and opacities models are drawn in, from
// `parts/<part>/appearance.json` ([`crate::doc::appearance`]) and the
// material library, for `render`, the app and agents.
//
// Each face's colour and opacity are worked out one at a time, from the
// most specific entry that sets them: an assembly's entries for the
// occurrence's solid, then for its instance path from the longest to the
// shortest (the outermost assembly first, then each subassembly's own),
// then the part's entry for the face, its solid and the part itself. A
// colour ends at the first entry with `colour` or `material` (the part's
// material's colour); with none, the material's colour, else the
// viewer's own default. An opacity with none is 1. An occurrence pinned
// at a release label is drawn with its part's appearance as the working
// files have it: appearance is never released.
//
// `appearance.get` gives every drawn solid's appearance, `appearance.set`
// and `appearance.clear` write entries, one logged, undoable change of
// one part each, guarded by its revision. An entry naming a solid, face
// or occurrence the model no longer has is kept and reported
// (`appearance_unresolved`), never moved to another.
//
// Between the levels of entries sits the file layer (design 448,
// [`crate::old_file_styles`]): the styles an imported part's committed STEP
// files give its occurrences, faces and bodies, each one step under the
// entries of its level: an assembly's occurrence entries, then the
// files' occurrence styles; the face entry, the file's face style; the
// solid entry, the file's body style; then the part entry, the material
// and the viewer. `file_styles: false` in a part's (or an assembly's)
// `part` entry turns its layer off.

use crate::assembly::path_text;
use crate::doc::appearance::{APPEARANCE, AppearanceFile, Look, check_opacity, face_key};
use crate::doc::assembly::Rev;
use crate::doc::files::{Feature, PartKind};
use crate::doc::id::Id;
use crate::doc::materials::check_colour;
use crate::doc::project::part_dir;
use crate::error::{Code, Error, Result};
use crate::part::{check_revision, part_id, part_kind};
use crate::rebuild::Built;
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Where a look in a face's chain comes from (design 448).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// An entry of the project's `appearance.json` files.
    Entry,
    /// The file layer of an imported STEP file.
    File,
}

/// A face's appearance as drawn: its colour (`#rrggbb`; `None` for the
/// viewer's default), its opacity, and whether an imported file gave
/// each.
#[derive(Clone, Debug, PartialEq)]
pub struct Effective {
    pub colour: Option<String>,
    pub opacity: f64,
    /// `[colour, opacity]`: from an imported file's styles.
    pub from_file: [bool; 2],
}

impl Default for Effective {
    fn default() -> Self {
        Effective {
            colour: None,
            opacity: 1.0,
            from_file: [false; 2],
        }
    }
}

impl Effective {
    /// As answers give it: `source` names the values a file gave, and is
    /// left out when none did.
    pub fn to_json(&self) -> Value {
        let mut v = json!({"opacity": crate::doc::files::number(self.opacity)});
        if let Some(c) = &self.colour {
            v["colour"] = json!(c);
        }
        if self.from_file != [false; 2] {
            let mut source = Map::new();
            if self.from_file[0] {
                source.insert("colour".into(), json!("file"));
            }
            if self.from_file[1] {
                source.insert("opacity".into(), json!("file"));
            }
            v["source"] = Value::Object(source);
        }
        v
    }

    /// Its colour as `render` draws it, `default` when it has none.
    pub fn rgb(&self, default: crate::render::Rgb) -> crate::render::Rgb {
        self.colour.as_deref().and_then(rgb).unwrap_or(default)
    }
}

/// `#rrggbb` as `render`'s colours: sRGB in `[0, 1]`.
pub fn rgb(c: &str) -> Option<crate::render::Rgb> {
    let c = c.strip_prefix('#').filter(|c| c.len() == 6)?;
    let byte = |k: usize| u8::from_str_radix(&c[k..k + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?].map(|b| f32::from(b) / 255.0))
}

/// What a chain of looks, most specific first, makes of a face whose
/// part's material's colour is `material`.
pub fn effective(chain: &[(&Look, Source)], material: Option<&str>) -> Effective {
    let hit = chain.iter().find(|(l, _)| l.colour.is_some() || l.material);
    let (colour, colour_file) = match hit {
        Some((l, s)) if l.colour.is_some() => (l.colour.clone(), *s == Source::File),
        _ => (material.map(str::to_owned), false),
    };
    let (opacity, opacity_file) = chain
        .iter()
        .find_map(|(l, s)| l.opacity.map(|o| (o, *s == Source::File)))
        .unwrap_or((1.0, false));
    Effective {
        colour,
        opacity,
        from_file: [colour_file, opacity_file],
    }
}

/// A drawn solid's appearance: its faces', all `base` but those in
/// `faces`, by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SolidLook {
    pub base: Effective,
    pub faces: BTreeMap<String, Effective>,
}

impl SolidLook {
    /// The appearance of the face named `name`.
    pub fn face(&self, name: &str) -> &Effective {
        self.faces.get(name).unwrap_or(&self.base)
    }

    /// Whether every face is drawn opaque in the viewer's own colour.
    pub fn is_plain(&self) -> bool {
        self.base == Effective::default() && self.faces.is_empty()
    }
}

/// A part's appearance file, when it has one that reads.
fn file<'a>(session: &'a Session, part: &Id) -> Option<&'a AppearanceFile> {
    session
        .project()
        .parts
        .get(part)?
        .appearance
        .as_ref()?
        .as_ref()
        .ok()
}

/// The colour of `part`'s material, if it has one with a colour.
fn material_colour(
    session: &Session,
    library: &crate::doc::materials::Materials,
    part: &Id,
) -> Option<String> {
    let named = crate::materials::material_of(session, part);
    library.of(named.as_deref())?.1.colour.clone()
}

/// One solid as a view draws it: its key (a part's founder, or an
/// assembly's `<path>/<founder>`), the part it is a solid of, its founder,
/// its body, and the assemblies' entries over it, most specific first.
#[derive(Clone, Debug)]
pub struct Drawn {
    pub key: String,
    pub part: Id,
    pub founder: Id,
    pub built: Arc<Built>,
    /// What its solid's chain did to the names it retired: a colour on a
    /// face a later feature split colours every piece (design 447).
    pub lineage: Arc<crate::reference::Lineage>,
    /// The assemblies' entries over it, then the files' occurrence
    /// styles, most specific first.
    pub above: Vec<(Look, Source)>,
    /// Its part is another project's (a dependency's): this project's
    /// files say nothing of its own look or material (#386).
    pub foreign: bool,
}

/// The part an instance step of `assembly` places: its own instance's,
/// or for a pattern's copy (`<pattern>:<i>`), its seed's, the next step.
/// Returns the part and how many steps it took.
fn placed(session: &Session, assembly: &Id, steps: &[Id]) -> Option<(Id, usize)> {
    let p = session.project().parts.get(assembly)?;
    let (instance, used) = match steps {
        [copy, seed, ..] if copy.copy_of().is_some() => (seed, 2),
        [one, ..] => (one, 1),
        [] => return None,
    };
    match p.features.get(instance)? {
        // Another project's part isn't this project's to look in (#386).
        Ok(Feature::Instance(i)) if matches!(i.rev, Rev::Foreign { .. }) => None,
        Ok(Feature::Instance(i)) => Some((i.part.clone(), used)),
        _ => None,
    }
}

/// The assemblies an occurrence at `path` in `root` lies in, from the
/// root down, each with where its own part of the path starts.
fn assemblies(session: &Session, root: &Id, path: &[Id]) -> Vec<(Id, usize)> {
    let mut out = vec![(root.clone(), 0)];
    loop {
        let (assembly, start) = out.last().expect("the root at least").clone();
        let Some((part, used)) = placed(session, &assembly, &path[start..]) else {
            break;
        };
        let deeper = start + used < path.len()
            && session
                .project()
                .parts
                .get(&part)
                .is_some_and(|p| part_kind(p) == PartKind::Assembly);
        if !deeper {
            break;
        }
        out.push((part, start + used));
    }
    out
}

/// The file layers one request has worked out, by part: `None` for one
/// with none, or whose `part` entry turns its layer off.
#[derive(Default)]
pub struct Layers(BTreeMap<Id, Option<Arc<AppearanceFile>>>);

/// Whether `part`'s own entry turns its file layer off.
fn layer_off(session: &Session, part: &Id) -> bool {
    file(session, part)
        .and_then(|f| f.part.as_ref())
        .is_some_and(|p| p.no_file_styles)
}

impl Layers {
    /// A part's layer, from its import features' bodies (rebuilt). A
    /// part with no import feature is never rebuilt for it.
    pub fn part(&mut self, session: &mut Session, part: &Id) -> Option<Arc<AppearanceFile>> {
        if let Some(l) = self.0.get(part) {
            return l.clone();
        }
        let imports = session.project().parts.get(part).is_some_and(|p| {
            p.features
                .values()
                .any(|f| matches!(f, Ok(Feature::Import(_))))
        });
        let l = if !imports || layer_off(session, part) {
            None
        } else {
            session
                .rebuilt(part)
                .ok()
                .cloned()
                .and_then(|r| {
                    let p = session.project().parts.get(part)?;
                    Some(crate::old_file_styles::of_part(p, &r))
                })
                .filter(|f| !f.is_empty())
                .map(Arc::new)
        };
        self.0.insert(part.clone(), l.clone());
        l
    }

    /// An assembly's layer, from its imported instances' usages.
    pub fn assembly(&mut self, session: &Session, part: &Id) -> Option<Arc<AppearanceFile>> {
        if let Some(l) = self.0.get(part) {
            return l.clone();
        }
        let project = session.project();
        let l = project
            .parts
            .get(part)
            .filter(|_| !layer_off(session, part))
            .map(|p| {
                crate::old_file_styles::of_assembly(p, &|id| project.parts.get(id), &|path| {
                    project.imports.get(path)
                })
            })
            .filter(|f| !f.is_empty())
            .map(Arc::new);
        self.0.insert(part.clone(), l.clone());
        l
    }
}

/// The entries of an assembly's file `f` over solid `founder` of the
/// occurrence whose path below that assembly is `rest`: the solid's
/// entry, then the path's from the longest to the shortest.
pub fn over(f: &AppearanceFile, rest: &[Id], founder: &Id) -> Vec<Look> {
    let mut out = Vec::new();
    out.extend(
        f.occurrences
            .get(&format!("{}/{founder}", path_text(rest)))
            .cloned(),
    );
    for k in (1..=rest.len()).rev() {
        out.extend(f.occurrences.get(&path_text(&rest[..k])).cloned());
    }
    out
}

/// What the assemblies over solid `founder` of the occurrence at `path`
/// in `root` say, most specific first: every assembly's entries (from the
/// root down), then every assembly's file layer the same way.
pub fn above(
    session: &Session,
    layers: &mut Layers,
    root: &Id,
    path: &[Id],
    founder: &Id,
) -> Vec<(Look, Source)> {
    let chain = assemblies(session, root, path);
    let mut out = Vec::new();
    for (assembly, start) in &chain {
        if let Some(f) = file(session, assembly) {
            out.extend(
                over(f, &path[*start..], founder)
                    .into_iter()
                    .map(|l| (l, Source::Entry)),
            );
        }
    }
    for (assembly, start) in &chain {
        if let Some(f) = layers.assembly(session, assembly) {
            out.extend(
                over(&f, &path[*start..], founder)
                    .into_iter()
                    .map(|l| (l, Source::File)),
            );
        }
    }
    out
}

/// Every solid `part` draws: a part's solids as shown, an assembly's
/// occurrences' solids.
pub fn drawn(session: &mut Session, part: &Id) -> Result<Vec<Drawn>> {
    drawn_with(session, &mut Layers::default(), part)
}

/// [`drawn`], with the file layers worked out so far.
pub fn drawn_with(session: &mut Session, layers: &mut Layers, part: &Id) -> Result<Vec<Drawn>> {
    let p = session.project().part(part)?;
    if part_kind(p) == PartKind::Assembly {
        let model = session.model(part, &Rev::Working)?;
        let mut out = Vec::new();
        for o in &model.occurrences {
            let path = path_text(&o.path);
            for s in &o.solids {
                out.push(Drawn {
                    key: format!("{path}/{}", s.founder),
                    part: o.part.clone(),
                    founder: s.founder.clone(),
                    built: Arc::clone(&s.built),
                    lineage: Arc::clone(&s.lineage),
                    above: above(session, layers, part, &o.path, &s.founder),
                    foreign: matches!(o.rev, Rev::Foreign { .. }),
                });
            }
        }
        return Ok(out);
    }
    let solids = crate::solid::Solids::of(p);
    let built = session.rebuilt(part)?;
    Ok(built
        .shown(&solids)
        .into_iter()
        .filter_map(|s| {
            let (f, b) = s.state?;
            Some(Drawn {
                key: s.solid.to_string(),
                part: part.clone(),
                founder: s.solid.clone(),
                built: Arc::clone(b),
                lineage: Arc::new(crate::reference::Lineage::of(&solids, s.solid, f, built)),
                above: Vec::new(),
                foreign: false,
            })
        })
        .collect())
}

/// The entries of `f` over faces of `d`'s solid, by the name of the face
/// they colour now: one naming a face the body has, else one naming a
/// face a later feature split, on each piece (design 447); a piece's own
/// entry wins over a followed one, whatever the key order.
fn faces_named<'a>(d: &Drawn, f: Option<&'a AppearanceFile>) -> BTreeMap<String, &'a Look> {
    use crate::reference::{Follow, Followed};
    let mut named = BTreeMap::new();
    let mut followed = BTreeMap::new();
    let prefix = format!("{}/", d.founder);
    for (k, l) in f.into_iter().flat_map(|f| &f.faces) {
        let Some(name) = k.strip_prefix(&prefix) else {
            continue;
        };
        let Some(n) = crate::doc::reference::parse_name(name) else {
            continue;
        };
        if d.built.body.by_name(n).is_some() {
            named.insert(name.to_owned(), l);
        } else if let Followed::To(_, t) = d.lineage.follow(n, Follow::All, &d.built.body) {
            for p in &t.pieces {
                followed.insert(p.to_string(), l);
            }
        }
    }
    for (p, l) in followed {
        named.entry(p).or_insert(l);
    }
    named
}

/// How `d` is drawn, its part's file layer `layer` and its material's
/// colour `material`.
pub fn look_of(
    session: &Session,
    d: &Drawn,
    layer: Option<&AppearanceFile>,
    material: Option<&str>,
) -> SolidLook {
    let (own, layer) = if d.foreign {
        (None, None)
    } else {
        (file(session, &d.part), layer)
    };
    let above: Vec<(&Look, Source)> = d.above.iter().map(|(l, s)| (l, *s)).collect();
    let key = d.founder.as_str();
    let mut tail: Vec<(&Look, Source)> = Vec::new();
    tail.extend(
        own.and_then(|f| f.solids.get(key))
            .map(|l| (l, Source::Entry)),
    );
    tail.extend(
        layer
            .and_then(|f| f.solids.get(key))
            .map(|l| (l, Source::File)),
    );
    tail.extend(
        own.and_then(|f| f.part.as_ref())
            .map(|l| (l, Source::Entry)),
    );
    let base = effective(&[above.as_slice(), tail.as_slice()].concat(), material);
    let own_faces = faces_named(d, own);
    let file_faces = faces_named(d, layer);
    let names: BTreeSet<&String> = own_faces.keys().chain(file_faces.keys()).collect();
    let mut faces = BTreeMap::new();
    for name in names {
        let mut chain = above.clone();
        chain.extend(own_faces.get(name).map(|l| (*l, Source::Entry)));
        chain.extend(file_faces.get(name).map(|l| (*l, Source::File)));
        chain.extend(tail.iter().copied());
        let e = effective(&chain, material);
        if e != base {
            faces.insert(name.clone(), e);
        }
    }
    SolidLook { base, faces }
}

/// How every solid `part` draws is drawn, by key.
pub fn looks(session: &mut Session, part: &Id) -> Result<BTreeMap<String, SolidLook>> {
    let library = crate::materials::library(session)?;
    let mut layers = Layers::default();
    let drawn = drawn_with(session, &mut layers, part)?;
    let mut colours: BTreeMap<Id, Option<String>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for d in &drawn {
        let (material, layer) = if d.foreign {
            (None, None)
        } else {
            let m = colours
                .entry(d.part.clone())
                .or_insert_with(|| material_colour(session, &library, &d.part))
                .clone();
            (m, layers.part(session, &d.part))
        };
        out.insert(
            d.key.clone(),
            look_of(session, d, layer.as_deref(), material.as_deref()),
        );
    }
    Ok(out)
}

/// The keys an assembly's entries may name: each instance path (and
/// every path above it) of its occurrences, and each occurrence's
/// solids.
fn occurrence_keys(session: &mut Session, part: &Id) -> Result<BTreeSet<String>> {
    let model = session.model(part, &Rev::Working)?;
    let mut keys = BTreeSet::new();
    for o in &model.occurrences {
        for k in 1..=o.path.len() {
            if o.path[k - 1].copy_of().is_none() {
                keys.insert(path_text(&o.path[..k]));
            }
        }
        let path = path_text(&o.path);
        for s in &o.solids {
            keys.insert(format!("{path}/{}", s.founder));
        }
    }
    Ok(keys)
}

/// A part's solids as shown, by founder, each with its body and whether
/// a face name is its (as written, or followed through its chain to the
/// pieces a later feature split it into, design 447).
fn shown_solids(session: &mut Session, part: &Id) -> Result<BTreeMap<Id, Shown>> {
    let p = session.project().part(part)?;
    let solids = crate::solid::Solids::of(p);
    let built = session.rebuilt(part)?;
    Ok(built
        .shown(&solids)
        .into_iter()
        .filter_map(|s| {
            let (f, b) = s.state?;
            Some((
                s.solid.clone(),
                Shown {
                    built: Arc::clone(b),
                    lineage: crate::reference::Lineage::of(&solids, s.solid, f, built),
                },
            ))
        })
        .collect())
}

/// A shown solid's body and lineage.
struct Shown {
    built: Arc<Built>,
    lineage: crate::reference::Lineage,
}

impl Shown {
    /// Whether `name` is a face of it, or was one a later feature split
    /// or merged into faces it has.
    fn has_face(&self, name: ryukei::name::Name) -> bool {
        use crate::reference::{Follow, Followed};
        match self.built.body.by_name(name) {
            Some(ryukei::topo::EntityId::Face(_)) => true,
            Some(_) => false,
            None => matches!(
                self.lineage.follow(name, Follow::All, &self.built.body),
                Followed::To(..)
            ),
        }
    }
}

/// `appearance_unresolved`, for `key` of `part`'s file at `pointer`.
fn unresolved(part: &Id, pointer: &str, key: &str, what: &str) -> Value {
    json!({
        "code": Code::AppearanceUnresolved,
        "message": format!("{part}'s appearance names {what} {key}, which the model no longer has: it is kept, and colours nothing"),
        "part": part,
        "pointer": pointer,
        "key": key,
    })
}

fn escape(k: &str) -> String {
    k.replace('~', "~0").replace('/', "~1")
}

/// What `part`'s appearance names that its model no longer has, as
/// `appearance_unresolved` warnings: entries naming solids not shown,
/// faces gone (with `removed_by`, the feature that took one away, where
/// the session's rebuild says), occurrences and their solids the assembly
/// doesn't place; and its file layer's face styles on faces gone
/// (`source: file`), never an error: a file's styles follow the file
/// (design 448). Empty for a part whose rebuild fails as a whole.
pub fn unresolved_entries(session: &mut Session, part: &Id) -> Vec<Value> {
    let mut out = match file(session, part).cloned() {
        Some(f) => entries_unresolved(session, part, &f),
        None => Vec::new(),
    };
    if let Some(layer) = Layers::default().part(session, part)
        && let Ok(shown) = shown_solids(session, part)
    {
        out.extend(file_unresolved(part, &layer, &shown));
    }
    out
}

/// `appearance_unresolved` for each face style of `part`'s file layer on
/// a shown solid's face the model no longer has (a solid not shown takes
/// its styles with it).
fn file_unresolved(part: &Id, layer: &AppearanceFile, shown: &BTreeMap<Id, Shown>) -> Vec<Value> {
    let mut out = Vec::new();
    for k in layer.faces.keys() {
        let Some((solid, name)) = k.rsplit_once('/') else {
            continue;
        };
        let Some(b) = Id::solid_key(solid, "solid")
            .ok()
            .and_then(|s| shown.get(&s))
        else {
            continue;
        };
        let alive = crate::doc::reference::parse_name(name)
            .is_some_and(|n| b.built.body.by_name(n).is_some() || b.has_face(n));
        if alive {
            continue;
        }
        out.push(json!({
            "code": Code::AppearanceUnresolved,
            "message": format!(
                "{part}'s imported file colours the face {k}, which the model no longer has: it colours nothing"
            ),
            "part": part,
            "key": k,
            "source": "file",
        }));
    }
    out
}

/// The entries of `part`'s appearance file `f` that its model no
/// longer has, as `appearance_unresolved` warnings.
fn entries_unresolved(session: &mut Session, part: &Id, f: &AppearanceFile) -> Vec<Value> {
    let mut out = Vec::new();
    if !f.occurrences.is_empty() {
        let Ok(keys) = occurrence_keys(session, part) else {
            return out;
        };
        for k in f.occurrences.keys().filter(|k| !keys.contains(*k)) {
            out.push(unresolved(
                part,
                &format!("/occurrences/{}", escape(k)),
                k,
                "the occurrence",
            ));
        }
        return out;
    }
    let Ok(shown) = shown_solids(session, part) else {
        return out;
    };
    for k in f.solids.keys() {
        if Id::solid_key(k, "solid").is_ok_and(|s| !shown.contains_key(&s)) {
            out.push(unresolved(
                part,
                &format!("/solids/{}", escape(k)),
                k,
                "the solid",
            ));
        }
    }
    for k in f.faces.keys() {
        let Some((solid, name)) = k.rsplit_once('/') else {
            continue;
        };
        let solid = Id::solid_key(solid, "solid").ok();
        let alive = solid.as_ref().and_then(|s| shown.get(s)).is_some_and(|b| {
            crate::doc::reference::parse_name(name)
                .is_some_and(|n| b.built.body.by_name(n).is_some() || b.has_face(n))
        });
        if alive {
            continue;
        }
        let mut w = unresolved(part, &format!("/faces/{}", escape(k)), k, "the face");
        if let Some(by) = solid.and_then(|s| session.removed_from(part, &s, name)) {
            w["removed_by"] = json!(by);
        }
        out.push(w);
    }
    out
}

/// The parts `appearance.get` and `render` answer for: the one asked for,
/// or the project's model.
fn parts_of(session: &Session, part: Option<&str>) -> Result<Vec<Id>> {
    match part {
        Some(p) => {
            let id = part_id(p)?;
            session.project().part(&id)?;
            Ok(vec![id])
        }
        None => Ok(crate::assembly::shown_parts(session.project())),
    }
}

/// `appearance.get`: every solid `part` draws (else the project's model),
/// each with its appearance (`colour` left out for the viewer's own) and
/// the faces drawn otherwise, by name; each part's revision; and the
/// entries naming what the model no longer has as warnings.
pub fn get(session: &mut Session, part: Option<&str>) -> Result<Value> {
    let parts = parts_of(session, part)?;
    let mut solids = Vec::new();
    let mut revisions = Map::new();
    let mut warnings = Vec::new();
    let mut reached: BTreeSet<Id> = BTreeSet::new();
    for p in &parts {
        for (key, look) in looks(session, p)? {
            let mut v = look.base.to_json();
            v["part"] = json!(p);
            v["solid"] = json!(key);
            if !look.faces.is_empty() {
                let faces: Map<String, Value> = look
                    .faces
                    .iter()
                    .map(|(n, e)| (n.clone(), e.to_json()))
                    .collect();
                v["faces"] = Value::Object(faces);
            }
            solids.push(v);
        }
        reached.insert(p.clone());
        if part_kind(session.project().part(p)?) == PartKind::Assembly {
            let model = session.model(p, &Rev::Working)?;
            for o in &model.occurrences {
                // Another project's part has no revision or entries here.
                if !matches!(o.rev, Rev::Foreign { .. }) {
                    reached.insert(o.part.clone());
                }
                reached.extend(assemblies(session, p, &o.path).into_iter().map(|(a, _)| a));
            }
        }
    }
    for p in &reached {
        revisions.insert(p.to_string(), json!(session.project().part(p)?.revision));
        warnings.extend(unresolved_entries(session, p));
    }
    Ok(json!({"solids": solids, "revisions": revisions, "warnings": warnings}))
}

/// What an entry of a part's file a reference names: `part`, a solid,
/// a face, or (in an assembly) an occurrence or an occurrence's solid.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Entry {
    Part,
    Solid(String),
    Face(String),
    Occurrence(String),
}

impl Entry {
    /// Its key as `appearance.set` answers it: `part`, or the entry's
    /// pointer.
    pub fn pointer(&self) -> String {
        match self {
            Entry::Part => "/part".into(),
            Entry::Solid(k) => format!("/solids/{}", escape(k)),
            Entry::Face(k) => format!("/faces/{}", escape(k)),
            Entry::Occurrence(k) => format!("/occurrences/{}", escape(k)),
        }
    }

    fn get<'a>(&self, f: &'a AppearanceFile) -> Option<&'a Look> {
        match self {
            Entry::Part => f.part.as_ref(),
            Entry::Solid(k) => f.solids.get(k),
            Entry::Face(k) => f.faces.get(k),
            Entry::Occurrence(k) => f.occurrences.get(k),
        }
    }

    fn put(&self, f: &mut AppearanceFile, look: Option<Look>) {
        match (self, look) {
            (Entry::Part, l) => f.part = l,
            (Entry::Solid(k), Some(l)) => drop(f.solids.insert(k.clone(), l)),
            (Entry::Solid(k), None) => drop(f.solids.remove(k)),
            (Entry::Face(k), Some(l)) => drop(f.faces.insert(k.clone(), l)),
            (Entry::Face(k), None) => drop(f.faces.remove(k)),
            (Entry::Occurrence(k), Some(l)) => drop(f.occurrences.insert(k.clone(), l)),
            (Entry::Occurrence(k), None) => drop(f.occurrences.remove(k)),
        }
    }
}

fn not_colourable(reference: &str, why: &str) -> Error {
    Error::new(
        Code::InvalidParam,
        format!("{reference} can't be coloured: {why}"),
    )
    .with("entity", reference)
}

/// The part a reference is in and the entry it names, read from its
/// text and the part's kind alone (so an entry the model has lost can be
/// cleared).
pub fn entry_of(session: &Session, reference: &str) -> Result<(Id, Entry)> {
    entry_of_with(session, reference, false)
}

/// [`entry_of`]; `whole` lets an assembly be named alone (its `part`
/// entry, which holds only `file_styles`).
fn entry_of_with(session: &Session, reference: &str, whole: bool) -> Result<(Id, Entry)> {
    let (part, rest) = match reference.split_once('/') {
        Some((p, r)) => (part_id(p)?, Some(r)),
        None => (part_id(reference)?, None),
    };
    let p = session.project().part(&part)?;
    let assembly = part_kind(p) == PartKind::Assembly;
    let Some(rest) = rest else {
        if assembly && !whole {
            return Err(not_colourable(
                reference,
                "an assembly colours its occurrences (<assembly>/<instance>…) and their solids",
            ));
        }
        return Ok((part, Entry::Part));
    };
    let segments: Vec<&str> = rest.split('/').collect();
    let is_name = |s: &str| crate::doc::reference::parse_name(s).is_some();
    if assembly {
        if segments.len() > 1 && is_name(segments[segments.len() - 1]) {
            return Err(not_colourable(
                reference,
                "an assembly colours occurrences and their solids, not faces: colour the face in its part",
            ));
        }
        for s in &segments {
            crate::doc::id::parse_step(s, "").map_err(|mut e| {
                e.code = Code::InvalidParam;
                e.with("entity", reference)
            })?;
        }
        return Ok((part, Entry::Occurrence(rest.to_owned())));
    }
    // A solid by its key, an inserted one's `<insert>/…/<solid>` too
    // (#1700), and a face of it by its name after the key. A key of more
    // than one segment starts with one of the part's inserts; anything
    // else (a sketch's entity) can't be coloured.
    let last = segments[segments.len() - 1];
    let (key, name) = match segments.len() > 1 && is_name(last) {
        true => (&segments[..segments.len() - 1], Some(last)),
        false => (&segments[..], None),
    };
    let inserted = |first: &str| {
        Id::parse(first, "feature").is_ok_and(|f| {
            matches!(
                p.features.get(&f),
                Some(Ok(crate::doc::files::Feature::Insert(_)))
            )
        })
    };
    if key.len() == 1 || inserted(key[0]) {
        let solid = Id::solid_key(&key.join("/"), "solid")?;
        return Ok((
            part,
            match name {
                Some(n) => Entry::Face(face_key(solid.as_str(), n)),
                None => Entry::Solid(solid.to_string()),
            },
        ));
    }
    Err(not_colourable(
        reference,
        "a part colours itself, its solids (<part>/<solid>, an inserted one by its key \
         <part>/<insert>/…/<solid>) and their faces (<part>/<solid>/<name>); not edges, vertices or sketches",
    ))
}

/// Checks that `entry` of `part` names something the model has now.
fn check_resolves(session: &mut Session, part: &Id, entry: &Entry, reference: &str) -> Result<()> {
    let missing = |what: &str| {
        Error::new(
            Code::NotFound,
            format!("{reference} names no {what} of {part}'s model"),
        )
        .with("entity", reference)
    };
    match entry {
        Entry::Part => Ok(()),
        Entry::Solid(k) => {
            let shown = shown_solids(session, part)?;
            Id::solid_key(k, "solid")
                .ok()
                .filter(|s| shown.contains_key(s))
                .map(drop)
                .ok_or_else(|| missing("solid"))
        }
        Entry::Face(k) => {
            let (solid, name) = k.rsplit_once('/').expect("a face key has a solid");
            let shown = shown_solids(session, part)?;
            let body = Id::solid_key(solid, "solid")
                .ok()
                .and_then(|s| shown.get(&s))
                .ok_or_else(|| missing("solid"))?;
            let n = crate::doc::reference::parse_name(name).ok_or_else(|| missing("face"))?;
            match body.built.body.by_name(n) {
                Some(ryukei::topo::EntityId::Face(_)) => Ok(()),
                Some(_) => Err(not_colourable(
                    reference,
                    "it is an edge or a vertex; colour faces",
                )),
                // A face a later feature split: every piece takes it.
                None if body.has_face(n) => Ok(()),
                None => Err(missing("face")),
            }
        }
        Entry::Occurrence(k) => {
            if occurrence_keys(session, part)?.contains(k) {
                Ok(())
            } else {
                Err(missing("occurrence or occurrence's solid"))
            }
        }
    }
}

/// What `appearance.set` changes in an entry.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub colour: Option<String>,
    pub material: bool,
    pub opacity: Option<f64>,
    /// Fields taken out: `colour` (and `material`) or `opacity`.
    pub unset: Vec<String>,
    /// The part entry's `file_styles`: `false` turns the file layer off,
    /// `true` on again (design 448).
    pub file_styles: Option<bool>,
}

impl Change {
    /// Whether it changes `file_styles` and nothing else: what an
    /// assembly's own entry takes.
    fn file_styles_only(&self) -> bool {
        self.file_styles.is_some()
            && self.colour.is_none()
            && !self.material
            && self.opacity.is_none()
            && self.unset.is_empty()
    }
}

impl Change {
    fn check(&self) -> Result<()> {
        if let Some(c) = &self.colour {
            check_colour(c)?;
        }
        if self.colour.is_some() && self.material {
            return Err(Error::new(
                Code::InvalidParam,
                "give a colour or the material's colour, not both",
            ));
        }
        if let Some(o) = self.opacity
            && check_opacity(Some(o)).is_none()
        {
            return Err(Error::new(
                Code::InvalidParam,
                format!("bad opacity {o}: expected above 0 and at most 1"),
            )
            .with("opacity", o));
        }
        for u in &self.unset {
            if !matches!(u.as_str(), "colour" | "opacity") {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("can't unset {u:?}: unset colour or opacity"),
                )
                .with("unset", u));
            }
        }
        if self.colour.is_none()
            && !self.material
            && self.opacity.is_none()
            && self.unset.is_empty()
            && self.file_styles.is_none()
        {
            return Err(Error::new(
                Code::InvalidParam,
                "nothing to set: give a colour, the material's colour, an opacity or what to unset",
            ));
        }
        Ok(())
    }

    fn apply(&self, look: Option<&Look>) -> Option<Look> {
        let mut l = look.cloned().unwrap_or_default();
        for u in &self.unset {
            match u.as_str() {
                "colour" => {
                    l.colour = None;
                    l.material = false;
                }
                _ => l.opacity = None,
            }
        }
        if let Some(c) = &self.colour {
            l.colour = Some(c.to_ascii_lowercase());
            l.material = false;
        }
        if self.material {
            l.colour = None;
            l.material = true;
        }
        if let Some(o) = self.opacity {
            l.opacity = Some(o);
        }
        if let Some(on) = self.file_styles {
            l.no_file_styles = !on;
        }
        (!l.is_empty()).then_some(l)
    }
}

/// The part every reference is in, and the entries they name; one part
/// only.
fn entries(
    session: &Session,
    references: &[String],
    whole: bool,
) -> Result<(Id, Vec<(String, Entry)>)> {
    if references.is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            "name what to colour: a part, a solid, a face or an occurrence",
        ));
    }
    let mut part: Option<Id> = None;
    let mut out = Vec::new();
    for r in references {
        let (p, e) = entry_of_with(session, r, whole)?;
        if let Some(first) = &part
            && *first != p
        {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{r} is in {p}, not {first}: colour one part at a time"),
            )
            .with("entity", r));
        }
        part = Some(p);
        out.push((r.clone(), e));
    }
    Ok((part.expect("one reference at least"), out))
}

/// Writes `file` as `part`'s appearance, or removes it when empty, and
/// answers each entry now.
fn write(
    session: &mut Session,
    part: &Id,
    file: &AppearanceFile,
    touched: &[(String, Entry)],
) -> Result<Value> {
    let at = part_dir(session.root(), part).join(APPEARANCE);
    if file.is_empty() {
        session.remove_file(&at)?;
    } else {
        session.write_json(&at, &file.to_json())?;
    }
    session.reload()?;
    let p = session.project().part(part)?;
    let entries: Vec<Value> = touched
        .iter()
        .map(|(r, e)| {
            json!({
                "entity": r,
                "pointer": e.pointer(),
                "look": e.get(file).map_or(Value::Null, Look::to_json),
            })
        })
        .collect();
    Ok(json!({"part": part, "entries": entries, "revision": p.revision}))
}

/// The part's appearance as it stands: its file, or none; refused while
/// the file doesn't read.
fn current(session: &Session, part: &Id) -> Result<AppearanceFile> {
    match &session.project().part(part)?.appearance {
        None => Ok(AppearanceFile::default()),
        Some(Ok(f)) => Ok(f.clone()),
        Some(Err(e)) => Err(e.clone()),
    }
}

/// `appearance.set`: `change` laid over each entry `references` name, all
/// in one part, each naming something its model has now.
pub fn set(
    session: &mut Session,
    references: &[String],
    change: &Change,
    expected: Option<&str>,
) -> Result<Value> {
    change.check()?;
    let (part, touched) = entries(session, references, change.file_styles_only())?;
    if change.file_styles.is_some() && touched.iter().any(|(_, e)| *e != Entry::Part) {
        return Err(Error::new(
            Code::InvalidParam,
            "file_styles is the part's: name the part alone",
        ));
    }
    check_revision(session.project().part(&part)?, expected)?;
    for (r, e) in &touched {
        check_resolves(session, &part, e, r)?;
    }
    let mut file = current(session, &part)?;
    for (_, e) in &touched {
        let now = change.apply(e.get(&file));
        e.put(&mut file, now);
    }
    write(session, &part, &file, &touched)
}

/// `appearance.clear`: each entry `references` name taken out, whether or
/// not the model still has what it names.
pub fn clear(
    session: &mut Session,
    references: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let (part, touched) = entries(session, references, false)?;
    check_revision(session.project().part(&part)?, expected)?;
    let mut file = current(session, &part)?;
    for (_, e) in &touched {
        e.put(&mut file, None);
    }
    write(session, &part, &file, &touched)
}

