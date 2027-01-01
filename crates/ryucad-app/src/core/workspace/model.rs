//! The model: what the window asks the daemon for it (an `impl Workspace`
//! block) and, from 27.F's Task 7 on, what it does with the answers.
//! Its fields live on `core::model::Model`.

use super::*;

impl Workspace {
    /// Opens the form for a feature (or closes it, with `None`); a
    /// dimension's form closes.
    /// Chooses a feature in the tree (or none): what it made is read, to
    /// be painted.
    pub fn choose(&mut self, feature: Option<BodyKey>) {
        self.model.made = None;
        self.model.deleted = None;
        self.model.swept = None;
        self.model.swept_at = None;
        self.model.made_for.clone_from(&feature);
        if let Some(key) = feature {
            self.ask_deleted(&key);
            self.ask_swept(&key);
            self.ask_sheet_paint(&key);
            self.ask_made(key);
        }
    }

    /// Reads `key`'s sheet metal table (the part and the solid, `""` for
    /// its one sheet metal solid) unless it was read at the part's
    /// revision or is on its way: the Part tile's sheet metal section asks
    /// every frame it shows.
    pub fn show_sheet(&mut self, key: &BodyKey) {
        let Some(revision) = self.revision_of(&key.0) else {
            return;
        };
        if self.model.sheets.want_table(key, &revision) {
            let req = Request::SheetGet {
                part: key.0.clone(),
                solid: (!key.1.is_empty()).then(|| key.1.clone()),
                rev: self.model_rev(),
            };
            self.send(
                req,
                Route::Model(model::Asked::SheetTable(key.clone(), revision)),
            );
        }
    }

    /// The sheet metal solid the Part tile's section shows of `part`: the
    /// chosen feature's solid when it is in `part`, else the solid a base
    /// flange founds, else `""` (the part's one sheet metal solid, as the
    /// daemon finds it); `None` for a part with no sheet metal feature.
    pub fn sheet_solid(&self, part: &str, chosen: Option<&BodyKey>) -> Option<BodyKey> {
        let p = self.model.parts.get(part)?;
        let sheet = |f: &crate::core::model::Feature| f.sheet.is_some();
        if !p.features.iter().any(sheet) {
            return None;
        }
        if let Some(k) = chosen.filter(|k| k.0 == part)
            && p.feature(&k.1).is_some_and(sheet)
            && let Some(s) = self.model.solid_of(k)
        {
            return Some(s);
        }
        let founder = p
            .features
            .iter()
            .find(|f| f.sheet.as_ref().is_some_and(|s| s.kind == "base_flange"))
            .map_or_else(String::new, |f| f.id.clone());
        Some((part.to_owned(), founder))
    }

    /// Reads `key`'s flat bend lines, as [`Workspace::show_sheet`] its
    /// table.
    fn ask_flat_lines(&mut self, key: &BodyKey) {
        let Some(revision) = self.revision_of(&key.0) else {
            return;
        };
        if self.model.sheets.want_flat(key, &revision) {
            let req = Request::FlatGet {
                part: key.0.clone(),
                solid: (!key.1.is_empty()).then(|| key.1.clone()),
                rev: self.model_rev(),
                fixed: None,
                bends: Vec::new(),
            };
            self.send(
                req,
                Route::Model(model::Asked::FlatLines(key.clone(), revision)),
            );
        }
    }

    /// What a chosen unfold or refold paints needs: its target's table,
    /// and an unfold's flat too.
    pub(super) fn ask_sheet_paint(&mut self, key: &BodyKey) {
        let Some(info) = self
            .model
            .parts
            .get(&key.0)
            .and_then(|p| p.feature(&key.1))
            .filter(|f| f.error.is_none())
            .and_then(|f| f.sheet.clone())
        else {
            return;
        };
        let Some(target) = info.target else {
            return;
        };
        let solid = (key.0.clone(), target);
        match info.kind.as_str() {
            "unfold" => {
                self.show_sheet(&solid);
                self.ask_flat_lines(&solid);
            }
            "refold" => self.show_sheet(&solid),
            _ => {}
        }
    }

    /// The faces and edges a chosen unfold or refold paints, from what
    /// the window has read ([`crate::core::sheet::painted`]).
    pub fn sheet_paint(&self, key: &BodyKey) -> (Vec<String>, Vec<String>) {
        let none = (Vec::new(), Vec::new());
        let Some(p) = self.model.parts.get(&key.0) else {
            return none;
        };
        let Some(info) = p.feature(&key.1).and_then(|f| f.sheet.as_ref()) else {
            return none;
        };
        let Some(target) = &info.target else {
            return none;
        };
        let solid = (key.0.clone(), target.clone());
        let table = match self.model.sheets.table(&solid, &p.revision) {
            Some(crate::core::sheet::Shown::Table(t)) => Some(t),
            _ => None,
        };
        let flat = self
            .model
            .sheets
            .flat(&solid, &p.revision)
            .and_then(|f| f.as_ref().ok());
        let unfold_only = info
            .unfold
            .as_ref()
            .and_then(|u| p.feature(u))
            .and_then(|f| f.sheet.as_ref())
            .map(|u| u.only.clone())
            .unwrap_or_default();
        crate::core::sheet::painted(&key.1, info, &unfold_only, table, flat)
    }

