//! Icons (design 199, Fonts and icons): Phosphor Regular's glyphs by code
//! point, and the products' own ([`glyphs`], from
//! `design/app/glyphs.js`), drawn alike at any size and tinted by state. An icon never stands
//! alone: [`button`] gives every icon button its command's title as its
//! accesskit name and tooltip.

use crate::style::{Palette, rgb};
use egui::{Color32, FontFamily, FontId, Pos2, Rect, Vec2};

/// Every icon the window draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    /// A Phosphor Regular glyph: its name and code point.
    Ph(&'static str, char),
    /// One of the products' own.
    Glyph(glyphs::Glyph),
}

macro_rules! phosphor {
    ($($konst:ident = $name:literal $cp:literal,)*) => {
        impl Icon {
            $(pub const $konst: Icon = Icon::Ph($name, $cp);)*
            /// Every Phosphor icon the window uses.
            pub const PHOSPHOR: &'static [Icon] = &[$(Icon::$konst,)*];
        }
    };
}

// Code points from Phosphor 2.1.2's style sheet (design/app/vendor).
phosphor! {
    CUBE = "cube" '\u{e1da}',
    LINK_SIMPLE = "link-simple" '\u{e2e6}',
    // The Markup bar (design 423).
    ARROW_UP_RIGHT = "arrow-up-right" '\u{e092}',
    CIRCLE = "circle" '\u{e18a}',
    RECTANGLE = "rectangle" '\u{e3f0}',
    PEN_NIB = "pen-nib" '\u{e3ac}',
    PAINT_BRUSH = "paint-brush" '\u{e6f0}',
    TEXT_T = "text-t" '\u{e48a}',
    PAPER_PLANE_TILT = "paper-plane-tilt" '\u{e398}',
    FLIP_HORIZONTAL = "flip-horizontal" '\u{ed6a}',
    FILE_LOCK = "file-lock" '\u{e95c}',
    ARROW_COUNTER_CLOCKWISE = "arrow-counter-clockwise" '\u{e038}',
    ARROWS_LEFT_RIGHT = "arrows-left-right" '\u{e0a0}',
    X_CIRCLE = "x-circle" '\u{e4f8}',
    WARNING = "warning" '\u{e4e0}',
    ARROWS_CLOCKWISE = "arrows-clockwise" '\u{e094}',
    EYE = "eye" '\u{e220}',
    EYE_SLASH = "eye-slash" '\u{e224}',
    ARROW_ELBOW_DOWN_RIGHT = "arrow-elbow-down-right" '\u{e046}',
    PUSH_PIN = "push-pin" '\u{e3e2}',
    WARNING_CIRCLE = "warning-circle" '\u{e4e2}',
    GIT_MERGE = "git-merge" '\u{e280}',
    GIT_BRANCH = "git-branch" '\u{e278}',
    SEAL_CHECK = "seal-check" '\u{e606}',
    SEAL_WARNING = "seal-warning" '\u{e60c}',
    SEAL_QUESTION = "seal-question" '\u{e608}',
    PROHIBIT = "prohibit" '\u{e3de}',
    PLUS_CIRCLE = "plus-circle" '\u{e3d6}',
    NOTE_PENCIL = "note-pencil" '\u{e34c}',
    CHAT_CIRCLE_TEXT = "chat-circle-text" '\u{e16e}',
    PENCIL_SIMPLE = "pencil-simple" '\u{e3b4}',
    ARROWS_DOWN_UP = "arrows-down-up" '\u{e098}',
    MINUS_CIRCLE = "minus-circle" '\u{e32c}',
    ARROW_U_UP_LEFT = "arrow-u-up-left" '\u{e08a}',
    ARROW_U_UP_RIGHT = "arrow-u-up-right" '\u{e08c}',
    ARROWS_OUT = "arrows-out" '\u{e0a2}',
    SELECTION = "selection" '\u{e69a}',
    GIT_DIFF = "git-diff" '\u{e27c}',
    INTERSECT_SQUARE = "intersect-square" '\u{e87a}',
    COMMAND = "command" '\u{e1c4}',
    MAGNIFYING_GLASS = "magnifying-glass" '\u{e30c}',
    MAGNIFYING_GLASS_PLUS = "magnifying-glass-plus" '\u{e310}',
    MAGNIFYING_GLASS_MINUS = "magnifying-glass-minus" '\u{e30e}',
    CARET_DOWN = "caret-down" '\u{e136}',
    CARET_RIGHT = "caret-right" '\u{e13a}',
    X = "x" '\u{e4f6}',
    CHECK_CIRCLE = "check-circle" '\u{e184}',
    PLUGS_CONNECTED = "plugs-connected" '\u{eb5a}',
    COPY = "copy" '\u{e1ca}',
    TREE_STRUCTURE = "tree-structure" '\u{e67c}',
    SLIDERS_HORIZONTAL = "sliders-horizontal" '\u{e434}',
    LIST_MAGNIFYING_GLASS = "list-magnifying-glass" '\u{ebe0}',
    LIST_BULLETS = "list-bullets" '\u{e2f2}',
    CLOCK_COUNTER_CLOCKWISE = "clock-counter-clockwise" '\u{e1a0}',
    KEYBOARD = "keyboard" '\u{e2d8}',
    INFO = "info" '\u{e2ce}',
    FOLDER_OPEN = "folder-open" '\u{e256}',
    FOLDER_SIMPLE_PLUS = "folder-simple-plus" '\u{e25e}',
    RULER = "ruler" '\u{e6b8}',
    SCALES = "scales" '\u{e750}',
    PALETTE = "palette" '\u{e6c8}',
    ROBOT = "robot" '\u{e762}',
    USER = "user" '\u{e4c2}',
    SPINNER_GAP = "spinner-gap" '\u{e66c}',
    CLOCK = "clock" '\u{e19a}',
    TERMINAL_WINDOW = "terminal-window" '\u{eae8}',
    PLUGS = "plugs" '\u{eb56}',
    GEAR = "gear" '\u{e270}',
    STETHOSCOPE = "stethoscope" '\u{e7ea}',
    FUNCTION = "function" '\u{ebe4}',
    PACKAGE = "package" '\u{e390}',
    PLUS_SQUARE = "plus-square" '\u{ed4a}',
    QUESTION = "question" '\u{e3e8}',
    EXPORT = "export" '\u{eaf0}',
    TABLE = "table" '\u{e476}',
    LAYOUT = "layout" '\u{e6d6}',
    SIGN_OUT = "sign-out" '\u{e42a}',
    ARROWS_OUT_CARDINAL = "arrows-out-cardinal" '\u{e0a4}',
    SQUARE = "square" '\u{e45e}',
    LINE_SEGMENT = "line-segment" '\u{e6d2}',
    DOT_OUTLINE = "dot-outline" '\u{ece0}',
    SQUARE_SPLIT_HORIZONTAL = "square-split-horizontal" '\u{e870}',
    // Inserts and deletes (design 521).
    ARROW_SQUARE_IN = "arrow-square-in" '\u{e5dc}',
    TRASH = "trash" '\u{e4a6}',
    FILES = "files" '\u{e710}',
    // A panel's rows (ryucad 59.D): write one, use one, open it elsewhere.
    CHECK = "check" '\u{e182}',
    ARROW_FAT_LINE_UP = "arrow-fat-line-up" '\u{e522}',
    MINUS = "minus" '\u{e32a}',
    PLUS = "plus" '\u{e3d4}',
    ARROW_SQUARE_OUT = "arrow-square-out" '\u{e5de}',
    // The path over the model (ryucad 60.A).
    ARROW_LEFT = "arrow-left" '\u{e058}',
    HOUSE = "house" '\u{e2c2}',
}

