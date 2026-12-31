//! What the view shows beyond the model, a sub-state of the window's
//! workspace: named views, a face's normal, appearance, section planes,
//! Measure and Mass properties.

use super::*;

/// The view's tools.
#[derive(Default)]
pub struct View {
    /// The named views of the part the window shows, for the cube's menu
    /// and the view selector.
    pub views: crate::core::views::NamedViews,
    /// A camera normal to a face, come from the daemon, for the view to
    /// turn to.
    pub looked: Option<Camera>,
    /// A chosen annotation's camera waiting for its part (#776): shown
    /// first, the part is framed, then the view turns to this.
    pub looked_on: Option<(String, Camera)>,
    /// What the window shows changed (View > Show, or an agent's
    /// `ryucad focus`): the view frames it again, as it frames the first
    /// view (issue #211).
    pub refocused: bool,
    /// The Appearance window.
    pub appearance: crate::core::appearance::Editor,
    /// How the shown bodies look, as the daemon last said.
    pub(super) looks_read: BTreeMap<BodyKey, Arc<crate::core::appearance::Look>>,
    /// The last appearance reading asked for: an older answer is dropped.
    pub(super) looks_asked: u64,
    /// A reading is on its way; another was wanted meanwhile (#849).
    pub(super) looks_waiting: bool,
    pub(super) looks_again: bool,
    /// The parts the last reading reached (what it shows and everything
    /// placed in it), at the working files; `None` until it comes.
    pub(super) looks_of: Option<std::collections::BTreeSet<String>>,
    /// The plain parts the window knew when it asked for that reading: one
    /// of these it didn't reach isn't shown.
    pub(super) looks_knew: std::collections::BTreeSet<String>,
    /// The planes this window cuts with, and the gizmo's drag.
    pub sections: crate::core::section::Sections,
    /// Tools > Measure: on or off, its picks and what they measured.
    pub measure: Tool,
    /// Saved measurements (35.E): the Measures tile's rows.
    pub measures: crate::core::measures::Measures,
    /// Other participants' shown measurements (35.D): by participant, the
    /// spec they show and, once measured here, its reading.
    pub shown: std::collections::BTreeMap<
        String,
        (serde_json::Value, Option<crate::core::measure::Reading>),
    >,
    /// Tools > Mass properties, once asked for.
    pub mass: Option<Mass>,
    /// Following the agents' work (#812): their changes of the last 5 s,
    /// a hand's pause and the last ease ([`crate::core::work`]).
    pub work: crate::core::work::Work,
}

impl Workspace {
    /// The part whose named views the window offers: the one it shows.
    pub fn views_part(&self) -> Option<String> {
        match self.model.shown().as_slice() {
            [one] => Some((*one).to_owned()),
            _ => None,
        }
    }

    /// Reads the named views of the part shown, when that changed.
    pub(super) fn follow_views(&mut self) {
        let part = self.views_part();
        if part != self.view.views.part {
            self.view.views = crate::core::views::NamedViews {
                part,
                ..Default::default()
            };
            self.read_views();
        }
    }

    pub(super) fn read_views(&mut self) {
        if let Some(p) = self.view.views.part.clone() {
            let req = Request::ViewList {
                part: Some(p.clone()),
            };
            self.send(req, Route::View(view::Asked::Views(p)));
        }
    }

    /// Saves `camera` as named view `id` of the part shown (`view.save`),
    /// with this window's section planes and explode: the camera is shared
    /// at once, then saved from this window's participant (#576).
    pub fn save_view(&mut self, id: &str, camera: &Camera) {
        let Some(part) = self.view.views.part.clone() else {
            return;
        };
        self.view.views.error = None;
        // The saved camera must be exactly this one, not the last shared.
        self.camera_due = None;
        self.camera_sent = Some(Instant::now());
        self.camera_last = Some(camera.clone());
        let share = Request::CameraSet {
            camera: Some(camera_arg(camera)),
            view: None,
            fit: Vec::new(),
            normal_to: None,
            part: None,
            orbit_about: None,
        };
        self.send(share, Route::Quiet);
        let req = Request::ViewSave {
            part: part.clone(),
            view: id.to_owned(),
            camera: None,
            participant: Some(self.me().to_owned()),
            expected_revision: None,
        };
        self.send(req, Route::View(view::Asked::ViewSaved(part)));
    }

