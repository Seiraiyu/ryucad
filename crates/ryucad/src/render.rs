//! Offscreen renders for agents: a small CPU rasterizer, so a render works
//! wherever the CLI does (static musl, containers, CI) with no GPU and no
//! drivers, and gives the same pixels on every platform.
//!
//! The image is drawn at twice its size and averaged down (4 samples a
//! pixel), in horizontal bands that are independent of each other, so
//! bands run in parallel and the result doesn't depend on the thread
//! count. Pixel arithmetic is f32 with no transcendental functions; the
//! view set-up is f64 through `ryukei::math`. Ghosts are blended after the
//! model and its silhouettes, nearest ghost first, so their order doesn't
//! matter. Translucent faces are blended last and exactly: every one of
//! their samples in front of the model is kept, and each sample's are
//! blended back to front by depth (ties in the order they were given), so
//! their order doesn't matter either.
//!
//! Section planes cut everything away on their far side, sample by sample:
//! each position's distance from each plane is interpolated over the
//! triangle or line, as depth is. Each solid a plane passes through is
//! counted by itself: where the sight line leaves it more often than it
//! enters it on the kept side, the sample is its cut face (a cap), in the
//! solid's one colour ([`cut_colour`]) with no light on it, and a dark line
//! goes round each. Lines, translucent faces and ghosts are never drawn
//! over a cap.

use crate::error::{Code, Error, Result};
use crate::view::{Camera, Projection};
use rayon::prelude::*;

/// The largest render, in pixels on a side.
pub const MAX_SIZE: u32 = 4096;
/// Supersampling factor on each axis.
const SS: usize = 2;
/// Output rows per band.
const BAND: usize = 32;

pub type Rgb = [f32; 3];

/// X-ray (design 1838), the window's and `render`'s: a glass face's
/// opacity, before its rim.
pub const XRAY_FACE: f32 = 0.16;
/// Times that: `XRAY_RIM[0]` where the face looks at the eye, and
/// `XRAY_RIM[1]` more where it turns away, by the square of how far. A
/// shaft's sides have no edges and would vanish without it.
pub const XRAY_RIM: [f32; 2] = [0.25, 2.75];
/// The most that every glass face over a point covers together.
pub const XRAY_COVER: f32 = 0.45;
/// How opaque a glass face under the pointer is, looked at straight on:
/// denser glass, in the hover's colour.
pub const XRAY_HOVER: f32 = 0.35;
/// How strong a line behind a glass face is, beside one in front: a dark
/// line, and a light one.
pub const XRAY_INSIDE: f32 = 0.28;
pub const XRAY_INSIDE_LIGHT: f32 = 0.25;
/// How strong a small see-through body's lines are, beside a large one's:
/// as its box on the screen is across to the height of the picture over
/// `XRAY_SMALL`, but no fainter than `XRAY_FAINT`, so that a bolt can
/// still be found ([`xray_strength`]).
pub const XRAY_SMALL: f32 = 6.0;
pub const XRAY_FAINT: f32 = 0.5;
/// Where lines crowd together they fade: over the square `XRAY_REACH`
/// pixels to every side of one they cover at most `XRAY_CROWD` of it.
pub const XRAY_CROWD: f32 = 0.22;
pub const XRAY_REACH: usize = 6;
/// Glass's lines over a dark background, linear; over a light one they
/// are [`EDGE`].
pub const XRAY_LINE_LIGHT: Rgb = [0.75, 0.80, 0.85];

pub const BACKGROUND: Rgb = [0.961, 0.965, 0.973];
pub const SURFACE: Rgb = [0.78, 0.80, 0.84];
pub const EDGE: Rgb = [0.12, 0.13, 0.15];
/// Highlight colours: about to change, just changed, pointed out
/// (`ryu_session`'s, which every product's window paints too).
pub use ryu_session::colours::{CHANGED, NOTE, PENDING};
/// A compare's colours (the app's too): faces only the rendered side has,
/// faces on both sides whose geometry differs, faces only the other side
/// has (in its ghost), and the rest of the ghost. They stay apart for
/// colour-blind eyes too (the app's colour-blindness test).
pub const COMPARE_NEW: Rgb = [0.30, 0.72, 0.38];
pub const COMPARE_CHANGED: Rgb = [1.0, 0.72, 0.18];
pub const COMPARE_REMOVED: Rgb = [0.86, 0.22, 0.23];
pub const COMPARE_GHOST: Rgb = [0.50, 0.54, 0.65];
/// How much of a ghost shows over what it covers.
pub const GHOST_ALPHA: f32 = 0.35;
/// How far a ghost is pushed back, as a fraction of its depth, so a face
/// it shares with the model shows the model.
const GHOST_PUSH: f32 = 1e-3;
/// How far behind the nearest glass a line still lies on it, a fraction of
/// its depth, as the window draws it. Tighter than an opaque line's slack:
/// what is just inside a glass wall is inside.
const GLASS_SLACK: f32 = 1e-3;
/// Sketch colours by solve state: nothing can move, something can, some
/// constraint is redundant, some constraint can't hold. They stay apart
/// for colour-blind eyes too (the app's colour-blindness test).
pub const SKETCH_WELL: Rgb = [0.08, 0.09, 0.11];
pub const SKETCH_UNDER: Rgb = [0.11, 0.39, 0.84];
pub const SKETCH_OVER: Rgb = [0.86, 0.16, 0.16];
pub const SKETCH_FAILING: Rgb = [0.72, 0.12, 0.62];
const AMBIENT: f32 = 0.3;
const DIFFUSE: f32 = 0.7;

/// What to draw, in model space (meters).
#[derive(Clone, Debug, Default)]
pub struct Geometry {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<Triangle>,
    /// The bodies whose triangles `triangles` holds, in order: how each is
    /// cut.
    pub solids: Vec<Solid>,
    /// Sheets' triangles: drawn from both sides, the back lit with its
    /// normal flipped and tinted towards [`SHEET_BACK`], never a cap.
    pub sheets: Vec<Triangle>,
    /// Drawn over the surfaces they lie on; a line of one point is a dot.
    pub lines: Vec<Line>,
    pub labels: Vec<Label>,
    /// Drawn translucent over the rest, where nothing of the model is in
    /// front of them: the nearest ghost at each sample, so the order of
    /// ghosts doesn't matter.
    pub ghosts: Vec<Triangle>,
    /// Translucent triangles, each with its opacity in `(0, 1)`: blended
    /// over everything else where nothing opaque is in front of them,
    /// back to front.
    pub translucent: Vec<(Triangle, f32)>,
    /// Lines on translucent faces, each with its opacity, blended among
    /// them just in front of the faces they lie on.
    pub translucent_lines: Vec<(Line, f32)>,
    /// See-through bodies' faces (X-ray): glass, thin where it looks at
    /// the eye, over everything but the lines below, together covering
    /// at most [`XRAY_COVER`].
    pub xray: Vec<Glass>,
    /// See-through bodies' edges, in [`EDGE`] whatever their colour: one
    /// behind a glass face at [`XRAY_INSIDE`] of its strength, however
    /// many cross there; a small body's fainter ([`XRAY_SMALL`]), and all
    /// where they crowd together ([`XRAY_CROWD`]).
    pub xray_lines: Vec<Line>,
    /// Whose those lines are: what is of no body here is drawn at its full
    /// strength.
    pub xray_bodies: Vec<Lined>,
    /// Section planes: what lies on the side their normals point to is
    /// cut away from everything above (but labels). At most
    /// [`crate::section::MAX_PLANES`].
    pub sections: Vec<crate::section::Plane>,
    /// Drawn last, over everything, never cut: redline marks in the view.
    pub overlay: Vec<Overlay>,
    /// Text on a box of the background, on the glass with the overlay.
    pub notes: Vec<Label>,
    /// Which entity each triangle, line and point is, for [`pick`];
    /// `None` (renders) records nothing.
    pub tags: Option<Tags>,
}

/// A see-through body's lines, as [`Geometry::xray_lines`] holds them.
#[derive(Clone, Debug)]
pub struct Lined {
    pub lines: std::ops::Range<usize>,
    /// Its mesh's box, placed: how large it is on the screen.
    pub corners: [[f64; 3]; 8],
}

/// The corners of the box from `lo` to `hi`.
pub fn box_corners(lo: [f64; 3], hi: [f64; 3]) -> [[f64; 3]; 8] {
    std::array::from_fn(|i| [0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] }))
}

/// How strong a see-through body's lines are ([`XRAY_SMALL`]), its box's
/// `corners` in pixels in a picture `height` pixels high; `None` for one
/// that isn't in front of the eye, whose body is as near as can be.
pub fn xray_strength(corners: [Option<[f32; 2]>; 8], height: f32) -> f32 {
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for c in corners {
        let Some(c) = c else { return 1.0 };
        for k in 0..2 {
            lo[k] = lo[k].min(c[k]);
            hi[k] = hi[k].max(c[k]);
        }
    }
    let [x, y] = [hi[0] - lo[0], hi[1] - lo[1]];
    let across = (x * x + y * y).sqrt();
    let strength = across * XRAY_SMALL / height;
    // What isn't a number is drawn as ever.
    if strength < 1.0 {
        strength.max(XRAY_FAINT)
    } else {
        1.0
    }
}

/// Redline marks on the glass: drawn over everything else, never hidden
/// by the model or cut by a section plane, in screen widths.
pub const MARK_WIDTH: f32 = 3.0;
/// An arrowhead: this long and twice this wide, in output pixels.
pub const HEAD_LENGTH: f32 = 12.0;
pub const HEAD_HALF: f32 = 5.0;
/// How opaque a note's box is over what is behind it.
pub const NOTE_BOX: f32 = 0.8;

/// Something drawn on the glass, each with its opacity.
#[derive(Clone, Debug)]
pub enum Overlay {
    /// A polyline [`MARK_WIDTH`] pixels wide.
    Line {
        points: Vec<u32>,
        color: Rgb,
        alpha: f32,
    },
    /// A filled arrowhead with its point at `tip`, pointing away from
    /// `from`.
    Head {
        from: u32,
        tip: u32,
        color: Rgb,
        alpha: f32,
    },
}

/// Entity references for a pick pass ([`pick`]): runs of
/// [`Geometry::triangles`] and [`Geometry::sheets`] by face, the lines
/// of [`Geometry::lines`] that are edges or sketch curves, and the
/// positions that are vertices or sketch points. A name is the entity's
/// reference as pins write it (`<part>/<founder>/<hex>`,
/// `<asm>/<path>/…/<solid>/<hex>`, `<part>/<sketch>/<entity>`).
#[derive(Clone, Debug, Default)]
pub struct Tags {
    pub names: Vec<String>,
    pub triangles: Vec<(std::ops::Range<usize>, u32)>,
    pub sheets: Vec<(std::ops::Range<usize>, u32)>,
    pub lines: Vec<(usize, u32)>,
    pub points: Vec<(u32, u32)>,
}

impl Tags {
    /// `reference`'s index among the names, added.
    pub fn name(&mut self, reference: &str) -> u32 {
        self.names.push(reference.to_owned());
        (self.names.len() - 1) as u32
    }
}

/// Text drawn at a model point, on top of everything.
#[derive(Clone, Debug)]
pub struct Label {
    pub at: [f64; 3],
    pub text: String,
}

/// What else to draw.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Silhouettes, where a surface meets the background or passes in
    /// front of another.
    pub silhouettes: bool,
    /// The axis triad in the bottom left corner.
    pub triad: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            silhouettes: true,
            triad: true,
        }
    }
}

/// A triangle of positions, counterclockwise from outside, with a normal
/// per corner and a colour.
#[derive(Clone, Debug)]
pub struct Triangle {
    pub p: [u32; 3],
    pub n: [[f32; 3]; 3],
    pub color: Rgb,
}

/// A body's run of [`Geometry::triangles`], and how a section shows it.
#[derive(Clone, Debug)]
pub struct Solid {
    pub triangles: core::ops::Range<usize>,
    /// Its triangles bound it by themselves, so what a plane cuts through
    /// is counted. With a face that has no mesh, or is drawn otherwise,
    /// they don't: where its back is nearest is a cut face.
    pub closed: bool,
    /// Its cut face's colour, the same whichever way that faces.
    pub cut: Rgb,
}

/// The colours parts' cut faces take ([`cut_tint`]): soft, all told apart
/// from each other, and from the selection's and the pointer's blues by
/// colour-blind eyes too (`ryucad-app`'s `ui::style` tests them).
pub const CUT_TINTS: [Rgb; 10] = [
    [0.97, 0.79, 0.48],
    [0.70, 0.86, 0.80],
    [0.91, 0.56, 0.56],
    [0.90, 0.88, 0.73],
    [0.63, 0.71, 0.39],
    [0.98, 0.75, 0.81],
    [0.74, 0.66, 0.53],
    [0.72, 0.94, 0.67],
    [0.89, 0.59, 0.42],
    [0.98, 0.84, 0.76],
];

/// Which of [`CUT_TINTS`] the cut faces of the part named `part` take: by
/// its name alone, so every copy of it, in every assembly, render and
/// window, is cut in one colour, whatever is drawn beside it. Parts share
/// a colour now and then: the line round each cut face parts them.
pub fn cut_tint(part: &str) -> u8 {
    // FNV-1a, its bits then mixed: names mostly differ in their last
    // letter. It starts a little past FNV's own start, where the corpus's
    // gearbox has no two parts of a colour, nor its printer frame, nor two
    // cylinders of its engine side by side.
    let mut h = 0xcbf2_9ce4_8422_23c8_u64;
    for b in part.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    (h % CUT_TINTS.len() as u64) as u8
}

/// The colour of a cut face: `paint`, the selection's or a compare's, over
/// the whole body as it is; else a light shade of the body's `own` colour;
/// else its part's tint.
pub fn cut_colour(paint: Option<Rgb>, own: Option<Rgb>, tint: u8) -> Rgb {
    paint
        .or(own.map(|c| c.map(|x| x + CUT_LIGHTER * (1.0 - x))))
        .unwrap_or(CUT_TINTS[usize::from(tint) % CUT_TINTS.len()])
}

/// What a body whose faces are painted in `faces` is painted as a whole:
/// nothing if one of them isn't, else the paint most of them have, the
/// first of two as many. So a selected body's cut face is the selection's
/// while the pointer paints one of its faces over.
pub fn whole_paint<T: Copy + PartialEq>(faces: impl Iterator<Item = Option<T>>) -> Option<T> {
    let mut found: Vec<(T, usize)> = Vec::new();
    for paint in faces {
        let paint = paint?;
        match found.iter_mut().find(|(p, _)| *p == paint) {
            Some((_, n)) => *n += 1,
            None => found.push((paint, 1)),
        }
    }
    let most = found.iter().map(|(_, n)| *n).max()?;
    found.iter().find(|(_, n)| *n == most).map(|(p, _)| *p)
}

/// How far a body's own colour is taken towards white where it is cut.
pub const CUT_LIGHTER: f32 = 0.5;

/// A triangle of a see-through body.
#[derive(Clone, Debug)]
pub struct Glass {
    pub triangle: Triangle,
    /// Its appearance's opacity, 1 for most: glass is that much thinner.
    pub opacity: f32,
    /// A sheet's, drawn from both sides.
    pub sheet: bool,
}

/// A polyline of positions drawn `width` output pixels wide, dashed if
/// `dash`.
#[derive(Clone, Debug)]
pub struct Line {
    pub points: Vec<u32>,
    pub color: Rgb,
    pub width: f32,
    pub dash: bool,
}

/// The origin's axes, x, y and z, as the triad colours them, and its
/// planes.
pub const AXIS_X: Rgb = [0.84, 0.19, 0.19];
pub const AXIS_Y: Rgb = [0.15, 0.68, 0.38];
pub const AXIS_Z: Rgb = [0.16, 0.38, 1.0];
pub const ORIGIN_PLANE: Rgb = [0.45, 0.50, 0.58];
/// An explode's trail lines, from where each occurrence is to where the
/// explode puts it.
pub const TRAIL: Rgb = [0.38, 0.42, 0.50];

/// How long the origin's axes are: a tenth of the diagonal of the box of
/// `positions`, or 5 mm when there are none.
pub fn origin_size(positions: &[[f64; 3]]) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let d = (0..3)
        .map(|k| (hi[k] - lo[k]).max(0.0))
        .map(|x| x * x)
        .sum::<f64>()
        .sqrt();
    if d.is_finite() && d > 0.0 {
        d / 10.0
    } else {
        0.005
    }
}

/// One of the origin's lines: its points (indices), its colour, and
/// whether it is dashed.
pub type OriginLine = (Vec<u32>, Rgb, bool);

/// The origin's axes and planes in model space, `size` long: each axis a
/// line from the origin, each plane a dashed square about it, three
/// quarters of `size` from the origin each way.
pub fn origin_lines(size: f64) -> (Vec<[f64; 3]>, Vec<OriginLine>) {
    let mut positions = vec![[0.0; 3]];
    let mut lines = Vec::new();
    for (k, c) in [AXIS_X, AXIS_Y, AXIS_Z].into_iter().enumerate() {
        let mut tip = [0.0; 3];
        tip[k] = size;
        positions.push(tip);
        lines.push((vec![0, positions.len() as u32 - 1], c, false));
    }
    let h = 0.75 * size;
    for (a, b) in [(0, 1), (1, 2), (2, 0)] {
        let start = positions.len() as u32;
        for (sa, sb) in [(-h, -h), (h, -h), (h, h), (-h, h)] {
            let mut p = [0.0; 3];
            p[a] = sa;
            p[b] = sb;
            positions.push(p);
        }
        lines.push((
            vec![start, start + 1, start + 2, start + 3, start],
            ORIGIN_PLANE,
            true,
        ));
    }
    (positions, lines)
}

/// A running count of a [`Geometry`]'s bytes ([`Geometry::bytes_with`]):
/// the lines and labels counted so far, so each is counted once however
/// often a render asks (#400).
#[derive(Clone, Debug, Default)]
pub struct Tally {
    lines: usize,
    translucent_lines: usize,
    xray_lines: usize,
    labels: usize,
    bytes: usize,
}

impl Geometry {
    /// About how many bytes the geometry holds: its arrays' elements,
    /// lines' points and labels' text. A render's budget is judged on it.
    pub fn bytes(&self) -> usize {
        self.bytes_with(&mut Tally::default())
    }

    /// [`Geometry::bytes`], counting only the lines and labels added since
    /// `tally` last counted, so a render can ask after every occurrence.
    /// The geometry must only have grown since.
    pub fn bytes_with(&self, tally: &mut Tally) -> usize {
        use std::mem::size_of;
        let line = |l: &Line| size_of::<Line>() + l.points.len() * size_of::<u32>();
        tally.bytes += self.lines[tally.lines.min(self.lines.len())..]
            .iter()
            .map(line)
            .sum::<usize>();
        tally.bytes += self.translucent_lines
            [tally.translucent_lines.min(self.translucent_lines.len())..]
            .iter()
            .map(|(l, _)| line(l) + size_of::<f32>())
            .sum::<usize>();
        tally.bytes += self.xray_lines[tally.xray_lines.min(self.xray_lines.len())..]
            .iter()
            .map(line)
            .sum::<usize>();
        tally.bytes += self.labels[tally.labels.min(self.labels.len())..]
            .iter()
            .map(|l| size_of::<Label>() + l.text.len())
            .sum::<usize>();
        tally.lines = self.lines.len();
        tally.translucent_lines = self.translucent_lines.len();
        tally.xray_lines = self.xray_lines.len();
        tally.labels = self.labels.len();
        self.positions.len() * size_of::<[f64; 3]>()
            + (self.triangles.len() + self.sheets.len() + self.ghosts.len()) * size_of::<Triangle>()
            + self.translucent.len() * size_of::<(Triangle, f32)>()
            + self.xray.len() * size_of::<Glass>()
            + self.xray_bodies.len() * size_of::<Lined>()
            + self
                .overlay
                .iter()
                .map(|o| match o {
                    Overlay::Line { points, .. } => {
                        size_of::<Overlay>() + points.len() * size_of::<u32>()
                    }
                    Overlay::Head { .. } => size_of::<Overlay>(),
                })
                .sum::<usize>()
            + self
                .notes
                .iter()
                .map(|l| size_of::<Label>() + l.text.len())
                .sum::<usize>()
            + tally.bytes
    }
}

impl Geometry {
    /// An annotation's pin at `at`: a dot in [`ANNOTATION`] and its
    /// number beside it.
    pub fn add_marker(&mut self, at: [f64; 3], number: &str) {
        let i = self.positions.len() as u32;
        self.positions.push(at);
        self.lines.push(Line {
            points: vec![i],
            color: ANNOTATION,
            width: 9.0,
            dash: false,
        });
        self.labels.push(Label {
            at,
            text: number.to_owned(),
        });
    }

    /// Adds the origin's axes and planes, sized to what is drawn so far.
    pub fn add_origin(&mut self) {
        let size = origin_size(&self.positions);
        let (positions, lines) = origin_lines(size);
        let base = self.positions.len() as u32;
        self.positions.extend(positions);
        for (points, color, dash) in lines {
            self.lines.push(Line {
                points: points.into_iter().map(|i| base + i).collect(),
                color,
                width: if dash { 1.0 } else { 2.0 },
                dash,
            });
        }
    }
}

