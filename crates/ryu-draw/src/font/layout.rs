//! Text laid out from a [`Font`] (design 1529): each line's glyphs at
//! their advances plus pair kerning plus `spacing`, lines `line_spacing`
//! apart, aligned to an anchor, turned by an angle, every point placed
//! once: `at + R(angle) · (s · u − offset)`. Font units are summed exactly;
//! the one scale and the rotation (`ryu_math::sin_cos`) are written as
//! separate multiplies and adds, never fused.

use super::outline::{Contour, Font, P, Piece};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VAlign {
    #[default]
    Baseline,
    Middle,
    Top,
    Bottom,
}

/// What to lay out, in the caller's units (ryucad's: metres).
#[derive(Clone, Debug, PartialEq)]
pub struct Spec<'s> {
    pub text: &'s str,
    /// The cap height (Q2154).
    pub height: Option<f64>,
    /// The widest line's advance (Q2155): with `height`, the most it may
    /// be; alone, exactly.
    pub width: Option<f64>,
    pub align: Align,
    pub valign: VAlign,
    pub at: P,
    /// Radians, counterclockwise.
    pub angle: f64,
    /// Added after every glyph but a line's last.
    pub spacing: f64,
    /// Baseline to baseline; the font's line height scaled when `None`.
    pub line_spacing: Option<f64>,
}

/// A glyph placed: which character of the text (line breaks counted),
/// and its contours in the caller's units.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub char_index: usize,
    pub ch: char,
    pub contours: Vec<Contour>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Outlined glyphs only (a space has none).
    pub glyphs: Vec<Placed>,
    /// Font units to the caller's.
    pub scale: f64,
    /// The cap height as laid out.
    pub height: f64,
    /// Each line's advance.
    pub advances: Vec<f64>,
    pub lines: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// No characters, or only whitespace.
    Empty,
    /// A control character other than a line break.
    Control(char),
    /// No height and no width, or one that isn't positive and finite;
    /// spacing, line spacing, an angle or an anchor that isn't finite; or
    /// spacing that leaves no room for the width.
    BadSize,
    /// Characters the font has no glyph for, in order of first use.
    Missing(Vec<char>),
}

impl Layout {
    /// The widest line's advance.
    pub fn advance(&self) -> f64 {
        self.advances.iter().copied().fold(0.0, f64::max)
    }
}

/// One line's glyphs: (char index, char, glyph, pen in font units), and
/// its advance in font units.
type Line = (Vec<(usize, char, u16, f64)>, f64);

fn lines_of(font: &Font<'_>, text: &str) -> Result<Vec<Line>, LayoutError> {
    let mut lines: Vec<Line> = vec![(Vec::new(), 0.0)];
    let mut prev: Option<u16> = None;
    for (i, c) in text.chars().enumerate() {
        if c == '\n' {
            lines.push((Vec::new(), 0.0));
            prev = None;
            continue;
        }
        if c.is_control() {
            return Err(LayoutError::Control(c));
        }
        let Some(g) = font.glyph(c) else { continue };
        let line = lines.last_mut().expect("one line at least");
        if let Some(p) = prev {
            line.1 += font.kerning(p, g);
        }
        line.0.push((i, c, g, line.1));
        line.1 += font.advance(g);
        prev = Some(g);
    }
    Ok(lines)
}

fn positive(x: Option<f64>) -> Result<Option<f64>, LayoutError> {
    match x {
        Some(v) if !(v.is_finite() && v > 0.0) => Err(LayoutError::BadSize),
        _ => Ok(x),
    }
}

