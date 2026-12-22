//! Plots: a figure of one or more panels stacked over a shared x axis,
//! each with its y axis, traces and legend, drawn as [`Item`]s in
//! millimetres and written by [`crate::svg`]. ryueda's testbenches draw
//! their waveforms with it (design 1144): a transient or DC sweep in one
//! panel a quantity, an AC sweep as magnitude over phase.
//!
//! Ticks fall on exact decimal steps, 1, 2 or 5 times a power of ten, and
//! their labels are written from the integers that make them, never from
//! accumulated floats, so a figure's bytes are the same everywhere. A
//! linear axis of a unit with prefixes (`s`, `V`) is labelled in the
//! prefix its largest tick needs (`µs`); a logarithmic one has a tick a
//! decade, labelled with its prefix (`10k`), and unlabelled ticks at 2 to
//! 9 when it spans six decades or fewer. Logarithms are `ryu_math`'s.

use crate::font;
use crate::geom::{P, Path};
use crate::item::{Anchor, Item};
use crate::style::{Colour, Stroke};

/// An axis: what it shows, its unit, whether it is logarithmic, and
/// whether its unit takes SI prefixes (seconds and volts do; decibels and
/// degrees don't).
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pub label: String,
    pub unit: String,
    pub log: bool,
    pub prefixed: bool,
}

/// A trace: its legend's name and its points, in the axes' units. A
/// point that isn't finite (or isn't above zero on a logarithmic axis)
/// breaks the line.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub name: String,
    pub points: Vec<P>,
}

/// A panel: its y axis and traces.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub y: Axis,
    pub traces: Vec<Trace>,
}

/// A figure: a title, the x axis the panels share, and the panels from
/// the top down.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub title: String,
    pub x: Axis,
    pub panels: Vec<Panel>,
}

/// A tick: its value, its label (empty for a minor tick).
#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    pub value: f64,
    pub label: String,
}

/// An axis laid out: its range, whether it is logarithmic, its ticks,
/// and its unit with the prefix its labels are in.
#[derive(Clone, Debug, PartialEq)]
pub struct Scale {
    pub min: f64,
    pub max: f64,
    pub log: bool,
    pub ticks: Vec<Tick>,
    pub unit: String,
}

/// The figure's width, a panel's height and the title's band, in
/// millimetres.
pub const WIDTH: f64 = 160.0;
pub const PANEL: f64 = 70.0;
pub const TITLE: f64 = 10.0;
/// The plot area's margins within a panel: left, right, top, bottom.
const MARGINS: [f64; 4] = [22.0, 8.0, 4.0, 14.0];
/// Traces' colours, in order, again from the first after eight.
pub const PALETTE: [&str; 8] = [
    "#1f77b4", "#d62728", "#2ca02c", "#ff7f0e", "#9467bd", "#8c564b", "#e377c2", "#17becf",
];
/// The dash patterns of coincident traces, in millimetres, by a trace's
/// order among those lying on one earlier trace (22.E).
pub const DASHES: [&[f64]; 3] = [&[1.5, 1.5], &[0.6, 1.2], &[3.0, 1.0, 0.6, 1.0]];

/// A trace's width, and the most two traces may differ, placed, and
/// still be drawn as one: half of it.
const TRACE: f64 = 0.35;

/// For each of `panel`'s traces, the earlier trace it coincides with, if
/// any: every point of both placed by `at` (millimetres) within half a
/// trace's width of each other over at least 95 % of the x range, the
/// two having the same x values. The first earlier trace that qualifies
/// is the one named.
fn coincident(panel: &Panel, at: &dyn Fn(P) -> Option<P>) -> Vec<Option<usize>> {
    let placed: Vec<Vec<Option<P>>> = panel
        .traces
        .iter()
        .map(|t| t.points.iter().map(|q| at(*q)).collect())
        .collect();
    let on = |a: usize, b: usize| -> bool {
        let (ta, tb) = (&panel.traces[a].points, &panel.traces[b].points);
        if ta.len() != tb.len() || ta.len() < 2 || ta.iter().zip(tb).any(|(p, q)| p[0] != q[0]) {
            return false;
        }
        let span = ta[ta.len() - 1][0] - ta[0][0];
        if span.is_nan() || span <= 0.0 {
            return false;
        }
        let near = |k: usize| match (placed[a][k], placed[b][k]) {
            (Some(p), Some(q)) => (p[1] - q[1]).abs() <= TRACE / 2.0,
            _ => false,
        };
        let mut covered = 0.0;
        for k in 1..ta.len() {
            if near(k - 1) && near(k) {
                covered += ta[k][0] - ta[k - 1][0];
            }
        }
        covered >= 0.95 * span
    };
    (0..panel.traces.len())
        .map(|b| (0..b).find(|a| on(*a, b)))
        .collect()
}
const GRID: Colour = Colour(0xe0, 0xe0, 0xe0);
const LABEL: f64 = 2.5;

