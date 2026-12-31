//! What the window has had open, for Back and Recent (#2403). It is the
//! window's own memory: never written, never sent.

use ryucad::view::Camera;

/// How many steps Back keeps, and how many things Recent remembers.
const KEPT: usize = 50;
/// How many things Recent lists.
const LISTED: usize = 10;

/// One thing the window had open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Visit {
    /// The part or assembly; `None` is the whole project.
    pub part: Option<String>,
    /// The way the person came down to it ([`crate::core::route`]).
    pub came: Option<Vec<String>>,
    /// Where it was looked at from when it was left.
    pub camera: Option<Camera>,
    /// The participant who opened it, when it wasn't this window.
    pub by: Option<String>,
}

/// The things the window had open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Visited {
    /// What is open.
    now: Option<Visit>,
    /// What Back goes to, the last first to go to.
    steps: Vec<Visit>,
    /// Every different thing left, the newest last; never what is open.
    left: Vec<Visit>,
}

impl Visited {
    /// What is open, once something was.
    pub fn now(&self) -> Option<&Visit> {
        self.now.as_ref()
    }

    /// `v` was opened, and what was open left at `leaving`. Openings by
    /// others, one after another, are one step: Back lands on what the
    /// person last had. Opening what is open is no step.
    pub fn opened(&mut self, v: Visit, leaving: Option<Camera>) {
        if let Some(now) = &mut self.now
            && now.part == v.part
        {
            now.came = v.came.or(now.came.take());
            // The person opening what an agent did makes it theirs.
            now.by = now.by.take().and(v.by);
            return;
        }
        let others = v.by.is_some();
        if let Some(was) = self.go(v, leaving)
            && !(others && was.by.is_some())
        {
            self.steps.push(was);
            let over = self.steps.len().saturating_sub(KEPT);
            self.steps.drain(..over);
        }
    }

    /// Goes back a step, past what is gone and what is open already: what
    /// to open, now the window's own opening. What was open is left at
    /// `leaving`. `None` with nothing to go back to.
    pub fn back(
        &mut self,
        leaving: Option<Camera>,
        exists: impl Fn(&str) -> bool,
    ) -> Option<Visit> {
        let at = self.back_at(exists)?;
        let mut to = self.steps.swap_remove(at);
        self.steps.truncate(at);
        to.by = None;
        self.go(to.clone(), leaving);
        Some(to)
    }

    /// What Back goes to.
    pub fn before(&self, exists: impl Fn(&str) -> bool) -> Option<&Visit> {
        self.back_at(exists).map(|i| &self.steps[i])
    }

    /// The last different things, the newest first, without what is open
    /// or gone.
    pub fn recent(&self, exists: impl Fn(&str) -> bool) -> Vec<&Visit> {
        (self.left.iter().rev())
            .filter(|v| is_there(v, &exists))
            .take(LISTED)
            .collect()
    }

    fn back_at(&self, exists: impl Fn(&str) -> bool) -> Option<usize> {
        let open = self.now.as_ref().map(|v| &v.part);
        (self.steps.iter()).rposition(|v| Some(&v.part) != open && is_there(v, &exists))
    }

    /// Makes `v` what is open, and answers what was.
    fn go(&mut self, v: Visit, leaving: Option<Camera>) -> Option<Visit> {
        self.left.retain(|l| l.part != v.part);
        let mut was = self.now.replace(v)?;
        was.camera = leaving;
        self.left.push(was.clone());
        let over = self.left.len().saturating_sub(KEPT);
        self.left.drain(..over);
        Some(was)
    }
}

