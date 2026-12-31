//! The parameter panel and the Equations tile, a sub-state of the
//! window's workspace (design 541, "The app's workspace").

use super::*;
use crate::core::edit::{Again, Changed, closed, not_saved};

/// The parameters: the panel of the part shown and the Equations table.
#[derive(Default)]
pub struct Parameters {
    /// The parameter panel, for the part it shows (see `show_params`).
    pub params: Option<Params>,
    pub(super) params_part: Option<String>,
    /// The Equations tile's table, once it is open (see `show_equations`).
    pub equations: Option<Equations>,
    pub(super) equations_open: bool,
    /// Moves when the Equations tile's rows are read again.
    pub equations_rev: u64,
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
            self.read_params(p.to_owned(), None);
        }
    }

    pub(super) fn read_params(&mut self, part: String, refused: Option<Box<Params>>) {
        let req = Request::ParamList {
            part: Some(part.clone()),
            scope: None,
            rev: self.form_rev(),
        };
        self.send(
            req,
            Route::Parameters(parameters::Asked::Params(part, refused)),
        );
    }

    /// Shows the Equations tile's table, read the first time.
    pub fn show_equations(&mut self) {
        if !self.parameters.equations_open {
            self.parameters.equations_open = true;
            self.read_equations(Why::Shown);
        }
    }

    pub(super) fn read_equations(&mut self, why: Why<Equations>) {
        let req = Request::EquationsList {
            part: None,
            all: false,
            rev: None,
        };
        self.send(req, Route::Parameters(parameters::Asked::Equations(why)));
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
            self.read_equations(Why::Shown);
        }
    }

    /// Writes row `i` of the Equations tile as typed, where it lives.
    pub fn save_equation(&mut self, i: usize) {
        self.write_equation(Some(i));
    }

    /// Adds the Equations tile's new parameter, to the project or a part.
    pub fn add_equation(&mut self) {
        self.write_equation(None);
    }

    fn write_equation(&mut self, what: Option<usize>) {
        let Some(e) = &mut self.parameters.equations else {
            return;
        };
        let mut sent = Box::new(e.clone());
        sent.saving = Some(what);
        if sent.sending().is_some() {
            e.saving = Some(what);
            e.error = None;
            self.send_equation(sent);
        }
    }

    /// Sends what a row's Apply sent, or a refused one's again.
    pub(super) fn send_equation(&mut self, sent: Box<Equations>) {
        if let Some(req) = sent.sending() {
            let why = parameters::Asked::EquationSave(sent);
            self.send(req, Route::Parameters(why));
        }
    }

    /// Saves what was typed into the parameter panel.
    pub fn save_params(&mut self) {
        let Some(p) = &mut self.parameters.params else {
            return;
        };
        p.saving = true;
        p.error = None;
        let sent = Box::new(p.clone());
        self.send_params(sent);
    }

    pub(super) fn send_params(&mut self, sent: Box<Params>) {
        let why = parameters::Asked::ParamSave;
        self.send(sent.request(), Route::Parameters(why(sent)));
    }
}