/// Participants' colours and a participant's colour from their ID:
/// `ryu_session`'s, so marks and pins are one colour in every window
/// and every render.
pub use ryu_session::colours::{PARTICIPANTS, participant};

/// Datums' colour, and how opaque a datum plane's square is.
pub const DATUM: Rgb = [0.55, 0.36, 0.86];
/// An annotation's pin (`render --annotations`): a dot and its number.
pub const ANNOTATION: Rgb = [0.05, 0.42, 0.45];
/// What a sheet's back is tinted towards, so an agent sees which way a
/// sheet faces before it thickens or splits by it (design 388).
pub const SHEET_BACK: Rgb = [0.86, 0.47, 0.20];
/// How far a sheet's back colour leans towards [`SHEET_BACK`].
pub const SHEET_TINT: f32 = 0.6;
pub const DATUM_ALPHA: f32 = 0.18;
/// Paths and helices, drawn as polylines.
pub const PATH: Rgb = [0.86, 0.45, 0.12];

/// A datum's geometry in plain numbers, as a rebuild report gives it: a
/// plane's origin, unit normal and in-plane `x` and `y`, an axis's point
/// and unit direction, a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DatumShape {
    Plane {
        origin: [f64; 3],
        normal: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
    },
    Axis {
        origin: [f64; 3],
        direction: [f64; 3],
    },
    Point([f64; 3]),
    /// A coordinate system: its origin and unit axes.
    System {
        origin: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
        z: [f64; 3],
    },
}

impl DatumShape {
    /// The shape of datum `m`, from its geometry's own bits (a plane's `y`
    /// its frame's); `None` for a curve.
    pub fn of(m: &crate::datum::Made) -> Option<DatumShape> {
        use crate::geometry::Geom;
        let a = |p: ryukei::geom::Point3| [p.x, p.y, p.z];
        let v = |p: ryukei::geom::Vector3| [p.x, p.y, p.z];
        if let Some(f) = m.frame() {
            return Some(DatumShape::System {
                origin: a(f.origin()),
                x: v(f.x().get()),
                y: v(f.y().get()),
                z: v(f.z().get()),
            });
        }
        Some(match &m.geom {
            Geom::Plane(p) => DatumShape::Plane {
                origin: a(p.frame.origin()),
                normal: v(p.frame.z().get()),
                x: v(p.frame.x().get()),
                y: v(p.frame.y().get()),
            },
            Geom::Axis(l) => DatumShape::Axis {
                origin: a(l.origin),
                direction: v(l.dir.get()),
            },
            Geom::Point(q) => DatumShape::Point(a(*q)),
            Geom::Curve(_) => return None,
        })
    }

    /// From a datum's report (`{kind, origin_m, normal, x}`, `{kind,
    /// origin_m, direction}`, `{kind, origin_m}`, `{kind, origin_m, x, y,
    /// z}`): a plane's `y` is its normal across `x`.
    pub fn from_report(v: &serde_json::Value) -> Option<DatumShape> {
        let triple = |v: &serde_json::Value| -> Option<[f64; 3]> {
            Some([v[0].as_f64()?, v[1].as_f64()?, v[2].as_f64()?])
        };
        let origin = triple(&v["origin_m"])?;
        Some(match v["kind"].as_str()? {
            "plane" => {
                let (n, x) = (triple(&v["normal"])?, triple(&v["x"])?);
                DatumShape::Plane {
                    origin,
                    normal: n,
                    x,
                    y: [
                        n[1] * x[2] - n[2] * x[1],
                        n[2] * x[0] - n[0] * x[2],
                        n[0] * x[1] - n[1] * x[0],
                    ],
                }
            }
            "axis" => DatumShape::Axis {
                origin,
                direction: triple(&v["direction"])?,
            },
            "point" => DatumShape::Point(origin),
            "coordinate_system" => DatumShape::System {
                origin,
                x: triple(&v["x"])?,
                y: triple(&v["y"])?,
                z: triple(&v["z"])?,
            },
            _ => return None,
        })
    }
}

/// How a datum is drawn, sized to `lo`..`hi` (the box of what its part
/// draws), in model space: its lines (each with whether it is dashed), a
/// plane's square's corners, and where its ID is written.
#[derive(Clone, Debug, PartialEq)]
pub struct DatumLines {
    pub lines: Vec<(Vec<[f64; 3]>, bool)>,
    pub square: Option<[[f64; 3]; 4]>,
    pub label: [f64; 3],
    /// Whether its three lines are a coordinate system's x, y and z, drawn
    /// in [`AXIS_X`], [`AXIS_Y`] and [`AXIS_Z`] unless a highlight paints them.
    pub axes: bool,
}

/// A plane a square about its origin as wide as the box's diagonal
/// projected onto it (10 mm at least), outlined; an axis a dashed line
/// across the box, half its diagonal each way of the foot of its middle
/// (5 mm at least); a point a cross a fortieth of the diagonal each way
/// (1 mm at least); a coordinate system three lines from its origin, a
/// tenth of the diagonal long (5 mm at least), labelled at z's tip.
/// Renders and the app draw datums through it.
pub fn datum_lines(shape: &DatumShape, (lo, hi): ([f64; 3], [f64; 3])) -> DatumLines {
    let diag = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let len = |d: [f64; 3]| ryukei::math::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
    let span = if len(diag).is_finite() {
        len(diag)
    } else {
        0.0
    };
    let mid = [0, 1, 2].map(|k| {
        if span > 0.0 {
            0.5 * (lo[k] + hi[k])
        } else {
            0.0
        }
    });
    let at = |o: [f64; 3], d: [f64; 3], t: f64| [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
    let add = |o: [f64; 3], d: [f64; 3], t: f64, e: [f64; 3], u: f64| {
        let p = at(o, d, t);
        [p[0] + e[0] * u, p[1] + e[1] * u, p[2] + e[2] * u]
    };
    match *shape {
        DatumShape::Plane {
            origin,
            normal,
            x,
            y,
        } => {
            let n = normal;
            let along = diag[0] * n[0] + diag[1] * n[1] + diag[2] * n[2];
            let flat = [
                diag[0] - n[0] * along,
                diag[1] - n[1] * along,
                diag[2] - n[2] * along,
            ];
            let h = 0.5 * len(flat).max(0.01);
            let c = [(-h, -h), (h, -h), (h, h), (-h, h)].map(|(sx, sy)| add(origin, x, sx, y, sy));
            DatumLines {
                lines: vec![(vec![c[0], c[1], c[2], c[3], c[0]], false)],
                square: Some(c),
                label: add(origin, x, h, y, h),
                axes: false,
            }
        }
        DatumShape::Axis { origin, direction } => {
            let (o, d) = (origin, direction);
            let t = (mid[0] - o[0]) * d[0] + (mid[1] - o[1]) * d[1] + (mid[2] - o[2]) * d[2];
            let h = (0.5 * span).max(0.005);
            DatumLines {
                lines: vec![(vec![at(o, d, t - h), at(o, d, t + h)], true)],
                square: None,
                label: at(o, d, t + h),
                axes: false,
            }
        }
        DatumShape::Point(q) => {
            let h = (span / 40.0).max(0.001);
            let lines = (0..3)
                .map(|k| {
                    let mut e = [0.0; 3];
                    e[k] = h;
                    (
                        vec![
                            [q[0] - e[0], q[1] - e[1], q[2] - e[2]],
                            [q[0] + e[0], q[1] + e[1], q[2] + e[2]],
                        ],
                        false,
                    )
                })
                .collect();
            DatumLines {
                lines,
                square: None,
                label: [q[0] + h, q[1] + h, q[2] + h],
                axes: false,
            }
        }
        DatumShape::System { origin, x, y, z } => {
            let h = (0.1 * span).max(0.005);
            let tip = |d: [f64; 3]| at(origin, d, h);
            DatumLines {
                lines: vec![
                    (vec![origin, tip(x)], false),
                    (vec![origin, tip(y)], false),
                    (vec![origin, tip(z)], false),
                ],
                square: None,
                label: tip(z),
                axes: true,
            }
        }
    }
}

impl Geometry {
    /// Adds datum `id` (`<part>/<datum>`), sized to `lo`..`hi`, the box of
    /// what its part draws, as [`datum_lines`] lays it out: a plane's
    /// square translucent, its outline and an axis's or point's lines
    /// solid or dashed, a coordinate system's in the origin's colours. Its
    /// ID is written beside it. `color` paints it (a highlight), else
    /// [`DATUM`].
    pub fn add_datum(
        &mut self,
        id: &str,
        made: &crate::datum::Made,
        bounds: ([f64; 3], [f64; 3]),
        color: Option<Rgb>,
    ) {
        let Some(shape) = DatumShape::of(made) else {
            return;
        };
        let DatumLines {
            lines,
            square,
            label,
            axes,
        } = datum_lines(&shape, bounds);
        let color_of = color.unwrap_or(DATUM);
        let width = if color.is_some() { 3.0 } else { 1.5 };
        if let (Some(c), DatumShape::Plane { normal: n, .. }) = (square, shape) {
            let base = self.positions.len() as u32;
            self.positions.extend(c);
            let nf = [n[0] as f32, n[1] as f32, n[2] as f32];
            for t in [[0, 1, 2], [0, 2, 3]] {
                let tri = Triangle {
                    p: t.map(|i| base + i),
                    n: [nf; 3],
                    color: color_of,
                };
                self.translucent.push((tri, DATUM_ALPHA));
            }
            self.lines.push(Line {
                points: vec![base, base + 1, base + 2, base + 3, base],
                color: color_of,
                width,
                dash: false,
            });
        } else {
            for (i, (points, dash)) in lines.into_iter().enumerate() {
                let base = self.positions.len() as u32;
                let n = points.len() as u32;
                self.positions.extend(points);
                let tint = match (color, axes) {
                    (None, true) => [AXIS_X, AXIS_Y, AXIS_Z][i],
                    _ => color_of,
                };
                self.lines.push(Line {
                    points: (base..base + n).collect(),
                    color: tint,
                    width,
                    dash,
                });
            }
        }
        self.labels.push(Label {
            at: label,
            text: id.to_owned(),
        });
    }

    /// A path or helix `id` as a polyline in [`PATH`] (or its highlight's
    /// colour, wider), as [`path_polyline`] cuts it at normal display
    /// quality for a model `span` across; labelled at its start.
    pub fn add_path(
        &mut self,
        id: &str,
        chain: &crate::geometry::Chain,
        span: f64,
        color: Option<Rgb>,
    ) {
        let params = crate::mesh::Quality::Normal.params(span.max(0.001));
        let mut points = Vec::new();
        for p in path_polyline(chain, params.chord, params.angle) {
            points.push(self.positions.len() as u32);
            self.positions.push(p);
        }
        let start = self.positions[points[0] as usize];
        self.lines.push(Line {
            points,
            color: color.unwrap_or(PATH),
            width: if color.is_some() { 3.0 } else { 1.5 },
            dash: false,
        });
        self.labels.push(Label {
            at: start,
            text: id.to_owned(),
        });
    }
}

impl Geometry {
    /// A cosmetic thread's ring: a dashed circle of `radius` about
    /// `centre`, square to `axis`, as 64 points closed.
    pub fn add_ring(
        &mut self,
        centre: ryukei::geom::Point3,
        axis: ryukei::geom::Vector3,
        radius: f64,
        color: Option<Rgb>,
    ) {
        use ryukei::geom::Vector3;
        let Some(a) = axis.normalize() else {
            return;
        };
        let a = a.get();
        let seed = if a.x.abs() < 0.9 {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
        let Some(u) = a.cross(seed).normalize() else {
            return;
        };
        let u = u.get();
        let v = a.cross(u);
        let mut points = Vec::new();
        for i in 0..=64 {
            let t = core::f64::consts::TAU * f64::from(i) / 64.0;
            let p =
                centre + u * (radius * ryukei::math::cos(t)) + v * (radius * ryukei::math::sin(t));
            points.push(self.positions.len() as u32);
            self.positions.push([p.x, p.y, p.z]);
        }
        self.lines.push(Line {
            points,
            color: color.unwrap_or(THREAD),
            width: if color.is_some() { 3.0 } else { 1.5 },
            dash: true,
        });
    }
}

/// A cosmetic thread's rings.
pub const THREAD: Rgb = [0.2, 0.2, 0.2];

/// A dashed line's dashes and the gaps between them, in output pixels.
pub const DASH: [f32; 2] = [6.0, 4.0];

/// A bend line folding up in a flat pattern (DXF's yellow).
pub const BEND_UP: Rgb = [0.85, 0.65, 0.0];
/// A bend line folding down (DXF's cyan).
pub const BEND_DOWN: Rgb = [0.0, 0.6, 0.75];
/// A form's outline in a flat render (ryucad 42.B).
pub const FORM: Rgb = [0.55, 0.35, 0.75];
/// A lance cut in a flat render.
pub const LANCE: Rgb = [0.8, 0.1, 0.1];

/// A sketch's colour for an entity in `state`.
pub fn sketch_color(state: crate::sketch_view::EntityState) -> Rgb {
    use crate::sketch_view::EntityState as S;
    match state {
        S::Well => SKETCH_WELL,
        S::Under => SKETCH_UNDER,
        S::Over => SKETCH_OVER,
        S::Failing => SKETCH_FAILING,
    }
}

/// An RGBA image, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// The image as PNG bytes.
    pub fn png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, self.width, self.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("writing to memory");
        w.write_image_data(&self.rgba).expect("sizes match");
        w.finish().expect("writing to memory");
        out
    }
}

/// The most section planes a render cuts with.
const PLANES: usize = crate::section::MAX_PLANES;

/// Where each model position lands: supersampled pixel coordinates, view
/// depth (distance along the view direction), and `w`, what attributes
/// are divided by to interpolate them correctly (the depth in
/// perspective, 1 in orthographic). `cut` is how far it lies on the cut
/// side of each section plane (positive is cut away; -1 past the planes
/// there are).
#[derive(Clone, Copy, Debug)]
struct Screen {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
    cut: [f32; PLANES],
}

/// The view's basis and projection, in f64.
pub struct View {
    eye: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    forward: [f64; 3],
    /// Half the view's height at unit depth (perspective), or half its
    /// height (orthographic).
    half: f64,
    perspective: bool,
    width: f64,
    height: f64,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = dot(a, a).sqrt();
    a.map(|x| x / n)
}

/// The nearest depth drawn: anything closer to the eye is left out.
const NEAR: f64 = 1e-6;

/// A camera's right, up and forward directions, as renders take them.
pub fn view_basis(camera: &Camera) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let forward = unit(sub(camera.target, camera.eye));
    let right = unit(cross(forward, camera.up));
    let up = cross(right, forward);
    (right, up, forward)
}

impl View {
    /// The view of `camera` on an image `width`×`height` (output pixels).
    pub fn new(camera: &Camera, width: u32, height: u32) -> View {
        let (right, up, forward) = view_basis(camera);
        let (half, perspective) = match camera.projection {
            Projection::Perspective { fov_deg } => (
                ryukei::math::tan(fov_deg * core::f64::consts::PI / 360.0),
                true,
            ),
            Projection::Orthographic { height } => (height / 2.0, false),
        };
        View {
            eye: camera.eye,
            right,
            up,
            forward,
            half,
            perspective,
            width: (width as usize * SS) as f64,
            height: (height as usize * SS) as f64,
        }
    }

    /// A model point in supersampled pixels, or `None` behind the eye.
    fn project(&self, p: [f64; 3]) -> Option<Screen> {
        let rel = sub(p, self.eye);
        let (x, y, z) = (
            dot(rel, self.right),
            dot(rel, self.up),
            dot(rel, self.forward),
        );
        let scale = if self.perspective {
            if z <= NEAR {
                return None;
            }
            self.half * z
        } else {
            self.half
        };
        // The view's height spans [-1, 1]; its width follows the aspect.
        let sy = y / scale;
        let sx = x / scale * self.height / self.width;
        Some(Screen {
            x: ((sx + 1.0) / 2.0 * self.width) as f32,
            y: ((1.0 - sy) / 2.0 * self.height) as f32,
            z: z as f32,
            w: if self.perspective { z as f32 } else { 1.0 },
            cut: [-1.0; PLANES],
        })
    }

    /// A model point in output pixels, if in front of the eye.
    pub fn pixel(&self, p: [f64; 3]) -> Option<(f32, f32)> {
        self.project(p).map(|s| (s.x / SS as f32, s.y / SS as f32))
    }

    /// A model direction (not a point) in output pixels, from the image's
    /// origin: for the axis triad.
    pub fn direction(&self, d: [f64; 3]) -> (f32, f32) {
        (dot(d, self.right) as f32, -dot(d, self.up) as f32)
    }

    /// How opaque glass is at `p`, its normal `n`: thin where it looks at
    /// the eye, denser where it turns away.
    fn glass(&self, p: [f64; 3], n: [f32; 3]) -> f32 {
        let to = if self.perspective {
            unit(sub(self.eye, p))
        } else {
            self.forward.map(|x| -x)
        };
        let away = 1.0 - dot(n.map(f64::from), to).abs().min(1.0) as f32;
        (XRAY_FACE * (XRAY_RIM[0] + XRAY_RIM[1] * away * away)).min(1.0)
    }

    /// The light: from over the viewer's left shoulder, in model space.
    fn light(&self) -> [f32; 3] {
        let l = unit([0, 1, 2].map(|k| -0.4 * self.right[k] + 0.5 * self.up[k] - self.forward[k]));
        l.map(|x| x as f32)
    }
}

/// Checks a requested size.
pub fn check_size(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 || width > MAX_SIZE || height > MAX_SIZE {
        return Err(Error::new(
            Code::RenderTooLarge,
            format!("a render is 1 to {MAX_SIZE} pixels on a side"),
        )
        .with("width", width)
        .with("height", height));
    }
    Ok(())
}

/// A band of supersampled rows: colour and depth per sample.
struct Band {
    /// The first supersampled row: one above the band's own rows, except
    /// at the top, so silhouettes can look across the band's edge.
    y0: usize,
    rows: usize,
    width: usize,
    color: Vec<Rgb>,
    depth: Vec<f32>,
    /// The nearest ghost's colour and depth at each sample; empty when
    /// there are no ghosts.
    ghost: Vec<Rgb>,
    ghost_depth: Vec<f32>,
    /// Where translucent and glass samples stop: the model's depth,
    /// brought forward by the opaque lines drawn over it. Empty when
    /// nothing is either.
    stop: Vec<f32>,
    /// Each sample's translucent fragments; empty when nothing is
    /// translucent.
    frags: Vec<Vec<Frag>>,
    /// The glass over each sample ([`Geometry::xray`]): its faces' colours
    /// by their opacities, added up; the opacities; and how much shows
    /// through them all. Empty when nothing is glass, as the next two.
    glass: Vec<[f32; 5]>,
    /// The nearest glass at each sample.
    glass_depth: Vec<f32>,
    /// How strong glass's strongest line is at each sample.
    ink: Vec<f32>,
    /// The section planes, as caps are lit by them; `None` with none.
    section: Option<Section>,
    /// Whose cap each sample is, and in which plane ([`cap_of`]): 0 where
    /// it is none. Empty with no section planes.
    cap: Vec<u32>,
    /// What a section plane cuts of the solid being counted.
    inside: Vec<Inside>,
}

/// One solid at a sample while it is counted: the backs of its faces the
/// sight line meets once it has entered the kept side, less their fronts,
/// those another plane cuts away further on too. More backs, and it
/// enters the kept side inside the solid. Counted a solid at a time and never
/// judged by the nearest face of all: where two solids touch, one's back
/// lies on the other's front and neither is nearer (#2538).
#[derive(Clone, Copy, Debug)]
struct Inside {
    count: i32,
    /// Its nearest back counted, the depth its cap keeps, so a wall below
    /// the cut has its outline against it.
    back: f32,
    /// The plane the sight line enters the kept side through, if any.
    entry: Option<usize>,
}

impl Inside {
    const NONE: Inside = Inside {
        count: 0,
        back: f32::INFINITY,
        entry: None,
    };
}

/// The number of the first cap of the `i`th solid, one a plane following.
fn cap_of(i: usize) -> u32 {
    1 + (i * PLANES) as u32
}

/// What a band needs of the section planes to draw caps.
#[derive(Clone, Debug)]
struct Section {
    planes: Vec<CapPlane>,
    perspective: bool,
}

/// One section plane as caps see it: the eye's distance from it
/// (perspective), and how fast the view direction runs towards its cut
/// side.
#[derive(Clone, Copy, Debug)]
struct CapPlane {
    eye: f32,
    along: f32,
}

impl Section {
    /// Whether a sample with these distances is cut away.
    fn cuts(&self, d: &[f32; PLANES]) -> bool {
        d[..self.planes.len()].iter().any(|x| *x > 0.0)
    }

    /// How far on plane `k`'s cut side the sight line starts, through a
    /// sample `d` from it at depth `z`: from the eye, or in orthographic
    /// from the foot of the sample on the eye's plane.
    fn start(&self, k: usize, d: f32, z: f32) -> f32 {
        let p = &self.planes[k];
        if self.perspective {
            p.eye
        } else {
            d - z * p.along
        }
    }

