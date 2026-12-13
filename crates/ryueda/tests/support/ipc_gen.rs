//! A seeded IPC-2581 board, written as text in Allegro's shapes (ryueda
//! 11.E): resistors in rows, some on the bottom mirrored and turned,
//! each joined to the next by a track (an arc where the seed says, a via
//! where the two are on different sides), a GND pour, a teardrop. Not
//! written through ryueda's own writer, so the reader is checked against
//! another.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub struct Spec {
    pub parts: usize,
    /// Copper layers: 2 or 4.
    pub layers: usize,
    pub seed: u64,
}

/// A small, fixed pseudo-random sequence (the same everywhere).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
}

/// A part's place: (x, y) mm, bottom, turn (degrees).
fn place(k: usize, rng: &mut Lcg) -> ([f64; 2], bool, u32) {
    let (row, col) = (k / 8, k % 8);
    let bottom = rng.next().is_multiple_of(4);
    let turn = if bottom {
        90
    } else {
        [0, 180][(rng.next() % 2) as usize]
    };
    (
        [5.0 + 6.0 * col as f64, 5.0 + 6.0 * row as f64],
        bottom,
        turn,
    )
}

/// A pin's board place: IPC-2581 turns before it mirrors (Mx·R).
fn pin_at(at: [f64; 2], bottom: bool, turn: u32, local: [f64; 2]) -> [f64; 2] {
    let (x, y) = match turn {
        90 => (-local[1], local[0]),
        180 => (-local[0], -local[1]),
        270 => (local[1], -local[0]),
        _ => (local[0], local[1]),
    };
    let x = if bottom { -x } else { x };
    [at[0] + x, at[1] + y]
}

fn f(v: f64) -> String {
    format!("{v:.4}")
}