impl Icon {
    pub const PART: Icon = Icon::Glyph(glyphs::Glyph::Part);
    pub const SOLID: Icon = Icon::Glyph(glyphs::Glyph::Solid);
    pub const SKETCH: Icon = Icon::Glyph(glyphs::Glyph::Sketch);
    pub const SECTION: Icon = Icon::Glyph(glyphs::Glyph::Section);
    pub const EXPLODE: Icon = Icon::Glyph(glyphs::Glyph::Explode);
    pub const MEASURE: Icon = Icon::Glyph(glyphs::Glyph::Measure);
    pub const MARKUP: Icon = Icon::Glyph(glyphs::Glyph::Markup);
    pub const DRAWING: Icon = Icon::Glyph(glyphs::Glyph::Drawing);
    pub const CONE: Icon = Icon::Glyph(glyphs::Glyph::Cone);
    pub const TORUS: Icon = Icon::Glyph(glyphs::Glyph::Torus);
    pub const EXTRUDE: Icon = Icon::Glyph(glyphs::Glyph::Extrude);
    pub const EXTRUDE_CUT: Icon = Icon::Glyph(glyphs::Glyph::ExtrudeCut);
    pub const REVOLVE: Icon = Icon::Glyph(glyphs::Glyph::Revolve);
    pub const REVOLVE_CUT: Icon = Icon::Glyph(glyphs::Glyph::RevolveCut);
    pub const FILLET: Icon = Icon::Glyph(glyphs::Glyph::Fillet);
    pub const CHAMFER: Icon = Icon::Glyph(glyphs::Glyph::Chamfer);
    pub const HOLE: Icon = Icon::Glyph(glyphs::Glyph::Hole);
    pub const PATTERN_LINEAR: Icon = Icon::Glyph(glyphs::Glyph::PatternLinear);
    pub const PATTERN_CIRCULAR: Icon = Icon::Glyph(glyphs::Glyph::PatternCircular);
    pub const ASSEMBLY: Icon = Icon::Glyph(glyphs::Glyph::Assembly);
    pub const MATE_CYLINDRICAL: Icon = Icon::Glyph(glyphs::Glyph::MateCylindrical);
    pub const MATE_PLANAR: Icon = Icon::Glyph(glyphs::Glyph::MatePlanar);
    pub const MATE_BALL: Icon = Icon::Glyph(glyphs::Glyph::MateBall);

