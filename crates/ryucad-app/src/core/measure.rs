//! Measurement as the window shows it: the Measure tool's picks and the
//! last `measure` answer, the Mass properties panel's `mass` answer, and
//! the Clearance dialog's `clearance` answer. Everything is read from the
//! daemon; nothing is worked out here.

use ryucad::error::Error;
use serde_json::{Value, json};

/// A label and the value it reads, as a panel lists them.
pub type Line = (String, String);

/// A value of an answer as people read it: its text in the default unit,
/// and `(exact)` or its bound in SI units.
pub fn shown(v: &Value) -> String {
    let text = v["value"].as_str().unwrap_or_default();
    if v["exact"] == true {
        return format!("{text} (exact)");
    }
    let units = [
        ("bound_m", "m"),
        ("bound_m2", "m²"),
        ("bound_m3", "m³"),
        ("bound_rad", "rad"),
        ("bound_kg", "kg"),
        ("bound_kg_m2", "kg m²"),
    ];
    for (key, unit) in units {
        if let Some(b) = v[key].as_f64() {
            return format!("{text} (± {b:.2e} {unit})");
        }
    }
    text.to_owned()
}

fn point(v: &Value) -> Option<[f64; 3]> {
    let a = v["m"].as_array()?;
    Some([
        a.first()?.as_f64()?,
        a.get(1)?.as_f64()?,
        a.get(2)?.as_f64()?,
    ])
}

/// Adds a value (or a point) to `out` if the answer has it.
fn add(out: &mut Vec<Line>, label: &str, v: &Value) {
    if v.is_object() {
        let text = if v.get("m").is_some_and(Value::is_array) {
            v["value"].as_str().unwrap_or_default().to_owned()
        } else {
            shown(v)
        };
        out.push((label.to_owned(), text));
    }
}

/// The lines of a `measure` answer, in a fixed order.
fn lines(v: &Value) -> Vec<Line> {
    let mut out = Vec::new();
    add(&mut out, "Normal distance", &v["normal_distance"]);
    for (label, key) in [
        ("Distance", "distance"),
        ("Angle", "angle"),
        ("Supplement", "supplement"),
        ("Point", "point"),
        ("Length", "length"),
        ("Area", "area"),
        ("Volume", "volume"),
        ("Start", "start"),
        ("End", "end"),
        ("Diameter", "diameter"),
        ("Radius", "radius"),
        ("Total", "total"),
    ] {
        add(&mut out, label, &v[key]);
    }
    // A chain's segments, in order (35.D).
    for (k, s) in v["segments"].as_array().into_iter().flatten().enumerate() {
        add(&mut out, &format!("Segment {}", k + 1), &s["distance"]);
    }
    // Components in the answer's frame.
    for (label, key) in [("ΔX", "dx"), ("ΔY", "dy"), ("ΔZ", "dz")] {
        add(&mut out, label, &v["components"][key]);
    }
    // Two holes' edges or bores: how far apart their centres are (#1053).
    let centres = &v["centres"];
    add(&mut out, "Centres", &centres["distance"]);
    if centres["parallel"] == true {
        out.push(("Axes".to_owned(), "parallel".to_owned()));
    }
    if let Some(r) = v["rule"].as_str() {
        out.push(("Rule".to_owned(), r.to_owned()));
    }
    let shape = &v["shape"];
    if let Some(t) = shape["type"].as_str() {
        out.push(("Shape".to_owned(), t.to_owned()));
        for (label, key) in [
            ("Radius", "radius"),
            ("Major radius", "major"),
            ("Minor radius", "minor"),
            ("Angle", "angle"),
            ("Half-angle", "half_angle"),
            ("Centre", "centre"),
            ("Origin", "origin"),
            ("Apex", "apex"),
        ] {
            add(&mut out, label, &shape[key]);
        }
        for (label, key) in [
            ("Direction", "direction"),
            ("Axis", "axis"),
            ("Normal", "normal"),
        ] {
            if let Some(d) = shape[key].as_array() {
                let c: Vec<String> = d
                    .iter()
                    .map(|x| format!("{:.6}", x.as_f64().unwrap_or_default()))
                    .collect();
                out.push((label.to_owned(), format!("({})", c.join(", "))));
            }
        }
    }
    out
}

/// What the tool last measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub lines: Vec<Line>,
    /// Between two entities, their nearest points: where the dimension
    /// line is drawn.
    pub line: Option<([f64; 3], [f64; 3])>,
    /// The distance as the dimension line's label writes it.
    pub label: Option<String>,
    /// Between two holes' edges or bores, their centres' points (#1053):
    /// a second dimension line, with its label.
    pub centre_line: Option<([f64; 3], [f64; 3])>,
    pub centre_label: Option<String>,
    /// A chain's segments (35.D): a dimension line each, with its label.
    pub segments: Vec<([f64; 3], [f64; 3], String)>,
}

impl Reading {
    pub fn of(v: &Value) -> Reading {
        let pts = v["points"].as_array();
        let line = pts.and_then(|p| Some((point(p.first()?)?, point(p.get(1)?)?)));
        let c = &v["centres"];
        let cpts = c["points"].as_array();
        let segments = v["segments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let p = s["points"].as_array()?;
                let text = s["distance"]["value"].as_str()?.to_owned();
                Some((point(p.first()?)?, point(p.get(1)?)?, text))
            })
            .collect();
        // Parallel planes' normal distance is the headline (35.D).
        let label = v["normal_distance"]["value"]
            .as_str()
            .or(v["distance"]["value"].as_str())
            .map(str::to_owned);
        Reading {
            lines: lines(v),
            line,
            label,
            centre_line: cpts.and_then(|p| Some((point(p.first()?)?, point(p.get(1)?)?))),
            centre_label: c["distance"]["value"].as_str().map(str::to_owned),
            segments,
        }
    }
}