/// Ten to the `k`: the nearest `f64` to the decimal.
fn pow10(k: i32) -> f64 {
    format!("1e{k}").parse().unwrap_or(f64::NAN)
}

/// The integer `n` times ten to the `k`, as the decimal `n·10^k`.
fn num(n: i64, k: i32) -> f64 {
    format!("{n}e{k}").parse().unwrap_or(f64::NAN)
}

/// `floor(log10(v))` for `v` above zero, exact at powers of ten.
pub fn decade(v: f64) -> i32 {
    let mut e = (ryu_math::ln(v) / ryu_math::ln(10.0)).floor() as i32;
    while pow10(e + 1) <= v {
        e += 1;
    }
    while pow10(e) > v {
        e -= 1;
    }
    e
}

/// `n·10^k` written as a decimal: `25`, `0.5`, `-1.25`, `3000`.
pub fn decimal(n: i64, k: i32) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let digits = n.unsigned_abs().to_string();
    if n == 0 {
        return "0".to_owned();
    }
    if k >= 0 {
        return format!("{sign}{digits}{}", "0".repeat(k as usize));
    }
    let places = k.unsigned_abs() as usize;
    let padded = format!("{digits:0>width$}", width = places + 1);
    let (int, frac) = padded.split_at(padded.len() - places);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{frac}")
    }
}

/// The SI prefix of a power of ten that is a multiple of three, from
/// femto to tera.
fn prefix(p: i32) -> &'static str {
    match p {
        -15 => "f",
        -12 => "p",
        -9 => "n",
        -6 => "\u{b5}",
        -3 => "m",
        3 => "k",
        6 => "M",
        9 => "G",
        12 => "T",
        _ => "",
    }
}

/// A linear axis over `lo` to `hi`: the smallest step of 1, 2 or 5 times
/// a power of ten that covers the range in at most eight intervals, the
/// range widened to whole steps. An empty or flat range is widened first.
pub fn linear(lo: f64, hi: f64, unit: &str, prefixed: bool) -> Scale {
    let (mut lo, mut hi) = if lo.is_finite() && hi.is_finite() {
        (lo, hi)
    } else {
        (0.0, 1.0)
    };
    if hi <= lo {
        let pad = if lo == 0.0 { 1.0 } else { lo.abs() / 10.0 };
        lo -= pad;
        hi += pad;
    }
    let e0 = decade((hi - lo) / 8.0);
    let mut chosen = (1, e0 + 2, 0, 0);
    'find: for e in e0..=e0 + 2 {
        for mult in [1_i64, 2, 5] {
            let step = num(mult, e);
            let first = (lo / step + 1e-9).floor() as i64;
            let last = (hi / step - 1e-9).ceil() as i64;
            if last - first <= 8 {
                chosen = (mult, e, first, last);
                break 'find;
            }
        }
    }
    let (mult, e, first, last) = chosen;
    let ends = [first * mult, last * mult];
    let big = ends.iter().map(|n| num(n.abs(), e)).fold(0.0, f64::max);
    let p = if prefixed && big > 0.0 {
        (decade(big).div_euclid(3) * 3).clamp(-15, 12)
    } else {
        0
    };
    let ticks = (first..=last)
        .map(|m| Tick {
            value: num(m * mult, e),
            label: decimal(m * mult, e - p),
        })
        .collect();
    Scale {
        min: num(first * mult, e),
        max: num(last * mult, e),
        log: false,
        ticks,
        unit: format!("{}{unit}", if prefixed { prefix(p) } else { "" }),
    }
}

