//! The Stackup tile's model (ryueda 19.D): `board stackup`'s table, the
//! stackup a person is editing (layers, roles, plane nets, spans, finish,
//! colours, tolerance, a template), the cross-section drawn to scale, and
//! the writes: `board edit --stackup` and `--preset`, each tried by
//! `--dry-run` first. No egui here.

use serde_json::{Value, json};

/// One layer as the table edits it: lengths as typed text, so a person's
/// `1.6mil` stays as they wrote it until Apply.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub copper: bool,
    /// The copper layer's name (`top`, `in1`), from the answer; none for a
    /// dielectric or a copper layer added since.
    pub name: Option<String>,
    pub thickness: String,
    /// Copper: `signal`, `plane` or `mixed`.
    pub role: String,
    /// Copper: the plane's nets, comma separated.
    pub nets: String,
    /// Dielectric: `core`, `prepreg` or empty.
    pub form: String,
    pub material: String,
    /// Dielectric: εr and loss tangent as typed (`4.4`, `0.02`).
    pub er: String,
    pub loss: String,
    /// Dielectric: the frequency εr and the loss tangent were measured at
    /// (ryueda 12.D's Djordjevic-Sarkar model). The table doesn't edit it;
    /// it is kept so an edit elsewhere doesn't drop it.
    pub er_at_hz: Option<i64>,
}

