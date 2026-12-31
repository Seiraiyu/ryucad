//! The Properties tile: the chosen feature's form, or a sketch dimension's,
//! drawn with the form toolkit (`ui::form`).

use crate::core::edit::Picks;
use crate::core::model::BodyKey;
use crate::core::workspace::Workspace;
use crate::ui::form::{self, Banner, Keys, Rows};
use crate::ui::icon::Icon;
use crate::ui::modes::allowed;
use eframe::egui;
use ryu_app::panel;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use std::collections::BTreeMap;

/// What the tile keeps between frames: its lists' tables, for the
/// feature whose form it shows, and its stable names'.
#[derive(Debug, Default)]
pub struct Lines {
    of: BodyKey,
    lists: BTreeMap<String, Kept<List>>,
    names: Kept<(BodyKey, u64)>,
}

/// What a list's lines are made from: what is offered, what is chosen and
/// what is wrong with any.
type List = (Vec<String>, Vec<String>, Vec<Option<String>>);

/// How a form's pieces are drawn in the window's mode, and which row of
/// its lists is pointed at.
struct Draw<'a> {
    /// Whether anything can be typed, or taken out.
    edit: bool,
    lists: &'a mut BTreeMap<String, Kept<List>>,
    pointed: Option<String>,
}

impl Draw<'_> {
    /// Labels and fields, as a section.
    fn rows(
        &self,
        ui: &mut egui::Ui,
        id: impl std::hash::Hash + std::fmt::Debug,
        add: impl FnOnce(&mut Rows<'_>),
    ) -> Keys {
        form::pairs(ui, id, self.edit, add)
    }

    /// A line about the form.
    fn say(&self, ui: &mut egui::Ui, text: &str) {
        panel::section(ui, |ui| ui.weak(text));
    }

    /// A list of what the feature uses, under its own heading: `what` each
    /// is, a row each. One taken out stays, crossed out, until it is
    /// applied, and one offered and not used is weak.
    fn list(&mut self, ui: &mut egui::Ui, p: &mut Picks, what: &str) {
        self.list_with(ui, p, what, Vec::new());
    }

    /// [`Draw::list`], with what is wrong with any, in the options' order.
    fn list_with(
        &mut self,
        ui: &mut egui::Ui,
        p: &mut Picks,
        what: &str,
        wrong: Vec<Option<String>>,
    ) {
        let (n, of) = (p.chosen.len(), p.options.len());
        let count = match self.edit {
            true => format!("{n} of {of}"),
            false => n.to_string(),
        };
        panel::strip(ui, None, &capital(&p.name), &count);
        // Where nothing can be changed, only what is used.
        let shown = if self.edit { &p.options } else { &p.chosen };
        let said: Vec<&String> = wrong.iter().flatten().collect();
        let kept = self.lists.entry(p.name.clone()).or_default();
        kept.keep((shown.clone(), p.chosen.clone(), wrong.clone()), || {
            (shown.iter().enumerate())
                .map(|(k, o)| listed(p, what, o, wrong.get(k).cloned().flatten()))
                .collect()
        });
        let title = capital(what);
        let columns = [Column::new(&title, Kind::Name)];
        let name = |k: usize| {
            let o = &shown[k];
            let verb = match (p.chosen.contains(o), p.read.contains(o)) {
                (true, _) => "Take out",
                (false, true) => "Put back",
                (false, false) => "Add",
            };
            format!("{verb} {}", short(what, o))
        };
        let icons = |k: usize, _: usize| {
            let o = &shown[k];
            Some(match (p.chosen.contains(o), p.read.contains(o)) {
                (true, _) => Icon::X,
                (false, true) => Icon::ARROW_COUNTER_CLOCKWISE,
                (false, false) => Icon::PLUS,
            })
        };
        let actions = [Action {
            icon: Icon::X,
            name: &name,
            note: "",
        }];
        let seen = Table::new(&p.name, &columns)
            .actions(if self.edit { &actions } else { &[] })
            .icons(&icons)
            .show(ui, kept);
        if let Some(k) = seen.pointed {
            self.pointed = Some(shown[k].clone());
        }
        let pressed = seen.action.map(|(k, _)| shown[k].clone());
        if !said.is_empty() {
            panel::section(ui, |ui| {
                for e in said {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
            });
        }
        if let Some(o) = pressed {
            p.toggle(&o);
        }
    }
}

/// One of a list's line.
fn listed(p: &Picks, what: &str, o: &str, wrong: Option<String>) -> Line {
    let mut l = Line::new([Cell::from(short(what, o)).full(o)]);
    if !p.chosen.iter().any(|c| c == o) {
        match p.read.iter().any(|r| r == o) {
            true => l.struck = true,
            false => l.cells[0].tone = Tone::Weak,
        }
    }
    l.mark = wrong.map(|w| (Tone::Bad, w));
    l
}

/// `s` with a capital, as a heading is written.
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// Some of the part's features, which the form can use more of.
fn picks(ui: &mut egui::Ui, d: &mut Draw<'_>, p: &mut Picks, what: &str) {
    if p.options.is_empty() {
        // Nothing to offer: say so, not a bare label (#750).
        let why = format!(
            "Nothing to choose as {}: the part has no other solid",
            p.name
        );
        if d.edit {
            d.say(ui, &why);
        }
        return;
    }
    if d.edit || !p.chosen.is_empty() {
        d.list(ui, p, what);
    }
}

/// What a list calls one of its own: a stable name or a reference by what
/// it is and its last eight hex digits, enough to tell a feature's edges
/// apart; a feature or a point by its ID.
fn short(kind: &str, r: &str) -> String {
    let name = r.rsplit('/').next().unwrap_or(r);
    match name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        true => format!("{kind} {}", &name[24..]),
        false => r.to_owned(),
    }
}

/// A fillet's or chamfer's groups: each one's form, sizes and face, and
/// its edges, each a checkbox to take it out (adding one is an agent's
/// work); then whether its edges grow along tangent chains.
fn blend(ui: &mut egui::Ui, d: &mut Draw<'_>, b: &mut crate::core::edit::BlendForm) -> Keys {
    let mut keys = Keys::default();
    let many = b.groups.len() > 1;
    for (i, g) in b.groups.iter_mut().enumerate() {
        if many {
            panel::strip(ui, None, &format!("Group {}", i + 1), "");
        }
        let k = d.rows(ui, ("blend group", i), |rows| {
            if let Some(f) = &g.form {
                rows.read_only("form", f, false, None);
            }
            for (_, f) in &mut g.sizes {
                let name = f.name.clone();
                rows.quantity(&name, f);
            }
            if let Some(face) = &g.face {
                rows.read_only("face", &short("face", face), true, Some(face));
            }
        });
        keys.apply |= k.apply;
        keys.revert |= k.revert;
        d.list(ui, &mut g.edges, "edge");
    }
    d.rows(ui, "blend chains", |rows| {
        rows.flag("propagate along tangent chains", &mut b.propagate);
    });
    keys
}