/// At most this many picks (design 1087).
pub const MAX_PICKS: usize = 8;
/// The session's results kept, at most.
pub const HISTORY: usize = 20;

/// The options a result is measured with, shown only when asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub open: bool,
    pub mode: Option<String>,
    /// Projected's direction as `measure` takes it: `x`, `y`, `z`,
    /// `screen`, a reference, or `{direction, from?}`, kept as given so a
    /// spec opened measures exactly what it did.
    pub onto: Option<Value>,
    /// Projected: in the plane square to `onto` (two points).
    pub in_plane: bool,
    pub frame: Option<String>,
    pub unit: Option<String>,
    pub precision: Option<u32>,
}

/// A result kept: its spec, its answer and how it reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub spec: Value,
    pub answer: Value,
    pub reading: Reading,
}

impl Kept {
    /// The CLI line that measures it again.
    pub fn command(&self) -> String {
        command(&self.spec)
    }

    /// What Copy puts on the clipboard: the CLI line, then its values.
    pub fn text(&self) -> String {
        let mut out = vec![self.command()];
        out.extend(self.reading.lines.iter().map(|(l, v)| format!("{l}: {v}")));
        out.join("\n")
    }
}

/// A pick as the CLI writes it: `REF`, `REF@centre`, `REF@q1`,
/// `REF@x,y,z`, `EDGE^FACE`, `@x,y,z`.
pub fn pick_text(p: &Value) -> String {
    if let Some(r) = p.as_str() {
        return r.to_owned();
    }
    let pt = |q: &Value| {
        q.as_array()
            .map(|a| {
                a.iter()
                    .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned))
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default()
    };
    if let Some(m) = p["intersection"].as_array() {
        let r = |k: usize| m.get(k).and_then(Value::as_str).unwrap_or("");
        return format!("{}^{}", r(0), r(1));
    }
    if p.get("ref").is_none() {
        return format!("@{}", pt(&p["point"]));
    }
    let r = p["ref"].as_str().unwrap_or("");
    match p["at"].as_str() {
        Some("quadrant") => format!("{r}@q{}", p["n"]),
        Some("point") => format!("{r}@{}", pt(&p["point"])),
        Some(at) => format!("{r}@{at}"),
        None => r.to_owned(),
    }
}

/// The CLI line for a spec: `ryucad measure` and its picks, then its
/// options.
pub fn command(spec: &Value) -> String {
    let mut out = vec!["ryucad measure".to_owned()];
    out.extend(
        spec["picks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(pick_text),
    );
    for (k, flag) in [
        ("mode", "--mode"),
        ("onto", "--onto"),
        ("frame", "--frame"),
        ("unit", "--unit"),
        ("precision", "--precision"),
    ] {
        match &spec[k] {
            Value::Null => {}
            Value::String(s) => out.push(format!("{flag} {s}")),
            Value::Object(o) if o.get("from").and_then(Value::as_str) == Some("screen") => {
                out.push(format!("{flag} screen"))
            }
            v => out.push(format!("{flag} {v}")),
        }
    }
    if spec["in_plane"] == true {
        out.push("--in-plane".into());
    }
    out.join(" ")
}

/// The snap points an entity offers (design 1087), by its kind and its
/// shape's type as `measure` names it: a circular edge its centre,
/// middle, ends and quadrants; another edge its middle and ends; a
/// sphere, cylinder, cone or torus face its centre; else none.
pub fn snaps(
    reference: &str,
    kind: ryucad::entity::Target,
    shape: Option<&str>,
) -> Vec<(String, Value)> {
    use ryucad::entity::{EntityKind, Target};
    let at = |a: &str| json!({"ref": reference, "at": a});
    let ends = || {
        vec![
            ("Middle".to_owned(), at("mid")),
            ("Start".to_owned(), at("start")),
            ("End".to_owned(), at("end")),
        ]
    };
    match (kind, shape) {
        (Target::Body(EntityKind::Edge), Some("arc" | "circle")) => {
            let mut out = vec![("Centre".to_owned(), at("centre"))];
            out.extend(ends());
            for n in 0..4u8 {
                out.push((
                    format!("{}°", u32::from(n) * 90),
                    json!({"ref": reference, "at": "quadrant", "n": n}),
                ));
            }
            out
        }
        (Target::Body(EntityKind::Edge), _) => ends(),
        (Target::Body(EntityKind::Face), Some("sphere" | "cylinder" | "cone" | "torus")) => {
            vec![("Centre".to_owned(), at("centre"))]
        }
        _ => Vec::new(),
    }
}

/// An entity's snap points offered where it was clicked: asked of the
/// daemon (its shape), then chosen from.
#[derive(Clone, Debug, PartialEq)]
pub struct Snaps {
    pub reference: String,
    pub kind: ryucad::entity::Target,
    /// Where the chooser opens, in screen points.
    pub at: [f32; 2],
    /// `None` until the daemon says the entity's shape.
    pub offered: Option<Vec<(String, Value)>>,
}

/// Tools > Measure (design 1087): while on, picks in the viewport
/// accumulate (up to [`MAX_PICKS`]) and are measured as they change, with
/// the tool's options, shown to everyone. Results can be kept, and the
/// session's last [`HISTORY`] reopened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tool {
    pub on: bool,
    /// The picks measured, as `measure`'s pick values.
    pub picks: Vec<Value>,
    /// The answer for `picks`, once it has come.
    pub reading: Option<Reading>,
    pub answer: Option<Value>,
    pub error: Option<Error>,
    pub options: Options,
    /// Results kept, newest first.
    pub results: Vec<Kept>,
    pub history: std::collections::VecDeque<Kept>,
    /// Tools > Points only: picks are vertices and snap points.
    pub points_only: bool,
    pub preview: Preview,
    /// Alt+click's (or Points only's) snap chooser, open.
    pub snaps: Option<Snaps>,
}

