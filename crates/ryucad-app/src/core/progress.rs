//! The window's view of long requests (design 199): its own, with their
//! progress lines and Cancel, and every other participant's, from the
//! `progress` topic. Pure: the status line, the People strip and the
//! activity feed draw from it.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// How long one of the window's own requests runs before its bar shows:
/// most `mesh.get`s answer sooner, and a bar that flashes says nothing.
pub const SHOW_AFTER: Duration = Duration::from_millis(500);
/// How long another participant's request is shown with no word from it:
/// a lost `end` (its daemon gone) doesn't leave it forever.
pub const STALE_AFTER: Duration = Duration::from_secs(10);

/// One long request as the window last heard of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub token: String,
    /// Its method: `rebuild`, `check`, …
    pub method: String,
    /// `rebuild`, `heal`, `mesh`, `intersect` or `check`, once it has
    /// said.
    pub phase: Option<String>,
    pub done: u64,
    pub total: u64,
    /// `features`, `parts`, `bodies`, `pairs`, `revisions`.
    pub unit: String,
    /// What it is working on: a part and feature, a body, a pair.
    pub item: String,
    pub at: Instant,
}

impl Running {
    fn new(token: &str, method: &str, now: Instant) -> Running {
        Running {
            token: token.to_owned(),
            method: method.to_owned(),
            phase: None,
            done: 0,
            total: 0,
            unit: String::new(),
            item: String::new(),
            at: now,
        }
    }

    /// Takes in a progress line's params.
    fn update(&mut self, p: &Value, now: Instant) {
        self.phase = p["phase"].as_str().map(str::to_owned);
        self.done = p["done"].as_u64().unwrap_or(self.done);
        self.total = p["total"].as_u64().unwrap_or(self.total);
        self.unit = p["unit"].as_str().unwrap_or_default().to_owned();
        self.item = p["item"].as_str().unwrap_or_default().to_owned();
        self.at = now;
    }

    /// How far along, from 0 to 1, once it has counted anything.
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f32 / self.total as f32).min(1.0))
    }

    /// `12 / 40 features`, or nothing before the first line.
    pub fn count(&self) -> String {
        match self.total {
            0 => String::new(),
            t => format!("{} / {t} {}", self.done, self.unit),
        }
    }

    /// `check 3/8 parts`: the People strip's words.
    pub fn short(&self) -> String {
        match self.total {
            0 => self.method.clone(),
            t => format!("{} {}/{t} {}", self.method, self.done, self.unit),
        }
    }
}

/// One of the window's own long requests.
#[derive(Clone, Debug, PartialEq)]
pub struct Mine {
    pub ticket: u64,
    /// What the status line says it is doing: `Rebuilding bracket`.
    pub label: String,
    pub running: Running,
    pub started: Instant,
    /// Cancel was pressed: the request still runs to its next boundary.
    pub cancelling: bool,
    /// When to ask the daemon again to cancel it ([`CANCEL_AGAIN`]).
    again: Option<Instant>,
}

/// The mesh requests on their way, shown as one: a model's meshes are
/// asked for a few bodies at a time, many requests at once (#2492).
#[derive(Clone, Debug, Default)]
struct Meshing {
    /// The first's ticket, which `Progress::mine` has them all under.
    first: u64,
    /// How many bodies each unanswered request asks for, and its token.
    left: BTreeMap<u64, (u64, String)>,
    /// Those of them that were cancelled.
    stopped: BTreeSet<u64>,
    done: u64,
    total: u64,
}
/// How long after asking the daemon to cancel a request it is asked again,
/// while the request has no answer. The daemon cancels only a request that
/// has reached it, and this one may still wait behind another of the
/// window's when Cancel is pressed.
pub const CANCEL_AGAIN: Duration = Duration::from_millis(250);

/// What the window knows of long requests.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// The window's own, by ticket, oldest first; its mesh requests are
    /// one, under the first's.
    mine: BTreeMap<u64, Mine>,
    meshing: Option<Meshing>,
    /// Other participants' running requests, by participant ID.
    others: BTreeMap<String, Running>,
    next: u64,
}