/// The board written into `dir` as `gen.xml`, and the nets the file's
/// LogicalNets say (each net's pins as `designator.pin`).
pub fn write(dir: &Path, spec: &Spec) -> (PathBuf, BTreeSet<BTreeSet<String>>) {
    let mut rng = Lcg(spec.seed.wrapping_add(1));
    let places: Vec<_> = (0..spec.parts).map(|k| place(k, &mut rng)).collect();
    let pins = [[-0.8, 0.0], [0.8, 0.0]];
    let mut nets: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for k in 0..spec.parts.saturating_sub(1) {
        nets.push((
            format!("N{k}"),
            vec![
                (format!("R{}", k + 1), "2".into()),
                (format!("R{}", k + 2), "1".into()),
            ],
        ));
    }
    nets.push((
        "GND".into(),
        vec![
            ("R1".into(), "1".into()),
            (format!("R{}", spec.parts), "2".into()),
        ],
    ));
    let copper: Vec<String> = match spec.layers {
        4 => vec!["TOP".into(), "GND".into(), "PWR".into(), "BOTTOM".into()],
        _ => vec!["TOP".into(), "BOTTOM".into()],
    };
    let mut x = String::new();
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<IPC-2581 revision=\"C\" xmlns=\"http://webstds.ipc.org/2581\">\n");
    x.push_str("  <Content roleRef=\"Owner\">\n    <DictionaryStandard units=\"MILLIMETER\">\n      <EntryStandard id=\"R\"><RectCenter width=\"0.9\" height=\"0.95\"/></EntryStandard>\n      <EntryStandard id=\"V\"><Circle diameter=\"0.6\"/></EntryStandard>\n    </DictionaryStandard>\n    <DictionaryLineDesc units=\"MILLIMETER\"><EntryLineDesc id=\"W\"><LineDesc lineWidth=\"0.2\" lineEnd=\"ROUND\"/></EntryLineDesc></DictionaryLineDesc>\n  </Content>\n");
    x.push_str("  <Ecad name=\"gen\">\n    <CadHeader units=\"MILLIMETER\"/>\n    <CadData>\n");
    for (i, l) in copper.iter().enumerate() {
        let side = if i == 0 {
            "TOP"
        } else if i + 1 == copper.len() {
            "BOTTOM"
        } else {
            "INTERNAL"
        };
        x.push_str(&format!("      <Layer name=\"{l}\" layerFunction=\"CONDUCTOR\" side=\"{side}\" polarity=\"POSITIVE\"/>\n"));
    }
    x.push_str("      <Layer name=\"DRILL\" layerFunction=\"DRILL\" side=\"ALL\" polarity=\"POSITIVE\"><Span fromLayer=\"TOP\" toLayer=\"BOTTOM\"/></Layer>\n");
    let rows = spec.parts.div_ceil(8);
    let (w, h) = (55.0, 10.0 + 6.0 * rows as f64);
    x.push_str(&format!("      <Step name=\"gen\">\n        <Profile><Polygon><PolyBegin x=\"0\" y=\"0\"/><PolyStepSegment x=\"{w}\" y=\"0\"/><PolyStepSegment x=\"{w}\" y=\"{h}\"/><PolyStepSegment x=\"0\" y=\"{h}\"/><PolyStepSegment x=\"0\" y=\"0\"/></Polygon></Profile>\n"));
    x.push_str("        <Package name=\"R0603\" type=\"OTHER\"><Pin number=\"1\" type=\"SURFACE\"><Location x=\"-0.8\" y=\"0\"/><StandardPrimitiveRef id=\"R\"/></Pin><Pin number=\"2\" type=\"SURFACE\"><Location x=\"0.8\" y=\"0\"/><StandardPrimitiveRef id=\"R\"/></Pin></Package>\n");
    for (k, (at, bottom, turn)) in places.iter().enumerate() {
        let layer = if *bottom { "BOTTOM" } else { "TOP" };
        let xf = match (*bottom, *turn) {
            (false, 0) => String::new(),
            (m, t) => format!(
                "<Xform rotation=\"{t}\"{}/>",
                if m { " mirror=\"true\"" } else { "" }
            ),
        };
        x.push_str(&format!(
            "        <Component refDes=\"R{}\" packageRef=\"R0603\" layerRef=\"{layer}\" part=\"10K\" mountType=\"SMT\">{xf}<Location x=\"{}\" y=\"{}\"/></Component>\n",
            k + 1,
            f(at[0]),
            f(at[1])
        ));
    }
    for (n, pins) in &nets {
        x.push_str(&format!("        <LogicalNet name=\"{n}\">"));
        for (c, p) in pins {
            x.push_str(&format!("<PinRef pin=\"{p}\" componentRef=\"{c}\"/>"));
        }
        x.push_str("</LogicalNet>\n");
    }
    // Copper: each chain net a track from pin to pin, through a via where
    // the parts are on different sides.
    let mut top = String::new();
    let mut bot = String::new();
    let mut drill = String::new();
    for k in 0..spec.parts.saturating_sub(1) {
        let (a, ab, at_) = places[k];
        let (b, bb, bt) = places[k + 1];
        let p = pin_at(a, ab, at_, pins[1]);
        let q = pin_at(b, bb, bt, pins[0]);
        let net = format!("N{k}");
        let line = |from: [f64; 2], to: [f64; 2]| {
            format!(
                "          <Set net=\"{net}\"><Features><Polyline><PolyBegin x=\"{}\" y=\"{}\"/><PolyStepSegment x=\"{}\" y=\"{}\"/><LineDescRef id=\"W\"/></Polyline></Features></Set>\n",
                f(from[0]),
                f(from[1]),
                f(to[0]),
                f(to[1])
            )
        };
        match (ab, bb) {
            (false, false) => top.push_str(&line(p, q)),
            (true, true) => bot.push_str(&line(p, q)),
            _ => {
                let v = [
                    ((p[0] + q[0]) / 2.0 * 10.0).round() / 10.0,
                    ((p[1] + q[1]) / 2.0 * 10.0).round() / 10.0 + 1.5,
                ];
                let (on_a, on_b) = if ab {
                    (&mut bot, &mut top)
                } else {
                    (&mut top, &mut bot)
                };
                on_a.push_str(&line(p, v));
                on_b.push_str(&line(v, q));
                for layer in [&mut top, &mut bot] {
                    layer.push_str(&format!(
                        "          <Set net=\"{net}\" padUsage=\"VIA\"><Pad><Location x=\"{}\" y=\"{}\"/><StandardPrimitiveRef id=\"V\"/></Pad></Set>\n",
                        f(v[0]),
                        f(v[1])
                    ));
                }
                drill.push_str(&format!(
                    "          <Set net=\"{net}\"><Hole name=\"H{k}\" diameter=\"0.3\" platingStatus=\"VIA\" x=\"{}\" y=\"{}\"/></Set>\n",
                    f(v[0]),
                    f(v[1])
                ));
            }
        }
    }
    // Pin pads, by PinRef, on their side.
    for (k, (at, bottom, turn)) in places.iter().enumerate() {
        for (i, local) in pins.iter().enumerate() {
            let p = pin_at(*at, *bottom, *turn, *local);
            let net = nets
                .iter()
                .find(|(_, ps)| {
                    ps.iter()
                        .any(|(c, n)| *c == format!("R{}", k + 1) && *n == (i + 1).to_string())
                })
                .map(|(n, _)| n.clone())
                .unwrap_or_default();
            let s = format!(
                "          <Set net=\"{net}\" componentRef=\"R{}\"><Pad><Location x=\"{}\" y=\"{}\"/><StandardPrimitiveRef id=\"R\"/><PinRef pin=\"{}\" componentRef=\"R{}\"/></Pad></Set>\n",
                k + 1,
                f(p[0]),
                f(p[1]),
                i + 1,
                k + 1
            );
            if *bottom {
                bot.push_str(&s)
            } else {
                top.push_str(&s)
            }
        }
    }
    top.push_str("          <Set net=\"N0\" geometryUsage=\"TEARDROP\"><Features><Contour><Polygon><PolyBegin x=\"1\" y=\"1\"/><PolyStepSegment x=\"1.2\" y=\"1\"/><PolyStepSegment x=\"1.1\" y=\"1.2\"/><PolyStepSegment x=\"1\" y=\"1\"/></Polygon></Contour></Features></Set>\n");
    let pour_layer = copper[copper.len() - 1].clone();
    x.push_str(&format!(
        "        <LayerFeature layerRef=\"TOP\">\n{top}        </LayerFeature>\n"
    ));
    x.push_str(&format!(
        "        <LayerFeature layerRef=\"{pour_layer}\">\n{bot}          <Set net=\"GND\"><Features><Contour><Polygon><PolyBegin x=\"1\" y=\"{}\"/><PolyStepSegment x=\"{}\" y=\"{}\"/><PolyStepSegment x=\"{}\" y=\"{}\"/><PolyStepSegment x=\"1\" y=\"{}\"/><PolyStepSegment x=\"1\" y=\"{}\"/></Polygon></Contour></Features></Set>\n        </LayerFeature>\n",
        h - 3.0, w - 1.0, h - 3.0, w - 1.0, h - 1.0, h - 1.0, h - 3.0
    ));
    x.push_str(&format!(
        "        <LayerFeature layerRef=\"DRILL\">\n{drill}        </LayerFeature>\n"
    ));
    x.push_str("      </Step>\n    </CadData>\n  </Ecad>\n</IPC-2581>\n");
    let path = dir.join("gen.xml");
    std::fs::write(&path, x).unwrap();
    let want = nets
        .into_iter()
        .map(|(_, ps)| ps.into_iter().map(|(c, p)| format!("{c}.{p}")).collect())
        .collect();
    (path, want)
}