impl Tool {
    /// Turns the tool on or off; the picks and what they measured go,
    /// results, history and options stay.
    pub fn set(&mut self, on: bool) {
        self.on = on;
        self.picks.clear();
        self.reading = None;
        self.answer = None;
        self.error = None;
        self.preview = Preview::default();
        self.snaps = None;
    }

    /// Adds a pick, or takes one picked already away; at most
    /// [`MAX_PICKS`]. The picks to measure now.
    pub fn pick(&mut self, pick: Value) -> Vec<Value> {
        if let Some(i) = self.picks.iter().position(|p| *p == pick) {
            self.picks.remove(i);
        } else if self.picks.len() < MAX_PICKS {
            self.picks.push(pick);
        }
        self.preview.picks_changed();
        self.reading = None;
        self.answer = None;
        self.error = None;
        self.picks.clone()
    }

    /// Esc: the picks go first (true), then the tool (false: leave it).
    pub fn escape(&mut self) -> bool {
        if self.picks.is_empty() {
            return false;
        }
        self.picks.clear();
        self.preview.picks_changed();
        self.reading = None;
        self.answer = None;
        self.error = None;
        true
    }

    /// The current answer kept: listed first, and in the history.
    pub fn keep(&mut self) {
        let (Some(answer), Some(reading)) = (self.answer.clone(), self.reading.clone()) else {
            return;
        };
        let k = Kept {
            spec: answer["spec"].clone(),
            answer,
            reading,
        };
        self.results.insert(0, k.clone());
        self.history.push_front(k);
        self.history.truncate(HISTORY);
    }

    /// The kept results to draw besides the current reading: one just
    /// kept is the current reading, drawn once.
    pub fn kept_drawn(&self) -> impl Iterator<Item = &Kept> {
        let current = self.answer.as_ref().map(|a| &a["spec"]);
        self.results
            .iter()
            .filter(move |k| current.is_none_or(|c| *c != k.spec))
    }

    /// The request for the picks: the options, shown to everyone.
    pub fn args(&self) -> ryucad::proto::MeasureArgs {
        ryucad::proto::MeasureArgs {
            picks: self.picks.clone(),
            mode: self.options.mode.clone(),
            onto: self.options.onto.clone(),
            in_plane: self.options.in_plane,
            frame: self.options.frame.clone(),
            unit: self.options.unit.clone(),
            precision: self.options.precision,
            show: true,
            ..Default::default()
        }
    }

    /// A spec opened (History's Open, a participant's shown measurement):
    /// its picks and options become the tool's.
    pub fn open_spec(&mut self, spec: &Value) {
        let text = |k: &str| match &spec[k] {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            Value::Object(o) if o.get("from").and_then(Value::as_str) == Some("screen") => {
                Some("screen".to_owned())
            }
            v => Some(v.to_string()),
        };
        self.picks = spec["picks"].as_array().cloned().unwrap_or_default();
        self.picks.truncate(MAX_PICKS);
        self.options = Options {
            open: self.options.open,
            mode: text("mode"),
            onto: Some(spec["onto"].clone()).filter(|o| !o.is_null()),
            in_plane: spec["in_plane"] == true,
            frame: text("frame"),
            unit: text("unit"),
            precision: spec["precision"].as_u64().map(|p| p as u32),
        };
        self.reading = None;
        self.answer = None;
        self.error = None;
    }

    /// The answer for `asked`; dropped when the picks have moved on.
    pub fn take(&mut self, asked: &[Value], v: &Value) {
        if self.picks == asked {
            self.reading = Some(Reading::of(v));
            self.answer = Some(v.clone());
            self.error = None;
        }
    }

    pub fn failed(&mut self, asked: &[Value], e: Error) {
        if self.picks == asked {
            self.reading = None;
            self.answer = None;
            self.error = Some(e);
        }
    }

    /// What Copy puts on the clipboard: the CLI line that measures it
    /// (or the picks, without a spec), then a line per value.
    pub fn text(&self) -> String {
        let mut out: Vec<String> = match self.answer.as_ref().map(|a| &a["spec"]) {
            Some(spec) if spec.is_object() => vec![command(spec)],
            _ => self.picks.iter().map(pick_text).collect(),
        };
        if let Some(r) = &self.reading {
            out.extend(r.lines.iter().map(|(l, v)| format!("{l}: {v}")));
        }
        out.join("\n")
    }
}

/// How long the pointer rests on an entity before it is previewed.
pub const PREVIEW_REST: f64 = 0.15;

/// The next result as it would be, measured while the pointer rests
/// (design 1087): at most one request in flight and one waiting (a newer
/// hover replaces the waiting one), a superseded answer dropped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    /// The hovered pick and since when.
    on: Option<(Value, f64)>,
    /// The picks the pointer asks for now: the tool's and the hovered.
    /// Only an answer for exactly these is shown.
    wanted: Option<Vec<Value>>,
    in_flight: Option<Vec<Value>>,
    waiting: Option<Vec<Value>>,
    /// The picks previewed now, and what came back: a reading, or why not.
    pub shown: Option<(Vec<Value>, Result<Reading, String>)>,
}

