//! What a batch keeps of the assembly it is adding instances and mates to
//! (issue #1931), so each add costs what it adds, not the whole assembly:
//! the pieces its revision hashes, the parts already found placeable, and
//! its instances as placed. Each add is still an op of its own, checked,
//! answered and refused as alone; whatever isn't plainly the same is left
//! to the way every other write goes.

use crate::assembly::{Model, Placed};
use crate::connector::Scope;
use crate::doc::assembly::Rev;
use crate::doc::files::Feature;
use crate::doc::id::{CopyKey, Id};
use crate::doc::mate::{Form, Mate};
use crate::doc::project::Pieces;
use crate::error::{Error, Result};
use crate::rebuild::PartResult;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// How far from the assembly's origin its mates might take an instance
/// ([`InPlace::reach`]) before each add solves again as alone: a quarter of
/// the size box's half. An instance a solve puts outside the box fails, and
/// so then does a mate on it; short of this none is put there.
const REACH: f64 = ryukei::tol::SIZE_BOX_HALF / 4.0;

/// One assembly a deferring capture adds to, as its last add left it.
pub(crate) struct Growing {
    /// The epoch it holds at: anything else written moves the session's on.
    pub epoch: u64,
    pub part: Id,
    /// What its revision hashes, once a second add asks.
    pub pieces: Option<Pieces>,
    /// Its `part.json`, once this wrote it.
    pub list: Option<String>,
    /// The parts, each at its revision, it was found it can place.
    pub placeable: BTreeSet<(Id, Rev)>,
    /// Its instances as placed, once a mate was checked in its rebuild.
    pub scope: Option<InPlace>,
}

impl Growing {
    pub fn new(part: Id, epoch: u64) -> Growing {
        Growing {
            epoch,
            part,
            pieces: None,
            list: None,
            placeable: BTreeSet::new(),
            scope: None,
        }
    }
}

/// `list`, a `part.json` as it is written, with feature `id` listed after
/// its last, and nothing else changed: the text writing it whole gives,
/// without writing thousands of IDs again for each.
pub(crate) fn listed_after(list: &str, id: &Id) -> Option<String> {
    // The array's end, on a line of its own: an ID holds no bracket.
    let end = list.find("\n  ]")?;
    if !list[..end].ends_with('"') {
        return None;
    }
    let mut out = String::with_capacity(list.len() + id.as_str().len() + 8);
    out.push_str(&list[..end]);
    out.push_str(",\n    \"");
    out.push_str(id.as_str());
    out.push('"');
    out.push_str(&list[end..]);
    Some(out)
}

/// An assembly's instances as its rebuild places them, but where its mates
/// put them: a connector's frame is in its instance's own coordinates.
pub(crate) struct InPlace {
    placed: BTreeMap<Id, Arc<Placed>>,
    models: BTreeMap<(Id, Rev), Arc<Model>>,
    /// Which joined group each instance is in, and each group's instances
    /// with how far each may be from the group's first.
    group: BTreeMap<Id, usize>,
    groups: Vec<Vec<(Id, f64)>>,
    /// The furthest a stored origin, and the longest a group's distance.
    origin: f64,
    longest: f64,
}