    /// Where the sight line through a sample of depth `z` and plane
    /// distances `d` enters the kept side, before the sample: the last
    /// plane it crosses into it. `None` when it starts there,
    /// or another plane has cut away where it would enter.
    fn entry(&self, d: &[f32; PLANES], z: f32) -> Option<usize> {
        let from: [f32; PLANES] = std::array::from_fn(|k| match self.planes.get(k) {
            Some(_) => self.start(k, d[k], z),
            None => -1.0,
        });
        let mut best: Option<(f32, usize)> = None;
        for k in 0..self.planes.len() {
            if from[k] <= 0.0 || from[k] <= d[k] {
                continue;
            }
            let s = from[k] / (from[k] - d[k]);
            if best.is_none_or(|(b, _)| s > b) {
                best = Some((s, k));
            }
        }
        let (s, k) = best?;
        let gone =
            (0..self.planes.len()).any(|j| from[j] <= 0.0 && from[j] + s * (d[j] - from[j]) > 0.0);
        (!gone).then_some(k)
    }
}

/// How near a section plane, in metres, a face's corners all are when the
/// face lies in it: rounding, a tenth of the kernel's resolution.
const IN_PLANE: f32 = 1e-9;

/// A translucent sample: its depth, the order its triangle or line was
/// given in, its colour and its opacity.
#[derive(Clone, Copy, Debug)]
struct Frag {
    z: f32,
    order: u32,
    color: Rgb,
    alpha: f32,
}

impl Band {
    fn new(y0: usize, rows: usize, width: usize) -> Band {
        Band {
            y0,
            rows,
            width,
            color: vec![BACKGROUND; rows * width],
            depth: vec![f32::INFINITY; rows * width],
            ghost: Vec::new(),
            ghost_depth: Vec::new(),
            stop: Vec::new(),
            frags: Vec::new(),
            glass: Vec::new(),
            glass_depth: Vec::new(),
            ink: Vec::new(),
            section: None,
            cap: Vec::new(),
            inside: Vec::new(),
        }
    }

    /// Whether sample `i` is a cap.
    fn is_cap(&self, i: usize) -> bool {
        !self.cap.is_empty() && self.cap[i] != 0
    }

    /// [`Band::fill_with`] of the light at each corner.
    fn fill(
        &mut self,
        s: [Screen; 3],
        shade: [f32; 3],
        facing: Facing,
        mut put: impl FnMut(&mut Band, usize, f32, f32, bool, &[f32; PLANES]),
    ) {
        self.fill_with(
            s,
            shade.map(|x| [x]),
            facing,
            |b, i, z, [light], front, d| put(b, i, z, light, front, d),
        );
    }

    /// Calls `put(band, sample, depth, values, front)` for every sample a
    /// triangle covers that no section plane cuts away, as `facing` says:
    /// front-facing ones, back-facing ones (`front` false) where a section
    /// plane cuts, or back-facing ones only. The corners' `values` are
    /// interpolated between them.
    fn fill_with<const N: usize>(
        &mut self,
        s: [Screen; 3],
        values: [[f32; N]; 3],
        facing: Facing,
        mut put: impl FnMut(&mut Band, usize, f32, [f32; N], bool, &[f32; PLANES]),
    ) {
        // Counterclockwise from outside stays counterclockwise on screen,
        // which with y down has negative area: anything else faces away
        // or is edge-on, and isn't drawn. Swapping two corners makes the
        // area positive for the tests below.
        let area = (s[1].x - s[0].x) * (s[2].y - s[0].y) - (s[2].x - s[0].x) * (s[1].y - s[0].y);
        let planes = self.section.as_ref().map_or(0, |c| c.planes.len());
        let draws = match facing {
            Facing::Front => area < 0.0,
            Facing::Cut => area < 0.0 || (area > 0.0 && planes > 0),
            Facing::Back => area > 0.0,
        };
        if area == 0.0 || !draws {
            return;
        }
        let front = area < 0.0;
        let (s, values, area) = if front {
            ([s[0], s[2], s[1]], [values[0], values[2], values[1]], -area)
        } else {
            (s, values, area)
        };
        let min_y = s.iter().map(|v| v.y).fold(f32::INFINITY, f32::min);
        let max_y = s.iter().map(|v| v.y).fold(f32::NEG_INFINITY, f32::max);
        let min_x = s.iter().map(|v| v.x).fold(f32::INFINITY, f32::min);
        let max_x = s.iter().map(|v| v.x).fold(f32::NEG_INFINITY, f32::max);
        let y_lo = (min_y.floor().max(self.y0 as f32)) as usize;
        let y_hi = (max_y.ceil().min((self.y0 + self.rows) as f32)).max(0.0) as usize;
        let x_lo = min_x.floor().max(0.0) as usize;
        let x_hi = (max_x.ceil().min(self.width as f32)).max(0.0) as usize;
        let inv = [1.0 / s[0].w, 1.0 / s[1].w, 1.0 / s[2].w];
        for y in y_lo..y_hi {
            let py = y as f32 + 0.5;
            for x in x_lo..x_hi {
                let px = x as f32 + 0.5;
                let edge =
                    |a: Screen, b: Screen| (b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x);
                let w0 = edge(s[1], s[2]);
                let w1 = edge(s[2], s[0]);
                let w2 = edge(s[0], s[1]);
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let (b0, b1, b2) = (w0 / area, w1 / area, w2 / area);
                // Attributes over w interpolate linearly on screen.
                let iw = b0 * inv[0] + b1 * inv[1] + b2 * inv[2];
                let lerp = |a: [f32; 3]| {
                    (b0 * a[0] * inv[0] + b1 * a[1] * inv[1] + b2 * a[2] * inv[2]) / iw
                };
                let z = lerp([s[0].z, s[1].z, s[2].z]);
                let mut d = [-1.0; PLANES];
                if planes > 0 {
                    for (k, dk) in d.iter_mut().enumerate().take(planes) {
                        *dk = lerp([s[0].cut[k], s[1].cut[k], s[2].cut[k]]);
                    }
                    if d[..planes].iter().any(|x| *x > 0.0) {
                        continue;
                    }
                }
                let i = (y - self.y0) * self.width + x;
                let at = std::array::from_fn(|n| lerp(values.map(|v| v[n])));
                put(self, i, z, at, front, &d);
            }
        }
    }

    /// A triangle of a body that isn't counted, whose caps are numbered
    /// from `cap` and coloured `cut`.
    fn triangle(&mut self, s: [Screen; 3], shade: [f32; 3], color: Rgb, (cap, cut): (u32, Rgb)) {
        self.fill(s, shade, Facing::Cut, |b, i, z, light, front, d| {
            if z < b.depth[i] {
                b.depth[i] = z;
                if front {
                    b.color[i] = color.map(|c| c * light);
                    if !b.cap.is_empty() {
                        b.cap[i] = 0;
                    }
                } else if let Some(sec) = &b.section {
                    b.cap[i] = cap + sec.entry(d, z).unwrap_or(0) as u32;
                    b.color[i] = cut;
                }
            }
        });
    }

