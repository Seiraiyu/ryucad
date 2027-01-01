//! The Section tile (`section.edit`): the planes this window cuts with,
//! the chosen one's offset from the model's origin and its normal's
//! azimuth and elevation, to type or drag; planes added from the origin's
//! or a selected face's; and the viewport's handles turned on or off.
//! A value dragged or typed moves the plane at once and is written when it
//! is let go or its field is left; Esc puts the plane back. A section
//! changes what this window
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

/// What the tile keeps between frames.
#[derive(Debug, Default)]
pub struct Tile {
    lines: Planes,
    typing: Option<Typing>,
}

/// A value being typed, and not written yet.
#[derive(Debug)]
struct Typing {
    plane: usize,
    /// Which of its values, as a screen reader is told it.
    what: &'static str,
    /// As typed: the plane gives an azimuth of 30° back as
    /// 29.999999999999993°, and one of 270° as −90°, which would write the
    /// field's text anew under the keyboard (`30.5` came out as 30).
    value: f64,
    before: Plane,
    now: Plane,
    /// Its field was drawn this frame, and still has the keyboard.
    held: bool,
}

impl Tile {
    /// Once a frame, after every tile: writes what was typed in a field
    /// that went before it was left (the tile closed, another plane chosen).
    pub fn settle(&mut self, ws: &mut Workspace) {
        let Some(t) = self.typing.take_if(|t| !std::mem::take(&mut t.held)) else {
            return;
        };
        let mut planes = ws.view.sections.planes.clone();
        // Unless the plane was changed meanwhile.
        if let Some(p) = planes.get_mut(t.plane)
            && t.now != t.before
            && [t.now, t.before].contains(p)
        {
            *p = t.now;
            ws.set_sections(planes);
        }
    }
}

/// What the frame did to the planes.
#[derive(Default)]
struct Done {
    /// Moved, and to be written.
    write: bool,
    /// Moved by a drag still held, or by what is being typed.
    preview: bool,
}

