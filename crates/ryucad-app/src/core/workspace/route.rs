//! What an answer does beyond its own sub-state (design 541, "Typed
//! handles"). A sub-state's `answer` touches only its own fields and
//! records the rest here. `Workspace::apply` carries it out, in the order
//! recorded, once the answer is taken.

use super::*;
use crate::core::deps::Marks;

/// What one answer leaves for the workspace, in order.
#[derive(Debug, Default)]
pub(super) struct Effects(Vec<Effect>);

/// One thing an answer leaves for the workspace.
#[derive(Debug)]
pub(super) enum Effect {
    /// A request failed: [`Workspace::fail`].
    Fail(Error),
    /// The model draws differently (`model.generation += 1`).
    Redraw,
    /// An assembly's previewed poses go (`model.preview` of that part).
    DropPreview(String),
    /// An assembly's instances drawn at the poses an `assembly.solve`
    /// answered.
    PreviewPoses(String, Value),
    /// What the tree marks of dependencies (`Model::set_marks`).
    Marks(Marks),
    /// The model's base level of detail, from the settings.
    Base(ryucad::mesh::Quality),
    /// A read the answer asks for next, with its route (boxed: a
    /// `Request` is large).
    Send(Box<Request>, Route),
    /// One of the workspace's own steps.
    Then(Then),
}

/// The workspace's steps an answer asks for. Each is the `Workspace`
/// method of the same name, called as the answer called it before 27.F.
#[derive(Debug)]
pub(super) enum Then {
    AskBom(bool),
    AskBomDiff,
    AskDiff,
    AskDrag,
    AskPart(String),
    AskPreview,
    BomRead,
    ChooseAnnotation(String),
    Diagnose,
    /// This window's explode shown: the explode's slider lets go, and the
    /// window follows its explode and motion.
    ExplodeShown,
    FetchGhosts,
    /// What a loaded part lacks, after a lost daemon.
    FetchLacking(String),
    FetchHoles(String),
    /// A batch of meshes failed: each body asked for again alone, so one
    /// the daemon can't find never blanks the rest (#1661).
    FetchAlone(Vec<(BodyKey, String)>),
    FollowDraft,
    FollowFocus,
    FollowFollowing,
    FollowSections,
    LoadBom,
    LoadBranches,
    LoadDeps,
    LoadHistory,
    LoadReleases,
    LoadSettings,
    /// The saved measurements read again after a write (35.E).
    ListMeasures,
    /// This part's meshes were cancelled: said, with a way to the rest.
    MeshesCancelled(String, Error),
    /// Finer meshes of what is drawn were cancelled: said, once.
    LevelsCancelled(Error),
    /// The waiting hover preview, once the one in flight answered (35.D).
    MeasurePreview(Vec<Value>),
    /// This window's motion shown: likewise, the motion's slider.
    MotionShown,
    OpenForm((String, String)),
    PartChanged(Value),
    ReadAppearance,
    ReadCache,
    ReadDimension(String, String, String, Why<DimForm>),
    ReadDrawingList,
    ReadDrawingSheet,
    ReadDrawn,
    ReadEquations(Why<Equations>),
    ReadExplodes,
    ReadForm(String, String, Option<Box<Form>>),
    ReadFrames,
    ReadMotions,
    ReadParams(String, Option<Box<Params>>),
    ReadProps(String, Option<Box<PartProps>>),
    ReadViews,
    RefreshLooks,
    ReloadHistory,
    /// What Apply sent, sent again once what refused it proved to be
    /// someone's change to something else (#2540): never what was typed
    /// since.
    SendDimension(Box<DimForm>),
    SendEquation(Box<Equations>),
    SendForm(Box<Form>),
    /// A move a change to something else refused, the same (#2541).
    SendMove(Box<super::assembly::Moving>),
    /// Where a refused move's instance is now.
    ReadMoved(Box<super::assembly::Moving>),
    SendParams(Box<Params>),
    SendProps(Box<PartProps>),
    SendItem(crate::core::bom::ItemEdit),
    WriteDrawing(Value, Option<Box<crate::core::drawings::DimensionForm>>),
    /// `show_explode(Some(id), Some(1.0), false)`: a saved explode shown
    /// whole.
    ShowExplode(String),
    SyncExplode,
    SyncMoved,
    TurnToFlat,
}

impl Effects {
    pub(super) fn fail(&mut self, e: Error) {
        self.0.push(Effect::Fail(e));
    }

    pub(super) fn redraw(&mut self) {
        self.0.push(Effect::Redraw);
    }

    pub(super) fn drop_preview(&mut self, part: &str) {
        self.0.push(Effect::DropPreview(part.to_owned()));
    }

    pub(super) fn preview_poses(&mut self, part: &str, result: &Value) {
        self.0
            .push(Effect::PreviewPoses(part.to_owned(), result.clone()));
    }

    pub(super) fn marks(&mut self, marks: Marks) {
        self.0.push(Effect::Marks(marks));
    }

    pub(super) fn base(&mut self, q: ryucad::mesh::Quality) {
        self.0.push(Effect::Base(q));
    }

