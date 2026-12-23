//! Sketch text (design 1529, plan 55.B): fonts resolved, texts laid out at
//! their anchors, their glyphs as keyed curves, united.

use crate::doc::id::Id;
use crate::doc::project::ImportFile;
use crate::doc::sketch::FontRef;
use crate::doc::sketch::{Geometry, Sketch, Text, TextAlign, TextVAlign};
use crate::error::{Code, Error, Result};
use ryu_draw::font::layout::{self, Align, Layout, LayoutError, Spec, VAlign};
use ryu_draw::font::outline::Run;
use ryu_draw::font::outline::{Bundled, Font};
use ryukei::geom::{Curve2, Frame, KnotVector, Line2, NurbsCurve2, Point2};
use ryukei::name::OpKey;
use ryukei::sweep::{Loop, LoopKey, Segment, SegmentKey};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::OnceLock;

/// A text's face: a bundled one, or a project file's bytes as read.
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    Bundled(Bundled),
    File {
        path: String,
        bytes: Arc<[u8]>,
        blake3: String,
    },
}

impl Face {
    /// What names the exact face: its bundled ID, or its file's BLAKE3.
    pub fn id(&self) -> &str {
        match self {
            Face::Bundled(b) => b.id(),
            Face::File { blake3, .. } => blake3,
        }
    }

    /// The font as the file names it: the bundled ID, or the path.
    pub fn named(&self) -> &str {
        match self {
            Face::Bundled(b) => b.id(),
            Face::File { path, .. } => path,
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Face::Bundled(b) => b.bytes(),
            Face::File { bytes, .. } => bytes,
        }
    }
}

/// The bundled IDs, for `font_missing`'s list.
fn bundled_ids() -> Vec<&'static str> {
    Bundled::ALL.iter().map(|b| b.id()).collect()
}

/// `font_missing` for `font`: a bundled name ryucad doesn't know, or a
/// project file that isn't there.
pub fn font_missing(font: &str) -> Error {
    Error::new(
        Code::FontMissing,
        format!(
            "no font {font}: bundled fonts are {}; for any other, copy its file into the project's fonts/ folder and name its path",
            bundled_ids().join(", ")
        ),
    )
    .with("font", font)
    .with("bundled", bundled_ids())
    .with(
        "hint",
        "copy the font file into fonts/ (fonts/<name>.ttf or .otf), commit it, and name its path",
    )
}

/// The face `font` names: a bundled one by ID or by name, any case, or a
/// project file under `fonts/` whose hash is the one recorded.
pub fn resolve(font: &FontRef, fonts: &BTreeMap<String, ImportFile>) -> Result<Face> {
    match font {
        FontRef::Bundled(name) => Bundled::from_name(name)
            .map(Face::Bundled)
            .ok_or_else(|| font_missing(name)),
        FontRef::File { path, blake3 } => {
            let found = fonts.get(path).ok_or_else(|| font_missing(path))?;
            if found.blake3 != *blake3 {
                return Err(Error::new(
                    Code::FontMismatch,
                    format!("{path} has changed since its hash was recorded"),
                )
                .with("font", path)
                .with("recorded", blake3)
                .with("found", &found.blake3)
                .with(
                    "hint",
                    "set the text's font to the same path (sketch edit set font) to record the file as it is, or run `ryucad doctor --repair`",
                ));
            }
            Ok(Face::File {
                path: path.clone(),
                bytes: found.bytes.clone(),
                blake3: found.blake3.clone(),
            })
        }
    }
}

/// The face's font, read: a collection, CFF2, a face with no outlines or
/// no cap height, or bytes that aren't a font are `font_unsupported`.
pub fn font_of(face: &Face) -> Result<Font<'_>> {
    Font::from_bytes(face.bytes()).map_err(|e| {
        Error::new(
            Code::FontUnsupported,
            format!("{} can't be used: {}", face.named(), e.reason()),
        )
        .with("font", face.named())
        .with("reason", e.reason())
    })
}