impl Layer {
    fn of(v: &Value) -> Layer {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        let ppm = |k: &str| {
            v[k].as_i64()
                .map(|p| trim(p as f64 / 1e6))
                .unwrap_or_default()
        };
        Layer {
            copper: v["kind"] == "copper",
            name: v["layer"].as_str().map(str::to_owned),
            thickness: v["thickness_nm"]
                .as_i64()
                .map(|t| format!("{}um", trim(t as f64 / 1e3)))
                .unwrap_or_default(),
            role: v["role"].as_str().unwrap_or("signal").to_owned(),
            nets: v["nets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            form: s("form"),
            material: s("material"),
            er: ppm("er_ppm"),
            loss: ppm("loss_ppm"),
            er_at_hz: v["er_at_hz"].as_i64(),
        }
    }

    fn copper_layer() -> Layer {
        Layer {
            copper: true,
            name: None,
            thickness: "35um".into(),
            role: "signal".into(),
            nets: String::new(),
            form: String::new(),
            material: String::new(),
            er: String::new(),
            loss: String::new(),
            er_at_hz: None,
        }
    }

    fn dielectric(form: &str) -> Layer {
        Layer {
            copper: false,
            form: form.into(),
            thickness: "0.2mm".into(),
            er: "4.4".into(),
            ..Layer::copper_layer()
        }
    }

    /// As `board edit --stackup` takes it; a fault names the field.
    fn to_json(&self) -> Result<Value, String> {
        let ppm = |t: &str, what: &str| -> Result<Option<i64>, String> {
            if t.trim().is_empty() {
                return Ok(None);
            }
            let x: f64 = t
                .trim()
                .parse()
                .map_err(|_| format!("{what} {t:?} isn't a number"))?;
            Ok(Some((x * 1e6).round() as i64))
        };
        if self.copper {
            let mut v = json!({"kind": "copper", "thickness_nm": self.thickness.trim()});
            if self.role != "signal" {
                v["role"] = json!(self.role);
            }
            let nets: Vec<&str> = self
                .nets
                .split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .collect();
            if !nets.is_empty() {
                v["nets"] = json!(nets);
            }
            return Ok(v);
        }
        let mut v = json!({"kind": "dielectric", "thickness_nm": self.thickness.trim()});
        if !self.material.trim().is_empty() {
            v["material"] = json!(self.material.trim());
        }
        if !self.form.is_empty() {
            v["form"] = json!(self.form);
        }
        if let Some(e) = ppm(&self.er, "εr")? {
            v["er_ppm"] = json!(e);
        }
        if let Some(l) = ppm(&self.loss, "the loss tangent")? {
            v["loss_ppm"] = json!(l);
        }
        if let Some(f) = self.er_at_hz {
            v["er_at_hz"] = json!(f);
        }
        Ok(v)
    }
}

/// An answer's layers, top down.
fn layers_of(v: &Value) -> Vec<Layer> {
    (v["layers"].as_array().into_iter().flatten())
        .map(Layer::of)
        .collect()
}

/// A number with no trailing zeros (`4.4`, `35`).
fn trim(x: f64) -> String {
    // To a millionth: every layer is written when one is edited, so what a
    // field shows must be all of what the board has (#2809).
    let s = format!("{x:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// One band of the cross-section, top down, in points.
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub top: f32,
    pub height: f32,
    /// `copper`, `core`, `prepreg` or `dielectric`.
    pub kind: &'static str,
    /// The true thickness, labelled when the band was drawn taller.
    pub label: String,
}

/// What the tile edits besides the layers, as typed.
#[derive(Clone, Debug, Default, PartialEq)]
struct Extras {
    finish: String,
    mask_colour: String,
    silk_colour: String,
    tolerance: String,
    spans: Vec<Value>,
}

#[derive(Clone, Debug, Default)]
pub struct Stackup {
    pub board: Option<String>,
    /// The board's revision the answer read: every write expects it.
    pub revision: Option<String>,
    /// `board.stackup`'s last answer: the board's, or a proposal's.
    pub answer: Option<Value>,
    /// The stackup being edited; `None` when it is the board's own.
    pub editing: Option<Vec<Layer>>,
    pub finish: String,
    pub mask_colour: String,
    pub silk_colour: String,
    /// Percent, as typed (`10`).
    pub tolerance: String,
    /// The template chosen, sent as `template:<id>` instead of layers.
    pub template: Option<String>,
    /// The spans being edited, as `board stackup` lists them.
    pub spans: Vec<Value>,
    /// The preset "Change preset…" would take, and its dry run's answer.
    pub preset_to: Option<String>,
    pub preset_preview: Option<Value>,
    /// The board's own stackup couldn't be read: the tile is greyed.
    pub error: Option<ryueda::error::Error>,
    /// What is wrong with the stackup as edited, refused here or by the
    /// daemon: said while the tile stays editable. The next edit clears it.
    pub fault: Option<String>,
    /// The extras as the board's own last answer had them, kept apart from
    /// a proposal's answer: what `dirty` compares with.
    base: Extras,
    /// The board's own layers, for what an edit changed ([`Stackup::own`]).
    base_layers: Vec<Layer>,
    /// The board's copper roughness (ryueda 12.D), not edited here but
    /// carried through every proposal so Apply keeps it.
    roughness_nm: Option<i64>,
}

impl Stackup {
    /// Reads `board.stackup`'s answer. A proposal's answer leaves the
    /// edits alone; the board's resets them unless the person is editing.
    pub fn read(&mut self, v: &Value) {
        self.answer = Some(v.clone());
        self.error = None;
        self.fault = None;
        if v["proposed"] == true {
            return;
        }
        self.board = v["board"]
            .as_str()
            .and_then(|b| b.strip_prefix("board/"))
            .map(str::to_owned);
        self.revision = v["revision"].as_str().map(str::to_owned);
        self.roughness_nm = v["roughness_nm"].as_i64();
        self.base_layers = layers_of(v);
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        let board = Extras {
            finish: s("finish"),
            mask_colour: s("mask_colour"),
            silk_colour: s("silk_colour"),
            tolerance: v["thickness_tolerance_ppm"]
                .as_i64()
                .map(|p| trim(p as f64 / 1e4))
                .unwrap_or_default(),
            spans: v["spans"]["spans"].as_array().cloned().unwrap_or_default(),
        };
        // A field the person hasn't changed follows the board; one they
        // have keeps their value until Apply or Revert.
        let old = std::mem::replace(&mut self.base, board.clone());
        if self.finish == old.finish {
            self.finish = board.finish;
        }
        if self.mask_colour == old.mask_colour {
            self.mask_colour = board.mask_colour;
        }
        if self.silk_colour == old.silk_colour {
            self.silk_colour = board.silk_colour;
        }
        if self.tolerance == old.tolerance {
            self.tolerance = board.tolerance;
        }
        if self.spans == old.spans {
            self.spans = board.spans;
        }
        if self.editing.is_none() {
            self.template = None;
        }
    }

    /// Drops every edit: the layers, the template and the extras go back
    /// to the board's own.
    pub fn revert(&mut self) {
        self.editing = None;
        self.template = None;
        self.fault = None;
        let b = self.base.clone();
        self.finish = b.finish;
        self.mask_colour = b.mask_colour;
        self.silk_colour = b.silk_colour;
        self.tolerance = b.tolerance;
        self.spans = b.spans;
    }

    fn extras(&self) -> Extras {
        Extras {
            finish: self.finish.clone(),
            mask_colour: self.mask_colour.clone(),
            silk_colour: self.silk_colour.clone(),
            tolerance: self.tolerance.clone(),
            spans: self.spans.clone(),
        }
    }

    /// The layers shown: those being edited, else the answer's.
    pub fn layers(&self) -> Vec<Layer> {
        if let Some(e) = &self.editing {
            return e.clone();
        }
        self.answer.as_ref().map(layers_of).unwrap_or_default()
    }

    /// The board's own layer that row `k` of `rows` shown is, `None` for
    /// one the board hasn't got. Pairs come and go above the bottom
    /// copper ([`Stackup::add_pair`]), so that one is found from the end.
    pub fn own(&self, k: usize, rows: usize) -> Option<&Layer> {
        match k + 1 == rows {
            true => self.base_layers.last(),
            false => (self.base_layers.split_last()?.1).get(k),
        }
    }

    /// Starts editing from what is shown.
    pub fn edit(&mut self) -> &mut Vec<Layer> {
        if self.editing.is_none() {
            self.editing = Some(self.layers());
        }
        self.template = None;
        self.editing.as_mut().expect("just set")
    }

    /// Adds a pair of layers above the bottom copper: a dielectric and a
    /// copper layer, so the stack stays copper, dielectric, …, copper.
    pub fn add_pair(&mut self) {
        let l = self.edit();
        let at = l.len().saturating_sub(1);
        l.insert(at, Layer::copper_layer());
        l.insert(at, Layer::dielectric("prepreg"));
    }

    /// Removes the pair above the bottom copper; two copper layers stay.
    pub fn remove_pair(&mut self) {
        let l = self.edit();
        if l.iter().filter(|x| x.copper).count() > 2 {
            let at = l.len() - 3;
            l.drain(at..at + 2);
        }
    }

    /// Takes a template by ID: the proposal is `template:<id>`.
    pub fn take_template(&mut self, id: &str) {
        self.editing = None;
        self.template = Some(id.to_owned());
    }

    /// Whether there is anything to apply.
    pub fn dirty(&self) -> bool {
        self.editing.is_some() || self.template.is_some() || self.extras_moved()
    }

    /// Whether a finish, colour, tolerance or span differs from the
    /// board's own (never a proposal's, which carries the edit).
    fn extras_moved(&self) -> bool {
        self.extras() != self.base
    }

    /// The stackup proposed, as `board stackup --stackup` and `board edit
    /// --stackup` take it; a fault says which field.
    pub fn proposed(&self) -> Result<Value, String> {
        if let Some(t) = &self.template {
            return Ok(json!(format!("template:{t}")));
        }
        let layers = self
            .layers()
            .iter()
            .map(Layer::to_json)
            .collect::<Result<Vec<_>, _>>()?;
        let mut v = json!({"layers": layers});
        if !self.spans.is_empty() {
            v["spans"] = json!(self.spans);
        }
        if let Some(r) = self.roughness_nm {
            v["roughness_nm"] = json!(r);
        }
        for (k, x) in [
            ("finish", &self.finish),
            ("mask_colour", &self.mask_colour),
            ("silk_colour", &self.silk_colour),
        ] {
            if !x.is_empty() {
                v[k] = json!(x);
            }
        }
        if !self.tolerance.trim().is_empty() {
            let p: f64 =
                self.tolerance.trim().parse().map_err(|_| {
                    format!("the tolerance {:?} isn't a percentage", self.tolerance)
                })?;
            v["thickness_tolerance_ppm"] = json!((p * 1e4).round() as i64);
        }
        Ok(v)
    }

    /// `board.stackup`'s params for the proposal (impedance inline while
    /// editing), or for the board's own.
    pub fn ask(&self, board: &str) -> Result<Value, String> {
        if !self.dirty() {
            return Ok(json!({"board": board}));
        }
        Ok(json!({"board": board, "stackup": self.proposed()?}))
    }

    /// `board.edit`'s params that write the proposal.
    pub fn apply(&self, dry_run: bool) -> Result<Value, String> {
        let board = self.board.as_deref().ok_or("no board")?;
        let mut p = json!({"board": board, "stackup": self.proposed()?, "expected_revision": self.revision});
        if dry_run {
            p["dry_run"] = json!(true);
        }
        Ok(p)
    }

    /// `board.edit`'s params that change the board's preset.
    pub fn change_preset(&self, dry_run: bool) -> Option<Value> {
        let mut p = json!({"board": self.board.as_deref()?, "preset": self.preset_to.as_deref()?,
                           "expected_revision": self.revision});
        if dry_run {
            p["dry_run"] = json!(true);
        }
        Some(p)
    }

    /// The cross-section's bands for a section `height` points tall: each
    /// layer in proportion to its thickness, none under `min` points
    /// (a thin layer drawn taller says its true thickness).
    pub fn section(&self, height: f32, min: f32) -> Vec<Band> {
        let Some(a) = &self.answer else {
            return Vec::new();
        };
        let layers = a["layers"].as_array().cloned().unwrap_or_default();
        let total: f64 = layers
            .iter()
            .filter_map(|l| l["thickness_nm"].as_f64())
            .sum();
        if total <= 0.0 {
            return Vec::new();
        }
        // The layers at least `min` tall share what the thin ones leave,
        // in proportion; one that falls under `min` then is a thin one too.
        let thick: Vec<f64> = (layers.iter())
            .map(|l| l["thickness_nm"].as_f64().unwrap_or(0.0))
            .collect();
        let mut thin = vec![false; thick.len()];
        let scale = loop {
            let free = (thick.iter().zip(&thin)).filter(|(_, thin)| !**thin);
            let (n, sum) = free.fold((0, 0.0), |(n, sum), (t, _)| (n + 1, sum + t));
            let left = height - min * (thin.len() - n) as f32;
            let scale = if sum > 0.0 {
                f64::from(left.max(0.0)) / sum
            } else {
                0.0
            };
            let mut more = false;
            for (t, thin) in thick.iter().zip(&mut thin) {
                if !*thin && t * scale < f64::from(min) {
                    (*thin, more) = (true, true);
                }
            }
            if !more {
                break scale;
            }
        };
        let heights = (thick.iter().zip(&thin)).map(|(t, thin)| match thin {
            true => min,
            false => (t * scale) as f32,
        });
        let mut top = 0.0;
        layers
            .iter()
            .zip(heights)
            .map(|(l, h)| {
                let kind = match (l["kind"].as_str(), l["form"].as_str()) {
                    (Some("copper"), _) => "copper",
                    (_, Some("core")) => "core",
                    (_, Some("prepreg")) => "prepreg",
                    _ => "dielectric",
                };
                let nm = l["thickness_nm"].as_i64().unwrap_or(0);
                let b = Band {
                    top,
                    height: h,
                    kind,
                    label: format!("{} µm", trim(nm as f64 / 1e3)),
                };
                top += h;
                b
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer() -> Value {
        json!({"board": "board/b1", "revision": "r1", "copper": 4, "preset": "jlc-4l",
               "layers": [
                 {"kind": "copper", "layer": "top", "thickness_nm": 35000, "role": "signal", "nets": []},
                 {"kind": "dielectric", "thickness_nm": 210400, "material": "7628", "er_ppm": 4400000, "form": "prepreg"},
                 {"kind": "copper", "layer": "in1", "thickness_nm": 15200, "role": "plane", "nets": ["GND"]},
                 {"kind": "dielectric", "thickness_nm": 1065000, "er_ppm": 4600000, "form": "core"},
                 {"kind": "copper", "layer": "in2", "thickness_nm": 15200, "role": "signal", "nets": []},
                 {"kind": "dielectric", "thickness_nm": 210400, "er_ppm": 4400000, "form": "prepreg"},
                 {"kind": "copper", "layer": "bottom", "thickness_nm": 35000, "role": "signal", "nets": []}],
               "spans": {"declared": false}, "finish": "enig", "warnings": []})
    }

    #[test]
    fn the_answer_reads_back_as_the_stackup_it_came_from() {
        let mut s = Stackup::default();
        s.read(&answer());
        let l = s.layers();
        assert_eq!(
            (l[2].role.as_str(), l[2].nets.as_str(), l[1].er.as_str()),
            ("plane", "GND", "4.4")
        );
        assert!(!s.dirty());
        let p = s.proposed().unwrap();
        assert_eq!(
            p["layers"][2],
            json!({"kind": "copper", "thickness_nm": "15.2um", "role": "plane", "nets": ["GND"]})
        );
        assert_eq!(p["layers"][1]["er_ppm"], json!(4400000));
        assert_eq!(p["finish"], json!("enig"));
        assert_eq!(s.ask("b1").unwrap(), json!({"board": "b1"}));
    }

    #[test]
    fn pairs_are_added_and_removed_above_the_bottom() {
        let mut s = Stackup::default();
        s.read(&answer());
        s.add_pair();
        assert_eq!(s.layers().len(), 9);
        assert!(s.layers()[7].copper && !s.layers()[6].copper && s.layers()[8].copper);
        s.remove_pair();
        s.remove_pair();
        s.remove_pair();
        assert_eq!(s.layers().iter().filter(|l| l.copper).count(), 2);
        assert!(s.dirty());
        assert_eq!(s.apply(true).unwrap()["dry_run"], json!(true));
    }

    #[test]
    fn a_template_is_proposed_by_its_id() {
        let mut s = Stackup::default();
        s.read(&answer());
        s.take_template("jlc04161h-7628");
        assert_eq!(
            s.ask("b1").unwrap()["stackup"],
            json!("template:jlc04161h-7628")
        );
        s.preset_to = Some("jlc-2l".into());
        assert_eq!(
            s.change_preset(false).unwrap(),
            json!({"board": "b1", "preset": "jlc-2l", "expected_revision": "r1"})
        );
    }

    #[test]
    fn the_section_is_to_scale_with_thin_layers_drawn_taller() {
        let mut s = Stackup::default();
        s.read(&answer());
        let b = s.section(200.0, 4.0);
        assert_eq!(b.len(), 7);
        assert!(b.iter().all(|x| x.height >= 4.0 - 1e-3));
        let sum: f32 = b.iter().map(|x| x.height).sum();
        assert!((sum - 200.0).abs() < 0.5, "{sum}");
        assert!(b[3].height > b[1].height * 4.0);
        // As short as the tile draws it, every label still has its room.
        let b = s.section(122.0, 14.0);
        assert!(b.iter().all(|x| x.height >= 14.0 - 1e-3), "{b:?}");
        let sum: f32 = b.iter().map(|x| x.height).sum();
        assert!((sum - 122.0).abs() < 0.5, "{sum}");
        assert_eq!((b[2].kind, b[2].label.as_str()), ("copper", "15.2 µm"));
    }

    #[test]
    fn a_shown_row_finds_the_boards_own_layer_with_a_pair_added() {
        let mut s = Stackup::default();
        s.read(&answer());
        s.add_pair();
        let rows = s.layers().len();
        assert_eq!(rows, 9);
        let own = |k| s.own(k, rows).map(|l| l.name.clone().unwrap_or_default());
        assert_eq!(own(0).as_deref(), Some("top"));
        assert_eq!(own(5).as_deref(), Some(""), "the last prepreg");
        assert_eq!((own(6), own(7)), (None, None), "the pair is new");
        assert_eq!(own(8).as_deref(), Some("bottom"));
    }

    #[test]
    fn a_finish_stays_dirty_after_its_proposal_is_answered() {
        let mut s = Stackup::default();
        s.read(&answer());
        s.finish = "hasl".into();
        assert!(s.dirty());
        // The 300 ms preview answers with the proposal, which carries the
        // new finish: still something to apply.
        let mut p = answer();
        p["finish"] = json!("hasl");
        p["proposed"] = json!(true);
        s.read(&p);
        assert!(s.dirty());
        // A board read while nothing else is being edited keeps the edit.
        s.read(&answer());
        assert_eq!(s.finish, "hasl");
        assert!(s.dirty());
        assert_eq!(s.apply(false).unwrap()["stackup"]["finish"], json!("hasl"));
        // Revert goes back to the board's own; Apply's answer, then the
        // board's next read, takes what the board then holds.
        s.revert();
        assert!(!s.dirty());
        let mut b = answer();
        b["finish"] = json!("osp");
        s.read(&b);
        assert_eq!(s.finish, "osp");
        assert!(!s.dirty());
    }

    #[test]
    fn a_tolerance_or_a_span_alone_is_something_to_apply() {
        let mut s = Stackup::default();
        s.read(&answer());
        s.tolerance = "10".into();
        assert!(s.dirty());
        assert_eq!(
            s.ask("b1").unwrap()["stackup"]["thickness_tolerance_ppm"],
            json!(100000)
        );
        s.revert();
        s.spans
            .push(json!({"id": "s1", "from": "top", "to": "bottom", "kind": "through"}));
        assert!(s.dirty());
        assert_eq!(
            s.ask("b1").unwrap()["stackup"]["spans"][0]["id"],
            json!("s1")
        );
        s.spans.clear();
        assert!(!s.dirty());
    }

    /// Editing one layer writes the others as they were, to the last
    /// millionth and nanometre.
    #[test]
    fn an_edit_elsewhere_rounds_no_layer() {
        let was = json!({"kind": "dielectric", "thickness_nm": 210_401, "form": "prepreg",
                         "er_ppm": 3_480_125, "loss_ppm": 1_250});
        let now = Layer::of(&was).to_json().unwrap();
        assert_eq!(now["er_ppm"], was["er_ppm"]);
        assert_eq!(now["loss_ppm"], was["loss_ppm"]);
        assert_eq!(now["thickness_nm"], "210.401um");
        let fine = json!({"kind": "dielectric", "er_ppm": 4_400_001, "loss_ppm": 1});
        let now = Layer::of(&fine).to_json().unwrap();
        assert_eq!(
            (&now["er_ppm"], &now["loss_ppm"]),
            (&json!(4_400_001), &json!(1))
        );
    }

    #[test]
    fn loss_data_goes_through_an_edit() {
        let mut a = answer();
        a["roughness_nm"] = json!(500);
        a["layers"][1]["er_at_hz"] = json!(1_000_000_000);
        a["layers"][1]["loss_ppm"] = json!(20000);
        let mut s = Stackup::default();
        s.read(&a);
        s.finish = "hasl".into();
        let p = s.proposed().unwrap();
        assert_eq!(p["roughness_nm"], json!(500));
        assert_eq!(p["layers"][1]["er_at_hz"], json!(1_000_000_000));
        assert_eq!(p["layers"][1]["loss_ppm"], json!(20000));
        s.edit()[2].role = "signal".into();
        assert_eq!(
            s.proposed().unwrap()["layers"][1]["er_at_hz"],
            json!(1_000_000_000)
        );
    }

    #[test]
    fn a_bad_number_is_named_before_asking() {
        let mut s = Stackup::default();
        s.read(&answer());
        s.edit()[1].er = "four".into();
        assert_eq!(s.proposed().unwrap_err(), "εr \"four\" isn't a number");
    }
}
