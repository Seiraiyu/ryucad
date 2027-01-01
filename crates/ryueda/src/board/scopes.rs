//! Scoped rules whose scope names nothing the board has (#2837): a net by
//! its name where the board goes by its ID, a part or a room since gone.
//! Such a rule never applies, and said nothing. This only says so: what a
//! scope matches is [`Query::eval`]'s alone.

use super::drc::{Finding, finding};
use super::occ::Occ;
use super::rules::{Rules, Scoped};
use super::shapes::BoardShapes;
use crate::error::Code;
use crate::fault::Severity;
use crate::query::Query;
use crate::rulelang::pattern::matches;
use serde_json::json;
use std::collections::BTreeSet;

/// One term of a scope that matches nothing.
struct Dead {
    key: &'static str,
    value: String,
    /// The IDs of the nets whose name it is, when it is one (#2204).
    ids: Vec<String>,
}

impl Dead {
    fn noun(&self) -> &'static str {
        match self.key {
            "diff_pair" => "pair",
            "region" | "touching" => "room",
            k => k,
        }
    }
}

struct Known<'a> {
    occs: &'a [Occ<'a>],
    shapes: &'a BoardShapes,
    rules: &'a Rules,
}

impl Known<'_> {
    /// Whether the design or the board's copper has a net `p` matches.
    fn net(&self, p: &str) -> bool {
        let s = self.shapes;
        let hit = |n: &str| matches(p, n);
        s.net_names.keys().any(|n| hit(n))
            || s.pads.iter().filter_map(|x| x.net.as_deref()).any(hit)
            || s.tracks.iter().any(|x| hit(&x.net))
            || s.vias.iter().any(|x| hit(&x.net))
            || s.pours.iter().any(|x| hit(&x.net))
    }

    /// The term, if it names a thing and the board has none of that name.
    /// A class or a layer the board lacks is refused as the rule is
    /// written, and the other terms say what an object is, not which.
    fn dead(&self, q: &Query) -> Option<Dead> {
        let (v, has) = match q {
            Query::Net(p) => (p, self.net(p)),
            Query::DiffPair(p) => (p, self.rules.pair_of.keys().any(|n| matches(p, n))),
            Query::Part(p) => {
                let mut all = self.occs.iter().filter_map(|o| o.refdes.as_deref());
                (p, all.any(|r| matches(p, r)))
            }
            Query::Footprint(p) => {
                // As `Query::eval` reads one: the whole reference, or its ID.
                let any = self.occs.iter().any(|o| {
                    let f = o.footprint_ref.as_deref();
                    let s = crate::query::Subject {
                        footprint: f,
                        ..Default::default()
                    };
                    q.matches(&s)
                });
                (p, any)
            }
            Query::Region(r) | Query::Touching(r) => {
                (r, self.shapes.rooms.iter().any(|x| x.id == *r))
            }
            _ => return None,
        };
        (!has).then(|| Dead {
            key: q.key(),
            value: v.clone(),
            ids: match q {
                Query::Net(p) | Query::DiffPair(p) => (self.shapes.net_names.iter())
                    .filter(|(_, name)| matches(p, name))
                    .map(|(id, _)| id.clone())
                    .collect(),
                _ => Vec::new(),
            },
        })
    }

    /// Whether `q` can match nothing at all, for want of what it names;
    /// the terms at fault go to `out`. Under `not`, a term that matches
    /// nothing makes the rule reach more, not less: that is no dead rule,
    /// but a net given by its name is still a slip.
    fn empty(&self, q: &Query, out: &mut Vec<Dead>) -> bool {
        match q {
            Query::All(v) => {
                let mut any = false;
                for x in v {
                    any |= self.empty(x, out);
                }
                any
            }
            Query::Any(v) => {
                let mut mine = Vec::new();
                let all = v.iter().filter(|x| !self.empty(x, &mut mine)).count() == 0;
                if !all {
                    mine.retain(|d| !d.ids.is_empty());
                }
                out.append(&mut mine);
                all
            }
            Query::Not(x) => {
                let mut mine = Vec::new();
                self.empty(x, &mut mine);
                out.extend(mine.into_iter().filter(|d| !d.ids.is_empty()));
                false
            }
            _ => match self.dead(q) {
                Some(d) => {
                    out.push(d);
                    true
                }
                None => false,
            },
        }
    }
}

/// One warning per scoped rule whose scope, or a pair rule's either side,
/// matches nothing on the board, or that gives a net by its name.
pub fn findings(board: &str, occs: &[Occ], shapes: &BoardShapes, rules: &Rules) -> Vec<Finding> {
    let known = Known {
        occs,
        shapes,
        rules,
    };
    let of = |(id, r): (&crate::id::Id, &Scoped)| {
        let (mut dead, mut idle) = (Vec::new(), false);
        for q in std::iter::once(&r.scope).chain(&r.scope2) {
            idle |= known.empty(q, &mut dead);
        }
        if dead.is_empty() {
            return None;
        }
        let what: BTreeSet<String> = (dead.iter())
            .map(|d| format!("{} {}", d.noun(), d.value))
            .collect();
        let what: Vec<String> = what.into_iter().collect();
        let mut text = format!(
            "{board}'s rule {id} {}: the board has no {}",
            if idle {
                "applies to nothing"
            } else {
                "may not do what it says"
            },
            what.join(", no ")
        );
        for d in dead.iter().filter(|d| !d.ids.is_empty()) {
            let more = d.ids.len().saturating_sub(3);
            let ids: Vec<String> = (d.ids.iter().take(3))
                .map(|i| json!({d.key: i}).to_string())
                .collect();
            text += &format!(
                "; {} is a net's name, and a rule takes its ID: write {}{}",
                d.value,
                ids.join(" or "),
                if more > 0 {
                    format!(" ({more} more)")
                } else {
                    String::new()
                }
            );
        }
        let terms: Vec<_> = (dead.iter())
            .map(|d| {
                let mut v = json!({"key": d.key, "value": d.value});
                if !d.ids.is_empty() {
                    v["nets"] = json!(d.ids);
                }
                v
            })
            .collect();
        Some(finding(
            Code::RuleScopeEmpty,
            Severity::Warning,
            board,
            vec![format!("{board}:rule/{id}")],
            text,
            json!({"rule": id.as_str(), "terms": terms, "applies": !idle}),
        ))
    };
    rules.file.scoped.iter().filter_map(of).collect()
}
