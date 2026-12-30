//! The parameter panel and the Equations tile, a sub-state of the
//! window's workspace (design 541, "The app's workspace").

use super::*;
use crate::core::edit::not_saved;
use crate::core::equations::Written;

/// The parameters: the panel of the part shown and the Equations table.
#[derive(Default)]
pub struct Parameters {
    /// The parameter panel, for the part it shows (see `show_params`).
    pub params: Option<Params>,
    pub(super) params_part: Option<String>,
    /// The Equations tile's table, once it is open (see `show_equations`).
    pub equations: Option<Equations>,
    pub(super) equations_open: bool,
}

impl Workspace {
    /// Shows `part`'s parameters in the panel, read if they aren't yet.
    pub fn show_params(&mut self, part: Option<&str>) {
        if self.parameters.params_part.as_deref() == part {
            return;
        }
        self.parameters.params_part = part.map(str::to_owned);
        self.parameters.params = None;
        if let Some(p) = part {
            self.read_params(p.to_owned(), false);
        }
    }

    pub(super) fn read_params(&mut self, part: String, conflicted: bool) {
        let req = Request::ParamList {
            part: Some(part.clone()),
            scope: None,
            rev: self.form_rev(),
        };
        self.send(
            req,
            Route::Parameters(parameters::Asked::Params(part, conflicted)),
        );
    }

    /// Shows the Equations tile's table, read the first time.
    pub fn show_equations(&mut self) {
        if !self.parameters.equations_open {
            self.parameters.equations_open = true;
            self.read_equations(None);
        }
    }

    pub(super) fn read_equations(&mut self, refused: Option<Written>) {
        let req = Request::EquationsList {
            part: None,
            all: false,
            rev: None,
        };
        self.send(
            req,
            Route::Parameters(parameters::Asked::Equations(refused)),
        );
    }

    /// Reads the table again if it is open and nothing is being written,
    /// keeping its filter and what was typed.
    pub(super) fn reload_equations(&mut self) {
        if !self.parameters.equations_open {
            return;
        }
        if !self
            .parameters
            .equations
            .as_ref()
            .is_some_and(|e| e.saving.is_some())
        {
            self.read_equations(None);
        }
    }

    /// Writes row `i` of the Equations tile as typed, where it lives.
    pub fn save_equation(&mut self, i: usize) {
        let Some(e) = &mut self.parameters.equations else {
            return;
        };
        let Some(req) = e.request(i) else { return };
        e.saving = Some(Some(i));
        e.error = None;
        self.send(req, Route::Parameters(parameters::Asked::EquationSave));
    }

    /// Writes what a conflict refused again, wherever its row is now.
    pub(super) fn save_equation_again(&mut self, what: &Written) {
        let row = match (what, &self.parameters.equations) {
            (Written::New(_), _) => return self.add_equation(),
            (Written::Row(place), Some(e)) => e.rows.iter().position(|r| r.place == *place),
            (_, None) => None,
        };
        if let Some(i) = row {
            self.save_equation(i);
        }
    }

    /// Adds the Equations tile's new parameter, to the project or a part.
    pub fn add_equation(&mut self) {
        let Some(e) = &mut self.parameters.equations else {
            return;
        };
        let Some(req) = e.add_request() else { return };
        e.saving = Some(None);
        e.error = None;
        self.send(req, Route::Parameters(parameters::Asked::EquationSave));
    }

    /// Saves what was typed into the parameter panel.
    pub fn save_params(&mut self) {
        let Some(p) = &mut self.parameters.params else {
            return;
        };
        p.saving = true;
        p.error = None;
        let req = p.request();
        self.send(req, Route::Parameters(parameters::Asked::ParamSave));
    }
}

/// What one of this sub-state's requests was for (design 541,
/// "Typed handles"): `Workspace::answer` routes its answer here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    /// A part's parameters for the panel, and whether a save of the
    /// panel conflicted. Laid over the panel as it is when the answer
    /// comes, so what was typed meanwhile stays.
    Params(String, bool),
    ParamSave,
    /// The Equations tile's table (`equations.list`), and the write that
    /// conflicted, if one did. Read again over the table as it is when the
    /// answer comes, never as it was when it was asked for: what was
    /// typed meanwhile stays.
    Equations(Option<Written>),
    /// A row of the Equations tile written.
    EquationSave,
}