impl Preview {
    /// The pointer on `hovered` (or nothing) at `now`; the picks to ask
    /// for, if it is time. With [`MAX_PICKS`] held, a click would add
    /// nothing, so nothing is previewed.
    pub fn hover(
        &mut self,
        picks: &[Value],
        hovered: Option<Value>,
        now: f64,
    ) -> Option<Vec<Value>> {
        let Some(h) = hovered.filter(|h| !picks.contains(h) && picks.len() < MAX_PICKS) else {
            self.on = None;
            self.wanted = None;
            self.shown = None;
            self.waiting = None;
            return None;
        };
        let mut want = picks.to_vec();
        want.push(h.clone());
        // What is shown or waiting for other picks is stale.
        if self.shown.as_ref().is_some_and(|(p, _)| *p != want) {
            self.shown = None;
        }
        if self.waiting.as_ref().is_some_and(|w| *w != want) {
            self.waiting = None;
        }
        self.wanted = Some(want.clone());
        if self.on.as_ref().is_none_or(|(x, _)| *x != h) {
            self.on = Some((h, now));
            // One in flight: the newer hover waits for it, replacing any
            // waiting; it has rested by the time the answer comes.
            if self.in_flight.is_some() {
                self.waiting = Some(want);
            }
            return None;
        }
        let since = self.on.as_ref().map_or(now, |(_, t)| *t);
        if now - since < PREVIEW_REST {
            return None;
        }
        if self.shown.is_some() || self.in_flight.as_ref() == Some(&want) {
            return None;
        }
        if self.in_flight.is_some() {
            self.waiting = Some(want);
            return None;
        }
        self.in_flight = Some(want.clone());
        Some(want)
    }

    /// An answer for `asked`: shown if exactly those picks are still
    /// wanted; the waiting request to send next, if any.
    pub fn answered(
        &mut self,
        asked: &[Value],
        answer: Result<Value, String>,
    ) -> Option<Vec<Value>> {
        if self.in_flight.as_deref() == Some(asked) {
            self.in_flight = None;
        }
        if self.wanted.as_deref() == Some(asked) && self.waiting.is_none() {
            self.shown = Some((asked.to_vec(), answer.map(|v| Reading::of(&v))));
        }
        let next = self.waiting.take();
        if let Some(n) = &next {
            self.in_flight = Some(n.clone());
        }
        next
    }

    /// The tool's picks changed: nothing shown or asked is wanted any
    /// more; an answer in flight is dropped when it comes.
    pub fn picks_changed(&mut self) {
        self.wanted = None;
        self.waiting = None;
        self.shown = None;
    }

    /// What the window says instead of a preview.
    pub fn note(&self) -> Option<String> {
        match &self.shown {
            Some((_, Err(_))) => Some("click to measure".into()),
            _ => None,
        }
    }
}

/// A dimension line's label to place: the line's ends on screen and the
/// label's size, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Label {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub size: [f32; 2],
}

/// Where each label goes, `[min x, min y, max x, max y]`, in order, clear
/// of the ones before it (#1252, design 1087): above and right of its
/// line's middle; else at a quarter or three quarters along it, above then
/// below; else below the middle; else stacked above whatever it meets.
pub fn labels(items: &[Label]) -> Vec<[f32; 4]> {
    let mut placed: Vec<[f32; 4]> = Vec::new();
    // Whether `r` meets `p` grown by a point: apart by more than touching.
    let meets = |r: &[f32; 4], p: &[f32; 4]| {
        r[0] < p[2] + 1.0 && p[0] - 1.0 < r[2] && r[1] < p[3] + 1.0 && p[1] - 1.0 < r[3]
    };
    let clear = |r: &[f32; 4], placed: &[[f32; 4]]| !placed.iter().any(|p| meets(r, p));
    for it in items {
        let at = |t: f32| {
            [
                it.a[0] + (it.b[0] - it.a[0]) * t,
                it.a[1] + (it.b[1] - it.a[1]) * t,
            ]
        };
        let above = |m: [f32; 2]| {
            [
                m[0] + 6.0,
                m[1] - 6.0 - it.size[1],
                m[0] + 6.0 + it.size[0],
                m[1] - 6.0,
            ]
        };
        let below = |m: [f32; 2]| {
            [
                m[0] + 6.0,
                m[1] + 6.0,
                m[0] + 6.0 + it.size[0],
                m[1] + 6.0 + it.size[1],
            ]
        };
        let tries = [
            above(at(0.5)),
            above(at(0.25)),
            above(at(0.75)),
            below(at(0.25)),
            below(at(0.75)),
            below(at(0.5)),
        ];
        let pick = tries
            .iter()
            .find(|r| clear(r, &placed))
            .copied()
            .unwrap_or_else(|| {
                let mut r = tries[0];
                for _ in 0..=placed.len() {
                    let Some(top) = placed
                        .iter()
                        .filter(|p| meets(&r, p))
                        .map(|p| p[1])
                        .reduce(f32::min)
                    else {
                        break;
                    };
                    let dy = top - 2.0 - r[3];
                    r = [r[0], r[1] + dy, r[2], r[3] + dy];
                }
                r
            });
        placed.push(pick);
    }
    placed
}