    /// Counts a triangle at each sample it covers past where
    /// the sight line enters the kept side: past every plane it starts on
    /// the cut side of. A sample on an edge is its triangle's by the edge's
    /// direction, so it is counted once of the two that share the edge,
    /// however rounded.
    fn count(&mut self, s: &[Screen; 3]) {
        let Some(sec) = &self.section else { return };
        let planes = sec.planes.len();
        let at = s.map(|v| [f64::from(v.x), f64::from(v.y)]);
        let side = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        // The same number from both sides of the edge, but for its sign.
        let edge = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| match a <= b {
            true => side(a, b, p),
            false => -side(b, a, p),
        };
        let area = side(at[0], at[1], at[2]);
        if area == 0.0 {
            return;
        }
        // As in `fill_with`: a front has negative area.
        let (o, by) = match area < 0.0 {
            true => ([0, 2, 1], -1),
            false => ([0, 1, 2], 1),
        };
        let (q, area) = (o.map(|k| at[k]), area.abs());
        let ends = [(q[1], q[2]), (q[2], q[0]), (q[0], q[1])];
        let mine = ends.map(|(a, b)| a < b);
        let inv = o.map(|k| 1.0 / f64::from(s[k].w));
        let [columns, rows] = self.around(s.iter().copied());
        for y in rows {
            // Only between where the row crosses the edges, and a sample
            // more: a long thin triangle covers little of its box.
            let row = y as f64 + 0.5;
            let mut span = [f64::INFINITY, f64::NEG_INFINITY];
            for (a, b) in ends {
                if (a[1] < row) != (b[1] < row) {
                    let x = a[0] + (row - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    span = [span[0].min(x), span[1].max(x)];
                } else if a[1] == row {
                    span = [span[0].min(a[0]), span[1].max(a[0])];
                }
            }
            let from = columns.start.max((span[0] - 1.5).max(0.0) as usize);
            let to = columns.end.min((span[1] + 1.5).max(0.0) as usize);
            for x in from..to {
                let p = [x as f64 + 0.5, row];
                let w = ends.map(|(a, b)| edge(a, b, p));
                if (0..3).any(|k| w[k] < 0.0 || (w[k] == 0.0 && !mine[k])) {
                    continue;
                }
                let b = [0, 1, 2].map(|k| w[k] / area * inv[k]);
                let iw = b[0] + b[1] + b[2];
                let lerp = |of: &dyn Fn(&Screen) -> f32| {
                    ((0..3).map(|c| b[c] * f64::from(of(&s[o[c]]))).sum::<f64>() / iw) as f32
                };
                let z = lerp(&|v| v.z);
                let mut d = [-1.0; PLANES];
                for (k, d) in d.iter_mut().enumerate().take(planes) {
                    *d = lerp(&|v| v.cut[k]);
                }
                if (0..planes).any(|k| d[k] > 0.0 && sec.start(k, d[k], z) > 0.0) {
                    continue;
                }
                let c = &mut self.inside[(y - self.y0) * self.width + x];
                c.count += by;
                if by > 0 && z < c.back {
                    (c.back, c.entry) = (z, sec.entry(&d, z));
                }
            }
        }
    }

    /// Draws the caps of the solid counted, numbered from `cap` and
    /// coloured `cut`, all of it on the columns and rows `at`, and forgets
    /// it for the next.
    fn cap_solid(&mut self, at: [core::ops::Range<usize>; 2], (cap, cut): (u32, Rgb)) {
        for y in at[1].clone() {
            for i in at[0].clone().map(|x| (y - self.y0) * self.width + x) {
                let c = std::mem::replace(&mut self.inside[i], Inside::NONE);
                // Where solids overlap, the first of them ([`first_shown`]).
                if let (Some(plane), true, 0) = (c.entry, c.count > 0, self.cap[i]) {
                    (self.depth[i], self.color[i]) = (c.back, cut);
                    self.cap[i] = cap + plane as u32;
                }
            }
        }
    }

    /// A solid's front, once every cap is drawn: a cap is all there is to
    /// see where it is.
    fn front_triangle(&mut self, s: [Screen; 3], shade: [f32; 3], color: Rgb) {
        self.fill(s, shade, Facing::Front, |b, i, z, light, _, _| {
            if z < b.depth[i] && b.cap[i] == 0 {
                b.depth[i] = z;
                b.color[i] = color.map(|c| c * light);
            }
        });
    }

    /// The columns and rows of this band that `corners` lie between.
    fn around(&self, corners: impl Iterator<Item = Screen>) -> [core::ops::Range<usize>; 2] {
        let mut b = [[f32::INFINITY, f32::NEG_INFINITY]; 2];
        for c in corners {
            for (b, x) in b.iter_mut().zip([c.x, c.y]) {
                *b = [b[0].min(x), b[1].max(x)];
            }
        }
        let range = |[lo, hi]: [f32; 2], from: usize, to: usize| {
            let from = lo.floor().max(from as f32) as usize;
            from..(hi.ceil().min(to as f32).max(0.0) as usize).max(from)
        };
        [
            range(b[0], 0, self.width),
            range(b[1], self.y0, self.y0 + self.rows),
        ]
    }

    /// A sheet's triangle: its front lit as a solid's, its back lit by
    /// `back` (its normal flipped) in the tinted colour; neither is a cap.
    fn sheet_triangle(&mut self, s: [Screen; 3], front: [f32; 3], back: [f32; 3], color: Rgb) {
        let tinted: Rgb =
            [0, 1, 2].map(|k| color[k] * (1.0 - SHEET_TINT) + SHEET_BACK[k] * SHEET_TINT);
        for (shade, facing, c) in [(front, Facing::Front, color), (back, Facing::Back, tinted)] {
            self.fill(s, shade, facing, |b, i, z, light, _, _| {
                if z < b.depth[i] {
                    b.depth[i] = z;
                    b.color[i] = c.map(|x| x * light);
                    if !b.cap.is_empty() {
                        b.cap[i] = 0;
                    }
                }
            });
        }
    }

    /// A ghost triangle: kept where it is the nearest ghost and nothing
    /// of the model is in front of it, pushed back a little.
    fn ghost_triangle(&mut self, s: [Screen; 3], shade: [f32; 3], color: Rgb) {
        self.fill(s, shade, Facing::Front, |b, i, z, light, _, _| {
            let z = z + GHOST_PUSH * z.abs();
            if z < b.depth[i] && z < b.ghost_depth[i] && !b.is_cap(i) {
                b.ghost_depth[i] = z;
                b.ghost[i] = color.map(|c| c * light);
            }
        });
    }

    /// A translucent triangle: a fragment wherever nothing opaque is in
    /// front of it.
    fn translucent_triangle(
        &mut self,
        s: [Screen; 3],
        shade: [f32; 3],
        color: Rgb,
        alpha: f32,
        order: u32,
    ) {
        self.fill(s, shade, Facing::Front, |b, i, z, light, _, _| {
            if z < b.stop[i] && !b.is_cap(i) {
                b.frags[i].push(Frag {
                    z,
                    order,
                    color: color.map(|c| c * light),
                    alpha,
                });
            }
        });
    }

    /// Blends each sample's translucent fragments over it, back to front.
    fn blend_translucent(&mut self) {
        for (i, list) in self.frags.iter_mut().enumerate() {
            if list.is_empty() {
                continue;
            }
            list.sort_by(|a, b| b.z.total_cmp(&a.z).then(a.order.cmp(&b.order)));
            let mut c = self.color[i];
            for f in list.iter() {
                c = [0, 1, 2].map(|k| c[k] + f.alpha * (f.color[k] - c[k]));
            }
            self.color[i] = c;
        }
    }

    /// A see-through body's triangle, the light and the opacity at each
    /// corner: added to the glass wherever nothing opaque is in front of
    /// it.
    fn glass_triangle(
        &mut self,
        s: [Screen; 3],
        light: [f32; 3],
        alpha: [f32; 3],
        facing: Facing,
        color: Rgb,
    ) {
        let values = [0, 1, 2].map(|k| [light[k], alpha[k]]);
        self.fill_with(s, values, facing, |b, i, z, [light, a], _, _| {
            if z < b.stop[i] && !b.is_cap(i) {
                let g = &mut b.glass[i];
                for k in 0..3 {
                    g[k] += color[k] * light * a;
                }
                g[3] += a;
                g[4] *= 1.0 - a;
                b.glass_depth[i] = b.glass_depth[i].min(z);
            }
        });
    }

    /// Lays each sample's glass over it, covering at most [`XRAY_COVER`].
    fn blend_glass(&mut self) {
        for (c, g) in self.color.iter_mut().zip(&self.glass) {
            if g[3] > 0.0 {
                let most = (1.0 - g[4]).min(XRAY_COVER);
                *c = mix(*c, [0, 1, 2].map(|k| g[k] / g[3]), most);
            }
        }
    }

    /// Fades glass's lines where they crowd together ([`XRAY_CROWD`]): the
    /// band holds the rows this looks at outside its own. An ink has 24
    /// bits below 1 and none is under `2^-8`, so a band's sums are exact,
    /// wherever it starts.
    fn thin_ink(&mut self) {
        let (w, h, reach) = (self.width, self.rows, XRAY_REACH * SS);
        let mut sums = vec![0.0f64; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0.0;
            for x in 0..w {
                row += f64::from(self.ink[y * w + x]);
                sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
            }
        }
        let at = |x: usize, y: usize| sums[y * (w + 1) + x];
        for (i, a) in self.ink.iter_mut().enumerate().filter(|(_, a)| **a > 0.0) {
            let (x, y) = (i % w, i / w);
            let (x0, x1) = (x.saturating_sub(reach), (x + reach + 1).min(w));
            let (y0, y1) = (y.saturating_sub(reach), (y + reach + 1).min(h));
            let sum = at(x1, y1) - at(x0, y1) - at(x1, y0) + at(x0, y0);
            let covered = (sum / ((x1 - x0) * (y1 - y0)) as f64) as f32;
            if covered > XRAY_CROWD {
                *a *= XRAY_CROWD / covered;
            }
        }
    }

    /// Lays each sample's strongest glass line over it.
    fn blend_ink(&mut self) {
        for (c, a) in self.color.iter_mut().zip(&self.ink) {
            if *a > 0.0 {
                *c = mix(*c, EDGE, *a);
            }
        }
    }

    /// Mixes each sample's nearest ghost into it.
    fn blend_ghosts(&mut self) {
        for (i, gz) in self.ghost_depth.iter().enumerate() {
            if gz.is_finite() {
                let (c, g) = (self.color[i], self.ghost[i]);
                self.color[i] = [0, 1, 2].map(|k| c[k] + GHOST_ALPHA * (g[k] - c[k]));
            }
        }
    }
}

/// How a line is drawn.
#[derive(Clone, Copy)]
enum Ink {
    /// Over what it lies on, in its colour.
    Solid,
    /// On a translucent face: fragments of this opacity and order.
    Faint(f32, u32),
    /// A see-through body's, this strong: into [`Band::ink`].
    Glass(f32),
}

impl Band {
    /// A line segment `width` samples wide, drawn where it isn't behind a
    /// surface (with a little slack, so lines on a surface show).
    fn segment(&mut self, a: Screen, b: Screen, half: f32, color: Rgb, ink: Ink) {
        let lo_y = (a.y.min(b.y) - half).floor().max(self.y0 as f32) as usize;
        let hi_y = ((a.y.max(b.y) + half)
            .ceil()
            .min((self.y0 + self.rows) as f32))
        .max(0.0) as usize;
        let lo_x = (a.x.min(b.x) - half).floor().max(0.0) as usize;
        let hi_x = ((a.x.max(b.x) + half).ceil().min(self.width as f32)).max(0.0) as usize;
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        for y in lo_y..hi_y {
            let py = y as f32 + 0.5;
            for x in lo_x..hi_x {
                let px = x as f32 + 0.5;
                let t = if len2 > 0.0 {
                    (((px - a.x) * dx + (py - a.y) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (cx, cy) = (a.x + t * dx - px, a.y + t * dy - py);
                if cx * cx + cy * cy > half * half {
                    continue;
                }
                // Depth along the segment, interpolated over w.
                let iw = (1.0 - t) / a.w + t / b.w;
                let z = ((1.0 - t) * a.z / a.w + t * b.z / b.w) / iw;
                let i = (y - self.y0) * self.width + x;
                let slack = 4e-3 * z.abs() + 1e-9;
                if z > self.depth[i] + slack {
                    continue;
                }
                if let Some(sec) = &self.section {
                    let d =
                        [0, 1, 2].map(|k| ((1.0 - t) * a.cut[k] / a.w + t * b.cut[k] / b.w) / iw);
                    if sec.cuts(&d) || self.cap[i] != 0 {
                        continue;
                    }
                }
                match ink {
                    Ink::Solid => {
                        self.color[i] = color;
                        if !self.stop.is_empty() {
                            self.stop[i] = self.stop[i].min(z);
                        }
                    }
                    // In front of the translucent face it lies on.
                    Ink::Faint(alpha, order) => self.frags[i].push(Frag {
                        z: z - 4e-3 * z.abs() - 1e-9,
                        order,
                        color,
                        alpha,
                    }),
                    Ink::Glass(strength) => {
                        let inside = z > self.glass_depth[i] + GLASS_SLACK * z.abs();
                        let a = strength * if inside { XRAY_INSIDE } else { 1.0 };
                        self.ink[i] = self.ink[i].max(a);
                    }
                }
            }
        }
    }
}

impl Band {
    /// A polyline, dashed or not, on a screen `size` samples big.
    fn line(&mut self, l: &Line, screen: &[Option<Screen>], ink: Ink, size: [usize; 2]) {
        let half = l.width * SS as f32 / 2.0;
        let pts: Vec<Option<Screen>> = l.points.iter().map(|p| screen[*p as usize]).collect();
        if let [Some(p)] = pts[..] {
            self.segment(p, p, half, l.color, ink);
        }
        if l.dash {
            // Each run of points in front of the eye is dashed on its own.
            let [on, off] = DASH.map(|d| d * SS as f32);
            for run in pts.split(Option::is_none) {
                let run: Vec<Screen> = run.iter().flatten().copied().collect();
                let size = [size[0] as f32, size[1] as f32];
                for (p, q) in dashes(&run, on, off, size, half + 1.0) {
                    self.segment(p, q, half, l.color, ink);
                }
            }
            return;
        }
        for pair in pts.windows(2) {
            if let [Some(p), Some(q)] = pair {
                self.segment(*p, *q, half, l.color, ink);
            }
        }
    }
}

impl Band {
    /// One overlay item: every sample it covers blended once with its
    /// colour, with no depth or section test.
    fn overlay(&mut self, item: &Overlay, screen: &[Option<Screen>]) {
        let mut hit: Vec<usize> = Vec::new();
        let rows = self.y0..self.y0 + self.rows;
        let cover = |b: &Band, x: usize, y: usize, hit: &mut Vec<usize>| {
            if rows.contains(&y) && x < b.width {
                hit.push((y - b.y0) * b.width + x);
            }
        };
        let (color, alpha) = match item {
            Overlay::Line {
                points,
                color,
                alpha,
            } => {
                let half = MARK_WIDTH * SS as f32 / 2.0;
                let pts: Vec<Screen> = points.iter().filter_map(|p| screen[*p as usize]).collect();
                let pairs: Vec<(Screen, Screen)> = match pts.as_slice() {
                    [p] => vec![(*p, *p)],
                    _ => pts.windows(2).map(|w| (w[0], w[1])).collect(),
                };
                for (a, b) in pairs {
                    let lo_y = (a.y.min(b.y) - half).floor().max(0.0) as usize;
                    let hi_y = (a.y.max(b.y) + half).ceil().max(0.0) as usize;
                    let lo_x = (a.x.min(b.x) - half).floor().max(0.0) as usize;
                    let hi_x = (a.x.max(b.x) + half).ceil().max(0.0) as usize;
                    let (dx, dy) = (b.x - a.x, b.y - a.y);
                    let len2 = dx * dx + dy * dy;
                    for y in lo_y.max(self.y0)..hi_y.min(self.y0 + self.rows) {
                        for x in lo_x..hi_x.min(self.width) {
                            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                            let t = if len2 > 0.0 {
                                (((px - a.x) * dx + (py - a.y) * dy) / len2).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let (cx, cy) = (a.x + t * dx - px, a.y + t * dy - py);
                            if cx * cx + cy * cy <= half * half {
                                cover(self, x, y, &mut hit);
                            }
                        }
                    }
                }
                (*color, *alpha)
            }
            Overlay::Head {
                from,
                tip,
                color,
                alpha,
            } => {
                let (Some(f), Some(t)) = (screen[*from as usize], screen[*tip as usize]) else {
                    return;
                };
                let (dx, dy) = (t.x - f.x, t.y - f.y);
                let len = (dx * dx + dy * dy).sqrt();
                if len == 0.0 {
                    return;
                }
                let (ux, uy) = (dx / len, dy / len);
                let ss = SS as f32;
                let (bx, by) = (t.x - ux * HEAD_LENGTH * ss, t.y - uy * HEAD_LENGTH * ss);
                let (nx, ny) = (-uy * HEAD_HALF * ss, ux * HEAD_HALF * ss);
                let tri = [(t.x, t.y), (bx + nx, by + ny), (bx - nx, by - ny)];
                let lo_y = tri
                    .iter()
                    .map(|p| p.1)
                    .fold(f32::INFINITY, f32::min)
                    .floor()
                    .max(0.0) as usize;
                let hi_y = tri
                    .iter()
                    .map(|p| p.1)
                    .fold(f32::NEG_INFINITY, f32::max)
                    .ceil()
                    .max(0.0) as usize;
                let lo_x = tri
                    .iter()
                    .map(|p| p.0)
                    .fold(f32::INFINITY, f32::min)
                    .floor()
                    .max(0.0) as usize;
                let hi_x = tri
                    .iter()
                    .map(|p| p.0)
                    .fold(f32::NEG_INFINITY, f32::max)
                    .ceil()
                    .max(0.0) as usize;
                for y in lo_y.max(self.y0)..hi_y.min(self.y0 + self.rows) {
                    for x in lo_x..hi_x.min(self.width) {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let e = |a: (f32, f32), b: (f32, f32)| {
                            (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0)
                        };
                        let w = [e(tri[1], tri[2]), e(tri[2], tri[0]), e(tri[0], tri[1])];
                        if w.iter().all(|w| *w >= 0.0) || w.iter().all(|w| *w <= 0.0) {
                            cover(self, x, y, &mut hit);
                        }
                    }
                }
                (*color, *alpha)
            }
        };
        hit.sort_unstable();
        hit.dedup();
        for i in hit {
            let c = self.color[i];
            self.color[i] = [0, 1, 2].map(|k| c[k] + alpha * (color[k] - c[k]));
        }
    }
}

/// The point a fraction `t` along `a`..`b` on screen, its depth
/// interpolated over w as [`Band::segment`] does.
fn between(a: Screen, b: Screen, t: f32) -> Screen {
    let iw = (1.0 - t) / a.w + t / b.w;
    Screen {
        x: a.x + t * (b.x - a.x),
        y: a.y + t * (b.y - a.y),
        z: ((1.0 - t) * a.z / a.w + t * b.z / b.w) / iw,
        w: 1.0 / iw,
        cut: [0, 1, 2].map(|k| ((1.0 - t) * a.cut[k] / a.w + t * b.cut[k] / b.w) / iw),
    }
}

/// Where `t` along `a`..`b` is on screen, worked out in f64: the ends of
/// a segment cut down to the screen, which may lie far outside it.
fn between_far(a: Screen, b: Screen, t: f64) -> Screen {
    let lerp = |p: f32, q: f32| f64::from(p) + t * (f64::from(q) - f64::from(p));
    let (aw, bw) = (f64::from(a.w), f64::from(b.w));
    let iw = (1.0 - t) / aw + t / bw;
    let z = ((1.0 - t) * f64::from(a.z) / aw + t * f64::from(b.z) / bw) / iw;
    let cut = |k: usize| ((1.0 - t) * f64::from(a.cut[k]) / aw + t * f64::from(b.cut[k]) / bw) / iw;
    Screen {
        x: lerp(a.x, b.x) as f32,
        y: lerp(a.y, b.y) as f32,
        z: z as f32,
        w: (1.0 / iw) as f32,
        cut: [0, 1, 2].map(|k| cut(k) as f32),
    }
}

/// The dashes of a polyline on screen: `on` samples drawn, `off` left
/// out, the pattern carried on along the whole polyline. Only what lies
/// within `margin` of a screen `size` big is dashed.
fn dashes(
    points: &[Screen],
    on: f32,
    off: f32,
    size: [f32; 2],
    margin: f32,
) -> Vec<(Screen, Screen)> {
    let mut out = Vec::new();
    // Where in the pattern the next point is.
    let mut phase = 0.0f32;
    let period = on + off;
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let full = (dx * dx + dy * dy).sqrt();
        // The pattern moves on over what isn't shown, before and after.
        let skip = |phase: f32, t: f64| {
            ((f64::from(phase) + t * f64::from(full)) % f64::from(period)) as f32
        };
        let shown = crate::sketch_view::on_screen(
            [a.x, a.y].map(f64::from),
            [b.x, b.y].map(f64::from),
            size.map(f64::from),
            f64::from(margin),
        );
        let Some((t0, t1)) = shown else {
            phase = skip(phase, 1.0);
            continue;
        };
        let (a, b, len) = if (t0, t1) == (0.0, 1.0) {
            (a, b, full)
        } else {
            phase = skip(phase, t0);
            let (a, b) = (between_far(a, b, t0), between_far(a, b, t1));
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            (a, b, (dx * dx + dy * dy).sqrt())
        };
        let mut s = 0.0f32;
        while s < len {
            let (drawn, left) = if phase < on {
                (true, on - phase)
            } else {
                (false, period - phase)
            };
            let step = left.min(len - s);
            if drawn {
                out.push((between(a, b, s / len), between(a, b, (s + step) / len)));
            }
            s += step;
            phase = (phase + step) % period;
        }
        if t1 < 1.0 {
            phase = skip(phase, 1.0 - t1);
        }
    }
    out
}

impl Band {
    /// A dark line round every cut face, inside it and an output pixel
    /// wide: against whatever else is beside it, another solid's cut face
    /// and its own in another plane too, whatever their colours.
    fn cut_lines(&mut self) {
        let (w, h) = (self.width, self.rows);
        for i in (0..self.cap.len()).filter(|i| self.cap[*i] != 0) {
            let (x, y) = (i % w, i / w);
            let near = [
                (x >= SS).then(|| i - SS),
                (x + SS < w).then_some(i + SS),
                (y >= SS).then(|| i - SS * w),
                (y + SS < h).then_some(i + SS * w),
            ];
            if near
                .into_iter()
                .flatten()
                .any(|j| self.cap[j] != self.cap[i])
            {
                self.color[i] = EDGE;
            }
        }
    }

    /// Darkens covered samples next to the background or to a surface much
    /// farther away.
    fn silhouettes(&mut self) {
        let (w, h) = (self.width, self.rows);
        let edge: Vec<bool> = (0..w * h)
            .map(|i| {
                let z = self.depth[i];
                if !z.is_finite() {
                    return false;
                }
                let (x, y) = (i % w, i / w);
                let mut near = Vec::with_capacity(4);
                if x > 0 {
                    near.push(i - 1);
                }
                if x + 1 < w {
                    near.push(i + 1);
                }
                if y > 0 {
                    near.push(i - w);
                }
                if y + 1 < h {
                    near.push(i + w);
                }
                // A cap shows its outline only against the background: the
                // back faces behind it meet at depths of no interest.
                if self.is_cap(i) {
                    return near.iter().any(|&j| !self.depth[j].is_finite());
                }
                near.iter()
                    .any(|&j| self.depth[j] > z + 0.02 * z.abs() + 1e-6)
            })
            .collect();
        for (i, e) in edge.into_iter().enumerate() {
            if e {
                self.color[i] = EDGE;
            }
        }
    }
}

/// Which way round a triangle is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Facing {
    /// Facing the eye only.
    Front,
    /// Facing the eye, and away from it where a section plane cuts (a cap).
    Cut,
    /// Facing away from the eye only.
    Back,
}

/// Lighting at a corner: ambient plus diffuse.
fn shade(n: [f32; 3], light: [f32; 3]) -> f32 {
    let d = n[0] * light[0] + n[1] * light[1] + n[2] * light[2];
    AMBIENT + DIFFUSE * d.max(0.0)
}

/// `a` of `to` over `from`, mixed as light and not as display values, so
/// glass and its lines are as strong here as in the window (which mixes on
/// the graphics card). A square root stands in for the display's curve:
/// within a hundredth or so of it, exact on every platform, and cheap.
fn mix(from: Rgb, to: Rgb, a: f32) -> Rgb {
    [0, 1, 2].map(|k| {
        let (f, t) = (from[k] * from[k], to[k] * to[k]);
        (f + a * (t - f)).max(0.0).sqrt()
    })
}

fn to_u8(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Where solids overlap, a section shows the one of the least surface: a
/// pin pressed into a hole too small for it is seen whole. Of two as
/// large, the one whose first corner is lower, then farther back, then
/// farther left. Never the nearer, which would change over the overlap and
/// with the view, nor the order they are drawn in. The least of these keys
/// shows; `triangles` are a solid's, each by its corners.
pub fn first_shown(triangles: impl Iterator<Item = [[f64; 3]; 3]>) -> (u32, [i64; 3]) {
    let mut area = 0.0;
    let mut first = None;
    for [a, b, c] in triangles {
        first.get_or_insert(a);
        let n = cross(sub(b, a), sub(c, a));
        area += dot(n, n).sqrt();
    }
    // A positive float's bits are in its order.
    (
        (area as f32).to_bits(),
        first_shown_at(first.unwrap_or_default()),
    )
}

/// The rest of [`first_shown`]'s key, of a solid's first corner: to the
/// nearest micrometre.
pub fn first_shown_at([x, y, z]: [f64; 3]) -> [i64; 3] {
    [z, y, x].map(|v| (v * 1e6).round() as i64)
}

/// `geometry`'s positions on the screen, `ss` samples to a unit, with how
/// far each is on every plane's cut side. A solid the planes leave nothing
/// of, but perhaps a face lying in one, is cut away whole, its edges too:
/// no other body has its positions (#2538).
fn on_screen(
    geometry: &Geometry,
    view: &View,
    planes: &[crate::section::Plane],
    ss: f32,
) -> Vec<Option<Screen>> {
    let mut screen: Vec<Option<Screen>> = geometry
        .positions
        .iter()
        .map(|p| {
            let mut s = view.project(*p)?;
            s.x /= ss;
            s.y /= ss;
            for (k, plane) in planes.iter().enumerate() {
                s.cut[k] = plane.distance(*p) as f32;
            }
            Some(s)
        })
        .collect();
    for r in geometry.solids.iter().filter(|r| r.closed) {
        let at = || (geometry.triangles[r.triangles.clone()].iter()).flat_map(|t| t.p);
        for (k, plane) in planes.iter().enumerate() {
            let d = |p: u32| plane.distance(geometry.positions[p as usize]) as f32;
            if at().all(|p| d(p) >= -IN_PLANE) {
                for p in at() {
                    if let Some(s) = &mut screen[p as usize] {
                        s.cut[k] = 1.0;
                    }
                }
            }
        }
    }
    screen
}

/// Renders `geometry` seen by `camera` into a `width`×`height` image.
pub fn render(
    geometry: &Geometry,
    camera: &Camera,
    width: u32,
    height: u32,
    options: Options,
) -> Result<Image> {
    check_size(width, height)?;
    camera.check()?;
    let view = View::new(camera, width, height);
    let planes = &geometry.sections[..geometry.sections.len().min(PLANES)];
    let screen = on_screen(geometry, &view, planes, 1.0);
    let light = view.light();
    let section = (!planes.is_empty()).then(|| Section {
        planes: planes
            .iter()
            .map(|p| CapPlane {
                eye: p.distance(view.eye) as f32,
                along: dot(p.normal, view.forward) as f32,
            })
            .collect(),
        perspective: view.perspective,
    });
    // The solids a plane passes through and none cuts away whole: only
    // they have caps. In the order they show where they overlap.
    let mut crossed: Vec<_> = (geometry.solids.iter().enumerate())
        .filter(|(_, r)| r.closed)
        .filter(|(_, r)| {
            let r = &r.triangles;
            let side = |k: usize| {
                let cut = || {
                    (geometry.triangles[r.clone()].iter().flat_map(|t| t.p))
                        .map(|p| planes[k].distance(geometry.positions[p as usize]) as f32)
                };
                [cut().any(|d| d > IN_PLANE), cut().any(|d| d < -IN_PLANE)]
            };
            let sides: Vec<_> = (0..planes.len()).map(side).collect();
            sides.contains(&[true; 2]) && sides.iter().all(|[_, kept]| *kept)
        })
        .collect();
    crossed.sort_by_cached_key(|(_, r)| {
        let t = &geometry.triangles[r.triangles.clone()];
        first_shown(
            t.iter()
                .map(|t| t.p.map(|p| geometry.positions[p as usize])),
        )
    });
    // A triangle's corners, unless one is behind the eye or a plane cuts
    // all three away. A face lying in a plane is its solid's whole outside
    // there: kept with the solid, or cut away with it.
    let corners = |t: &Triangle| {
        let mut s = [
            screen[t.p[0] as usize]?,
            screen[t.p[1] as usize]?,
            screen[t.p[2] as usize]?,
        ];
        for (k, plane) in planes.iter().enumerate() {
            if s.iter().all(|s| s.cut[k].abs() <= IN_PLANE) {
                if dot(plane.normal, t.n[0].map(f64::from)) < 0.0 {
                    return None;
                }
                s.iter_mut().for_each(|s| s.cut[k] = 0.0);
            }
        }
        let gone = (0..planes.len()).any(|k| s.iter().all(|s| s.cut[k] > 0.0));
        (!gone).then_some(s)
    };
    // The same for counting: a plane cuts a triangle away only where every
    // sight line to it starts on its cut side. Past one they leave the
    // kept side through, it still says what they are inside of.
    let counted = |t: &Triangle| {
        let mut s = [
            screen[t.p[0] as usize]?,
            screen[t.p[1] as usize]?,
            screen[t.p[2] as usize]?,
        ];
        let sec = section.as_ref()?;
        for (k, plane) in planes.iter().enumerate() {
            if s.iter().any(|s| sec.start(k, s.cut[k], s.z) <= 0.0) {
                continue;
            }
            if s.iter().all(|s| s.cut[k].abs() <= IN_PLANE) {
                if dot(plane.normal, t.n[0].map(f64::from)) < 0.0 {
                    return None;
                }
                s.iter_mut().for_each(|s| s.cut[k] = 0.0);
            }
            if s.iter().all(|s| s.cut[k] > 0.0) {
                return None;
            }
        }
        Some(s)
    };
    // What is counted of each, once for every band.
    let crossed: Vec<_> = (crossed.into_par_iter())
        .map(|(i, r)| {
            let t = geometry.triangles[r.triangles.clone()].iter();
            (
                t.filter_map(counted).collect::<Vec<_>>(),
                (cap_of(i), r.cut),
            )
        })
        .collect();
    let (w, h) = (width as usize, height as usize);
    let sw = w * SS;
    let mut strengths = vec![1.0f32; geometry.xray_lines.len()];
    for of in &geometry.xray_bodies {
        let corners = of.corners.map(|p| view.pixel(p).map(|(x, y)| [x, y]));
        if let Some(own) = strengths.get_mut(of.lines.clone()) {
            own.fill(xray_strength(corners, height as f32));
        }
    }
    let mut rgba = vec![0u8; w * h * 4];
    rgba.par_chunks_mut(BAND * w * 4)
        .enumerate()
        .for_each(|(band, out)| {
            let rows_out = out.len() / (w * 4);
            let own = band * BAND * SS;
            // Cut faces' lines look a whole output pixel across the edge.
            let more = if section.is_some() { SS } else { 1 };
            // And how crowded glass's lines are, as far as that looks.
            let more = match geometry.xray_lines.is_empty() {
                true => more,
                false => more.max(XRAY_REACH * SS),
            };
            let top = more.min(own);
            let bottom = more.min(h * SS - own - rows_out * SS);
            let mut b = Band::new(own - top, rows_out * SS + top + bottom, sw);
            if let Some(sec) = &section {
                b.cap = vec![0; b.color.len()];
                b.section = Some(sec.clone());
                b.inside = vec![Inside::NONE; b.color.len()];
            }
            let lit = |t: &Triangle| t.n.map(|n| shade(n, light));
            // The caps first, a solid at a time, then the solids' fronts.
            for (solid, cap) in &crossed {
                let at = b.around(solid.iter().copied().flatten());
                if at[1].is_empty() {
                    continue;
                }
                for s in solid {
                    if !b.around(s.iter().copied())[1].is_empty() {
                        b.count(s);
                    }
                }
                b.cap_solid(at, *cap);
            }
            let mut solids = geometry.solids.iter().enumerate().peekable();
            for (i, t) in geometry.triangles.iter().enumerate() {
                while solids.next_if(|(_, r)| r.triangles.end <= i).is_some() {}
                let of = solids.peek().filter(|(_, r)| r.triangles.contains(&i));
                if let Some(s) = corners(t) {
                    match of {
                        Some((_, r)) if section.is_some() && r.closed => {
                            b.front_triangle(s, lit(t), t.color);
                        }
                        _ => {
                            let last = geometry.solids.len();
                            let cap =
                                of.map_or((cap_of(last), t.color), |(i, r)| (cap_of(*i), r.cut));
                            b.triangle(s, lit(t), t.color, cap);
                        }
                    }
                }
            }
            for t in &geometry.sheets {
                let (Some(a), Some(c), Some(d)) = (
                    screen[t.p[0] as usize],
                    screen[t.p[1] as usize],
                    screen[t.p[2] as usize],
                ) else {
                    continue;
                };
                let flip = |n: [f32; 3]| [-n[0], -n[1], -n[2]];
                let front = [0, 1, 2].map(|k| shade(t.n[k], light));
                let back = [0, 1, 2].map(|k| shade(flip(t.n[k]), light));
                b.sheet_triangle([a, c, d], front, back, t.color);
            }
            b.cut_lines();
            if options.silhouettes {
                b.silhouettes();
            }
            if !geometry.ghosts.is_empty() {
                let n = b.color.len();
                b.ghost = vec![BACKGROUND; n];
                b.ghost_depth = vec![f32::INFINITY; n];
                for t in &geometry.ghosts {
                    let (Some(a), Some(c), Some(d)) = (
                        screen[t.p[0] as usize],
                        screen[t.p[1] as usize],
                        screen[t.p[2] as usize],
                    ) else {
                        continue;
                    };
                    let s = [
                        shade(t.n[0], light),
                        shade(t.n[1], light),
                        shade(t.n[2], light),
                    ];
                    b.ghost_triangle([a, c, d], s, t.color);
                }
                b.blend_ghosts();
            }
            let glass = !geometry.translucent.is_empty() || !geometry.translucent_lines.is_empty();
            let xray = !geometry.xray.is_empty() || !geometry.xray_lines.is_empty();
            if glass || xray {
                b.stop = b.depth.clone();
            }
            if glass {
                b.frags = vec![Vec::new(); b.color.len()];
            }
            for l in &geometry.lines {
                b.line(l, &screen, Ink::Solid, [sw, h * SS]);
            }
            if glass {
                for (k, (t, alpha)) in geometry.translucent.iter().enumerate() {
                    let (Some(a), Some(c), Some(d)) = (
                        screen[t.p[0] as usize],
                        screen[t.p[1] as usize],
                        screen[t.p[2] as usize],
                    ) else {
                        continue;
                    };
                    let s = [
                        shade(t.n[0], light),
                        shade(t.n[1], light),
                        shade(t.n[2], light),
                    ];
                    b.translucent_triangle([a, c, d], s, t.color, *alpha, k as u32);
                }
                let after = geometry.translucent.len() as u32;
                for (k, (l, alpha)) in geometry.translucent_lines.iter().enumerate() {
                    b.line(
                        l,
                        &screen,
                        Ink::Faint(*alpha, after + k as u32),
                        [sw, h * SS],
                    );
                }
                b.blend_translucent();
            }
            if xray {
                b.glass = vec![[0.0, 0.0, 0.0, 0.0, 1.0]; b.color.len()];
                b.glass_depth = vec![f32::INFINITY; b.color.len()];
                b.ink = vec![0.0; b.color.len()];
                for g in &geometry.xray {
                    let t = &g.triangle;
                    let (Some(a), Some(c), Some(d)) = (
                        screen[t.p[0] as usize],
                        screen[t.p[1] as usize],
                        screen[t.p[2] as usize],
                    ) else {
                        continue;
                    };
                    let alpha = [0, 1, 2].map(|k| {
                        let p = geometry.positions[t.p[k] as usize];
                        view.glass(p, t.n[k]) * g.opacity
                    });
                    let lit = t.n.map(|n| shade(n, light));
                    b.glass_triangle([a, c, d], lit, alpha, Facing::Front, t.color);
                    if g.sheet {
                        let lit = t.n.map(|n| shade(n.map(|x| -x), light));
                        b.glass_triangle([a, c, d], lit, alpha, Facing::Back, t.color);
                    }
                }
                b.blend_glass();
                for (l, strength) in geometry.xray_lines.iter().zip(&strengths) {
                    b.line(l, &screen, Ink::Glass(*strength), [sw, h * SS]);
                }
                b.thin_ink();
                b.blend_ink();
            }
            for item in &geometry.overlay {
                b.overlay(item, &screen);
            }
            for (i, px) in out.chunks_mut(4).enumerate() {
                let (x, y) = (i % w, i / w);
                let mut sum = [0.0f32; 3];
                for dy in 0..SS {
                    for dx in 0..SS {
                        let c = b.color[(y * SS + dy + top) * sw + x * SS + dx];
                        for k in 0..3 {
                            sum[k] += c[k];
                        }
                    }
                }
                let n = (SS * SS) as f32;
                px.copy_from_slice(&[to_u8(sum[0] / n), to_u8(sum[1] / n), to_u8(sum[2] / n), 255]);
            }
        });
    let mut img = Image {
        width,
        height,
        rgba,
    };
    for l in &geometry.labels {
        if let Some((x, y)) = view.pixel(l.at) {
            img.text(x as i64 + 4, y as i64 - 12, &l.text);
        }
    }
    for l in &geometry.notes {
        if let Some((x, y)) = view.pixel(l.at) {
            img.note(x as i64 + 4, y as i64 - 12, &l.text);
        }
    }
    if options.triad {
        img.triad(&view);
    }
    Ok(img)
}

/// How far, in pixels, a pick pass reaches from an edge or a vertex: as
/// far as the window's picker.
pub const PICK_REACH: f32 = 6.0;

/// No entity at a pixel.
const NONE: u32 = u32::MAX;

/// What a pick pass ([`pick`]) found at each output pixel: the nearest
/// face, the nearest visible edge (or sketch curve) within
/// [`PICK_REACH`], and the nearest visible vertex (or sketch point)
/// within it, as indices into `names`.
#[derive(Clone, Debug)]
pub struct Picked {
    pub width: u32,
    pub height: u32,
    pub names: Vec<String>,
    pub(crate) face: Vec<u32>,
    pub(crate) edge: Vec<u32>,
    pub(crate) vertex: Vec<u32>,
}

impl Picked {
    fn index(&self, x: f32, y: f32) -> Option<usize> {
        let (x, y) = (x.floor(), y.floor());
        (x >= 0.0 && y >= 0.0 && x < self.width as f32 && y < self.height as f32)
            .then(|| y as usize * self.width as usize + x as usize)
    }

    fn named(&self, id: u32) -> Option<&str> {
        (id != NONE).then(|| self.names[id as usize].as_str())
    }

    /// The face at pixel `(x, y)` (output pixels, y down).
    pub fn face(&self, x: f32, y: f32) -> Option<&str> {
        self.index(x, y).and_then(|i| self.named(self.face[i]))
    }

    /// The edge within reach of `(x, y)`, else the face there.
    pub fn edge_or_face(&self, x: f32, y: f32) -> Option<&str> {
        let i = self.index(x, y)?;
        self.named(self.edge[i])
            .or_else(|| self.named(self.face[i]))
    }

    /// What the window's picker would pick at `(x, y)`: a vertex within
    /// reach, else an edge, else the face.
    pub fn top(&self, x: f32, y: f32) -> Option<&str> {
        let i = self.index(x, y)?;
        self.named(self.vertex[i])
            .or_else(|| self.named(self.edge[i]))
            .or_else(|| self.named(self.face[i]))
    }

    /// The faces with pixels whose centres lie inside `outline` (a
    /// polygon in output pixels, even-odd), with how many, most first,
    /// ties by name.
    pub fn faces_inside(&self, outline: &[(f32, f32)]) -> Vec<(String, usize)> {
        let mut counts: std::collections::BTreeMap<u32, usize> = Default::default();
        if outline.len() >= 3 {
            let lo_x = outline
                .iter()
                .map(|p| p.0)
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.0) as usize;
            let hi_x = (outline
                .iter()
                .map(|p| p.0)
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil() as usize)
                .min(self.width as usize);
            let lo_y = outline
                .iter()
                .map(|p| p.1)
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.0) as usize;
            let hi_y = (outline
                .iter()
                .map(|p| p.1)
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil() as usize)
                .min(self.height as usize);
            for y in lo_y..hi_y {
                let py = y as f32 + 0.5;
                for x in lo_x..hi_x {
                    let px = x as f32 + 0.5;
                    let mut inside = false;
                    for k in 0..outline.len() {
                        let (a, b) = (outline[k], outline[(k + 1) % outline.len()]);
                        if (a.1 > py) != (b.1 > py)
                            && px < a.0 + (py - a.1) / (b.1 - a.1) * (b.0 - a.0)
                        {
                            inside = !inside;
                        }
                    }
                    let f = self.face[y * self.width as usize + x];
                    if inside && f != NONE {
                        *counts.entry(f).or_default() += 1;
                    }
                }
            }
        }
        self.ranked(counts)
    }

    /// The edges (else faces) a polyline in output pixels passes over,
    /// sampled every half pixel and counted once a pixel, most first,
    /// ties by name.
    pub fn under(&self, polyline: &[(f32, f32)]) -> Vec<(String, usize)> {
        let mut counts: std::collections::BTreeMap<u32, usize> = Default::default();
        let mut last = None;
        let mut visit = |x: f32, y: f32| {
            if let Some(i) = self.index(x, y)
                && last != Some(i)
            {
                last = Some(i);
                let id = if self.edge[i] != NONE {
                    self.edge[i]
                } else {
                    self.face[i]
                };
                if id != NONE {
                    *counts.entry(id).or_default() += 1;
                }
            }
        };
        if let [p] = polyline {
            visit(p.0, p.1);
        }
        for w in polyline.windows(2) {
            let (a, b) = (w[0], w[1]);
            let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) * 2.0)
                .ceil()
                .max(1.0) as usize;
            for k in 0..=n {
                let t = k as f32 / n as f32;
                visit(a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
            }
        }
        self.ranked(counts)
    }

