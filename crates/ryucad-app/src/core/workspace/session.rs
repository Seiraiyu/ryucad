//! The window's place in the session, a sub-state of the window's
//! workspace (design 541, "The app's workspace"): its mode, the
//! participants and what this window's participant shows (visibility,
//! sections, explode, motion), settings, the doctor and the cache.

use super::*;

/// How long the project must go without a change before a change's doctor
/// report is asked (#849): twice the daemon's default
/// `daemon.publish_max_ms`, since a burst's publishes come about that far
/// apart, so a script's burst is diagnosed once, when it goes quiet.
pub const DOCTOR_QUIET: Duration = Duration::from_millis(2000);

/// This window's session state.
#[derive(Default)]
pub struct Session {
    /// The window's mode (design 374): View when it opens and whenever it
    /// connects again; Annotate and Direct edit by the person's choice.
    pub mode: crate::core::modes::Mode,
    pub people: People,
    /// The participant whose camera this window follows.
    pub following: Option<String>,
    /// Whom the session last said this window follows: its `following`
    /// is taken only when this changes, so a click not yet echoed isn't
    /// undone by an older notification (#812).
    pub(super) following_seen: Option<String>,
    /// This window's own `view.follow` requests not yet answered: while
    /// any is, the session's notifications don't move `following`, since
    /// an echo of an older request would undo a newer click (#812).
    pub(super) following_asked: u32,
    /// This window's own `xray.set` requests not yet answered: while any
    /// is, what the session says is older than the last press.
    pub(super) xray_asked: u32,
    /// This window's own `view.focus` requests not yet answered, for what
    /// is open likewise (#2403).
    pub(super) focus_asked: u32,
    /// This window's own `section.set` requests not yet answered, for the
    /// planes likewise (#2667).
    pub(super) sections_asked: u32,
    /// This window's own `selection.set` requests not yet answered: while
    /// any is, the window's participant has the selection as it was
    /// clicked, and `selection_said` what the session last said (#2667).
    pub(super) selection_asked: u32,
    pub(super) selection_said: Vec<String>,
    /// This window's own `explode.show` and `motion.show` requests not yet
    /// answered, together since showing one ends the other: while any is,
    /// a slider let go and Play or Pause pressed stay as they are (#2667).
    pub(super) moved_asked: u32,
    pub settings: Settings,
    /// The last doctor report, once asked for.
    pub doctor: Option<Value>,
    /// Bumped whenever `doctor` is set: the tree's badges come from it
    /// (#1503).
    pub doctor_rev: u64,
    /// Whether a report is on its way, and whether the project changed
    /// meanwhile, so the badges need another.
    pub(super) doctor_waiting: bool,
    pub(super) doctor_again: bool,
    /// When a report a change wants is due: [`DOCTOR_QUIET`] after the
    /// last change (#849).
    pub(super) doctor_due: Option<Instant>,
    /// What the disk cache held when last asked (`cache.stats`), for the
    /// Preferences window.
    pub cache: Option<Value>,
    /// The last answer to storing or removing the shared cache's token
    /// (`cache.login`, `cache.logout`), or its error as `{"error": …}`.
    pub cache_token: Option<Value>,
}

impl Workspace {
    pub(super) fn load_settings(&mut self) {
        let req = Request::ConfigGet {
            key: None,
            scope: None,
        };
        self.send(req, Route::Session(session::Asked::Config));
    }

    /// Changes a setting through `config.set`: a project setting against
    /// the revision it was read at. A failure lands in `errors`.
    pub fn set_config(&mut self, key: &str, value: Value) {
        let req = self.config_request(key, value);
        self.send(req, Route::Session(session::Asked::Config));
    }