    /// Turns the flat view on, for `solid` (a part and its solid, `""` for
    /// the part's one sheet metal solid), or off.
    pub fn show_flat_view(&mut self, solid: Option<BodyKey>) {
        self.model.show_flat(None);
        self.model.flat_view = None;
        let Some(key) = solid else {
            return;
        };
        let Some(revision) = self.revision_of(&key.0) else {
            return;
        };
        self.model.flat_view = Some(crate::core::flat::FlatView {
            part: key.0.clone(),
            solid: key.1.clone(),
            revision: revision.clone(),
            lines: None,
            error: None,
            turned: false,
        });
        self.read_flat_view();
    }

    /// Reads the flat view's bend lines and body again, at its part's
    /// revision.
    pub(super) fn read_flat_view(&mut self) {
        let Some(v) = &self.model.flat_view else {
            return;
        };
        let key = (v.part.clone(), v.solid.clone());
        let revision = v.revision.clone();
        self.ask_flat_lines(&key);
        let req = Request::MeshGet {
            part: key.0.clone(),
            feature: None,
            features: Vec::new(),
            quality: None,
            transfer: Some(Transfer::Compact),
            rev: self.model_rev(),
            flat: Some(key.1.clone()),
            before: None,
        };
        self.send(req, Route::Model(model::Asked::FlatMesh(key, revision)));
    }

    /// Turns the camera to the flat view, once its body and lines have
    /// come: along the pattern's `z`, from its viewer side (where its bend
    /// lines lie), as `render --flat` looks at it; the view frames it.
    pub(super) fn turn_to_flat(&mut self) {
        let Some(v) = self.model.flat_view.as_mut().filter(|v| !v.turned) else {
            return;
        };
        let (Some(l), Some((_, body))) = (&v.lines, &self.model.flat) else {
            return;
        };
        let points: Vec<[f64; 3]> = match &body.mesh {
            Ok(m) => m
                .positions
                .iter()
                .map(|p| [0, 1, 2].map(|k| m.origin[k] + f64::from(p[k])))
                .collect(),
            Err(_) => l.lines.iter().flat_map(|b| [b.from, b.to]).collect(),
        };
        v.turned = true;
        self.view.looked = Some(l.camera(&points, 1.0));
    }

    /// The solid View > Flat pattern lays flat: the chosen feature's
    /// solid, else the one part shown (not an assembly), its one sheet
    /// metal solid; `None` where neither is.
    pub fn flat_candidate(&self, chosen: Option<&BodyKey>) -> Option<BodyKey> {
        let shown = self.model.shown();
        if let Some(k) = chosen
            && shown.contains(&k.0.as_str())
            && let Some(s) = self.model.solid_of(k)
            && self.model.parts.get(&k.0).is_some_and(|p| !p.assembly)
        {
            return Some(s);
        }
        match shown.as_slice() {
            [one] if self.model.parts.get(*one).is_some_and(|p| !p.assembly) => {
                Some(((*one).to_owned(), String::new()))
            }
            _ => None,
        }
    }

    /// Reads what a sweep or loft that built is built from, to draw it;
    /// anything else draws nothing of the kind.
    pub(super) fn ask_swept(&mut self, key: &BodyKey) {
        let Some(p) = self.model.parts.get(&key.0) else {
            return;
        };
        self.model.swept_at = Some(p.revision.clone());
        let Some(f) = p.feature(&key.1) else {
            return;
        };
        if !crate::core::sweeps::drawn(f.ty.as_deref()) || f.error.is_some() {
            return;
        }
        let revision = p.revision.clone();
        let req = Request::SweepGet {
            part: key.0.clone(),
            feature: key.1.clone(),
            quality: None,
            rev: self.model_rev(),
        };
        self.send(
            req,
            Route::Model(model::Asked::Sweep(key.clone(), revision)),
        );
    }

    /// Reads the faces `key` made, unless it is a sketch: it makes none. A
    /// mate's are the faces its connectors are on, known already.
    /// What a chosen delete ghosts: each solid it takes out, meshed as it
    /// read them.
    fn ask_deleted(&mut self, key: &BodyKey) {
        let Some((d, asked)) = self
            .model
            .parts
            .get(&key.0)
            .and_then(|p| crate::core::inserts::Deleted::of(p, &key.1))
        else {
            return;
        };
        self.model.deleted = Some(d);
        for (part, solid) in asked {
            let req = Request::MeshGet {
                part,
                feature: Some(solid),
                features: Vec::new(),
                quality: None,
                transfer: Some(Transfer::Compact),
                rev: self.model_rev(),
                flat: None,
                before: Some(key.1.clone()),
            };
            self.send(req, Route::Model(model::Asked::Deleted(key.clone())));
        }
    }

