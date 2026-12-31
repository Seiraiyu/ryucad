//! The Section tile (`section.edit`): the planes this window cuts with,
//! the chosen one's offset from the model's origin and its normal's
//! azimuth and elevation, to type or drag; planes added from the origin's
//! or a selected face's; and the viewport's handles turned on or off.
//! A value dragged moves the plane at once and is written when let go; a
//! value typed is written at once. A section changes what this window
//! shows and no file, so every mode has all of it.

use crate::core::workspace::Workspace;
use crate::ui::icon::Icon;
use crate::ui::view::View;
use eframe::egui;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, Pairs};
use ryucad::section::{MAX_PLANES, Plane};
use ryucad::units::Unit;

/// The planes' lines, kept while the planes and the unit stay the same.
pub type Planes = Kept<(Vec<Plane>, &'static str)>;

/// What the frame did to the planes.
#[derive(Default)]
struct Done {
    /// Moved, and to be written.
    write: bool,
    /// Moved by a drag still held.
    preview: bool,
}

/// Draws the tile.
pub fn section(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, kept: &mut Planes) {
    let unit = ws.unit();
    let mut planes = ws.view.sections.planes.clone();
    let mut done = Done::default();
    let count = match planes.len() {
        0 => String::new(),
        n => format!("{n} of {MAX_PLANES}"),
    };
    panel::strip(ui, None, "Cutting planes", &count);
    if planes.is_empty() {
        panel::section(ui, |ui| {
            ui.weak("No section planes: the model is drawn whole.");
        });
    } else {
        list(ui, ws, &mut planes, unit, kept, &mut done);
        let k = ws.view.sections.active;
        if let Some(p) = planes.get_mut(k) {
            panel::strip(ui, None, &format!("Plane {}", k + 1), &name(p));
            chosen(ui, k, p, unit, &mut done);
        }
    }
    if done.write {
        ws.set_sections(planes);
    } else if done.preview {
        ws.view.sections.planes = planes;
        ws.model.generation += 1;
    }
    add(ui, ws, view);
    if !ws.view.sections.planes.is_empty() {
        panel::buttons(ui, |ui| {
            ui.checkbox(&mut ws.view.sections.handles, "Handles in the viewport")
                .on_hover_text("Drag the arrow to move the plane, a ring to turn it");
            if ui.button("Remove all").clicked() {
                ws.set_sections(Vec::<Plane>::new());
            }
        });
    }
}

/// Every plane, one picked for the viewport's handles.
fn list(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    planes: &mut Vec<Plane>,
    unit: Unit,
    kept: &mut Planes,
    done: &mut Done,
) {
    let key = (planes.clone(), unit.as_str());
    kept.keep(key, || lines(planes, unit.factor()));
    let offset = format!("Offset ({})", unit.as_str());
    let columns = [
        Column::new("#", Kind::Number),
        Column::new("Plane", Kind::Name),
        Column::new(&offset, Kind::Number),
    ];
    let actions = [
        Action {
            icon: Icon::FLIP_HORIZONTAL,
            name: &|k| format!("Flip plane {}", k + 1),
            note: "Cut away the other side",
        },
        Action {
            icon: Icon::X,
            name: &|k| format!("Remove plane {}", k + 1),
            note: "",
        },
    ];
    let seen = Table::new("planes", &columns)
        .actions(&actions)
        .pick(Some(ws.view.sections.active))
        .show(ui, kept);
    if let Some(k) = seen.picked {
        ws.view.sections.active = k;
    }
    match seen.action {
        Some((k, 0)) => planes[k] = planes[k].flipped(),
        Some((k, _)) => {
            planes.remove(k);
            // The one chosen stays chosen.
            let active = &mut ws.view.sections.active;
            *active -= usize::from(*active > k);
            *active = (*active).min(planes.len().saturating_sub(1));
        }
        None => return,
    }
    done.write = true;
}

/// The chosen plane's values, to type or drag.
fn chosen(ui: &mut egui::Ui, k: usize, p: &mut Plane, unit: Unit, done: &mut Done) {
    let factor = unit.factor();
    let mut field = |r: &egui::Response| {
        // Dragged: moved here at once, written when let go.
        if r.changed() && r.dragged() {
            done.preview = true;
        } else if r.changed() || r.drag_stopped() {
            done.write = true;
        }
    };
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        let mut drag = |ui: &mut egui::Ui, label: &str, what: &str, v: egui::DragValue| {
            let r = pairs.field(ui, label, false, |ui| ui.add(v));
            r.widget_info(|| {
                let said = format!("plane {} {what}", k + 1);
                egui::WidgetInfo::labeled(egui::Role::SpinButton, true, said)
            });
            field(&r);
            r.changed()
        };
        let mut offset = p.offset() / factor;
        let v = egui::DragValue::new(&mut offset).speed(0.1).max_decimals(4);
        if drag(ui, &format!("Offset ({})", unit.as_str()), "offset", v) {
            *p = p.with_offset(offset * factor);
        }
        let (mut az, mut el) = p.angles();
        let v = egui::DragValue::new(&mut az).speed(0.5).max_decimals(3);
        let mut turned = drag(ui, "Azimuth (°)", "azimuth", v);
        let v = egui::DragValue::new(&mut el)
            .speed(0.5)
            .range(-90.0..=90.0)
            .max_decimals(3);
        turned |= drag(ui, "Elevation (°)", "elevation", v);
        if turned {
            *p = p.with_angles(az, el);
        }
    });
}