    /// [`Workspace::set_config`], waiting up to `timeout` for the daemon's
    /// answer: a window about to close would otherwise go before its
    /// request reached the daemon. Whether the daemon answered; a lost
    /// or hung daemon gives up at `timeout`.
    pub fn set_config_waiting(&mut self, key: &str, value: Value, timeout: Duration) -> bool {
        let req = self.config_request(key, value);
        let ticket = self.link.send(req);
        self.link.wait_answer(ticket, timeout)
    }

    fn config_request(&self, key: &str, value: Value) -> Request {
        let project = self
            .session
            .settings
            .all
            .iter()
            .any(|s| s.key == key && s.scope == "project");
        Request::ConfigSet {
            key: key.to_owned(),
            value,
            scope: None,
            expected_revision: project.then(|| self.session.settings.project_revision.clone()),
        }
    }

    /// Diagnoses the project (`doctor`).
    pub fn diagnose(&mut self) {
        self.session.doctor_waiting = true;
        self.send(Request::Doctor {}, Route::Session(session::Asked::Doctor));
    }

    /// Asks what the disk cache holds.
    pub fn read_cache(&mut self) {
        self.send(
            Request::CacheStats {},
            Route::Session(session::Asked::Cache),
        );
    }

    /// Empties the disk cache; the answer says what it holds now.
    pub fn clear_cache(&mut self) {
        self.send(
            Request::CacheClear {},
            Route::Session(session::Asked::Cache),
        );
    }

    /// Stores the token the shared cache is sent (`cache.login`), then
    /// reads the cache's state again.
    pub fn login_cache(&mut self, token: &str) {
        let req = Request::CacheLogin {
            token: token.trim().to_owned(),
        };
        self.send(req, Route::Session(session::Asked::CacheToken));
    }

    /// Removes the stored token (`cache.logout`).
    pub fn logout_cache(&mut self) {
        self.send(
            Request::CacheLogout {},
            Route::Session(session::Asked::CacheToken),
        );
    }

    pub(super) fn rediagnose(&mut self) {
        if self.session.doctor.is_some() {
            self.diagnose_again();
        }
    }

    /// Asks for the doctor's report again after a change, once the
    /// project has gone [`DOCTOR_QUIET`] without another (#849): still
    /// coalesced, never skipped, so every burst is diagnosed at its end,
    /// and a script's writes don't wait on reports in the middle of it.
    /// [`Workspace::doctor_tick`] asks it when due.
    pub(super) fn diagnose_again(&mut self) {
        self.session.doctor_due = Some(Instant::now() + DOCTOR_QUIET);
    }

    /// Asks a change's doctor's report once it is due: one on its way at
    /// a time, another asked when it comes if wanted meanwhile.
    pub(super) fn doctor_tick(&mut self, now: Instant) {
        if self.session.doctor_due.is_some_and(|due| now >= due) {
            self.session.doctor_due = None;
            if self.session.doctor_waiting {
                self.session.doctor_again = true;
            } else {
                self.diagnose();
            }
        }
    }

    /// Whether a doctor's report a change wants is waiting for the
    /// project to go quiet (#849).
    pub fn doctor_pending(&self) -> bool {
        self.session.doctor_due.is_some()
    }

    /// How long until a pending doctor's report is due, to repaint then
    /// (#849): without a frame at that time it would never be asked.
    pub fn doctor_due(&self, now: Instant) -> Option<Duration> {
        self.session
            .doctor_due
            .map(|due| due.saturating_duration_since(now))
    }

    /// Applies repairs from the last report (`doctor.repair`); the answer
    /// brings the new report.
    pub fn repair(&mut self, repairs: Vec<String>, params: serde_json::Map<String, Value>) {
        self.session.doctor_waiting = true;
        self.send(
            Request::DoctorRepair { repairs, params },
            Route::Session(session::Asked::Doctor),
        );
    }

    /// Cuts this window with exactly `planes` (`section.set`): drawn at
    /// once, as a drag left them, and written for the session.
    pub fn set_sections(&mut self, planes: Vec<ryucad::section::Plane>) {
        let req = crate::core::section::request(&planes, &self.link.participant);
        self.view.sections.planes = planes;
        self.model.generation += 1;
        self.session.sections_asked += 1;
        self.send(req, Route::Session(session::Asked::Sections));
    }