/// A hole's form as read, its sizes, its depth (blind with its length,
/// through all, or up to its target, shown), and its points, each a
/// checkbox to take it out (adding one is an agent's work).
fn hole(ui: &mut egui::Ui, d: &mut Draw<'_>, h: &mut crate::core::edit::HoleForm) -> Keys {
    let keys = d.rows(ui, "hole", |rows| {
        rows.read_only("form", &h.form, false, None);
        if let Some(spec) = &h.spec {
            rows.read_only("spec", spec, true, Some(spec));
        }
        // What the rebuild worked out, each with where it came from; an
        // override is a written size, edited below.
        for (label, value, source) in &h.derived {
            rows.read_only(label, &format!("{value} ({source})"), false, None);
        }
        for (_, f) in &mut h.sizes {
            let name = f.name.clone();
            rows.quantity(&name, f);
        }
        let name = h.depth.name.clone();
        rows.choice(&name, &mut h.depth);
        match h.depth.chosen.as_str() {
            "blind" => {
                rows.quantity("depth", &mut h.length);
            }
            "up_to" => {
                let t = h.target.clone().unwrap_or_default();
                rows.read_only("up to", &short("face", &t), true, Some(&t));
            }
            _ => {}
        }
    });
    let p = &mut h.points;
    if !p.options.is_empty() {
        d.list(ui, p, "point");
    }
    if p.chosen.is_empty() {
        d.say(ui, "Drills at every point no curve uses");
    }
    keys
}

/// A pattern's form, directions, axis or plane as read, its spacings,
/// counts and angle, whether it runs against its directions, its skips
/// as typed, and its seeds, each a checkbox to take it out.
fn pattern(ui: &mut egui::Ui, d: &mut Draw<'_>, p: &mut crate::core::edit::PatternForm) -> Keys {
    let keys = d.rows(ui, "pattern", |rows| {
        rows.read_only("form", &p.form, false, None);
        for (k, r) in &p.refs {
            if r.contains('/') {
                rows.read_only(k, &short("entity", r), true, Some(r));
            } else {
                rows.read_only(k, r, false, None);
            }
        }
        for (_, f) in &mut p.sizes {
            let name = f.name.clone();
            rows.quantity(&name, f);
        }
        if matches!(p.form.as_str(), "linear" | "circular") {
            rows.text("skip", &mut p.skip);
        }
        // A following pattern's seed point, and a points pattern's points.
        if matches!(p.form.as_str(), "feature" | "points") {
            rows.text("from", &mut p.from);
        }
        if p.form == "points" {
            rows.text("points", &mut p.points);
        }
    });
    d.rows(ui, "pattern ways", |rows| {
        for (k, f) in &mut p.reverse {
            let label = match k.as_str() {
                "reverse" => "against the direction",
                _ => "against the second direction",
            };
            rows.flag(label, f);
        }
    });
    picks(ui, d, &mut p.seeds, "seed");
    keys
}

/// A connector as one short line: its instance path, then its entity's
/// last name digits or `origin`; the whole text on hover.
pub(crate) fn connector_text(c: &str) -> String {
    use crate::core::model::MateInfo;
    let path = MateInfo::path_of(c);
    match MateInfo::face_of(c) {
        Some((_, name)) => format!("{path} : {}", &name[name.len() - 8..]),
        None if c.split('/').next_back().is_some_and(|n| n.len() == 32) => {
            format!("{path} : {}", &c[c.len() - 8..])
        }
        None => format!("{path} : origin"),
    }
}

/// A mate's form, its connectors as read (changing them is an agent's
/// work), the angle and distance its form may drive, and each
/// connector's offset.
fn mate(ui: &mut egui::Ui, d: &mut Draw<'_>, m: &mut crate::core::edit::MateForm) -> Keys {
    let mut keys = d.rows(ui, "mate", |rows| {
        let name = m.form.name.clone();
        rows.choice(&name, &mut m.form);
        if m.takes_axis() {
            rows.choice("along its frames'", &mut m.axis);
        }
        for (side, c) in &m.connectors {
            rows.read_only(side, &connector_text(c), true, Some(c));
        }
        let (angle, distance) = m.takes();
        if angle {
            rows.quantity("angle (empty: free)", &mut m.angle);
        }
        if distance {
            rows.quantity("distance (empty: free)", &mut m.distance);
        }
        let (angle_stops, distance_stops) = m.takes_limits();
        let [amin, amax, dmin, dmax] = &mut m.limits;
        if angle_stops {
            rows.quantity("angle min (empty: none)", amin);
            rows.quantity("angle max (empty: none)", amax);
        }
        if distance_stops {
            rows.quantity("distance min (empty: none)", dmin);
            rows.quantity("distance max (empty: none)", dmax);
        }
    });
    for (side, o) in [("a", &mut m.a), ("b", &mut m.b)] {
        let title = format!("Offset of {side}");
        panel::fold(ui, side, None, (&title, ""), false, |ui| {
            let k = d.rows(ui, ("offset", side), |rows| {
                for (k, f) in ["x", "y", "z"].iter().zip(o.origin.iter_mut()) {
                    rows.quantity(&format!("along {k}"), f);
                }
                if let Some(list) = &o.fixed {
                    rows.note(&format!(
                        "turns (as read; typing one replaces them): {list}"
                    ));
                }
                for (k, f) in ["x", "y", "z"].iter().zip(o.turns.iter_mut()) {
                    rows.quantity(&format!("then turn about {k}"), f);
                }
                rows.flag("turned over", &mut o.flip);
            });
            keys.apply |= k.apply;
            keys.revert |= k.revert;
        });
    }
    keys
}

/// A datum's, path's or helix's construction and what it is built from
/// (changing those is an agent's work), its quantities, a point's
/// coordinates, a helix's hand and a plane's or axis's flip or a path's
/// reverse.
fn datum(ui: &mut egui::Ui, d: &mut Draw<'_>, x: &mut crate::core::edit::DatumForm) -> Keys {
    let keys = d.rows(ui, "datum", |rows| {
        if !x.by.is_empty() {
            rows.read_only("by", &x.by, false, None);
        }
        for (k, r) in &x.refs {
            rows.read_only(k, r, r.contains('/'), r.contains('/').then_some(r.as_str()));
        }
        for f in &mut x.sizes {
            let name = f.name.clone();
            rows.quantity(&name, f);
        }
        if let Some(c) = &mut x.coordinates {
            for (k, f) in ["x", "y", "z"].iter().zip(c.iter_mut()) {
                rows.quantity(k, f);
            }
        }
        if let Some(h) = &mut x.hand {
            let name = h.name.clone();
            rows.choice(&name, h);
        }
        if let Some(f) = &mut x.flag {
            let label = match f.name.as_str() {
                "reverse" => "run the other way",
                _ => "turned over",
            };
            rows.flag(label, f);
        }
    });
    keys
}