/// What one of this sub-state's requests was for (design 541,
/// "Typed handles"): `Workspace::answer` routes its answer here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    /// A part's parameters for the panel, and what Apply sent if that
    /// conflicted. Laid over the panel as it is when the answer comes, so
    /// what was typed meanwhile stays.
    Params(String, Option<Box<Params>>),
    /// A save of the panel, as it was when it was applied.
    ParamSave(Box<Params>),
    /// The Equations tile's table (`equations.list`), and why. Read again
    /// over the table as it is when the answer comes, never as it was when
    /// it was asked for: what was typed meanwhile stays.
    Equations(Why<Equations>),
    /// A row of the Equations tile written, or a new parameter: the table
    /// as it was then, its `saving` saying which.
    EquationSave(Box<Equations>),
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
            (Asked::Params(part, refused), Ok(a)) => {
                let again = refused.map(|sent| sent.again(&a.result, unit));
                if self.params_part.as_deref() == Some(part.as_str()) {
                    let now = self.params.as_ref().filter(|p| p.part == part);
                    let mut p = match now {
                        Some(now) => now.reloaded(&a.result, unit),
                        None => Params::from_list(&a.result, unit),
                    };
                    match &again {
                        Some(Again::Send(_)) => p.saving = true,
                        Some(Again::Changed(clash)) => {
                            Changed::list(&mut p.changed, clash);
                            if clash.is_empty() {
                                p.error = Some(not_saved(&part));
                            }
                        }
                        Some(Again::Done) | None => {}
                    }
                    self.params = Some(p);
                } else if let Some(Again::Changed(_)) = again {
                    fx.fail(closed(&format!("{part}'s parameters")));
                }
                if let Some(Again::Send(sent)) = again {
                    fx.then(Then::SendParams(sent));
                }
            }
            (Asked::Params(part, Some(_)), Err(e)) => match self.open(&part) {
                Some(p) => {
                    p.saving = false;
                    p.error = Some(e);
                }
                None => fx.fail(e),
            },
            // `param.set` answers with the parameters as they are now.
            (Asked::ParamSave(sent), Ok(a)) => {
                if let Some(p) = self.open(&sent.part) {
                    *p = p.saved(&sent, &a.result, unit);
                }
            }
            (Asked::ParamSave(sent), Err(e)) => {
                if e.code == Code::Conflict {
                    // Read it again; still saving until it is known whether
                    // what was applied can go.
                    fx.then(Then::ReadParams(sent.part.clone(), Some(sent)));
                } else if let Some(p) = self.open(&sent.part) {
                    p.saving = false;
                    p.error = Some(e);
                } else {
                    fx.fail(e);
                }
            }
            (Asked::Equations(why), Ok(a)) => {
                self.equations_rev += 1;
                let Some(now) = &self.equations else {
                    self.equations = Some(Equations::from_list(&a.result, unit));
                    return;
                };
                self.equations = Some(match why {
                    // It may already have what is being written, which was
                    // typed over since: the write's own reading settles it.
                    Why::Shown if now.saving.is_some() => return,
                    Why::Shown => now.reloaded(&a.result, unit),
                    Why::Saved(sent) => {
                        let at = sent.saved_at.clone().unwrap_or_default();
                        now.saved(&sent, &at, &a.result, unit)
                    }
                    Why::Refused(sent) => {
                        let mut e = now.reloaded(&a.result, unit);
                        match sent.again(&a.result, unit) {
                            // The same row, wherever it is now.
                            Again::Send(sent) => {
                                e.saving = sent.saving;
                                fx.then(Then::SendEquation(sent));
                            }
                            Again::Done => e.saving = None,
                            Again::Changed(clash) => {
                                e.saving = None;
                                Changed::list(&mut e.changed, &clash);
                                if clash.is_empty() {
                                    let what = sent.writing().map(|w| w.label());
                                    e.error = Some(not_saved(&what.unwrap_or_default()));
                                }
                            }
                        }
                        e
                    }
                });
            }
            (Asked::Equations(_), Err(e)) => {
                self.equations_rev += 1;
                let mut table = self.equations.take().unwrap_or_default();
                table.saving = None;
                table.error = Some(e);
                self.equations = Some(table);
            }
            (Asked::EquationSave(mut sent), Ok(a)) => {
                // Read back as the files now have it.
                sent.saved_at = a.result["revision"].as_str().map(str::to_owned);
                fx.then(Then::ReadEquations(Why::Saved(sent)));
            }
            (Asked::EquationSave(sent), Err(err)) => {
                // Read it again; still saving until it is known whether
                // what was applied can go.
                if err.code == Code::Conflict {
                    fx.then(Then::ReadEquations(Why::Refused(sent)));
                } else if let Some(e) = &mut self.equations {
                    e.saving = None;
                    e.error = Some(err);
                    fx.then(Then::ReadEquations(Why::Shown));
                }
            }
            (_, Err(e)) => fx.fail(e),
        }
    }
}

impl Parameters {
    /// The panel, if it shows `part`'s.
    fn open(&mut self, part: &str) -> Option<&mut Params> {
        self.params.as_mut().filter(|p| p.part == part)
    }

    pub(super) fn on_lost(&mut self) {
        if let Some(p) = &mut self.params {
            p.saving = false;
        }
        if let Some(e) = &mut self.equations {
            e.saving = None;
        }
    }
}