    /// Restores named view `id` of the part shown on this window's
    /// participant (`camera.set` with the view): the daemon puts back its
    /// camera, section planes and explode, which reach the window as they
    /// reach an agent's (#576).
    pub fn restore_named_view(&mut self, id: &str) {
        let Some(part) = self.view.views.part.clone() else {
            return;
        };
        let req = Request::CameraSet {
            camera: None,
            view: Some(id.to_owned()),
            fit: Vec::new(),
            normal_to: None,
            part: Some(part),
            orbit_about: None,
        };
        self.send(req, Route::Quiet);
    }

    /// The rotation centre or axis this window turns about (#1275): that
    /// of whom it follows, else its own participant's.
    pub fn orbit_about(&self) -> Option<&ryucad::live::OrbitAbout> {
        let followed = self
            .session
            .following
            .as_deref()
            .and_then(|f| self.session.people.get(f));
        followed
            .or_else(|| self.myself())
            .and_then(|p| p.orbit_about.as_ref())
    }

    /// Sets this window's rotation centre or axis (`camera.set`'s
    /// `orbit_about`), or with `None` clears it: the daemon resolves it,
    /// and it comes back as this window's participant's.
    pub fn rotate_about(&mut self, about: Option<ryucad::proto::OrbitArg>) {
        let req = Request::CameraSet {
            camera: None,
            view: None,
            fit: Vec::new(),
            normal_to: None,
            part: None,
            orbit_about: Some(about),
        };
        self.send(req, Route::Quiet);
    }

    /// Asks the daemon for a camera normal to `face` (its geometry is the
    /// daemon's); the answer lands in `looked`.
    pub fn look_normal_to(&mut self, face: &str) {
        let req = Request::CameraSet {
            camera: None,
            view: None,
            fit: Vec::new(),
            normal_to: Some(face.to_owned()),
            part: None,
            orbit_about: None,
        };
        self.send(req, Route::View(view::Asked::NormalTo));
    }

    /// Reads how the bodies the window shows look (`appearance.get`).
    pub(super) fn read_appearance(&mut self) {
        // One reading on its way at a time; one wanted meanwhile is
        // asked once it comes (#849).
        if self.view.looks_waiting {
            self.view.looks_again = true;
            return;
        }
        self.view.asks_looks(&self.model.listed);
        let req = Request::AppearanceGet {
            part: self.model.focus.clone(),
            participant: None,
            rev: self.model_rev(),
        };
        self.send(
            req,
            Route::View(view::Asked::Appearance(self.view.looks_asked)),
        );
    }

    /// Whether a `model.changed` may change how what the window shows
    /// looks. At another revision, or in a draft, what is read isn't what
    /// it names.
    pub(super) fn looks_may_change(&self, params: &Value) -> bool {
        self.model_rev().is_some() || self.view.looks_may_change(params)
    }

    /// Lays what the Appearance window drags over the daemon's looks.
    pub(super) fn refresh_looks(&mut self) {
        use crate::core::appearance::previewed;
        let looks = match (self.view.appearance.dragging, self.view.appearance.target()) {
            (Some(p), Some(t)) if self.view.appearance.open => {
                previewed(&self.view.looks_read, self.model.meshes.keys(), t, p)
            }
            _ => self.view.looks_read.clone(),
        };
        if *self.model.looks != looks {
            self.model.looks = Arc::new(looks);
            self.model.generation += 1;
        }
    }

    /// Opens the Appearance window on the selection's first entity, else
    /// the one part the window shows (an assembly colours only what it
    /// places).
    pub fn open_appearance(&mut self) {
        use crate::core::appearance::targets;
        let first = self.myself().and_then(|m| m.selection.first().cloned());
        let targets = match first {
            Some(e) => {
                let part = e.split('/').next().unwrap_or_default();
                let assembly = self.model.parts.get(part).is_some_and(|p| p.assembly);
                targets(&e, assembly)
            }
            None => match self.model.shown().as_slice() {
                [one] if !self.model.parts.get(*one).is_some_and(|p| p.assembly) => {
                    vec![(*one).to_owned()]
                }
                _ => Vec::new(),
            },
        };
        let now = self.look_of(targets.first().map(String::as_str));
        self.view
            .appearance
            .open_on(targets, now, ryucad::render::SURFACE);
    }

