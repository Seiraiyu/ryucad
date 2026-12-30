//! The pieces by the shapes and names egui is given: no graphics chip.

use super::*;
use crate::style::{Contrast, Look};
use egui::accesskit::{Node, Role};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Shape, pos2};

/// A panel `width` wide that keeps egui's memory between frames.
struct Panel {
    ctx: egui::Context,
    width: f32,
    pub(super) shapes: Vec<Shape>,
    nodes: Vec<Node>,
    time: f64,
}

impl Panel {
    fn new(width: f32, contrast: Contrast) -> Panel {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        crate::style::apply(&ctx, Look::Drafting, contrast);
        ctx.set_theme(egui::Theme::Light);
        ctx.enable_accesskit();
        Panel {
            ctx,
            width,
            shapes: Vec::new(),
            nodes: Vec::new(),
            time: 0.0,
        }
    }

    /// One frame with `events`.
    fn frame(&mut self, events: Vec<Event>, body: impl FnMut(&mut Ui)) {
        // Under egui's longest click.
        self.time += 0.25;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.width, 600.0))),
            time: Some(self.time),
            events,
            ..RawInput::default()
        };
        let mut body = body;
        let mut out = self.ctx.run_ui(input, |ui| body(ui));
        out.textures_delta.clear();
        self.shapes = out.shapes.into_iter().map(|s| s.shape).collect();
        let tree = out
            .platform_output
            .accesskit_update
            .expect("accesskit is on");
        self.nodes = tree.nodes.into_iter().map(|(_, n)| n).collect();
    }

    fn click(&mut self, at: Pos2, mut body: impl FnMut(&mut Ui)) {
        self.frame(vec![Event::PointerMoved(at)], &mut body);
        for pressed in [true, false] {
            let e = Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![e], &mut body);
        }
    }

    fn key(&mut self, key: Key, body: impl FnMut(&mut Ui)) {
        let e = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![e], body);
    }

    fn node(&self, role: Role, label: &str) -> &Node {
        let said = |n: &Node| n.role() == role && n.label() == Some(label);
        let all: Vec<_> = self.nodes.iter().map(|n| (n.role(), n.label())).collect();
        (self.nodes.iter().find(|n| said(n)))
            .unwrap_or_else(|| panic!("no {role:?} {label:?} among {all:?}"))
    }

    /// Every text drawn, whether it was shortened, and where.
    fn texts(&self) -> Vec<(String, bool, Rect)> {
        (self.shapes.iter())
            .filter_map(|s| match s {
                Shape::Text(t) => Some((
                    t.galley.job.text.clone(),
                    t.galley.elided,
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect()
    }

    fn fills(&self) -> Vec<Color32> {
        (self.shapes.iter())
            .filter_map(|s| match s {
                Shape::Rect(r) => Some(r.fill),
                _ => None,
            })
            .collect()
    }

    fn rings(&self) -> Vec<(Color32, f32)> {
        (self.shapes.iter())
            .filter_map(|s| match s {
                Shape::Circle(c) => Some((c.stroke.color, c.stroke.width)),
                _ => None,
            })
            .collect()
    }
}

const VIEWS: [Item; 3] = [
    Item {
        name: "bottom_off",
        on: false,
        refused: None,
    },
    Item {
        name: "probe_parts",
        on: true,
        refused: None,
    },
    Item {
        name: "broken",
        on: false,
        refused: Some("step 1 has no instances"),
    },
];

#[test]
fn the_chosen_row_is_filled_in_every_contrast() {
    for contrast in [Contrast::Normal, Contrast::High] {
        let p = Look::Drafting.colours(false, contrast);
        let mut w = Panel::new(300.0, contrast);
        w.frame(vec![], |ui| {
            choice(ui, VIEWS);
        });
        assert!(w.fills().contains(&rgb(p.select_bg)), "{contrast:?}");
        let rings = w.rings();
        assert_eq!(rings.len(), 3);
        let (dot, wide) = rings[1];
        assert_eq!(wide, 4.0, "{contrast:?}: filled");
        assert!(
            crate::style::contrast(dot, rgb(p.select_bg)) >= 3.0,
            "{contrast:?}"
        );
        assert_eq!(rings[0], (rgb(p.text_weak), 1.5), "{contrast:?}");
        let on = |l| w.node(Role::RadioButton, l).toggled();
        assert_eq!(on("probe_parts"), Some(egui::accesskit::Toggled::True));
        assert_eq!(on("bottom_off"), Some(egui::accesskit::Toggled::False));
    }
}

#[test]
fn a_row_is_picked_and_a_refused_one_says_why_instead() {
    let mut w = Panel::new(300.0, Contrast::Normal);
    let mut picked = None;
    let at = |k: f32| pos2(80.0, ROW * (k + 0.5));
    w.click(at(0.0), |ui| picked = picked.or(choice(ui, VIEWS)));
    assert_eq!(picked, Some(0));
    picked = None;
    w.click(at(2.0), |ui| picked = picked.or(choice(ui, VIEWS)));
    assert_eq!(picked, None);
    assert!(w.node(Role::RadioButton, "broken").is_disabled());
    // egui shows no tooltip after a click until the pointer moves.
    w.frame(vec![Event::PointerMoved(at(2.1))], |ui| {
        choice(ui, VIEWS);
    });
    for _ in 0..8 {
        w.frame(vec![], |ui| {
            choice(ui, VIEWS);
        });
    }
    let said = |t: &(String, bool, Rect)| t.0 == "step 1 has no instances";
    assert!(w.texts().iter().any(said), "{:?}", w.texts());
}

#[test]
fn a_narrow_strip_keeps_its_title() {
    let draw = |ui: &mut Ui| {
        strip(
            ui,
            Some(Icon::EXPLODE),
            "Exploded views",
            "shell_concept_long",
        );
    };
    for (width, short) in [(400.0, false), (180.0, true)] {
        let mut w = Panel::new(width, Contrast::Normal);
        w.frame(vec![], draw);
        let t = w.texts();
        assert_eq!((t[0].0.as_str(), t[0].1), ("Exploded views", false));
        assert_eq!((t[1].0.as_str(), t[1].1), ("shell_concept_long", short));
        assert!(t[0].2.right() < t[1].2.left() && t[1].2.right() <= width);
        w.node(Role::Heading, "Exploded views, shell_concept_long");
    }
}

#[test]
fn the_slider_is_dragged_and_moved_by_keys_with_its_ends_and_marks() {
    let red = Color32::from_rgb(200, 0, 0);
    let mark = [Mark {
        at: 0.5,
        colour: red,
        width: 1.5,
    }];
    let mut f = 0.0;
    let mut draw = |ui: &mut Ui| {
        let value = format!("{:.0}%", f * 100.0);
        let ends = Ends {
            from: "Assembled",
            to: "Exploded",
            value: &value,
            spoken: "explode fraction",
            marks: &mark,
        };
        slider(ui, &mut f, ends);
    };
    let mut w = Panel::new(300.0, Contrast::Normal);
    w.frame(vec![], &mut draw);
    let words: Vec<String> = w.texts().into_iter().map(|t| t.0).collect();
    assert_eq!(words, ["Assembled", "Exploded", "0%"]);
    let b = (w.node(Role::Slider, "explode fraction").bounds()).expect("placed");
    let (mid, y) = (((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    assert!(b.x1 < 300.0 && b.x1 - b.x0 > 80.0, "{b:?}");
    let marked = w.shapes.iter().any(|s| {
        matches!(s, Shape::LineSegment { points, stroke }
            if stroke.color == red && (points[0].x - mid).abs() < 0.6)
    });
    assert!(marked, "the mark is half way");
    w.click(pos2(mid, y), &mut draw);
    // Focus, then an arrow.
    w.key(Key::Tab, &mut draw);
    w.key(Key::ArrowRight, &mut draw);
    w.frame(vec![], &mut draw);
    assert!(f > 0.5 && f < 0.6, "{f}");
}

#[test]
fn a_changed_field_has_its_dot_and_edge_and_text_is_no_field() {
    let p = Look::Drafting.palette(false);
    let mut w = Panel::new(300.0, Contrast::Normal);
    for changed in [false, true] {
        w.frame(vec![], |ui| {
            let k = Pairs::new(ui);
            k.text(ui, "Form", "counterbore");
            k.field(ui, "At least", changed, |ui| {
                ui.add(egui::TextEdit::singleline(&mut "0.15 mm".to_owned()))
            });
        });
        let dots = |s: &&Shape| matches!(s, Shape::Circle(c) if c.fill == rgb(p.accent));
        let edges = |s: &&Shape| matches!(s, Shape::Rect(r) if r.stroke.color == rgb(p.accent));
        let n = usize::from(changed);
        assert_eq!(w.shapes.iter().filter(dots).count(), n);
        assert_eq!(w.shapes.iter().filter(edges).count(), n);
        assert_eq!(
            (w.nodes.iter())
                .filter(|n| n.role() == Role::TextInput)
                .count(),
            1
        );
    }
}
