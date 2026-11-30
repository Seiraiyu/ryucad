//! The rollup against a naive one, on seeded random DAGs: each item's
//! effective status recomputed from scratch, recursively, with no memo.

use ryuplm::compliance::Status;

fn naive(cat: &ryuplm::load::Catalogue, id: &ryuplm::id::Id) -> Status {
    let it = &cat.items[id];
    if let Some(d) = it.compliance.get("rohs") {
        return d.status;
    }
    if it.bom.is_empty() {
        return Status::Unknown;
    }
    Status::worst(it.bom.iter().map(|l| naive(cat, &l.item.item)))
}

#[test]
fn the_rollup_is_the_naive_one_on_seeded_dags() {
    for seed in 0..200u64 {
        let files = ryuplm::testing::random_dag(seed, 40);
        let cat = ryuplm::load::Catalogue::load(&files).unwrap();
        let world = ryuplm::rollup::World::alone(&cat);
        let r = ryuplm::rollup::of(
            &world,
            &mut ryuplm::reps::Fixed::default(),
            &ryuplm::reps::At::Working,
        );
        for id in cat.items.keys() {
            assert_eq!(
                r.standing(id, 0).effective,
                naive(&cat, id),
                "seed {seed}, item {id}"
            );
        }
    }
}