/// A sweep's profile and path, and a binormal law's direction (changing
/// those is an agent's work); its law, twist and scale.
fn sweep(ui: &mut egui::Ui, d: &mut Draw<'_>, w: &mut crate::core::edit::SweepForm) -> Keys {
    d.rows(ui, "sweep", |rows| {
        rows.read_only("profile", &w.profile, true, None);
        rows.read_only("path", &w.path, true, Some(&w.path.clone()));
        let law = w.law.name.clone();
        rows.choice(&law, &mut w.law);
        if let Some(d) = &w.direction {
            rows.read_only("direction", d, true, None);
        }
        rows.quantity("twist", &mut w.twist);
        rows.quantity("scale", &mut w.scale);
    })
}

/// A loft's sections, in order, and its tangents' directions (changing
/// those is an agent's work); whether it closes and its tangents'
/// weights.
fn loft(ui: &mut egui::Ui, d: &mut Draw<'_>, l: &mut crate::core::edit::LoftForm) -> Keys {
    d.rows(ui, "loft", |rows| {
        for (k, s) in l.sections.iter().enumerate() {
            rows.read_only(&format!("section {}", k + 1), s, true, None);
        }
        rows.flag("closed round", &mut l.closed);
        for (end, t) in [("start", &mut l.start), ("end", &mut l.end)] {
            if let Some(t) = t {
                rows.read_only(&format!("{end} tangent"), &t.direction, true, None);
                let name = t.weight.name.clone();
                rows.quantity(&name, &mut t.weight);
            }
        }
    })
}

/// A shell or offset's face groups: each its quantity, then its faces.
fn face_groups(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    groups: &mut [crate::core::edit::FaceGroup],
    keys: &mut Keys,
) {
    for (i, g) in groups.iter_mut().enumerate() {
        let k = d.rows(ui, ("face group", i), |rows| {
            let name = g.quantity.name.clone();
            rows.quantity(&name, &mut g.quantity);
        });
        keys.apply |= k.apply;
        keys.revert |= k.revert;
        d.list(ui, &mut g.faces, "face");
    }
}

/// A shell's target (changing it is an agent's work), thickness and
/// direction; its open faces and groups.
fn shell(ui: &mut egui::Ui, d: &mut Draw<'_>, s: &mut crate::core::edit::ShellForm) -> Keys {
    let mut keys = d.rows(ui, "shell", |rows| {
        rows.read_only("target", &s.target, true, None);
        rows.quantity("thickness", &mut s.thickness);
        let name = s.direction.name.clone();
        rows.choice(&name, &mut s.direction);
    });
    if !s.open.options.is_empty() {
        d.list(ui, &mut s.open, "face");
    }
    face_groups(ui, d, &mut s.groups, &mut keys);
    keys
}

/// An offset's target, distance and groups.
fn body_offset(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    o: &mut crate::core::edit::BodyOffsetForm,
) -> Keys {
    let mut keys = d.rows(ui, "offset", |rows| {
        rows.read_only("target", &o.target, true, None);
        rows.quantity("distance", &mut o.distance);
    });
    face_groups(ui, d, &mut o.groups, &mut keys);
    keys
}

/// A mirror's solid and plane (changing them is an agent's work); its
/// operation and targets are the form's own fields; whether a new copy
/// keeps its source, a checkbox (#1517).
fn mirror(ui: &mut egui::Ui, d: &mut Draw<'_>, m: &mut crate::core::edit::MirrorForm) -> Keys {
    d.rows(ui, "mirror", |rows| {
        rows.read_only("solid", &m.solid, true, None);
        rows.read_only("plane", &m.plane, true, Some(&m.plane.clone()));
        rows.flag("Keep source", &mut m.keep);
    })
}

/// A split's target and plane or tool (an agent's to change); whether it
/// is flipped and which sides it keeps.
fn split(ui: &mut egui::Ui, d: &mut Draw<'_>, s: &mut crate::core::edit::SplitForm) -> Keys {
    d.rows(ui, "split", |rows| {
        rows.read_only("target", &s.target, true, None);
        match &s.tool {
            Some(t) => rows.read_only("tool", t, true, Some(&t.clone())),
            None => rows.read_only("plane", &s.plane, true, Some(&s.plane.clone())),
        }
        let flip = if s.tool.is_some() {
            "flip"
        } else {
            "flip the plane"
        };
        rows.flag(flip, &mut s.flip);
        let name = s.keep.name.clone();
        rows.choice(&name, &mut s.keep);
    })
}

/// A fill's sides in order (an agent's to change), each edge side's
/// tangency; its tolerance and angle.
fn fill(ui: &mut egui::Ui, d: &mut Draw<'_>, f: &mut crate::core::edit::FillForm) -> Keys {
    d.rows(ui, "fill", |rows| {
        for (k, side) in f.sides.iter_mut().enumerate() {
            rows.read_only(&format!("side {}", k + 1), &side.text, true, None);
            if let Some(t) = &mut side.tangent {
                rows.flag(&format!("side {} tangent to its face", k + 1), t);
            }
        }
        rows.quantity("tolerance", &mut f.tolerance);
        rows.quantity("angle", &mut f.angle);
    })
}

/// An extract's faces, each a checkbox to take it out.
fn extract(ui: &mut egui::Ui, d: &mut Draw<'_>, x: &mut crate::core::edit::ExtractForm) -> Keys {
    d.list(ui, &mut x.faces, "face");
    Keys::default()
}

/// A sew's sheets, each a checkbox to take it out; its tolerance and
/// whether it makes a solid when it closes up.
fn sew(ui: &mut egui::Ui, d: &mut Draw<'_>, s: &mut crate::core::edit::SewForm) -> Keys {
    d.list(ui, &mut s.sheets, "sheet");
    d.rows(ui, "sew", |rows| {
        rows.quantity("tolerance", &mut s.tolerance);
        rows.flag("a solid when it closes up", &mut s.solid);
    })
}

/// A thicken's sheet or faces (its faces each a checkbox to take out), its
/// front and back, and its groups' sides and faces.
fn thicken(ui: &mut egui::Ui, d: &mut Draw<'_>, t: &mut crate::core::edit::ThickenForm) -> Keys {
    let mut keys = d.rows(ui, "thicken", |rows| {
        if let Some(s) = &t.sheet {
            rows.read_only("sheet", s, true, None);
        }
        rows.quantity("front", &mut t.front);
        rows.quantity("back", &mut t.back);
    });
    if let Some(p) = &mut t.faces {
        d.list(ui, p, "face");
    }
    for (i, g) in t.groups.iter_mut().enumerate() {
        let k = d.rows(ui, ("thicken group", i), |rows| {
            let (front, back) = (g.front.name.clone(), g.back.name.clone());
            rows.quantity(&front, &mut g.front);
            rows.quantity(&back, &mut g.back);
        });
        keys.apply |= k.apply;
        keys.revert |= k.revert;
        d.list(ui, &mut g.faces, "face");
    }
    keys
}