/// The Mass properties panel's answer for one solid, part, occurrence or
/// assembly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mass {
    pub of: String,
    pub loaded: bool,
    pub lines: Vec<Line>,
    /// The centre of mass, drawn in the viewport.
    pub centre: Option<[f64; 3]>,
    /// Each part's row: its part, material and mass (or volume).
    pub parts: Vec<Line>,
    pub warnings: Vec<String>,
    pub error: Option<Error>,
}

impl Mass {
    pub fn asked(of: &str) -> Mass {
        Mass {
            of: of.to_owned(),
            ..Mass::default()
        }
    }

    pub fn take(&mut self, v: &Value) {
        let mut lines = Vec::new();
        for (label, key) in [("Mass", "mass"), ("Volume", "volume"), ("Area", "area")] {
            if v[key].is_object() {
                lines.push((label.to_owned(), shown(&v[key])));
            }
        }
        if let Some(c) = v["centre"]["value"].as_str() {
            lines.push(("Centre of mass".to_owned(), c.to_owned()));
        }
        if let Some(ps) = v["inertia"]["principal"].as_array() {
            for (k, p) in ps.iter().enumerate() {
                lines.push((format!("Principal moment {}", k + 1), shown(&p["moment"])));
            }
        }
        let parts = v["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| {
                let what = match (p["material"].as_str(), p["mass"]["value"].as_str()) {
                    (Some(m), Some(kg)) => format!("{m}, {kg}"),
                    (Some(m), None) => format!("{m} (not in the library)"),
                    (None, _) => format!(
                        "no material, {}",
                        p["volume"]["value"].as_str().unwrap_or("")
                    ),
                };
                (p["part"].as_str().unwrap_or_default().to_owned(), what)
            })
            .collect();
        let warnings = v["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| w["message"].as_str().map(str::to_owned))
            .collect();
        *self = Mass {
            of: std::mem::take(&mut self.of),
            loaded: true,
            lines,
            centre: point(&v["centre"]),
            parts,
            warnings,
            error: None,
        };
    }

    pub fn failed(&mut self, e: Error) {
        *self = Mass {
            of: std::mem::take(&mut self.of),
            loaded: true,
            error: Some(e),
            ..Mass::default()
        };
    }
}

/// Two solids of an assembly and how far apart they are.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub a: String,
    pub b: String,
    pub distance: String,
    pub points: [[f64; 3]; 2],
    /// At 0: touching or interfering.
    pub contact: bool,
}

impl Gap {
    /// How the dialog lists it: the solids under the assembly and the
    /// distance.
    pub fn label(&self, part: &str) -> String {
        let short = |s: &str| {
            s.strip_prefix(part)
                .and_then(|r| r.strip_prefix('/'))
                .unwrap_or(s)
                .to_owned()
        };
        let touch = if self.contact {
            " (touching or interfering)"
        } else {
            ""
        };
        format!(
            "{} and {}: {}{touch}",
            short(&self.a),
            short(&self.b),
            self.distance
        )
    }
}

/// Tools > Clearance: the shown assembly's last `clearance` answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clearance {
    pub part: String,
    pub loaded: bool,
    /// Closest first, as the daemon lists them.
    pub gaps: Vec<Gap>,
    pub unchecked: Vec<(String, String)>,
    pub error: Option<Error>,
    /// The gap last shown: its nearest points are drawn.
    pub shown: Option<usize>,
}

impl Clearance {
    pub fn asked(part: &str) -> Clearance {
        Clearance {
            part: part.to_owned(),
            ..Clearance::default()
        }
    }

    pub fn take(&mut self, v: &Value) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        self.loaded = true;
        self.error = None;
        self.shown = None;
        self.gaps = v["clearances"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let p = c["points"].as_array()?;
                Some(Gap {
                    a: text(&c["a"]),
                    b: text(&c["b"]),
                    distance: shown(&c["distance"]),
                    points: [point(p.first()?)?, point(p.get(1)?)?],
                    contact: c["contact"] == true,
                })
            })
            .collect();
        self.unchecked = v["unchecked"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|u| (text(&u["a"]), text(&u["b"])))
            .collect();
    }

    pub fn failed(&mut self, e: Error) {
        *self = Clearance {
            part: std::mem::take(&mut self.part),
            loaded: true,
            error: Some(e),
            ..Clearance::default()
        };
    }
}