impl InPlace {
    /// The instances of assembly `r`, whose listed features are `features`:
    /// `None` when one failed.
    pub fn of<'a>(
        r: &PartResult,
        features: impl Fn(&Id) -> Option<&'a Feature>,
    ) -> Option<InPlace> {
        let mut out = InPlace {
            placed: BTreeMap::new(),
            models: BTreeMap::new(),
            group: BTreeMap::new(),
            groups: Vec::new(),
            origin: 0.0,
            longest: 0.0,
        };
        let mut mates = Vec::new();
        for (id, o) in &r.features {
            match features(id)? {
                Feature::Instance(i) => {
                    let p = o.as_ref().ok()?.instance()?;
                    out.models
                        .insert((i.part.clone(), i.rev.clone()), Arc::clone(&p.model));
                    out.put(id, i.pose.origin_m, p.clone());
                }
                Feature::Mate(m) => mates.push((id, m)),
                _ => return None,
            }
        }
        for (id, m) in mates {
            let a = crate::connector::resolve(id, "a", &m.a, &out).ok()?;
            let b = crate::connector::resolve(id, "b", &m.b, &out).ok()?;
            let by = out.length(m, &a, &b)?;
            out.join(&a.instance, &b.instance, by);
        }
        Some(out)
    }

    pub fn has(&self, id: &Id) -> bool {
        self.placed.contains_key(id)
    }

    pub fn model(&self, at: &(Id, Rev)) -> Option<&Arc<Model>> {
        self.models.get(at)
    }

    pub fn keep_model(&mut self, at: (Id, Rev), m: Arc<Model>) {
        self.models.insert(at, m);
    }

    /// Instance `id`, stored at `origin`, placed as `p`.
    pub fn put(&mut self, id: &Id, origin: [f64; 3], p: Placed) {
        self.stored(origin);
        self.group.insert(id.clone(), self.groups.len());
        self.groups.push(vec![(id.clone(), 0.0)]);
        self.placed.insert(id.clone(), Arc::new(p));
    }

    /// An instance was added, stored at `origin`.
    pub fn stored(&mut self, origin: [f64; 3]) {
        self.origin = self.origin.max(norm(origin));
    }

    /// How far a mate may hold its two instances' origins apart.
    pub fn length(
        &self,
        m: &Mate,
        a: &crate::connector::Found,
        b: &crate::connector::Found,
    ) -> Option<f64> {
        let l = crate::mate::limits(m);
        let stop = l
            .distance
            .iter()
            .flat_map(|r| [r.min, r.max])
            .flatten()
            .fold(0.0, |x: f64, y| x.max(y.abs()));
        let driven = m.distance.as_ref().map_or(0.0, |d| d.meters().abs());
        // One that lets them slide apart holds them no further than they
        // are stored.
        let free = match m.form {
            Form::Slider | Form::Cylindrical | Form::Planar => {
                let at = |i: &Id| Some(self.placed.get(i)?.pose.translation_part());
                let (p, q) = (at(&a.instance)?, at(&b.instance)?);
                norm([p.x - q.x, p.y - q.y, p.z - q.z])
            }
            Form::Fastened | Form::Revolute | Form::Ball => 0.0,
        };
        Some(norm(a.frame.origin) + norm(b.frame.origin) + stop + driven + free)
    }

    /// A mate holds `a` and `b` within `by` of each other: their groups are
    /// one, the smaller's instances measured on from the larger's.
    pub fn join(&mut self, a: &Id, b: &Id, by: f64) {
        let (Some(&ga), Some(&gb)) = (self.group.get(a), self.group.get(b)) else {
            return;
        };
        if ga == gb {
            return;
        }
        let (keep, a, take, b) = if self.groups[ga].len() < self.groups[gb].len() {
            (gb, b, ga, a)
        } else {
            (ga, a, gb, b)
        };
        let far = |g: &[(Id, f64)], x: &Id| g.iter().find(|(i, _)| i == x).map_or(0.0, |(_, d)| *d);
        let on = far(&self.groups[keep], a) + by + far(&self.groups[take], b);
        for (id, d) in std::mem::take(&mut self.groups[take]) {
            let d = on + d;
            self.longest = self.longest.max(d);
            self.group.insert(id.clone(), keep);
            self.groups[keep].push((id, d));
        }
    }

    /// Whether its mates take no instance far enough for a solve to fail
    /// one ([`REACH`]).
    pub fn within_reach(&self) -> bool {
        self.origin + 2.0 * self.longest <= REACH
    }
}

fn norm(v: [f64; 3]) -> f64 {
    ryukei::math::sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
}

impl Scope for InPlace {
    fn instance(&self, id: &Id) -> Option<core::result::Result<&Placed, &Error>> {
        self.placed.get(id).map(|p| Ok(&**p))
    }

    /// It holds no patterns.
    fn places(&self, _pattern: &Id, _seed: &Id, _key: &CopyKey) -> Option<Result<bool>> {
        None
    }
}