    pub(super) fn ask_made(&mut self, key: BodyKey) {
        let Some(p) = self.model.parts.get(&key.0) else {
            return;
        };
        if let Some(m) = p.feature(&key.1).and_then(|f| f.mate.as_ref()) {
            let mut faces: std::collections::BTreeMap<BodyKey, std::collections::BTreeSet<String>> =
                std::collections::BTreeMap::new();
            for c in [&m.a, &m.b] {
                if let Some((body, name)) = crate::core::model::MateInfo::face_of(c) {
                    faces.entry((key.0.clone(), body)).or_default().insert(name);
                }
            }
            self.model.made = Some(Made {
                feature: key.clone(),
                revision: p.revision.clone(),
                faces,
                ..Made::default()
            });
            self.model.generation += 1;
            return;
        }
        // An insert paints its solids whole, a delete ghosts what it took
        // out: neither reads the model's faces by origin. An assembly's
        // `inspect` has none to read (#2420).
        if p.assembly
            || p.feature(&key.1)
                .is_none_or(|f| f.sketch.is_some() || f.insert.is_some() || f.delete.is_some())
        {
            return;
        }
        let revision = p.revision.clone();
        // A tweak makes nothing an origin names, and a direct edit's
        // healed hosts keep their makers': what each modified and made
        // comes from inspect of the feature itself.
        let tweak = p.feature(&key.1).is_some_and(|f| f.tweak.is_some());
        let req = Request::Inspect {
            part: key.0.clone(),
            feature: tweak.then(|| key.1.clone()),
            entity: None,
            edges: None,
            faces: None,
            rev: self.model_rev(),
        };
        self.send(req, Route::Model(model::Asked::Made(key, revision)));
    }

    /// Asks for `part`'s holes, if they are older than the part and not
    /// already on their way.
    pub(super) fn fetch_holes(&mut self, part: &str) {
        if let Some(revision) = self.model.ask_holes(part) {
            let req = Request::HolesList {
                part: part.to_owned(),
                solid: None,
                csv: false,
                group: false,
                reference: None,
                rev: self.model_rev(),
            };
            self.send(
                req,
                Route::Model(model::Asked::Holes(part.to_owned(), revision)),
            );
        }
    }

    /// Fetches the drawings of `part`'s sketches, paths and helices that
    /// are missing or older than the part, one per request.
    pub(super) fn fetch_sketches(&mut self, part: &str) {
        for (key, revision) in self.model.ask_sketches(part) {
            let req = Request::SketchGet {
                part: key.0.clone(),
                sketch: key.1.clone(),
                quality: None,
                rev: self.model_rev(),
            };
            self.send(req, Route::Model(model::Asked::Sketch(key, revision)));
        }
        for (key, revision) in self.model.ask_paths(part) {
            let req = Request::PathGet {
                part: key.0.clone(),
                path: key.1.clone(),
                quality: None,
                rev: self.model_rev(),
            };
            self.send(req, Route::Model(model::Asked::Path(key, revision)));
        }
        self.fetch_holes(part);
    }

    /// Fetches display meshes by the batch (`mesh_batch` to a request, a
    /// part's solids as an assembly's occurrences, #801), at
    /// [`Model::fetch_level`]: a part with one changed feature sends one
    /// mesh, and a body already asked for at its current hash isn't asked
    /// for again.
    pub(super) fn fetch(&mut self, bodies: Vec<BodyKey>) {
        // Coarse first in a large view: finer levels follow where they show.
        let level = self.model.fetch_level();
        let quality = (level != self.model.base).then(|| level.as_str().to_owned());
        let mut batches: BTreeMap<String, Vec<(BodyKey, String, String)>> = BTreeMap::new();
        for (key, hash) in self.model.ask(bodies) {
            self.model.fetched += 1;
            let assembly = self.model.parts.get(&key.0).is_some_and(|p| p.assembly);
            // What `mesh.get` names: an occurrence by its path, a solid by
            // its founder. An assembly's own key without a path goes
            // alone, as it always did.
            let path = self.model.parts.get(&key.0).and_then(|p| p.path_of(&key.1));
            let label = match path {
                Some(path) if assembly => path.to_owned(),
                None if assembly => {
                    self.fetch_one(&key.0, &key.1, quality.clone(), key.clone(), hash);
                    continue;
                }
                _ => key.1.clone(),
            };
            batches
                .entry(key.0.clone())
                .or_default()
                .push((key, hash, label));
        }
        // By the batch, meshed side by side: an assembly may place 10,000
        // bodies, and a flattened board's one part holds 4,000 (#801). A
        // part's lone body keeps its own request.
        for (part, asked) in batches {
            let assembly = self.model.parts.get(&part).is_some_and(|p| p.assembly);
            if let [(key, hash, label)] = asked.as_slice()
                && !assembly
            {
                self.fetch_one(&part, label, quality.clone(), key.clone(), hash.clone());
                continue;
            }
            for batch in asked.chunks(mesh_batch(asked.len())) {
                let req = Request::MeshGet {
                    part: part.clone(),
                    feature: None,
                    features: batch.iter().map(|(_, _, l)| l.clone()).collect(),
                    quality: quality.clone(),
                    transfer: Some(Transfer::Compact),
                    rev: self.model_rev(),
                    flat: None,
                    before: None,
                };
                self.model.mesh_requests += 1;
                let asked = batch
                    .iter()
                    .map(|(k, h, _)| (k.clone(), h.clone()))
                    .collect();
                let why = Route::Model(model::Asked::Meshes(asked));
                self.send_meshes(req, why, batch.len());
            }
        }
    }

