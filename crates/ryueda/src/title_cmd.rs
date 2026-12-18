//! `title-block` (plan 18.A): templates written to, shown from and
//! removed from this project's own library, logos with them.

use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::source::join;
use crate::title_block::{Image, Shape, Template, Variant};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

/// A logo for `put`: a PNG (copied beside the template) or an SVG
/// (converted to shapes), into `rect` of `variant` (the first block by
/// default).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Logo {
    pub path: String,
    pub rect: [i64; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<Variant>,
}

fn folder() -> String {
    join(crate::library::DIR, crate::title_block::FOLDER)
}

fn usage(param: &str, message: String) -> Error {
    Error::new(Code::InvalidParam, message).with("param", param)
}

/// An SVG's paths as shapes fitted into `rect` (aspect kept, centred):
/// curves flattened to eight segments each, fills and strokes as
/// `#rrggbb`. Run once, when a template is written, so drawing never
/// runs usvg (its transforms use the platform's sines).
pub fn svg_shapes(bytes: &[u8], rect: [i64; 4]) -> Result<Vec<Shape>> {
    use resvg::usvg;
    type Raw = (Vec<[f32; 2]>, Option<String>, Option<(String, f32)>);
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default())
        .map_err(|e| usage("logo", format!("the SVG doesn't read: {e}")))?;
    fn hex(c: usvg::Color) -> String {
        format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue)
    }
    fn walk(g: &usvg::Group, out: &mut Vec<Raw>) {
        for n in g.children() {
            match n {
                usvg::Node::Group(g) => walk(g, out),
                usvg::Node::Path(p) => {
                    let fill = p.fill().and_then(|f| match f.paint() {
                        usvg::Paint::Color(c) => Some(hex(*c)),
                        _ => None,
                    });
                    let stroke = p.stroke().and_then(|s| match s.paint() {
                        usvg::Paint::Color(c) => Some((hex(*c), s.width().get())),
                        _ => None,
                    });
                    if fill.is_none() && stroke.is_none() {
                        continue;
                    }
                    let t = p.abs_transform();
                    let map = |x: f32, y: f32| {
                        let mut pt = usvg::tiny_skia_path::Point::from_xy(x, y);
                        t.map_point(&mut pt);
                        [pt.x, pt.y]
                    };
                    let mut cur: Vec<[f32; 2]> = Vec::new();
                    let mut last = [0.0f32, 0.0];
                    let mut start = [0.0f32, 0.0];
                    let flush = |cur: &mut Vec<[f32; 2]>, out: &mut Vec<Raw>| {
                        if cur.len() >= 2 {
                            out.push((std::mem::take(cur), fill.clone(), stroke.clone()));
                        }
                        cur.clear();
                    };
                    for seg in p.data().segments() {
                        use usvg::tiny_skia_path::PathSegment as S;
                        match seg {
                            S::MoveTo(a) => {
                                flush(&mut cur, out);
                                last = [a.x, a.y];
                                start = last;
                                cur.push(map(a.x, a.y));
                            }
                            S::LineTo(a) => {
                                last = [a.x, a.y];
                                cur.push(map(a.x, a.y));
                            }
                            S::QuadTo(b, c) => {
                                for i in 1..=8 {
                                    let u = i as f32 / 8.0;
                                    let v = 1.0 - u;
                                    let x = v * v * last[0] + 2.0 * v * u * b.x + u * u * c.x;
                                    let y = v * v * last[1] + 2.0 * v * u * b.y + u * u * c.y;
                                    cur.push(map(x, y));
                                }
                                last = [c.x, c.y];
                            }
                            S::CubicTo(b, c, d) => {
                                for i in 1..=8 {
                                    let u = i as f32 / 8.0;
                                    let v = 1.0 - u;
                                    let x = v * v * v * last[0]
                                        + 3.0 * v * v * u * b.x
                                        + 3.0 * v * u * u * c.x
                                        + u * u * u * d.x;
                                    let y = v * v * v * last[1]
                                        + 3.0 * v * v * u * b.y
                                        + 3.0 * v * u * u * c.y
                                        + u * u * u * d.y;
                                    cur.push(map(x, y));
                                }
                                last = [d.x, d.y];
                            }
                            S::Close => {
                                if let Some(f) = cur.first().copied() {
                                    cur.push(f);
                                }
                                last = start;
                                flush(&mut cur, out);
                            }
                        }
                    }
                    flush(&mut cur, out);
                }
                _ => {}
            }
        }
    }
    let mut paths: Vec<Raw> = Vec::new();
    walk(tree.root(), &mut paths);
    if paths.is_empty() {
        return Err(usage(
            "logo",
            "the SVG draws no path in a plain colour".into(),
        ));
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for (pts, ..) in &paths {
        for p in pts {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
    }
    let (w, h) = (
        f64::from((hi[0] - lo[0]).max(1e-6)),
        f64::from((hi[1] - lo[1]).max(1e-6)),
    );
    let (rw, rh) = ((rect[2] - rect[0]) as f64, (rect[3] - rect[1]) as f64);
    let k = (rw / w).min(rh / h);
    let (ox, oy) = (
        rect[0] as f64 + (rw - w * k) / 2.0,
        rect[1] as f64 + (rh - h * k) / 2.0,
    );
    Ok(paths
        .into_iter()
        .map(|(pts, fill, stroke)| Shape {
            // SVG's y runs down; the block's up.
            points: pts
                .iter()
                .map(|p| {
                    [
                        (ox + f64::from(p[0] - lo[0]) * k).round() as i64,
                        (oy + f64::from(hi[1] - p[1]) * k).round() as i64,
                    ]
                })
                .collect(),
            stroke: stroke.as_ref().map(|(c, _)| c.clone()),
            width: stroke.map_or(0, |(_, sw)| (f64::from(sw) * k).round() as i64),
            fill,
        })
        .collect())
}

/// `title_block.put`: template `id` written into this project's own
/// library, with its logos (PNG beside it as `<id>-logo-<n>.png`, SVG as
/// shapes), as one logged change guarded by the library's revision.
pub fn put(
    session: &mut crate::session::Session,
    id: &str,
    template: Value,
    logos: &[Logo],
    expected: Option<&str>,
) -> Result<Value> {
    let id = Id::parse(id, "title_block")?;
    let p = session.project();
    let lib = p.library(crate::project::SELF)?;
    crate::server::check_revision("the library", &lib.revision, expected)?;
    let mut t: Template = serde_json::from_value(template)
        .map_err(|e| usage("json", format!("the template doesn't read: {e}")))?;
    let mut blobs: Vec<(String, Arc<[u8]>)> = Vec::new();
    let mut n = 0;
    for logo in logos {
        let bytes = std::fs::read(&logo.path)
            .map_err(|e| Error::io(std::path::Path::new(&logo.path), &e))?;
        let variant = logo.variant.unwrap_or(Variant::First);
        let d = t.variants.entry(variant).or_default();
        let lower = logo.path.to_ascii_lowercase();
        if lower.ends_with(".png") {
            if let Some(why) = crate::title_block::png_fault(&bytes) {
                return Err(usage("logo", format!("{}: {why}", logo.path)));
            }
            n += 1;
            let file = format!("{id}-logo-{n}.png");
            d.images.push(Image {
                rect: logo.rect,
                file: file.clone(),
            });
            blobs.push((join(&folder(), &file), bytes.into()));
        } else if lower.ends_with(".svg") {
            d.shapes.extend(svg_shapes(&bytes, logo.rect)?);
        } else {
            return Err(usage(
                "logo",
                format!("{} isn't a logo: a .png or an .svg", logo.path),
            ));
        }
    }
    write_template(session, &id, t, blobs)
}

/// Template `t` and its logo files written as `id` into this project's
/// library: checked, old logos it no longer names deleted, one logged
/// change.
pub fn write_template(
    session: &mut crate::session::Session,
    id: &Id,
    t: Template,
    blobs: Vec<(String, Arc<[u8]>)>,
) -> Result<Value> {
    let p = session.project();
    let path = join(&folder(), &format!("{id}.json"));
    let errors: Vec<_> = t
        .check()
        .into_iter()
        .filter(|f| f.is_error())
        .map(|f| f.with("path", &path))
        .collect();
    if !errors.is_empty() {
        return Err(crate::write::refused(&path, &errors));
    }
    let mut w = crate::write::Writes::default();
    w.0.push((
        path,
        Some(crate::doc::to_string(
            &t,
            crate::title_block::KIND,
            crate::title_block::FORMAT,
        )),
    ));
    // Logos an earlier put wrote that this one doesn't.
    for old in old_logos(p, id) {
        if !blobs.iter().any(|(b, _)| *b == old) {
            w.delete(old);
        }
    }
    crate::write::commit_with(session, &format!("title block {id}"), w, blobs)?;
    Ok(
        json!({"id": id, "template": t, "revision": session.project().library(crate::project::SELF)?.revision}),
    )
}

/// The logo files a template `id` of this project's library names.
fn old_logos(p: &crate::project::Project, id: &Id) -> Vec<String> {
    let Ok(lib) = p.library(crate::project::SELF) else {
        return Vec::new();
    };
    lib.title_blocks
        .get(id)
        .and_then(|l| l.item.as_ref().ok())
        .map(|t| t.images().into_iter().map(|f| join(&folder(), f)).collect())
        .unwrap_or_default()
}

/// `title_block.remove`: the template and its logos.
pub fn remove(
    session: &mut crate::session::Session,
    id: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let id = Id::parse(id, "title_block")?;
    let p = session.project();
    let lib = p.library(crate::project::SELF)?;
    crate::server::check_revision("the library", &lib.revision, expected)?;
    if !lib.title_blocks.contains_key(&id) {
        return Err(Error::new(
            Code::NotFound,
            format!("this project's library has no title block {id}"),
        )
        .with("reference", id.as_str()));
    }
    let mut w = crate::write::Writes::default();
    for f in old_logos(p, &id) {
        w.delete(f);
    }
    w.delete(join(&folder(), &format!("{id}.json")));
    crate::write::commit(session, &format!("title block {id}"), w)?;
    Ok(json!({"removed": id}))
}

/// `title_block.list`: every template of every library, and the built-in.
pub fn list(p: &crate::project::Project) -> Value {
    let drawn = crate::title_block::resolve(p).name;
    let mut out = vec![json!({
        "library": "builtin",
        "id": crate::title_block::BUILTIN,
        "name": "ryu",
        "variants": ["first"],
        "drawn": drawn == crate::title_block::BUILTIN,
    })];
    for (alias, lib) in p.libraries.iter() {
        let Ok(lib) = lib else { continue };
        for (id, l) in &lib.title_blocks {
            let name = if alias == crate::project::SELF {
                id.to_string()
            } else {
                format!("{alias}/{id}")
            };
            out.push(json!({
                "library": alias,
                "id": id,
                "name": l.item.as_ref().map(|t| t.name.clone()).unwrap_or_default(),
                "variants": l.item.as_ref().map(|t| t.variants.keys().map(|v| v.as_str()).collect::<Vec<_>>()).unwrap_or_default(),
                "faults": crate::fault::list(&l.faults),
                "drawn": drawn == name,
            }));
        }
    }
    json!({"title_blocks": out})
}

/// `title_block.show`: one template (`<id>`, `<alias>/<id>` or `ryu`).
pub fn show(p: &crate::project::Project, name: &str) -> Result<Value> {
    let drawn = crate::title_block::resolve(p).name == name;
    if name == crate::title_block::BUILTIN {
        return Ok(json!({
            "library": "builtin",
            "id": name,
            "template": crate::title_block::builtin(),
            "drawn_by_style": drawn,
        }));
    }
    let (alias, id) = name.split_once('/').unwrap_or((crate::project::SELF, name));
    let lib = p.library(alias)?;
    let l = Id::parse(id, "title_block")
        .ok()
        .and_then(|i| lib.title_blocks.get(&i))
        .ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("library {alias} has no title block {id}"),
            )
            .with("reference", name)
        })?;
    let t = l.item.as_ref().map_err(|e| e.clone())?;
    Ok(json!({
        "library": alias,
        "id": id,
        "template": t,
        "images": t.images(),
        "faults": crate::fault::list(&l.faults),
        "drawn_by_style": drawn,
    }))
}

