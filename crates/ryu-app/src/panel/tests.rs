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

use super::table::{Act, Action, Cell, Column, Kept, Kind, Line, Seen, Table, Tone, Typed};

const STEPS: [Column; 3] = [
    Column {
        title: "Moves",
        kind: Kind::Name,
    },
    Column {
        title: "Parts",
        kind: Kind::Number,
    },
    Column {
        title: "By (mm)",
        kind: Kind::Number,
    },
];

fn steps(n: usize) -> Vec<Line> {
    (0..n)
        .map(|k| {
            Line::new([
                format!("bracket_number_{k}, clip_left, clip_right"),
                format!("{}", k + 1),
                format!("Y −120  Z +{k}"),
            ])
        })
        .collect()
}

fn remove(k: usize) -> String {
    format!("Remove step {}", k + 1)
}

const REMOVE: [Action; 1] = [Action {
    icon: Icon::X,
    name: &remove,
    note: "",
}];

#[test]
fn ten_thousand_rows_draw_only_those_in_view() {
    let mut w = Panel::new(300.0, Contrast::Normal);
    let mut kept = Kept::default();
    kept.keep(1, || steps(10_000));
    let mut draw = |ui: &mut Ui| {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                Table::new("steps", &STEPS)
                    .actions(&REMOVE)
                    .show(ui, &mut kept);
            });
    };
    w.frame(vec![], &mut draw);
    let drawn = |w: &Panel| w.nodes.iter().filter(|n| n.role() == Role::Row).count();
    assert!((20..=26).contains(&drawn(&w)), "{}", drawn(&w));
    // Scrolled far down it is others, as many.
    w.frame(vec![Event::PointerMoved(pos2(100.0, 200.0))], &mut draw);
    let e = Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -120_000.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    w.frame(vec![e], &mut draw);
    for _ in 0..20 {
        w.frame(vec![], &mut draw);
    }
    assert!((20..=27).contains(&drawn(&w)), "{}", drawn(&w));
    assert!(!w.texts().iter().any(|t| t.0.contains("number_3,")));
}

#[test]
fn what_follows_a_table_is_under_its_last_row() {
    let mut w = Panel::new(300.0, Contrast::Normal);
    for n in [3, 1000] {
        let mut kept = Kept::default();
        kept.keep(1, || steps(n));
        let mut room = 0.0;
        w.frame(vec![], |ui| {
            super::stack(ui, |ui| {
                let top = ui.cursor().top();
                Table::new("steps", &STEPS)
                    .actions(&REMOVE)
                    .show(ui, &mut kept);
                room = ui.cursor().top() - top;
            });
        });
        assert_eq!(room, super::ROW * (n + 1) as f32);
    }
}

#[test]
fn a_narrow_table_shortens_names_and_nothing_else() {
    for width in [460.0, 260.0, 220.0] {
        let mut w = Panel::new(width, Contrast::Normal);
        let mut kept = Kept::default();
        kept.keep(1, || steps(3));
        w.frame(vec![], |ui| {
            Table::new("steps", &STEPS)
                .actions(&REMOVE)
                .show(ui, &mut kept);
        });
        let t = w.texts();
        let of = |s: &str| t.iter().find(|t| t.0 == s).unwrap_or_else(|| panic!("{s}"));
        let name = of("bracket_number_2, clip_left, clip_right");
        let (parts, by) = (of("3"), of("Y −120  Z +2"));
        assert_eq!(name.1, width < 400.0, "{width}");
        assert!(!parts.1 && !by.1);
        // In order, apart, and clear of the action.
        let b = w.node(Role::Button, "Remove step 3").bounds().unwrap();
        assert!(name.2.right() < parts.2.left(), "{width}");
        assert!(parts.2.right() < by.2.left(), "{width}");
        assert!(
            by.2.right() < b.x0 as f32 && b.x1 as f32 <= width,
            "{width}"
        );
        // Numbers end together.
        assert!((of("Y −120  Z +0").2.right() - by.2.right()).abs() < 0.6);
    }
}

#[test]
fn lines_are_built_when_their_counter_moves() {
    let mut kept = Kept::default();
    for _ in 0..5 {
        kept.keep(1, || steps(4));
    }
    assert_eq!((kept.built, kept.lines().len()), (1, 4));
    kept.keep(2, || steps(5));
    assert_eq!((kept.built, kept.lines().len()), (2, 5));
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "row 4 changed without its counter")]
fn a_line_changed_without_its_counter_fails() {
    let mut kept = Kept::default();
    kept.keep(1, || steps(4));
    kept.keep(1, || steps(5));
}