pub fn layout(font: &Font<'_>, spec: &Spec<'_>) -> Result<Layout, LayoutError> {
    if spec.text.trim().is_empty() {
        return Err(LayoutError::Empty);
    }
    if let Some(c) = spec.text.chars().find(|&c| c != '\n' && c.is_control()) {
        return Err(LayoutError::Control(c));
    }
    super::layout::missing(font, spec.text)?;
    let lines = lines_of(font, spec.text)?;
    let (height, width) = (positive(spec.height)?, positive(spec.width)?);
    // Every other number places points: one that isn't finite would lay
    // out NaN or infinite outlines.
    let rest = [spec.spacing, spec.angle, spec.at[0], spec.at[1]];
    if !rest.iter().chain(&spec.line_spacing).all(|v| v.is_finite()) {
        return Err(LayoutError::BadSize);
    }
    let by_height = height.map(|h| h / font.cap_height());
    let by_width = width
        .map(|w| {
            lines
                .iter()
                .filter(|(g, u)| !g.is_empty() && *u > 0.0)
                .map(|(g, u)| (w - spec.spacing * (g.len() as f64 - 1.0)) / u)
                .fold(f64::INFINITY, f64::min)
        })
        .filter(|s| s.is_finite());
    let s = match (by_height, by_width) {
        (Some(h), Some(w)) => h.min(w),
        (Some(h), None) => h,
        (None, Some(w)) => w,
        (None, None) => return Err(LayoutError::BadSize),
    };
    if !(s.is_finite() && s > 0.0) {
        return Err(LayoutError::BadSize);
    }
    let ls = spec.line_spacing.unwrap_or(s * font.line_height());
    let n = lines.len();
    let cap = s * font.cap_height();
    let last = (n as f64 - 1.0) * ls;
    let dy = match spec.valign {
        VAlign::Baseline => 0.0,
        VAlign::Top => cap,
        VAlign::Middle => (cap - last) / 2.0,
        VAlign::Bottom => -last,
    };
    let (sn, cs) = if spec.angle == 0.0 {
        (0.0, 1.0)
    } else {
        ryu_math::sin_cos(spec.angle)
    };
    let [ax, ay] = spec.at;
    let mut glyphs = Vec::new();
    let mut advances = Vec::with_capacity(n);
    for (k, (line, units)) in lines.iter().enumerate() {
        let count = line.len() as f64;
        let adv = if line.is_empty() {
            0.0
        } else {
            s * units + spec.spacing * (count - 1.0)
        };
        advances.push(adv);
        let dx = match spec.align {
            Align::Start => 0.0,
            Align::Center => adv / 2.0,
            Align::End => adv,
        };
        let base = -(k as f64) * ls;
        for (j, &(char_index, ch, g, pen)) in line.iter().enumerate() {
            let shift = spec.spacing * j as f64;
            let place = |p: P| {
                let lx = s * (pen + p[0]) + shift - dx;
                let ly = s * p[1] + base - dy;
                [ax + (cs * lx - sn * ly), ay + (sn * lx + cs * ly)]
            };
            let contours: Vec<Contour> = font
                .contours(g)
                .iter()
                .map(|c| Contour {
                    runs: c.runs.iter().map(|r| r.map(place)).collect(),
                })
                .collect();
            if !contours.is_empty() {
                glyphs.push(Placed {
                    char_index,
                    ch,
                    contours,
                });
            }
        }
    }
    Ok(Layout {
        glyphs,
        scale: s,
        height: cap,
        advances,
        lines: n,
    })
}

/// Refuses the characters the font lacks, each once, in order of first
/// use: no `.notdef` box is ever laid out.
pub(crate) fn missing(font: &Font<'_>, text: &str) -> Result<(), LayoutError> {
    let mut out: Vec<char> = Vec::new();
    for c in text.chars().filter(|&c| c != '\n') {
        if font.glyph(c).is_none() && !out.contains(&c) {
            out.push(c);
        }
    }
    if out.is_empty() {
        Ok(())
    } else {
        Err(LayoutError::Missing(out))
    }
}

/// A piece's point at `t` by de Casteljau.
pub fn at(p: &Piece, t: f64) -> P {
    let mut pts: Vec<P> = p.points().to_vec();
    while pts.len() > 1 {
        pts = pts
            .windows(2)
            .map(|w| {
                [
                    w[0][0] + (w[1][0] - w[0][0]) * t,
                    w[0][1] + (w[1][1] - w[0][1]) * t,
                ]
            })
            .collect();
    }
    pts[0]
}

/// The parameters in `(0, 1)` where a piece's coordinate `a` turns.
fn turns(p: &Piece, a: usize) -> Vec<f64> {
    let c: Vec<f64> = p.points().iter().map(|q| q[a]).collect();
    let inside = |t: f64| t > 0.0 && t < 1.0;
    match p {
        Piece::Line(_) => vec![],
        Piece::Quad(_) => {
            let d = c[0] - 2.0 * c[1] + c[2];
            if d == 0.0 {
                return vec![];
            }
            let t = (c[0] - c[1]) / d;
            if inside(t) { vec![t] } else { vec![] }
        }
        Piece::Cubic(_) => {
            let qa = -c[0] + 3.0 * c[1] - 3.0 * c[2] + c[3];
            let qb = 2.0 * (c[0] - 2.0 * c[1] + c[2]);
            let qc = c[1] - c[0];
            let mut out = Vec::new();
            if qa == 0.0 {
                if qb != 0.0 {
                    out.push(-qc / qb);
                }
            } else {
                let disc = qb * qb - 4.0 * qa * qc;
                if disc >= 0.0 {
                    let r = ryu_math::sqrt(disc);
                    out.push((-qb + r) / (2.0 * qa));
                    out.push((-qb - r) / (2.0 * qa));
                }
            }
            out.into_iter().filter(|&t| inside(t)).collect()
        }
    }
}