/// `import altium <file.SchDot>` (plan 18.A): an Altium sheet template
/// (and `continuation`'s, for the continuation sheets) into this
/// project's library as title block `id` (the file's stem by default).
pub fn import_schdot(
    session: &mut crate::session::Session,
    path: &std::path::Path,
    continuation: Option<&std::path::Path>,
    id: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let lib = p.library(crate::project::SELF)?;
    crate::server::check_revision("the library", &lib.revision, expected)?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let id = match id {
        Some(i) => Id::parse(i, "title_block")?,
        None => Id::parse(&crate::name::readable(&stem), "title_block")?,
    };
    let read = |f: &std::path::Path, logo_id: &str| -> Result<crate::altium::template::Read> {
        let bytes = std::fs::read(f).map_err(|e| Error::io(f, &e))?;
        crate::altium::template::read(&bytes, logo_id, &f.to_string_lossy()).map_err(|b| b.error(f))
    };
    let first = read(path, id.as_str())?;
    let mut t = Template {
        name: stem.chars().take(60).collect(),
        variants: std::collections::BTreeMap::from([(Variant::First, first.block)]),
    };
    if t.name.is_empty() {
        t.name = id.to_string();
    }
    let mut logos = first.logos;
    let mut notes = first.notes;
    if let Some(c) = continuation {
        let r = read(c, &format!("{id}-cont"))?;
        t.variants.insert(Variant::Continuation, r.block);
        logos.extend(r.logos);
        notes.extend(r.notes);
    }
    let blobs: Vec<(String, Arc<[u8]>)> = logos
        .into_iter()
        .map(|(f, b)| (join(&folder(), &f), Arc::<[u8]>::from(b)))
        .collect();
    let mut v = write_template(session, &id, t, blobs)?;
    v["title_blocks"] = json!([{"id": id}]);
    v["notes"] = json!(notes.iter().map(|n| n.0.to_json()).collect::<Vec<_>>());
    Ok(v)
}