/// What tests turn off, to compare with every add taken the long way, and
/// count.
#[cfg(test)]
pub(crate) mod testing {
    use std::cell::Cell;
    thread_local! {
        pub static OFF: Cell<bool> = const { Cell::new(false) };
        /// Adds taken in by [`super::Growing`], and mates checked in it.
        pub static GREW: Cell<usize> = const { Cell::new(0) };
        pub static CHECKED: Cell<usize> = const { Cell::new(0) };
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{CHECKED, GREW, OFF};
    use crate::annotation::propose::tests::on_disk;
    use crate::live::{Kind, Live};
    use crate::mate::tests::{face, hinged};
    use crate::notify::Topic;
    use crate::session::Session;
    use crate::testing::{call_live, drain};
    use serde_json::{Value, json};
    use std::path::Path;

    /// `mate::tests::hinged`'s project, its faces, and more to add: a
    /// parameter of `frame`, a subassembly `unit` and an assembly `other`.
    struct Start {
        dir: tempfile::TempDir,
        top: String,
        foot: String,
    }

    fn start() -> Start {
        let (dir, mut s) = hinged();
        let top = face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        let foot = face(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
        for (m, p) in [
            (
                "param.set",
                json!({"part": "frame", "parameters": {"gap": "3 mm"}}),
            ),
            ("part.create", json!({"part": "unit", "kind": "assembly"})),
            (
                "feature.add",
                json!({"part": "unit", "type": "instance", "id": "only", "of": "bolt"}),
            ),
            ("part.create", json!({"part": "other", "kind": "assembly"})),
        ] {
            crate::testing::call(&mut s, m, p).unwrap();
        }
        Start { dir, top, foot }
    }

    impl Start {
        fn pin(&self, id: &str, at: [f64; 3]) -> Value {
            op(
                json!({"part": "frame", "type": "instance", "id": id, "of": "bolt",
                       "placement": {"origin": at}}),
            )
        }

        /// Pin `id`'s foot on the plate's top, `more` laid over.
        fn mate(&self, id: &str, pin: &str, form: &str, more: Value) -> Value {
            let mut v = json!({"part": "frame", "type": "mate", "id": id, "form": form,
                "a": format!("frame/base/slab/{}", self.top),
                "b": format!("frame/{pin}/shank/{}", self.foot),
                "b_offset": {"flip": true}});
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            op(v)
        }

        /// `n` pins, each added and stood on the plate by the next op.
        fn stand(&self, name: &str, n: usize) -> Vec<Value> {
            (0..n)
                .flat_map(|k| {
                    let (id, x) = (format!("{name}{k}"), 7.0 * k as f64);
                    let form = ["fastened", "revolute", "planar", "cylindrical"][k % 4];
                    let at = json!({"a_offset": {"origin": [format!("{x} mm"), "-9 mm", "0 mm"]}});
                    [
                        self.pin(&id, [x, -9.0, 5.0]),
                        self.mate(&format!("m-{id}"), &id, form, at),
                    ]
                })
                .collect()
        }
    }

    fn op(params: Value) -> Value {
        json!({"method": "feature.add", "params": params})
    }

    fn batch(ops: &[Value]) -> (&'static str, Value) {
        ("batch", json!({"ops": ops}))
    }

    fn copy(from: &Path, to: &Path) {
        for (rel, bytes) in on_disk(from) {
            let p = to.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        }
    }

    /// Who sends a step: `alice`, `bob`, or an editor writing the file
    /// (`method` its path) behind the daemon's back.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Who {
        Alice,
        Bob,
        Editor,
    }
    use Who::*;

    /// All that two people see of `steps` run on a copy of `start`: each
    /// answer or refusal, what each is told, the files left, and the
    /// activity log.
    fn seen(start: &Start, steps: &[(Who, &str, Value)], grows: bool) -> (Vec<String>, usize) {
        let dir = tempfile::tempdir().unwrap();
        copy(start.dir.path(), dir.path());
        let mut slot = Some(Session::open(dir.path()).unwrap());
        let mut live = Live::new();
        let alice = live.hello(Kind::Agent, Some("alice"), None).unwrap();
        let bob = live.hello(Kind::Agent, Some("bob"), None).unwrap();
        let topics = [Topic::Model, Topic::Project, Topic::Activity];
        let subs = [&alice, &bob].map(|p| live.hub.subscribe(p, &topics));
        OFF.set(!grows);
        GREW.set(0);
        CHECKED.set(0);
        let root = dir.path().display().to_string();
        let mut out = Vec::new();
        let plain = |v: &Value| {
            let mut v = v.clone();
            fn still(v: &mut Value) {
                match v {
                    Value::Object(o) => {
                        for k in ["time_ms", "seconds", "elapsed_ms"] {
                            o.remove(k);
                        }
                        o.values_mut().for_each(still);
                    }
                    Value::Array(a) => a.iter_mut().for_each(still),
                    _ => {}
                }
            }
            still(&mut v);
            v.to_string()
                .replace(&root, "ROOT")
                .replace(&alice, "ALICE")
                .replace(&bob, "BOB")
        };
        for (who, method, params) in steps {
            let me = match who {
                Alice => &alice,
                Bob => &bob,
                Editor => {
                    let text = crate::doc::canonical::to_string(params);
                    std::fs::write(dir.path().join(method), text).unwrap();
                    crate::server::settle(&mut slot, &mut live, dir.path());
                    continue;
                }
            };
            let s = slot.as_mut().unwrap();
            let said = match call_live(s, &mut live, Some(me), method, params.clone()) {
                Ok(v) => format!("ok {}", plain(&v)),
                Err(e) => format!("refused {}", plain(&json!(e))),
            };
            out.push(format!("{who:?} {method}: {said}"));
            crate::server::settle(&mut slot, &mut live, dir.path());
            for t in topics {
                live.hub.send(t, "marker", &json!({}));
                for sub in &subs {
                    for (m, p) in drain(sub) {
                        out.push(format!("  told {m} {}", plain(&p)));
                    }
                }
            }
            for (path, bytes) in on_disk(dir.path()) {
                let text = String::from_utf8_lossy(&bytes);
                out.push(format!(
                    "  file {path} {}",
                    crate::doc::canonical::to_string(&json!(text))
                ));
            }
            let log = call_live(
                slot.as_mut().unwrap(),
                &mut live,
                None,
                "activity.log",
                json!({}),
            )
            .unwrap();
            out.push(format!("  log {}", plain(&log)));
        }
        OFF.set(false);
        (out, GREW.get() + CHECKED.get())
    }

    /// `steps` seen alike whether or not a batch keeps what it grows; the
    /// adds and mates that were cheaper for it.
    fn alike(start: &Start, steps: &[(Who, &str, Value)], what: &str) -> usize {
        let (long, none) = seen(start, steps, false);
        let (short, some) = seen(start, steps, true);
        assert_eq!(none, 0);
        for (k, (a, b)) in short.iter().zip(&long).enumerate() {
            assert_eq!(a, b, "{what}: line {k}");
        }
        assert_eq!(short.len(), long.len(), "{what}");
        some
    }

    fn undos(n: usize) -> Vec<(Who, &'static str, Value)> {
        vec![(Alice, "undo", json!({})); n]
    }

    #[test]
    fn a_batch_of_adds_is_seen_as_each_add_taken_the_long_way() {
        let p = start();
        let (m, b) = batch(&p.stand("q", 8));
        let mut steps = vec![(Alice, m, b)];
        steps.extend(undos(2));
        let cheaper = alike(&p, &steps, "clean");
        // Of 16 adds the first is saved as alone, and the first mate's
        // check rebuilds.
        assert_eq!(cheaper, 15 + 7);
    }

    /// An add that fails, wherever in the run it is, is refused as it was,
    /// with nothing written and nothing to undo.
    #[test]
    fn an_add_that_fails_in_the_run_leaves_what_it_left() {
        let p = start();
        let bad = [
            ("taken id", p.pin("q0", [0.0; 3])),
            (
                "no such part",
                op(json!({"part": "frame", "type": "instance", "id": "z", "of": "none"})),
            ),
            (
                "itself",
                op(json!({"part": "frame", "type": "instance", "id": "z", "of": "frame"})),
            ),
            ("too far", p.pin("z", [6e5, 0.0, 0.0])),
            ("no such pin", p.mate("z", "gone", "ball", json!({}))),
            ("later pin", p.mate("z", "q5", "ball", json!({}))),
            (
                "one pin",
                p.mate(
                    "z",
                    "q0",
                    "ball",
                    json!({"a": format!("frame/q0/shank/{}", p.foot)}),
                ),
            ),
            (
                "no such face",
                p.mate(
                    "z",
                    "q0",
                    "ball",
                    json!({"b": "frame/q0/shank/0123456789abcdef0123456789abcdef"}),
                ),
            ),
            ("no such form", p.mate("z", "q0", "glued", json!({}))),
            (
                "an angle too many",
                p.mate("z", "q0", "ball", json!({"angle": "3 deg"})),
            ),
            (
                "past its stop",
                p.mate(
                    "z",
                    "q0",
                    "slider",
                    json!({"distance": "9 mm", "limits": {"distance": {"max": "4 mm"}}}),
                ),
            ),
            (
                "too long",
                p.mate("z", "q0", "slider", json!({"distance": "9000 m"})),
            ),
            (
                "off its part",
                p.mate(
                    "z",
                    "q0",
                    "ball",
                    json!({"a_offset": {"origin": ["900 m", 0, 0]}}),
                ),
            ),
            (
                "a solid",
                op(
                    json!({"part": "frame", "type": "box", "id": "z", "params": {"x": 1, "y": 1, "z": 1}}),
                ),
            ),
            (
                "another revision",
                op(
                    json!({"part": "frame", "type": "instance", "id": "z", "of": "bolt", "expected_revision": "0"}),
                ),
            ),
            (
                "can't hold",
                p.mate(
                    "z",
                    "q0",
                    "fastened",
                    json!({"a_offset": {"origin": ["40 mm", "20 mm", 0]}}),
                ),
            ),
        ];
        for (what, op) in bad {
            for at in [0, 1, 4, 7] {
                let mut ops = p.stand("q", 4);
                if at == 0 && matches!(what, "taken id" | "no such pin") {
                    continue;
                }
                ops.insert(at + 1, op.clone());
                let (m, b) = batch(&ops);
                let steps = [
                    (
                        Bob,
                        "feature.add",
                        p.pin("first", [1.0, 2.0, 5.0])["params"].clone(),
                    ),
                    (Alice, m, b),
                    (Alice, "undo", json!({})),
                    (Bob, "undo", json!({})),
                ];
                alike(&p, &steps, &format!("{what} at {at}"));
                let (said, _) = seen(&p, &steps[..2], true);
                let refused = said.iter().any(|l| l.starts_with("Alice batch: refused"));
                assert!(
                    refused || what == "later pin",
                    "{what} at {at} is no failure"
                );
            }
        }
    }

    /// Two people writing in turn, and an editor behind the daemon's back,
    /// each see what they saw.
    #[test]
    fn two_people_writing_see_what_they_saw() {
        let p = start();
        let (m, one) = batch(&p.stand("q", 4));
        let (_, two) = batch(&p.stand("r", 4));
        let (_, three) = batch(&p.stand("s", 3));
        let (_, four) = batch(&p.stand("t", 3));
        let moved = json!({"part": "frame", "id": "pin", "placement": {"origin": [60, 1, 5]}});
        let higher = json!({"part": "plate", "id": "slab", "params": {"z": 8}});
        let mut stale = two.clone();
        stale["expect"] = json!("0");
        let steps = [
            (Alice, m, one),
            (Bob, "feature.edit", moved),
            (Alice, m, stale),
            (Alice, m, two.clone()),
            (Bob, m, two),
            (Bob, "feature.edit", higher),
            (
                Editor,
                "parts/frame/parameters.json",
                json!({"format": 1,
                "kind": "ryucad.parameters", "parameters": {"gap": "4 mm"}}),
            ),
            (Bob, m, three),
            (Alice, "undo", json!({})),
            (Bob, "undo", json!({})),
            (Alice, "undo", json!({})),
            (Bob, "undo", json!({})),
            (Bob, "redo", json!({})),
            (Alice, m, four),
        ];
        assert!(alike(&p, &steps, "two people") > 20);
    }

    /// Whatever else a batch writes between its adds is seen by the next.
    #[test]
    fn what_a_batch_writes_between_its_adds_is_taken_in() {
        let p = start();
        let between = [
            json!({"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"z": 9}}}),
            json!({"method": "feature.edit", "params": {"part": "frame", "id": "q0", "placement": {"origin": [3, 3, 3]}}}),
            json!({"method": "feature.delete", "params": {"part": "frame", "id": "m-q1"}}),
            json!({"method": "feature.move", "params": {"part": "frame", "id": "pin", "first": true}}),
            json!({"method": "param.set", "params": {"part": "frame", "parameters": {"gap": "7 mm"}}}),
            json!({"method": "part.create", "params": {"part": "new"}}),
            // Refused at its end, its mate reading a parameter.
            p.mate("g", "q0", "planar", json!({"distance": "gap"})),
            p.mate("g", "pin", "revolute", json!({"a_offset": {"origin": ["20 mm", "10 mm", 0]}, "limits": {"angle": {"min": "0 deg", "max": "90 deg"}}})),
            op(json!({"part": "other", "type": "instance", "id": "u", "of": "unit"})),
            op(json!({"part": "frame", "type": "instance", "id": "u", "of": "unit"})),
            op(
                json!({"part": "frame", "type": "instance", "id": "early", "of": "bolt", "first": true}),
            ),
            op(json!({"part": "frame", "type": "instance", "of": "bolt"})),
            op(
                json!({"part": "frame", "type": "instance_pattern", "id": "row", "instances": ["q0"],
                      "direction": "x", "spacing": 5, "count": 3}),
            ),
            op(
                json!({"part": "frame", "type": "instance", "id": "dry", "of": "bolt", "dry_run": true}),
            ),
            json!({"method": "bom.renumber", "params": {"part": "frame", "items": {"bolt": 40}}}),
        ];
        let mut said = 0;
        for (k, op) in between.iter().enumerate() {
            let mut ops = p.stand("q", 3);
            ops.push(op.clone());
            ops.extend(p.stand("r", 3));
            let (m, b) = batch(&ops);
            let steps = [(Alice, m, b), (Alice, "undo", json!({}))];
            alike(&p, &steps, &format!("between {k}"));
            let ok = seen(&p, &steps[..1], true).0[0].starts_with("Alice batch: ok");
            said += usize::from(ok);
        }
        assert!(said >= 13, "only {said} of these batches are taken");
    }

    /// An instance a solve would put outside the size box fails there, and
    /// so does the next mate on it: past [`super::REACH`] each add solves.
    #[test]
    fn a_chain_that_leaves_the_size_box_is_refused_where_it_was() {
        let p = start();
        for step in ["10 m", "130 m", "300 m"] {
            let mut ops = Vec::new();
            for k in 0..4 {
                ops.push(p.pin(&format!("q{k}"), [k as f64, 0.0, 5.0]));
            }
            for k in 0..4 {
                let a = match k {
                    0 => format!("frame/base/slab/{}", p.top),
                    _ => format!("frame/q{}/shank/{}", k - 1, p.foot),
                };
                let at = json!({"origin": [step, 0, 0]});
                ops.push(p.mate(
                    &format!("c{k}"),
                    &format!("q{k}"),
                    "fastened",
                    json!({"a": a, "a_offset": at}),
                ));
            }
            let (m, b) = batch(&ops);
            alike(&p, &[(Alice, m, b)], step);
        }
    }

    /// Seeded batches of all of these.
    #[test]
    fn seeded_batches_of_adds_are_seen_alike() {
        let p = start();
        let mut g = ryukei_testkit::Lcg::new(1931);
        let mut pick = |n: usize| (g.next_u64() >> 16) as usize % n;
        let cases = if cfg!(debug_assertions) { 12 } else { 80 };
        let mut cheaper = 0;
        for case in 0..cases {
            let mut steps = Vec::new();
            // The pins added, and those of them no mate holds yet.
            let (mut pins, mut free) = (vec!["pin".to_owned()], Vec::new());
            for who in [Alice, Bob] {
                let mut ops = Vec::new();
                for k in 0..4 + pick(12) {
                    let form = ["fastened", "revolute", "planar", "slider", "ball"][pick(5)];
                    let id = format!("n{k}-{who:?}").to_lowercase();
                    ops.push(match pick(24) {
                        // Any pin, mated or not, or one there isn't.
                        0 => {
                            let pin = pins.get(pick(pins.len() + 1)).cloned();
                            p.mate(&id, &pin.unwrap_or("gone".into()), form, json!({}))
                        }
                        1 => json!({"method": "feature.edit", "params": {"part": "bolt",
                            "id": "shank", "params": {"height": 10 + pick(5)}}}),
                        2..=12 if !free.is_empty() => {
                            let pin: String = free.swap_remove(pick(free.len()));
                            p.mate(&id, &pin, form, json!({}))
                        }
                        _ => {
                            let pin = format!("q{}", pins.len());
                            pins.push(pin.clone());
                            free.push(pin.clone());
                            p.pin(&pin, [pick(50) as f64, pick(20) as f64, 5.0])
                        }
                    });
                }
                let (m, v) = batch(&ops);
                steps.push((who, m, v));
            }
            steps.push((Bob, "undo", json!({})));
            cheaper += alike(&p, &steps, &format!("case {case}: {steps:?}"));
        }
        assert!(cheaper > 10 * cases, "{cheaper} of {cases}");
    }
}
