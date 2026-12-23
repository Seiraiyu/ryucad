//! `sim nets` (22.E, #1537 item 2): a design's nets in the form a
//! testbench takes them (`sda`, `rail:gnd`), with their names, whether
//! each is a rail and its voltage, whether it is ground (a rail whose
//! voltage reads as 0 V), and which parts left out of a testbench's
//! circuit touch it: what an agent needs to write `at`, `net` and
//! `ground` without trial and error. Nets are listed by reference.

use crate::error::Result;
use crate::project::Project;
use ryu_doc::units::Dim;
use serde_json::{Value, json};

/// `sim.nets`: design `design` (by ID or name; the only one when
/// absent), cut to block occurrence `scope` when given.
pub fn nets(p: &Project, design: Option<&str>, scope: Option<&str>) -> Result<Value> {
    let d = crate::netlist::one_design(p, design)?;
    let n = crate::netlist::flattened(p, &d)?;
    let left = super::circuit::left_out_by_net(p, &n, &d, scope);
    let prefix = scope.map(|s| format!("{s}/"));
    let mut out = Vec::new();
    for (i, net) in n.nets.iter().enumerate() {
        let local = crate::board::occ::local(&d, &net.id);
        if let Some(pre) = &prefix {
            let inside = net.members.iter().any(|(o, _)| {
                crate::board::occ::local(&d, &n.occurrences[*o].reference).starts_with(pre.as_str())
            });
            if !inside {
                continue;
            }
        }
        let voltage = net.voltages.first().map(|(v, _)| v.clone());
        let ground = net.rail.is_some()
            && voltage
                .as_deref()
                .and_then(|v| super::value::read(v, Dim::VOLTAGE))
                .is_some_and(|v| v.mantissa() == 0);
        let mut v =
            json!({"net": local, "name": net.name, "rail": net.rail.is_some(), "ground": ground});
        if let Some(x) = voltage {
            v["voltage"] = json!(x);
        }
        let parts: Vec<Value> = left
            .get(&i)
            .map(|l| l.iter().map(super::refusal::LeftOut::json).collect())
            .unwrap_or_default();
        v["left_out"] = json!(parts);
        out.push(v);
    }
    // By reference, as an agent looks one up.
    out.sort_by(|a, z| a["net"].as_str().cmp(&z["net"].as_str()));
    Ok(json!({"design": d, "nets": out, "revision": p.revision}))
}