    /// How `target` (a reference) is drawn now: its face, else its first
    /// body's base.
    pub fn look_of(&self, target: Option<&str>) -> crate::core::appearance::Face {
        self.view.look_of(target)
    }

    /// Shows `preview` over what the Appearance window colours, until it
    /// is written.
    pub fn preview_appearance(&mut self, preview: crate::core::appearance::Preview) {
        self.view.appearance.dragging = Some(preview);
        self.refresh_looks();
    }

    /// Writes what the Appearance window shows to its target: its colour
    /// (`colour`), its material's colour (`material`) or its opacity
    /// (`opacity`), one undoable change (`appearance.set`).
    pub fn write_appearance(&mut self, field: &str) {
        let Some(target) = self.view.appearance.target().map(str::to_owned) else {
            return;
        };
        self.view.appearance.error = None;
        let req = Request::AppearanceSet {
            entities: vec![target],
            colour: (field == "colour").then(|| self.view.appearance.hex()),
            material: field == "material",
            // To a thousandth: the slider's f32 isn't the decimal it shows.
            opacity: (field == "opacity")
                .then_some((f64::from(self.view.appearance.opacity) * 1000.0).round() / 1000.0),
            unset: Vec::new(),
            file_styles: None,
            expected_revision: None,
        };
        self.send(req, Route::View(view::Asked::AppearanceWritten));
    }

    /// Takes the Appearance window's target's entry out
    /// (`appearance.clear`).
    pub fn clear_appearance(&mut self) {
        let Some(target) = self.view.appearance.target().map(str::to_owned) else {
            return;
        };
        self.view.appearance.error = None;
        self.view.appearance.dragging = None;
        let req = Request::AppearanceClear {
            entities: vec![target],
            expected_revision: None,
        };
        self.send(req, Route::View(view::Asked::AppearanceWritten));
    }

    /// Closes the Appearance window, dropping anything dragged.
    pub fn close_appearance(&mut self) {
        self.view.appearance.open = false;
        self.view.appearance.dragging = None;
        self.refresh_looks();
    }

    /// Takes a pick of the Measure tool (added, or taken away when picked
    /// already) and measures the picks with its options, shown to
    /// everyone (design 1087); with none left, nothing is shown.
    pub fn measure_pick(&mut self, pick: serde_json::Value) {
        let picks = self.view.measure.pick(pick);
        if picks.is_empty() {
            self.measure_hide();
            return;
        }
        self.measure_now();
    }

    /// Measures the picks as they are (an option changed, a part
    /// rebuilt).
    pub fn measure_now(&mut self) {
        if self.view.measure.picks.is_empty() {
            return;
        }
        let mut args = self.view.measure.args();
        args.rev = self.model_rev();
        let picks = args.picks.clone();
        self.send(
            Request::Measure(args),
            Route::View(view::Asked::Measure(picks)),
        );
    }

    /// Measures `picks` (the tool's and the hovered entity) for a hover
    /// preview: its options, closed forms only, shown to nobody.
    pub fn measure_preview(&mut self, picks: Vec<serde_json::Value>) {
        let mut args = self.view.measure.args();
        args.picks = picks.clone();
        args.show = false;
        args.preview = true;
        args.rev = self.model_rev();
        self.send(
            Request::Measure(args),
            Route::View(view::Asked::Preview(picks)),
        );
    }

    /// Opens the snap chooser for `reference` at `at` (screen points):
    /// the daemon says its shape, and with it the snap points.
    pub fn measure_snaps(&mut self, reference: String, kind: ryucad::entity::Target, at: [f32; 2]) {
        self.view.measure.snaps = Some(crate::core::measure::Snaps {
            reference: reference.clone(),
            kind,
            at,
            offered: None,
        });
        let args = ryucad::proto::MeasureArgs {
            entities: vec![reference.clone()],
            rev: self.model_rev(),
            ..Default::default()
        };
        self.send(
            Request::Measure(args),
            Route::View(view::Asked::Snaps(reference)),
        );
    }

