//! A board's design as the board sees it: each occurrence with its
//! designator, value, footprint and each pad's net, by references with
//! the design's prefix dropped (`s1/u1`, `sda`, `rail:gnd`).

use crate::error::{Code, Error, Result};
use crate::footprint::Footprint;
use crate::id::Id;
use crate::libcomp::LibRef;
use crate::netlist::{Netlist, Occurrence};
use crate::project::DesignToken;
use crate::project::{Project, SELF};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a board reads of one occurrence of its design, but its
/// footprint: all the design decides, so a project that holds the design
/// keeps it (ryueda 21.C).
#[derive(Clone, Debug)]
pub struct OccData {
    /// `s1/u1`.
    pub reference: String,
    pub refdes: Option<String>,
    pub value: Option<String>,
    /// `lib/<alias>/footprint/<id>`, when it has one.
    pub footprint_ref: Option<String>,
    /// The libraries its component and its footprint came from: whose
    /// board rules judge it (ryueda 16.I).
    pub libraries: Vec<String>,
    /// Why its footprint can't be read, when it names one.
    pub footprint_error: Option<Error>,
    /// Each pad number's net, as the board names nets.
    pub nets: BTreeMap<String, String>,
    pub dnp: bool,
    /// A jumper's state and its bridged groups by pad number, empty for
    /// every pad (ryueda 16.E).
    pub jumper: Option<(crate::libcomp::JumperState, Vec<Vec<String>>)>,
    /// How its jumper is made: a solder jumper is copper, not a part to
    /// place or buy (ryueda 16.E).
    pub jumper_kind: Option<crate::libcomp::JumperKind>,
    /// Its library component's assembly corrections, by form (ryueda
    /// 23.F): they override its footprint's.
    pub assembly: BTreeMap<String, i64>,
    /// Each pad of a pin in its symbol that is on no net and not marked
    /// not connected: the pin's number and its ERC reference, by which
    /// `check` keeps one finding (ryueda 16.F).
    pub unconnected: BTreeMap<String, (String, String)>,
}

/// One occurrence of the board's design: its data, shared with the
/// project's memo, and its footprint, borrowed from the project.
#[derive(Clone)]
pub struct Occ<'a> {
    data: Arc<OccData>,
    pub footprint: Option<&'a Footprint>,
    /// The library its footprint was read from: a pinned component's
    /// snapshot, or a library's working tree (#1477: its models are
    /// there, not in the design project).
    pub home: Option<&'a crate::library::Library>,
}

impl<'a> Occ<'a> {
    pub fn new(data: OccData, footprint: Option<&'a Footprint>) -> Occ<'a> {
        Occ {
            data: Arc::new(data),
            footprint,
            home: None,
        }
    }
}

impl std::ops::Deref for Occ<'_> {
    type Target = OccData;
    fn deref(&self) -> &OccData {
        &self.data
    }
}

/// A change to one occurrence copies its data: the memo's stays.
impl std::ops::DerefMut for Occ<'_> {
    fn deref_mut(&mut self) -> &mut OccData {
        Arc::make_mut(&mut self.data)
    }
}

impl std::fmt::Debug for Occ<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Occ")
            .field("reference", &self.reference)
            .field("refdes", &self.refdes)
            .field("value", &self.value)
            .field("footprint_ref", &self.footprint_ref)
            .field("footprint", &self.footprint)
            .field("footprint_error", &self.footprint_error)
            .field("nets", &self.nets)
            .field("dnp", &self.dnp)
            .finish()
    }
}

impl Occ<'_> {
    /// The name a pad reference starts with: the designator, else the
    /// occurrence.
    pub fn label(&self) -> &str {
        self.refdes.as_deref().unwrap_or(&self.reference)
    }
}

/// A flattened reference with the design's prefix (`board:`) dropped.
pub fn local(design: &Id, reference: &str) -> String {
    reference
        .strip_prefix(&format!("{design}:"))
        .unwrap_or(reference)
        .to_owned()
}

/// The footprint an occurrence places, chosen as `netlist` chose it: the
/// component's named one among its library component's, else the first.
/// As the placed component and the footprint it names, which
/// [`Project::placed_footprint_in`] reads.
fn footprint_key(p: &Project, o: &Occurrence) -> Option<(LibRef, LibRef)> {
    o.footprint.as_ref()?;
    let c = p
        .conn
        .blocks
        .get(&o.block)?
        .components
        .get(&o.component)?
        .item
        .as_ref()
        .ok()?;
    let lc = p.libcomp(SELF, &c.of).ok()?;
    let chosen = match &c.footprint {
        Some(f) => lc.footprints.iter().find(|u| &u.footprint == f),
        None => lc.footprints.first(),
    }?;
    Some((c.of.clone(), chosen.footprint.clone()))
}