/// A relief's kind, and the sizes that kind takes.
fn relief(rows: &mut Rows<'_>, r: &mut crate::core::edit::ReliefForm) {
    let name = r.kind.name.clone();
    rows.choice(&name, &mut r.kind);
    let (w, d) = r.takes();
    if w {
        let name = r.width.name.clone();
        rows.quantity(&name, &mut r.width);
    }
    if d {
        let name = r.depth.name.clone();
        rows.quantity(&name, &mut r.depth);
    }
}

/// A draft or move's groups: each its quantity, then its faces.
fn tweak_groups(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    groups: &mut [crate::core::edit::TweakGroup],
    keys: &mut Keys,
) {
    for (i, g) in groups.iter_mut().enumerate() {
        let k = d.rows(ui, ("tweak group", i), |rows| {
            let name = g.quantity.name.clone();
            rows.quantity(&name, &mut g.quantity);
        });
        keys.apply |= k.apply;
        keys.revert |= k.revert;
        d.list(ui, &mut g.faces, "face");
    }
}

/// A face tweak's topology and blends (ryucad 22), each a checkbox: off
/// as ryucad 17 builds it.
fn retrim(rows: &mut Rows<'_>, r: &mut crate::core::edit::RetrimForm) {
    rows.flag("change topology", &mut r.topology);
    rows.flag("rebuild blends", &mut r.blends);
}

/// A draft's target, hinge and pull (an agent's to change); its angle,
/// `reverse` and `tangent`; its faces, groups and flipped faces, each a
/// checkbox to take it out; and each drafted face's certified angle from
/// its pull, read only, as the rebuild gave it (`angles`).
fn draft(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    x: &mut crate::core::edit::DraftForm,
    angles: &[crate::core::tweaks::Angle],
) -> Keys {
    let mut keys = d.rows(ui, "draft", |rows| {
        rows.read_only("target", &x.target, true, None);
        rows.read_only("hinge", &x.hinge, true, Some(&x.hinge.clone()));
        if let Some(p) = &x.pull {
            rows.read_only("pull", p, true, None);
        }
        rows.quantity("angle", &mut x.angle);
        rows.flag("reverse the pull", &mut x.reverse);
        rows.flag("tangent faces join", &mut x.tangent);
        retrim(rows, &mut x.retrim);
    });
    d.list(ui, &mut x.faces, "face");
    tweak_groups(ui, d, &mut x.groups, &mut keys);
    if !x.flip.options.is_empty() {
        d.list(ui, &mut x.flip, "face");
    }
    if !angles.is_empty() {
        let k = d.rows(ui, "draft angles", |rows| {
            for a in angles {
                let shown = if a.varies {
                    format!("{} (varies)", a.text())
                } else {
                    a.text()
                };
                rows.read_only(&short("face", &a.face), &shown, false, None);
            }
        });
        keys.apply |= k.apply;
    }
    keys
}

/// A move's target, motion and what it goes along or about (an agent's
/// to change); its distance or angle and `tangent`; its faces and groups.
fn move_face(ui: &mut egui::Ui, d: &mut Draw<'_>, m: &mut crate::core::edit::MoveFaceForm) -> Keys {
    let mut keys = d.rows(ui, "move face", |rows| {
        rows.read_only("target", &m.target, true, None);
        rows.read_only("by", &m.by, false, None);
        if let Some(a) = &m.along {
            rows.read_only("along", a, true, None);
        }
        if let Some(f) = &mut m.distance {
            rows.quantity("distance", f);
        }
        if let Some(f) = &mut m.angle {
            rows.quantity("angle", f);
        }
        rows.flag("tangent faces join", &mut m.tangent);
        retrim(rows, &mut m.retrim);
    });
    d.list(ui, &mut m.faces, "face");
    tweak_groups(ui, d, &mut m.groups, &mut keys);
    keys
}

/// A replacement's target, and each group's surface (an agent's to
/// change) with its faces, each a checkbox to take it out.
fn replace_face(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    r: &mut crate::core::edit::ReplaceFaceForm,
) -> Keys {
    let mut keys = d.rows(ui, "replace face", |rows| {
        rows.read_only("target", &r.target, true, None);
        retrim(rows, &mut r.retrim);
    });
    for (i, g) in r.groups.iter_mut().enumerate() {
        let k = d.rows(ui, ("replace group", i), |rows| {
            rows.read_only(&format!("with (group {})", i + 1), &g.with, true, None);
        });
        keys.apply |= k.apply;
        d.list(ui, &mut g.faces, "face");
    }
    keys
}

/// A delete's target (an agent's to change), how it heals, and its faces
/// and seeds, each a checkbox to take it out.
fn delete_face(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    x: &mut crate::core::edit::DeleteFaceForm,
) -> Keys {
    let keys = d.rows(ui, "delete face", |rows| {
        rows.read_only("target", &x.target, true, None);
        rows.choice("heal", &mut x.heal);
    });
    if !x.faces.options.is_empty() {
        d.list(ui, &mut x.faces, "face");
    }
    if !x.seeds.options.is_empty() {
        d.list(ui, &mut x.seeds, "seed");
    }
    keys
}

/// A blend delete's target, the size it takes blends below and its
/// recognition tolerance (empty for the kernel's 10 µm), and its faces,
/// each a checkbox to take it out.
fn delete_blend(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    x: &mut crate::core::edit::DeleteBlendForm,
) -> Keys {
    let keys = d.rows(ui, "delete blend", |rows| {
        rows.read_only("target", &x.target, true, None);
        rows.quantity("below", &mut x.below);
        rows.quantity("tolerance", &mut x.tolerance);
    });
    if !x.faces.options.is_empty() {
        d.list(ui, &mut x.faces, "face");
    }
    keys
}

/// A resize's target and tolerance, and each group's chamfer form and
/// face (an agent's to change), sizes, and the faces naming its blends.
fn resize_blend(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    r: &mut crate::core::edit::ResizeBlendForm,
) -> Keys {
    let mut keys = d.rows(ui, "resize blend", |rows| {
        rows.read_only("target", &r.target, true, None);
        rows.quantity("tolerance", &mut r.tolerance);
    });
    for (i, g) in r.groups.iter_mut().enumerate() {
        let k = d.rows(ui, ("resize group", i), |rows| {
            let n = i + 1;
            if let Some(f) = &g.form {
                rows.read_only(&format!("form (group {n})"), f, false, None);
            }
            if let Some(f) = &g.face {
                rows.read_only(&format!("from face (group {n})"), f, true, None);
            }
            for (_, f) in &mut g.sizes {
                let name = f.name.clone();
                rows.quantity(&name, f);
            }
            for f in &g.faces {
                rows.read_only(
                    &format!("blend (group {n})"),
                    &short("face", f),
                    true,
                    Some(f),
                );
            }
        });
        keys.apply |= k.apply;
        keys.revert |= k.revert;
    }
    keys
}