    /// Measures what other participants show (35.D), when it changes: a
    /// spec run here, shown to nobody; one no longer shown is dropped.
    pub fn others_measured(&mut self) {
        let wanted: std::collections::BTreeMap<String, serde_json::Value> = self
            .session
            .people
            .others(self.me())
            .filter_map(|p| Some((p.id.clone(), p.measure.clone()?)))
            .collect();
        self.view.shown.retain(|id, _| wanted.contains_key(id));
        for (id, spec) in wanted {
            if self.view.shown.get(&id).is_some_and(|(s, _)| *s == spec) {
                continue;
            }
            self.view.shown.insert(id.clone(), (spec.clone(), None));
            let Ok(mut args) = serde_json::from_value::<ryucad::proto::MeasureArgs>(spec.clone())
            else {
                continue;
            };
            args.show = false;
            args.rev = self.model_rev();
            self.send(
                Request::Measure(args),
                Route::View(view::Asked::Shown(id, spec)),
            );
        }
    }

    /// Reads the saved measurements (the tile opening, the window
    /// opening on a project).
    pub fn list_measures(&mut self) {
        self.send(
            Request::MeasureList { rev: None },
            Route::View(view::Asked::MeasuresListed),
        );
    }

    /// Saves the Measure tool's current result as `name`.
    pub fn save_measure(&mut self, name: String) {
        let Some(spec) = self.view.measure.answer.as_ref().map(|a| a["spec"].clone()) else {
            return;
        };
        let req = Request::MeasureSave {
            spec: Some(spec),
            name: Some(name),
            range: None,
            quantity: None,
            author: None,
        };
        self.send(req, Route::View(view::Asked::MeasureWrite));
    }

    /// A saved measurement's name or range changed in the tile.
    pub fn edit_measure(
        &mut self,
        id: String,
        name: Option<String>,
        range: Option<Option<serde_json::Value>>,
    ) {
        let req = Request::MeasureEdit {
            id,
            name,
            range,
            quantity: None,
            expect: None,
            author: None,
        };
        self.send(req, Route::View(view::Asked::MeasureWrite));
    }

    pub fn delete_measure(&mut self, id: String) {
        let req = Request::MeasureDelete {
            id,
            expect: None,
            author: None,
        };
        self.send(req, Route::View(view::Asked::MeasureWrite));
    }

    /// Show: the spec opened in the Measure tool (its lines drawn) and its
    /// picks' references selected.
    pub fn show_measure(&mut self, spec: &serde_json::Value) {
        self.view.measure.set(true);
        self.view.measure.open_spec(spec);
        self.measure_now();
        let refs = crate::core::measures::picks(spec);
        if !refs.is_empty() {
            self.select(refs, ryucad::live::SelectMode::Replace);
        }
    }

    /// Adds saved measurement `id` to view `view` of `drawing` as a
    /// dimension (`drawing.edit`, expanded by the daemon).
    pub fn measure_to_drawing(&mut self, part: String, drawing: String, view: String, id: String) {
        let ops = serde_json::json!([{"op": "add", "kind": "annotation",
                                      "value": {"measure": id, "view": view}}]);
        let req = Request::DrawingEdit {
            part,
            drawing,
            ops,
            expected_revision: None,
        };
        self.send(req, Route::View(view::Asked::MeasureWrite));
    }

    /// Takes down what this window shows (`measure.hide`).
    pub fn measure_hide(&mut self) {
        self.send(Request::MeasureHide {}, Route::Quiet);
    }

    /// The tool left: nothing shown any more.
    pub fn measure_off(&mut self) {
        self.view.measure.set(false);
        self.measure_hide();
    }

    /// What Tools > Mass properties weighs: the solid or occurrence of the
    /// first selected entity, else the part or assembly shown.
    pub fn mass_target(&self) -> Option<String> {
        if let Some(e) = self.myself().and_then(|m| m.selection.first()) {
            let part = e.split('/').next().unwrap_or_default();
            let assembly = self.model.parts.get(part).is_some_and(|p| p.assembly);
            return Some(crate::core::measure::weighed(e, assembly));
        }
        match self.model.shown().as_slice() {
            [one] => Some((*one).to_owned()),
            _ => None,
        }
    }