impl Progress {
    /// A token for the window's next long request: `w<n>`, unique among
    /// this window's requests.
    pub fn token(&mut self) -> String {
        self.next += 1;
        format!("w{}", self.next)
    }

    /// The window sent long request `ticket`.
    pub fn started(&mut self, ticket: u64, token: &str, method: &str, label: String, now: Instant) {
        self.mine.insert(
            ticket,
            Mine {
                ticket,
                label,
                running: Running::new(token, method, now),
                started: now,
                cancelling: false,
                again: None,
            },
        );
    }

    /// The window sent mesh request `ticket`, for `bodies`.
    pub fn started_mesh(
        &mut self,
        ticket: u64,
        token: &str,
        label: String,
        bodies: u64,
        now: Instant,
    ) {
        if self.meshing.is_none() {
            self.started(ticket, token, "mesh.get", label.clone(), now);
        }
        let g = self.meshing.get_or_insert_with(|| Meshing {
            first: ticket,
            ..Meshing::default()
        });
        g.left.insert(ticket, (bodies, token.to_owned()));
        g.total += bodies;
        // What is asked for since a cancel isn't part of it.
        if let Some(m) = self.mine.get_mut(&g.first) {
            m.cancelling = false;
        }
        self.count_meshes(&label, now);
    }

    /// The mesh requests' one entry, as far as they are; `label` differing
    /// from its own says neither.
    fn count_meshes(&mut self, asked: &str, now: Instant) {
        let Some(g) = &self.meshing else { return };
        let Some(m) = self.mine.get_mut(&g.first) else {
            return;
        };
        if m.label != asked {
            m.label = label("mesh.get", None);
        }
        let r = &mut m.running;
        r.phase = Some("mesh".to_owned());
        (r.done, r.total, r.at) = (g.done, g.total, now);
        r.unit = "bodies".to_owned();
        r.item.clear();
    }

    /// Whether the oldest of the window's running requests, which Cancel
    /// is for, is its mesh requests: all of them.
    pub fn meshing(&self) -> bool {
        let first = self.meshing.as_ref().map(|g| g.first);
        first.is_some() && first == self.oldest().map(|m| m.ticket)
    }

    /// A progress line for the window's request `ticket`.
    pub fn line(&mut self, ticket: u64, p: &Value, now: Instant) {
        if let Some(g) = &self.meshing
            && g.left.contains_key(&ticket)
        {
            // How many bodies are done is counted over every request; the
            // model rebuilt before the first is meshed is said.
            let first = g.first;
            if p["phase"] != "mesh"
                && let Some(m) = self.mine.get_mut(&first)
            {
                m.running.update(p, now);
            }
            return;
        }
        if let Some(m) = self.mine.get_mut(&ticket) {
            m.running.update(p, now);
        }
    }

    /// Request `ticket` answered: it is no longer running. Returns it,
    /// with when it started; for a mesh request, the last of them.
    pub fn answered(&mut self, ticket: u64, now: Instant) -> Option<Mine> {
        let Some(g) = &mut self.meshing else {
            return self.mine.remove(&ticket);
        };
        let Some((bodies, _)) = g.left.remove(&ticket) else {
            return self.mine.remove(&ticket);
        };
        g.done += bodies;
        let first = g.first;
        if g.stopped.remove(&ticket)
            && g.stopped.is_empty()
            && let Some(m) = self.mine.get_mut(&first)
        {
            m.again = None;
        }
        if g.left.is_empty() {
            self.meshing = None;
            return self.mine.remove(&first);
        }
        let label = self.mine.get(&first)?.label.clone();
        self.count_meshes(&label, now);
        None
    }

    /// The daemon was lost: nothing of the window's is running.
    pub fn lost(&mut self) {
        self.mine.clear();
        self.meshing = None;
        self.others.clear();
    }