#[test]
fn a_table_says_what_is_pointed_at_picked_and_pressed() {
    let mut w = Panel::new(300.0, Contrast::Normal);
    let mut kept = Kept::default();
    kept.keep(1, || steps(3));
    let mut seen: Vec<Seen> = Vec::new();
    // The heading is the first row's height.
    let at = |k: usize| pos2(60.0, ROW * (k as f32 + 1.5));
    let mut draw = |ui: &mut Ui| {
        seen.push(
            Table::new("steps", &STEPS)
                .actions(&REMOVE)
                .pick(Some(0))
                .show(ui, &mut kept),
        );
    };
    w.click(at(1), &mut draw);
    let x = w.node(Role::Button, "Remove step 3").bounds().unwrap();
    let x = pos2(((x.x0 + x.x1) / 2.0) as f32, ((x.y0 + x.y1) / 2.0) as f32);
    w.click(x, &mut draw);
    w.frame(vec![Event::PointerGone], &mut draw);
    // The keyboard: the first row, then its action.
    for _ in 0..2 {
        w.key(Key::Tab, &mut draw);
        w.frame(vec![], &mut draw);
    }
    let picked: Vec<_> = seen.iter().filter_map(|s| s.picked).collect();
    let pressed: Vec<_> = seen.iter().filter_map(|s| s.action).collect();
    assert_eq!((picked, pressed), (vec![1], vec![(2, 0)]));
    assert_eq!(seen[2].pointed, Some(1));
    assert_eq!(seen[5].pointed, Some(2), "over its action too");
    assert!(seen.last().unwrap().pointed.is_some(), "the keyboard's row");
}

#[test]
fn a_marked_line_says_why_and_a_greyed_one_has_no_action() {
    let p = Look::Drafting.palette(false);
    let mut lines = steps(2);
    lines[0].mark = Some((
        Tone::Warning,
        "names gone, which rig no longer places".into(),
    ));
    lines[0].cells[0] = Cell::from("gone, b1").full("gone, b1 by (0 mm, 0 mm, 5 mm)");
    lines[1].greyed = true;
    let mut w = Panel::new(400.0, Contrast::Normal);
    let mut kept = Kept::default();
    kept.keep(1, || lines.clone());
    let mut draw = |ui: &mut Ui| {
        Table::new("steps", &STEPS)
            .actions(&REMOVE)
            .show(ui, &mut kept);
    };
    w.frame(vec![Event::PointerMoved(pos2(60.0, ROW * 1.5))], &mut draw);
    let inks: Vec<Color32> = (w.shapes.iter())
        .filter_map(|s| match s {
            Shape::Text(t) => Some(t.galley.job.sections[0].format.color),
            _ => None,
        })
        .collect();
    assert!(inks.contains(&rgb(p.warning)), "{inks:?}");
    let removes = |n: &&Node| n.role() == Role::Button;
    assert_eq!(w.nodes.iter().filter(removes).count(), 1);
    for _ in 0..8 {
        w.frame(vec![], &mut draw);
    }
    let tip = "gone, b1 by (0 mm, 0 mm, 5 mm)\nnames gone, which rig no longer places";
    assert!(w.texts().iter().any(|t| t.0 == tip), "{:?}", w.texts());
}

#[test]
fn a_field_cell_is_the_caller_s() {
    let columns = [
        Column::new("Drive", Kind::Name),
        Column::new("From", Kind::Field(60.0)),
    ];
    let mut w = Panel::new(300.0, Contrast::Normal);
    let mut kept = Kept::default();
    kept.keep(1, || vec![Line::new(["hinge", ""])]);
    let mut asked = Vec::new();
    w.frame(vec![], |ui| {
        Table::new("drives", &columns)
            .fields(&mut |ui, k, c| {
                asked.push((k, c, ui.available_width()));
                ui.add(egui::TextEdit::singleline(&mut "0°".to_owned()));
            })
            .show(ui, &mut kept);
    });
    assert_eq!(asked, [(0, 1, 60.0)]);
}