    /// Counts by name, most first, ties by name, at most
    /// `doc::redline::MAX_TOUCHES`.
    fn ranked(&self, counts: std::collections::BTreeMap<u32, usize>) -> Vec<(String, usize)> {
        let mut by: std::collections::BTreeMap<&str, usize> = Default::default();
        for (id, n) in counts {
            *by.entry(self.names[id as usize].as_str()).or_default() += n;
        }
        let mut out: Vec<(String, usize)> =
            by.into_iter().map(|(k, n)| (k.to_owned(), n)).collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out.truncate(crate::doc::redline::MAX_TOUCHES);
        out
    }
}

/// What a render of `geometry` from `camera` would draw at each output
/// pixel of a `width` × `height` image, by entity (`geometry.tags`; an
/// untagged geometry picks nothing). The same arithmetic as [`render`]'s
/// projection; one thread, so the same answer on any number.
pub fn pick(geometry: &Geometry, camera: &Camera, width: u32, height: u32) -> Result<Picked> {
    check_size(width, height)?;
    camera.check()?;
    let view = View::new(camera, width, height);
    let planes = &geometry.sections[..geometry.sections.len().min(PLANES)];
    let ss = SS as f32;
    let screen = on_screen(geometry, &view, planes, ss);
    let (w, h) = (width as usize, height as usize);
    let empty = Tags::default();
    let tags = geometry.tags.as_ref().unwrap_or(&empty);
    let cut = |d: &[f32; PLANES]| d[..planes.len()].iter().any(|x| *x > 0.0);
    let mut depth = vec![f32::INFINITY; w * h];
    let mut face = vec![NONE; w * h];
    for (runs, tris, both) in [
        (&tags.triangles, &geometry.triangles, false),
        (&tags.sheets, &geometry.sheets, true),
    ] {
        for (range, id) in runs {
            for t in &tris[range.clone()] {
                let (Some(a), Some(b), Some(c)) = (
                    screen[t.p[0] as usize],
                    screen[t.p[1] as usize],
                    screen[t.p[2] as usize],
                ) else {
                    continue;
                };
                // As `Band::fill`: counterclockwise from outside has
                // negative area on screen; a sheet is picked both ways.
                let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
                if area == 0.0 || (area > 0.0 && !both) {
                    continue;
                }
                let (s, area) = if area < 0.0 {
                    ([a, c, b], -area)
                } else {
                    ([a, b, c], area)
                };
                let lo_x = s
                    .iter()
                    .map(|v| v.x)
                    .fold(f32::INFINITY, f32::min)
                    .floor()
                    .max(0.0) as usize;
                let hi_x = (s
                    .iter()
                    .map(|v| v.x)
                    .fold(f32::NEG_INFINITY, f32::max)
                    .ceil()
                    .max(0.0) as usize)
                    .min(w);
                let lo_y = s
                    .iter()
                    .map(|v| v.y)
                    .fold(f32::INFINITY, f32::min)
                    .floor()
                    .max(0.0) as usize;
                let hi_y = (s
                    .iter()
                    .map(|v| v.y)
                    .fold(f32::NEG_INFINITY, f32::max)
                    .ceil()
                    .max(0.0) as usize)
                    .min(h);
                let inv = [1.0 / s[0].w, 1.0 / s[1].w, 1.0 / s[2].w];
                for y in lo_y..hi_y {
                    let py = y as f32 + 0.5;
                    for x in lo_x..hi_x {
                        let px = x as f32 + 0.5;
                        let edge = |p: Screen, q: Screen| {
                            (q.x - p.x) * (py - p.y) - (q.y - p.y) * (px - p.x)
                        };
                        let (w0, w1, w2) = (edge(s[1], s[2]), edge(s[2], s[0]), edge(s[0], s[1]));
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let (b0, b1, b2) = (w0 / area, w1 / area, w2 / area);
                        let iw = b0 * inv[0] + b1 * inv[1] + b2 * inv[2];
                        let lerp = |v: [f32; 3]| {
                            (b0 * v[0] * inv[0] + b1 * v[1] * inv[1] + b2 * v[2] * inv[2]) / iw
                        };
                        let mut d = [-1.0; PLANES];
                        for (k, dk) in d.iter_mut().enumerate().take(planes.len()) {
                            *dk = lerp([s[0].cut[k], s[1].cut[k], s[2].cut[k]]);
                        }
                        if cut(&d) {
                            continue;
                        }
                        let z = lerp([s[0].z, s[1].z, s[2].z]);
                        let i = y * w + x;
                        if z < depth[i] {
                            depth[i] = z;
                            face[i] = *id;
                        }
                    }
                }
            }
        }
    }
    // Edges and vertices: the nearest within reach whose own point isn't
    // behind a face (the slack `Band::segment` gives lines on surfaces).
    let near = |layer: &mut Vec<u32>, best: &mut Vec<f32>, a: Screen, b: Screen, id: u32| {
        let r = PICK_REACH;
        let lo_x = (a.x.min(b.x) - r).floor().max(0.0) as usize;
        let hi_x = ((a.x.max(b.x) + r).ceil().max(0.0) as usize).min(w);
        let lo_y = (a.y.min(b.y) - r).floor().max(0.0) as usize;
        let hi_y = ((a.y.max(b.y) + r).ceil().max(0.0) as usize).min(h);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        for y in lo_y..hi_y {
            let py = y as f32 + 0.5;
            for x in lo_x..hi_x {
                let px = x as f32 + 0.5;
                let t = if len2 > 0.0 {
                    (((px - a.x) * dx + (py - a.y) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (fx, fy) = (a.x + t * dx, a.y + t * dy);
                let d = ((fx - px) * (fx - px) + (fy - py) * (fy - py)).sqrt();
                if d > r {
                    continue;
                }
                let iw = (1.0 - t) / a.w + t / b.w;
                let z = ((1.0 - t) * a.z / a.w + t * b.z / b.w) / iw;
                let dist =
                    [0, 1, 2].map(|k| ((1.0 - t) * a.cut[k] / a.w + t * b.cut[k] / b.w) / iw);
                if cut(&dist) {
                    continue;
                }
                // The face at the edge's own point, not at the pixel.
                let (ex, ey) = (fx.floor(), fy.floor());
                if ex >= 0.0 && ey >= 0.0 && (ex as usize) < w && (ey as usize) < h {
                    let at = depth[ey as usize * w + ex as usize];
                    if z > at + 4e-3 * z.abs() + 1e-9 {
                        continue;
                    }
                }
                let i = y * w + x;
                let better = d < best[i]
                    || (d == best[i]
                        && layer[i] != NONE
                        && tags.names[id as usize] < tags.names[layer[i] as usize]);
                if better {
                    best[i] = d;
                    layer[i] = id;
                }
            }
        }
    };
    let (mut edge, mut edge_d) = (vec![NONE; w * h], vec![f32::INFINITY; w * h]);
    for (li, id) in &tags.lines {
        let pts: Vec<Option<Screen>> = geometry.lines[*li]
            .points
            .iter()
            .map(|p| screen[*p as usize])
            .collect();
        if let [Some(p)] = pts[..] {
            near(&mut edge, &mut edge_d, p, p, *id);
        }
        for pair in pts.windows(2) {
            if let [Some(p), Some(q)] = pair {
                near(&mut edge, &mut edge_d, *p, *q, *id);
            }
        }
    }
    let (mut vertex, mut vertex_d) = (vec![NONE; w * h], vec![f32::INFINITY; w * h]);
    for (p, id) in &tags.points {
        if let Some(s) = screen[*p as usize] {
            near(&mut vertex, &mut vertex_d, s, s, *id);
        }
    }
    Ok(Picked {
        width,
        height,
        names: tags.names.clone(),
        face,
        edge,
        vertex,
    })
}

impl Image {
    fn put(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return;
        }
        let i = ((y as u32 * self.width + x as u32) * 4) as usize;
        self.rgba[i..i + 3].copy_from_slice(&c);
    }

    /// A note: text with its top left at `(x, y)` on a box of the
    /// background, [`NOTE_BOX`] opaque.
    fn note(&mut self, x: i64, y: i64, s: &str) {
        let (w, h) = (8 * s.chars().count() as i64 + 6, 14);
        let bg = BACKGROUND.map(to_u8);
        for dy in 0..h {
            for dx in 0..w {
                let (px, py) = (x - 3 + dx, y - 3 + dy);
                if px < 0 || py < 0 || px >= self.width as i64 || py >= self.height as i64 {
                    continue;
                }
                let i = ((py as u32 * self.width + px as u32) * 4) as usize;
                for (k, b) in bg.iter().enumerate() {
                    let c = f32::from(self.rgba[i + k]);
                    self.rgba[i + k] = (c + NOTE_BOX * (f32::from(*b) - c)).round() as u8;
                }
            }
        }
        self.text(x, y, s);
    }

    /// ASCII text, dark on a white halo, its top left at `(x, y)`.
    fn text(&mut self, x: i64, y: i64, s: &str) {
        let glyph = |c: char| {
            let i = if c.is_ascii() {
                c as usize
            } else {
                b'?' as usize
            };
            font8x8::legacy::BASIC_LEGACY[i]
        };
        let on = |c: char, gx: i64, gy: i64| {
            (0..8).contains(&gx) && (0..8).contains(&gy) && glyph(c)[gy as usize] >> gx & 1 == 1
        };
        let white = [255, 255, 255];
        let dark = EDGE.map(to_u8);
        for (k, c) in s.chars().enumerate() {
            let ox = x + 8 * k as i64;
            for gy in -1..9 {
                for gx in -1..9 {
                    let near = (-1..=1).any(|dy| (-1..=1).any(|dx| on(c, gx + dx, gy + dy)));
                    if on(c, gx, gy) {
                        self.put(ox + gx, y + gy, dark);
                    } else if near {
                        self.put(ox + gx, y + gy, white);
                    }
                }
            }
        }
    }

    /// A line two pixels wide.
    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: [u8; 3]) {
        let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil() as i64).max(1);
        for k in 0..=steps {
            let t = k as f32 / steps as f32;
            let (x, y) = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                self.put(x as i64 + dx, y as i64 + dy, c);
            }
        }
    }

    /// The world axes as seen by the view, bottom left.
    fn triad(&mut self, view: &View) {
        let o = (28.0, self.height as f32 - 28.0);
        let axes = [
            ([1.0, 0.0, 0.0], [214, 48, 49], "X"),
            ([0.0, 1.0, 0.0], [39, 174, 96], "Y"),
            ([0.0, 0.0, 1.0], [41, 98, 255], "Z"),
        ];
        for (d, c, name) in axes {
            let (dx, dy) = view.direction(d);
            let tip = (o.0 + 20.0 * dx, o.1 + 20.0 * dy);
            self.line(o, tip, c);
            self.text(
                tip.0 as i64 + 2 * dx.signum() as i64 - 4,
                tip.1 as i64 - 4 + 4 * dy.signum() as i64,
                name,
            );
        }
    }
}

/// A path's or helix's pieces as one polyline in model space, each piece
/// cut until its chord lies within `chord` of the curve and turns no more
/// than `angle`: at least eight pieces of anything curved, halved while
/// they bow out or turn too far, sixteen times at most. Renders and
/// `path.get` draw paths through it.
pub fn path_polyline(chain: &crate::geometry::Chain, chord: f64, angle: f64) -> Vec<[f64; 3]> {
    let a = |p: ryukei::geom::Point3| [p.x, p.y, p.z];
    let mut points = Vec::new();
    for (k, b) in chain.pieces.iter().enumerate() {
        let c = &b.curve;
        let [t0, t1] = b.range;
        let first = if matches!(c, ryukei::geom::Curve::Line(_)) {
            1
        } else {
            8
        };
        let mut ts = Vec::new();
        for i in 0..first {
            let mut stack = vec![(
                t0 + (t1 - t0) * f64::from(i) / f64::from(first),
                t0 + (t1 - t0) * f64::from(i + 1) / f64::from(first),
                0u32,
            )];
            while let Some((u, w, depth)) = stack.pop() {
                let m = 0.5 * (u + w);
                let (pu, pw, pm) = (c.point(u), c.point(w), c.point(m));
                let bow = pm.distance(pu + (pw - pu) * 0.5);
                let turn = match (c.tangent(u), c.tangent(w)) {
                    (Some(x), Some(y)) => {
                        let (x, y) = (x.get(), y.get());
                        ryukei::math::atan2(x.cross(y).length(), x.dot(y))
                    }
                    _ => 0.0,
                };
                if depth < 16 && (bow > chord || turn > angle) {
                    stack.push((m, w, depth + 1));
                    stack.push((u, m, depth + 1));
                } else {
                    ts.push(w);
                }
            }
        }
        if k == 0 {
            points.push(a(c.point(t0)));
        }
        points.extend(ts.into_iter().map(|t| a(c.point(t))));
    }
    points
}