/// An allowance's form (a K-factor, a deduction or an allowance) and
/// its value.
fn allowance(rows: &mut Rows<'_>, a: &mut crate::core::edit::AllowanceForm) {
    let name = a.form.name.clone();
    rows.choice(&name, &mut a.form);
    let name = a.value.name.clone();
    rows.quantity(&name, &mut a.value);
}

/// A base flange's sketch (an agent's to change), thickness, inner
/// radius, allowance and default relief, a bent section's depth, and
/// which way it goes.
fn base_flange(
    ui: &mut egui::Ui,
    d: &mut Draw<'_>,
    b: &mut crate::core::edit::BaseFlangeForm,
) -> Keys {
    d.rows(ui, "base flange", |rows| {
        rows.read_only("sketch", &b.sketch, true, None);
        rows.quantity("thickness", &mut b.thickness);
        rows.quantity("radius", &mut b.radius);
        allowance(rows, &mut b.allowance);
        relief(rows, &mut b.relief);
        if let Some(d) = &mut b.depth {
            rows.quantity("depth", d);
        }
        rows.flag("reverse", &mut b.reverse);
        if let Some(s) = &mut b.symmetric {
            rows.flag("symmetric", s);
        }
    })
}

/// A flange's target (an agent's to change); its edges and ends, each a
/// checkbox to take it out; its angle, length, measure, position, radius,
/// relief and setback, the founder's marked so; each end's values.
fn flange(ui: &mut egui::Ui, d: &mut Draw<'_>, f: &mut crate::core::edit::FlangeForm) -> Keys {
    let inherits = (f.inherits("radius"), f.inherits("relief"));
    let mut keys = d.rows(ui, "flange", |rows| {
        rows.read_only("target", &f.target, true, None);
        rows.quantity("angle", &mut f.angle);
        rows.quantity("length", &mut f.length);
        let name = f.measured.name.clone();
        rows.choice(&name, &mut f.measured);
        let name = f.position.name.clone();
        rows.choice(&name, &mut f.position);
        rows.quantity("radius", &mut f.radius);
        if inherits.0 && !f.radius.dirty() {
            rows.info("the base flange's radius: change it to give the flange its own");
        }
        relief(rows, &mut f.relief);
        if inherits.1 && !f.relief.dirty() {
            rows.info("the base flange's relief: change it to give the flange its own");
        }
        rows.quantity("setback", &mut f.setback);
    });
    d.list(ui, &mut f.edges, "edge");
    if !f.ends.is_empty() {
        d.list(ui, &mut f.kept, "vertex");
        for (i, e) in f.ends.iter_mut().enumerate() {
            let k = d.rows(ui, ("flange end", i), |rows| {
                rows.read_only(&format!("end {}", i + 1), &e.vertex, true, None);
                let name = e.setback.name.clone();
                rows.quantity(&name, &mut e.setback);
                if let Some(r) = &mut e.relief {
                    relief(rows, r);
                }
            });
            keys.apply |= k.apply;
            keys.revert |= k.revert;
        }
    }
    keys
}

/// An unfold's target and fixed face (the box clears it back to the
/// kernel's default flange); its allowance, the founder's marked so; its
/// bends and overrides, each a checkbox to take it out, and each
/// override's allowance.
fn unfold(ui: &mut egui::Ui, d: &mut Draw<'_>, u: &mut crate::core::edit::UnfoldForm) -> Keys {
    let inherited = u.inherited;
    let mut keys = d.rows(ui, "unfold", |rows| {
        rows.read_only("target", &u.target, true, None);
        match &u.fixed {
            Some(f) => {
                let f = f.clone();
                rows.read_only("fixed", &f, true, Some(&f));
                rows.flag("keep this fixed face", &mut u.keep_fixed);
            }
            None => rows.read_only("fixed", "the kernel's default flange", false, None),
        }
        allowance(rows, &mut u.allowance);
        if inherited && !u.allowance.dirty() {
            rows.info("the base flange's allowance: change it to give the unfold its own");
        }
    });
    if u.only.options.is_empty() {
        d.say(ui, "Unfolds every bend");
    } else {
        d.list(ui, &mut u.only, "bend");
        if u.only.chosen.is_empty() {
            d.say(ui, "With none left it unfolds every bend");
        }
    }
    if !u.overrides.is_empty() {
        d.list(ui, &mut u.kept, "bend");
        for (i, o) in u.overrides.iter_mut().enumerate() {
            let k = d.rows(ui, ("unfold override", i), |rows| {
                rows.read_only(&format!("override {}", i + 1), &o.bend, true, None);
                allowance(rows, &mut o.allowance);
            });
            keys.apply |= k.apply;
            keys.revert |= k.revert;
        }
    }
    keys
}

/// A refold's target and unfold (an agent's to change), and the bends it
/// folds, each a checkbox to take it out.
fn refold(ui: &mut egui::Ui, d: &mut Draw<'_>, r: &mut crate::core::edit::RefoldForm) -> Keys {
    let keys = d.rows(ui, "refold", |rows| {
        rows.read_only("target", &r.target, true, None);
        rows.read_only("unfold", &r.unfold, true, None);
    });
    if r.only.options.is_empty() {
        d.say(ui, "Folds every bend its unfold unfolded");
    } else {
        d.list(ui, &mut r.only, "bend");
        if r.only.chosen.is_empty() {
            d.say(ui, "With none left it folds every bend its unfold unfolded");
        }
    }
    keys
}

/// A form's shape and target (an agent's to change); its shape's sizes
/// (an emptied optional one saying what it is then), open side or
/// profile, direction, radius (the founder's said so) and a point form's
/// rotation; what the file holds that the panel doesn't edit; and its
/// places, each a checkbox to take it out, with a refusal beside it.
fn sheet_form(ui: &mut egui::Ui, d: &mut Draw<'_>, f: &mut crate::core::edit::FormForm) -> Keys {
    let inherits = f.inherited;
    let shape = f.shape.clone();
    let keys = d.rows(ui, "sheet form", |rows| {
        rows.read_only("shape", &shape.replace('_', " "), false, None);
        rows.read_only("target", &f.target, true, None);
        for (k, field) in &mut f.sizes {
            if k == "ramp"
                && let Some(by) = &mut f.ramp
            {
                rows.choice("ramp by", by);
            }
            rows.quantity(&k.replace('_', " "), field);
            if field.text.trim().is_empty()
                && let Some(note) = crate::core::edit::unless_given(&shape, k)
            {
                rows.info(note);
            }
        }
        for c in [&mut f.open_side, &mut f.profile].into_iter().flatten() {
            let name = c.name.clone();
            rows.choice(&name, c);
        }
        rows.choice("direction", &mut f.direction);
        rows.quantity("radius", &mut f.radius);
        if inherits && !f.radius.dirty() {
            rows.info("the base flange's radius: change it to give the form its own");
        }
        if let Some(r) = &mut f.rotation {
            rows.quantity("rotation", r);
            if r.text.trim().is_empty() {
                rows.info("0 deg unless given");
            }
        }
        for (label, value) in &f.shown {
            rows.read_only(label, value, false, None);
        }
    });
    let wrong = (f.places.options.iter())
        .map(|id| {
            let field = f.place_fields.iter().find(|p| p.read == *id);
            field.and_then(|p| p.error.clone())
        })
        .collect();
    d.pointed = None;
    d.list_with(ui, &mut f.places, "place", wrong);
    // A bead's row is its path's, whose faces are its first entity's.
    d.pointed = d.pointed.take().map(|id| f.site(&id));
    if f.places.chosen.is_empty() {
        let why = format!("A form needs one of its {} at least", f.places.name);
        d.say(ui, &why);
    }
    keys
}