/// A logarithmic axis over `lo` to `hi` (both above zero): whole decades,
/// a labelled tick a decade, and unlabelled ticks at 2 to 9 times each
/// when it spans six decades or fewer.
pub fn logarithmic(lo: f64, hi: f64, unit: &str) -> Scale {
    let (lo, hi) = if lo > 0.0 && hi.is_finite() && hi >= lo {
        (lo, hi)
    } else {
        (1.0, 10.0)
    };
    let first = decade(lo);
    let mut last = decade(hi);
    if pow10(last) < hi {
        last += 1;
    }
    if last == first {
        last += 1;
    }
    let mut ticks = Vec::new();
    for k in first..=last {
        let p = (k.div_euclid(3) * 3).clamp(-15, 12);
        ticks.push(Tick {
            value: pow10(k),
            label: format!("{}{}", decimal(1, k - p), prefix(p)),
        });
        if k < last && last - first <= 6 {
            for m in 2..=9 {
                ticks.push(Tick {
                    value: num(m, k),
                    label: String::new(),
                });
            }
        }
    }
    Scale {
        min: pow10(first),
        max: pow10(last),
        log: true,
        ticks,
        unit: unit.to_owned(),
    }
}

impl Scale {
    /// Where `v` falls along the axis, 0 at its start and 1 at its end;
    /// `None` for a value a logarithmic axis can't place.
    pub fn place(&self, v: f64) -> Option<f64> {
        if !v.is_finite() {
            return None;
        }
        if self.log {
            if v <= 0.0 {
                return None;
            }
            let (a, b) = (ryu_math::ln(self.min), ryu_math::ln(self.max));
            Some((ryu_math::ln(v) - a) / (b - a))
        } else {
            Some((v - self.min) / (self.max - self.min))
        }
    }
}

/// An axis's scale over `values`, those it can place.
fn scale_of(axis: &Axis, values: impl Iterator<Item = f64>) -> Scale {
    let (lo, hi) = values
        .filter(|v| v.is_finite() && (!axis.log || *v > 0.0))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    if axis.log {
        logarithmic(lo, hi, &axis.unit)
    } else {
        linear(lo, hi, &axis.unit, axis.prefixed)
    }
}

fn stroke(colour: Colour, width: f64) -> Stroke {
    Stroke {
        colour,
        width,
        dash: Vec::new(),
        kind: None,
    }
}

fn line(points: &[P], s: Stroke) -> Item {
    Item::Path {
        path: Path::polyline(points, false),
        stroke: Some(s),
        fill: None,
    }
}

fn text(t: &str, at: P, size: f64, anchor: Anchor, angle: f64) -> Item {
    Item::Text {
        text: t.to_owned(),
        at,
        size,
        angle,
        anchor,
        colour: Colour::BLACK,
    }
}

/// An axis's title: its label and unit, `time (µs)`.
fn title(axis: &Axis, s: &Scale) -> String {
    if s.unit.is_empty() {
        axis.label.clone()
    } else {
        format!("{} ({})", axis.label, s.unit)
    }
}

