//! The review brief (design 1144, ryueda 12.F): in one answer, what a
//! reviewer needs of a design: its blocks; each component with its part
//! data and datasheet link; each jumper with its state, where that came
//! from and the nets it joins (`jumpers`, ryueda 16.E, when there are
//! any); each net with its
//! intent, class and pair; the
//! findings of ERC, the testbenches, and with a board its DRC, channels
//! and rails, with their waivers; the checklists' findings and coverage;
//! the reviews already recorded; the open comments, requests and
//! assumptions (ryueda 19.A); and, with `files`, each block's canvas
//! and the board drawn as SVG. The same project gives the same brief,
//! byte for byte.

use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use serde_json::{Value, json};

/// Each jumper of the design (ryueda 16.E), in designator order: its
/// kind, state and where the state came from, and the nets it joins when
/// bridged (its ties'), else the nets its pins are on.
fn jumpers_of(nl: &crate::netlist::Netlist, m: &super::model::Model) -> Vec<Value> {
    let mut out: Vec<(String, Value)> = nl
        .occurrences
        .iter()
        .enumerate()
        .filter_map(|(c, o)| {
            let (state, j) = o.jumper.as_ref()?;
            let refdes = m.comps[c].refdes.clone();
            let mut nets: Vec<String> = if *state == crate::libcomp::JumperState::Bridged {
                nl.ties
                    .iter()
                    .filter(|t| t.occurrence == o.reference)
                    .flat_map(|t| t.nets.iter().cloned())
                    .collect()
            } else {
                Vec::new()
            };
            if nets.is_empty() {
                nets = o
                    .pins
                    .iter()
                    .filter_map(|p| p.net.map(|n| nl.nets[n].name.clone()))
                    .collect();
            }
            nets.sort();
            nets.dedup();
            let kind = serde_json::to_value(j.kind).unwrap_or(Value::Null);
            Some((
                refdes.clone(),
                json!({"refdes": refdes, "kind": kind, "state": state.as_str(),
                       "from": o.jumper_from.map(|f| f.as_str()), "nets": nets}),
            ))
        })
        .collect();
    out.sort_by_cached_key(|(d, _)| crate::pdm::bom::designator_key(d));
    out.into_iter().map(|(_, v)| v).collect()
}