/// A sketch dimension's value, edited in place. Apply sends `sketch.edit`
/// against the revision it was read at.
fn dimension(ui: &mut egui::Ui, ws: &mut Workspace) {
    let gate = ws.control("sketch.edit");
    let edit = allowed(&gate);
    let Some(f) = &mut ws.forms.dimension else {
        return;
    };
    let of = format!("{} in {}", f.sketch, f.part);
    let title = format!("{} {}", capital(&f.ty), f.constraint);
    panel::strip(ui, Some(Icon::MEASURE), &title, &of);
    if !edit {
        form::pairs(ui, "dimension", false, |rows| {
            rows.quantity("value", &mut f.value);
        });
        return;
    }
    let changed: Vec<_> = f.changed.iter().cloned().collect();
    let what = format!("{}'s dimension", f.sketch);
    match told(ui, &what, &changed, f.error.as_ref()).0 {
        Some(Banner::Reload) => f.changed = None,
        Some(Banner::KeepMine) => {
            if let Some(c) = f.changed.take() {
                f.value.text = c.yours;
            }
        }
        None => {}
    }
    let keys = form::pairs(ui, "dimension", true, |rows| {
        rows.quantity("value", &mut f.value);
    });
    let (dirty, saving) = (f.dirty(), f.saving);
    let foot = form::acts(ui, dirty, saving, ("Apply", "Revert"), KEYS, &gate);
    if (foot.revert || keys.revert) && dirty {
        f.value.text.clone_from(&f.value.read);
        f.value.error = None;
        f.error = None;
    }
    if (foot.apply || keys.apply) && dirty && !saving {
        ws.save_dimension();
    }
}

/// What Apply says besides its name.
const KEYS: &str = "Enter in a field";

/// What stands between a panel's heading and its fields: that someone else
/// changed it, then why it wasn't saved. Returns what was pressed: the
/// banner's button, and whether the refusal's card was asked for.
pub(crate) fn told(
    ui: &mut egui::Ui,
    what: &str,
    changed: &[crate::core::edit::Changed],
    error: Option<&ryucad::error::Error>,
) -> (Option<Banner>, bool) {
    if changed.is_empty() && error.is_none() {
        return (None, false);
    }
    panel::section(ui, |ui| {
        let asked = form::banner(ui, what, changed);
        (asked, error.is_some_and(|e| form::error(ui, e)))
    })
}

/// Every field of the chosen feature's form but the sub-forms', in one
/// grid.
fn fields(rows: &mut Rows<'_>, form: &mut crate::core::edit::Form) {
    for f in &mut form.params {
        let name = f.name.clone();
        rows.quantity(&name, f);
    }
    if let Some(e) = &mut form.extent {
        let name = e.ty.name.clone();
        rows.choice(&name, &mut e.ty);
        if matches!(e.ty.chosen.as_str(), "blind" | "symmetric") {
            rows.quantity("length", &mut e.length);
        }
        if e.ty.chosen == "through_all" {
            rows.flag("both ways", &mut e.both);
        }
    }
    surface_toggle(rows, form);
    // A surface's operation is new: it isn't offered.
    let surfaced = form.surface.as_ref().is_some_and(|f| f.chosen);
    let operation = if surfaced {
        None
    } else {
        form.operation.as_mut()
    };
    for c in [
        operation,
        form.op.as_mut(),
        form.target.as_mut(),
        form.rev.as_mut(),
    ]
    .into_iter()
    .flatten()
    {
        let name = c.name.clone();
        rows.choice(&name, c);
    }
    if let Some(f) = &mut form.fixed {
        rows.flag("fixed where it is", f);
    }
}

/// The surface toggle of an extrude, revolve, sweep or loft: a sheet
/// founds itself, so its operation goes with it.
fn surface_toggle(rows: &mut Rows<'_>, form: &mut crate::core::edit::Form) {
    if let Some(f) = &mut form.surface {
        rows.flag("surface (makes a sheet)", f);
    }
}