    /// Marks the window's oldest running request (the one the status
    /// line shows, once it shows) as cancelling and gives its token: the
    /// first's, for its mesh requests, all of which are.
    pub fn cancel(&mut self, now: Instant) -> Option<String> {
        let m = self.mine.values_mut().next()?;
        m.cancelling = true;
        m.again = Some(now + CANCEL_AGAIN);
        if let Some(g) = &mut self.meshing
            && g.first == m.ticket
        {
            g.stopped = g.left.keys().copied().collect();
        }
        Some(m.running.token.clone())
    }

    /// The tokens of the requests to cancel again by `now`: cancelled a
    /// while ago and still without an answer.
    pub fn cancel_again(&mut self, now: Instant) -> Vec<String> {
        let due = |m: &&mut Mine| m.again.is_some_and(|at| now >= at);
        let mut tokens = Vec::new();
        for m in self.mine.values_mut().filter(due) {
            m.again = Some(now + CANCEL_AGAIN);
            match &self.meshing {
                Some(g) if g.first == m.ticket => {
                    let left = g.left.iter().filter(|(t, _)| g.stopped.contains(t));
                    tokens.extend(left.map(|(_, (_, token))| token.clone()));
                }
                _ => tokens.push(m.running.token.clone()),
            }
        }
        tokens
    }

    /// When the next of them is due.
    pub fn cancel_due(&self, now: Instant) -> Option<Duration> {
        let at = self.mine.values().filter_map(|m| m.again).min()?;
        Some(at.saturating_duration_since(now))
    }

    /// The window's oldest running request, shown or not yet.
    pub fn oldest(&self) -> Option<&Mine> {
        self.mine.values().next()
    }

    /// The request the status line shows at `now`: the oldest of the
    /// window's own that has run at least [`SHOW_AFTER`].
    pub fn shown(&self, now: Instant) -> Option<&Mine> {
        self.mine
            .values()
            .find(|m| now.saturating_duration_since(m.started) >= SHOW_AFTER)
    }

    /// When the oldest request not yet shown will be: to repaint then.
    pub fn due(&self, now: Instant) -> Option<Duration> {
        self.mine
            .values()
            .map(|m| SHOW_AFTER.saturating_sub(now.saturating_duration_since(m.started)))
            .filter(|d| !d.is_zero())
            .min()
    }

    /// A `progress` notification: another participant's request (the
    /// window's own come on its request connection, and are skipped).
    pub fn published(&mut self, me: &str, p: &Value, now: Instant) {
        let Some(who) = p["participant"].as_str() else {
            return;
        };
        if who == me {
            return;
        }
        if p["end"] == true {
            self.others.remove(who);
            return;
        }
        let token = p["token"].as_str().unwrap_or_default();
        let method = p["method"].as_str().unwrap_or_default();
        let r = self
            .others
            .entry(who.to_owned())
            .or_insert_with(|| Running::new(token, method, now));
        if r.token != token {
            *r = Running::new(token, method, now);
        }
        r.update(p, now);
    }

    /// Another participant's running request, unless it has gone quiet
    /// for [`STALE_AFTER`].
    pub fn of(&self, participant: &str, now: Instant) -> Option<&Running> {
        self.others
            .get(participant)
            .filter(|r| now.saturating_duration_since(r.at) < STALE_AFTER)
    }

    /// The first other participant's running request, while the window
    /// has requests waiting: what they wait for.
    pub fn blocking(&self, now: Instant) -> Option<(&str, &Running)> {
        self.others
            .iter()
            .find(|(_, r)| now.saturating_duration_since(r.at) < STALE_AFTER)
            .map(|(p, r)| (p.as_str(), r))
    }
}