    /// Fetches what the loaded part `id` is drawn with and lacks: what a
    /// lost daemon never answered (#2281), or a cancel left out (#2574).
    pub fn fetch_lacking(&mut self, id: &str) {
        self.model.take_back(id);
        let lacking = self.model.lacking(id);
        if !lacking.is_empty() {
            self.fetch(lacking);
        }
        self.fetch_sketches(id);
    }

    /// `part`'s meshes were cancelled, as the window asked: said once,
    /// however many requests they were in (#2492), with a way to load the
    /// rest (#2574).
    pub(super) fn meshes_cancelled(&mut self, part: &str, e: Error) {
        let now = Instant::now();
        self.toasts.cancelled(part, now);
        if !std::mem::replace(&mut self.cancel_said, true) {
            self.errors.push(e);
            self.error_at = Some(now);
        }
    }

    /// Finer meshes were cancelled: said once, however many requests they
    /// were in. What is drawn stays as it is.
    pub(super) fn levels_cancelled(&mut self, e: Error) {
        if !std::mem::replace(&mut self.cancel_said, true) {
            self.fail(e);
        }
    }

    /// Each of a failed batch's bodies asked for again in a request of
    /// its own, at the display quality.
    pub(super) fn fetch_alone(&mut self, asked: Vec<(BodyKey, String)>) {
        let level = self.model.fetch_level();
        let quality = (level != self.model.base).then(|| level.as_str().to_owned());
        for (key, hash) in asked {
            let label = self
                .model
                .parts
                .get(&key.0)
                .filter(|p| p.assembly)
                .and_then(|p| p.path_of(&key.1))
                .map_or_else(|| key.1.clone(), str::to_owned);
            self.fetch_one(&key.0.clone(), &label, quality.clone(), key, hash);
        }
    }

    /// One body's mesh, in a request of its own.
    fn fetch_one(
        &mut self,
        part: &str,
        label: &str,
        quality: Option<String>,
        key: BodyKey,
        hash: String,
    ) {
        let req = Request::MeshGet {
            part: part.to_owned(),
            feature: Some(label.to_owned()),
            features: Vec::new(),
            quality,
            transfer: Some(Transfer::Compact),
            rev: self.model_rev(),
            flat: None,
            before: None,
        };
        self.model.mesh_requests += 1;
        self.send_meshes(req, Route::Model(model::Asked::Mesh(key, hash)), 1);
    }

    /// Fetches bodies' meshes at the levels of detail the view wants,
    /// in the order given (nearest first), each body and level once: a
    /// part's bodies at one level by the batch (`mesh_batch` to a
    /// request), meshed side by side as first meshes are (#876: a
    /// flattened board's 4,300 refinements went one request a body, on
    /// about one core). A part's lone body, and an assembly's own key,
    /// keep a request of their own.
    pub fn fetch_levels(&mut self, wanted: Vec<(BodyKey, ryucad::mesh::Quality)>) {
        // By part and level, each in the order asked; the groups in the
        // order of their first body, so the nearest still goes first.
        // (part, level) and its bodies' labels and hashes.
        type Group = ((String, ryucad::mesh::Quality), Vec<(String, String)>);
        let mut groups: Vec<Group> = Vec::new();
        for (key, hash, level) in self.model.ask_levels(wanted) {
            self.model.fetched += 1;
            let assembly = self.model.parts.get(&key.0).is_some_and(|p| p.assembly);
            let path = self.model.parts.get(&key.0).and_then(|p| p.path_of(&key.1));
            let label = match path {
                Some(path) if assembly => path.to_owned(),
                None if assembly => {
                    self.fetch_level(&key.0, vec![(key.1.clone(), hash)], level);
                    continue;
                }
                _ => key.1.clone(),
            };
            let at = (key.0, level);
            match groups.iter_mut().find(|(g, _)| *g == at) {
                Some((_, bodies)) => bodies.push((label, hash)),
                None => groups.push((at, vec![(label, hash)])),
            }
        }
        for ((part, level), bodies) in groups {
            for batch in bodies.chunks(mesh_batch(bodies.len())) {
                self.fetch_level(&part, batch.to_vec(), level);
            }
        }
    }

    /// One request for `bodies` (label and hash) of `part` at `level`.
    fn fetch_level(
        &mut self,
        part: &str,
        bodies: Vec<(String, String)>,
        level: ryucad::mesh::Quality,
    ) {
        let (feature, features) = match bodies.as_slice() {
            [(label, _)] => (Some(label.clone()), Vec::new()),
            _ => (None, bodies.iter().map(|(l, _)| l.clone()).collect()),
        };
        let req = Request::MeshGet {
            part: part.to_owned(),
            feature,
            features,
            quality: Some(level.as_str().to_owned()),
            transfer: Some(Transfer::Compact),
            rev: self.model_rev(),
            flat: None,
            before: None,
        };
        self.model.level_requests += 1;
        let hashes: Vec<String> = bodies.into_iter().map(|(_, h)| h).collect();
        let n = hashes.len();
        self.send_meshes(req, Route::Model(model::Asked::Levels(hashes, level)), n);
    }