/// The solid, occurrence or part `mass` should weigh for a selection's
/// entity: an entity's solid (`<part>/<solid>`) or occurrence
/// (`<asm>/<path>`), dropping its name; a whole solid or occurrence as
/// it is.
pub fn weighed(entity: &str, assembly: bool) -> String {
    let parts: Vec<&str> = entity.split('/').collect();
    let named = parts
        .last()
        .is_some_and(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit()));
    match (named, assembly) {
        // `<asm>/<path>/<solid>/<name>`: the occurrence.
        (true, true) if parts.len() > 3 => parts[..parts.len() - 2].join("/"),
        // `<part>/<solid>/<name>`: the solid.
        (true, _) => parts[..parts.len() - 1].join("/"),
        _ => entity.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_picks_read_as_a_dimension() {
        let mut t = Tool::default();
        t.set(true);
        assert_eq!(t.pick(json!("p/b/1")), [json!("p/b/1")]);
        assert_eq!(t.pick(json!("p/b/2")), [json!("p/b/1"), json!("p/b/2")]);
        let v = json!({
            "distance": {"value": "1 mm", "m": 0.001, "exact": true},
            "angle": {"value": "180 deg", "rad": std::f64::consts::PI, "exact": true},
            "points": [{"m": [0.0, 0.0, 0.0], "value": "(0 mm, 0 mm, 0 mm)"},
                       {"m": [0.001, 0.0, 0.0], "value": "(1 mm, 0 mm, 0 mm)"}],
        });
        // An answer for picks that have moved on is dropped.
        t.take(&[json!("p/b/1")], &v);
        assert!(t.reading.is_none());
        t.take(&t.picks.clone(), &v);
        let r = t.reading.as_ref().unwrap();
        assert_eq!(r.line, Some(([0.0; 3], [0.001, 0.0, 0.0])));
        assert_eq!(r.label.as_deref(), Some("1 mm"));
        assert_eq!(
            r.lines[0],
            ("Distance".to_owned(), "1 mm (exact)".to_owned())
        );
        assert_eq!(
            t.text(),
            "p/b/1\np/b/2\nDistance: 1 mm (exact)\nAngle: 180 deg (exact)"
        );
        t.set(false);
        assert!(t.picks.is_empty() && !t.on);
    }

    /// #1053: two bores' answer reads their centres' distance, and draws it.
    #[test]
    fn two_holes_read_their_centres() {
        let v = json!({
            "distance": {"value": "16 mm", "m": 0.016, "exact": true},
            "points": [{"m": [0.012, 0.01, 0.0], "value": "(12 mm, 10 mm, 0 mm)"},
                       {"m": [0.028, 0.01, 0.0], "value": "(28 mm, 10 mm, 0 mm)"}],
            "centres": {
                "distance": {"value": "20 mm", "m": 0.02, "exact": true},
                "axis_distance": {"value": "20 mm", "m": 0.02, "exact": true},
                "parallel": true,
                "points": [{"m": [0.01, 0.01, 0.0], "value": "(10 mm, 10 mm, 0 mm)"},
                           {"m": [0.03, 0.01, 0.0], "value": "(30 mm, 10 mm, 0 mm)"}],
            },
        });
        let r = Reading::of(&v);
        assert!(
            r.lines
                .contains(&("Centres".to_owned(), "20 mm (exact)".to_owned())),
            "{:?}",
            r.lines
        );
        assert!(
            r.lines
                .contains(&("Axes".to_owned(), "parallel".to_owned()))
        );
        assert_eq!(r.centre_line, Some(([0.01, 0.01, 0.0], [0.03, 0.01, 0.0])));
        assert_eq!(r.centre_label.as_deref(), Some("20 mm"));
        // An answer without centres draws one line.
        let r = Reading::of(&json!({"distance": {"value": "1 mm", "m": 0.001, "exact": true}}));
        assert!(r.centre_line.is_none() && !r.lines.iter().any(|(l, _)| l == "Centres"));
    }

    #[test]
    fn one_pick_lists_its_shape() {
        let v = json!({"kind": "edge",
            "length": {"value": "6.283185307 mm", "m": 0.006283185307179587, "exact": true},
            "start": {"m": [0.001, 0.0, 0.0], "value": "(1 mm, 0 mm, 0 mm)"},
            "end": {"m": [0.001, 0.0, 0.0], "value": "(1 mm, 0 mm, 0 mm)"},
            "shape": {"type": "arc", "radius": {"value": "1 mm", "m": 0.001, "exact": true},
                      "axis": [0.0, 0.0, 1.0],
                      "centre": {"m": [0.0, 0.0, 0.0], "value": "(0 mm, 0 mm, 0 mm)"}}});
        let r = Reading::of(&v);
        assert!(r.line.is_none());
        let labels: Vec<&str> = r.lines.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Length", "Start", "End", "Shape", "Radius", "Centre", "Axis"
            ]
        );
        assert_eq!(r.lines[6].1, "(0.000000, 0.000000, 1.000000)");
        let b = json!({"value": "2 mm^2", "m2": 2e-6, "bound_m2": 1.5e-12});
        assert_eq!(shown(&b), "2 mm^2 (± 1.50e-12 m²)");
    }

    #[test]
    fn mass_and_clearance_answers() {
        let mut m = Mass::asked("plate");
        m.take(&json!({
            "mass": {"value": "0.19625 kg", "kg": 0.19625, "bound_kg": 1e-6},
            "volume": {"value": "25000 mm^3", "m3": 2.5e-5, "bound_m3": 1e-10},
            "centre": {"m": [0.05, 0.025, 0.0025], "value": "(50 mm, 25 mm, 2.5 mm)"},
            "parts": [{"part": "plate", "material": "steel",
                       "mass": {"value": "0.19625 kg"}}],
        }));
        assert_eq!(m.centre, Some([0.05, 0.025, 0.0025]));
        assert_eq!(
            m.parts,
            [("plate".to_owned(), "steel, 0.19625 kg".to_owned())]
        );
        assert_eq!(m.lines[0].0, "Mass");
        let mut c = Clearance::asked("frame");
        c.take(
            &json!({"clearances": [{"a": "frame/p1/slab", "b": "frame/b1/shank",
            "distance": {"value": "0 mm", "m": 0.0, "exact": true}, "contact": true,
            "points": [{"m": [0.0, 0.0, 0.0]}, {"m": [0.0, 0.0, 0.0]}]}], "unchecked": []}),
        );
        assert_eq!(
            c.gaps[0].label("frame"),
            "p1/slab and b1/shank: 0 mm (exact) (touching or interfering)"
        );
        assert_eq!(
            weighed("p/b/0123456789abcdef0123456789abcdef", false),
            "p/b"
        );
        assert_eq!(
            weighed("a/i/b/0123456789abcdef0123456789abcdef", true),
            "a/i"
        );
        assert_eq!(weighed("a/i", true), "a/i");
    }

    #[test]
    fn picks_accumulate_to_eight_and_one_clicked_again_goes() {
        let mut t = Tool::default();
        t.set(true);
        for k in 0..10 {
            t.pick(json!(format!("p/b/{k}")));
        }
        assert_eq!(t.picks.len(), MAX_PICKS);
        assert_eq!(
            t.pick(json!("p/b/3")).len(),
            MAX_PICKS - 1,
            "clicked again, it goes"
        );
        assert!(!t.picks.contains(&json!("p/b/3")));
        // Esc clears the picks first, then leaves.
        assert!(t.escape());
        assert!(t.picks.is_empty() && t.on);
        assert!(!t.escape());
    }

    #[test]
    fn an_answer_is_kept_and_listed_newest_first_with_its_cli_line() {
        let mut t = Tool::default();
        t.set(true);
        t.options.mode = Some("max".into());
        let asked = t.pick(json!("p/b/1"));
        let asked2 = t.pick(json!({"ref": "p/b/2", "at": "centre"}));
        assert_ne!(asked, asked2);
        let answer = json!({"rule": "min", "mode": "max", "distance": {"value": "3 mm", "m": 0.003, "exact": true},
                            "normal_distance": {"value": "2 mm", "m": 0.002, "exact": true},
                            "points": [{"m": [0, 0, 0], "value": "(0 mm, 0 mm, 0 mm)"}, {"m": [0.003, 0, 0], "value": "(3 mm, 0 mm, 0 mm)"}],
                            "spec": {"picks": asked2, "mode": "max"}});
        t.take(&asked, &answer);
        assert!(
            t.reading.is_none(),
            "an answer for picks that moved on is dropped"
        );
        t.take(&asked2, &answer);
        let r = t.reading.clone().unwrap();
        // Parallel planes' normal distance is the headline.
        assert_eq!(r.label.as_deref(), Some("2 mm"));
        assert_eq!(
            r.lines[0],
            ("Normal distance".into(), "2 mm (exact)".into())
        );
        t.keep();
        assert_eq!(t.results.len(), 1);
        assert_eq!(t.history.len(), 1);
        assert_eq!(
            t.results[0].command(),
            "ryucad measure p/b/1 p/b/2@centre --mode max"
        );
        assert!(
            t.text()
                .starts_with("ryucad measure p/b/1 p/b/2@centre --mode max\n"),
            "{}",
            t.text()
        );
        for _ in 0..30 {
            t.keep();
        }
        assert_eq!(t.history.len(), HISTORY);
        // The request: picks, options, shown.
        let args = t.args();
        assert_eq!(
            (args.picks.len(), args.mode.as_deref(), args.show),
            (2, Some("max"), true)
        );
    }

    #[test]
    fn a_preview_waits_for_rest_keeps_one_in_flight_and_drops_superseded_answers() {
        let mut p = Preview::default();
        let picks = vec![json!("p/b/1")];
        // Moving: nothing yet.
        assert_eq!(p.hover(&picks, Some(json!("p/b/2")), 0.0), None);
        assert_eq!(p.hover(&picks, Some(json!("p/b/2")), 0.1), None);
        // Resting 150 ms: asked, with the hovered entity after the picks.
        let asked = p.hover(&picks, Some(json!("p/b/2")), 0.16).unwrap();
        assert_eq!(asked, vec![json!("p/b/1"), json!("p/b/2")]);
        // One in flight: a newer hover waits, replacing any waiting.
        assert_eq!(p.hover(&picks, Some(json!("p/b/3")), 0.2), None);
        assert_eq!(p.hover(&picks, Some(json!("p/b/4")), 0.4), None);
        // The first answer arrives, superseded: dropped; the waiting one goes.
        let next = p.answered(&asked, Ok(json!({"distance": {"value": "1 mm"}})));
        assert_eq!(next, Some(vec![json!("p/b/1"), json!("p/b/4")]));
        assert!(p.shown.is_none(), "superseded");
        // Its answer is shown; refused past closed forms, it says so.
        p.answered(&next.unwrap(), Err("preview".into()));
        assert_eq!(p.note().as_deref(), Some("click to measure"));
        // Off the model: nothing shown.
        p.hover(&picks, None, 1.0);
        assert!(p.shown.is_none() && p.note().is_none());
    }

    #[test]
    fn a_spec_opened_gives_its_picks_and_options_back() {
        let spec = json!({"picks": ["p/b/1", {"ref": "p/b/2", "at": "centre"}],
                          "mode": "projected", "onto": {"direction": [0.0, 0.0, -1.0], "from": "screen"},
                          "frame": "p/d1", "unit": "in", "precision": 3});
        let mut t = Tool::default();
        t.set(true);
        t.open_spec(&spec);
        let a = t.args();
        assert_eq!(a.picks, spec["picks"].as_array().unwrap().clone());
        assert_eq!(
            (
                a.mode.as_deref(),
                a.onto,
                a.frame.as_deref(),
                a.unit.as_deref(),
                a.precision
            ),
            (
                Some("projected"),
                Some(spec["onto"].clone()),
                Some("p/d1"),
                Some("in"),
                Some(3)
            )
        );
        assert_eq!(
            command(&spec),
            "ryucad measure p/b/1 p/b/2@centre --mode projected --onto screen --frame p/d1 --unit in --precision 3"
        );
    }

    #[test]
    fn an_edge_offers_its_snap_points_and_a_face_its_centre() {
        use ryucad::entity::{EntityKind, Target};
        let edge = snaps("p/b/1", Target::Body(EntityKind::Edge), Some("arc"));
        let names: Vec<&str> = edge.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "Centre", "Middle", "Start", "End", "0°", "90°", "180°", "270°"
            ]
        );
        assert_eq!(edge[4].1, json!({"ref": "p/b/1", "at": "quadrant", "n": 0}));
        let line = snaps("p/b/2", Target::Body(EntityKind::Edge), Some("line"));
        assert_eq!(line.len(), 3);
        let face = snaps("p/b/3", Target::Body(EntityKind::Face), Some("cylinder"));
        assert_eq!(
            face,
            [("Centre".to_owned(), json!({"ref": "p/b/3", "at": "centre"}))]
        );
        assert!(snaps("p/b/4", Target::Body(EntityKind::Face), Some("plane")).is_empty());
    }

    fn overlap(a: &[f32; 4], b: &[f32; 4]) -> bool {
        a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
    }

    #[test]
    fn labels_stay_apart_along_their_lines_then_off_them() {
        // #1252: two colinear lines sharing a midpoint.
        let line = |a: [f32; 2], b: [f32; 2]| Label {
            a,
            b,
            size: [40.0, 15.0],
        };
        let placed = labels(&[
            line([0.0, 100.0], [200.0, 100.0]),
            line([50.0, 100.0], [150.0, 100.0]),
        ]);
        assert!(!overlap(&placed[0], &placed[1]), "{placed:?}");
        // Four at one point, as before: none overlaps another.
        let dot = |_| Label {
            a: [100.0, 100.0],
            b: [100.0, 100.0],
            size: [40.0, 15.0],
        };
        let placed = labels(&(0..4).map(dot).collect::<Vec<_>>());
        for i in 0..4 {
            for j in i + 1..4 {
                assert!(!overlap(&placed[i], &placed[j]), "{i} {j} {placed:?}");
            }
        }
        // A lone label sits above and right of its midpoint, as it did.
        let one = labels(&[line([0.0, 100.0], [200.0, 100.0])]);
        assert_eq!(one[0], [106.0, 79.0, 146.0, 94.0]);
    }

    /// Review of #1309: an answer for picks that changed meanwhile isn't
    /// shown, and eight picks held preview nothing.
    #[test]
    fn a_preview_for_changed_picks_is_dropped_and_eight_preview_nothing() {
        let mut p = Preview::default();
        let h = json!("p/b/9");
        p.hover(&[json!("p/b/1")], Some(h.clone()), 0.0);
        let asked = p.hover(&[json!("p/b/1")], Some(h.clone()), 0.2).unwrap();
        // Esc: the picks change while it is in flight.
        assert_eq!(p.hover(&[], Some(h.clone()), 0.3), None);
        let next = p.answered(&asked, Ok(json!({"distance": {"value": "1 mm"}})));
        assert!(p.shown.is_none(), "stale: {:?}", p.shown);
        assert_eq!(next, Some(vec![h.clone()]));
        p.answered(
            std::slice::from_ref(&h),
            Ok(json!({"distance": {"value": "2 mm"}})),
        );
        assert!(p.shown.is_some());
        // Eight held: a ninth can't be picked, so it isn't previewed.
        let eight: Vec<Value> = (0..MAX_PICKS).map(|k| json!(format!("p/b/{k}"))).collect();
        let mut q = Preview::default();
        q.hover(&eight, Some(h.clone()), 0.0);
        assert_eq!(q.hover(&eight, Some(h), 1.0), None);
    }

    /// Review of #1309: Remove (or Esc) while a preview is in flight: its
    /// answer, arriving before the pointer moves again, isn't shown.
    #[test]
    fn a_preview_answered_after_the_picks_changed_is_not_shown() {
        let mut t = Tool::default();
        t.set(true);
        t.pick(json!("p/b/1"));
        let h = json!("p/b/9");
        t.preview.hover(&t.picks.clone(), Some(h.clone()), 0.0);
        let asked = t.preview.hover(&t.picks.clone(), Some(h), 0.2).unwrap();
        t.pick(json!("p/b/1"));
        t.preview
            .answered(&asked, Ok(json!({"distance": {"value": "1 mm"}})));
        assert!(t.preview.shown.is_none(), "{:?}", t.preview.shown);
    }

    /// Review of #1309: a spec's onto and in_plane come back as given, and
    /// a kept result isn't drawn again beside the current reading.
    #[test]
    fn a_spec_keeps_its_direction_and_a_kept_result_is_drawn_once() {
        let spec = json!({"picks": [{"point": [0, 0, 0]}, {"point": [3, 4, 12]}],
                          "mode": "projected", "onto": {"direction": [0.0, 0.0, 1.0]},
                          "in_plane": true});
        let mut t = Tool::default();
        t.set(true);
        t.open_spec(&spec);
        let a = t.args();
        assert_eq!((a.onto, a.in_plane), (Some(spec["onto"].clone()), true));
        let asked = t.picks.clone();
        let answer =
            json!({"distance": {"value": "5 mm", "m": 0.005, "exact": true}, "spec": spec});
        t.take(&asked, &answer);
        t.keep();
        assert_eq!(t.results.len(), 1);
        assert_eq!(t.kept_drawn().count(), 0, "the current reading draws it");
        t.pick(json!("p/b/1"));
        assert_eq!(t.kept_drawn().count(), 1);
    }
}