    pub(super) fn send(&mut self, req: Request, why: Route) {
        self.0.push(Effect::Send(Box::new(req), why));
    }

    pub(super) fn then(&mut self, t: Then) {
        self.0.push(Effect::Then(t));
    }

    /// What was recorded, in order (for tests).
    #[cfg(test)]
    pub(super) fn recorded(&self) -> &[Effect] {
        &self.0
    }
}

impl Workspace {
    /// Carries out what an answer left, in the order its sub-state
    /// recorded it.
    pub(super) fn apply(&mut self, fx: Effects) {
        for e in fx.0 {
            match e {
                Effect::Fail(e) => self.fail(e),
                Effect::Redraw => self.model.generation += 1,
                Effect::DropPreview(part) => self.model.preview.retain(|(p, _), _| *p != part),
                Effect::PreviewPoses(part, result) => self.model.preview_poses(&part, &result),
                Effect::Marks(marks) => self.model.set_marks(marks),
                Effect::Base(q) => self.model.base = q,
                Effect::Send(req, why) => self.send(*req, why),
                Effect::Then(t) => self.then(t),
            }
        }
    }

    fn then(&mut self, t: Then) {
        match t {
            Then::AskBom(flat) => self.ask_bom(flat),
            Then::AskBomDiff => self.ask_bom_diff(),
            Then::AskDiff => self.ask_diff(),
            Then::AskDrag => self.ask_drag(),
            // Asked with the poll's other parts, in one rebuild (#849).
            Then::AskPart(id) => {
                self.stale.parts.insert(id);
            }
            Then::AskPreview => self.ask_preview(),
            Then::BomRead => self.bom_read(),
            Then::ChooseAnnotation(id) => self.choose_annotation(Some(&id)),
            Then::Diagnose => self.diagnose_again(),
            Then::ExplodeShown => {
                self.assembly.explodes.sliding = None;
                self.follow_explode();
                self.follow_motion();
            }
            Then::FetchGhosts => self.fetch_ghosts(),
            Then::FetchAlone(asked) => self.fetch_alone(asked),
            Then::FetchLacking(part) => self.fetch_lacking(&part),
            Then::MeshesCancelled(part, e) => self.meshes_cancelled(&part, e),
            Then::LevelsCancelled(e) => self.levels_cancelled(e),
            Then::FetchHoles(part) => self.fetch_holes(&part),
            Then::FollowDraft => self.follow_draft(),
            Then::FollowFocus => self.follow_focus(),
            Then::FollowFollowing => self.follow_following(),
            Then::FollowSections => self.follow_sections(),
            Then::LoadBom => self.load_bom(),
            Then::LoadBranches => self.load_branches(),
            Then::LoadDeps => self.load_deps(),
            Then::LoadHistory => self.load_history(),
            Then::LoadReleases => self.load_releases(),
            Then::LoadSettings => self.load_settings(),
            Then::ListMeasures => self.list_measures(),
            Then::MeasurePreview(picks) => self.measure_preview(picks),
            Then::MotionShown => {
                self.assembly.motions.sliding = None;
                self.follow_explode();
                self.follow_motion();
            }
            Then::OpenForm(key) => self.open_form(Some(key)),
            Then::PartChanged(report) => self.part_changed(&report),
            Then::ReadAppearance => self.read_appearance(),
            Then::ReadCache => self.read_cache(),
            Then::ReadDimension(part, sketch, constraint, why) => {
                self.read_dimension(part, sketch, constraint, why)
            }
            Then::ReadDrawingList => self.read_drawing_list(),
            Then::ReadDrawingSheet => self.read_drawing_sheet(),
            Then::ReadDrawn => self.read_drawn(),
            Then::ReadEquations(why) => self.read_equations(why),
            Then::ReadExplodes => self.read_explodes(),
            Then::ReadForm(part, id, refused) => self.read_form(part, id, refused),
            Then::ReadFrames => self.read_frames(),
            Then::ReadMotions => self.read_motions(),
            Then::ReadParams(part, refused) => self.read_params(part, refused),
            Then::ReadProps(part, refused) => self.read_props(part, refused),
            Then::ReadViews => self.read_views(),
            Then::RefreshLooks => self.refresh_looks(),
            Then::ReloadHistory => self.reload_history(),
            Then::SendDimension(sent) => self.send_dimension(sent),
            Then::SendEquation(sent) => self.send_equation(sent),
            Then::SendForm(sent) => self.send_form(sent),
            Then::SendMove(m) => self.write_move(m),
            Then::ReadMoved(m) => self.read_moved(m),
            Then::SendParams(sent) => self.send_params(sent),
            Then::SendProps(sent) => self.send_props(sent),
            Then::SendItem(sent) => self.send_item_again(sent),
            Then::WriteDrawing(ops, form) => self.write_drawing(ops, form),
            Then::ShowExplode(id) => self.show_explode(Some(&id), Some(1.0), false),
            Then::SyncExplode => self.sync_explode(),
            Then::SyncMoved => self.sync_moved(),
            Then::TurnToFlat => self.turn_to_flat(),
        }
    }
}