    /// The part `id`, if the window knows it.
    pub fn part(&self, id: &str) -> Option<&Part> {
        self.model.parts.get(id)
    }

    /// Asks for `id`'s report unless it is loaded or asked for: when its
    /// row in the tree opens, the window shows it, or something in it is
    /// chosen.
    pub fn load_part(&mut self, id: &str) {
        if !self.model.parts.contains_key(id) {
            self.ask_part(id);
        }
    }

    /// Notes, while the tree draws, that `id` should be loaded.
    pub fn want(&self, id: &str) {
        if !self.model.parts.contains_key(id) {
            self.model
                .wanted
                .lock()
                .expect("never poisoned")
                .insert(id.to_owned());
        }
    }

    /// Loads what the tree wanted as it drew.
    pub fn load_wanted(&mut self) {
        let wanted = std::mem::take(&mut *self.model.wanted.lock().expect("never poisoned"));
        for id in wanted {
            self.load_part(&id);
        }
    }

    /// Asks for `id`'s report again, unless it is being asked for.
    pub(super) fn ask_part(&mut self, id: &str) {
        if !self.model.loading.insert(id.to_owned()) {
            return;
        }
        let rev = self.model_rev();
        self.model.asked_at.insert(id.to_owned(), rev.clone());
        let req = Request::Rebuild {
            part: Some(id.to_owned()),
            rev: rev.clone(),
        };
        self.send(req, Route::Model(model::Asked::Rebuild(id.to_owned(), rev)));
    }

    /// [`Workspace::ask_part`] for parts a notification says changed. One
    /// whose report is on its way may be older than the change, so it is
    /// asked again once that comes, once however many notifications said
    /// so. The rest are asked in one rebuild of the project when there are
    /// several and the project is one the window loads whole ([`LOAD_WHOLE`]):
    /// one request, and one turn at the daemon's lock, per poll, however
    /// many parts a burst's publish named (#849).
    pub(super) fn ask_parts_again(&mut self, ids: Vec<String>) {
        let mut ask = Vec::new();
        for id in ids {
            if self.model.loading.contains(&id) {
                self.model.again.insert(id);
            } else {
                ask.push(id);
            }
        }
        // A project the window loads whole is rebuilt whole; a larger one
        // part by part, so nothing it doesn't hold is rebuilt for it.
        if ask.len() < 2 || self.model.listed.len() > LOAD_WHOLE {
            for id in &ask {
                self.ask_part(id);
            }
            return;
        }
        let rev = self.model_rev();
        for id in &ask {
            self.model.loading.insert(id.clone());
            self.model.asked_at.insert(id.clone(), rev.clone());
        }
        let req = Request::Rebuild {
            part: None,
            rev: rev.clone(),
        };
        self.send(req, Route::Model(model::Asked::Rebuilds(ask, rev)));
    }
}

/// What one of this sub-state's requests was for (design 541,
/// "Typed handles"): `Workspace::answer` routes its answer here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    Info,
    Parts,
    /// Who uses what (`part.uses`).
    Uses,
    /// A part's report, asked for at this revision (the draft, or the
    /// working files).
    Rebuild(String, Option<String>),
    /// These parts' reports, from one rebuild of the project at this
    /// revision (#849).
    Rebuilds(Vec<String>, Option<String>),
    /// A body's mesh, asked for at this hash.
    Mesh(BodyKey, String),
    /// Several bodies of one assembly's occurrences, each at its hash.
    Meshes(Vec<(BodyKey, String)>),
    /// Bodies' meshes at another level of detail, by hash: one part's,
    /// in one request (#876).
    Levels(Vec<String>, ryucad::mesh::Quality),
    /// A sketch's drawing, asked for at this part revision.
    Sketch(BodyKey, String),
    /// A path's or helix's drawing, asked for at this part revision.
    Path(BodyKey, String),
    /// A part's holes, at its revision.
    Holes(String, String),
    /// The chosen sweep's or loft's drawing, asked for at this part
    /// revision.
    Sweep(BodyKey, String),
    /// A chosen delete's ghost: the delete it was asked for.
    Deleted(BodyKey),
    /// The model's solids, read for the faces a feature made, at this
    /// part revision.
    Made(BodyKey, String),
    /// A sheet metal solid's table (`sheet.get`): its part and the solid
    /// asked for, at a part revision.
    SheetTable(BodyKey, String),
    /// A sheet metal solid's flat bend lines (`flat.get`), likewise.
    FlatLines(BodyKey, String),
    /// The flat view's body (`mesh.get` with `flat`), likewise.
    FlatMesh(BodyKey, String),
}

/// The part a failure says isn't in the revision a request named: the
/// daemon's `no part X` (`not_found` with only the part and the commit
/// read in its details), as a read at a revision without the part
/// answers (#1021).
pub(crate) fn absent_at(e: &Error) -> Option<&str> {
    let d = e.details.as_object()?;
    (e.code == Code::NotFound && d.len() == 2 && d.get("commit").is_some_and(Value::is_string))
        .then(|| d.get("part")?.as_str())
        .flatten()
}