    /// Adds the plane `plane` names (`xy`, `yz`, `zx` or a planar face's
    /// reference) to this window's.
    pub fn add_section(&mut self, plane: &str) {
        let req = crate::core::section::add(plane, &self.link.participant);
        self.session.sections_asked += 1;
        self.send(req, Route::Session(session::Asked::Sections));
    }

    /// Shows explode `explode` of the explodes' assembly in this window,
    /// `fraction` of the way (`explode.show`); with no explode, moves the
    /// one shown; `off` shows none.
    pub fn show_explode(&mut self, explode: Option<&str>, fraction: Option<f64>, off: bool) {
        let req = Request::ExplodeShow {
            part: explode.and(self.assembly.explodes.part.clone()),
            explode: explode.map(str::to_owned),
            fraction,
            off,
            participant: Some(self.link.participant.clone()),
        };
        self.session.moved_asked += 1;
        self.send(req, Route::Session(session::Asked::ExplodeShown));
    }

    /// Shows motion `motion` of the motions' assembly in this window
    /// (`motion.show`); with no motion, moves or plays the one shown;
    /// `off` shows none.
    pub fn show_motion(
        &mut self,
        motion: Option<&str>,
        fraction: Option<f64>,
        playing: Option<bool>,
        off: bool,
    ) {
        let req = Request::MotionShow {
            part: motion.and(self.assembly.motions.part.clone()),
            motion: motion.map(str::to_owned),
            fraction,
            playing,
            off,
            participant: Some(self.link.participant.clone()),
        };
        self.session.moved_asked += 1;
        self.send(req, Route::Session(session::Asked::MotionShown));
    }

    /// Changes what this window hides (`visibility.set`): everything
    /// shown first with `all`, then everything else in their parts hidden
    /// for `isolate`, then `show`, then `hide`. An agent can do the same
    /// to this window.
    pub fn set_visibility(
        &mut self,
        hide: Vec<String>,
        show: Vec<String>,
        isolate: Vec<String>,
        all: bool,
    ) {
        let req = Request::VisibilitySet {
            hide,
            show,
            isolate,
            all,
            participant: Some(self.link.participant.clone()),
        };
        self.send(req, Route::Session(session::Asked::Hidden));
    }

    /// Turns X-ray on or off (`xray.set`): at once here, and held by the
    /// session, so an agent sees it and can do the same (design 1838).
    pub fn set_xray(&mut self, on: bool) {
        self.model.xray = on;
        self.ask_xray(Some(on), Vec::new(), Vec::new(), false);
    }

    /// Makes what `reference` names see-through, or with `solid` solid
    /// again: a solid, an occurrence, everything under a sub-assembly.
    /// Drawn once the daemon has answered with the parts it came to.
    pub fn set_see_through(&mut self, reference: &str, solid: bool) {
        let part = vec![reference.to_owned()];
        match solid {
            false => self.ask_xray(None, part, Vec::new(), false),
            true => self.ask_xray(None, Vec::new(), part, false),
        }
    }

    /// Makes solid everything made see-through by hand; X-ray stays.
    pub fn make_all_solid(&mut self) {
        self.ask_xray(None, Vec::new(), Vec::new(), true);
    }

    fn ask_xray(
        &mut self,
        on: Option<bool>,
        see_through: Vec<String>,
        solid: Vec<String>,
        all_solid: bool,
    ) {
        let req = Request::XraySet {
            on,
            see_through,
            solid,
            all_solid,
            participant: Some(self.link.participant.clone()),
        };
        self.session.xray_asked += 1;
        self.send(req, Route::Session(session::Asked::Xray));
    }