impl Layout {
    /// The exact box of every placed outline, `None` when nothing is
    /// outlined.
    pub fn ink_bounds(&self) -> Option<(P, P)> {
        let mut out: Option<(P, P)> = None;
        let mut grow = |q: P| {
            let (lo, hi) = out.get_or_insert((q, q));
            for a in 0..2 {
                lo[a] = lo[a].min(q[a]);
                hi[a] = hi[a].max(q[a]);
            }
        };
        for g in &self.glyphs {
            for c in &g.contours {
                for r in &c.runs {
                    for p in r.pieces() {
                        grow(p.start());
                        grow(p.end());
                        for a in 0..2 {
                            for t in turns(&p, a) {
                                grow(at(&p, t));
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::outline::{Bundled, Font};

    fn inter() -> Font<'static> {
        Font::from_bytes(Bundled::InterRegular.bytes()).unwrap()
    }

    fn spec(text: &str) -> Spec<'_> {
        Spec {
            text,
            height: Some(0.007),
            width: None,
            align: Align::Start,
            valign: VAlign::Baseline,
            at: [0.0, 0.0],
            angle: 0.0,
            spacing: 0.0,
            line_spacing: None,
        }
    }

    #[test]
    fn one_line_at_the_origin_scales_by_the_cap_height() {
        let f = inter();
        let l = layout(&f, &spec("HI")).unwrap();
        let s = 0.007 / f.cap_height();
        assert_eq!(l.scale, s);
        assert_eq!(l.lines, 1);
        assert_eq!(l.glyphs.len(), 2);
        assert_eq!(l.glyphs[1].char_index, 1);
        let (h, i) = (f.glyph('H').unwrap(), f.glyph('I').unwrap());
        let units = f.advance(h) + f.kerning(h, i) + f.advance(i);
        assert_eq!(l.advances, vec![s * units]);
        // H's outline scaled, unrotated, unmoved: the same bits as s * x.
        let raw = &f.contours(h)[0].runs[0];
        let placed = &l.glyphs[0].contours[0].runs[0];
        assert_eq!(*placed, raw.map(|p| [s * p[0], s * p[1]]));
    }

    #[test]
    fn alignment_spacing_and_lines_move_glyphs_as_written() {
        let f = inter();
        let base = layout(&f, &spec("HH")).unwrap();
        let w = base.advances[0];
        let mut c = spec("HH");
        c.align = Align::Center;
        c.valign = VAlign::Top;
        let centred = layout(&f, &c).unwrap();
        let first = |l: &Layout| l.glyphs[0].contours[0].runs[0].pieces()[0].start();
        let (p, q) = (first(&base), first(&centred));
        assert_eq!(q[0], p[0] - w / 2.0);
        assert_eq!(q[1], p[1] - centred.height);
        let mut sp = spec("HH");
        sp.spacing = 0.001;
        assert_eq!(layout(&f, &sp).unwrap().advances[0], w + 0.001);
        let two = layout(&f, &spec("H\nHH")).unwrap();
        assert_eq!(two.lines, 2);
        assert_eq!(
            two.glyphs[1].char_index, 2,
            "the line break counts as a character"
        );
        let ls = 0.007 / f.cap_height() * f.line_height();
        let y = |l: &Layout, g: usize| l.glyphs[g].contours[0].runs[0].pieces()[0].start()[1];
        assert_eq!(y(&two, 1), y(&two, 0) - ls);
    }

    #[test]
    fn width_fits_the_widest_line() {
        let f = inter();
        let mut w = spec("WIDE\nW");
        w.height = None;
        w.width = Some(0.09);
        let l = layout(&f, &w).unwrap();
        assert!((l.advance() - 0.09).abs() <= 1e-15);
        w.height = Some(0.001);
        assert!(
            layout(&f, &w).unwrap().advance() < 0.09,
            "height is the most it may be"
        );
    }

    #[test]
    fn a_quarter_turn_turns_every_point() {
        let f = inter();
        let mut r = spec("L");
        r.angle = core::f64::consts::FRAC_PI_2;
        r.at = [1.0, 2.0];
        let (a, b) = (layout(&f, &spec("L")).unwrap(), layout(&f, &r).unwrap());
        let (s, c) = ryu_math::sin_cos(core::f64::consts::FRAC_PI_2);
        let p = a.glyphs[0].contours[0].runs[0].pieces()[0].start();
        let q = b.glyphs[0].contours[0].runs[0].pieces()[0].start();
        assert_eq!(
            q,
            [1.0 + (c * p[0] - s * p[1]), 2.0 + (s * p[0] + c * p[1])]
        );
    }

    #[test]
    fn bad_text_and_sizes_are_refused() {
        let f = inter();
        assert_eq!(layout(&f, &spec("")).err(), Some(LayoutError::Empty));
        assert_eq!(layout(&f, &spec(" \n ")).err(), Some(LayoutError::Empty));
        assert_eq!(
            layout(&f, &spec("a\tb")).err(),
            Some(LayoutError::Control('\t'))
        );
        let mut none = spec("A");
        none.height = None;
        assert_eq!(layout(&f, &none).err(), Some(LayoutError::BadSize));
        let mut neg = spec("A");
        neg.height = Some(-1.0);
        assert_eq!(layout(&f, &neg).err(), Some(LayoutError::BadSize));
    }

    #[test]
    fn ink_bounds_hold_the_outline_and_no_more() {
        let f = inter();
        for text in ["O", "Sg", "MERRY\nCHRISTMAS"] {
            let l = layout(&f, &spec(text)).unwrap();
            let (lo, hi) = l.ink_bounds().unwrap();
            let (mut slo, mut shi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for g in &l.glyphs {
                for c in &g.contours {
                    for r in &c.runs {
                        for p in r.pieces() {
                            for k in 0..=1000 {
                                let q = at(&p, f64::from(k) / 1000.0);
                                for a in 0..2 {
                                    assert!(
                                        q[a] >= lo[a] - 1e-15 && q[a] <= hi[a] + 1e-15,
                                        "{text}"
                                    );
                                    slo[a] = slo[a].min(q[a]);
                                    shi[a] = shi[a].max(q[a]);
                                }
                            }
                        }
                    }
                }
            }
            for a in 0..2 {
                assert!(
                    slo[a] - lo[a] <= 1e-9 && hi[a] - shi[a] <= 1e-9,
                    "{text}: tight"
                );
            }
        }
        assert!(layout(&f, &spec("  x")).unwrap().ink_bounds().is_some());
    }

    #[test]
    fn every_missing_character_is_named_once_in_order() {
        let f = inter();
        // U+F0000 and U+10FFFD are supplementary private-use: Inter has neither
        // (it has U+E000, its own mark).
        let text = "A\u{10FFFD}B\u{F0000}\u{10FFFD}";
        assert_eq!(
            layout(&f, &spec(text)).err(),
            Some(LayoutError::Missing(vec!['\u{10FFFD}', '\u{F0000}']))
        );
    }

    #[test]
    fn pairs_kern_the_layout() {
        let f = inter();
        let l = layout(&f, &spec("AV")).unwrap();
        let (a, v) = (f.glyph('A').unwrap(), f.glyph('V').unwrap());
        assert!(f.kerning(a, v) < 0.0);
        assert_eq!(
            l.advances,
            vec![l.scale * (f.advance(a) + f.kerning(a, v) + f.advance(v))]
        );
        assert!(l.advances[0] < l.scale * (f.advance(a) + f.advance(v)));
        // The V sits where A's advance plus the kerning puts it.
        let x = |l: &Layout, g: usize| l.glyphs[g].contours[0].runs[0].pieces()[0].start()[0];
        let alone = layout(&f, &spec("V")).unwrap();
        assert_eq!(
            x(&l, 1),
            l.scale * (f.advance(a) + f.kerning(a, v)) + x(&alone, 0)
        );
    }

    #[test]
    fn one_line_stands_by_its_cap_height() {
        let f = inter();
        let y = |v: VAlign| {
            let mut s = spec("H");
            s.valign = v;
            layout(&f, &s).unwrap().glyphs[0].contours[0].runs[0].pieces()[0].start()[1]
        };
        let (base, cap) = (y(VAlign::Baseline), 0.007 / f.cap_height() * f.cap_height());
        assert_eq!(y(VAlign::Top), base - cap);
        assert_eq!(y(VAlign::Middle), base - cap / 2.0);
        assert_eq!(y(VAlign::Bottom), base, "its last baseline is its first");
    }

    #[test]
    fn middle_of_several_lines_is_halfway_from_cap_top_to_last_baseline() {
        let f = inter();
        let base = layout(&f, &spec("H\nH")).unwrap();
        let mut m = spec("H\nH");
        m.valign = VAlign::Middle;
        let mid = layout(&f, &m).unwrap();
        let ls = base.scale * f.line_height();
        let y = |l: &Layout| l.glyphs[0].contours[0].runs[0].pieces()[0].start()[1];
        assert_eq!(y(&mid), y(&base) - (mid.height - ls) / 2.0);
    }

    #[test]
    fn values_that_arent_finite_are_refused() {
        let f = inter();
        let cases: [fn(&mut Spec<'_>); 6] = [
            |s| s.spacing = f64::INFINITY,
            |s| s.spacing = f64::NAN,
            |s| s.line_spacing = Some(f64::NAN),
            |s| s.angle = f64::NAN,
            |s| s.at = [f64::INFINITY, 0.0],
            |s| s.at = [0.0, f64::NAN],
        ];
        for (i, set) in cases.iter().enumerate() {
            let mut s = spec("HI\nH");
            set(&mut s);
            assert_eq!(layout(&f, &s).err(), Some(LayoutError::BadSize), "case {i}");
        }
    }
}