    /// The icon's name: Phosphor's, or the glyph's in `glyphs.js`.
    pub fn name(self) -> &'static str {
        match self {
            Icon::Ph(name, _) => name,
            Icon::Glyph(g) => g.name(),
        }
    }

    /// Every icon by name, for tests and the icon sheet.
    pub fn all() -> impl Iterator<Item = Icon> {
        Icon::PHOSPHOR
            .iter()
            .copied()
            .chain(glyphs::Glyph::ALL.iter().map(|g| Icon::Glyph(*g)))
    }
}

/// How an icon is drawn. A plain colour is [`Ink::Colour`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// In the icon's own colours, the look's; one with none of its own
    /// (Phosphor's), and any in high contrast, in this one.
    Colour(Color32),
    /// An outline in this one: what is off, hidden, used up or failed.
    Flat(Color32),
}

impl From<Color32> for Ink {
    fn from(c: Color32) -> Ink {
        Ink::Colour(c)
    }
}

/// Paints `icon` filling the square `rect`.
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, p: &Palette, ink: impl Into<Ink>) {
    let ink = ink.into();
    let (Ink::Colour(colour) | Ink::Flat(colour)) = ink;
    match icon {
        Icon::Ph(_, cp) => {
            let font = FontId::new(rect.height(), FontFamily::Name(crate::fonts::ICONS.into()));
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, cp, font, colour);
        }
        Icon::Glyph(g) => glyphs::paint(painter, rect, g, p, ink),
    }
}

/// An icon `size` points square, as a label.
pub fn show(ui: &mut egui::Ui, icon: Icon, size: f32, ink: impl Into<Ink>) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        paint(ui.painter(), rect, icon, &crate::style::palette(ui), ink);
    }
    r
}

/// The room an icon [`button`] of `size` points takes: its icon and frame.
pub fn button_size(size: f32) -> Vec2 {
    Vec2::splat(size) + 2.0 * BUTTON_PAD
}