    /// Sees through what the session says this window does. Not while a
    /// request of its own is on its way: its answer says.
    pub(super) fn follow_xray(&mut self) {
        if self.session.xray_asked > 0 {
            return;
        }
        (self.model.xray, self.model.see_through) = self
            .myself()
            .map(|m| (m.xray, m.see_through.iter().cloned().collect()))
            .unwrap_or_default();
    }

    /// Puts the window in `mode`: at once here, and for the daemon, which
    /// refuses a human's writes their mode doesn't allow. Sent on the
    /// request connection, so every request after it is judged in it.
    pub fn set_mode(&mut self, mode: crate::core::modes::Mode) {
        if mode == self.session.mode {
            return;
        }
        let was = std::mem::replace(&mut self.session.mode, mode);
        self.send(
            Request::ParticipantMode { mode },
            Route::Session(session::Asked::Mode(was)),
        );
        if mode != crate::core::modes::Mode::Annotate {
            self.annotations.show_agent = false;
        }
        self.model.generation += 1;
        self.follow_draft();
    }

    /// This window as the session knows it.
    pub fn myself(&self) -> Option<&Person> {
        self.session.people.get(&self.link.participant)
    }

    /// Changes this window's selection. It shows at once; the daemon's
    /// answer (and everyone else's view of it) follows.
    pub fn select(&mut self, entities: Vec<String>, mode: SelectMode) {
        let me = self.link.participant.clone();
        if let Some(p) = self.session.people.all.get_mut(&me) {
            if self.session.selection_asked == 0 {
                self.session.selection_said.clone_from(&p.selection);
            }
            match mode {
                SelectMode::Replace => p.selection.clone_from(&entities),
                SelectMode::Add => {
                    for e in &entities {
                        if !p.selection.contains(e) {
                            p.selection.push(e.clone());
                        }
                    }
                }
                SelectMode::Remove => p.selection.retain(|e| !entities.contains(e)),
            }
            self.session.people.generation += 1;
        }
        self.session.selection_asked += 1;
        self.send(
            Request::SelectionSet { entities, mode },
            Route::Session(session::Asked::Selection),
        );
    }

    /// The camera of the participant this window follows, if they have one.
    pub fn followed_camera(&self) -> Option<&Camera> {
        self.session
            .people
            .get(self.session.following.as_deref()?)?
            .camera
            .as_ref()
    }

    /// Follows the camera of participant `who`, or (with `None`) no one,
    /// through `view.follow` (#812): at once here, and held by the
    /// session, so an agent's `ryucad follow` and this window agree.
    pub fn follow(&mut self, who: Option<String>) {
        self.session.following.clone_from(&who);
        let req = Request::ViewFollow {
            off: who.is_none(),
            follow: who,
            participant: Some(self.link.participant.clone()),
        };
        self.session.following_asked += 1;
        self.send(req, Route::Session(session::Asked::Following));
    }

    /// Follows whom the session says this window follows, when that
    /// changed: an agent's `ryucad follow`, or this window's own request.
    /// Not while one of its own is on its way: its answer says.
    pub(super) fn follow_following(&mut self) {
        if self.session.following_asked > 0 {
            return;
        }
        let said = self.myself().and_then(|m| m.following.clone());
        if said != self.session.following_seen {
            self.session.following_seen.clone_from(&said);
            self.session.following = said;
        }
    }

    /// The user's display quality, as the settings say.
    pub(super) fn display_quality(&self) -> ryucad::mesh::Quality {
        self.session.display_quality()
    }
}

/// What one of this sub-state's requests was for (design 541,
/// "Typed handles"): `Workspace::answer` routes its answer here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    /// This window's own `participant.mode`; the mode it was in before.
    Mode(crate::core::modes::Mode),
    People,
    /// This window's own `visibility.set`.
    Hidden,
    /// This window's own `view.focus`.
    Focus,
    /// This window's own `xray.set`.
    Xray,
    Config,
    Doctor,
    /// What the disk cache holds (`cache.stats` or `cache.clear`).
    Cache,
    /// The shared cache's token stored or removed (`cache.login`,
    /// `cache.logout`).
    CacheToken,
    /// This window's own `section.set`.
    Sections,
    /// This window's own `selection.set`.
    Selection,
    /// This window's own `explode.show`.
    ExplodeShown,
    /// This window's own `motion.show`.
    MotionShown,
    /// This window's own `view.follow` (#812).
    Following,
}