/// The middle of the node said to be `label`.
fn middle(w: &Panel, role: Role, label: &str) -> Pos2 {
    let b = w.node(role, label).bounds().expect("placed");
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

#[test]
fn a_fold_s_arrow_opens_it_and_its_title_does_nothing() {
    let mut w = Panel::new(300.0, Contrast::Normal);
    let mut inside = 0;
    let mut draw = |ui: &mut Ui| {
        stack(ui, |ui| {
            let top = ui.cursor().top();
            let open = fold(ui, "names", None, ("Stable names", "12"), false, |ui| {
                assert_eq!(ui.cursor().top(), top + ROW, "right under its heading");
            });
            inside = usize::from(open.is_some());
        });
        inside
    };
    w.click(pos2(40.0, ROW / 2.0), |ui| {
        draw(ui);
    });
    w.node(Role::Heading, "Stable names, 12");
    let mut open = 9;
    let at = middle(&w, Role::Button, "Open Stable names");
    w.frame(vec![], |ui| open = draw(ui));
    assert_eq!(open, 0, "its title does nothing");
    w.click(at, |ui| {
        draw(ui);
    });
    w.frame(vec![], |ui| open = draw(ui));
    assert_eq!(open, 1);
    w.node(Role::Button, "Close Stable names");
}

#[test]
fn a_badge_is_filled_and_an_outline_in_high_contrast() {
    let teal = Color32::from_rgb(15, 118, 110);
    let badge = Badge {
        text: "3",
        fill: teal,
        ink: Color32::WHITE,
    };
    for (contrast, filled) in [(Contrast::Normal, true), (Contrast::High, false)] {
        let mut w = Panel::new(300.0, contrast);
        w.frame(vec![], |ui| {
            badged(ui, badge, "dana", "open");
        });
        assert_eq!(w.fills().contains(&teal), filled, "{contrast:?}");
        w.node(Role::Heading, "3 dana, open");
        let t = w.texts();
        assert!(t[0].2.right() < t[1].2.left(), "{t:?}");
    }
}

#[test]
fn a_line_taken_out_is_crossed_out_and_can_be_put_back() {
    let mut lines = steps(3);
    lines[1].struck = true;
    let icons = |k: usize, _: usize| match k {
        0 => Act::Do(Icon::X),
        1 => Act::Do(Icon::ARROW_COUNTER_CLOCKWISE),
        _ => Act::No,
    };
    let name = |k: usize| match k {
        1 => "Put step 2 back".to_owned(),
        k => remove(k),
    };
    let actions = [Action {
        icon: Icon::X,
        name: &name,
        note: "",
    }];
    let mut w = Panel::new(400.0, Contrast::Normal);
    let mut kept = Kept::default();
    kept.keep(1, || lines.clone());
    let mut seen = Vec::new();
    let mut draw = |ui: &mut Ui| {
        let t = Table::new("steps", &STEPS).actions(&actions).acts(&icons);
        seen.extend(t.show(ui, &mut kept).action);
    };
    w.frame(vec![], &mut draw);
    let y = ROW * 2.5 + 0.5;
    let across = |s: &&Shape| matches!(s, Shape::LineSegment { points, .. } if points[0].y == y);
    assert_eq!(w.shapes.iter().filter(across).count(), 3, "every cell");
    let said = |n: &&Node| n.role() == Role::Row && n.label().unwrap().ends_with("taken out");
    assert_eq!(w.nodes.iter().filter(said).count(), 1);
    // The last has no action: none is named, and a click there is none.
    let buttons = |n: &&Node| n.role() == Role::Button;
    assert_eq!(w.nodes.iter().filter(buttons).count(), 2);
    let at = middle(&w, Role::Button, "Put step 2 back");
    w.click(at + vec2(0.0, ROW), &mut draw);
    w.click(at, &mut draw);
    assert_eq!(seen, [(1, 0)]);
}

#[test]
fn what_is_typed_in_a_row_marks_its_name_and_moves_nothing() {
    let p = Look::Drafting.palette(false);
    let columns = [
        Column::new("In", Kind::Text),
        Column::new("Name", Kind::Name),
        Column::new("Written", Kind::Field(80.0)),
    ];
    let mut kept = Kept::default();
    kept.keep(1, || vec![Line::new(["base", "wall", "3 mm"])]);
    let mut w = Panel::new(300.0, Contrast::Normal);
    let mut wide = Vec::new();
    for t in [
        Typed::Same,
        Typed::Changed,
        Typed::Wrong("expected a length".into()),
    ] {
        w.frame(vec![Event::PointerMoved(pos2(60.0, ROW * 1.5))], |ui| {
            Table::new("p", &columns)
                .marks(1)
                .typed(&|_| t.clone())
                .fields(&mut |ui, _, _| {
                    wide.push(ui.max_rect());
                })
                .show(ui, &mut kept);
        });
        let dot = |s: &&Shape| matches!(s, Shape::Circle(c) if c.fill == rgb(p.accent));
        let dots = w.shapes.iter().filter(dot).count();
        assert_eq!(dots, usize::from(t == Typed::Changed), "{t:?}");
        let red = |s: &&Shape| {
            matches!(s, Shape::Text(t)
                if t.galley.job.sections[0].format.color == rgb(p.danger))
        };
        let reds = w.shapes.iter().filter(red).count();
        assert_eq!(reds, usize::from(matches!(t, Typed::Wrong(_))), "{t:?}");
    }
    assert!(wide.windows(2).all(|w| w[0] == w[1]), "{wide:?}");
}

/// The first column and a last action of a table 700 points wide at least.
fn wide<'a>(ui: &mut Ui, kept: &mut Kept<i32>, more: impl Fn(Table<'a>) -> Table<'a>) -> Seen {
    const WIDE: [Column; 3] = [
        Column {
            title: "Part",
            kind: Kind::Text,
        },
        Column {
            title: "Name",
            kind: Kind::Name,
        },
        Column {
            title: "Quantity",
            kind: Kind::Number,
        },
    ];
    more(Table::new("bom", &WIDE).actions(&REMOVE).least(700.0)).show(ui, kept)
}