    /// Weighs `of` (`mass`) for the Mass properties panel.
    pub fn weigh(&mut self, of: &str) {
        self.view.mass = Some(Mass::asked(of));
        let req = Request::Mass {
            of: of.to_owned(),
            tolerance: None,
            rev: self.model_rev(),
        };
        self.send(req, Route::View(view::Asked::Mass(of.to_owned())));
    }
}

/// What one of this sub-state's requests was for (design 541,
/// "Typed handles"): `Workspace::answer` routes its answer here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    /// The Measure tool's picks (`measure`).
    Measure(Vec<serde_json::Value>),
    /// Another participant's shown measurement (35.D).
    Shown(String, serde_json::Value),
    /// An entity's shape, for its snap points (35.D).
    Snaps(String),
    /// The saved measurements' list (35.E).
    MeasuresListed,
    /// A saved measurement written: the list is read again.
    MeasureWrite,
    /// A hover preview of these picks (35.D).
    Preview(Vec<serde_json::Value>),
    /// What the Mass properties panel weighs (`mass`).
    Mass(String),
    /// A part's named views (`view.list`).
    Views(String),
    /// A named view of a part, saved (`view.save`).
    ViewSaved(String),
    /// A camera normal to a face (`camera.set` with `normal_to`).
    NormalTo,
    /// How the shown bodies look (`appearance.get`), the reading's number.
    Appearance(u64),
    /// An appearance written (`appearance.set` or `appearance.clear`).
    AppearanceWritten,
}

impl View {
    /// Takes the answer to one of this sub-state's requests (design
    /// 541, "Typed handles"); what it does elsewhere goes in `fx`.
    pub(super) fn answer(&mut self, why: Asked, answer: Result<Answer>, fx: &mut Effects) {
        let looks = matches!(why, Asked::Appearance(_));
        self.answer_one(why, answer, fx);
        if looks {
            self.looks_waiting = false;
            if std::mem::take(&mut self.looks_again) {
                fx.then(Then::ReadAppearance);
            }
        }
    }

    fn answer_one(&mut self, why: Asked, answer: Result<Answer>, fx: &mut Effects) {
        match (why, answer) {
            (Asked::Views(part), Ok(a)) => {
                if self.views.part.as_deref() == Some(part.as_str()) {
                    self.views = crate::core::views::NamedViews::of(&part, &a.result);
                }
            }
            (Asked::ViewSaved(part), a) => match a {
                Ok(_) => {
                    if self.views.part.as_deref() == Some(part.as_str()) {
                        fx.then(Then::ReadViews);
                    }
                }
                Err(e) => {
                    self.views.error = Some(e.clone());
                    fx.fail(e);
                }
            },
            (Asked::Appearance(n), Ok(a)) => {
                if n == self.looks_asked {
                    self.looks_read = crate::core::appearance::read(&a.result);
                    self.looks_of = a.result["revisions"]
                        .as_object()
                        .map(|r| r.keys().cloned().collect());
                    fx.then(Then::RefreshLooks);
                    // An open window shows its target as it is now.
                    let now = self.look_of(self.appearance.target());
                    self.appearance.reread(now, ryucad::render::SURFACE);
                }
            }
            (Asked::AppearanceWritten, a) => {
                // What was dragged stays drawn until the new reading.
                self.appearance.dragging = None;
                match a {
                    Ok(_) => fx.then(Then::ReadAppearance),
                    Err(e) => {
                        self.appearance.error = Some(e.clone());
                        fx.then(Then::RefreshLooks);
                        fx.fail(e);
                    }
                }
            }
            (Asked::NormalTo, Ok(a)) => {
                self.looked = serde_json::from_value(a.result["camera"].clone()).ok();
            }
            (Asked::Shown(id, spec), a) => {
                if let Some(held) = self.shown.get_mut(&id).filter(|(s, _)| *s == spec)
                    && let Ok(a) = a
                {
                    held.1 = Some(crate::core::measure::Reading::of(&a.result));
                }
                fx.redraw();
            }
            (Asked::Snaps(reference), a) => {
                if let Some(s) = self
                    .measure
                    .snaps
                    .as_mut()
                    .filter(|s| s.reference == reference)
                {
                    let shape = a
                        .as_ref()
                        .ok()
                        .and_then(|a| a.result["shape"]["type"].as_str());
                    s.offered = Some(crate::core::measure::snaps(&reference, s.kind, shape));
                }
                fx.redraw();
            }
            (Asked::MeasuresListed, a) => {
                match a {
                    Ok(a) => {
                        self.measures.reset(&a.result);
                    }
                    Err(e) => self.measures.error = Some(e),
                }
                fx.redraw();
            }
            (Asked::MeasureWrite, a) => match a {
                Ok(_) => fx.then(Then::ListMeasures),
                Err(e) => fx.fail(e),
            },
            (Asked::Preview(picks), a) => {
                let answer = a.map(|a| a.result).map_err(|e| e.message);
                if let Some(next) = self.measure.preview.answered(&picks, answer) {
                    fx.then(Then::MeasurePreview(next));
                }
                fx.redraw();
            }
            (Asked::Measure(picks), a) => {
                match a {
                    Ok(a) => self.measure.take(&picks, &a.result),
                    Err(e) => self.measure.failed(&picks, e),
                }
                fx.redraw();
            }
            (Asked::Mass(of), a) => {
                let Some(m) = self.mass.as_mut().filter(|m| m.of == of) else {
                    return;
                };
                match a {
                    Ok(a) => m.take(&a.result),
                    Err(e) => m.failed(e),
                }
                fx.redraw();
            }
            (_, Err(e)) => fx.fail(e),
        }
    }