fn sip(parts: &[&str]) -> u128 {
    let mut b = b"ryucad.text\0".to_vec();
    for (i, s) in parts.iter().enumerate() {
        if i > 0 {
            b.push(0);
        }
        b.extend_from_slice(s.as_bytes());
    }
    OpKey::from_bytes(&b).0
}

/// A text segment's key: `ryucad.text\0<part>\0<sketch>\0<entity>\0<char>\0<contour>\0<run>`.
pub fn segment_key(
    part: &Id,
    sketch: &Id,
    text: &Id,
    char: usize,
    contour: usize,
    run: usize,
) -> u128 {
    let (c, k, r) = (char.to_string(), contour.to_string(), run.to_string());
    sip(&[part.as_str(), sketch.as_str(), text.as_str(), &c, &k, &r])
}

/// A glyph contour's loop key, before the union: as its segments', less
/// the run.
pub fn loop_key(part: &Id, sketch: &Id, text: &Id, char: usize, contour: usize) -> u128 {
    let (c, k) = (char.to_string(), contour.to_string());
    sip(&[part.as_str(), sketch.as_str(), text.as_str(), &c, &k])
}

/// Where a text's segment came from: its character (line breaks counted),
/// the glyph, its contour and run, and for a piece of a segment the
/// union cut, its place along it.
#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub entity: Id,
    pub char: usize,
    pub glyph: char,
    pub contour: usize,
    pub run: usize,
    pub piece: Option<usize>,
}

/// A text's glyphs as united, keyed loops, oriented and nested by the
/// union, and the origin of each of their segments.
#[derive(Debug)]
pub struct TextLoops {
    pub loops: Vec<Loop>,
    pub origins: BTreeMap<u128, Origin>,
}

/// A run as the trimmed kernel curve it is: a line, or a clamped
/// non-rational B-spline of its degree.
fn curve(r: &Run) -> std::result::Result<(Curve2, f64, f64), ryukei::Error> {
    match r {
        Run::Line([a, b]) => {
            let (p, q) = (Point2::new(a[0], a[1]), Point2::new(b[0], b[1]));
            Ok((Curve2::Line2(Line2::through(p, q)?), 0.0, p.distance(q)))
        }
        Run::Spline {
            degree,
            points,
            knots,
            mults,
        } => {
            let k = KnotVector::clamped(*degree, knots, mults)?;
            let pts = points.iter().map(|p| Point2::new(p[0], p[1])).collect();
            let n = NurbsCurve2::new(k, pts, None)?;
            let [t0, t1] = n.domain();
            Ok((Curve2::Nurbs2(Arc::new(n)), t0, t1))
        }
    }
}

/// `profile_invalid` for text `p`'s union refused: naming the text and
/// the characters its fault names.
fn union_fault(p: &Placed, e: ryukei::Error, chars_of: &dyn Fn(u128) -> Option<usize>) -> Error {
    use ryukei::ProfileError as P;
    let (reason, keys) = match &e {
        ryukei::Error::InvalidProfile(P::Degenerate { loop_ }) => ("uncertain", vec![loop_.0]),
        ryukei::Error::InvalidProfile(P::Touching { a, b }) => ("touching", vec![a.0, b.0]),
        _ => ("kernel", Vec::new()),
    };
    let mut chars: Vec<usize> = keys.into_iter().filter_map(chars_of).collect();
    chars.sort_unstable();
    chars.dedup();
    let what = match reason {
        "uncertain" => "a glyph's region can't be certified",
        "touching" => "glyphs touch at a point or along a tangency, or can't be certified apart",
        _ => "its glyphs don't unite",
    };
    Error::new(
        Code::ProfileInvalid,
        format!("sketch {}: text {}: {what}", p.sketch, p.id),
    )
    .with("entities", [&p.id])
    .with("chars", chars)
    .with("reason", reason)
    .with("kernel", format!("{e:?}"))
}