/// What the status line says a long request is doing: `Rebuilding
/// bracket`, `Checking the project`.
pub fn label(method: &str, part: Option<&str>) -> String {
    let what = part.unwrap_or("the project");
    match method {
        "rebuild" => format!("Rebuilding {what}"),
        "check" => format!("Checking {what}"),
        "doctor" => "Running doctor".to_owned(),
        "import" => "Importing".to_owned(),
        "import.convert" => format!("Converting imports of {what}"),
        "interference" => format!("Checking interference in {what}"),
        "export" => format!("Exporting {what}"),
        "merge.status" => "Reading the merge".to_owned(),
        "diff" => "Comparing".to_owned(),
        "mesh.get" => match part {
            Some(p) => format!("Meshing {p}"),
            None => "Meshing".to_owned(),
        },
        "render" => format!("Rendering {what}"),
        "deps.fetch" => "Fetching dependencies".to_owned(),
        "deps.add" => "Adding a dependency".to_owned(),
        "deps.update" => "Updating dependencies".to_owned(),
        m => m.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(done: u64, total: u64, item: &str) -> Value {
        json!({"token": "w1", "phase": "rebuild", "done": done, "total": total,
               "unit": "features", "item": item})
    }

    /// #2574: a request cancelled before the daemon has it is cancelled
    /// again, now and then, with no word from it, until it is answered;
    /// one asked for since never is.
    #[test]
    fn a_cancelled_request_is_cancelled_again_until_answered() {
        let t0 = Instant::now();
        let mut p = Progress::default();
        for ticket in [7, 8] {
            let token = p.token();
            p.started(ticket, &token, "rebuild", String::new(), t0);
        }
        assert!(p.cancel_again(t0 + CANCEL_AGAIN).is_empty());
        assert_eq!(p.cancel(t0), Some("w1".to_owned()));
        assert_eq!(p.cancel_due(t0), Some(CANCEL_AGAIN));
        assert!(p.cancel_again(t0).is_empty(), "not at once");
        let later = t0 + CANCEL_AGAIN;
        assert_eq!(p.cancel_again(later), ["w1"]);
        assert!(p.cancel_again(later).is_empty(), "once a while");
        assert_eq!(p.cancel_again(later + CANCEL_AGAIN), ["w1"]);
        p.answered(7, later);
        assert_eq!(p.cancel_due(later), None);
        assert!(p.cancel_again(later + CANCEL_AGAIN * 9).is_empty());
        // Nor is anything once the daemon is lost: no answer will come.
        assert_eq!(p.cancel(t0), Some("w2".to_owned()));
        p.lost();
        assert_eq!(p.cancel_due(later), None);
        assert!(p.cancel_again(later).is_empty());
        assert_eq!(p.token(), "w3", "an ID is never used again");
    }

    #[test]
    fn the_windows_own_request_shows_once_it_has_run_a_while() {
        let t0 = Instant::now();
        let mut p = Progress::default();
        let token = p.token();
        p.started(7, &token, "rebuild", label("rebuild", Some("bracket")), t0);
        assert!(p.shown(t0).is_none());
        assert_eq!(p.due(t0), Some(SHOW_AFTER));
        let later = t0 + SHOW_AFTER;
        p.line(7, &line(12, 40, "bracket/fillet1"), later);
        let m = p.shown(later).unwrap();
        assert_eq!(m.label, "Rebuilding bracket");
        assert_eq!(m.running.count(), "12 / 40 features");
        assert_eq!(m.running.fraction(), Some(0.3));
        assert_eq!(p.cancel_due(later), None, "nobody pressed Cancel");
        assert_eq!(p.cancel(later), Some("w1".to_owned()));
        assert!(p.shown(later).unwrap().cancelling);
        assert_eq!(p.answered(7, later).unwrap().ticket, 7);
        assert!(p.shown(later).is_none());
    }

    #[test]
    fn mesh_requests_show_as_one_counted_over_them_all() {
        let t0 = Instant::now();
        let mut p = Progress::default();
        let frame = || label("mesh.get", Some("frame"));
        p.started_mesh(3, "w1", frame(), 4, t0);
        p.started_mesh(4, "w2", frame(), 4, t0);
        p.started_mesh(5, "w3", frame(), 1, t0);
        let later = t0 + SHOW_AFTER;
        // The model rebuilt for the first is said, as the daemon says it.
        p.line(3, &line(12, 40, "frame/pin"), later);
        assert_eq!(p.shown(later).unwrap().running.count(), "12 / 40 features");
        assert!(p.meshing());
        // Answers come in any order.
        assert!(p.answered(4, later).is_none());
        p.line(3, &json!({"phase": "mesh", "done": 1, "total": 4}), later);
        let m = p.shown(later).unwrap();
        assert_eq!((m.label.as_str(), m.ticket), ("Meshing frame", 3));
        assert_eq!(m.running.count(), "4 / 9 bodies");
        // Another part's among them: it says neither.
        p.started_mesh(6, "w4", label("mesh.get", Some("p")), 2, later);
        assert_eq!(p.shown(later).unwrap().label, "Meshing");
        assert!(p.answered(3, later).is_none());
        assert!(p.answered(6, later).is_none());
        assert_eq!(p.shown(later).unwrap().running.count(), "10 / 11 bodies");
        // The last's answer ends it, begun when the first was.
        assert_eq!(p.answered(5, later).unwrap().started, t0);
        assert!(p.oldest().is_none() && !p.meshing());
    }

    /// #2574, #2492: every mesh request a cancel was for is cancelled again
    /// until it is answered, and none asked for since.
    #[test]
    fn cancelled_mesh_requests_are_each_cancelled_again() {
        let t0 = Instant::now();
        let mut p = Progress::default();
        let meshing = || label("mesh.get", Some("p"));
        for ticket in [3, 4, 5] {
            let token = p.token();
            p.started_mesh(ticket, &token, meshing(), 4, t0);
        }
        assert_eq!(p.cancel(t0), Some("w1".to_owned()));
        let later = t0 + CANCEL_AGAIN;
        assert_eq!(p.cancel_again(later), ["w1", "w2", "w3"]);
        // The first's answer leaves the others to cancel.
        p.answered(3, later);
        assert!(p.shown(t0 + SHOW_AFTER).unwrap().cancelling);
        let token = p.token();
        p.started_mesh(6, &token, meshing(), 1, later);
        assert!(!p.shown(t0 + SHOW_AFTER).unwrap().cancelling);
        assert_eq!(p.cancel_again(later + CANCEL_AGAIN), ["w2", "w3"]);
        p.answered(4, later);
        p.answered(5, later);
        assert_eq!(p.cancel_due(later), None);
        assert!(p.meshing(), "the one asked for since");
        assert!(p.answered(6, later).is_some());
    }

    #[test]
    fn others_requests_come_from_the_topic_and_go_at_their_end() {
        let t0 = Instant::now();
        let mut p = Progress::default();
        let mut note = line(3, 8, "frame/pin");
        note["participant"] = json!("p-2");
        note["method"] = json!("check");
        note["unit"] = json!("parts");
        p.published("p-1", &note, t0);
        assert_eq!(p.of("p-2", t0).unwrap().short(), "check 3/8 parts");
        assert_eq!(p.blocking(t0).unwrap().0, "p-2");
        // Its own lines aren't the window's business twice.
        note["participant"] = json!("p-1");
        p.published("p-1", &note, t0);
        assert!(p.of("p-1", t0).is_none());
        // Quiet too long, it no longer shows.
        assert!(p.of("p-2", t0 + STALE_AFTER).is_none());
        note["participant"] = json!("p-2");
        note["end"] = json!(true);
        p.published("p-1", &note, t0);
        assert!(p.of("p-2", t0).is_none());
    }

    #[test]
    fn labels_name_what_runs() {
        assert_eq!(label("check", None), "Checking the project");
        assert_eq!(label("mesh.get", Some("frame")), "Meshing frame");
        assert_eq!(label("import", Some("x")), "Importing");
        assert_eq!(
            label("import.convert", Some("motor")),
            "Converting imports of motor"
        );
        assert_eq!(label("deps.fetch", None), "Fetching dependencies");
        assert_eq!(label("deps.add", None), "Adding a dependency");
        assert_eq!(label("deps.update", None), "Updating dependencies");
    }
}