/// Planes added along the origin's or the selected face.
fn add(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View) {
    let full = (ws.view.sections.planes.len() >= MAX_PLANES)
        .then_some("Three planes at most: remove one first.");
    panel::strip(ui, None, "Add a plane", "");
    panel::buttons(ui, |ui| {
        for (name, title) in [("xy", "XY"), ("yz", "YZ"), ("zx", "ZX")] {
            let r = ui.add_enabled(full.is_none(), egui::Button::new(title));
            let r = match full {
                Some(why) => r.on_disabled_hover_text(why),
                None => r.on_hover_text(format!("Cut along the origin's {title} plane")),
            };
            if r.clicked() {
                ws.add_section(name);
            }
        }
        let face = view.selected_face(ws);
        let lacks = full.or(face.is_none().then_some("Select a planar face first."));
        let r = ui.add_enabled(lacks.is_none(), egui::Button::new("Selected face"));
        let r = match lacks {
            Some(why) => r.on_disabled_hover_text(why),
            None => r.on_hover_text("Cut along the selected planar face"),
        };
        if r.clicked()
            && let Some(f) = face
        {
            ws.add_section(&f);
        }
    });
}

/// The axis a plane's normal is along, and whether it points down it.
fn along(p: &Plane) -> Option<(usize, bool)> {
    let k = (0..3).find(|k| p.normal[*k].abs() > 0.5)?;
    let flat = (0..3).all(|j| j == k || p.normal[j].abs() < 1e-9);
    flat.then_some((k, p.normal[k] < 0.0))
}

/// `XY`, `YZ` or `ZX` for a plane along one of the origin's, else that it
/// is tilted.
fn name(p: &Plane) -> String {
    match along(p) {
        Some((k, _)) => ["YZ", "ZX", "XY"][k].to_owned(),
        None => "tilted".to_owned(),
    }
}

fn lines(planes: &[Plane], factor: f64) -> Vec<Line> {
    (planes.iter().enumerate())
        .map(|(k, p)| {
            let offset = (p.offset() / factor * 1e4).round() / 1e4 + 0.0;
            let mut plane = Cell::from(name(p));
            if let Some((axis, down)) = along(p) {
                let sign = if down { '−' } else { '+' };
                plane = plane.full(format!(
                    "Cuts away its {sign}{} side",
                    ["X", "Y", "Z"][axis]
                ));
            }
            let mut l = Line::new([
                Cell::from((k + 1).to_string()).tone(Tone::Weak),
                plane,
                Cell::from(offset.to_string().replace('-', "−")),
            ]);
            l.said = Some(format!("Plane {}", k + 1));
            l
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plane_along_an_origin_s_has_its_name_and_side() {
        let of = |n: [f64; 3], d: f64| {
            let p = Plane::new([0.0; 3], n).unwrap().with_offset(d);
            let l = lines(&[p], 0.001).remove(0);
            let [_, name, offset] = [0, 1, 2].map(|k| l.cells[k].clone());
            (name.text, name.full.unwrap_or_default(), offset.text)
        };
        let is = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        let up = is("XY", "Cuts away its +Z side", "3");
        assert_eq!(of([0.0, 0.0, 1.0], 0.003), up);
        let down = is("XY", "Cuts away its −Z side", "−3");
        assert_eq!(of([0.0, 0.0, -1.0], -0.003), down);
        assert_eq!(of([1.0, 0.0, 0.0], 0.0).0, "YZ");
        assert_eq!(of([0.0, 1.0, 0.0], 0.0125).0, "ZX");
        assert_eq!(of([0.0, 1.0, 1.0], 0.0), is("tilted", "", "0"));
    }
}