/// `review.brief`: a design's brief (the project's only design unless
/// named, or the board's when only `board` is given), its board's when
/// `board` is given; a board of another design is refused (#1563).
pub fn brief(
    session: &mut Session,
    design: Option<&str>,
    board: Option<&str>,
    files: bool,
) -> Result<Value> {
    // The board's design (#1563): the design when only --board is given;
    // with both, a board of another design is refused.
    let board_of: Option<(Id, Id)> = match board {
        Some(b) => {
            let files = crate::board::cmd::find(session.project(), b)?;
            let id = files.id.clone();
            let of = crate::board::cmd::board_of(files)?.design.clone();
            Some((id, of))
        }
        None => None,
    };
    let d = match (&board_of, design) {
        (Some((_, of)), None) => of.clone(),
        (Some((bid, of)), Some(_)) => {
            let d = crate::netlist::one_design(session.project(), design)?;
            if d != *of {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "board {bid} is design {of}'s, not {d}'s: give --design {of}, or --board alone"
                    ),
                )
                .with("param", "board")
                .with("board", bid.as_str())
                .with("value", d.as_str())
                .with("wanted", of.as_str()));
            }
            d
        }
        (None, _) => crate::netlist::one_design(session.project(), design)?,
    };
    let nl = session.netlist(&d)?;
    let bid: Option<Id> = board_of.map(|(b, _)| b);
    let view = match &bid {
        Some(b) => Some(super::near::view(session, b)?),
        None => None,
    };
    let p = session.project();
    let m = super::model::Model::new(p, &nl);
    let dfile = p.conn.designs.get(&d).and_then(|x| x.item.as_ref().ok());
    let blocks: Vec<Value> = {
        let mut ids: Vec<&Id> = nl.occurrences.iter().map(|o| &o.block).collect();
        ids.push(&nl.root);
        ids.sort();
        ids.dedup();
        ids.into_iter()
            .filter_map(|b| {
                let blk = p.conn.blocks.get(b)?.block.item.as_ref().ok()?;
                Some(
                    json!({"block": b, "name": blk.name, "description": blk.description,
                            "properties": blk.properties, "root": *b == nl.root}),
                )
            })
            .collect()
    };
    let components: Vec<Value> = nl
        .occurrences
        .iter()
        .enumerate()
        .map(|(c, o)| {
            let lc = crate::erc::placed_libcomp(p, &o.of).and_then(|l| l.item.as_ref().ok());
            let pins: Vec<Value> = o
                .pins
                .iter()
                .map(|pin| {
                    json!({"number": pin.number, "name": pin.name, "type": pin.ty,
                           "net": pin.net.map(|n| &nl.nets[n].name), "nc": pin.nc})
                })
                .collect();
            let mut j = json!({
                "refdes": m.comps[c].refdes,
                "reference": o.reference,
                "of": o.of,
                "category": m.comps[c].category.map(|x| x.as_str()),
                "value": o.value,
                "parameters": m.comps[c].params,
                "description": lc.map(|l| l.description.as_str()),
                "datasheet": lc.map(|l| l.datasheet.as_str()).filter(|s| !s.is_empty()),
                "manufacturer": lc.map(|l| l.manufacturer.as_str()).filter(|s| !s.is_empty()),
                "mpn": lc.map(|l| l.mpn.as_str()).filter(|s| !s.is_empty()),
                "dnp": m.comps[c].dnp,
                "pins": pins,
            });
            if let (Some((state, _)), Some(from)) = (&o.jumper, o.jumper_from) {
                j["jumper"] = json!({"state": state.as_str(), "from": from.as_str()});
            }
            j
        })
        .collect();
    let jumpers = jumpers_of(&nl, &m);
    let nets: Vec<Value> = nl
        .nets
        .iter()
        .enumerate()
        .map(|(n, net)| {
            json!({"id": net.id, "name": net.name, "rail": net.rail,
                   "volts": m.nets[n].volts, "ground": m.nets[n].ground,
                   "class": net.class, "pair": net.pair, "impedance": net.impedance,
                   "pins": m.on[n].len()})
        })
        .collect();
    let erc = crate::erc::erc(p, Some(d.as_str()))?;
    let (findings, coverage) = super::checklists(p, &d, &nl, view.as_ref());
    // What each family judged and what passed (ryueda 22.F), counted from
    // what each check already computed.
    let sum = |key: &str| -> u64 {
        coverage
            .iter()
            .map(|c| match &c[key] {
                Value::Array(a) => a.len() as u64,
                v => v.as_u64().unwrap_or(0),
            })
            .sum()
    };
    let erc_findings: u64 = erc["designs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| x["findings"].as_array().map_or(0, |f| f.len() as u64))
        .sum();
    let mut covered = json!({
        "checklists": {"judged": sum("judged"), "passed": sum("passed"),
                       "findings": sum("findings"), "skipped": sum("skipped")},
        "erc": {"nets_judged": nl.nets.len(),
                "pins_judged": nl.occurrences.iter().map(|o| o.pins.len()).sum::<usize>(),
                "findings": erc_findings},
    });
    let mut out = json!({
        "design": d,
        "name": dfile.map(|x| x.name.as_str()),
        "revision": p.revision,
        "blocks": blocks,
        "components": components,
        "nets": nets,
        "erc": erc,
        "checklists": {"findings": findings, "coverage": coverage},
        "reviews": [],
    });
    // Its jumpers, when it has any (ryueda 16.E).
    if !jumpers.is_empty() {
        out["jumpers"] = json!(jumpers);
    }
    // The testbenches' findings, each run (from the caches when fresh).
    let job = ryu_session::job::Job::default();
    let sims: Vec<Value> = crate::sim::run::blocking(session, Some(&d), &job)?
        .into_iter()
        .map(|(_, f)| f)
        .collect();
    out["sims"] = json!(sims);
    // The testbenches' measures that passed, from the runs just made.
    let benches: Vec<Id> = session
        .project()
        .sims
        .iter()
        .filter(|(_, l)| l.item.as_ref().is_ok_and(|b| b.design == d))
        .map(|(id, _)| id.clone())
        .collect();
    let (mut measures, mut passed) = (0u64, 0u64);
    for b in &benches {
        if let Ok(Some(r)) = crate::sim::run::cached_in(session, b.as_str()) {
            for o in crate::sim::run::outcomes(&r.bench, &r.built, &r.ran) {
                measures += 1;
                passed += u64::from(o.verdict == crate::sim::measure::Verdict::Pass);
            }
        }
    }
    covered["sims"] = json!({"benches": benches.len(), "measures": measures,
                             "passed": passed, "findings": sims.len()});
    // The reviews already recorded, each adopted finding read against
    // what its check reports now (ryueda 22.F), the testbenches just run.
    let reads = super::record::reads(session, Some(&d));
    let p = session.project();
    let reviews: Vec<Value> = p
        .reviews
        .iter()
        .filter(|(_, l)| l.item.as_ref().is_ok_and(|r| r.design == d))
        .filter_map(|(id, _)| super::record::show(p, id.as_str(), &reads).ok())
        .collect();
    out["reviews"] = json!(reviews);
    // Open comments, requests and assumptions (ryueda 19.A), when there
    // are any: what people asked and what nobody has confirmed.
    let open = crate::comment::list(
        session,
        &crate::comment::Filter {
            open: true,
            ..Default::default()
        },
    )?;
    if open["comments"].as_array().is_some_and(|c| !c.is_empty()) {
        out["comments"] = open["comments"].clone();
    }
    let mut written: Vec<Value> = Vec::new();
    if let Some(bid) = &bid {
        let check = session.board_check(bid)?;
        let si = crate::si::cmd::findings(session, bid)?;
        let (pi, rails) = crate::board::picmd::findings_and_rails(session, bid)?;
        let p = session.project();
        let s = &check.shapes;
        covered["board"] = json!({
            "drc": {"pads": s.pads.len(), "tracks": s.tracks.len(), "vias": s.vias.len(),
                    "holes": s.holes.len(), "pours": s.pours.len(),
                    "findings": check.findings.len() + check.cut().values().sum::<usize>()},
            "si": {"channels": p.boards[bid].channels.len(), "findings": si.len()},
            "pi": {"rails": rails.len(),
                   "solved": rails.iter().filter(|r| r["solved"] == true).count(),
                   "findings": pi.len()},
        });
        let waivers = p
            .boards
            .get(bid)
            .and_then(|b| b.rules.as_ref())
            .and_then(|r| r.item.as_ref().ok())
            .map(|r| r.waivers.clone())
            .unwrap_or_default();
        // ryueda 22.C: what each import's source carried, marked.
        let mut drc = crate::board::cmd::lost(p, &p.boards[bid]);
        drc.extend(check.findings.iter().cloned());
        crate::import::carried::mark(p, bid, &mut drc);
        out["board"] = json!({
            "board": format!("board/{bid}"),
            "revision": p.boards[bid].revision,
            "drc": drc,
            "si": si,
            // A rail its setup can't solve (22.F) apart from what the
            // copper says.
            "pi": {
                "findings": pi.iter().filter(|f| f.details["setup"] != true).collect::<Vec<_>>(),
                "setup": pi.iter().filter(|f| f.details["setup"] == true).collect::<Vec<_>>(),
            },
            "waivers": waivers,
        });
        // #2853: what DRC's cap left out of `drc`.
        if !check.truncated.is_empty() {
            out["board"]["truncated"] = json!(check.cut());
        }
    }
    out["coverage"] = covered;
    if files {
        let p = session.project();
        let mut ids: Vec<&Id> = nl.occurrences.iter().map(|o| &o.block).collect();
        ids.sort();
        ids.dedup();
        for b in ids {
            let a = crate::schemcmd::render(
                p,
                Some(d.as_str()),
                Some(b.as_str()),
                None,
                None,
                crate::schemcmd::Format::Svg,
                None,
                false,
                ryusch::style::Theme::Light,
                &[],
                false,
                Some(false),
                &Default::default(),
            )?;
            if let Some(bytes) = a.binary {
                written.push(json!({"name": format!("sheets-{b}.svg"),
                                    "text": String::from_utf8_lossy(&bytes)}));
            }
        }
        if let Some(bid) = &bid {
            let a = crate::board::cmd::render(
                session,
                bid.as_str(),
                &crate::board::cmd::RenderAsk {
                    layers: &[],
                    side: None,
                    net: None,
                    window: None,
                    size: None,
                    format: "svg",
                    marks: crate::board::cmd::Marks {
                        ratsnest: false,
                        findings: true,
                        comments: false,
                    },
                    compare: None,
                    frame: None,
                },
            )?;
            if let Some(bytes) = a.binary {
                written.push(json!({"name": format!("board-{bid}.svg"),
                                    "text": String::from_utf8_lossy(&bytes)}));
            }
        }
        out["files"] = json!(written);
    }
    Ok(out)
}