/// The chosen feature's parameters and placement, edited in place. Apply
/// (or Enter in a field) sends `feature.edit` against the revision the
/// form was read at; Revert (or Esc) puts back what was read. A dimension
/// chosen by its label shows instead.
pub fn properties(ui: &mut egui::Ui, ws: &mut Workspace, kept: &mut Lines) {
    if ws.forms.dimension.is_some() {
        dimension(ui, ws);
        return;
    }
    // Another project's part: whose, by its dependency's name.
    let dependency = ws
        .forms
        .form
        .as_ref()
        .and_then(|f| f.foreign.as_ref())
        .map(|p| ws.model.marks.name(p));
    let gate = ws.control("feature.edit");
    // A draft's faces' angles, as the rebuild certified them.
    let angles = ws
        .forms
        .form
        .as_ref()
        .and_then(|f| {
            ws.model
                .parts
                .get(&f.part)?
                .feature(&f.feature)?
                .tweak
                .as_ref()
        })
        .map(|t| t.angles.clone())
        .unwrap_or_default();
    // An insert's source's newest official label, and what moving its pin
    // changes (design 521).
    let newest = ws
        .forms
        .form
        .as_ref()
        .filter(|f| f.foreign.is_none())
        .and_then(|f| f.of.as_ref())
        .and_then(|of| ws.pdm.states.by_part.get(of))
        .filter(|s| matches!(s["state"].as_str(), Some("released" | "modified")))
        .and_then(|s| s["label"].as_str())
        .map(str::to_owned);
    let preview = ws.forms.insert_preview.clone();
    // A feature of a part the window no longer shows isn't shown either
    // (#1027, as the Part tile since #869); its form is kept for when the
    // part is shown again.
    let hidden = ws
        .forms
        .form
        .as_ref()
        .is_some_and(|f| ws.model.choice_is_hidden(&f.part));
    let edit = allowed(&gate);
    let Some(typed) = ws.forms.form.as_mut().filter(|_| !hidden) else {
        panel::empty(
            ui,
            Icon::SLIDERS_HORIZONTAL,
            "Choose a feature in the tree to see and edit it",
            "Its fields show here: what you change is written as an agent's edit is.",
            None,
            |_| {},
        );
        return;
    };
    // Where nothing can be edited it says what the file does; what was
    // typed waits for the mode that can write it.
    let mut read;
    let form = match edit {
        true => typed,
        false => {
            read = typed.clone();
            read.revert();
            &mut read
        }
    };
    let key: BodyKey = (form.part.clone(), form.feature.clone());
    if kept.of != key {
        kept.of = key.clone();
        kept.lists.clear();
    }
    let d = &mut Draw {
        edit,
        lists: &mut kept.lists,
        pointed: None,
    };
    let icon = match &form.mate {
        Some(m) => crate::core::tree::mate_icon(&m.form.read),
        None => crate::core::tree::type_icon(
            &form.ty,
            form.operation.as_ref().map(|o| o.read.as_str()),
            None,
        ),
    };
    let icon = crate::ui::toolbar::icon_of(icon);
    let title = format!("{} {}", capital(&form.ty.replace('_', " ")), form.feature);
    panel::strip(ui, icon, &title, &form.part);
    let mut card = None;
    if edit {
        let (asked, show) = told(ui, &form.feature, &form.changed, form.error.as_ref());
        match asked {
            Some(Banner::Reload) => form.changed.clear(),
            Some(Banner::KeepMine) => form.keep_mine(),
            None => {}
        }
        // Its Show opens the window's error card (#750).
        card = form.error.clone().filter(|_| show);
    }
    if let Some(name) = &dependency {
        let verb = if form.of.is_some() {
            "inserts"
        } else {
            "places"
        };
        let what = format!("{verb} a part of dependency {name}: its official labels only");
        d.say(ui, &what);
    }
    let mut keys = d.rows(ui, "params", |rows| fields(rows, form));
    for k in [
        form.blend.as_mut().map(|b| blend(ui, d, b)),
        form.hole.as_mut().map(|h| hole(ui, d, h)),
        form.pattern.as_mut().map(|p| pattern(ui, d, p)),
        form.mate.as_mut().map(|m| mate(ui, d, m)),
        form.datum.as_mut().map(|x| datum(ui, d, x)),
        form.sweep.as_mut().map(|w| sweep(ui, d, w)),
        form.loft.as_mut().map(|l| loft(ui, d, l)),
        form.shell.as_mut().map(|s| shell(ui, d, s)),
        form.offset.as_mut().map(|o| body_offset(ui, d, o)),
        form.mirror.as_mut().map(|m| mirror(ui, d, m)),
        form.split.as_mut().map(|s| split(ui, d, s)),
        form.surface_form.as_mut().map(|s| {
            use crate::core::edit::SurfaceForm as S;
            match s {
                S::Fill(f) => fill(ui, d, f),
                S::Extract(x) => extract(ui, d, x),
                S::Sew(w) => sew(ui, d, w),
                S::Thicken(t) => thicken(ui, d, t),
            }
        }),
        form.sheet.as_mut().map(|s| {
            use crate::core::edit::SheetMetalForm as S;
            match s {
                S::BaseFlange(b) => base_flange(ui, d, b),
                S::Flange(f) => flange(ui, d, f),
                S::Unfold(u) => unfold(ui, d, u),
                S::Refold(r) => refold(ui, d, r),
                S::Form(f) => sheet_form(ui, d, f),
            }
        }),
        form.tweak.as_mut().map(|t| {
            use crate::core::edit::TweakForm as T;
            match t {
                T::Draft(x) => draft(ui, d, x, &angles),
                T::MoveFace(m) => move_face(ui, d, m),
                T::ReplaceFace(r) => replace_face(ui, d, r),
                T::DeleteFace(x) => delete_face(ui, d, x),
                T::DeleteBlend(x) => delete_blend(ui, d, x),
                T::ResizeBlend(r) => resize_blend(ui, d, r),
            }
        }),
    ]
    .into_iter()
    .flatten()
    {
        keys.apply |= k.apply;
        keys.revert |= k.revert;
    }
    // An insert: what it inserts, which the pin and placement below read.
    if let Some(of) = &form.of {
        let shown = match &dependency {
            Some(d) => format!("{d}:{of}"),
            None => of.clone(),
        };
        d.rows(ui, "insert", |rows| {
            rows.read_only("inserts", &shown, false, None);
        });
        if let (Some(n), Some(rev)) = (&newest, form.rev.as_mut())
            && edit
            && rev.chosen != *n
        {
            const TIP: &str = "Choose its source\u{2019}s newest official release: what moving the pin changes shows before you apply it";
            panel::buttons(ui, |ui| {
                let b = ui.button(format!("Update to {n}")).on_hover_text(TIP);
                if b.clicked() {
                    rev.chosen.clone_from(n);
                }
            });
        }
        if let Some(p) = preview
            .as_ref()
            .filter(|p| edit && (&p.key.0, &p.key.1) == (&key.0, &key.1))
        {
            panel::section(ui, |ui| {
                for line in p.lines() {
                    ui.weak(line);
                }
            });
        }
    }
    if let Some(i) = form.import.clone() {
        let built = ws
            .model
            .parts
            .get(&key.0)
            .and_then(|p| p.feature(&key.1))
            .and_then(|f| f.import.clone());
        let gate = ws.control("import.convert");
        if let Some(reference) = import(ui, &i, built.as_ref(), &gate) {
            ws.convert_import(&key.0, &key.1, reference);
        }
        if let Some(e) = card {
            ws.open_card(e);
        }
        names(ui, ws, &key, &mut kept.names);
        return;
    }
    // What it acts on: none for a new solid, nor a surface.
    let new = form.operation.as_ref().is_some_and(|o| o.chosen == "new")
        || form.surface.as_ref().is_some_and(|f| f.chosen);
    for (p, what) in [
        (&mut form.targets, "target"),
        (&mut form.tools, "tool"),
        (&mut form.solids, "solid"),
    ] {
        if let Some(p) = p.as_mut().filter(|_| !new) {
            picks(ui, d, p, what);
        }
    }
    if form.placed() {
        panel::fold(ui, "placement", None, ("Placement", ""), false, |ui| {
            let k = d.rows(ui, "placement", |rows| {
                for (axis, fields) in [
                    ("origin", &mut form.origin),
                    ("z axis", &mut form.z),
                    ("x axis", &mut form.x),
                ] {
                    for (k, f) in ["x", "y", "z"].iter().zip(fields.iter_mut()) {
                        rows.quantity(&format!("{axis} {k}"), f);
                    }
                }
            });
            keys.apply |= k.apply;
            keys.revert |= k.revert;
        });
    }
    // The row under the pointer: the faces it made, from what choosing the
    // feature read (#1510), else what it names itself.
    if let Some(at) = d.pointed.take() {
        let made = (ws.model.made.as_ref()).filter(|m| m.feature == key);
        ws.hover.point(&ws.model, "properties", at.as_str(), 0, || {
            let site = at.rsplit('/').next().unwrap_or(&at);
            let faces = made.map_or(Vec::new(), |m| m.place_faces(site));
            match faces.is_empty() {
                false => faces,
                true if at.contains('/') => vec![at.clone()],
                true => vec![format!("{}/{at}", key.0)],
            }
        });
    }
    let (dirty, saving) = (form.dirty(), form.saving);
    let foot = form::acts(ui, dirty, saving, ("Apply", "Revert"), KEYS, &gate);
    if (foot.revert || keys.revert) && dirty {
        form.revert();
    }
    if (foot.apply || keys.apply) && dirty && !saving {
        ws.save_form();
    }
    if let Some(e) = card {
        ws.open_card(e);
    }
    ws.preview_insert();
    names(ui, ws, &key, &mut kept.names);
}