/// A chain's size: the diagonal of the box of its pieces' points at 17
/// samples each, so a path drawn on its own is cut for its own size.
pub fn chain_span(chain: &crate::geometry::Chain) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for b in &chain.pieces {
        let [t0, t1] = b.range;
        for i in 0..=16 {
            let p = b.curve.point(t0 + (t1 - t0) * f64::from(i) / 16.0);
            for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
                lo[k] = lo[k].min(x);
                hi[k] = hi[k].max(x);
            }
        }
    }
    if lo[0] > hi[0] {
        return 0.0;
    }
    let d = [0, 1, 2].map(|k| hi[k] - lo[k]);
    ryukei::math::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn tagged_cube() -> Geometry {
        let mut g = cube();
        let mut t = Tags::default();
        for f in 0..6 {
            let id = t.name(&format!("c/b/face{f}"));
            t.triangles.push((2 * f..2 * f + 2, id));
        }
        // The edge from corner 4 to 5 (y = 0, z = 1) and vertex 7 (1, 1, 1).
        g.lines.push(Line {
            points: vec![4, 5],
            color: EDGE,
            width: 1.0,
            dash: false,
        });
        let e = t.name("c/b/edge45");
        t.lines.push((0, e));
        let v = t.name("c/b/vertex7");
        t.points.push((7, v));
        g.tags = Some(t);
        g
    }

    fn ortho(eye: [f64; 3]) -> Camera {
        Camera {
            eye,
            target: [0.5, 0.5, 0.5],
            up: [0.0, 0.0, 1.0],
            projection: Projection::Orthographic { height: 3.0 },
        }
    }

    #[test]
    fn the_nearest_face_is_picked_and_the_background_is_nothing() {
        // From above: the top face (face1) fills the middle.
        let p = pick(
            &tagged_cube(),
            &ortho([0.5, 0.5, 5.0]).with_up([0.0, 1.0, 0.0]),
            300,
            300,
        )
        .unwrap();
        assert_eq!(p.face(150.0, 150.0), Some("c/b/face1"));
        assert_eq!(p.top(150.0, 150.0), Some("c/b/face1"));
        assert_eq!(p.face(2.0, 2.0), None);
    }

    #[test]
    fn an_edge_and_a_vertex_within_reach_win_over_the_face() {
        let cam = ortho([3.0, -4.0, 5.0]);
        let g = tagged_cube();
        let p = pick(&g, &cam, 400, 400).unwrap();
        let v = View::new(&cam, 400, 400);
        let (x, y) = v.pixel([1.0, 1.0, 1.0]).unwrap();
        assert_eq!(p.top(x + 2.0, y + 2.0), Some("c/b/vertex7"));
        let (x, y) = v.pixel([0.5, 0.0, 1.0]).unwrap();
        assert_eq!(p.top(x, y + 3.0), Some("c/b/edge45"));
        assert_eq!(p.edge_or_face(x, y + 3.0), Some("c/b/edge45"));
        // Farther than the reach the face shows again.
        assert_ne!(p.top(x, y + 30.0), Some("c/b/edge45"));
    }

    #[test]
    fn hidden_edges_and_cut_faces_are_not_picked() {
        // From behind and below, the front top edge (4–5) is behind the
        // cube: neither of its faces faces the eye.
        let cam = ortho([-3.0, 5.0, -5.0]);
        let p = pick(&tagged_cube(), &cam, 400, 400).unwrap();
        let (x, y) = View::new(&cam, 400, 400).pixel([0.5, 0.0, 1.0]).unwrap();
        assert_ne!(p.top(x, y + 1.0), Some("c/b/edge45"));
        // A plane cutting away the cube's upper half: from above, the
        // bottom face's inside isn't drawn (faces facing away), so nothing.
        let mut g = tagged_cube();
        g.sections.push(crate::section::Plane {
            origin_m: [0.0, 0.0, 0.5],
            normal: [0.0, 0.0, 1.0],
        });
        let p = pick(
            &g,
            &ortho([0.5, 0.5, 5.0]).with_up([0.0, 1.0, 0.0]),
            300,
            300,
        )
        .unwrap();
        assert_ne!(p.face(150.0, 150.0), Some("c/b/face1"));
    }

    #[test]
    fn faces_inside_an_outline_and_under_a_stroke_are_counted() {
        let cam = ortho([0.5, 0.5, 5.0]).with_up([0.0, 1.0, 0.0]);
        let p = pick(&tagged_cube(), &cam, 300, 300).unwrap();
        let square = [
            (100.0, 100.0),
            (200.0, 100.0),
            (200.0, 200.0),
            (100.0, 200.0),
        ];
        let inside = p.faces_inside(&square);
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].0, "c/b/face1");
        assert_eq!(inside[0].1, 100 * 100);
        let under = p.under(&[(0.0, 150.0), (300.0, 150.0)]);
        assert_eq!(under[0].0, "c/b/face1");
    }

    #[test]
    fn a_pick_is_the_same_on_one_thread_and_eight() {
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| {
                    let p = pick(&tagged_cube(), &ortho([3.0, -4.0, 5.0]), 200, 200).unwrap();
                    (p.face.clone(), p.edge.clone(), p.vertex.clone())
                })
        };
        assert_eq!(run(1), run(8));
    }

    #[test]
    fn overlay_lines_and_heads_are_drawn_over_the_model_and_never_cut() {
        let mut g = cube();
        let n = g.positions.len() as u32;
        // A line from behind the cube to in front of it, through it.
        g.positions.extend([[0.5, -2.0, 0.5], [0.5, 3.0, 0.5]]);
        g.overlay.push(Overlay::Line {
            points: vec![n, n + 1],
            color: [1.0, 0.0, 0.0],
            alpha: 1.0,
        });
        g.sections.push(crate::section::Plane {
            origin_m: [0.0, 0.0, 0.4],
            normal: [0.0, 0.0, 1.0],
        });
        let cam = camera([3.0, 0.5, 0.5]);
        let img = render(&g, &cam, 200, 200, bare()).unwrap();
        let v = View::new(&cam, 200, 200);
        let (x, y) = v.pixel([0.5, 0.5, 0.5]).unwrap();
        assert_eq!(
            &at(&img, x as u32, y as u32)[..3],
            &[255, 0, 0],
            "over the face"
        );
        // Half opaque: between the colour and what is behind.
        let mut g2 = cube();
        g2.positions.extend([[0.5, -2.0, 0.5], [0.5, 3.0, 0.5]]);
        g2.overlay.push(Overlay::Line {
            points: vec![n, n + 1],
            color: [1.0, 0.0, 0.0],
            alpha: 0.4,
        });
        let img = render(&g2, &cam, 200, 200, bare()).unwrap();
        let p = at(&img, x as u32, y as u32);
        assert!(p[0] > p[1] && p[1] > 0, "{p:?}");
    }

    #[test]
    fn an_arrowhead_is_filled_at_its_tip() {
        let mut g = Geometry::default();
        g.positions.extend([[0.5, 0.0, 0.5], [0.5, 1.0, 0.5]]);
        g.overlay.push(Overlay::Head {
            from: 0,
            tip: 1,
            color: [0.0, 0.0, 1.0],
            alpha: 1.0,
        });
        let cam = camera([3.0, 0.5, 0.5]);
        let img = render(&g, &cam, 200, 200, bare()).unwrap();
        let v = View::new(&cam, 200, 200);
        let (tx, ty) = v.pixel([0.5, 1.0, 0.5]).unwrap();
        let (fx, _) = v.pixel([0.5, 0.0, 0.5]).unwrap();
        // Just back from the tip, along the arrow, is the head.
        let back = if fx < tx { tx - 4.0 } else { tx + 4.0 };
        assert_eq!(&at(&img, back as u32, ty as u32)[..3], &[0, 0, 255]);
        // Past the tip is not.
        let past = if fx < tx { tx + 3.0 } else { tx - 3.0 };
        assert_ne!(&at(&img, past as u32, ty as u32)[..3], &[0, 0, 255]);
    }

    #[test]
    fn a_note_is_text_on_a_box() {
        let mut g = Geometry::default();
        g.notes.push(Label {
            at: [0.5, 0.5, 0.5],
            text: "2 mm".into(),
        });
        let cam = camera([3.0, 0.5, 0.5]);
        let img = render(&g, &cam, 200, 200, bare()).unwrap();
        let (x, y) = View::new(&cam, 200, 200).pixel([0.5, 0.5, 0.5]).unwrap();
        let dark = (0..40)
            .flat_map(|dx| (0..12).map(move |dy| (dx, dy)))
            .any(|(dx, dy)| at(&img, x as u32 + dx, y as u32 - 12 + dy)[0] < 100);
        assert!(dark, "the text is drawn");
    }

    #[test]
    fn nothing_on_the_glass_changes_no_pixel() {
        let cam = camera([3.0, -2.0, 2.5]);
        let a = render(&cube(), &cam, 160, 120, Options::default()).unwrap();
        let mut g = cube();
        g.overlay.clear();
        g.notes.clear();
        assert_eq!(
            render(&g, &cam, 160, 120, Options::default()).unwrap().rgba,
            a.rgba
        );
    }

    #[test]
    fn a_participants_colour_is_the_same_from_their_name() {
        assert_eq!(
            participant("dave (window 1)"),
            participant("dave (window 1)")
        );
        assert!(PARTICIPANTS.contains(&participant("agent")));
    }

    #[test]
    fn tags_are_kept_only_when_asked_and_cost_no_bytes() {
        let mut g = Geometry::default();
        assert!(g.tags.is_none());
        g.tags = Some(Tags::default());
        let t = g.tags.as_mut().unwrap();
        let a = t.name("p/b/aa");
        let b = t.name("p/b/bb");
        assert_eq!((a, b), (0, 1));
        assert_eq!(t.names, ["p/b/aa", "p/b/bb"]);
        assert_eq!(g.bytes(), 0);
    }

    #[test]
    fn geometry_counts_its_bytes() {
        use std::mem::size_of;
        let mut g = Geometry::default();
        assert_eq!(g.bytes(), 0);
        g.positions.extend([[0.0; 3]; 3]);
        g.triangles.push(Triangle {
            p: [0, 1, 2],
            n: [[0.0; 3]; 3],
            color: [0.0; 3],
        });
        g.lines.push(Line {
            points: vec![0, 1],
            color: [0.0; 3],
            width: 1.0,
            dash: false,
        });
        let want = 3 * size_of::<[f64; 3]>()
            + size_of::<Triangle>()
            + size_of::<Line>()
            + 2 * size_of::<u32>();
        assert_eq!(g.bytes(), want);
        // A running tally counts each line once, however often it asks.
        let mut t = Tally::default();
        assert_eq!(g.bytes_with(&mut t), want);
        assert_eq!(g.bytes_with(&mut t), want);
        g.lines.push(Line {
            points: vec![1, 2, 0],
            color: [0.0; 3],
            width: 1.0,
            dash: true,
        });
        assert_eq!(g.bytes_with(&mut t), g.bytes());
    }

    #[test]
    fn datums_are_laid_out_from_their_reports_sized_to_the_box() {
        let bounds = ([0.0, 0.0, 0.0], [0.02, 0.01, 0.005]);
        // A plane square to z at 8 mm: a square as wide as the box's
        // diagonal across it, outlined, its ID at a corner.
        let plane = DatumShape::from_report(&serde_json::json!({
            "kind": "plane", "origin_m": [0.0, 0.0, 0.008], "normal": [0.0, 0.0, 1.0],
            "x": [1.0, 0.0, 0.0]}))
        .unwrap();
        let d = datum_lines(&plane, bounds);
        let h = 0.5 * ryukei::math::sqrt(0.02 * 0.02 + 0.01 * 0.01);
        let c = d.square.unwrap();
        assert_eq!(c[0], [-h, -h, 0.008]);
        assert_eq!(c[2], [h, h, 0.008]);
        assert_eq!(d.lines, vec![(vec![c[0], c[1], c[2], c[3], c[0]], false)]);
        assert_eq!(d.label, c[2]);
        // An axis along y through x = 5 mm: dashed, across the box.
        let axis = DatumShape::from_report(&serde_json::json!({
            "kind": "axis", "origin_m": [0.005, 0.0, 0.0], "direction": [0.0, 1.0, 0.0]}))
        .unwrap();
        let d = datum_lines(&axis, bounds);
        let span = ryukei::math::sqrt(0.02 * 0.02 + 0.01 * 0.01 + 0.005 * 0.005);
        let t = 0.005;
        let (lo, hi) = (t - 0.5 * span, t + 0.5 * span);
        assert_eq!(
            d.lines,
            vec![(vec![[0.005, lo, 0.0], [0.005, hi, 0.0]], true)]
        );
        assert!(d.square.is_none());
        // A point: a cross, a millimetre each way at least.
        let d = datum_lines(
            &DatumShape::from_report(
                &serde_json::json!({"kind": "point", "origin_m": [0.0, 0.0, 0.0]}),
            )
            .unwrap(),
            ([0.0; 3], [0.0; 3]),
        );
        assert_eq!(d.lines.len(), 3);
        assert_eq!(d.lines[0].0, vec![[-0.001, 0.0, 0.0], [0.001, 0.0, 0.0]]);
        // What isn't a datum's report is none.
        assert_eq!(
            DatumShape::from_report(
                &serde_json::json!({"kind": "path", "origin_m": [0.0, 0.0, 0.0]})
            ),
            None
        );
    }

    /// A unit cube's six faces as twelve outward triangles.
    pub(crate) fn cube() -> Geometry {
        let positions: Vec<[f64; 3]> = (0..8)
            .map(|i| [(i & 1) as f64, (i >> 1 & 1) as f64, (i >> 2 & 1) as f64])
            .collect();
        // Each face: four corners counterclockwise from outside, and its
        // normal.
        let faces: [([u32; 4], [f32; 3]); 6] = [
            ([0, 2, 3, 1], [0.0, 0.0, -1.0]),
            ([4, 5, 7, 6], [0.0, 0.0, 1.0]),
            ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            ([2, 6, 7, 3], [0.0, 1.0, 0.0]),
            ([0, 4, 6, 2], [-1.0, 0.0, 0.0]),
            ([1, 3, 7, 5], [1.0, 0.0, 0.0]),
        ];
        let mut triangles = Vec::new();
        for (q, n) in faces {
            for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                triangles.push(Triangle {
                    p: t,
                    n: [n; 3],
                    color: SURFACE,
                });
            }
        }
        Geometry {
            positions,
            triangles,
            solids: vec![Solid {
                triangles: 0..12,
                closed: true,
                cut: CUT_TINTS[0],
            }],
            sheets: Vec::new(),
            lines: Vec::new(),
            labels: Vec::new(),
            ghosts: Vec::new(),
            translucent: Vec::new(),
            translucent_lines: Vec::new(),
            xray: Vec::new(),
            xray_lines: Vec::new(),
            xray_bodies: Vec::new(),
            sections: Vec::new(),
            overlay: Vec::new(),
            notes: Vec::new(),
            tags: None,
        }
    }

    /// A unit cube moved along x, as ghosts.
    fn moved(g: &mut Geometry, dx: f64, color: Rgb) {
        let plain = cube();
        let base = g.positions.len() as u32;
        g.positions
            .extend(plain.positions.iter().map(|p| [p[0] + dx, p[1], p[2]]));
        g.ghosts.extend(plain.triangles.iter().map(|t| Triangle {
            p: t.p.map(|i| base + i),
            n: t.n,
            color,
        }));
    }

    #[test]
    fn ghosts_tint_what_they_cover_and_hide_behind_the_model() {
        let c = camera([0.5, -5.0, 0.5]);
        let plain = render(&cube(), &c, 128, 64, bare()).unwrap();
        let mut g = cube();
        // One ghost exactly where the model is (pushed back, so hidden),
        // and one beside it, over the background.
        moved(&mut g, 0.0, COMPARE_GHOST);
        moved(&mut g, 1.5, COMPARE_REMOVED);
        let img = render(&g, &c, 128, 64, bare()).unwrap();
        assert_eq!(at(&img, 64, 32), at(&plain, 64, 32));
        let bg = BACKGROUND.map(to_u8);
        assert_eq!(&at(&plain, 97, 32)[..3], &bg);
        let px = at(&img, 97, 32);
        assert_ne!(&px[..3], &bg);
        // Removed red over the background's grey: more red than green.
        assert!(px[0] > px[1], "{px:?}");
    }

    #[test]
    fn ghosts_are_the_same_on_any_number_of_threads() {
        let mut g = cube();
        moved(&mut g, 0.6, COMPARE_GHOST);
        moved(&mut g, -0.7, COMPARE_REMOVED);
        let c = camera([2.0, -3.0, 1.5]);
        let one = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let many = rayon::ThreadPoolBuilder::new()
            .num_threads(7)
            .build()
            .unwrap();
        let a = one.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
        let b = many.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
        assert_eq!(a, b);
    }

    /// A unit cube moved along y, as translucent triangles of `color` and
    /// `alpha`.
    fn glass(g: &mut Geometry, dy: f64, color: Rgb, alpha: f32) {
        let plain = cube();
        let base = g.positions.len() as u32;
        g.positions
            .extend(plain.positions.iter().map(|p| [p[0], p[1] + dy, p[2]]));
        g.translucent.extend(plain.triangles.iter().map(|t| {
            (
                Triangle {
                    p: t.p.map(|i| base + i),
                    n: t.n,
                    color,
                },
                alpha,
            )
        }));
    }

    #[test]
    fn translucent_faces_blend_over_what_is_behind_them_in_any_order() {
        let c = camera([0.5, -5.0, 0.5]);
        let plain = render(&cube(), &c, 128, 64, bare()).unwrap();
        // A red pane in front of the cube, half opaque: the cube shows
        // through it, reddened.
        let mut g = cube();
        glass(&mut g, -1.5, [1.0, 0.0, 0.0], 0.5);
        let img = render(&g, &c, 128, 64, bare()).unwrap();
        let (p, q) = (at(&plain, 64, 32), at(&img, 64, 32));
        assert!(q[0] > p[0] && q[1] < p[1], "{p:?} {q:?}");
        // Behind the cube, it shows nowhere the cube covers.
        let mut behind = cube();
        glass(&mut behind, 1.5, [1.0, 0.0, 0.0], 0.5);
        let img = render(&behind, &c, 128, 64, bare()).unwrap();
        assert_eq!(at(&img, 64, 32), p);
        // Two panes blend alike given in either order.
        let mut ab = Geometry::default();
        glass(&mut ab, 0.0, [1.0, 0.0, 0.0], 0.5);
        glass(&mut ab, -1.5, [0.0, 0.0, 1.0], 0.3);
        let mut ba = Geometry::default();
        glass(&mut ba, -1.5, [0.0, 0.0, 1.0], 0.3);
        glass(&mut ba, 0.0, [1.0, 0.0, 0.0], 0.5);
        let one = render(&ab, &c, 128, 64, bare()).unwrap();
        assert_eq!(one, render(&ba, &c, 128, 64, bare()).unwrap());
        // Blue over red: the nearer pane's colour weighs more than it
        // would under the farther one.
        let px = at(&one, 64, 32);
        assert!(px[2] > 0 && px[0] > 0, "{px:?}");
    }

    #[test]
    fn translucent_faces_are_the_same_on_any_number_of_threads() {
        let mut g = cube();
        glass(&mut g, -0.6, [0.2, 0.6, 0.9], 0.4);
        glass(&mut g, -1.4, [0.9, 0.6, 0.2], 0.7);
        let c = camera([2.0, -3.0, 1.5]);
        let one = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let many = rayon::ThreadPoolBuilder::new()
            .num_threads(7)
            .build()
            .unwrap();
        let a = one.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
        let b = many.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
        assert_eq!(a, b);
    }

    /// A cube of side `size` about the unit cube's middle, moved by `by`,
    /// see-through with its edges.
    fn see_through(g: &mut Geometry, size: f64, by: [f64; 3]) {
        let base = g.positions.len() as u32;
        let plain = cube();
        g.positions.extend(
            (plain.positions.iter()).map(|p| [0, 1, 2].map(|k| 0.5 + (p[k] - 0.5) * size + by[k])),
        );
        g.xray.extend(plain.triangles.iter().map(|t| Glass {
            triangle: Triangle {
                p: t.p.map(|i| base + i),
                n: t.n,
                color: t.color,
            },
            opacity: 1.0,
            sheet: false,
        }));
        for i in 0..8u32 {
            for bit in [1, 2, 4] {
                if i & bit == 0 {
                    g.xray_lines.push(Line {
                        points: vec![base + i, base + (i | bit)],
                        color: EDGE,
                        width: 2.0,
                        dash: false,
                    });
                }
            }
        }
    }

    /// Looking along +y, `size` high, square on to the cubes.
    fn square_on(height: f64) -> Camera {
        ortho_at([0.5, -5.0, 0.5], height)
    }

    fn ortho_at(eye: [f64; 3], height: f64) -> Camera {
        Camera {
            projection: Projection::Orthographic { height },
            ..camera(eye)
        }
    }

    /// The darkest red in row `y` between columns `x`.
    fn darkest(img: &Image, x: core::ops::Range<u32>, y: u32) -> u8 {
        x.map(|x| at(img, x, y)[0]).min().unwrap()
    }

    #[test]
    fn glass_shows_the_lines_inside_it_fainter() {
        // A cube of side 0.5 in one of side 1, over 2 of height in 200
        // pixels: their left edges at columns 50 and 75.
        let mut g = Geometry::default();
        see_through(&mut g, 1.0, [0.0; 3]);
        see_through(&mut g, 0.5, [0.0; 3]);
        let img = render(&g, &square_on(2.0), 200, 200, bare()).unwrap();
        let glass = at(&img, 85, 100)[0];
        let (front, inside) = (darkest(&img, 45..55, 100), darkest(&img, 70..80, 100));
        assert_eq!(front, to_u8(EDGE[0]));
        // Two pixels wide on a pixel's border: it covers both whole.
        let want = 255.0 * mix([f32::from(glass) / 255.0; 3], EDGE, XRAY_INSIDE)[0];
        assert!(
            (f32::from(inside) - want).abs() < 4.0,
            "{inside}, not {want}"
        );
        // The glass itself hardly shows, and more over the inner cube.
        let bg = to_u8(BACKGROUND[0]);
        let outer = at(&img, 60, 100)[0];
        assert!(
            glass < outer && outer < bg && bg - glass < 30,
            "{glass} {outer} {bg}"
        );
    }

    /// 12 mm behind a wall 5 m away.
    #[test]
    fn a_line_just_inside_glass_is_inside() {
        let mut g = Geometry::default();
        see_through(&mut g, 1.0, [0.0; 3]);
        let base = g.positions.len() as u32;
        g.positions.extend([[0.5, 0.012, 0.1], [0.5, 0.012, 0.9]]);
        g.xray_lines.push(Line {
            points: vec![base, base + 1],
            color: EDGE,
            width: 2.0,
            dash: false,
        });
        let img = render(&g, &square_on(2.0), 200, 200, bare()).unwrap();
        assert!(darkest(&img, 95..105, 100) > 180);
    }

    #[test]
    fn ten_inside_lines_are_no_darker_than_one() {
        let inner = |n: usize| {
            let mut g = Geometry::default();
            see_through(&mut g, 1.0, [0.0; 3]);
            // Ten wires, one behind another, in the cube.
            for k in 0..n {
                let base = g.positions.len() as u32;
                let y = 0.2 + 0.05 * k as f64;
                g.positions.extend([[0.5, y, 0.1], [0.5, y, 0.9]]);
                g.xray_lines.push(Line {
                    points: vec![base, base + 1],
                    color: [1.0, 0.0, 0.0],
                    width: 2.0,
                    dash: false,
                });
            }
            render(&g, &square_on(2.0), 200, 200, bare()).unwrap()
        };
        let one = inner(1);
        assert_eq!(one, inner(10));
        assert!(darkest(&one, 95..105, 100) < at(&one, 80, 100)[0]);
    }

    #[test]
    fn many_glass_walls_cover_at_most_the_cover() {
        // A dark model behind 60 cubes of white glass.
        let mut g = cube();
        for t in &mut g.triangles {
            t.color = [0.0; 3];
        }
        for k in 0..60 {
            see_through(&mut g, 1.0, [0.0, -1.5 - 0.01 * f64::from(k), 0.0]);
        }
        for t in &mut g.xray {
            t.triangle.color = [1.0; 3];
        }
        g.xray_lines.clear();
        let img = render(&g, &square_on(2.0), 200, 200, bare()).unwrap();
        // Square on, the light falls the same on every wall.
        let light = View::new(&square_on(2.0), 200, 200).light();
        let white = [shade([0.0, -1.0, 0.0], light); 3];
        let want = to_u8(mix([0.0; 3], white, XRAY_COVER)[0]);
        assert!(at(&img, 100, 100)[0].abs_diff(want) <= 1);
    }

    #[test]
    fn a_solid_keeps_its_place_inside_glass_and_hides_what_is_behind() {
        let mut g = cube();
        see_through(&mut g, 1.6, [0.0; 3]);
        // A see-through cube wholly behind the solid.
        let plain = render(&g, &square_on(2.0), 200, 200, bare()).unwrap();
        see_through(&mut g, 0.3, [0.0, 0.65, 0.0]);
        let img = render(&g, &square_on(2.0), 200, 200, bare()).unwrap();
        assert_eq!(img, plain);
        // The solid itself shows through the wall in front, barely paler.
        let alone = render(&cube(), &square_on(2.0), 200, 200, bare()).unwrap();
        let (a, b) = (at(&alone, 100, 100)[0], at(&img, 100, 100)[0]);
        assert!(a.abs_diff(b) < 12, "{a} {b}");
    }

    #[test]
    fn glass_is_cut_with_no_cap() {
        let mut g = Geometry::default();
        see_through(&mut g, 1.0, [0.0; 3]);
        g.xray_lines.clear();
        g.sections = vec![plane([0.5, 0.5, 0.5], [0.0, -1.0, 0.0])];
        // The front half gone, nothing faces the eye.
        let img = render(&g, &square_on(2.0), 64, 64, bare()).unwrap();
        let bg = BACKGROUND.map(to_u8);
        assert!(img.rgba.chunks(4).all(|p| p[..3] == bg));
        // A solid beside it keeps its cap, under the glass kept.
        let solid = Geometry {
            sections: g.sections.clone(),
            ..cube()
        };
        let capped = render(&solid, &square_on(2.0), 64, 64, bare()).unwrap();
        (g.triangles, g.solids) = (cube().triangles, cube().solids);
        assert_eq!(render(&g, &square_on(2.0), 64, 64, bare()).unwrap(), capped);
    }

    #[test]
    fn a_glass_sheet_shows_from_both_sides() {
        let mut g = Geometry {
            positions: cube().positions,
            ..Geometry::default()
        };
        for t in &cube().triangles[4..6] {
            g.xray.push(Glass {
                triangle: t.clone(),
                opacity: 1.0,
                sheet: true,
            });
        }
        let bg = BACKGROUND.map(to_u8);
        for y in [-5.0, 6.0] {
            let c = ortho_at([0.5, y, 0.5], 2.0);
            let both = render(&g, &c, 64, 64, bare()).unwrap();
            assert_ne!(at(&both, 32, 32)[..3], bg, "from y = {y}");
        }
        g.xray.iter_mut().for_each(|t| t.sheet = false);
        let back = render(&g, &ortho_at([0.5, 6.0, 0.5], 2.0), 64, 64, bare()).unwrap();
        assert_eq!(at(&back, 32, 32)[..3], bg);
    }

    #[test]
    fn a_bodys_lines_are_as_strong_as_it_is_large() {
        let square = |side: f32| {
            std::array::from_fn(|i| Some([i & 1, i >> 1 & 1].map(|k| 40.0 + side * k as f32)))
        };
        let across = |d: f32| xray_strength(square(d / 2.0f32.sqrt()), 900.0);
        assert_eq!([across(151.0), across(5000.0)], [1.0; 2]);
        assert!((across(120.0) - 0.8).abs() < 1e-5);
        assert_eq!([across(60.0), across(0.0)], [XRAY_FAINT; 2]);
        let mut near = square(1.0);
        near[3] = None;
        assert_eq!(xray_strength(near, 900.0), 1.0);
        assert_eq!(xray_strength(square(f32::NAN), 900.0), 1.0);
    }

    /// Whose lines `from..` of `g` are, their box the one they span.
    fn owned(g: &mut Geometry, from: usize) {
        let points = || (g.xray_lines[from..].iter()).flat_map(|l| l.points.iter());
        let side = |of: fn(f64, f64) -> f64, from: f64| {
            [0, 1, 2].map(|k| points().fold(from, |m, p| of(m, g.positions[*p as usize][k])))
        };
        let (lo, hi) = (side(f64::min, f64::MAX), side(f64::max, f64::MIN));
        g.xray_bodies.push(Lined {
            lines: from..g.xray_lines.len(),
            corners: box_corners(lo, hi),
        });
    }

    #[test]
    fn a_small_see_through_bodys_lines_are_fainter() {
        // Over 2 of height in 200 pixels, a cube of side 1 and one of 0.1
        // above it: the small one's left edge at column 95, row 25.
        let drawn = |small: bool| {
            let mut g = Geometry::default();
            see_through(&mut g, 1.0, [0.0; 3]);
            owned(&mut g, 0);
            if small {
                see_through(&mut g, 0.1, [0.0, 0.0, 0.75]);
                owned(&mut g, 12);
            }
            render(&g, &square_on(2.0), 200, 200, bare()).unwrap()
        };
        let (img, alone) = (drawn(true), drawn(false));
        let want = 255.0 * mix(BACKGROUND, EDGE, XRAY_FAINT)[0];
        let small = f32::from(darkest(&img, 90..100, 25));
        assert!((small - want).abs() < 12.0, "{small}, not {want}");
        assert_eq!(darkest(&img, 45..55, 100), to_u8(EDGE[0]));
        let below = |i: &Image| i.rgba[4 * 200 * 45..].to_vec();
        assert_eq!(below(&img), below(&alone), "the large one as ever");
    }

    /// Upright lines `pitch` pixels apart, each a pixel wide, on nothing.
    fn upright(n: usize, pitch: f64) -> Image {
        let mut g = Geometry::default();
        for k in 0..n as u32 {
            let x = 0.5 + 0.01 * (0.5 + pitch * f64::from(k));
            g.positions.extend([[x, 0.0, -2.0], [x, 0.0, 3.0]]);
            g.xray_lines.push(Line {
                points: vec![2 * k, 2 * k + 1],
                color: EDGE,
                width: 1.0,
                dash: false,
            });
        }
        render(&g, &square_on(2.0), 200, 200, bare()).unwrap()
    }

    #[test]
    fn crowded_glass_lines_fade_and_others_do_not() {
        let ink = |img: &Image, x: std::ops::Range<u32>, y| {
            let bg = f32::from(to_u8(BACKGROUND[0]));
            let full = bg - f32::from(to_u8(EDGE[0]));
            x.map(|x| (bg - f32::from(at(img, x, y)[0])) / full)
                .collect::<Vec<_>>()
        };
        let most = |v: &[f32]| v.iter().copied().fold(0.0, f32::max);
        // One, and lines six pixels apart, are as strong as can be.
        for img in [upright(1, 1.0), upright(9, 6.0)] {
            assert!(most(&ink(&img, 95..150, 100)) > 0.99);
        }
        // Every other pixel: half covered, so each fades until the whole
        // is XRAY_CROWD dark.
        let dense = upright(30, 2.0);
        let mid = ink(&dense, 120..140, 100);
        let mean = mid.iter().sum::<f32>() / 20.0;
        assert!((mean - XRAY_CROWD).abs() < 0.02, "{mean}");
        // The same in every row, whichever band drew it.
        for y in 1..200 {
            assert_eq!(ink(&dense, 0..200, y), ink(&dense, 0..200, 0), "row {y}");
        }
    }

    #[test]
    fn glass_is_the_same_on_any_number_of_threads() {
        let mut g = cube();
        see_through(&mut g, 1.7, [0.1, 0.0, 0.0]);
        see_through(&mut g, 0.6, [0.9, -0.4, 0.2]);
        see_through(&mut g, 0.05, [0.3, -0.4, 0.2]);
        owned(&mut g, 24);
        glass(&mut g, -0.6, [0.2, 0.6, 0.9], 0.4);
        g.sections = vec![plane([0.9, 0.5, 0.5], [1.0, 0.2, 0.1])];
        let one = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let many = rayon::ThreadPoolBuilder::new()
            .num_threads(7)
            .build()
            .unwrap();
        for c in [camera([2.0, -3.0, 1.5]), ortho_at([2.0, -3.0, 1.5], 3.0)] {
            let a = one.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
            let b = many.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
            assert_eq!(a, b);
        }
    }

    #[test]
    fn glass_counts_its_bytes_once() {
        let mut g = Geometry::default();
        see_through(&mut g, 1.0, [0.0; 3]);
        let mut tally = Tally::default();
        let first = g.bytes_with(&mut tally);
        assert!(first > g.positions.len() * 24 + 12 * std::mem::size_of::<Glass>());
        assert_eq!(g.bytes_with(&mut tally), first);
        assert_eq!(g.bytes(), first);
    }

    /// Surfaces only.
    fn bare() -> Options {
        Options {
            silhouettes: false,
            triad: false,
        }
    }

    fn camera(eye: [f64; 3]) -> Camera {
        Camera {
            eye,
            target: [0.5, 0.5, 0.5],
            up: [0.0, 0.0, 1.0],
            projection: Projection::Perspective { fov_deg: 30.0 },
        }
    }

    fn at(img: &Image, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        img.rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn the_cube_covers_the_middle_and_not_the_corners() {
        let img = render(&cube(), &camera([3.0, -4.0, 3.0]), 64, 48, bare()).unwrap();
        let bg = BACKGROUND.map(to_u8);
        assert_eq!(&at(&img, 0, 0)[..3], &bg);
        assert_ne!(&at(&img, 32, 24)[..3], &bg);
        assert_eq!(img.rgba.len(), 64 * 48 * 4);
    }

    #[test]
    fn faces_towards_the_light_are_brighter() {
        // Looking straight at the -Y face, then from behind at the +Y face:
        // both are lit the same, being square to the view.
        let front = render(&cube(), &camera([0.5, -5.0, 0.5]), 32, 32, bare()).unwrap();
        let back = render(&cube(), &camera([0.5, 6.0, 0.5]), 32, 32, bare()).unwrap();
        assert_eq!(at(&front, 16, 16), at(&back, 16, 16));
        // From above at an angle, the top (facing the light more) is
        // brighter than a side.
        let img = render(&cube(), &camera([0.5, -3.0, 4.0]), 64, 64, bare()).unwrap();
        let top = at(&img, 32, 22)[0];
        let side = at(&img, 32, 40)[0];
        assert!(top > side, "{top} > {side}");
    }

    #[test]
    fn the_same_pixels_on_any_number_of_threads() {
        let mut g = cube();
        g.lines.push(Line {
            points: vec![0, 1, 3, 2, 0],
            color: EDGE,
            width: 1.0,
            dash: false,
        });
        g.labels.push(Label {
            at: [1.0, 1.0, 1.0],
            text: "corner".into(),
        });
        let c = camera([2.0, -3.0, 1.5]);
        let one = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let many = rayon::ThreadPoolBuilder::new()
            .num_threads(7)
            .build()
            .unwrap();
        let a = one.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
        let b = many.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
        assert_eq!(a, b);
    }

    #[test]
    fn a_sheet_shows_its_back_tinted_and_is_never_capped() {
        // A wide quad in y = 0.5 facing +y, away from an eye at -y: culled
        // as a solid's face, drawn as a sheet's in its back colour.
        let c = camera([0.5, -5.0, 0.5]);
        let mut g = Geometry {
            positions: vec![
                [-5.0, 0.5, -5.0],
                [5.0, 0.5, -5.0],
                [5.0, 0.5, 5.0],
                [-5.0, 0.5, 5.0],
            ],
            ..Geometry::default()
        };
        let quad = [[0, 2, 1], [0, 3, 2]].map(|p| Triangle {
            p,
            n: [[0.0, 1.0, 0.0]; 3],
            color: SURFACE,
        });
        g.triangles.extend(quad.clone());
        let bg = BACKGROUND.map(to_u8);
        let img = render(&g, &c, 16, 16, bare()).unwrap();
        assert_eq!(at(&img, 8, 8)[..3], bg, "a solid's back is culled");
        g.triangles.clear();
        g.sheets.extend(quad);
        let light = View::new(&c, 16, 16).light();
        let lit = shade([0.0, -1.0, 0.0], light);
        let back: Rgb =
            [0, 1, 2].map(|k| (SURFACE[k] * (1.0 - SHEET_TINT) + SHEET_BACK[k] * SHEET_TINT) * lit);
        let img = render(&g, &c, 16, 16, bare()).unwrap();
        assert_eq!(at(&img, 8, 8)[..3], back.map(to_u8));
        // A plane cutting away what lies beyond the quad leaves its back
        // its own, never a cap.
        g.sections = vec![crate::section::Plane {
            origin_m: [0.0, 2.0, 0.0],
            normal: [0.0, 1.0, 0.0],
        }];
        let img = render(&g, &c, 16, 16, bare()).unwrap();
        assert_eq!(at(&img, 8, 8)[..3], back.map(to_u8));
    }

    #[test]
    fn behind_the_eye_is_not_drawn() {
        let mut c = camera([0.5, 0.5, 0.5]);
        c.target = [0.5, 10.0, 0.5];
        // The eye is inside the cube: every face is behind or edge-on, or
        // seen from inside (culled).
        let img = render(&cube(), &c, 16, 16, bare()).unwrap();
        let bg = BACKGROUND.map(to_u8);
        assert!(img.rgba.chunks(4).all(|p| p[..3] == bg));
    }

    #[test]
    fn lines_show_on_surfaces_but_not_through_them() {
        let c = camera([0.5, -5.0, 0.5]);
        // An edge along the near face's middle, and one on the far face.
        let mut g = cube();
        g.positions.extend([
            [0.0, 0.0, 0.5],
            [1.0, 0.0, 0.5],
            [0.0, 1.0, 0.75],
            [1.0, 1.0, 0.75],
        ]);
        let red = [1.0, 0.0, 0.0];
        g.lines.push(Line {
            points: vec![8, 9],
            color: red,
            width: 2.0,
            dash: false,
        });
        g.lines.push(Line {
            points: vec![10, 11],
            color: red,
            width: 2.0,
            dash: false,
        });
        let img = render(&g, &c, 64, 64, bare()).unwrap();
        let reds = |y: u32| {
            (0..64)
                .filter(|x| at(&img, *x, y)[..3] == [255, 0, 0])
                .count()
        };
        assert!(reds(32) > 10, "the near edge shows");
        let far_y = (0..64).find(|y| reds(*y) > 0 && (*y as i32 - 32).abs() > 3);
        assert_eq!(far_y, None, "the far edge is hidden");
    }

    #[test]
    fn dashed_lines_have_gaps() {
        let c = camera([0.5, -5.0, 0.5]);
        let mut g = cube();
        g.positions.extend([[0.0, 0.0, 0.5], [1.0, 0.0, 0.5]]);
        let red = [1.0, 0.0, 0.0];
        let line = |dash| Line {
            points: vec![8, 9],
            color: red,
            width: 2.0,
            dash,
        };
        let reds = |g: &Geometry| {
            let img = render(g, &c, 64, 64, bare()).unwrap();
            (0..64)
                .filter(|x| at(&img, *x, 32)[..3] == [255, 0, 0])
                .count()
        };
        g.lines.push(line(false));
        let solid = reds(&g);
        g.lines[0] = line(true);
        let dashed = reds(&g);
        // Six on, four off: about 60% of it.
        assert!(
            dashed > solid / 2 && dashed < solid * 3 / 4,
            "{dashed} of {solid}"
        );
        // The pattern runs on across a polyline's corners.
        let pts: Vec<Screen> = [[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]]
            .map(|[x, y]| Screen {
                x,
                y,
                z: 1.0,
                w: 1.0,
                cut: [-1.0; PLANES],
            })
            .to_vec();
        let d = dashes(&pts, 6.0, 4.0, [100.0, 100.0], 1.0);
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].1.x, d[0].1.y), (5.0, 0.0));
        assert_eq!((d[1].0.x, d[1].0.y, d[1].1.y), (5.0, 0.0, 1.0));
    }

    #[test]
    fn dashes_are_laid_only_where_they_show() {
        // A construction line seen from very close runs far off screen
        // both ways; past 2^28 pixels an f32 walk along it stops moving.
        for far in [2e7f32, 1e10] {
            let pts: Vec<Screen> = [[-far, 50.0], [far, 50.0]]
                .map(|[x, y]| Screen {
                    x,
                    y,
                    z: 1.0,
                    w: 1.0,
                    cut: [-1.0; PLANES],
                })
                .to_vec();
            let d = dashes(&pts, 6.0, 4.0, [100.0, 100.0], 1.0);
            assert!((10..=12).contains(&d.len()), "{far}: {}", d.len());
            assert!(d.iter().all(|(p, q)| p.x >= -2.0 && q.x <= 102.0));
        }
    }

    #[test]
    fn silhouettes_outline_the_shape() {
        let c = camera([3.0, -4.0, 3.0]);
        let plain = render(&cube(), &c, 64, 64, bare()).unwrap();
        let outlined = render(
            &cube(),
            &c,
            64,
            64,
            Options {
                silhouettes: true,
                triad: false,
            },
        )
        .unwrap();
        let dark = |img: &Image| img.rgba.chunks(4).filter(|p| p[0] < 80).count();
        assert!(dark(&outlined) > dark(&plain));
    }

    #[test]
    fn labels_and_the_triad_draw_on_top() {
        let c = camera([3.0, -4.0, 3.0]);
        let mut g = cube();
        g.labels.push(Label {
            at: [0.5, 0.5, 0.5],
            text: "hi".into(),
        });
        let plain = render(&g.clone(), &c, 64, 64, bare());
        g.labels.clear();
        let without = render(&g, &c, 64, 64, bare()).unwrap();
        assert_ne!(plain.unwrap(), without);
        let triad = render(
            &g,
            &c,
            64,
            64,
            Options {
                silhouettes: false,
                triad: true,
            },
        )
        .unwrap();
        // The X axis is red near the bottom left corner.
        let red = triad.rgba.chunks(4).enumerate().any(|(i, p)| {
            let (x, y) = (i % 64, i / 64);
            x < 40 && y > 24 && p[..3] == [214, 48, 49]
        });
        assert!(red);
    }

    #[test]
    fn sizes_and_png() {
        let c = camera([3.0, -4.0, 3.0]);
        assert_eq!(
            render(&cube(), &c, 0, 10, bare()).unwrap_err().code,
            Code::RenderTooLarge
        );
        assert_eq!(
            render(&cube(), &c, MAX_SIZE + 1, 10, bare())
                .unwrap_err()
                .code,
            Code::RenderTooLarge
        );
        let img = render(&cube(), &c, 20, 10, bare()).unwrap();
        let png = img.png();
        let dec = png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader = dec.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (20, 10));
        assert_eq!(&buf[..info.buffer_size()], &img.rgba[..]);
    }

    /// A plane through `origin` cutting away the side `normal` points to.
    fn plane(origin: [f64; 3], normal: [f64; 3]) -> crate::section::Plane {
        crate::section::Plane::new(origin, normal).unwrap()
    }

    #[test]
    fn a_cut_cube_shows_its_cap_from_the_cut_side() {
        let mut g = cube();
        // Half of it, x > 0.5, cut away; seen from +x, the cut face shows.
        g.sections = vec![plane([0.5, 0.5, 0.5], [1.0, 0.0, 0.0])];
        let c = camera([4.0, 0.5, 0.5]);
        let img = render(&g, &c, 64, 64, bare()).unwrap();
        // One bright colour, whichever way it faces: no light, no hatching.
        let cut = CUT_TINTS[0].map(to_u8);
        let middle = || (26..38u32).flat_map(|y| (26..38u32).map(move |x| (x, y)));
        assert!(middle().all(|(x, y)| at(&img, x, y)[..3] == cut));
        // Its line: dark, inside its edge and a pixel or two wide.
        let row: Vec<_> = (0..64).map(|x| at(&img, x, 32)[..3].to_vec()).collect();
        let first = row.iter().position(|p| p[..] != BACKGROUND.map(to_u8));
        let clean = row.iter().position(|p| p[..] == cut).unwrap();
        assert!((1..=2).contains(&(clean - first.unwrap())), "{row:?}");
        assert!(row[clean - 1][0] < 150, "{:?}", row[clean - 1]);
        // Without the plane, the +x face is drawn there, lit.
        g.sections.clear();
        let whole = render(&g, &c, 64, 64, bare()).unwrap();
        let lit = SURFACE.map(|x| x * shade([1.0, 0.0, 0.0], View::new(&c, 64, 64).light()));
        assert_eq!(&at(&whole, 32, 33)[..3], &lit.map(to_u8));
    }

    /// Two planes cut two faces that meet in an edge: both the solid's one
    /// colour, and a line where they meet.
    #[test]
    fn two_cut_faces_of_a_solid_meet_in_a_line() {
        let mut g = cube();
        g.sections = vec![
            plane([0.5; 3], [1.0, 0.0, 0.0]),
            plane([0.5; 3], [0.0, -1.0, 0.0]),
        ];
        let c = camera([4.0, -3.0, 0.5]);
        let img = render(&g, &c, 200, 200, bare()).unwrap();
        let view = View::new(&c, 200, 200);
        let seen = |p| {
            let (x, y) = view.pixel(p).unwrap();
            at(&img, x as u32, y as u32)[..3].to_vec()
        };
        let cut = CUT_TINTS[0].map(to_u8);
        assert_eq!(seen([0.5, 0.75, 0.5]), cut);
        assert_eq!(seen([0.25, 0.5, 0.5]), cut);
        assert!(seen([0.5, 0.5, 0.5])[0] < 80, "{:?}", seen([0.5; 3]));
    }

    /// The colour comes from the part's name, the same everywhere, over
    /// which its own colour goes, and paint over both.
    #[test]
    fn a_cut_face_is_coloured_by_its_part() {
        // Fixed: a change recolours every section anyone has seen.
        let names = [
            "m6-bolt",
            "plate",
            "shaft-middle",
            "wheel-1",
            "pinion-2",
            "",
        ];
        assert_eq!(names.map(cut_tint), [6, 8, 7, 9, 1, 1]);
        let gearbox = [
            "housing",
            "pinion-1",
            "pinion-2",
            "shaft-input",
            "shaft-middle",
            "shaft-output",
            "wheel-1",
            "wheel-2",
        ];
        let apart = std::collections::BTreeSet::from(gearbox.map(cut_tint));
        assert_eq!(apart.len(), gearbox.len(), "the gearbox's parts");
        // Nothing crowds: a thousand names spread over them all.
        let mut n = [0; CUT_TINTS.len()];
        (0..1000).for_each(|i| n[usize::from(cut_tint(&format!("part-{i}")))] += 1);
        assert!(n.iter().all(|n| (60..=140).contains(n)), "{n:?}");
        let (red, blue) = ([0.8, 0.0, 0.2], [0.0, 0.0, 1.0]);
        assert_eq!(cut_colour(None, None, 3), CUT_TINTS[3]);
        assert_eq!(cut_colour(None, Some(red), 3), [0.9, 0.5, 0.6]);
        assert_eq!(cut_colour(Some(blue), Some(red), 3), blue);
        let paint = |f: &[Option<Rgb>]| whole_paint(f.iter().copied());
        assert_eq!(paint(&[Some(red), Some(blue), Some(blue)]), Some(blue));
        assert_eq!(paint(&[Some(red), Some(blue)]), Some(red));
        assert_eq!([paint(&[Some(red), None]), paint(&[])], [None; 2]);
    }

    /// A round bar of `n` sides about z, `radii` outside and, for a
    /// tube, inside, its first corner turned by `turn` of a side.
    pub(crate) fn round(
        g: &mut Geometry,
        (outer, inner): (f64, Option<f64>),
        (z0, z1): (f64, f64),
        (n, turn): (u32, f64),
        color: Rgb,
    ) {
        let (base, first) = (g.positions.len() as u32, g.triangles.len());
        for r in [outer, inner.unwrap_or(0.0)] {
            for z in [z0, z1] {
                g.positions.extend((0..n).map(|k| {
                    let a = (f64::from(k) + turn) * std::f64::consts::TAU / f64::from(n);
                    let (sin, cos) = (ryukei::math::sin(a), ryukei::math::cos(a));
                    [r * cos, r * sin, z]
                }));
            }
        }
        let mut quad = |q: [u32; 4]| {
            for p in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                let at = p.map(|i| g.positions[i as usize]);
                let normal = cross(sub(at[1], at[0]), sub(at[2], at[0]));
                let long = dot(normal, normal).sqrt();
                if long > 1e-12 {
                    let n = [normal.map(|x| (x / long) as f32); 3];
                    g.triangles.push(Triangle { p, n, color });
                }
            }
        };
        for k in 0..n {
            let j = (k + 1) % n;
            let at = |ring: u32, k: u32| base + ring * n + k;
            quad([at(0, k), at(0, j), at(1, j), at(1, k)]);
            quad([at(1, k), at(1, j), at(3, j), at(3, k)]);
            quad([at(0, j), at(0, k), at(2, k), at(2, j)]);
            if inner.is_some() {
                quad([at(2, j), at(2, k), at(3, k), at(3, j)]);
            }
        }
        g.solids.push(Solid {
            triangles: first..g.triangles.len(),
            closed: true,
            cut: color,
        });
    }

    /// Issue #2538: a shaft in a bore of its own size, cut along both.
    /// Their faces lie on each other, so neither is nearer: every pixel
    /// of each part's cut shows that part's cut face, whichever is drawn
    /// first and however their meshes meet.
    #[test]
    fn a_shaft_in_a_bore_of_its_size_is_cut_clean() {
        let (red, blue) = ([0.8, 0.2, 0.2], [0.2, 0.3, 0.8]);
        let shaft = |g: &mut Geometry, m| round(g, (0.3, None), (-1.0, 1.0), m, red);
        let housing = |g: &mut Geometry, m| round(g, (0.8, Some(0.3)), (-1.0, 1.0), m, blue);
        let cameras = [
            ([0.0, -6.0, 0.0], Projection::Orthographic { height: 2.4 }),
            ([0.0, -6.0, 0.0], Projection::Perspective { fov_deg: 25.0 }),
            ([2.5, -5.0, 2.0], Projection::Perspective { fov_deg: 25.0 }),
        ];
        // The same corners, corners half a side apart, and other corners.
        for bore in [(48, 0.0), (48, 0.5), (60, 0.25)] {
            for swap in [false, true] {
                let mut g = Geometry::default();
                if swap {
                    housing(&mut g, bore);
                    shaft(&mut g, (48, 0.0));
                } else {
                    shaft(&mut g, (48, 0.0));
                    housing(&mut g, bore);
                }
                g.sections = vec![plane([0.0; 3], [0.0, -1.0, 0.0])];
                for (eye, projection) in cameras {
                    let c = Camera {
                        eye,
                        target: [0.0; 3],
                        up: [0.0, 0.0, 1.0],
                        projection,
                    };
                    let img = render(&g, &c, 320, 320, bare()).unwrap();
                    let view = View::new(&c, 320, 320);
                    let mut wrong = 0;
                    for (lo, hi, color) in
                        [(-0.27, 0.27, red), (0.33, 0.77, blue), (-0.77, -0.33, blue)]
                    {
                        let cut = color.map(to_u8);
                        for i in 0..=200 {
                            for k in 0..=200 {
                                let x = lo + (hi - lo) * f64::from(i) / 200.0;
                                let z = 0.95 * (f64::from(k) / 100.0 - 1.0);
                                let (px, py) = view.pixel([x, 0.0, z]).unwrap();
                                let seen = &at(&img, px as u32, py as u32)[..3];
                                wrong += usize::from(seen != cut);
                            }
                        }
                    }
                    assert_eq!(wrong, 0, "bore {bore:?}, housing first {swap}, {c:?}");
                }
            }
        }
    }

    /// A solid that fills the slice two planes keep has no face in it, and
    /// is still cut where they pass: from either side, and through a third
    /// plane; nothing is where a plane has cut away what another shows.
    #[test]
    fn a_solid_that_fills_the_slice_between_planes_is_capped() {
        let mut g = cube();
        let slice = [
            plane([0.6, 0.0, 0.0], [1.0, 0.0, 0.0]),
            plane([0.4, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        ];
        for projection in [
            Projection::Orthographic { height: 1.6 },
            Projection::Perspective { fov_deg: 25.0 },
        ] {
            for side in [1.0, -1.0] {
                let c = Camera {
                    eye: [0.5 + 4.0 * side, 0.5, 0.5],
                    target: [0.5; 3],
                    up: [0.0, 0.0, 1.0],
                    projection,
                };
                let view = View::new(&c, 160, 160);
                let mut see = |planes: &[crate::section::Plane], y: f64, z: f64| {
                    g.sections = planes.to_vec();
                    let (px, py) = view.pixel([0.5 + 0.1 * side, y, z]).unwrap();
                    let img = render(&g, &c, 160, 160, bare()).unwrap();
                    at(&img, px as u32, py as u32)[..3].to_vec()
                };
                let cap = CUT_TINTS[0].map(to_u8).to_vec();
                for (y, z) in [(0.1, 0.2), (0.5, 0.5), (0.9, 0.8)] {
                    assert_eq!(see(&slice, y, z), cap, "{side} {y} {z}");
                }
                // A third plane takes the upper half.
                let mut three = slice.to_vec();
                three.push(plane([0.0, 0.0, 0.5], [0.0, 0.0, 1.0]));
                assert_eq!(see(&three, 0.5, 0.3), cap);
                let bg = BACKGROUND.map(to_u8).to_vec();
                assert_eq!(see(&three, 0.5, 0.8), bg);
                // Planes that keep nothing leave nothing.
                let none = [slice[0], plane([0.7, 0.0, 0.0], [-1.0, 0.0, 0.0])];
                assert_eq!(see(&none, 0.5, 0.5), bg);
            }
        }
    }

    /// Issue #2538: where two parts touch at the plane itself, the one
    /// kept shows its face there, and nothing of the one cut away.
    #[test]
    fn a_plane_where_two_parts_touch_shows_the_one_kept() {
        let (red, blue) = ([0.8, 0.2, 0.2], [0.2, 0.3, 0.8]);
        for swap in [false, true] {
            let mut g = Geometry::default();
            // The tenth of a metre no float holds exactly.
            let top = 0.1 + 0.2;
            let mut parts = [((-1.0, top), blue), ((0.3, 1.0), red)];
            if swap {
                parts.reverse();
            }
            for (z, color) in parts {
                round(&mut g, (0.8, None), z, (48, 0.0), color);
            }
            g.sections = vec![plane([0.0, 0.0, 0.3], [0.0, 0.0, 1.0])];
            let c = Camera {
                eye: [0.0, -2.0, 6.0],
                target: [0.0, 0.0, 0.3],
                up: [0.0, 1.0, 0.0],
                projection: Projection::Orthographic { height: 2.4 },
            };
            let img = render(&g, &c, 200, 200, bare()).unwrap();
            let lit = shade([0.0, 0.0, 1.0], View::new(&c, 200, 200).light());
            let face = blue.map(|x| to_u8(x * lit));
            for (x, y) in (60..140).flat_map(|x| (60..140).map(move |y| (x, y))) {
                assert_eq!(&at(&img, x, y)[..3], &face, "({x}, {y}), swapped {swap}");
            }
        }
    }

    /// Issue #2538: where two solids overlap, the smaller shows all over
    /// the overlap, from anywhere and whichever is drawn first.
    #[test]
    fn where_solids_overlap_the_smaller_is_shown() {
        let (red, blue) = ([0.8, 0.2, 0.2], [0.2, 0.3, 0.8]);
        for swap in [false, true] {
            let mut g = Geometry::default();
            // The bar half in the block, which ends nearer on one side.
            let mut parts = [
                ((0.9, None), (-1.0, 0.4), blue),
                ((0.4, None), (-0.2, 1.0), red),
            ];
            if swap {
                parts.reverse();
            }
            for (radii, z, color) in parts {
                round(&mut g, radii, z, (48, 0.0), color);
            }
            g.sections = vec![plane([0.0; 3], [0.0, -1.0, 0.0])];
            for eye in [[0.0, -6.0, 0.0], [4.0, -3.0, 3.0], [-3.0, -2.0, -5.0]] {
                let c = Camera {
                    eye,
                    target: [0.0; 3],
                    up: [0.0, 0.0, 1.0],
                    projection: Projection::Perspective { fov_deg: 25.0 },
                };
                let img = render(&g, &c, 240, 240, bare()).unwrap();
                let view = View::new(&c, 240, 240);
                for (i, k) in (0..=60).flat_map(|i| (0..=60).map(move |k| (i, k))) {
                    let (x, z) = (f64::from(i) / 60.0 - 0.5, f64::from(k) / 60.0);
                    let (px, py) = view.pixel([x * 0.6, 0.0, z * 1.05 - 0.13]).unwrap();
                    let seen = &at(&img, px as u32, py as u32)[..3];
                    assert_eq!(seen, red.map(to_u8), "{eye:?} {x} {z}");
                }
            }
        }
    }

    /// Issue #2538: a solid all on the cut side leaves nothing, not even
    /// its face and edges lying in the plane.
    #[test]
    fn a_solid_cut_away_to_its_last_face_leaves_nothing() {
        let mut g = cube();
        g.lines.push(Line {
            points: vec![0, 2, 6, 4, 0],
            color: EDGE,
            width: 2.0,
            dash: false,
        });
        g.sections = vec![plane([0.0; 3], [1.0, 0.0, 0.0])];
        for eye in [[4.0, 1.5, 2.0], [-4.0, 1.5, 2.0]] {
            let img = render(&g, &camera(eye), 64, 64, bare()).unwrap();
            let bg = BACKGROUND.map(to_u8);
            assert!(img.rgba.chunks(4).all(|p| p[..3] == bg), "{eye:?}");
        }
    }

    /// Issue #2538: samples lying exactly on the edge two triangles share
    /// are counted once, so a plane that cuts nothing changes nothing.
    #[test]
    fn a_sample_on_a_shared_edge_counts_once() {
        let mut g = cube();
        for size in [32, 48, 64, 100] {
            for eye in [[0.5, -5.0, 0.5], [0.5, 0.5, 6.0], [5.0, 0.5, 0.5]] {
                let c = Camera {
                    eye,
                    target: [0.5; 3],
                    up: [0.0, if eye[2] > 5.0 { 1.0 } else { 0.0 }, 1.0],
                    projection: Projection::Orthographic { height: 2.0 },
                };
                g.sections.clear();
                let whole = render(&g, &c, size, size, bare()).unwrap();
                g.sections = vec![plane([0.5, 0.5, 9.0], [0.0, 0.0, 1.0])];
                assert_eq!(render(&g, &c, size, size, bare()).unwrap(), whole);
            }
        }
    }

    #[test]
    fn from_the_kept_side_a_cut_cube_looks_whole_where_it_is_kept() {
        let mut g = cube();
        g.sections = vec![plane([0.5, 0.5, 0.5], [1.0, 0.0, 0.0])];
        // Looking at the -x face from far off -x: the cut is behind it.
        let c = camera([-4.0, 0.3, 0.6]);
        let cut = render(&g, &c, 64, 64, bare()).unwrap();
        g.sections.clear();
        let whole = render(&g, &c, 64, 64, bare()).unwrap();
        assert_eq!(cut, whole);
    }

    #[test]
    fn what_a_plane_cuts_away_is_not_drawn() {
        let c = camera([0.5, -5.0, 0.5]);
        let mut g = cube();
        // A red line across the -y face's middle.
        g.positions.extend([[0.0, 0.0, 0.5], [1.0, 0.0, 0.5]]);
        g.lines.push(Line {
            points: vec![8, 9],
            color: [1.0, 0.0, 0.0],
            width: 2.0,
            dash: false,
        });
        let reds = |g: &Geometry| {
            let img = render(g, &c, 64, 64, bare()).unwrap();
            (0..64)
                .filter(|x| at(&img, *x, 32)[..3] == [255, 0, 0])
                .count()
        };
        let all = reds(&g);
        // Two planes keep x < 0.75 and x > 0.25: half the line.
        g.sections = vec![
            plane([0.75, 0.0, 0.0], [1.0, 0.0, 0.0]),
            plane([0.25, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        ];
        let half = reds(&g);
        assert!(
            half * 2 >= all - 2 && half * 2 <= all + 2,
            "{half} of {all}"
        );
        // Everything cut away: the background only.
        g.sections = vec![plane([0.0, 0.0, -1.0], [0.0, 0.0, 1.0])];
        let img = render(&g, &c, 32, 32, bare()).unwrap();
        let bg = BACKGROUND.map(to_u8);
        assert!(img.rgba.chunks(4).all(|p| p[..3] == bg));
    }

    #[test]
    fn lines_are_never_drawn_over_a_cap() {
        let mut g = cube();
        g.sections = vec![plane([0.5, 0.5, 0.5], [1.0, 0.0, 0.0])];
        // A red line along the inside of the far (-x) face, behind the cap.
        g.positions.extend([[0.0, 0.5, 0.0], [0.0, 0.5, 1.0]]);
        g.lines.push(Line {
            points: vec![8, 9],
            color: [1.0, 0.0, 0.0],
            width: 3.0,
            dash: false,
        });
        let img = render(&g, &camera([4.0, 0.5, 0.5]), 64, 64, bare()).unwrap();
        assert!(img.rgba.chunks(4).all(|p| p[..3] != [255, 0, 0]));
    }

    #[test]
    fn sections_are_the_same_on_any_number_of_threads() {
        let mut g = cube();
        glass(&mut g, -0.6, [0.2, 0.6, 0.9], 0.4);
        g.sections = vec![
            plane([0.5, 0.5, 0.5], [1.0, 0.2, 0.1]),
            plane([0.5, 0.5, 0.7], [0.0, 0.0, 1.0]),
        ];
        let c = camera([3.0, -2.0, 2.5]);
        let one = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let many = rayon::ThreadPoolBuilder::new()
            .num_threads(7)
            .build()
            .unwrap();
        let a = one.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
        let b = many.install(|| render(&g, &c, 200, 150, Options::default()).unwrap());
        assert_eq!(a, b);
        let ortho = Camera {
            projection: Projection::Orthographic { height: 2.0 },
            ..c
        };
        let a = one.install(|| render(&g, &ortho, 120, 90, Options::default()).unwrap());
        let b = many.install(|| render(&g, &ortho, 120, 90, Options::default()).unwrap());
        assert_eq!(a, b);
    }

    #[test]
    fn a_coordinate_system_is_a_triad_a_tenth_of_the_box() {
        let shape = DatumShape::from_report(&serde_json::json!({
            "kind": "coordinate_system", "origin_m": [0.01, 0.0, 0.0],
            "x": [0.0, 1.0, 0.0], "y": [-1.0, 0.0, 0.0], "z": [0.0, 0.0, 1.0]}))
        .unwrap();
        let d = datum_lines(&shape, ([0.0; 3], [0.3, 0.4, 0.0]));
        assert!(d.axes && d.square.is_none());
        assert_eq!(d.lines.len(), 3);
        // Half a metre across: 50 mm each way.
        assert_eq!(d.lines[0].0, vec![[0.01, 0.0, 0.0], [0.01, 0.05, 0.0]]);
        assert_eq!(d.lines[2].0[1], [0.01, 0.0, 0.05]);
        assert_eq!(d.label, [0.01, 0.0, 0.05]);
        assert!(d.lines.iter().all(|(_, dash)| !dash));
        // A tiny box still draws it 5 mm long.
        let d = datum_lines(&shape, ([0.0; 3], [0.001, 0.0, 0.0]));
        assert_eq!(d.lines[1].0[1], [0.005, 0.0, 0.0]);
    }
}