impl Session {
    /// Takes what the session says of who is attached, through `take`. A
    /// selection of this window (`me`) that isn't answered yet stays as it
    /// was clicked: what is said of it is kept for when it is.
    pub(super) fn heard(&mut self, me: &str, take: impl FnOnce(&mut People)) {
        self.swap_selection(me);
        take(&mut self.people);
        self.swap_selection(me);
    }

    fn swap_selection(&mut self, me: &str) {
        if self.selection_asked > 0
            && let Some(p) = self.people.all.get_mut(me)
        {
            std::mem::swap(&mut p.selection, &mut self.selection_said);
        }
    }

    /// Takes the answer to one of this sub-state's requests (design
    /// 541, "Typed handles"); what it does elsewhere goes in `fx`.
    pub(super) fn answer(
        &mut self,
        why: Asked,
        answer: Result<Answer>,
        me: &str,
        fx: &mut Effects,
    ) {
        let doctor = matches!(why, Asked::Doctor);
        // Notifications come on another connection: one made after this
        // answer may be here already, and then says more than it (#2666).
        let newest = answer
            .as_ref()
            .is_ok_and(|a| self.people.answered(&a.result));
        let mut mine = self.people.all.get_mut(me).filter(|_| newest);
        match (why, answer) {
            (Asked::Mode(_), Ok(_)) => {}
            (Asked::Mode(was), Err(e)) => {
                self.mode = was;
                fx.fail(e);
            }
            // Whom this window follows, as its own request left it: later
            // notifications are measured against this.
            (Asked::Following, a) => {
                self.following_asked = self.following_asked.saturating_sub(1);
                match a {
                    Ok(a) => {
                        if let Some(p) = &mut mine {
                            p.following = a.result["following"].as_str().map(str::to_owned);
                            if self.following_asked == 0 {
                                self.following_seen.clone_from(&p.following);
                            }
                        }
                    }
                    Err(e) => fx.fail(e),
                }
                fx.then(Then::FollowFollowing);
            }
            (Asked::People, Ok(a)) => {
                self.heard(me, |all| all.listed(&a.result["participants"]));
                fx.then(Then::FollowDraft);
                fx.then(Then::FollowFocus);
                fx.then(Then::FollowFollowing);
            }
            // Drawn as its own request answers, not only when the
            // notification comes (#143).
            (Asked::Hidden, Ok(a)) => {
                if let Some(p) = mine {
                    p.hidden = a.result["hidden"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s.as_str().map(str::to_owned))
                        .collect();
                    self.people.generation += 1;
                }
                fx.then(Then::FollowFocus);
            }
            // The last one's answer is what the window has open; refused, it
            // opens what the session has.
            (Asked::Focus, a) => {
                self.focus_asked = self.focus_asked.saturating_sub(1);
                match a {
                    Ok(a) => {
                        if let Some(p) = mine {
                            p.focus = a.result["focus"].as_str().map(str::to_owned);
                            p.focus_by = Some(Some(me.to_owned()));
                            self.people.generation += 1;
                        }
                    }
                    Err(e) => fx.fail(e),
                }
                fx.then(Then::FollowFocus);
            }
            // The last one's answer is what the window now shows; refused,
            // it shows what the session has.
            (Asked::Xray, a) => {
                self.xray_asked = self.xray_asked.saturating_sub(1);
                match a {
                    Ok(a) => {
                        if let Some(p) = mine {
                            p.xray = a.result["xray"] == true;
                            p.see_through = serde_json::from_value(a.result["see_through"].clone())
                                .unwrap_or_default();
                            self.people.generation += 1;
                        }
                    }
                    Err(e) => fx.fail(e),
                }
                fx.then(Then::FollowFocus);
            }
            (Asked::Cache, Ok(a)) => self.cache = Some(a.result),
            (Asked::CacheToken, Ok(a)) => {
                self.cache_token = Some(a.result);
                fx.then(Then::ReadCache);
            }
            // Said beside the field, not only in the status line.
            (Asked::CacheToken, Err(e)) => self.cache_token = Some(json!({"error": e})),
            // The last one's answer is what the window now cuts with;
            // refused, it cuts with what the session has.
            (Asked::Sections, a) => {
                self.sections_asked = self.sections_asked.saturating_sub(1);
                match a {
                    Ok(a) => {
                        if let Some(p) = mine {
                            p.sections = serde_json::from_value(a.result["sections"].clone())
                                .unwrap_or_default();
                            self.people.generation += 1;
                        }
                    }
                    Err(e) => fx.fail(e),
                }
                fx.then(Then::FollowSections);
            }
            // And the last one's is what it has selected.
            (Asked::Selection, a) => {
                self.selection_asked = self.selection_asked.saturating_sub(1);
                match a {
                    Ok(a) if newest => {
                        self.selection_said = ryu_app::people::strings(&a.result["selection"]);
                    }
                    Ok(_) => {}
                    Err(e) => fx.fail(e),
                }
                if self.selection_asked == 0
                    && let Some(p) = self.people.all.get_mut(me)
                {
                    p.selection = std::mem::take(&mut self.selection_said);
                    self.people.generation += 1;
                }
            }
            // The last one's answer is what the window now shows; refused,
            // it shows what the session has.
            (why @ (Asked::ExplodeShown | Asked::MotionShown), a) => {
                self.moved_asked = self.moved_asked.saturating_sub(1);
                match a {
                    Ok(a) => {
                        if let Some(p) = mine {
                            if matches!(why, Asked::ExplodeShown) {
                                let shown = &a.result["explode"];
                                p.explode = crate::core::explode::Shown::from_json(shown);
                                if p.explode.is_some() {
                                    p.motion = None;
                                }
                            } else {
                                let shown = &a.result["motion"];
                                p.motion = crate::core::motion::Shown::from_json(shown);
                                if p.motion.is_some() {
                                    p.explode = None;
                                }
                            }
                            self.people.generation += 1;
                        }
                    }
                    Err(e) => fx.fail(e),
                }
                fx.then(Then::MovedShown);
            }
            (Asked::Doctor, Ok(a)) => {
                self.doctor = Some(crate::core::doctor::report_of(&a.result));
                self.doctor_rev += 1;
            }
            // A whole reading, or one changed setting: read them all again,
            // which also brings the project revision up to date.
            (Asked::Config, Ok(a)) if a.result.get("settings").is_some() => {
                self.settings.reset(&a.result);
                fx.base(self.display_quality());
            }
            (Asked::Config, Ok(_)) => fx.then(Then::LoadSettings),
            (_, Err(e)) => fx.fail(e),
        }
        // A report wanted while this one was on its way asks again
        // (`Workspace::answered` did this after `answer` before 27.F).
        if doctor {
            self.doctor_waiting = false;
            if std::mem::take(&mut self.doctor_again) {
                fx.then(Then::Diagnose);
            }
        }
    }
}

impl Session {
    /// The user's display quality, as the settings say.
    pub(super) fn display_quality(&self) -> ryucad::mesh::Quality {
        ryucad::mesh::Quality::parse(self.settings.text("display.quality", "normal"))
            .unwrap_or_default()
    }
}

impl Session {
    pub(super) fn on_lost(&mut self) {
        self.doctor_waiting = false;
        self.doctor_again = false;
        self.doctor_due = None;
    }
}