/// The frame round an icon [`button`]'s icon.
const BUTTON_PAD: Vec2 = Vec2::new(4.0, 3.0);

/// An icon button: `size` points of icon in a frame, named `title` for
/// screen readers and the window tests, with `title` (and its keys) as
/// its tooltip; `on` draws it chosen. Disabled, it says `reason` on hover.
pub fn button(
    ui: &mut egui::Ui,
    icon: Icon,
    size: f32,
    title: &str,
    tip: &str,
    on: bool,
    enabled: Result<(), &str>,
) -> egui::Response {
    let pad = BUTTON_PAD;
    let (rect, r) = ui.allocate_exact_size(
        button_size(size),
        if enabled.is_ok() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let ok = enabled.is_ok();
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ok, on, title));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let (fill, ink) = if on {
            let c = v.selection.stroke.color;
            // On and disabled: an outline, readable on the fill.
            (
                v.selection.bg_fill,
                if ok { Ink::Colour(c) } else { Ink::Flat(c) },
            )
        } else if !ok {
            (Color32::TRANSPARENT, Ink::Flat(v.weak_text_color()))
        } else if r.hovered() {
            (v.widgets.hovered.bg_fill, v.text_color().into())
        } else {
            // The palette's `tool`: what a button is drawn in.
            (Color32::TRANSPARENT, v.hyperlink_color.into())
        };
        ui.painter()
            .rect_filled(rect, v.widgets.inactive.corner_radius, fill);
        paint(
            ui.painter(),
            rect.shrink2(pad),
            icon,
            &crate::style::palette(ui),
            ink,
        );
    }
    match enabled {
        Ok(()) => r.on_hover_text(tip),
        // Greyed by its look alone, so egui holds it enabled unless its
        // panel isn't.
        Err(why) => {
            let why = format!("{tip}\n{why}");
            r.on_hover_text(&why).on_disabled_hover_text(why)
        }
    }
}

pub mod glyphs {
    //! The ryu products' own icons on Phosphor's 256-unit grid with its
    //! 16-unit stroke, round caps and joins. `design/app/glyphs.js` is
    //! their source; `node design/app/glyphs-export.mjs` writes it as
    //! `glyphs.txt`, whose format that script gives, and this reads it.

    use super::*;
    use crate::style::IconColours;
    use std::sync::OnceLock;

    const FILE: &str = include_str!("glyphs.txt");