/// The libraries an occurrence's component and footprint came from.
fn libraries(p: &Project, o: &Occurrence) -> Vec<String> {
    let component = (|| {
        let b = p.conn.blocks.get(&o.block)?;
        let c = b.components.get(&o.component)?.item.as_ref().ok()?;
        c.of.library.as_ref().map(|l| l.to_string())
    })();
    let footprint = (o.footprint.as_deref())
        .and_then(|f| f.strip_prefix("lib/")?.split('/').next())
        .map(str::to_owned);
    let mut out: Vec<String> = component.into_iter().chain(footprint).collect();
    out.sort();
    out.dedup();
    out
}

/// A design's occurrences as [`occurrences`] reads them, kept in the
/// project's memo while the project holds the design (ryueda 21.C): each
/// one's data, and the index of its footprint among `keys`.
pub(crate) struct Held {
    token: DesignToken,
    netlist: Arc<Netlist>,
    keys: Vec<(LibRef, LibRef)>,
    occs: Vec<(Arc<OccData>, Option<usize>)>,
}

impl Held {
    fn of(p: &Project, design: &Id, n: Arc<Netlist>) -> Held {
        let _s = crate::profile::stage("occ.held");
        let mut keys: Vec<(LibRef, LibRef)> = Vec::new();
        let mut at: BTreeMap<(LibRef, LibRef), usize> = BTreeMap::new();
        let mut errors: Vec<Option<Error>> = Vec::new();
        let mut occs = Vec::with_capacity(n.occurrences.len());
        for (c, o) in n.occurrences.iter().enumerate() {
            let mut nets = BTreeMap::new();
            let mut unconnected = BTreeMap::new();
            for (i, pin) in o.pins.iter().enumerate() {
                if let Some(net) = pin.net {
                    for pad in &pin.pads {
                        nets.insert(pad.clone(), local(design, &n.nets[net].id));
                    }
                } else if pin.in_symbol
                    && !pin.nc
                    && pin.ty != Some(crate::symbol::PinType::NoConnect)
                {
                    for pad in &pin.pads {
                        unconnected.insert(pad.clone(), (pin.number.clone(), n.pin_ref(c, i)));
                    }
                }
            }
            let fp = footprint_key(p, o).map(|k| {
                *at.entry(k.clone()).or_insert_with(|| {
                    errors.push(p.placed_footprint(&k.0, &k.1).err());
                    keys.push(k);
                    keys.len() - 1
                })
            });
            let data = OccData {
                reference: local(design, &o.reference),
                refdes: o.refdes.clone(),
                value: o.value.clone(),
                footprint_ref: o.footprint.clone(),
                libraries: libraries(p, o),
                footprint_error: fp.and_then(|i| errors[i].clone()),
                nets,
                dnp: crate::conn::dnp(p, o),
                // Its library component's pin groups, as its pads: none
                // listed, every pin is one group.
                jumper: o.jumper.as_ref().map(|(state, j)| {
                    let groups = if j.groups.is_empty() {
                        vec![
                            o.pins
                                .iter()
                                .flat_map(|pin| pin.pads.iter().cloned())
                                .collect(),
                        ]
                    } else {
                        j.groups
                            .iter()
                            .map(|g| {
                                o.pins
                                    .iter()
                                    .filter(|pin| g.contains(&pin.number))
                                    .flat_map(|pin| pin.pads.iter().cloned())
                                    .collect()
                            })
                            .collect()
                    };
                    (*state, groups)
                }),
                jumper_kind: o.jumper.as_ref().map(|(_, j)| j.kind),
                assembly: o.assembly.clone(),
                unconnected,
            };
            occs.push((Arc::new(data), fp));
        }
        occs.sort_by(|a, b| a.0.reference.cmp(&b.0.reference));
        Held {
            token: DesignToken::of(p),
            netlist: n,
            keys,
            occs,
        }
    }

    /// The occurrences, their footprints read from `p`, which holds the
    /// design they were read from.
    fn occs<'a>(&self, p: &'a Project) -> Vec<Occ<'a>> {
        let fps: Vec<Option<(&'a Footprint, &'a crate::library::Library)>> = self
            .keys
            .iter()
            .map(|(of, r)| p.placed_footprint_in(of, r).ok())
            .collect();
        self.occs
            .iter()
            .map(|(data, fp)| Occ {
                data: Arc::clone(data),
                footprint: fp.and_then(|i| fps[i]).map(|(f, _)| f),
                home: fp.and_then(|i| fps[i]).map(|(_, l)| l),
            })
            .collect()
    }
}

/// The design flattened and each occurrence as the board sees it, sorted
/// by reference. A design that doesn't flatten refuses with its faults,
/// as `netlist` does.
pub fn occurrences<'a>(p: &'a Project, design: &Id) -> Result<(Arc<Netlist>, Vec<Occ<'a>>)> {
    let n = crate::netlist::flattened(p, design)?;
    let held = match p.memo.occs(design) {
        Some(h) if h.token.holds(p) && Arc::ptr_eq(&h.netlist, &n) => h,
        _ => {
            let h = Arc::new(Held::of(p, design, n.clone()));
            p.memo.put_occs(design, h.clone());
            h
        }
    };
    Ok((n, held.occs(p)))
}