fn wheel(x: f32) -> Event {
    Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(x, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn a_narrow_wide_table_scrolls_sideways_and_its_first_column_stays() {
    let at = |w: &Panel, t: &str| {
        let all = w.texts();
        let found = all.iter().find(|x| x.0 == t);
        found.unwrap_or_else(|| panic!("no {t} in {all:?}")).2
    };
    let mut kept = Kept::default();
    let lines = || vec![Line::new(["bolt", "Bolt M6 x 20", "16"]); 3];
    let mut seen = Vec::new();
    let mut w = Panel::new(300.0, Contrast::Normal);
    let mut draw = |ui: &mut Ui| {
        kept.keep(1, lines);
        seen.extend(wide(ui, &mut kept, |t| t).action);
    };
    w.frame(vec![Event::PointerMoved(pos2(200.0, ROW * 1.5))], &mut draw);
    w.frame(vec![], &mut draw);
    let (part, name) = (at(&w, "bolt"), at(&w, "Bolt M6 x 20"));
    assert!(at(&w, "Quantity").left() > 300.0);
    let rows = |w: &Panel| {
        let of = |n: &&Node| n.role() == Role::Row;
        (w.nodes.iter().filter(of)).all(|n| n.bounds().unwrap().x1 <= 300.5)
    };
    assert!(rows(&w), "a row is what is in view of it");
    w.frame(vec![wheel(-2000.0)], &mut draw);
    for _ in 0..20 {
        w.frame(vec![], &mut draw);
    }
    assert_eq!(at(&w, "bolt"), part, "it stays");
    assert!(at(&w, "Bolt M6 x 20").left() < name.left() - 300.0);
    assert!(at(&w, "Quantity").right() < 300.0);
    // The last action is in view, and pressed.
    let press = middle(&w, Role::Button, "Remove step 2");
    assert!(press.x < 300.0, "{press:?}");
    w.click(press, &mut draw);
    assert_eq!(seen, [(1, 0)]);
    // A wide panel has no bar, and nothing moves.
    let mut w = Panel::new(800.0, Contrast::Normal);
    let mut kept = Kept::default();
    let mut under = 0.0;
    let mut draw = |ui: &mut Ui| {
        kept.keep(1, lines);
        wide(ui, &mut kept, |t| t);
        under = ui.cursor().top();
    };
    w.frame(vec![Event::PointerMoved(pos2(200.0, ROW * 1.5))], &mut draw);
    let name = at(&w, "Bolt M6 x 20");
    w.frame(vec![wheel(-2000.0)], &mut draw);
    w.frame(vec![], &mut draw);
    assert_eq!(at(&w, "Bolt M6 x 20"), name);
    assert!(under < ROW * 4.0 + 5.0, "no room for a bar: {under}");
}

/// Tab reaches an action out of view, and brings it in.
/// As wide as its texts and no wider; a very long one is shortened until
/// there is room. A cell only read is text among fields.
#[test]
fn a_readable_table_shortens_only_very_long_texts() {
    let long = "a very long description ".repeat(20);
    let columns = [
        Column::new("Part", Kind::Text),
        Column::new("Item", Kind::Field(60.0)),
        Column::new("Description", Kind::Name),
    ];
    let lines = || {
        vec![
            Line::new([Cell::from("bolt"), "1".into(), long.as_str().into()]),
            Line::new([Cell::from("frame"), Cell::from("7").fixed(), "short".into()]),
        ]
    };
    for (width, whole) in [(200.0, false), (4000.0, true)] {
        let mut kept = Kept::default();
        let mut fields = Vec::new();
        let mut w = Panel::new(width, Contrast::Normal);
        w.frame(vec![], |ui| {
            kept.keep(1, lines);
            let mut field = |_: &mut Ui, k: usize, c: usize| fields.push((k, c));
            Table::new("t", &columns)
                .readable()
                .fields(&mut field)
                .show(ui, &mut kept);
        });
        let texts: Vec<String> = w.texts().into_iter().map(|t| t.0).collect();
        for t in ["bolt", "frame", "7"] {
            assert!(texts.iter().any(|x| x == t), "{t} in {texts:?}");
        }
        assert!(fields.iter().all(|f| *f == (0, 1)), "{fields:?}");
        let all = w.texts();
        let room = all.iter().find(|t| t.0 == long).unwrap().2.width();
        assert_eq!(room > 300.0, whole, "{width}: {room}");
    }
}

#[test]
fn the_keyboard_brings_an_action_into_view() {
    let mut kept = Kept::default();
    let mut w = Panel::new(300.0, Contrast::Normal);
    let mut draw = |ui: &mut Ui| {
        kept.keep(1, || vec![Line::new(["bolt", "Bolt M6 x 20", "16"])]);
        wide(ui, &mut kept, |t| t);
    };
    w.frame(vec![], &mut draw);
    let x = |w: &Panel| middle(w, Role::Button, "Remove step 1").x;
    assert!(x(&w) > 300.0);
    w.key(Key::Tab, &mut draw);
    for _ in 0..4 {
        w.frame(vec![], &mut draw);
    }
    assert!(x(&w) < 300.0, "{}", x(&w));
}

#[test]
fn an_action_is_on_or_greyed_with_its_reason() {
    for contrast in [Contrast::Normal, Contrast::High] {
        let p = Look::Drafting.colours(false, contrast);
        let acts = |k: usize, _: usize| match k {
            0 => Act::On(Icon::X),
            1 => Act::Not(Icon::X, "it is checked out in /tmp/other".into()),
            _ => Act::Do(Icon::X),
        };
        let mut kept = Kept::default();
        kept.keep(1, || steps(3));
        let mut seen = Vec::new();
        let mut w = Panel::new(400.0, contrast);
        let mut draw = |ui: &mut Ui| {
            let t = Table::new("steps", &STEPS).actions(&REMOVE).acts(&acts);
            seen.push(t.pick(Some(0)).show(ui, &mut kept));
        };
        w.frame(vec![], &mut draw);
        let state = |label: &str| w.node(Role::Button, label).toggled();
        assert_eq!(state("Remove step 1"), Some(egui::accesskit::Toggled::True));
        assert_ne!(state("Remove step 3"), Some(egui::accesskit::Toggled::True));
        assert!(w.node(Role::Button, "Remove step 2").is_disabled());
        // On the chosen row's own fill it is seen, whatever the contrast.
        let at = middle(&w, Role::Button, "Remove step 1");
        let fill = (w.shapes.iter())
            .filter_map(|s| match s {
                Shape::Rect(r) if r.rect.contains(at) && r.rect.width() < 40.0 => Some(r.fill),
                _ => None,
            })
            .next_back()
            .unwrap();
        let apart = crate::style::contrast(fill, rgb(p.select_bg));
        assert!(apart >= 3.0, "{contrast:?}: {apart}");
        let at = middle(&w, Role::Button, "Remove step 2");
        w.frame(vec![Event::PointerMoved(at)], &mut draw);
        for _ in 0..8 {
            w.frame(vec![], &mut draw);
        }
        let why = "Remove step 2\nit is checked out in /tmp/other";
        assert!(w.texts().iter().any(|t| t.0 == why), "{:?}", w.texts());
        w.click(at, &mut draw);
        assert!(seen.iter().all(|s| s.action.is_none()));
    }
}

#[test]
fn a_compares_lines_have_a_sign_a_colour_and_a_name() {
    let p = Look::Drafting.palette(false);
    let mut lines = steps(4);
    for (k, tone) in [Tone::New, Tone::Changed, Tone::Removed]
        .into_iter()
        .enumerate()
    {
        lines[k].mark = Some((tone, String::new()));
        lines[k].said = Some(format!("p{k}"));
        lines[k].cells[0].tone = tone;
        lines[k].level = k;
    }
    lines[2].struck = true;
    let mut kept = Kept::default();
    kept.keep(1, || lines.clone());
    let mut w = Panel::new(500.0, Contrast::Normal);
    w.frame(vec![], |ui| {
        let t = Table::new("steps", &STEPS).actions(&REMOVE);
        t.signs().show(ui, &mut kept);
    });
    for said in ["p0, new", "p1, changed", "p2, removed"] {
        w.node(Role::Row, said);
    }
    let of = |glyph: Icon| {
        let Icon::Ph(_, c) = glyph else { panic!() };
        (w.shapes.iter())
            .find_map(|s| match s {
                Shape::Text(t) if t.galley.job.text == c.to_string() => {
                    let ink = match t.override_text_color {
                        Some(i) => i,
                        None => t.galley.job.sections[0].format.color,
                    };
                    Some((ink, t.pos.x))
                }
                _ => None,
            })
            .unwrap()
    };
    let signs = [of(Icon::PLUS), of(Icon::PENCIL_SIMPLE), of(Icon::MINUS)];
    assert_eq!(
        signs.map(|s| s.0),
        [rgb(p.ok), rgb(p.warning), rgb(p.danger)]
    );
    assert!(signs.iter().all(|s| (s.1 - signs[0].1).abs() < 0.5));
    // The names start past the signs, one level further in each.
    let names: Vec<f32> = (w.texts().iter())
        .filter(|t| t.0.starts_with("bracket_number"))
        .map(|t| t.2.left())
        .collect();
    assert_eq!(names[3], names[0], "a line with no sign keeps its room");
    assert_eq!([names[1] - names[0], names[2] - names[1]], [14.0, 14.0]);
    // What is gone has nothing to press.
    let buttons = |n: &&Node| n.role() == Role::Button;
    assert_eq!(w.nodes.iter().filter(buttons).count(), 3);
}

#[test]
fn a_double_click_opens_its_row_once() {
    let mut kept = Kept::default();
    kept.keep(1, || steps(3));
    let mut w = Panel::new(400.0, Contrast::Normal);
    let mut opened = Vec::new();
    let mut draw = |ui: &mut Ui| {
        let t = Table::new("steps", &STEPS).pick(None);
        opened.extend(t.show(ui, &mut kept).opened);
    };
    let at = pos2(60.0, ROW * 2.5);
    w.frame(vec![Event::PointerMoved(at)], &mut draw);
    let event = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    // Both clicks inside egui's double-click time.
    w.frame(vec![event(true), event(false)], &mut draw);
    w.frame(vec![event(true), event(false)], &mut draw);
    w.frame(vec![], &mut draw);
    assert_eq!(opened, [1]);
}

/// What is on in a chosen row, and a person's dot on a heading, are seen in
/// every look: in high contrast the row is the accent itself, and an olive
/// or a violet dot was lost on black.
#[test]
fn a_lit_button_and_a_persons_dot_are_seen_in_every_look() {
    use crate::style::{apply, contrast};
    let people = [
        Color32::from_rgb(77, 107, 24),
        Color32::from_rgb(98, 42, 240),
    ];
    for look in [Look::Drafting, Look::Graphite, Look::Studio] {
        for high in [Contrast::Normal, Contrast::High] {
            for theme in [egui::Theme::Light, egui::Theme::Dark] {
                let ctx = egui::Context::default();
                apply(&ctx, look, high);
                ctx.set_theme(theme);
                let mut seen = Vec::new();
                let mut dots = Vec::new();
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let (fill, ink) = table::lit(ui);
                    let row = rgb(palette(ui).select_bg);
                    seen = vec![contrast(fill, row), contrast(ink, fill)];
                    let strip = rgb(palette(ui).strip);
                    dots = (people.iter())
                        .map(|c| contrast(held(*c, strip, ON_BACKGROUND), strip))
                        .collect();
                });
                out.textures_delta.clear();
                let at = format!("{look:?} {high:?} {theme:?}");
                assert!(seen[0] >= 1.5 && seen[1] >= 3.0, "{at}: {seen:?}");
                assert!(dots.iter().all(|d| *d >= 3.0), "{at}: {dots:?}");
            }
        }
    }
}