/// The figure's size in millimetres and its items, in drawing order:
/// the title, then each panel's grid, frame, ticks and labels, traces
/// and legend.
pub fn items(f: &Figure) -> (P, Vec<Item>) {
    let n = f.panels.len().max(1);
    let height = TITLE + PANEL * n as f64;
    let mut out = vec![text(
        &f.title,
        [WIDTH / 2.0, height - TITLE + 3.0],
        3.5,
        Anchor::Middle,
        0.0,
    )];
    let xs = scale_of(
        &f.x,
        f.panels
            .iter()
            .flat_map(|p| p.traces.iter().flat_map(|t| t.points.iter().map(|q| q[0]))),
    );
    let [ml, mr, mt, mb] = MARGINS;
    for (i, panel) in f.panels.iter().enumerate() {
        let top = height - TITLE - PANEL * i as f64;
        let (x0, x1) = (ml, WIDTH - mr);
        let (y0, y1) = (top - PANEL + mb, top - mt);
        let ys = scale_of(
            &panel.y,
            panel
                .traces
                .iter()
                .flat_map(|t| t.points.iter().map(|q| q[1])),
        );
        let at = |q: P| -> Option<P> {
            Some([
                x0 + xs.place(q[0])? * (x1 - x0),
                y0 + ys.place(q[1])? * (y1 - y0),
            ])
        };
        // The grid at labelled ticks, then the frame over it.
        for t in xs.ticks.iter().filter(|t| !t.label.is_empty()) {
            if let Some(u) = xs.place(t.value) {
                let x = x0 + u * (x1 - x0);
                out.push(line(&[[x, y0], [x, y1]], stroke(GRID, 0.1)));
            }
        }
        for t in ys.ticks.iter().filter(|t| !t.label.is_empty()) {
            if let Some(u) = ys.place(t.value) {
                let y = y0 + u * (y1 - y0);
                out.push(line(&[[x0, y], [x1, y]], stroke(GRID, 0.1)));
            }
        }
        out.push(Item::Path {
            path: Path::polyline(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], true),
            stroke: Some(stroke(Colour::BLACK, 0.25)),
            fill: None,
        });
        for t in &xs.ticks {
            let Some(u) = xs.place(t.value) else { continue };
            let x = x0 + u * (x1 - x0);
            let len = if t.label.is_empty() { 0.8 } else { 1.5 };
            out.push(line(&[[x, y0], [x, y0 + len]], stroke(Colour::BLACK, 0.2)));
            if !t.label.is_empty() {
                out.push(text(&t.label, [x, y0 - 4.0], LABEL, Anchor::Middle, 0.0));
            }
        }
        for t in &ys.ticks {
            let Some(u) = ys.place(t.value) else { continue };
            let y = y0 + u * (y1 - y0);
            let len = if t.label.is_empty() { 0.8 } else { 1.5 };
            out.push(line(&[[x0, y], [x0 + len, y]], stroke(Colour::BLACK, 0.2)));
            if !t.label.is_empty() {
                out.push(text(&t.label, [x0 - 1.5, y - 0.9], LABEL, Anchor::End, 0.0));
            }
        }
        out.push(text(
            &title(&f.x, &xs),
            [(x0 + x1) / 2.0, y0 - 9.5],
            3.0,
            Anchor::Middle,
            0.0,
        ));
        out.push(text(
            &title(&panel.y, &ys),
            [x0 - 16.0, (y0 + y1) / 2.0],
            3.0,
            Anchor::Middle,
            std::f64::consts::FRAC_PI_2,
        ));
        let lies_on = coincident(panel, &at);
        // A coincident trace's order among those on the same trace.
        let order: Vec<usize> = (0..panel.traces.len())
            .map(|k| match lies_on[k] {
                Some(a) => (0..k).filter(|j| lies_on[*j] == Some(a)).count(),
                None => 0,
            })
            .collect();
        let pen = |k: usize, colour: Colour, width: f64| {
            let mut s = stroke(colour, width);
            if lies_on[k].is_some() {
                s.dash = DASHES[order[k] % DASHES.len()].to_vec();
            }
            s
        };
        // Each trace, broken where a point can't be placed.
        for (k, t) in panel.traces.iter().enumerate() {
            let colour = Colour::hex(PALETTE[k % PALETTE.len()]);
            let mut run: Vec<P> = Vec::new();
            for q in &t.points {
                match at(*q) {
                    Some(p) => run.push(p),
                    None => {
                        if run.len() > 1 {
                            out.push(line(&run, pen(k, colour, 0.35)));
                        }
                        run.clear();
                    }
                }
            }
            if run.len() > 1 {
                out.push(line(&run, pen(k, colour, 0.35)));
            }
        }
        // The legend, in the plot area's top right corner.
        if !panel.traces.is_empty() {
            let names: Vec<String> = panel
                .traces
                .iter()
                .enumerate()
                .map(|(k, t)| match lies_on[k] {
                    Some(a) => format!("{} (on {})", t.name, panel.traces[a].name),
                    None => t.name.clone(),
                })
                .collect();
            let w = names
                .iter()
                .map(|t| font::width(t, LABEL))
                .fold(0.0, f64::max)
                + 10.0;
            let h = 3.5 * panel.traces.len() as f64 + 1.5;
            let (lx, ly) = (x1 - 2.0 - w, y1 - 2.0);
            out.push(Item::Path {
                path: Path::polyline(
                    &[[lx, ly - h], [lx + w, ly - h], [lx + w, ly], [lx, ly]],
                    true,
                ),
                stroke: Some(stroke(GRID, 0.2)),
                fill: Some(Colour::WHITE),
            });
            for k in 0..panel.traces.len() {
                let y = ly - 3.5 * (k as f64 + 1.0);
                let colour = Colour::hex(PALETTE[k % PALETTE.len()]);
                out.push(line(
                    &[[lx + 1.5, y + 0.9], [lx + 7.0, y + 0.9]],
                    pen(k, colour, 0.6),
                ));
                out.push(text(&names[k], [lx + 8.5, y], LABEL, Anchor::Start, 0.0));
            }
        }
    }
    ([WIDTH, height], out)
}

