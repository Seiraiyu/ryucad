//! The property panel's forms, a sub-state of the window's workspace
//! (design 541, "The app's workspace"): the chosen feature's form, a
//! dimension's, an insert's preview, and each one's save and conflict.

use super::*;
use crate::core::edit::{Again, not_saved};

/// The forms: what they hold, the requests they send (the `impl
/// Workspace` below) and their answers (`Forms::answer`).
#[derive(Default)]
pub struct Forms {
    /// The property panel's form, for the feature chosen in the tree.
    pub form: Option<Form>,
    /// The property panel's form for a dimension chosen by its label;
    /// shown instead of `form`.
    pub dimension: Option<DimForm>,
    /// What the property panel was last asked to show, a feature or a
    /// dimension: only its answer opens a form.
    pub(super) form_for: Option<(String, String)>,
    pub(super) dimension_for: Option<(String, String, String)>,
    /// What moving the insert form's chosen pin changes, once asked.
    pub insert_preview: Option<crate::core::inserts::Preview>,
}

impl Workspace {
    /// Converts import `feature` of `part` to a healed solid, or with
    /// `reference` back to a reference (`import.convert`): one logged,
    /// undoable change, a long request the status line shows. A body
    /// healing refuses is the part's rebuild's to report.
    pub fn convert_import(&mut self, part: &str, feature: &str, reference: bool) {
        let req = Request::ImportConvert {
            part: part.to_owned(),
            feature: Some(feature.to_owned()),
            reference,
            expected_revision: self.model.parts.get(part).map(|p| p.revision.clone()),
        };
        self.send(
            req,
            Route::Forms(forms::Asked::ImportConvert(
                part.to_owned(),
                feature.to_owned(),
            )),
        );
    }

    pub fn open_form(&mut self, feature: Option<(String, String)>) {
        self.forms.form = None;
        self.forms.dimension = None;
        self.forms.dimension_for = None;
        self.forms.form_for.clone_from(&feature);
        if let Some((part, id)) = feature {
            self.read_form(part, id, None);
        }
    }

    pub(super) fn read_form(&mut self, part: String, id: String, refused: Option<Box<Form>>) {
        let req = Request::FeatureShow {
            part: part.clone(),
            id: id.clone(),
            rev: self.form_rev(),
        };
        self.send(req, Route::Forms(forms::Asked::Form(part, id, refused)));
    }

    /// Opens the form for a sketch's dimension (or closes it, with
    /// `None`); the feature's form closes.
    pub fn open_dimension(&mut self, dimension: Option<(String, String, String)>) {
        self.forms.dimension = None;
        self.forms.dimension_for.clone_from(&dimension);
        if let Some((part, sketch, constraint)) = dimension {
            self.forms.form = None;
            self.forms.form_for = None;
            self.read_dimension(part, sketch, constraint, DimWhy::Shown);
        }
    }

    pub(super) fn read_dimension(
        &mut self,
        part: String,
        sketch: String,
        constraint: String,
        why: DimWhy,
    ) {
        let req = Request::SketchGet {
            part: part.clone(),
            sketch: sketch.clone(),
            quality: None,
            rev: self.form_rev(),
        };
        self.send(
            req,
            Route::Forms(forms::Asked::Dim(part, sketch, constraint, why)),
        );
    }

    /// Saves the value typed into the dimension's form.
    pub fn save_dimension(&mut self) {
        let Some(f) = &mut self.forms.dimension else {
            return;
        };
        f.saving = true;
        f.error = None;
        let sent = Box::new(f.clone());
        self.send_dimension(sent);
    }

    pub(super) fn send_dimension(&mut self, sent: Box<DimForm>) {
        self.send(sent.request(), Route::Forms(forms::Asked::DimSave(sent)));
    }