/// Text `p`'s glyphs, united by the nonzero rule, each text on its own
/// (design 1529): built once and kept on `p`.
pub fn united(p: &Placed) -> Result<Arc<TextLoops>> {
    p.united
        .get_or_init(|| build_united(p).map(Arc::new))
        .clone()
}

fn build_united(p: &Placed) -> Result<TextLoops> {
    let (part, sketch, text) = (&p.part, &p.sketch, &p.id);
    let mut loops = Vec::new();
    let mut input: BTreeMap<u128, Origin> = BTreeMap::new();
    let mut loop_chars: BTreeMap<u128, usize> = BTreeMap::new();
    for g in &p.layout.glyphs {
        for (c, contour) in g.contours.iter().enumerate() {
            let mut segments = Vec::with_capacity(contour.runs.len());
            for (r, run) in contour.runs.iter().enumerate() {
                let k = segment_key(part, sketch, text, g.char_index, c, r);
                let (curve, t0, t1) =
                    curve(run).map_err(|e| union_fault(p, e, &|_| Some(g.char_index)))?;
                input.insert(
                    k,
                    Origin {
                        entity: text.clone(),
                        char: g.char_index,
                        glyph: g.ch,
                        contour: c,
                        run: r,
                        piece: None,
                    },
                );
                segments.push(Segment {
                    key: SegmentKey(k),
                    curve,
                    t0,
                    t1,
                });
            }
            let lk = loop_key(part, sketch, text, g.char_index, c);
            loop_chars.insert(lk, g.char_index);
            loops.push(Loop {
                key: LoopKey(lk),
                segments,
            });
        }
    }
    let op = OpKey(crate::profile::entity_key(part, sketch, text));
    let chars_of = |k: u128| {
        input
            .get(&k)
            .map(|o| o.char)
            .or_else(|| loop_chars.get(&k).copied())
    };
    let u = ryukei::sweep::unite_loops(op, Frame::WORLD, loops)
        .map_err(|e| union_fault(p, e, &chars_of))?;
    let mut origins = BTreeMap::new();
    for (k, (src, place)) in &u.sources {
        let mut o = input[&src.0].clone();
        if k != src {
            o.piece = Some(*place);
        }
        origins.insert(k.0, o);
    }
    let loops = u
        .profile
        .lumps()
        .iter()
        .flat_map(|lump| std::iter::once(&lump.outer).chain(&lump.holes))
        .map(|l| Loop {
            key: l.key,
            segments: l.segments.clone(),
        })
        .collect();
    Ok(TextLoops { loops, origins })
}

/// A text of a solved sketch, laid out: its face, and its glyphs in the
/// sketch's frame, in metres. Its union is built the first time a
/// profile asks ([`united`]) and kept.
#[derive(Debug)]
pub struct Placed {
    pub part: Id,
    pub sketch: Id,
    pub id: Id,
    pub construction: bool,
    pub face: Face,
    pub layout: Layout,
    pub united: OnceLock<Result<Arc<TextLoops>>>,
}

impl PartialEq for Placed {
    /// Two placings are alike when they lay out alike: the union follows.
    fn eq(&self, o: &Placed) -> bool {
        (
            &self.part,
            &self.sketch,
            &self.id,
            self.construction,
            &self.face,
            &self.layout,
        ) == (
            &o.part,
            &o.sketch,
            &o.id,
            o.construction,
            &o.face,
            &o.layout,
        )
    }
}

fn align(a: TextAlign) -> Align {
    match a {
        TextAlign::Start => Align::Start,
        TextAlign::Center => Align::Center,
        TextAlign::End => Align::End,
    }
}

fn valign(a: TextVAlign) -> VAlign {
    match a {
        TextVAlign::Baseline => VAlign::Baseline,
        TextVAlign::Middle => VAlign::Middle,
        TextVAlign::Top => VAlign::Top,
        TextVAlign::Bottom => VAlign::Bottom,
    }
}