/// An import, read only but for its mode: its file, the hash its bytes
/// must have, its product, body and mode, and when it built what healing
/// (or the reference path) did to it. Returns the mode its button asks
/// for (`reference`): `Some(false)` Convert to solid, `Some(true)` Keep
/// as reference.
fn import(
    ui: &mut egui::Ui,
    i: &crate::core::model::ImportInfo,
    built: Option<&crate::core::model::ImportInfo>,
    gate: &crate::core::modes::Gate,
) -> Option<bool> {
    let mut asked = None;
    form::pairs(ui, "import", false, |rows| {
        rows.read_only("file", &i.file, true, Some(&i.file));
        rows.read_only(
            "BLAKE3",
            &format!("{}…", &i.blake3[..i.blake3.len().min(16)]),
            true,
            Some(&i.blake3),
        );
        let product = match &i.product {
            Some((id, name, 0)) => format!("{id} ({name})"),
            Some((id, name, n)) => format!("{id} ({name}), ordinal {n}"),
            None => "none: a body no product reaches".to_owned(),
        };
        rows.read_only("product", &product, false, None);
        rows.read_only("body", &i.body.to_string(), false, None);
        let mode = if i.reference {
            "reference import: shown and read, never modelled on"
        } else {
            "solid: healed, can be modelled on"
        };
        rows.read_only("mode", mode, false, None);
        if let Some(b) = built {
            for (k, n) in b.heal.iter().filter(|(_, n)| *n > 0) {
                rows.read_only(k, &n.to_string(), false, None);
            }
            for (k, n) in &b.faults {
                rows.read_only(&k.replace('_', " "), &n.to_string(), false, None);
            }
            if let Some(t) = b.tolerance_text() {
                rows.read_only("largest tolerance", &t, false, None);
            }
        }
    });
    let (label, tip) = if i.reference {
        (
            "Convert to solid",
            "Heal the body into a checked solid that features can act on; its faces keep their names",
        )
    } else {
        (
            "Keep as reference",
            "Keep the file's geometry as it is, shown and read but never changed; refused while a feature acts on it",
        )
    };
    // `import.convert` writes the part's files: not there where the mode
    // doesn't allow it.
    if allowed(gate) {
        panel::buttons(ui, |ui| {
            let b = crate::ui::modes::gated(ui, gate, egui::Button::new(label));
            if b.on_hover_text(tip).clicked() {
                asked = Some(!i.reference);
            }
        });
    }
    panel::section(ui, |ui| {
        ui.weak("Imports are written by ryucad import; File > Update import… takes a new version of the file.");
    });
    asked
}

/// The stable names of the faces, edges and vertices of a feature's
/// solid as the model shows it, to copy.
fn names(ui: &mut egui::Ui, ws: &mut Workspace, key: &BodyKey, kept: &mut Kept<(BodyKey, u64)>) {
    let Some(key) = ws.model.solid_of(key) else {
        return;
    };
    let Some(mesh) = ws.model.meshes.get(&key).and_then(|m| m.mesh.as_ref().ok()) else {
        return;
    };
    let mut pointed = None;
    panel::fold(ui, "names", None, ("Stable names", ""), false, |ui| {
        let all = || {
            let faces = mesh.faces.iter().map(|f| ("face", &f.name));
            let edges = mesh.edges.iter().map(|(n, _)| ("edge", n));
            let vertices = mesh.vertices.iter().map(|(n, _)| ("vertex", n));
            faces.chain(edges).chain(vertices)
        };
        kept.keep((key.clone(), ws.model.generation), || {
            all()
                .map(|(kind, n)| Line::new([kind.to_owned(), ryucad::mesh::name_hex(n)]))
                .collect()
        });
        let columns = [
            Column::new("Kind", Kind::Text),
            Column::new("Name", Kind::Name),
        ];
        let reference = |k: usize| {
            let (_, n) = all().nth(k).expect("a row for each");
            format!("{}/{}/{}", key.0, key.1, ryucad::mesh::name_hex(n))
        };
        let actions = [Action {
            icon: Icon::COPY,
            name: &|k| {
                let (kind, n) = all().nth(k).expect("a row for each");
                format!("Copy {}", short(kind, &ryucad::mesh::name_hex(n)))
            },
            note: "",
        }];
        let seen = Table::new("names", &columns)
            .actions(&actions)
            .show(ui, kept);
        pointed = seen.pointed.map(reference);
        if let Some((k, _)) = seen.action {
            ui.ctx().copy_text(reference(k));
        }
    });
    if let Some(r) = pointed {
        ws.panel_hover("properties", format!("name {r}"), 0, || vec![r.clone()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn targets_with_nothing_to_offer_say_so() {
        let mut p = Picks::new("targets", Vec::new());
        let mut lists = BTreeMap::new();
        let mut h = Harness::new_ui(move |ui| {
            let d = &mut Draw {
                edit: true,
                lists: &mut lists,
                pointed: None,
            };
            picks(ui, d, &mut p, "target");
        });
        h.run();
        h.get_by_label("Nothing to choose as targets: the part has no other solid");
    }

    #[test]
    fn what_a_list_takes_out_is_crossed_out_and_put_back_as_it_was() {
        let (a, b) = (format!("p/b/{:032x}", 0xaa), format!("p/b/{:032x}", 0xbb));
        let p = Picks::new("edges", vec![a, b]);
        let edit = std::rc::Rc::new(std::cell::Cell::new(true));
        let e = edit.clone();
        let mut lists = BTreeMap::new();
        let mut h = Harness::builder()
            .with_context_setup(crate::ui::fonts::install)
            .build_ui_state(
                move |ui, p: &mut Picks| {
                    let d = &mut Draw {
                        edit: e.get(),
                        lists: &mut lists,
                        pointed: None,
                    };
                    d.list(ui, p, "edge");
                },
                p,
            );
        h.run();
        h.get_by_label("Edges, 2 of 2");
        h.get_by_label("Take out edge 000000aa").click();
        h.run();
        assert_eq!(h.state().chosen.len(), 1);
        h.get_by_label("Edges, 1 of 2");
        h.get_by_label("edge 000000aa, taken out");
        h.get_by_label("Put back edge 000000aa").click();
        h.run();
        assert!(!h.state().dirty());
        // Where nothing can be edited there is nothing to press.
        edit.set(false);
        h.run();
        h.get_by_label("Edges, 2");
        h.get_by_label("edge 000000bb");
        assert!(h.query_by_label("Take out edge 000000bb").is_none());
    }
}