impl Parameters {
    /// Takes the answer to one of this sub-state's requests (design
    /// 541, "Typed handles"); what it does elsewhere goes in `fx`.
    pub(super) fn answer(
        &mut self,
        why: Asked,
        answer: Result<Answer>,
        unit: &str,
        fx: &mut Effects,
    ) {
        match (why, answer) {
            (Asked::Params(part, conflicted), Ok(a)) => {
                if self.params_part.as_deref() != Some(part.as_str()) {
                    return;
                }
                let Some(now) = self.params.as_ref().filter(|p| p.part == part) else {
                    self.params = Some(Params::from_list(&a.result, unit));
                    return;
                };
                let mut p = now.reloaded(&a.result, unit);
                if conflicted && p.dirty() && p.changed.is_empty() {
                    if p.revision != now.revision {
                        fx.then(Then::SaveParams);
                    } else {
                        p.error = Some(not_saved(&part));
                    }
                }
                self.params = Some(p);
            }
            (Asked::Params(_, true), Err(e)) => {
                if let Some(p) = &mut self.params {
                    p.saving = false;
                    p.error = Some(e);
                }
            }
            (Asked::ParamSave, Ok(_)) => {
                if let Some(p) = &mut self.params {
                    // What was written reads back as written.
                    for r in &mut p.params {
                        r.field.read = r.field.text.trim().to_owned();
                    }
                    p.new_name.clear();
                    p.new_value.clear();
                    let part = p.part.clone();
                    fx.then(Then::ReadParams(part, false));
                }
            }
            (Asked::Equations(refused), Ok(a)) => {
                let Some(now) = &self.equations else {
                    self.equations = Some(Equations::from_list(&a.result, unit));
                    return;
                };
                let mut e = now.reloaded(&a.result, unit);
                if let Some(what) = refused {
                    e.saving = None;
                    if e.waits(&what) {
                        // Nobody changed what it writes: written again, at
                        // the revision just read.
                        if e.revision(what.part()) != now.revision(what.part()) {
                            fx.then(Then::SaveEquation(what));
                        } else {
                            e.error = Some(not_saved(&what.label()));
                        }
                    }
                }
                self.equations = Some(e);
            }
            (Asked::Equations(_), Err(e)) => {
                let mut table = self.equations.take().unwrap_or_default();
                table.saving = None;
                table.error = Some(e);
                self.equations = Some(table);
            }
            (Asked::EquationSave, Ok(_)) => {
                if let Some(e) = &mut self.equations {
                    // What was written reads back as written.
                    match e.saving.take() {
                        Some(Some(i)) => {
                            if let Some(r) = e.rows.get_mut(i) {
                                r.field.read = r.field.text.trim().to_owned();
                            }
                        }
                        Some(None) => {
                            e.new_name.clear();
                            e.new_value.clear();
                        }
                        None => {}
                    }
                    fx.then(Then::ReadEquations(None));
                }
            }
            (Asked::EquationSave, Err(err)) => {
                if let Some(e) = &mut self.equations {
                    // Read it again; still saving until it is known
                    // whether what was typed can go.
                    if err.code == Code::Conflict
                        && let Some(what) = e.writing()
                    {
                        fx.then(Then::ReadEquations(Some(what)));
                    } else {
                        e.saving = None;
                        e.error = Some(err);
                    }
                }
            }
            (Asked::ParamSave, Err(e)) => {
                if let Some(p) = &mut self.params {
                    if e.code == Code::Conflict {
                        // Read it again; still saving until it is known
                        // whether what was typed can go.
                        let part = p.part.clone();
                        fx.then(Then::ReadParams(part, true));
                    } else {
                        p.saving = false;
                        p.error = Some(e);
                    }
                }
            }
            (_, Err(e)) => fx.fail(e),
        }
    }
}

impl Parameters {
    pub(super) fn on_lost(&mut self) {
        if let Some(p) = &mut self.params {
            p.saving = false;
        }
        if let Some(e) = &mut self.equations {
            e.saving = None;
        }
    }
}