/// `glyph_missing`: characters `font` has no glyph for, in order of
/// first use.
fn glyph_missing(font: &str, entity: &Id, chars: &[char]) -> Error {
    let chars: Vec<String> = chars.iter().map(|c| c.to_string()).collect();
    Error::new(
        Code::GlyphMissing,
        format!("text {entity}: {font} has no glyph for {}", chars.join(" ")),
    )
    .with("font", font)
    .with("chars", chars)
    .with("entity", entity)
}

/// Text `id` (`t`) laid out at `anchor`, its anchor point's solved
/// position, in `fonts` (the part's). Font faults are `font_missing`,
/// `font_mismatch` and `font_unsupported`, a character without a glyph
/// `glyph_missing`, and sizes that leave nothing to lay out
/// `invalid_param` pointing at the text.
pub fn place(
    part: &Id,
    sketch: &Id,
    id: &Id,
    t: &Text,
    construction: bool,
    anchor: [f64; 2],
    fonts: &BTreeMap<String, ImportFile>,
) -> Result<Placed> {
    let at = |e: Error| e.with("entity", id);
    let face = resolve(&t.font, fonts).map_err(at)?;
    let laid = {
        let font = font_of(&face).map_err(at)?;
        let spec = Spec {
            text: &t.text,
            height: t.height.as_ref().map(|q| q.si()),
            width: t.width.as_ref().map(|q| q.si()),
            align: align(t.align),
            valign: valign(t.valign),
            at: anchor,
            angle: t.angle.as_ref().map_or(0.0, |q| q.si()),
            spacing: t.spacing.as_ref().map_or(0.0, |q| q.si()),
            line_spacing: t.line_spacing.as_ref().map(|q| q.si()),
        };
        layout::layout(&font, &spec)
    };
    let layout = laid.map_err(|e| match e {
        LayoutError::Missing(chars) => glyph_missing(face.named(), id, &chars),
        LayoutError::Empty => Error::new(
            Code::InvalidParam,
            format!("text {id}: its text is empty or only whitespace"),
        )
        .with("pointer", format!("/entities/{id}/text")),
        LayoutError::Control(c) => Error::new(
            Code::InvalidParam,
            format!("text {id}: its text holds the control character {c:?}"),
        )
        .with("pointer", format!("/entities/{id}/text")),
        LayoutError::BadSize => Error::new(
            Code::InvalidParam,
            format!(
                "text {id}: its height, width, spacing or line spacing leave nothing to lay out"
            ),
        )
        .with("pointer", format!("/entities/{id}")),
    })?;
    Ok(Placed {
        part: part.clone(),
        sketch: sketch.clone(),
        id: id.clone(),
        construction,
        face,
        layout,
        united: OnceLock::new(),
    })
}

/// Every text of solved sketch `s` laid out at its anchor's position.
pub fn place_all(
    part: &Id,
    sketch: &Id,
    s: &Sketch,
    fonts: &BTreeMap<String, ImportFile>,
) -> Result<BTreeMap<Id, Arc<Placed>>> {
    let mut out = BTreeMap::new();
    for (id, e) in &s.entities {
        let Geometry::Text(t) = &e.geometry else {
            continue;
        };
        let anchor = match s.entities.get(&t.at).map(|a| &a.geometry) {
            Some(Geometry::Point { m }) => *m,
            _ => unreachable!("validated: a text's anchor is a point of its sketch"),
        };
        let p = place(part, sketch, id, t, e.construction, anchor, fonts)
            .map_err(|e| e.with("feature", sketch))?;
        out.insert(id.clone(), Arc::new(p));
    }
    Ok(out)
}

