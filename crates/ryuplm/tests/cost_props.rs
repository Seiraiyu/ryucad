//! Rolled BOM sums against a naive recomputation on seeded random DAGs:
//! each item's sum recomputed from scratch, recursively, with no memo,
//! and the walk's memo never counting a child twice.

use ryuplm::costing::{Money, Sum, Walk};
use ryuplm::decimal::Dec;
use ryuplm::load::Catalogue;
use ryuplm::reps::{At, Fixed};

/// An item's BOM sum, rolled, from scratch.
fn naive(cat: &Catalogue, id: &ryuplm::id::Id) -> Sum {
    let mut s = Sum::default();
    for l in &cat.items[id].bom {
        let child = &cat.items[&l.item.item];
        let q = Dec::parse(&l.quantity).unwrap();
        if let Some(c) = &child.cost {
            let cur = c.currency_in(cat).unwrap().to_owned();
            let (e, r) = c.extended(&q);
            s.money.add(&Money::one(&cur, e, r));
        } else if !child.bom.is_empty() {
            let below = naive(cat, &l.item.item);
            s.money.add(&below.money.times(&q));
            s.no_cost += below.no_cost;
        } else {
            s.no_cost += 1;
        }
    }
    s
}

#[test]
fn rolled_sums_are_the_naive_ones_on_seeded_dags() {
    for seed in 0..200u64 {
        let files = ryuplm::testing::random_cost_dag(seed, 40);
        let cat = Catalogue::load(&files).unwrap();
        let world = ryuplm::rollup::World::alone(&cat);
        let mut w = Walk::new(&world, true);
        for id in cat.items.keys() {
            let (_, got) = w.bom(
                &(cat.manifest.project.clone(), id.clone()),
                &mut Fixed::default(),
                &At::Working,
            );
            assert_eq!(got, naive(&cat, id), "seed {seed}, item {id}");
        }
    }
}