/// The figure as SVG on white.
pub fn svg(f: &Figure) -> String {
    let (size, items) = items(f);
    crate::svg::write(size, &items, Some(Colour::WHITE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Coincident traces (22.E, #1537 item 3): a later trace within half
    /// a stroke of an earlier one over 95 % of the x range is drawn
    /// dashed, and the legend says which it lies on; one that departs
    /// isn't.
    #[test]
    fn coincident_traces_are_dashed_and_named() {
        let ramp = |k: f64| {
            (0..=100)
                .map(|i| [i as f64, k * i as f64])
                .collect::<Vec<P>>()
        };
        let f = Figure {
            title: "t".into(),
            x: Axis {
                label: "time".into(),
                unit: "s".into(),
                log: false,
                prefixed: true,
            },
            panels: vec![Panel {
                y: Axis {
                    label: "v".into(),
                    unit: "V".into(),
                    log: false,
                    prefixed: true,
                },
                traces: vec![
                    Trace {
                        name: "SDA".into(),
                        points: ramp(1.0),
                    },
                    Trace {
                        name: "SCL".into(),
                        points: ramp(1.0),
                    },
                    Trace {
                        name: "INT".into(),
                        points: ramp(0.5),
                    },
                ],
            }],
        };
        let (_, items) = items(&f);
        let dashed: Vec<&Stroke> = items
            .iter()
            .filter_map(|i| match i {
                Item::Path {
                    stroke: Some(s), ..
                } if !s.dash.is_empty() => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(dashed.len(), 2, "SCL's trace and its legend sample");
        assert!(dashed.iter().all(|s| s.dash == DASHES[0]));
        let texts: Vec<&str> = items
            .iter()
            .filter_map(|i| match i {
                Item::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"SCL (on SDA)"), "{texts:?}");
        assert!(texts.contains(&"INT"));
        assert_eq!(
            coincident(&f.panels[0], &|q| Some(q)),
            [None, Some(0), None]
        );
    }

    fn labels(s: &Scale) -> Vec<&str> {
        s.ticks
            .iter()
            .filter(|t| !t.label.is_empty())
            .map(|t| t.label.as_str())
            .collect()
    }

    #[test]
    fn decimals_are_written_from_their_integers() {
        assert_eq!(decimal(25, 0), "25");
        assert_eq!(decimal(5, -1), "0.5");
        assert_eq!(decimal(-125, -2), "-1.25");
        assert_eq!(decimal(3, 3), "3000");
        assert_eq!(decimal(10, -1), "1");
        assert_eq!(decimal(0, -6), "0");
        assert_eq!(decimal(1, -6), "0.000001");
        assert_eq!(decade(1000.0), 3);
        assert_eq!(decade(999.999), 2);
        assert_eq!(decade(1e-6), -6);
        assert_eq!(decade(2.5e-6), -6);
    }

    #[test]
    fn linear_ticks_are_one_two_or_five_steps_in_a_prefix() {
        let s = linear(0.0, 25e-6, "s", true);
        assert_eq!(labels(&s), ["0", "5", "10", "15", "20", "25"]);
        assert_eq!((s.unit.as_str(), s.min, s.max), ("\u{b5}s", 0.0, 25e-6));
        let s = linear(-0.3, 3.3, "V", true);
        assert_eq!(
            labels(&s),
            ["-0.5", "0", "0.5", "1", "1.5", "2", "2.5", "3", "3.5"]
        );
        assert_eq!(s.unit, "V");
        assert_eq!(s.ticks[1].value, 0.0);
        assert_eq!(s.ticks[2].value, 0.5);
        let s = linear(-185.0, 0.0, "deg", false);
        assert_eq!(labels(&s), ["-200", "-150", "-100", "-50", "0"]);
        assert_eq!(s.unit, "deg");
        // A flat trace is widened about its value.
        let s = linear(3.3, 3.3, "V", true);
        assert!(s.min < 3.3 && s.max > 3.3, "{s:?}");
        assert_eq!(
            labels(&linear(f64::NAN, 1.0, "V", true)),
            ["0", "0.2", "0.4", "0.6", "0.8", "1"]
        );
    }

    #[test]
    fn logarithmic_ticks_are_decades_with_prefixes() {
        let s = logarithmic(1.0, 1e9, "Hz");
        assert_eq!(
            labels(&s),
            [
                "1", "10", "100", "1k", "10k", "100k", "1M", "10M", "100M", "1G"
            ]
        );
        assert_eq!(s.ticks.len(), 10, "no minor ticks over nine decades");
        let s = logarithmic(150.0, 2e4, "Hz");
        assert_eq!(labels(&s), ["100", "1k", "10k", "100k"]);
        assert_eq!(s.ticks.len(), 4 + 3 * 8);
        assert!((s.place(1e3).unwrap() - 1.0 / 3.0).abs() < 1e-15);
        assert_eq!(s.place(0.0), None);
    }

    fn figure() -> Figure {
        let f: Vec<f64> = (0..=40)
            .map(|i| ryu_math::pow(10.0, f64::from(i) / 10.0))
            .collect();
        let mag = f
            .iter()
            .map(|f| {
                [
                    *f,
                    -10.0 * ryu_math::ln(1.0 + (f / 100.0) * (f / 100.0)) / ryu_math::ln(10.0),
                ]
            })
            .collect();
        let phase = f
            .iter()
            .map(|f| {
                [
                    *f,
                    -ryu_math::atan2(*f, 100.0) * 180.0 / std::f64::consts::PI,
                ]
            })
            .collect();
        let axis = |label: &str, unit: &str, log, prefixed| Axis {
            label: label.into(),
            unit: unit.into(),
            log,
            prefixed,
        };
        Figure {
            title: "RC <low-pass>: ac".into(),
            x: axis("frequency", "Hz", true, true),
            panels: vec![
                Panel {
                    y: axis("magnitude", "dB", false, false),
                    traces: vec![Trace {
                        name: "out".into(),
                        points: mag,
                    }],
                },
                Panel {
                    y: axis("phase", "deg", false, false),
                    traces: vec![Trace {
                        name: "out".into(),
                        points: phase,
                    }],
                },
            ],
        }
    }

    #[test]
    fn a_figure_is_the_same_bytes_every_time() {
        let a = svg(&figure());
        assert_eq!(a, svg(&figure()));
        assert!(
            a.starts_with(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"160mm\" height=\"150mm\""
            ),
            "{a}"
        );
    }

    #[test]
    fn a_figure_draws_its_title_ticks_labels_traces_and_legends() {
        let s = svg(&figure());
        assert!(s.contains(">RC &lt;low-pass&gt;: ac</text>"), "{s}");
        for label in ["1", "10", "100", "1k", "10k"] {
            assert!(
                s.contains(&format!(
                    "text-anchor=\"middle\" fill=\"#000000\">{label}</text>"
                )),
                "{label}"
            );
        }
        assert!(s.contains(">frequency (Hz)</text>"));
        assert!(s.contains(">magnitude (dB)</text>"));
        assert!(s.contains(">phase (deg)</text>"));
        assert!(s.contains("rotate(-90 "));
        // Two panels, each with its legend and its trace in the first colour.
        assert_eq!(s.matches(">out</text>").count(), 2);
        assert_eq!(
            s.matches("stroke=\"#1f77b4\" stroke-width=\"0.35\"")
                .count(),
            2
        );
        // The phase, −0.6° to −84°, in steps of 20° from −100°.
        assert!(
            s.contains(">-100</text>") && s.contains(">-20</text>"),
            "{s}"
        );
    }

    #[test]
    fn points_an_axis_cant_place_break_a_trace() {
        let f = Figure {
            title: "t".into(),
            x: Axis {
                label: "f".into(),
                unit: "Hz".into(),
                log: true,
                prefixed: true,
            },
            panels: vec![Panel {
                y: Axis {
                    label: "v".into(),
                    unit: "V".into(),
                    log: false,
                    prefixed: true,
                },
                traces: vec![Trace {
                    name: "a".into(),
                    points: vec![
                        [1.0, 0.0],
                        [10.0, 1.0],
                        [0.0, 2.0],
                        [100.0, f64::NAN],
                        [1e3, 1.0],
                        [1e4, 0.5],
                    ],
                }],
            }],
        };
        let s = svg(&f);
        assert_eq!(
            s.matches("stroke=\"#1f77b4\" stroke-width=\"0.35\"")
                .count(),
            2
        );
    }
}