    /// Saves what was typed into the form.
    /// While an insert's form has a pin chosen other than the one read,
    /// asks once what moving it there changes (`insert.update`'s dry run;
    /// its `expected_revision` is the project's, so none is sent).
    pub fn preview_insert(&mut self) {
        let chosen = self.forms.form.as_ref().and_then(|f| {
            let r = f.rev.as_ref().filter(|r| f.ty == "insert" && r.dirty())?;
            let to = match r.chosen.as_str() {
                "working" => "working".to_owned(),
                l => format!("label:{l}"),
            };
            Some((f.part.clone(), f.feature.clone(), to))
        });
        let Some(key) = chosen else {
            self.forms.insert_preview = None;
            return;
        };
        if self
            .forms
            .insert_preview
            .as_ref()
            .is_some_and(|p| p.key == key)
        {
            return;
        }
        self.forms.insert_preview = Some(crate::core::inserts::Preview::asked(key.clone()));
        let req = Request::InsertUpdate {
            part: key.0.clone(),
            feature: key.1.clone(),
            to: Some(key.2.clone()),
            dry_run: true,
            expected_revision: None,
        };
        self.send(req, Route::Forms(forms::Asked::InsertPreview(key)));
    }

    pub fn save_form(&mut self) {
        let Some(form) = &mut self.forms.form else {
            return;
        };
        form.error = None;
        let sent = Box::new(form.clone());
        self.send_form(sent);
    }

    /// Sends what Apply sent, or a refused save's again; it is kept beside
    /// the request, since the form may be typed in before the answer.
    pub(super) fn send_form(&mut self, sent: Box<Form>) {
        let (part, id) = (sent.part.clone(), sent.feature.clone());
        match sent.request() {
            Err(e) => {
                if let Some(f) = self.forms.open(&part, &id) {
                    f.saving = false;
                    f.error = Some(e);
                }
            }
            Ok(req) => {
                if let Some(f) = self.forms.open(&part, &id) {
                    f.saving = true;
                }
                self.send(req, Route::Forms(forms::Asked::Save(sent)));
            }
        }
    }
}

/// Why a dimension is read, with what Apply sent of it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DimWhy {
    /// To show it, or follow the files.
    Shown,
    /// A conflict refused it.
    Refused(Box<DimForm>),
    /// It was saved, at this form's revision.
    Saved(Box<DimForm>),
}

/// What one of this sub-state's requests was for (design 541,
/// "Typed handles"): `Workspace::answer` routes its answer here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    /// A feature read for the form: its part and ID, and what Apply sent
    /// if that conflicted. Laid over the form as it is when the answer
    /// comes, so what was typed meanwhile stays.
    Form(String, String, Option<Box<Form>>),
    /// A save of the form, as it was when it was applied.
    Save(Box<Form>),
    /// A sketch read for a dimension's form: its part, sketch and
    /// constraint, and why.
    Dim(String, String, String, DimWhy),
    DimSave(Box<DimForm>),
    /// A foreign instance's form's labels (`deps.parts`), for this
    /// assembly and instance.
    FormLabels(String, String),
    /// An insert update's dry run for the form: part, insert and `to`.
    InsertPreview((String, String, String)),
    /// An import's mode set (`import.convert`): its part and feature.
    ImportConvert(String, String),
}