impl Model {
    /// Takes the answer to one of this sub-state's requests (design
    /// 541, "Typed handles"); what it does elsewhere goes in `fx`.
    pub(super) fn answer(
        &mut self,
        why: Asked,
        answer: Result<Answer>,
        drawn: Option<Option<String>>,
        fx: &mut Effects,
    ) {
        match (why, answer) {
            (Asked::Info, Ok(a)) => {
                self.default_unit = a.result["default_unit"].as_str().unwrap_or("mm").into();
            }
            // An older daemon doesn't know it: the strip shows no path.
            (Asked::Uses, Err(_)) => {}
            (Asked::Uses, Ok(mut a)) => {
                self.placing = serde_json::from_value(a.result["uses"].take()).ok();
                self.uses_moved = true;
            }
            (Asked::Parts, Ok(a)) => {
                let listed: BTreeMap<String, Listed> = a.result["parts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| Some((p["part"].as_str()?.to_owned(), Listed::from_json(p))))
                    .collect();
                // Parts deleted while the window wasn't listening go.
                let gone: Vec<String> = self
                    .parts
                    .keys()
                    .filter(|id| !listed.contains_key(*id))
                    .cloned()
                    .collect();
                for id in gone {
                    self.remove_part(&id);
                }
                // So does one that waits to open, unless it is so new that
                // its own report is on its way.
                let waits = self.opening.clone();
                if let Some(id) =
                    waits.filter(|o| !listed.contains_key(o) && !self.loading.contains(o))
                {
                    self.remove_part(&id);
                }
                self.model_parts = a.result["model"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_str().map(str::to_owned))
                    .collect();
                // A project of a few parts loads whole; a larger one, what
                // the window shows, and the rest as its tree asks.
                let whole = listed.len() <= LOAD_WHOLE;
                let shown: Vec<String> = self.shown().iter().map(|s| s.to_string()).collect();
                for (id, l) in &listed {
                    match &l.error {
                        Some(e) => {
                            self.apply_part(
                                &json!({"part": id, "revision": l.revision, "error": e}),
                            );
                        }
                        // One loaded at the listed revision is current
                        // (#849: a burst's part lists asked every part).
                        None if self.parts.get(id).is_some_and(|p| p.revision == l.revision) => {
                            // What it lacks went unanswered with the last
                            // daemon: nothing else asks for it (#2281).
                            if self.lost_answers {
                                fx.then(Then::FetchLacking(id.clone()));
                            }
                        }
                        None if whole
                            || shown.contains(id)
                            || self.opening.as_ref() == Some(id)
                            || self.parts.contains_key(id) =>
                        {
                            fx.then(Then::AskPart(id.clone()));
                        }
                        None => {}
                    }
                }
                self.lost_answers = false;
                self.listed = listed;
                self.uses_moved = true;
                self.generation += 1;
            }
            // One rebuild of the project for several parts: each part's
            // report taken as its own rebuild's would be.
            (Asked::Rebuilds(ids, rev), r) => {
                let all = match &r {
                    Ok(a) => Some(a.result["parts"].clone()),
                    Err(e) if e.code == Code::RebuildFailed => Some(e.details["parts"].clone()),
                    Err(_) => None,
                };
                for id in ids {
                    let one = match (&all, &r) {
                        (Some(parts), _) => {
                            let found = (parts.as_array().into_iter().flatten())
                                .find(|p| p["part"] == id.as_str());
                            let Some(report) = found else {
                                // Gone from the project: `model.changed`
                                // says so.
                                self.loading.remove(&id);
                                self.asked_at.remove(&id);
                                self.again.remove(&id);
                                continue;
                            };
                            Ok(Answer::json(json!({"parts": [report]})))
                        }
                        (None, Err(e)) => Err(e.clone()),
                        (None, Ok(_)) => unreachable!("an answer has its parts"),
                    };
                    self.answer(Asked::Rebuild(id, rev.clone()), one, drawn.clone(), fx);
                }
            }
            (Asked::Rebuild(id, rev), r) => {
                // Asked at a revision the window no longer draws: its
                // answer is dropped, and the part asked for at the one it
                // draws unless that is on its way already (a part not yet
                // loaded when the revision moved isn't asked again then).
                // Always given for a rebuild's answer.
                let now = drawn.unwrap_or_default();
                if rev != now {
                    if self.asked_at.get(&id) != Some(&now) {
                        self.loading.remove(&id);
                        fx.then(Then::AskPart(id.clone()));
                    }
                    self.again.remove(&id);
                    return;
                }
                self.loading.remove(&id);
                self.asked_at.remove(&id);
                // A failed feature fails the rebuild; the report is in the details.
                let report = match r {
                    Ok(a) => a.result["parts"][0].clone(),
                    Err(e) if e.code == Code::RebuildFailed => e.details["parts"][0].clone(),
                    // Not in the revision asked for (a part added since,
                    // shown swapped, #1021): nothing there, not broken.
                    Err(e) if rev.is_some() && absent_at(&e) == Some(id.as_str()) => {
                        json!({"part": id, "features": []})
                    }
                    Err(e) => json!({"part": id, "error": e}),
                };
                fx.then(Then::PartChanged(report));
                if self.again.remove(&id) {
                    fx.then(Then::AskPart(id));
                }
            }
            // A delete chosen before this one answers too late to matter:
            // its ghosts and its failures alike are dropped.
            (Asked::Deleted(key), _) if !self.deleted.as_ref().is_some_and(|d| d.is_for(&key)) => {}
            (Asked::Deleted(key), a) => {
                let decoded = {
                    let _p = crate::core::clock::enter("decode");
                    a.map(|a| a.binary.map(|b| ryucad::mesh::decode(&b)))
                };
                match decoded {
                    Ok(Some(Ok(bodies))) => {
                        for b in bodies {
                            if self.deleted.as_mut().is_some_and(|d| d.take(&key, b)) {
                                self.generation += 1;
                            }
                        }
                    }
                    Ok(Some(Err(e))) | Err(e) => fx.fail(e),
                    Ok(None) => {
                        fx.fail(Error::new(Code::Daemon, "a mesh came without its bytes"));
                    }
                }
            }
            (Asked::Sketch(key, revision), a) => {
                self.sketch_answered(&key, &revision);
                match a {
                    Ok(a) => {
                        self.take_sketch(&key, crate::core::sketch::Drawing::from_get(&a.result));
                    }
                    Err(e) => fx.fail(e),
                }
            }
            (Asked::Path(key, revision), a) => {
                self.path_answered(&key, &revision);
                match a {
                    Ok(a) => {
                        self.take_path(&key, crate::core::datums::PathDrawing::from_get(&a.result));
                    }
                    Err(e) => fx.fail(e),
                }
            }
            // A part that doesn't rebuild has no holes to show.
            (Asked::Holes(part, revision), a) => {
                self.holes_answered(&part, &revision);
                let mut t = match a {
                    Ok(a) => crate::core::threads::HoleTable::from_list(&a.result),
                    Err(_) => crate::core::threads::HoleTable::default(),
                };
                t.revision = revision;
                self.take_holes(&part, t);
                if self.holes_again.remove(&part) {
                    fx.then(Then::FetchHoles(part));
                }
            }
            (Asked::Sweep(key, _), a) => {
                if self.made_for.as_ref() == Some(&key) {
                    match a {
                        Ok(a) => {
                            self.swept =
                                Some(crate::core::sweeps::SweepDrawing::from_get(key, &a.result));
                        }
                        Err(e) => fx.fail(e),
                    }
                    self.generation += 1;
                }
            }
            (Asked::SheetTable(key, revision), a) => {
                use crate::core::sheet::{SheetTable, Shown};
                let t = match a {
                    Ok(a) => Shown::Table(SheetTable::from_answer(&revision, &a.result)),
                    Err(e) => Shown::Failed(e),
                };
                self.sheets.take_table(key, revision, t);
                self.generation += 1;
            }
            (Asked::FlatLines(key, revision), a) => {
                let f = a.map(|a| crate::core::flat::FlatLines::from_answer(&a.result));
                if let Some(v) = self
                    .flat_view
                    .as_mut()
                    .filter(|v| (v.part.clone(), v.solid.clone()) == key && v.revision == revision)
                {
                    match &f {
                        Ok(l) => v.lines = Some(l.clone()),
                        Err(e) => {
                            // The flat no longer reads: draw the folded
                            // body again, not the last revision's flat.
                            v.lines = None;
                            v.error = Some(e.clone());
                            self.show_flat(None);
                        }
                    }
                }
                self.sheets.take_flat(key, revision, f);
                fx.then(Then::TurnToFlat);
                self.generation += 1;
            }
            (Asked::FlatMesh(key, revision), a) => {
                let wanted = self.flat_view.as_ref().is_some_and(|v| {
                    (v.part.clone(), v.solid.clone()) == key && v.revision == revision
                });
                if !wanted {
                    return;
                }
                let decoded = {
                    let _p = crate::core::clock::enter("decode");
                    a.map(|a| a.binary.map(|b| ryucad::mesh::decode(&b)))
                };
                match decoded {
                    Ok(Some(Ok(mut bodies))) if bodies.len() == 1 => {
                        let body = bodies.remove(0);
                        // The solid it is, named now the daemon has chosen it.
                        let solid = (key.0.clone(), body.feature.clone());
                        if let Some(v) = &mut self.flat_view {
                            v.solid.clone_from(&body.feature);
                        }
                        self.show_flat(Some((solid, body)));
                        fx.then(Then::TurnToFlat);
                    }
                    Ok(Some(Err(e))) | Err(e) => {
                        // Refused (an edit left the solid unfolding no
                        // more): the folded body is drawn again, and the
                        // view keeps the refusal, not the stale flat.
                        if let Some(v) = &mut self.flat_view {
                            v.lines = None;
                            v.error = Some(e.clone());
                        }
                        self.show_flat(None);
                        fx.fail(e);
                    }
                    Ok(_) => {
                        self.show_flat(None);
                        fx.fail(Error::new(Code::Daemon, "a flat came without its body"));
                    }
                }
            }
            (Asked::Made(key, revision), a) => {
                if self.made_for.as_ref() == Some(&key) {
                    match a {
                        Ok(a) => self.made = Some(Made::from_inspect(&key, &revision, &a.result)),
                        Err(e) => fx.fail(e),
                    }
                    self.generation += 1;
                }
            }
            (Asked::Levels(hashes, level), a) => {
                let decoded = {
                    let _p = crate::core::clock::enter("decode");
                    a.map(|a| a.binary.map(|b| ryucad::mesh::decode(&b)))
                };
                let bodies = match decoded {
                    Ok(Some(Ok(bodies))) => bodies,
                    Err(e) if e.code == Code::Cancelled => {
                        fx.then(Then::LevelsCancelled(e));
                        Vec::new()
                    }
                    Ok(Some(Err(e))) | Err(e) => {
                        fx.fail(e);
                        Vec::new()
                    }
                    Ok(None) => Vec::new(),
                };
                let mut taken = std::collections::BTreeSet::new();
                for b in bodies {
                    if hashes.contains(&b.hash) {
                        let hash = b.hash.clone();
                        if self.take_level(b, level) {
                            taken.insert(hash);
                        }
                    }
                }
                // What never came may be asked again.
                for hash in hashes.into_iter().filter(|h| !taken.contains(h)) {
                    self.levels_asked.remove(&(hash, level));
                }
            }
            (Asked::Mesh(key, hash), a) => {
                self.answered_meshes(vec![(key, hash)], a, fx);
            }
            (Asked::Meshes(asked), a) => self.answered_meshes(asked, a, fx),
            (_, Err(e)) => fx.fail(e),
        }
    }
}

impl Model {
    /// Takes the meshes a `mesh.get` for `asked` (bodies of one part) brought.
    fn answered_meshes(
        &mut self,
        asked: Vec<(BodyKey, String)>,
        a: Result<Answer>,
        fx: &mut Effects,
    ) {
        for (key, hash) in &asked {
            self.answered(key, hash);
        }
        let Some(part) = asked.first().map(|(k, _)| k.0.clone()) else {
            return;
        };
        let decoded = {
            let _p = crate::core::clock::enter("decode");
            a.map(|a| a.binary.map(|b| ryucad::mesh::decode(&b)))
        };
        match decoded {
            Ok(Some(Ok(bodies))) => {
                for (key, _) in &asked {
                    self.mesh_retries.remove(key);
                }
                // A body that couldn't be meshed draws nothing: said
                // once an answer, however many there are.
                let mut unmeshed: Vec<Error> = Vec::new();
                for b in bodies {
                    let failed = b.mesh.as_ref().err().map(|e| {
                        serde_json::from_value(e.clone())
                            .unwrap_or_else(|_| Error::new(Code::MeshFailed, "a body has no mesh"))
                    });
                    // One the session couldn't give at all has no hash.
                    let unmade = b.hash.is_empty();
                    if self.take_mesh(&part, b) || unmade {
                        unmeshed.extend(failed);
                    }
                }
                let more = unmeshed.len().saturating_sub(1);
                if let Some(mut e) = unmeshed.into_iter().next() {
                    if more > 0 {
                        e.message += &format!(" (and {more} more in {part})");
                    }
                    fx.fail(e);
                }
            }
            // Cancelled: none is asked for again until the person does
            // (#2574).
            Err(e) if e.code == Code::Cancelled => {
                self.leave_out(asked.into_iter().map(|(_, h)| h));
                fx.then(Then::MeshesCancelled(part, e));
            }
            // A batch that failed is asked again a body at a time: one
            // body the daemon refuses fails alone (#1661).
            Err(_) if asked.len() > 1 => fx.then(Then::FetchAlone(asked)),
            other => {
                let e = match other {
                    Ok(Some(Err(e))) | Err(e) => e,
                    _ => Error::new(Code::Daemon, "a mesh came without its bytes"),
                };
                // Nothing else asks for it again: a failure that may pass
                // is tried again after a while, a few times, then said.
                let passing = matches!(e.code, Code::Daemon | Code::Io | Code::Internal);
                let now = Instant::now();
                let mut said = !passing;
                for (key, _) in &asked {
                    if !passing {
                        self.mesh_retries.remove(key);
                    } else if !self.retry_mesh(key, now) {
                        said = true;
                    }
                }
                if said {
                    fx.fail(e);
                }
            }
        }
    }
}

impl Model {
    /// Takes a preview solve's poses: each instance it moved, drawn there.
    pub(super) fn preview_poses(&mut self, part: &str, result: &Value) {
        let Some(instances) = result["instances"].as_object() else {
            return;
        };
        for (id, i) in instances {
            let pose = Pose::from_json(&i["pose"]);
            self.preview.insert((part.to_owned(), id.clone()), pose);
        }
        self.generation += 1;
    }
}

impl Model {
    /// What was asked for may never be answered: ask again.
    pub(super) fn on_lost(&mut self) {
        self.lost_answers = true;
        self.asked.clear();
        self.mesh_retries.clear();
        self.left_out.clear();
        self.levels_asked.clear();
        self.sketches_asked.clear();
        self.paths_asked.clear();
        self.holes_asked.clear();
        self.holes_again.clear();
    }
}
