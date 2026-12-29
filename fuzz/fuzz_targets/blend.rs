//! Blends from bytes ([`ryukei_testkit::blend_bytes`]): an odd first byte
//! takes the rest as a case on spline faces (`spline_case`), one that is
//! 2 modulo 4 as a fillet past half a rim's radius (`band_case`, #1782),
//! one that is 4 modulo 8 as edges kinked within a blend's reach
//! (`kink_case`, #1786), one that is 8 modulo 16 as an end across a
//! smooth run (`run_case`, #1786), one that is 16 modulo 32 as a gusset's
//! capped trims (`gusset_case`, #1816), one that is 32 modulo 64 as a
//! fillet past half an ellipse's curvature (`pipe_band_case`, #1835), one
//! that is 64 modulo 128 as a fillet at its arcs' own radius
//! (`still_case`, #1826), and one that is 0 modulo 128 as a case on the
//! body as it is made (`blend_case`). Every result must
//! be a typed refusal ([`Error::InvalidBlend`]), or a body that passes the
//! checker, doesn't cross or overlap itself, and meshes with no faults.
//! The blend, its checks and its mesh share one
//! [`ryukei_testkit::FUZZ_BUDGET`] and are cancelled at
//! [`ryukei_testkit::FUZZ_DEADLINE`]; past either is a typed refusal.
//! Any panic, and any other error, is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryukei::Error;
use ryukei::blend::blend_with;
use ryukei::check::{Fault, check, check_intersections_with};
use ryukei::mesh::{MeshParams, check_mesh, tessellate_with};
use ryukei::name::OpKey;
use ryukei_testkit::blend_bytes::{
    band_case, blend_case, gusset_case, kink_case, pipe_band_case, run_case, spline_case,
    still_case,
};

fuzz_target!(|data: &[u8]| {
    let Some((&first, rest)) = data.split_first() else {
        return;
    };
    let case = match first % 8 {
        1 | 3 | 5 | 7 => spline_case(rest),
        2 | 6 => band_case(rest),
        4 => kink_case(rest),
        _ if first % 16 == 8 => run_case(rest),
        _ if first % 32 == 16 => gusset_case(rest),
        _ if first % 64 == 32 => pipe_band_case(rest),
        _ if first % 128 == 64 => still_case(rest),
        _ => blend_case(rest),
    };
    let Some(case) = case else {
        return;
    };
    ryukei_testkit::fuzz_case(|work| {
        let made = work.run(|w| blend_with(OpKey(0xb1e), &case.body, &case.blends, w));
        let body = match made {
            Ok((body, _)) => body,
            Err(Error::InvalidBlend(_) | Error::BudgetExceeded { .. } | Error::Cancelled) => {
                return;
            }
            Err(e) => panic!("unexpected {e:?}"),
        };
        assert_eq!(check(&body), []);
        let faults = match work.run(|w| check_intersections_with(&body, w)) {
            Ok(faults) => faults,
            Err(Error::BudgetExceeded { .. } | Error::Cancelled) => return,
            Err(e) => panic!("unexpected {e:?}"),
        };
        for fault in faults {
            assert!(matches!(fault, Fault::CannotCheck { .. }), "{fault:?}");
        }
        let params = MeshParams {
            max_triangles: 200_000,
            ..MeshParams::new(1e-2, 0.5)
        };
        match work.run(|w| tessellate_with(&body, &params, w)) {
            Ok(m) => {
                assert_eq!(m.faults, []);
                assert_eq!(check_mesh(&body, &m), Ok(()));
            }
            Err(Error::MeshTooLarge { .. } | Error::BudgetExceeded { .. } | Error::Cancelled) => {}
            Err(e) => panic!("unexpected {e:?}"),
        }
    });
});