mod path {
    use super::super::path::{Before, Chosen, HEIGHT, Here, Notice, Path, Step, show};
    use super::*;

    const VIOLET: Color32 = Color32::from_rgb(98, 42, 240);

    fn go(name: &str) -> Step<'_> {
        Step::Go {
            icon: Some(Icon::PACKAGE),
            name,
        }
    }

    fn told(back: Option<&str>) -> Option<Notice<'_>> {
        Some(Notice {
            colour: VIOLET,
            who: "agent",
            did: "opened this",
            back,
        })
    }

    /// `bezel`, four steps down, opened by an agent.
    const DEEP: [&str; 4] = ["lamp", "arm", "joint", "head"];

    fn bezel<'a>(steps: &'a [Step<'a>]) -> Path<'a> {
        Path {
            steps,
            here: Here {
                icon: Some(Icon::PACKAGE),
                name: "bezel",
                note: "",
            },
            back: Some("lamp"),
            recent: &[
                Before {
                    icon: None,
                    name: "shade",
                    note: "in head",
                },
                Before {
                    icon: None,
                    name: "tube",
                    note: "",
                },
            ],
            notice: told(Some("lamp")),
            ..Path::default()
        }
    }

    /// A strip `width` wide after a frame, with what it drew as text.
    fn drawn(width: f32, path: &Path) -> (Panel, Vec<(String, bool)>) {
        let mut w = Panel::new(width, Contrast::Normal);
        w.frame(vec![], |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let top = ui.cursor().top();
            show(ui, path);
            assert_eq!(ui.cursor().top(), top + HEIGHT, "what follows is under it");
        });
        let texts = w.texts();
        for (t, _, r) in &texts {
            assert!(
                r.left() >= 0.0 && r.right() <= width && r.bottom() <= HEIGHT,
                "{t} at {r:?} in {width}"
            );
        }
        // egui lays out the empty text of a button drawn here.
        let mut across: Vec<_> = texts.into_iter().filter(|t| !t.0.is_empty()).collect();
        across.sort_by(|a, b| a.2.left().total_cmp(&b.2.left()));
        for k in across.windows(2) {
            assert!(k[0].2.right() <= k[1].2.left() + 0.5, "{k:?} overlap");
        }
        // Icons are letters of their own font.
        let texts = (across.into_iter())
            .filter(|(t, ..)| t.is_ascii() || t == "…")
            .map(|(t, short, _)| (t, short))
            .collect();
        (w, texts)
    }

    fn said(texts: &[(String, bool)]) -> Vec<&str> {
        texts.iter().map(|(t, _)| t.as_str()).collect()
    }

    #[test]
    fn a_narrow_path_keeps_its_ends_and_its_buttons() {
        let steps = DEEP.map(go);
        let path = bezel(&steps);
        let (_, wide) = drawn(1040.0, &path);
        let all = ["lamp", "arm", "joint", "head", "bezel"];
        let notice = ["agent opened this", "Back to lamp"];
        assert_eq!(said(&wide), [&all[..], &notice[..]].concat());
        // The words go first, then the middle folds.
        let (_, half) = drawn(500.0, &path);
        assert_eq!(said(&half), ["lamp", "…", "head", "bezel", "agent", "Back"]);
        // With no notice, the ends show where there is hardly any room.
        let quiet = Path {
            notice: None,
            ..path
        };
        let (w, least) = drawn(340.0, &quiet);
        assert_eq!((least.len(), &*least[1].0), (4, "…"), "{least:?}");
        for name in ["Open lamp", "More steps", "Open head"] {
            w.node(Role::Button, name);
        }
        // With one, they are all in the list, and Back is the strip's.
        let (w, least) = drawn(280.0, &path);
        assert_eq!(said(&least), ["…", "bezel"]);
        for name in [
            "Back to lamp",
            "Recent",
            "Whole project",
            "More steps",
            "Close the notice",
        ] {
            w.node(Role::Button, name);
        }
        w.node(Role::Heading, "bezel");
        // What is open is named whole however little of it shows.
        let long = "a-very-long-part-name-that-has-no-room-here-at-all";
        let mut path = path;
        path.here.name = long;
        let (w, t) = drawn(500.0, &path);
        assert!(t.iter().any(|(t, short)| t == long && *short), "{t:?}");
        w.node(Role::Heading, long);
    }

    #[test]
    fn each_control_says_what_was_pressed() {
        let ways = ["arm", "socket"];
        let steps = [
            go("lamp"),
            Step::Pick {
                label: "used in 2 places",
                from: &ways,
            },
            go("head"),
        ];
        let path = bezel(&steps);
        let mut w = Panel::new(1040.0, Contrast::Normal);
        let press = |w: &mut Panel, role: Role, name: &str| {
            w.frame(vec![], |ui| {
                show(ui, &path);
            });
            let at = middle(w, role, name);
            let mut chosen = None;
            w.click(at, |ui| chosen = show(ui, &path).or(chosen));
            // A list opens on the next frame, and is laid out on one more.
            for _ in 0..2 {
                w.frame(vec![], |ui| {
                    show(ui, &path);
                });
            }
            chosen
        };
        let button = Role::Button;
        assert_eq!(press(&mut w, button, "Recent"), None);
        let shade = (w.nodes.iter())
            .filter_map(|n| n.label())
            .find(|l| l.starts_with("shade"))
            .expect("in the list")
            .to_owned();
        assert_eq!(press(&mut w, button, &shade), Some(Chosen::Recent(0)));
        assert_eq!(press(&mut w, button, "used in 2 places"), None);
        assert_eq!(press(&mut w, button, "socket"), Some(Chosen::Pick(1, 1)));
        assert_eq!(press(&mut w, button, "Whole project"), Some(Chosen::Whole));
        assert_eq!(press(&mut w, button, "Open lamp"), Some(Chosen::Step(0)));
        assert_eq!(press(&mut w, button, "Open head"), Some(Chosen::Step(2)));
        let close = press(&mut w, button, "Close the notice");
        assert_eq!(close, Some(Chosen::NoticeClose));
        // Back is at the left; the notice has one of its own.
        let backs: Vec<Pos2> = (w.nodes.iter())
            .filter(|n| n.label() == Some("Back to lamp"))
            .map(|n| n.bounds().expect("placed"))
            .map(|b| pos2((b.x0 + 4.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
            .collect();
        let mut got = Vec::new();
        for at in backs {
            w.click(at, |ui| got.extend(show(ui, &path)));
        }
        got.sort_by_key(|c| *c == Chosen::NoticeBack);
        assert_eq!(got, [Chosen::Back, Chosen::NoticeBack]);
    }

    #[test]
    fn a_step_is_pressed_from_the_keyboard() {
        let steps = [go("lamp")];
        let path = Path {
            back: None,
            recent: &[],
            whole: true,
            notice: None,
            ..bezel(&steps)
        };
        let mut w = Panel::new(600.0, Contrast::Normal);
        let mut chosen = None;
        for key in [Key::Tab, Key::Enter] {
            w.key(key, |ui| chosen = show(ui, &path).or(chosen));
        }
        assert_eq!(chosen, Some(Chosen::Step(0)), "the rest is greyed");
        w.node(Role::Button, "Back");
        w.node(Role::Button, "Whole project");
    }

    #[test]
    fn a_strip_that_waits_does_nothing_but_close_its_notice() {
        let steps = DEEP.map(go);
        let mut path = bezel(&steps);
        path.refused = Some("Finish the markup first");
        let mut w = Panel::new(1040.0, Contrast::Normal);
        w.frame(vec![], |ui| {
            show(ui, &path);
        });
        for (name, want) in [
            ("Open lamp", None),
            ("Whole project", None),
            ("Back to lamp", None),
            ("Close the notice", Some(Chosen::NoticeClose)),
        ] {
            let at = middle(&w, Role::Button, name);
            let mut got = None;
            w.click(at, |ui| got = show(ui, &path).or(got));
            assert_eq!(got, want, "{name}");
        }
        assert!(w.node(Role::Button, "Open lamp").is_disabled());
    }

    #[test]
    fn a_note_is_said_with_the_name() {
        let path = Path {
            here: Here {
                name: "old-shade",
                note: "not used anywhere",
                icon: None,
            },
            ..Path::default()
        };
        let (w, t) = drawn(500.0, &path);
        assert_eq!(said(&t), ["old-shade", "not used anywhere"]);
        w.node(Role::Heading, "old-shade, not used anywhere");
    }

    /// Its words and the notice's dot are seen in every look, with the
    /// notice's fill under them and, in high contrast, without.
    #[test]
    fn the_strip_is_read_in_every_look() {
        use crate::style::{apply, contrast};
        let steps = [go("lamp")];
        let path = bezel(&steps);
        for look in [Look::Drafting, Look::Graphite, Look::Studio] {
            for high in [Contrast::Normal, Contrast::High] {
                for theme in [egui::Theme::Light, egui::Theme::Dark] {
                    let mut w = Panel::new(1040.0, high);
                    apply(&w.ctx, look, high);
                    w.ctx.set_theme(theme);
                    let mut p = None;
                    w.frame(vec![], |ui| {
                        p = Some(palette(ui));
                        show(ui, &path);
                    });
                    let p = p.unwrap();
                    let at = format!("{look:?} {high:?} {theme:?}");
                    let fill = rgb(if high == Contrast::High {
                        p.app
                    } else {
                        p.strip
                    });
                    assert!(w.fills().contains(&fill), "{at}");
                    let ink = |text: &str| {
                        (w.shapes.iter())
                            .find_map(|s| match s {
                                Shape::Text(t) if t.galley.job.text == text => {
                                    Some(t.galley.job.sections[0].format.color)
                                }
                                _ => None,
                            })
                            .unwrap_or_else(|| panic!("{at}: no {text}"))
                    };
                    for text in ["bezel", "agent opened this"] {
                        let c = contrast(ink(text), fill);
                        assert!(c >= 4.5, "{at}: {text} {c}");
                    }
                    let dot = (w.shapes.iter())
                        .find_map(|s| match s {
                            Shape::Circle(c) => Some(c.fill),
                            _ => None,
                        })
                        .expect("the dot");
                    assert!(contrast(dot, fill) >= 3.0, "{at}");
                }
            }
        }
    }
}