    /// What was asked for may never be answered (#849).
    pub(super) fn on_lost(&mut self) {
        self.looks_waiting = false;
        self.looks_again = false;
        self.looks_of = None;
    }
}

impl View {
    /// A reading of the looks is asked for, with `listed` what the window
    /// knows of the project's parts.
    pub(super) fn asks_looks(&mut self, listed: &BTreeMap<String, Listed>) {
        self.looks_waiting = true;
        self.looks_asked += 1;
        self.looks_of = None;
        self.looks_knew = listed
            .iter()
            .filter(|(_, l)| !l.assembly && l.error.is_none())
            .map(|(id, _)| id.clone())
            .collect();
    }

    /// Whether a `model.changed` may change the looks last read: not when
    /// all it says is that parts outside what is shown changed. A reading
    /// of a large assembly is the daemon's dearest answer after a write,
    /// and an agent's writes wait for it (#2612).
    pub(super) fn looks_may_change(&self, params: &Value) -> bool {
        let Some(reached) = &self.looks_of else {
            return true;
        };
        if params["removed"].as_array().is_some_and(|r| !r.is_empty()) {
            return true;
        }
        params["parts"].as_array().into_iter().flatten().any(|r| {
            let part = r["part"].as_str().unwrap_or_default();
            // An assembly may now place what is shown, or no longer, and a
            // new part may be shown itself, though the part list may name
            // it before this does; one that can't be read may have been
            // either.
            reached.contains(part)
                || r["kind"] == "assembly"
                || r.get("error").is_some()
                || !self.looks_knew.contains(part)
        })
    }

    /// How `target` (a reference) is drawn now: its face, else its first
    /// body's base.
    pub fn look_of(&self, target: Option<&str>) -> crate::core::appearance::Face {
        let Some(t) = target else {
            return Default::default();
        };
        let (part, rest) = t.split_once('/').unwrap_or((t, ""));
        let is_name = |s: &str| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
        let (prefix, face) = match rest.rsplit_once('/') {
            Some((s, n)) if is_name(n) => (s, Some(n)),
            _ => (rest, None),
        };
        let found = self.looks_read.iter().find(|((p, k), _)| {
            p == part && (prefix.is_empty() || k == prefix || k.starts_with(&format!("{prefix}/")))
        });
        match (found, face) {
            (Some((_, l)), Some(n)) => l.face(n),
            (Some((_, l)), None) => l.base,
            (None, _) => Default::default(),
        }
    }
}
