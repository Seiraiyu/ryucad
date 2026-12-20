//! An import model's flattened netlist, for the import tests (11.D's,
//! shared with 11.E's).

use ryueda::import::model::{Design, Import, Key, To};
use std::collections::{BTreeMap, BTreeSet};

/// The design's flattened netlist: each net's pins as `designator.pin`,
/// by walking the instances from the root (a component's designator its
/// outermost instance's override, else its own).
pub fn netlist(m: &Import) -> BTreeSet<BTreeSet<String>> {
    let d = m.design.as_ref().expect("a design");
    let mut nets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    walk(d, &d.root, &mut Vec::new(), &mut nets);
    nets.into_values().filter(|n| !n.is_empty()).collect()
}

fn resolve(d: &Design, path: &[(Key, Key)], to: &To) -> String {
    // A member of a bus port's bus (plan 18.C) is the parent's bus's
    // member in the same place.
    if let (To::Net(k), Some(((parent_block, inst), rest))) = (to, path.split_last()) {
        let i = &d.blocks[parent_block].instances[inst];
        let child = &d.blocks[&i.of];
        for (pk, port) in &child.ports {
            let Some(j) = port
                .bus
                .as_ref()
                .and_then(|b| child.buses[b].nets.iter().position(|n| n == k))
            else {
                continue;
            };
            if let Some(To::Bus(pb)) = i.ports.get(pk) {
                let net = d.blocks[parent_block].buses[pb].nets[j].clone();
                return resolve(d, rest, &To::Net(net));
            }
        }
    }
    match to {
        To::Net(k) => format!(
            "{:?}/{}",
            path.iter().map(|p| &p.1.key).collect::<Vec<_>>(),
            k.key
        ),
        To::Rail(r) => format!("rail:{r}"),
        To::Nc => format!("nc:{}", path.len()),
        To::Bus(b) => format!("bus:{}", b.key),
        To::Port(p) => match path.split_last() {
            None => format!("root-port:{}", p.key),
            Some(((parent_block, inst), rest)) => {
                let i = &d.blocks[parent_block].instances[inst];
                match i.ports.get(p) {
                    Some(t) => resolve(d, rest, t),
                    None => format!("open:{}:{}", inst.key, p.key),
                }
            }
        },
    }
}

fn walk(
    d: &Design,
    block: &Key,
    path: &mut Vec<(Key, Key)>,
    nets: &mut BTreeMap<String, BTreeSet<String>>,
) {
    let b = &d.blocks[block];
    for (ck, c) in &b.components {
        let des = match path.first() {
            None => c.refdes.clone(),
            Some((rb, inst)) => {
                let mut key: Vec<Key> = path[1..].iter().map(|p| p.1.clone()).collect();
                key.push(ck.clone());
                d.blocks[rb].instances[inst]
                    .overrides
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| c.refdes.clone())
            }
        };
        for (pin, to) in &c.pins {
            nets.entry(resolve(d, path, to))
                .or_default()
                .insert(format!("{des}.{pin}"));
        }
    }
    for (ik, i) in &b.instances {
        path.push((block.clone(), ik.clone()));
        walk(d, &i.of, path, nets);
        path.pop();
    }
}
