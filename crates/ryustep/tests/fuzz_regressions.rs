//! Inputs the `step` fuzz target found, replayed (ryucad plan 51.E).

use ryukei::name::OpKey;
use ryustep::{ImportError, ReadOptions, read};

/// #1650: OCCT's file with `#81=OFFSET_SURFACE('',#81,1.,.F.)`, an
/// offset whose basis is itself, overflowed the stack under ASan. The
/// chain is a reference cycle, which fails only the body that needs it.
#[test]
fn an_offset_of_itself_is_a_reference_cycle() {
    let data =
        include_bytes!("../../../fuzz/corpus/step/crash-bc8f9691a6a70967616c2a1ad4a39cc2d6266d6f");
    let opts = ReadOptions {
        key: OpKey(1),
        heal: Default::default(),
    };
    let model = read(data, &opts).expect("the file reads");
    let cycles = model
        .bodies
        .iter()
        .filter(|b| matches!(b.result, Err(ImportError::ReferenceCycle { .. })))
        .count();
    assert_eq!(
        cycles,
        1,
        "{:?}",
        model
            .bodies
            .iter()
            .map(|b| b.result.as_ref().err())
            .collect::<Vec<_>>()
    );
}