    macro_rules! glyphs {
        ($($glyph:ident = $name:literal,)*) => {
            /// One drawing, in the file's order.
            #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
            pub enum Glyph { $($glyph,)* }

            impl Glyph {
                pub const ALL: &'static [Glyph] = &[$(Glyph::$glyph,)*];

                /// The glyph's name in `glyphs.js`.
                pub fn name(self) -> &'static str {
                    match self { $(Glyph::$glyph => $name,)* }
                }
            }
        };
    }

    glyphs! {
        Cone = "cone",
        Torus = "torus",
        Extrude = "extrude",
        ExtrudeCut = "extrude-cut",
        Revolve = "revolve",
        RevolveCut = "revolve-cut",
        Fillet = "fillet",
        Chamfer = "chamfer",
        Hole = "hole",
        PatternLinear = "pattern-linear",
        PatternCircular = "pattern-circular",
        Assembly = "assembly",
        MateCylindrical = "mate-cylindrical",
        MatePlanar = "mate-planar",
        MateBall = "mate-ball",
        DatumPlane = "datum-plane",
        DatumAxis = "datum-axis",
        DatumPoint = "datum-point",
        Path = "path",
        Sweep = "sweep",
        Loft = "loft",
        Shell = "shell",
        Offset = "offset",
        MirrorBody = "mirror-body",
        Split = "split",
        BaseFlange = "base-flange",
        EdgeFlange = "edge-flange",
        Unfold = "unfold",
        Refold = "refold",
        Form = "form",
        Sheet = "sheet",
        Planar = "planar-face",
        Fill = "fill",
        Extract = "extract",
        Sew = "sew",
        Thicken = "thicken",
        Draft = "draft",
        MoveFace = "move-face",
        ReplaceFace = "replace-face",
        Drawing = "drawing",
        DeleteFace = "delete-face",
        DeleteBlend = "delete-blend",
        ResizeBlend = "resize-blend",
        UnderDefined = "under-defined",
        Part = "part",
        Solid = "solid",
        Box = "box",
        Cylinder = "cylinder",
        Sphere = "sphere",
        Sketch = "sketch",
        Unite = "unite",
        Subtract = "subtract",
        Intersect = "intersect",
        Import = "import",
        CoordinateSystem = "coordinate-system",
        Mates = "mates",
        MateFastened = "mate-fastened",
        MateRevolute = "mate-revolute",
        MateSlider = "mate-slider",
        Section = "section",
        Explode = "explode",
        Measure = "measure",
        Markup = "markup",
        Xray = "xray",
        SchematicSheet = "schematic-sheet",
        Board = "board",
        Board3d = "board-3d",
        Document = "document",
        SchematicComponent = "schematic-component",
        Footprint = "footprint",
        Net = "net",
        Track = "track",
    }

    /// Light, middle, dark, or a line's.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Tone {
        Light,
        Middle,
        Dark,
        Line,
    }

    /// What colours a fill or a stroke: the look's.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Shade {
        /// The one colour the glyph is given (it has none of its own).
        Given,
        /// The look's first colour: a part, or what a feature makes.
        First(Tone),
        /// Its second: what a feature works from, and tools.
        Second(Tone),
        /// The second's pale shades: the body a feature changes.
        Pale(Tone),
        Paper,
        Accent,
        Text,
    }

    impl Shade {
        fn read(s: &str) -> Shade {
            match s {
                "-" => Shade::Given,
                "o" => Shade::First(Tone::Line),
                "ol" => Shade::First(Tone::Light),
                "om" => Shade::First(Tone::Middle),
                "od" => Shade::First(Tone::Dark),
                "b" => Shade::Second(Tone::Line),
                "bl" => Shade::Second(Tone::Light),
                "bm" => Shade::Second(Tone::Middle),
                "bd" => Shade::Second(Tone::Dark),
                "pl" => Shade::Pale(Tone::Light),
                "pm" => Shade::Pale(Tone::Middle),
                "pd" => Shade::Pale(Tone::Dark),
                "paper" => Shade::Paper,
                "accent" => Shade::Accent,
                "text" => Shade::Text,
                _ => panic!("glyphs.txt: no shade {s}"),
            }
        }
    }

    /// One stroke, in grid units (y down, as the screen).
    #[derive(Clone, Debug, PartialEq)]
    pub enum Stroke {
        /// A polyline and its width.
        Line(Vec<[f32; 2]>, f32),
        /// An ellipse `(cx, cy, rx, ry)`, stroked at a width or filled.
        Ellipse([f32; 4], f32, bool),
        /// An arc of an ellipse `(cx, cy, rx, ry)` from `from` to `to`
        /// degrees, clockwise from +x as the screen has it.
        Arc([f32; 4], f32, f32, f32),
    }

    /// A glyph's fills, from the back, each a convex polygon, and the
    /// strokes over them.
    #[derive(Debug, Default)]
    pub struct Drawing {
        pub fills: Vec<(Shade, Vec<[f32; 2]>)>,
        pub strokes: Vec<(Shade, Stroke)>,
    }

    /// The file's drawings with their names, in its order.
    fn read(file: &str) -> Vec<(&str, Drawing)> {
        let mut out: Vec<(&str, Drawing)> = Vec::new();
        for l in file.lines().skip(1) {
            let mut words = l.split_whitespace();
            let mut word = || words.next().expect("glyphs.txt: a short line");
            let kind = word();
            if kind == "glyph" {
                out.push((word(), Drawing::default()));
                continue;
            }
            let shade = Shade::read(word());
            let num = |s: &str| -> f32 { s.parse().expect("glyphs.txt: a number") };
            let width = match kind {
                "line" | "ring" | "arc" => num(word()),
                _ => 0.0,
            };
            let d = &mut out.last_mut().expect("glyphs.txt: a glyph first").1;
            if matches!(kind, "fill" | "line") {
                let points = words
                    .map(|p| {
                        let (x, y) = p.split_once(',').expect("glyphs.txt: a point");
                        [num(x), num(y)]
                    })
                    .collect();
                match kind {
                    "fill" => d.fills.push((shade, points)),
                    _ => d.strokes.push((shade, Stroke::Line(points, width))),
                }
                continue;
            }
            let e = [num(word()), num(word()), num(word()), num(word())];
            let stroke = match kind {
                "ring" => Stroke::Ellipse(e, width, false),
                "disc" => Stroke::Ellipse(e, width, true),
                "arc" => Stroke::Arc(e, num(word()), num(word()), width),
                _ => panic!("glyphs.txt: no shape {kind}"),
            };
            d.strokes.push((shade, stroke));
        }
        out
    }

    /// A glyph's drawing.
    pub fn drawing(g: Glyph) -> &'static Drawing {
        static ALL: OnceLock<Vec<Drawing>> = OnceLock::new();
        &ALL.get_or_init(|| read(FILE).into_iter().map(|(_, d)| d).collect())[g as usize]
    }

    fn arc_point(e: [f32; 4], deg: f32) -> [f32; 2] {
        let t = deg.to_radians();
        [e[0] + e[2] * t.cos(), e[1] + e[3] * t.sin()]
    }

    /// The points a stroke passes through, arcs and ellipses every 5°.
    pub fn points(s: &Stroke) -> Vec<[f32; 2]> {
        match s {
            Stroke::Line(p, _) => p.clone(),
            Stroke::Ellipse(e, _, _) => (0..=72).map(|i| arc_point(*e, i as f32 * 5.0)).collect(),
            Stroke::Arc(e, from, to, _) => {
                let n = ((to - from) / 5.0).ceil().max(1.0) as usize;
                (0..=n)
                    .map(|i| arc_point(*e, from + (to - from) * i as f32 / n as f32))
                    .collect()
            }
        }
    }

    fn width(s: &Stroke) -> f32 {
        match s {
            Stroke::Line(_, w) | Stroke::Ellipse(_, w, _) | Stroke::Arc(_, _, _, w) => *w,
        }
    }

    /// A shade in a look's colours; `None` for the one a glyph is given.
    fn shade(s: Shade, p: &Palette, icon: &IconColours) -> Option<Color32> {
        Some(rgb(match s {
            Shade::Given => return None,
            Shade::First(t) => icon.first[t as usize],
            Shade::Second(t) => icon.second[t as usize],
            Shade::Pale(t) => icon.pale[t as usize],
            Shade::Paper => icon.paper,
            Shade::Accent => p.accent,
            Shade::Text => p.text,
        }))
    }

    /// Paints `g` filling the square `rect`: its fills, then each stroke
    /// a path with round caps and joins (a dot at every point), at
    /// Phosphor's weight scaled, a little lighter over fills.
    pub fn paint(painter: &egui::Painter, rect: Rect, g: Glyph, p: &Palette, ink: Ink) {
        let k = rect.width() / 256.0;
        let at = |p: [f32; 2]| Pos2::new(rect.left() + p[0] * k, rect.top() + p[1] * k);
        let d = drawing(g);
        let (colour, own) = match ink {
            Ink::Colour(c) => (c, p.icon),
            Ink::Flat(c) => (c, None),
        };
        let of = |s: Shade| own.and_then(|i| shade(s, p, &i));
        // One mesh: drawn apart, two pieces of a colour show a faint line
        // where they meet.
        let mut fills = egui::Mesh::default();
        for (s, piece) in &d.fills {
            let Some(c) = of(*s) else { continue };
            let first = fills.vertices.len() as u32;
            for q in piece {
                fills.colored_vertex(at(*q), c);
            }
            for i in 2..piece.len() as u32 {
                fills.add_triangle(first, first + i - 1, first + i);
            }
        }
        if !fills.is_empty() {
            painter.add(egui::Shape::mesh(fills));
        }
        for (shade, s) in &d.strokes {
            let own = of(*shade);
            let colour = own.unwrap_or(colour);
            let pts: Vec<Pos2> = points(s).into_iter().map(at).collect();
            let w = (width(s) * k * if own.is_some() { 0.8 } else { 1.0 }).max(1.0);
            if let Stroke::Ellipse(_, _, true) = s {
                painter.add(egui::Shape::convex_polygon(pts, colour, egui::Stroke::NONE));
                continue;
            }
            painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(w, colour)));
            if w > 1.5 {
                for p in pts {
                    painter.circle_filled(p, w / 2.0, colour);
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// `glyphs.txt` is `glyphs.js` as it is now: its first line is
        /// the source's hash (FNV-1a, carriage returns left out).
        #[test]
        fn the_file_is_glyphs_js_s() {
            let js = include_str!("../../../design/app/glyphs.js");
            let hash = js
                .bytes()
                .filter(|b| *b != b'\r')
                .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                    (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
                });
            assert_eq!(
                FILE.lines().next().unwrap(),
                format!("glyphs.js {hash:016x}"),
                "glyphs.js changed: run `node design/app/glyphs-export.mjs`"
            );
        }

        /// The names are the file's, in its order, which `drawing` counts
        /// on.
        #[test]
        fn every_glyph_of_the_file_has_its_name_here() {
            let named: Vec<&str> = read(FILE).iter().map(|(n, _)| *n).collect();
            let ours: Vec<&str> = Glyph::ALL.iter().map(|g| g.name()).collect();
            assert_eq!(named, ours);
        }

        /// Every point plus half its stroke is inside 0..256, and every
        /// fill is inside it and convex.
        #[test]
        fn glyphs_stay_inside_phosphor_s_grid() {
            let inside = |[x, y]: [f32; 2], half: f32| {
                [x, y]
                    .iter()
                    .all(|v| (half - 0.01..=256.01 - half).contains(v))
            };
            for g in Glyph::ALL {
                let d = drawing(*g);
                assert!(!d.strokes.is_empty(), "{}", g.name());
                for (_, s) in &d.strokes {
                    for p in points(s) {
                        assert!(inside(p, width(s) / 2.0), "{} {p:?}", g.name());
                    }
                }
                for (_, f) in &d.fills {
                    assert!(f.iter().all(|p| inside(*p, 0.0)), "{}", g.name());
                    let turns: Vec<f32> = (0..f.len())
                        .map(|i| {
                            let [a, b, c] = [0, 1, 2].map(|k| f[(i + k) % f.len()]);
                            (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
                        })
                        .collect();
                    assert!(
                        turns.iter().all(|t| *t > -1.0) || turns.iter().all(|t| *t < 1.0),
                        "{} has a fill that is not convex",
                        g.name()
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{Contrast, Look};
    use std::collections::BTreeSet;

    #[test]
    fn icons_have_unique_names_and_code_points() {
        let all: Vec<Icon> = Icon::all().collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.name(), b.name());
                if let (Icon::Ph(_, x), Icon::Ph(_, y)) = (a, b) {
                    assert_ne!(x, y, "{} and {}", a.name(), b.name());
                }
            }
        }
    }

    /// What one frame of `f` draws: every colour of its fills' mesh, and
    /// of its lines and dots.
    fn drawn(
        contrast: Contrast,
        f: impl Fn(&mut egui::Ui),
    ) -> (BTreeSet<[u8; 4]>, BTreeSet<[u8; 4]>) {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        crate::style::apply(&ctx, Look::Drafting, contrast);
        ctx.set_theme(egui::Theme::Light);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| f(ui));
        out.textures_delta.clear();
        let (mut fills, mut lines) = (BTreeSet::new(), BTreeSet::new());
        for s in &out.shapes {
            match &s.shape {
                egui::Shape::Mesh(m) => {
                    fills.extend(m.vertices.iter().map(|v| v.color.to_array()));
                }
                egui::Shape::Path(p) => {
                    let egui::epaint::ColorMode::Solid(c) = p.stroke.color else {
                        panic!("a line in one colour");
                    };
                    lines.insert(c.to_array());
                }
                egui::Shape::Circle(c) => {
                    lines.insert(c.fill.to_array());
                }
                egui::Shape::Text(t) => {
                    let c = t.galley.job.sections[0].format.color;
                    lines.insert(t.override_text_color.unwrap_or(c).to_array());
                }
                _ => {}
            }
        }
        (fills, lines)
    }

    fn set(c: &[u32]) -> BTreeSet<[u8; 4]> {
        c.iter().map(|c| rgb(*c).to_array()).collect()
    }

    const GREEN: Color32 = Color32::from_rgb(0, 200, 0);
    const IS_GREEN: u32 = 0x00c800;

    #[test]
    fn an_icon_is_in_the_look_s_colours_or_an_outline_in_one() {
        let part = |ink: Ink| move |ui: &mut egui::Ui| drop(show(ui, Icon::PART, 32.0, ink));
        let normal = Contrast::Normal;
        let icon = Look::Drafting.palette(false).icon.unwrap();
        let [light, middle, dark, line] = icon.first;
        assert_eq!(
            drawn(normal, part(GREEN.into())),
            (set(&[light, middle, dark]), set(&[line]))
        );
        let outline = (set(&[]), set(&[IS_GREEN]));
        assert_eq!(drawn(normal, part(Ink::Flat(GREEN))), outline);
        // High contrast never fills.
        assert_eq!(drawn(Contrast::High, part(GREEN.into())), outline);
        // Phosphor's, and a glyph with no colours of its own, take the
        // one they are given.
        let ring = Icon::Glyph(glyphs::Glyph::UnderDefined);
        for i in [Icon::COPY, ring] {
            assert_eq!(drawn(normal, |ui| drop(show(ui, i, 32.0, GREEN))), outline);
        }
    }

    #[test]
    fn a_disabled_button_s_icon_is_a_grey_outline() {
        let b = |on: bool, enabled: Result<(), &'static str>| {
            drawn(Contrast::Normal, move |ui| {
                button(ui, Icon::SECTION, 20.0, "Section", "", on, enabled);
            })
        };
        let p = Look::Drafting.palette(false);
        assert_eq!(b(false, Err("no")), (set(&[]), set(&[p.text_weak])));
        assert_eq!(b(true, Err("no")), (set(&[]), set(&[p.select_fg])));
        assert!(!b(false, Ok(())).0.is_empty());
        // On, it keeps its colours over the chosen fill.
        assert_eq!(b(true, Ok(())), b(false, Ok(())));
    }

    /// Each Phosphor icon's code point is the one the vendored style
    /// sheet gives its name, and the embedded font has it.
    #[test]
    fn phosphor_code_points_are_the_style_sheet_s() {
        let css = include_str!("../../../design/app/vendor/phosphor.css");
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            for icon in Icon::PHOSPHOR {
                let Icon::Ph(name, cp) = *icon else {
                    unreachable!()
                };
                let head = format!(".ph.ph-{name}:before {{");
                let at = css.find(&head).unwrap_or_else(|| panic!("{name}"));
                let rest = &css[at + head.len()..];
                let q = rest.find("\"\\").unwrap() + 2;
                let hex = &rest[q..q + rest[q..].find('"').unwrap()];
                assert_eq!(
                    u32::from(cp),
                    u32::from_str_radix(hex, 16).unwrap(),
                    "{name}"
                );
                let font = FontId::new(16.0, FontFamily::Name(crate::fonts::ICONS.into()));
                assert!(ctx.fonts_mut(|f| f.has_glyph(&font, cp)), "{name}");
            }
        });
        out.textures_delta.clear();
    }
}