/// The whole project is always there.
fn is_there(v: &Visit, exists: impl Fn(&str) -> bool) -> bool {
    v.part.as_deref().is_none_or(exists)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryucad::view::Projection;

    /// A camera told from others by how far off it is.
    fn at(z: f64) -> Option<Camera> {
        Some(Camera {
            eye: [0.0, 0.0, z],
            target: [0.0; 3],
            up: [0.0, 1.0, 0.0],
            projection: Projection::Orthographic { height: 1.0 },
        })
    }

    fn visit(part: &str, by: Option<&str>) -> Visit {
        Visit {
            part: Some(part.to_owned()),
            by: by.map(str::to_owned),
            ..Visit::default()
        }
    }

    /// The person opened `parts`, one after another, from the whole
    /// project; each left at 0, 1, 2 and so on.
    fn after(parts: &[&str]) -> Visited {
        let mut v = Visited::default();
        v.opened(Visit::default(), None);
        for (i, p) in parts.iter().enumerate() {
            v.opened(visit(p, None), at(i as f64));
        }
        v
    }

    fn all(_: &str) -> bool {
        true
    }

    fn part(v: Option<Visit>) -> Option<String> {
        v.expect("a step back").part
    }

    fn named(v: &[&Visit]) -> Vec<String> {
        (v.iter())
            .map(|v| v.part.clone().unwrap_or("(whole)".into()))
            .collect()
    }

    #[test]
    fn back_brings_the_camera_and_the_way_you_came() {
        let mut v = after(&["lamp"]);
        let down = Visit {
            came: Some(vec!["lamp".into()]),
            ..visit("head", None)
        };
        v.opened(down.clone(), at(5.0));
        v.opened(visit("screw", None), at(6.0));
        assert_eq!(v.before(all).unwrap().part.as_deref(), Some("head"));
        let head = v.back(at(7.0), all).unwrap();
        assert_eq!((&head.camera, &head.came), (&at(6.0), &down.came));
        assert_eq!(v.now().unwrap().part.as_deref(), Some("head"));
        assert_eq!(v.back(None, all).unwrap().camera, at(5.0));
        assert_eq!(part(v.back(None, all)), None, "the whole project");
        assert_eq!(v.back(None, all), None);
        assert_eq!(v.before(all), None);
        // What Back left is remembered where it was left.
        let recent = v.recent(all);
        let screw = recent.iter().find(|r| r.part.as_deref() == Some("screw"));
        assert_eq!(screw.unwrap().camera, at(7.0));
    }

    #[test]
    fn an_agents_openings_are_one_step() {
        let mut v = after(&["lamp"]);
        for (i, p) in ["arm", "head", "screw"].iter().enumerate() {
            v.opened(visit(p, Some("p9")), at(10.0 + i as f64));
        }
        let lamp = v.back(None, all).unwrap();
        assert_eq!(lamp.part.as_deref(), Some("lamp"));
        assert_eq!(lamp.camera, at(10.0), "as the person left it");
        // Going back is the person's own: the agent's next is a new step.
        v.opened(visit("arm", Some("p9")), None);
        assert_eq!(part(v.back(None, all)).as_deref(), Some("lamp"));
    }

    #[test]
    fn an_agent_then_the_person_then_the_agent() {
        let mut v = after(&["lamp"]);
        v.opened(visit("arm", Some("p9")), None);
        v.opened(visit("tube", None), None);
        v.opened(visit("head", Some("p9")), None);
        v.opened(visit("ring", Some("p8")), None);
        let mut back = || part(v.back(None, all));
        assert_eq!(back().as_deref(), Some("tube"));
        assert_eq!(back().as_deref(), Some("arm"));
        assert_eq!(back().as_deref(), Some("lamp"));
        assert_eq!(back(), None);
    }

    /// Opening what the agent opened makes it a step of the person's.
    #[test]
    fn opening_what_is_open_is_no_step() {
        let mut v = after(&["lamp"]);
        v.opened(visit("arm", Some("p9")), None);
        v.opened(visit("arm", Some("p9")), None);
        assert_eq!(v.now().unwrap().by.as_deref(), Some("p9"));
        v.opened(visit("arm", None), None);
        assert_eq!(v.now().unwrap().by, None);
        v.opened(visit("arm", Some("p9")), None);
        assert_eq!(v.now().unwrap().by, None, "it was open already");
        v.opened(visit("head", Some("p9")), None);
        assert_eq!(part(v.back(None, all)).as_deref(), Some("arm"));
        assert_eq!(part(v.back(None, all)).as_deref(), Some("lamp"));
    }

    #[test]
    fn back_skips_what_is_gone_and_what_is_open() {
        let mut v = after(&["lamp", "arm", "lamp", "tube"]);
        let there = |p: &str| p != "tube" && p != "arm";
        assert_eq!(part(v.back(None, there)).as_deref(), Some("lamp"));
        assert_eq!(part(v.back(None, there)), None);
        assert_eq!(v.back(None, there), None);
        assert_eq!(named(&v.recent(there)), ["lamp"]);
    }

    #[test]
    fn recent_is_ten_different_things_the_newest_first() {
        let names: Vec<String> = (0..60).map(|i| format!("p{i}")).collect();
        let mut opened: Vec<&str> = names.iter().map(String::as_str).collect();
        opened.extend(["p55", "p58"]);
        let v = after(&opened);
        let want = [
            "p55", "p59", "p57", "p56", "p54", "p53", "p52", "p51", "p50", "p49",
        ];
        assert_eq!(named(&v.recent(all)), want);
        assert_eq!((v.steps.len(), v.left.len()), (KEPT, KEPT));
    }
}