/// The occurrence `text` names: an occurrence reference (`s1/u1`, or with
/// the design's prefix), else a designator two occurrences don't share.
pub fn resolve<'o, 'a>(occs: &'o [Occ<'a>], design: &Id, text: &str) -> Result<&'o Occ<'a>> {
    let text_local = local(design, text);
    if let Some(o) = occs.iter().find(|o| o.reference == text_local) {
        return Ok(o);
    }
    let by_refdes: Vec<&Occ> = occs
        .iter()
        .filter(|o| o.refdes.as_deref() == Some(text))
        .collect();
    match by_refdes.as_slice() {
        [one] => Ok(one),
        [] => Err(Error::new(
            Code::NotFound,
            format!(
                "the design has no occurrence or designator {text}; `ryueda board show` lists them"
            ),
        )
        .with("ref", text)),
        many => Err(Error::new(
            Code::BoardRefAmbiguous,
            format!(
                "{} occurrences share designator {text}; name one by its occurrence reference",
                many.len()
            ),
        )
        .with("ref", text)
        .with(
            "occurrences",
            many.iter().map(|o| o.reference.clone()).collect::<Vec<_>>(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occurrences_carry_footprints_and_pad_nets() {
        let (_dir, p) = crate::netlist::tests::project(&[]);
        let design = crate::netlist::one_design(&p, None).unwrap();
        let (_, occs) = occurrences(&p, &design).unwrap();
        let refs: Vec<&str> = occs.iter().map(|o| o.reference.as_str()).collect();
        assert_eq!(refs, ["ch_a/u1", "ch_b/u1", "r1"]);
        let r1 = &occs[2];
        assert!(r1.footprint.is_some(), "{r1:?}");
        assert!(!r1.nets.is_empty());
        assert!(
            occs.iter()
                .flat_map(|o| o.nets.values())
                .all(|n| !n.contains(':') || n.starts_with("rail:")),
            "{occs:?}"
        );
    }

    #[test]
    fn references_and_designators_resolve() {
        let (_dir, p) = crate::netlist::tests::project(&[]);
        let design = crate::netlist::one_design(&p, None).unwrap();
        let (_, occs) = occurrences(&p, &design).unwrap();
        let o = &occs[0];
        assert_eq!(
            resolve(&occs, &design, &o.reference).unwrap().reference,
            o.reference
        );
        let prefixed = format!("{design}:{}", o.reference);
        assert_eq!(
            resolve(&occs, &design, &prefixed).unwrap().reference,
            o.reference
        );
        assert_eq!(
            resolve(&occs, &design, "U1_B").unwrap().reference,
            "ch_b/u1"
        );
        assert_eq!(
            resolve(&occs, &design, "NOPE9").unwrap_err().code,
            Code::NotFound
        );
        let mut twins = occs.clone();
        twins[1].refdes = twins[0].refdes.clone();
        let label = twins[0].refdes.clone().unwrap();
        assert_eq!(
            resolve(&twins, &design, &label).unwrap_err().code,
            Code::BoardRefAmbiguous
        );
    }

    /// The occurrences a project holds equal those a fresh load reads,
    /// are shared by every read while the design holds, and are dropped
    /// when the design moves: a schematic edit is read, even with the old
    /// project's held occurrences and netlist planted in its memo, since
    /// the design token no longer holds (ryueda 21.C).
    #[test]
    fn occurrences_are_held_while_the_design_holds() {
        let (dir, p) = crate::netlist::tests::project(&[]);
        let design = crate::netlist::one_design(&p, None).unwrap();
        let (n, a) = occurrences(&p, &design).unwrap();
        let (_, b) = occurrences(&p, &design).unwrap();
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            assert!(Arc::ptr_eq(&x.data, &y.data), "{x:?} read again");
            assert_eq!(
                x.footprint.map(std::ptr::from_ref),
                y.footprint.map(std::ptr::from_ref)
            );
        }
        let fresh = Project::load(&dir.path().join("board")).unwrap();
        let (_, c) = occurrences(&fresh, &design).unwrap();
        assert_eq!(format!("{a:?}"), format!("{c:?}"));
        let r1 = |occs: &[Occ]| occs.iter().find(|o| o.reference == "r1").unwrap().dnp;
        assert!(!r1(&a));
        let q = crate::netlist::tests::tag(dir.path(), "r1", "dnp");
        q.memo.put(&design, Ok(n));
        q.memo.put_occs(&design, p.memo.occs(&design).unwrap());
        let (_, d) = occurrences(&q, &design).unwrap();
        assert!(r1(&d), "the held occurrences outlived the design");
        let fresh = Project::load(&dir.path().join("board")).unwrap();
        let (_, e) = occurrences(&fresh, &design).unwrap();
        assert_eq!(format!("{d:?}"), format!("{e:?}"));
    }
}