/// The non-construction texts an extrude or revolve's profile takes: its
/// sketch's, narrowed by its `loops` where they name entities (a text
/// named there, or every text when `loops` is empty).
pub fn profile_texts(part: &crate::doc::project::Part, f: &crate::doc::files::Feature) -> Vec<Id> {
    use crate::doc::files::Feature;
    let chosen: &[Id] = match f {
        Feature::Extrude(e) => &e.loops,
        Feature::Revolve(r) => &r.loops,
        _ => return Vec::new(),
    };
    let Some(sketch) = f.profiles().first().copied() else {
        return Vec::new();
    };
    let Some(Ok(Feature::Sketch(s))) = part.features.get(sketch) else {
        return Vec::new();
    };
    s.texts()
        .filter(|(id, _)| !s.entities[*id].construction)
        .filter(|(id, _)| chosen.is_empty() || chosen.contains(id))
        .map(|(id, _)| id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::project::ImportFile;
    use crate::doc::sketch::FontRef;
    use crate::error::Code;
    use std::collections::BTreeMap;

    use crate::doc::id::Id;
    use crate::doc::sketch::{Geometry, Sketch, TEXT_FORMAT};
    use serde_json::json;

    fn id(s: &str, kind: &str) -> Id {
        Id::parse(s, kind).unwrap()
    }

    /// A sketch on xy holding point `p1` at `at` (metres) and text `t1`
    /// of `fields`.
    pub(crate) fn sketch_with(at: [f64; 2], fields: serde_json::Value) -> Sketch {
        let mut t = json!({"type": "text", "at": "p1"});
        for (k, v) in fields.as_object().unwrap() {
            t[k] = v.clone();
        }
        let v = json!({"format": TEXT_FORMAT, "kind": "ryucad.feature", "type": "sketch",
            "plane": "xy", "constraints": {}, "entities": {"p1": {"type": "point", "m": at}, "t1": t}});
        match crate::doc::files::Feature::from_json(
            &v,
            crate::units::Unit::Mm,
            &crate::expr::Env::new(&BTreeMap::new()),
        )
        .unwrap()
        {
            crate::doc::files::Feature::Sketch(s) => s,
            _ => unreachable!(),
        }
    }

    fn placed(at: [f64; 2], fields: serde_json::Value) -> Result<Placed> {
        let s = sketch_with(at, fields);
        let Geometry::Text(t) = &s.entities[&id("t1", "entity")].geometry else {
            unreachable!()
        };
        place(
            &id("p", "part"),
            &id("s", "feature"),
            &id("t1", "entity"),
            t,
            false,
            at,
            &BTreeMap::new(),
        )
    }

    #[test]
    fn an_h_is_laid_out_at_its_anchor_at_its_cap_height() {
        let p = placed([0.01, 0.02], json!({"text": "H", "height": "7 mm"})).unwrap();
        assert_eq!(p.face.id(), "inter-4.1-regular");
        assert!((p.layout.height - 0.007).abs() < 1e-15);
        let (lo, hi) = p.layout.ink_bounds().unwrap();
        // Baseline start: H stands on the anchor's baseline, a side
        // bearing to its right.
        assert!((lo[1] - 0.02).abs() < 1e-12, "{lo:?}");
        assert!((hi[1] - 0.027).abs() < 1e-12, "{hi:?}");
        assert!(lo[0] > 0.01 && lo[0] < 0.0115, "{lo:?}");
        // Centred and middle-aligned, the ink straddles the anchor.
        let c = placed(
            [0.01, 0.02],
            json!({"text": "H", "height": "7 mm", "align": "center", "valign": "middle"}),
        )
        .unwrap();
        let (lo, hi) = c.layout.ink_bounds().unwrap();
        assert!(((lo[1] + hi[1]) / 2.0 - 0.02).abs() < 1e-12);
        assert!(((lo[0] + hi[0]) / 2.0 - 0.01).abs() < 1e-4);
        // 90 degrees: the cap height runs along -x.
        let r = placed(
            [0.0, 0.0],
            json!({"text": "H", "height": "7 mm", "angle": "90 deg"}),
        )
        .unwrap();
        let (lo, hi) = r.layout.ink_bounds().unwrap();
        assert!(
            (lo[0] + 0.007).abs() < 1e-12 && hi[0].abs() < 1e-12,
            "{lo:?} {hi:?}"
        );
    }

    #[test]
    fn layout_faults_are_typed() {
        let e = placed(
            [0.0, 0.0],
            json!({"text": "H\u{F0000}\u{10FFFD}", "height": "7 mm"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::GlyphMissing);
        assert_eq!(e.details["entity"], "t1");
        assert_eq!(e.details["font"], "inter-4.1-regular");
        assert_eq!(e.details["chars"], json!(["\u{F0000}", "\u{10FFFD}"]));
        let e = placed(
            [0.0, 0.0],
            json!({"text": "HH", "width": "1 mm", "spacing": "5 mm"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["pointer"], "/entities/t1");
    }

    #[test]
    fn a_solved_sketch_lays_out_its_texts_and_hashes_their_geometry() {
        let s = sketch_with([0.0, 0.0], json!({"text": "AB", "height": "5 mm"}));
        let (p, f) = (id("p", "part"), id("s", "feature"));
        let plain = crate::sketch::solve(&f, &s).unwrap();
        assert!(plain.texts.is_empty(), "solving alone lays nothing out");
        let solved = plain.clone().with_texts(&p, &f, &BTreeMap::new()).unwrap();
        let t = &solved.texts[&id("t1", "entity")];
        assert_eq!(t.layout.glyphs.len(), 2);
        assert_ne!(solved.hash, plain.hash);
        // A taller text with the same fields hashes apart: the parameter
        // case, where only the value moves.
        let tall = sketch_with([0.0, 0.0], json!({"text": "AB", "height": "6 mm"}));
        let tall = crate::sketch::solve(&f, &tall)
            .unwrap()
            .with_texts(&p, &f, &BTreeMap::new())
            .unwrap();
        assert_ne!(tall.hash, solved.hash);
        // A sketch with no text hashes as it did.
        let r = crate::sketch::tests::rectangle();
        let a = crate::sketch::solve(&f, &r).unwrap();
        let b = a.clone().with_texts(&p, &f, &BTreeMap::new()).unwrap();
        assert_eq!(a.hash, b.hash);
    }

    #[test]
    fn a_missing_glyph_fails_the_sketch_feature() {
        let s = sketch_with([0.0, 0.0], json!({"text": "A\u{F0000}", "height": "5 mm"}));
        let f = id("s", "feature");
        let e = crate::sketch::solve(&f, &s)
            .unwrap()
            .with_texts(&id("p", "part"), &f, &BTreeMap::new())
            .unwrap_err();
        assert_eq!(e.code, Code::GlyphMissing);
        assert_eq!(e.details["feature"], "s");
    }

    /// A project in a temporary folder: part `p` of sketch `s` holding
    /// `entities`, and the files `extra` (path, bytes).
    pub(crate) fn project_with(
        entities: serde_json::Value,
        extra: &[(&str, &[u8])],
    ) -> tempfile::TempDir {
        use crate::doc::files::{Manifest, PartFile};
        use crate::doc::project::{feature_path, part_path, write_json};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_json(
            &root.join("ryucad.json"),
            &Manifest::new(crate::units::Unit::Mm).to_json(),
        )
        .unwrap();
        let p = id("p", "part");
        write_json(
            &part_path(root, &p),
            &PartFile::new(vec![id("s", "feature")]).to_json(),
        )
        .unwrap();
        let v = json!({"format": TEXT_FORMAT, "kind": "ryucad.feature", "type": "sketch",
            "plane": "xy", "constraints": {}, "entities": entities});
        write_json(&feature_path(root, &p, &id("s", "feature")), &v).unwrap();
        for (path, bytes) in extra {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        dir
    }

    #[test]
    fn the_rebuild_lays_out_a_sketchs_texts() {
        let dir = project_with(
            json!({"p1": {"type": "point", "m": [0, 0]},
                   "t1": {"type": "text", "at": "p1", "text": "AB", "height": "5 mm"}}),
            &[],
        );
        let project = crate::doc::project::Project::load(dir.path()).unwrap();
        let r = crate::rebuild::rebuild_part(&project.parts[&id("p", "part")]);
        let Ok(crate::rebuild::Output::Sketch(s)) = &r.features[0].1 else {
            panic!("{:?}", r.features[0].1)
        };
        assert_eq!(s.texts[&id("t1", "entity")].layout.glyphs.len(), 2);
    }

    fn keys_of(p: &Placed) -> std::collections::BTreeSet<u128> {
        united(p).unwrap().origins.keys().copied().collect()
    }

    #[test]
    fn text_keys_survive_geometry_edits_and_a_string_edit_keeps_its_prefix() {
        let k = keys_of(&placed([0.0, 0.0], json!({"text": "MERRY", "height": "7 mm"})).unwrap());
        for edit in [
            json!({"text": "MERRY", "height": "9 mm"}),
            json!({"text": "MERRY", "height": "7 mm", "angle": "30 deg"}),
            json!({"text": "MERRY", "height": "7 mm", "spacing": "0.5 mm", "align": "end"}),
        ] {
            assert_eq!(
                keys_of(&placed([0.0, 0.0], edit.clone()).unwrap()),
                k,
                "{edit}"
            );
        }
        assert_eq!(
            keys_of(&placed([0.03, -0.01], json!({"text": "MERRY", "height": "7 mm"})).unwrap()),
            k
        );
        // "MERRY X": the first five characters keep their keys.
        let longer = placed([0.0, 0.0], json!({"text": "MERRY X", "height": "7 mm"})).unwrap();
        let u = united(&longer).unwrap();
        let first: std::collections::BTreeSet<u128> = u
            .origins
            .iter()
            .filter(|(_, o)| o.char < 5)
            .map(|(k, _)| *k)
            .collect();
        assert_eq!(first, k);
        // Each key is the design's.
        let o = u.origins.values().find(|o| o.char == 0).unwrap();
        assert_eq!(o.glyph, 'M');
        assert_eq!(
            segment_key(
                &id("p", "part"),
                &id("s", "feature"),
                &id("t1", "entity"),
                0,
                o.contour,
                o.run
            ),
            ryukei::name::OpKey::from_bytes(
                format!("ryucad.text\0p\0s\0t1\00\0{}\0{}", o.contour, o.run).as_bytes()
            )
            .0
        );
        assert!(
            u.origins.values().all(|o| o.piece.is_none()),
            "apart: nothing cut"
        );
    }

    #[test]
    fn overlapping_glyphs_unite_into_cut_pieces() {
        let p = placed(
            [0.0, 0.0],
            json!({"text": "MM", "height": "7 mm", "spacing": "-2.5 mm"}),
        )
        .unwrap();
        let u = united(&p).unwrap();
        assert!(u.origins.values().any(|o| o.piece.is_some()));
        // Both M's outlines merge into one outline.
        let v = ryukei::sweep::ValidProfile::new(ryukei::sweep::Profile {
            frame: ryukei::geom::Frame::WORLD,
            loops: u.loops.clone(),
        })
        .unwrap();
        assert_eq!(v.lumps().len(), 1);
        // Asked twice, built once.
        assert!(Arc::ptr_eq(&united(&p).unwrap(), &u));
    }

    #[test]
    fn a_font_changed_behind_its_hash_rebuilds_the_sketch_and_fails_it() {
        let bytes = ryu_draw::font::outline::Bundled::InterRegular.bytes();
        let blake3 = ImportFile::new(bytes.to_vec()).blake3;
        let dir = project_with(
            json!({"p1": {"type": "point", "m": [0, 0]},
                   "t1": {"type": "text", "at": "p1", "text": "AB", "height": "5 mm",
                          "font": {"file": "fonts/label.ttf", "blake3": blake3}}}),
            &[("fonts/label.ttf", bytes)],
        );
        let p = id("p", "part");
        let mut project = crate::doc::project::Project::load(dir.path()).unwrap();
        let (r, cache) =
            crate::rebuild::rebuild_part_with(&project.parts[&p], &crate::rebuild::Cache::new());
        assert!(r.features[0].1.is_ok(), "{:?}", r.features[0].1);
        // The file changes by hand; the sketch's file doesn't.
        let semibold = ryu_draw::font::outline::Bundled::InterSemiBold.bytes();
        std::fs::write(dir.path().join("fonts/label.ttf"), semibold).unwrap();
        project.reload(&["fonts/label.ttf".into()]).unwrap();
        let (r, _) = crate::rebuild::rebuild_part_with(&project.parts[&p], &cache);
        assert_eq!(r.built, [id("s", "feature")], "the sketch isn't reused");
        let e = r.features[0].1.as_ref().unwrap_err();
        assert_eq!(e.code, Code::FontMismatch);
        assert_eq!(
            e.details["found"],
            ImportFile::new(semibold.to_vec()).blake3
        );
    }

    fn inter_bytes() -> Vec<u8> {
        ryu_draw::font::outline::Bundled::InterRegular
            .bytes()
            .to_vec()
    }

    #[test]
    fn bundled_fonts_resolve_by_id_or_name() {
        let none = BTreeMap::new();
        for name in ["inter-4.1-regular", "Inter", "inter regular", "INTER"] {
            let f = resolve(&FontRef::Bundled(name.into()), &none).unwrap();
            assert_eq!(f.id(), "inter-4.1-regular", "{name}");
            assert!(font_of(&f).is_ok());
        }
        let f = resolve(&FontRef::Bundled("Inter SemiBold".into()), &none).unwrap();
        assert_eq!(f.id(), "inter-4.1-semibold");
        let e = resolve(&FontRef::Bundled("Arial Black".into()), &none).unwrap_err();
        assert_eq!(e.code, Code::FontMissing);
        assert_eq!(e.details["font"], "Arial Black");
        assert_eq!(
            e.details["bundled"],
            serde_json::json!(["inter-4.1-regular", "inter-4.1-semibold"])
        );
        assert!(e.details["hint"].as_str().unwrap().contains("fonts/"));
    }

    #[test]
    fn project_fonts_resolve_by_path_and_hash() {
        let file = ImportFile::new(inter_bytes());
        let fonts: BTreeMap<String, ImportFile> =
            [("fonts/inter.ttf".to_owned(), file.clone())].into();
        let r = |path: &str, blake3: &str| {
            resolve(
                &FontRef::File {
                    path: path.into(),
                    blake3: blake3.into(),
                },
                &fonts,
            )
        };
        let f = r("fonts/inter.ttf", &file.blake3).unwrap();
        assert_eq!(f.id(), file.blake3);
        assert!(font_of(&f).is_ok());
        let e = r("fonts/other.ttf", &file.blake3).unwrap_err();
        assert_eq!(e.code, Code::FontMissing);
        assert_eq!(e.details["font"], "fonts/other.ttf");
        let stale = "0".repeat(64);
        let e = r("fonts/inter.ttf", &stale).unwrap_err();
        assert_eq!(e.code, Code::FontMismatch);
        assert_eq!(e.details["recorded"], stale);
        assert_eq!(e.details["found"], file.blake3);
        assert!(e.details["hint"].as_str().unwrap().contains("doctor"));
    }

    #[test]
    fn a_file_that_isnt_a_font_is_unsupported() {
        let file = ImportFile::new(b"not a font".to_vec());
        let fonts: BTreeMap<String, ImportFile> =
            [("fonts/junk.ttf".to_owned(), file.clone())].into();
        let f = resolve(
            &FontRef::File {
                path: "fonts/junk.ttf".into(),
                blake3: file.blake3.clone(),
            },
            &fonts,
        )
        .unwrap();
        let e = font_of(&f).err().unwrap();
        assert_eq!(e.code, Code::FontUnsupported);
        assert_eq!(e.details["font"], "fonts/junk.ttf");
        assert_eq!(e.details["reason"], "unreadable");
    }
}