/// Draws the tile.
pub fn section(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, kept: &mut Tile) {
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
        list(ui, ws, &mut planes, unit, &mut kept.lines, &mut done);
        let k = ws.view.sections.active;
        if let Some(p) = planes.get_mut(k) {
            panel::strip(ui, None, &format!("Plane {}", k + 1), &name(p));
            chosen(ui, k, p, unit, &mut kept.typing, &mut done);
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
fn chosen(
    ui: &mut egui::Ui,
    k: usize,
    p: &mut Plane,
    unit: Unit,
    typing: &mut Option<Typing>,
    done: &mut Done,
) {
    let factor = unit.factor();
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        let mut field =
            |ui: &mut egui::Ui,
             label: &str,
             what: &'static str,
             now: fn(&Plane, f64) -> f64,
             moved: fn(&Plane, f64, f64) -> Plane,
             look: fn(egui::DragValue<'_>) -> egui::DragValue<'_>| {
                let kept = typing.take_if(|t| t.plane == k && t.what == what);
                let before = kept.as_ref().map_or(*p, |t| t.before);
                let mut x = (kept.as_ref()).map_or_else(|| now(p, factor), |t| t.value);
                let unread = std::cell::Cell::new(false);
                // A field with no number in it is the plane's as it was.
                let shown = ryu_app::number::Shown::new(kept.is_some());
                let read = |text: &str| {
                    let n = shown.read(text);
                    unread.set(n.is_none());
                    Some(n.unwrap_or_else(|| now(&before, factor)))
                };
                let v = look(egui::DragValue::new(&mut x))
                    .custom_formatter(|n, decimals| shown.write(n, decimals))
                    .custom_parser(read);
                let r = pairs.field(ui, label, false, |ui| ui.add(v));
                r.widget_info(|| {
                    let said = format!("plane {} {what}", k + 1);
                    egui::WidgetInfo::labeled(egui::Role::SpinButton, true, said)
                });
                let was = *p;
                if r.dragged() || (kept.is_none() && !r.has_focus()) {
                    // Dragged: moved here at once, written when let go.
                    if r.changed() {
                        *p = moved(p, x, factor);
                    }
                    done.write |= !r.dragged() && (r.changed() || r.drag_stopped());
                } else if unread.get() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    *p = before;
                } else if kept.is_some() || r.changed() {
                    // Each frame, since what this window hears of its saved
                    // planes puts them back.
                    *p = moved(&before, x, factor);
                    if r.has_focus() {
                        *typing = Some(Typing {
                            plane: k,
                            what,
                            value: x,
                            before,
                            now: *p,
                            held: true,
                        });
                    } else {
                        done.write |= *p != before;
                    }
                }
                done.preview |= *p != was;
            };
        field(
            ui,
            &format!("Offset ({})", unit.as_str()),
            "offset",
            |p, factor| p.offset() / factor,
            |p, x, factor| p.with_offset(x * factor),
            |v| v.speed(0.1).max_decimals(4),
        );
        field(
            ui,
            "Azimuth (°)",
            "azimuth",
            |p, _| p.angles().0,
            |p, x, _| p.with_angles(x, p.angles().1),
            |v| v.speed(0.5).max_decimals(3),
        );
        field(
            ui,
            "Elevation (°)",
            "elevation",
            |p, _| p.angles().1,
            |p, x, _| p.with_angles(p.angles().0, x),
            |v| v.speed(0.5).range(-90.0..=90.0).max_decimals(3),
        );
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
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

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

    /// A tile of one plane: the plane, what is typed, how often it was
    /// written, and what was written last.
    type State = (Plane, Option<Typing>, usize, Plane);

    fn tile(start: Plane) -> Harness<'static, State> {
        let mut h = Harness::builder().build_ui_state(
            |ui, (p, typing, writes, written): &mut State| {
                let mut done = Done::default();
                panel::stack(ui, |ui| chosen(ui, 0, p, Unit::Mm, typing, &mut done));
                if done.write {
                    *writes += 1;
                    *written = *p;
                }
                let _ = ui.button("elsewhere");
            },
            (start, None, 0, start),
        );
        h.run_steps(2);
        h
    }

    /// Types `text` over the plane's `what`, a key at a time; `<` deletes
    /// one.
    fn typed(h: &mut Harness<'_, State>, what: &str, text: &str) {
        h.get_by_label(&format!("plane 1 {what}")).click();
        h.run_steps(3);
        for c in text.chars() {
            match c {
                '<' => h.key_press(egui::Key::Backspace),
                c => h.event(egui::Event::Text(c.to_string())),
            }
            h.run_steps(2);
        }
    }

    fn x_plane() -> Plane {
        Plane::new([0.0; 3], [1.0, 0.0, 0.0]).unwrap()
    }

    /// Whether `p` lies at this offset (mm), azimuth and elevation.
    fn is_at(p: &Plane, want: [f64; 3]) -> bool {
        let (az, el) = p.angles();
        let got = [p.offset() / 0.001, az, el];
        (0..3).all(|k| (got[k] - want[k]).abs() < 1e-9)
    }

    type Leave = fn(&mut Harness<'_, State>);
    const WAYS: [(&str, Leave); 4] = [
        ("Enter", |h| h.key_press(egui::Key::Enter)),
        ("Tab", |h| h.key_press(egui::Key::Tab)),
        ("a click", |h| h.get_by_label("elsewhere").click()),
        ("Esc", |h| h.key_press(egui::Key::Escape)),
    ];

    /// What is typed is what is read, though the plane gives an angle back
    /// a little off (`30.5` came out as 30) or another way round (270° as
    /// −90°). It moves the plane at once and is written once, when its field
    /// is left; Esc puts the plane back.
    #[test]
    fn a_typed_value_is_read_whole_and_written_once() {
        for (what, text, want) in [
            ("offset", "12.5", [12.5, 0.0, 0.0]),
            ("azimuth", "30.5", [0.0, 30.5, 0.0]),
            ("azimuth", "-17.25", [0.0, -17.25, 0.0]),
            ("azimuth", "270.5", [0.0, -89.5, 0.0]),
            ("elevation", "15.5", [0.0, 0.0, 15.5]),
        ] {
            for (how, leave) in WAYS {
                let mut h = tile(x_plane());
                typed(&mut h, what, text);
                let (p, _, writes, _) = h.state();
                assert!(is_at(p, want), "{what} {text}: {p:?}");
                assert_eq!(*writes, 0, "{what} {text}: written while typed");
                leave(&mut h);
                h.run_steps(4);
                let (p, _, writes, written) = h.state();
                if how == "Esc" {
                    assert_eq!((*p, *writes), (x_plane(), 0), "{what} {text}");
                } else {
                    assert!(is_at(written, want), "{what} {text}, {how}: {written:?}");
                    assert_eq!((*writes, p), (1, written), "{what} {text}, {how}");
                }
            }
        }
    }

    /// Passing through the fields writes nothing, though each shows its
    /// value rounded (#2809).
    #[test]
    fn a_value_only_passed_through_is_left_whole() {
        let start = Plane::new([0.0; 3], [1.0, 0.0, 0.0]).unwrap();
        let start = start.with_angles(59.036_243, 12.345_678);
        let start = start.with_offset(0.012_345_678_9);
        for (how, leave) in WAYS {
            for what in ["offset", "azimuth", "elevation"] {
                let mut h = tile(start);
                h.get_by_label(&format!("plane 1 {what}")).click();
                h.run_steps(3);
                leave(&mut h);
                h.run_steps(4);
                let (p, _, writes, _) = h.state();
                assert_eq!((*p, *writes), (start, 0), "{what}, {how}");
            }
        }
        let mut h = tile(start);
        for _ in 0..8 {
            h.key_press(egui::Key::Tab);
            h.run_steps(3);
        }
        assert_eq!((h.state().0, h.state().2), (start, 0), "Tab through all");
    }

<<<<<<< ours
    /// A digit typed past what the field shows and deleted again is gone:
    /// what is written is what the field says.
    #[test]
    fn a_digit_deleted_is_not_kept() {
        for (what, text, want) in [
            ("offset", "1.23456<", [1.2345, 0.0, 0.0]),
            ("azimuth", "30.1234<", [0.0, 30.123, 0.0]),
            ("elevation", "15.1234<", [0.0, 0.0, 15.123]),
        ] {
            for (how, leave) in &WAYS[..3] {
                let mut h = tile(x_plane());
                typed(&mut h, what, text);
                leave(&mut h);
                h.run_steps(4);
                let (_, _, writes, written) = h.state();
                assert!(is_at(written, want), "{what}, {how}: {written:?}");
                assert_eq!(*writes, 1, "{what}, {how}");
            }
        }
=======
    #[test]
    fn rv_deleted_digit() {
        let mut bad = 0;
        for (k, what) in [(0, "offset"), (1, "azimuth"), (2, "elevation")] {
            for text in ["30.1234<", "30.12344<<", "30.12343<", "30.1239<", "12.00004<", "12.0004<", "7.5004<", "45.0004<", "30.123", "59.036", "59.036243"] {
                for (how, leave) in [WAYS[0], WAYS[1], WAYS[2]] {
                    let start = x_plane().with_angles(59.036_243, 12.345_678);
                    let mut h = tile(if text == "59.036" { start } else { x_plane() });
                    typed(&mut h, what, text);
                    leave(&mut h);
                    h.run_steps(4);
                    let p = h.state().0;
                    let got = [p.offset() / 0.001, p.angles().0, p.angles().1][k];
                    let n = text.matches('<').count();
                    let want: f64 = text[..text.len() - 2 * n].parse().unwrap();
                    let ok = (got - want).abs() < 1e-9;
                    bad += usize::from(!ok);
                    println!("RV {what} {text} {how}: got {got} want {want} {}", if ok { "ok" } else { "WRONG" });
                }
            }
        }
        println!("RV section wrong: {bad}");
>>>>>>> theirs
    }

    /// A field left with no number in it leaves the plane as it was.
    #[test]
    fn an_emptied_value_leaves_the_plane_as_it_was() {
        for what in ["offset", "azimuth", "elevation"] {
            for (how, leave) in WAYS {
                let mut h = tile(x_plane());
                typed(&mut h, what, "5<");
                leave(&mut h);
                h.run_steps(4);
                let (p, _, writes, _) = h.state();
                assert_eq!((*p, *writes), (x_plane(), 0), "{what}, {how}");
            }
        }
    }

    /// The window hearing of its saved planes meanwhile loses nothing typed.
    #[test]
    fn a_typed_value_outlives_the_saved_planes_coming_back() {
        let mut h = tile(x_plane());
        typed(&mut h, "azimuth", "30");
        h.state_mut().0 = x_plane();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        let (_, _, writes, written) = h.state();
        assert!(is_at(written, [0.0, 30.0, 0.0]) && *writes == 1);
    }
}