impl Forms {
    /// Takes the answer to one of this sub-state's requests (design
    /// 541, "Typed handles"); what it does elsewhere goes in `fx`.
    pub(super) fn answer(
        &mut self,
        why: Asked,
        answer: Result<Answer>,
        model: &Model,
        states: &crate::core::pdm::States,
        fx: &mut Effects,
    ) {
        match (why, answer) {
            (Asked::InsertPreview(key), a) => {
                if let Some(p) = self.insert_preview.as_mut().filter(|p| p.key == key) {
                    p.answer = Some(a.map(|a| crate::core::inserts::Moved::from_answer(&a.result)));
                }
            }
            // The rebuild follows as `model.changed`; an open form on the
            // import is read again, its mode with it.
            (Asked::ImportConvert(part, feature), a) => match a {
                Ok(_) => {
                    let key = (part, feature);
                    if self.form_for.as_ref() == Some(&key) {
                        fx.then(Then::OpenForm(key));
                    }
                }
                Err(e) => fx.fail(e),
            },
            (Asked::Form(part, id, refused), Ok(a)) => {
                let again = refused.map(|sent| sent.again(&a.result));
                // Only the form last asked for opens (a dimension may have
                // been chosen since); a reload after a conflict only if
                // that form is still open.
                let asked = self.form_for.as_ref() == Some(&(part.clone(), id.clone()));
                let open = self
                    .form
                    .as_ref()
                    .filter(|f| f.part == part && f.feature == id);
                if asked && (open.is_some() || again.is_none()) {
                    let mut form = match open {
                        Some(now) => now.reloaded(&a.result),
                        None => Form::from_show_in(&part, &a.result, model.unit()),
                    };
                    match &again {
                        Some(Again::Send(_)) => form.saving = true,
                        Some(Again::Changed(clash)) => {
                            for c in clash {
                                if !form.changed.iter().any(|f| f.name == c.name) {
                                    form.changed.push(c.clone());
                                }
                            }
                            if clash.is_empty() {
                                form.error = Some(not_saved(&id));
                            }
                        }
                        Some(Again::Done) | None => {}
                    }
                    if let Some(p) = model.parts.get(&part) {
                        // A reference import's solid is never offered to
                        // act on (design 364).
                        form.offer(&p.modellable());
                    }
                    // An instance may take its part's latest release; another
                    // project's, any of its dependency's official labels.
                    let placed = a.result["part"].as_str().unwrap_or_default();
                    if let Some(project) = form.foreign.clone() {
                        let name = model.marks.name(&project);
                        let req = Request::DepsParts {
                            name,
                            part: Some(placed.to_owned()),
                        };
                        let why =
                            Route::Forms(Asked::FormLabels(part.clone(), form.feature.clone()));
                        fx.send(req, why);
                    } else if let Some(l) =
                        states.by_part.get(placed).and_then(|s| s["label"].as_str())
                    {
                        form.offer_revs(&[l.to_owned()]);
                    }
                    // An insert of this project's part may take any of its
                    // official labels (design 521): every one, read now.
                    if form.ty == "insert" && form.foreign.is_none() {
                        let req = Request::ReleaseList {
                            part: Some(placed.to_owned()),
                        };
                        fx.send(
                            req,
                            Route::Forms(Asked::FormLabels(part.clone(), form.feature.clone())),
                        );
                    }
                    self.form = Some(form);
                } else if let Some(Again::Changed(_)) = again {
                    // Another form is shown by now: said, not lost unsaid.
                    fx.fail(closed(&id));
                }
                if let Some(Again::Send(sent)) = again {
                    fx.then(Then::SendForm(sent));
                }
            }
            // The feature may be gone: what was typed for it stays.
            (Asked::Form(part, id, Some(_)), Err(e)) => match self.open(&part, &id) {
                Some(f) => {
                    f.saving = false;
                    f.error = Some(e);
                }
                None => fx.fail(e),
            },
            (Asked::FormLabels(part, id), Ok(a)) => {
                if let Some(f) = self
                    .form
                    .as_mut()
                    .filter(|f| f.part == part && f.feature == id)
                {
                    // An insert's from `release.list`, an instance's of
                    // another project from `deps.parts`.
                    let of = f.of.clone().unwrap_or_default();
                    let labels = crate::core::inserts::official_labels(&a.result, &of);
                    f.offer_revs(&labels);
                }
            }
            // Not fetched: the label stays as read; the Dependencies tab says why.
            (Asked::FormLabels(..), Err(_)) => {}
            (Asked::Dim(part, sketch, constraint, why), Ok(a)) => {
                let again = match &why {
                    DimWhy::Refused(sent) => sent.again(&a.result),
                    _ => None,
                };
                let refused = matches!(why, DimWhy::Refused(_));
                // Only the dimension last asked for opens, as for features.
                let key = (part.clone(), sketch.clone(), constraint.clone());
                let shown = self.dimension_for.as_ref() == Some(&key);
                match (shown, &mut self.dimension) {
                    (true, Some(now)) => {
                        let read = match &why {
                            DimWhy::Saved(sent) => now.saved(sent, &a.result),
                            _ => now.reloaded(&a.result),
                        };
                        if let Some(mut f) = read {
                            match &again {
                                Some(Again::Send(_)) => f.saving = true,
                                Some(Again::Changed(clash)) => {
                                    if f.changed.is_none() {
                                        f.changed = clash.first().cloned();
                                    }
                                    if clash.is_empty() {
                                        f.error = Some(not_saved(&constraint));
                                    }
                                }
                                Some(Again::Done) | None => {}
                            }
                            self.dimension = Some(f);
                        } else if now.dirty() {
                            // It is gone: what was typed for it stays.
                            now.saving = false;
                            now.error = Some(gone(&constraint, &sketch));
                        } else {
                            self.dimension = None;
                        }
                    }
                    (true, None) if !refused => {
                        self.dimension = DimForm::from_get(&part, &sketch, &constraint, &a.result);
                    }
                    // Another form is shown by now: said, not lost unsaid.
                    _ if refused => match &again {
                        Some(Again::Changed(_)) => fx.fail(closed(&constraint)),
                        None => fx.fail(gone(&constraint, &sketch)),
                        Some(_) => {}
                    },
                    _ => {}
                }
                if let Some(Again::Send(sent)) = again {
                    fx.then(Then::SendDimension(sent));
                }
            }
            (Asked::Dim(part, sketch, constraint, DimWhy::Refused(_)), Err(e)) => {
                match self.open_dimension(&part, &sketch, &constraint) {
                    Some(f) => {
                        f.saving = false;
                        f.error = Some(e);
                    }
                    None => fx.fail(e),
                }
            }
            (Asked::DimSave(mut sent), Ok(a)) => {
                // Read it back as the files now have it.
                let (p, s, c) = (
                    sent.part.clone(),
                    sent.sketch.clone(),
                    sent.constraint.clone(),
                );
                if self.open_dimension(&p, &s, &c).is_some() {
                    sent.revision = a.result["revision"].as_str().unwrap_or("").to_owned();
                    fx.then(Then::ReadDimension(p, s, c, DimWhy::Saved(sent)));
                }
            }
            (Asked::DimSave(sent), Err(e)) => {
                let (p, s, c) = (
                    sent.part.clone(),
                    sent.sketch.clone(),
                    sent.constraint.clone(),
                );
                if e.code == Code::Conflict {
                    // Read it again; still saving until it is known whether
                    // what was applied can go.
                    fx.then(Then::ReadDimension(p, s, c, DimWhy::Refused(sent)));
                } else if let Some(f) = self.open_dimension(&p, &s, &c) {
                    f.saving = false;
                    f.error = Some(e);
                } else {
                    fx.fail(e);
                }
            }
            (Asked::Save(sent), Ok(a)) => {
                if let Some(f) = self.open(&sent.part, &sent.feature) {
                    let mut v = a.result["feature"].clone();
                    v["revision"] = a.result["revision"].clone();
                    *f = f.saved(&sent, &v);
                }
            }
            (Asked::Save(sent), Err(e)) => {
                // A feature that would change a reference import: the
                // card offers Convert to solid, beside the form's own.
                if e.code == Code::ReferenceBody {
                    fx.fail(e.clone());
                }
                let (part, id) = (sent.part.clone(), sent.feature.clone());
                if e.code == Code::Conflict {
                    // Read it again; still saving until it is known whether
                    // what was applied can go.
                    fx.then(Then::ReadForm(part, id, Some(sent)));
                } else if let Some(f) = self.open(&part, &id) {
                    f.saving = false;
                    f.refuse(e);
                } else if e.code != Code::ReferenceBody {
                    fx.fail(e);
                }
            }
            (_, Err(e)) => fx.fail(e),
        }
    }
}

/// A save of `what` that someone else's change refused, its form closed
/// meanwhile.
fn closed(what: &str) -> Error {
    Error::new(
        Code::Conflict,
        format!("{what} changed after you opened it, so what you applied wasn't saved"),
    )
}

fn gone(constraint: &str, sketch: &str) -> Error {
    Error::new(
        Code::NotFound,
        format!("{constraint} is gone from {sketch}, so nothing was saved"),
    )
}

impl Forms {
    /// The form, if it shows `feature` of `part`.
    fn open(&mut self, part: &str, feature: &str) -> Option<&mut Form> {
        self.form
            .as_mut()
            .filter(|f| f.part == part && f.feature == feature)
    }

    /// The dimension's form, if it shows this one.
    fn open_dimension(
        &mut self,
        part: &str,
        sketch: &str,
        constraint: &str,
    ) -> Option<&mut DimForm> {
        self.dimension
            .as_mut()
            .filter(|f| f.part == part && f.sketch == sketch && f.constraint == constraint)
    }

    /// Saves that went unanswered can be tried again.
    pub(super) fn on_lost(&mut self) {
        if let Some(f) = &mut self.form {
            f.saving = false;
        }
        if let Some(f) = &mut self.dimension {
            f.saving = false;
        }
    }
}
