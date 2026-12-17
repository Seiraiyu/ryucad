//! Line losses (ryueda 12.D) against their published forms.

use ryu_board::impedance::*;

const PI: f64 = std::f64::consts::PI;

#[test]
fn copper_s_skin_depth_at_a_gigahertz_is_two_micrometres() {
    // δ = 1/√(π·f·μ0·σ): 2.09 µm for copper at 1 GHz (0.066/√f m, the
    // handbooks' rule).
    let d = skin_depth(1e9, COPPER_SIGMA);
    assert!((d - 2.0899e-6).abs() < 1e-9, "{d}");
    assert!((surface_resistance(1e9, COPPER_SIGMA) - 1.0 / (COPPER_SIGMA * d)).abs() < 1e-12);
}

#[test]
fn hammerstad_s_roughness_factor_has_its_published_shape() {
    assert_eq!(hammerstad_roughness(0.0, 1e-6), 1.0);
    // Δ = δ: 1 + (2/π)·atan(1.4).
    let k = hammerstad_roughness(1e-6, 1e-6);
    assert!((k - (1.0 + 2.0 / PI * ryu_math::atan2(1.4, 1.0))).abs() < 1e-12);
    assert!((hammerstad_roughness(1e-3, 1e-6) - 2.0).abs() < 1e-6);
}

#[test]
fn djordjevic_sarkar_reproduces_its_measurement_and_falls_with_frequency() {
    let (er, td) = djordjevic_sarkar(4.3, 0.02, 1e9, 1e9);
    assert!((er - 4.3).abs() < 1e-12 && (td - 0.02).abs() < 1e-12);
    let (lo, _) = djordjevic_sarkar(4.3, 0.02, 1e9, 1e7);
    let (hi, _) = djordjevic_sarkar(4.3, 0.02, 1e9, 1e11);
    assert!(lo > 4.3 && hi < 4.3, "{lo} {hi}");
    // The model's loss tangent is nearly flat over its band: within 10 %
    // from 10 MHz to 10 GHz for these corners.
    for f in [1e7, 1e8, 1e10] {
        let (_, t) = djordjevic_sarkar(4.3, 0.02, 1e9, f);
        assert!((t / 0.02 - 1.0).abs() < 0.1, "{f}: {t}");
    }
}

/// Pozar, Microwave Engineering (4th ed.), eq. 3.198-3.199: a stripline's
/// conductor attenuation in Np/m for W/(b − t) > 0.35, Z0 √εr < 120,
/// and its dielectric attenuation k·tanδ/2.
fn pozar_stripline_alpha_c(w: f64, b: f64, t: f64, er: f64, z0: f64, rs: f64) -> f64 {
    let a = 1.0 + 2.0 * w / (b - t) + (b + t) / (PI * (b - t)) * ryu_math::ln((2.0 * b - t) / t);
    2.7e-3 * rs * er * z0 / (30.0 * PI * (b - t)) * a
}

#[test]
fn a_stripline_s_losses_agree_with_pozar_s_closed_forms() {
    // Pozar's Example 3.5's line: b = 3.2 mm, εr = 2.2, t = 0.01 mm,
    // W = 2.66 mm (50 Ω), at 10 GHz, tanδ = 0.001.
    let (b, t, w, er) = (3.2e-3, 1e-5, 2.66e-3, 2.2);
    let g = Geometry::Stripline {
        h1: (b - t) / 2.0,
        h2: (b - t) / 2.0,
        t,
        er,
    };
    let loss = Loss {
        sigma: COPPER_SIGMA,
        rough_rms: 0.0,
        tan_d: 0.001,
        at_hz: None,
    };
    let f = 1e10;
    let p = g.rlgc(w, &loss, f);
    let z0 = g.line(w).z0;
    let alpha_c = p.r / (2.0 * z0);
    let alpha_d = p.g * z0 / 2.0;
    // Dielectric: k·tanδ/2 = 2π·f·√εr/c·tanδ/2 = 0.155 Np/m.
    let k = 2.0 * PI * f * er.sqrt() / C0;
    assert!(
        (alpha_d / (k * 0.001 / 2.0) - 1.0).abs() < 1e-9,
        "{alpha_d}"
    );
    assert!((alpha_d - 0.155).abs() < 0.001);
    let want = pozar_stripline_alpha_c(w, b, t, er, z0, surface_resistance(f, COPPER_SIGMA));
    assert!(
        (alpha_c / want - 1.0).abs() < 0.1,
        "{alpha_c} against {want}"
    );
    // L and C make the lossless line: √(L/C) = Z0, 1/√(LC) = c0/√εr.
    assert!(((p.l / p.c).sqrt() / z0 - 1.0).abs() < 1e-12);
    assert!((1.0 / (p.l * p.c).sqrt() / (C0 / er.sqrt()) - 1.0).abs() < 1e-12);
}

#[test]
fn a_microstrip_s_conductor_loss_grows_as_root_f_and_with_roughness() {
    let g = Geometry::Microstrip {
        h: 0.2e-3,
        t: 35e-6,
        er: 4.4,
    };
    let smooth = Loss {
        sigma: COPPER_SIGMA,
        rough_rms: 0.0,
        tan_d: 0.02,
        at_hz: None,
    };
    let rough = Loss {
        rough_rms: 1e-6,
        ..smooth
    };
    let w = 0.35e-3;
    let (a, b) = (g.rlgc(w, &smooth, 1e9).x, g.rlgc(w, &smooth, 4e9).x);
    assert!((b / a - 2.0).abs() < 1e-9, "{}", b / a);
    assert!(g.rlgc(w, &rough, 5e9).r > 1.5 * g.rlgc(w, &smooth, 5e9).r);
    // At DC only the strip's resistance: 1/(σ·w·t).
    let dc = g.rlgc(w, &smooth, 0.0);
    assert!((dc.r - 1.0 / (COPPER_SIGMA * w * 35e-6)).abs() < 1e-9);
    assert_eq!((dc.x, dc.g), (0.0, 0.0));
    // Microstrip's filling factor puts less than all the loss tangent in
    // G: g < ω·c·tanδ.
    let p = g.rlgc(w, &smooth, 1e9);
    assert!(p.g < 2.0 * PI * 1e9 * p.c * 0.02);
}

#[test]
fn a_pair_far_apart_loses_as_two_single_lines() {
    let g = Geometry::Microstrip {
        h: 0.2e-3,
        t: 35e-6,
        er: 4.4,
    };
    let loss = Loss {
        sigma: COPPER_SIGMA,
        rough_rms: 0.0,
        tan_d: 0.02,
        at_hz: None,
    };
    let w = 0.2e-3;
    let one = g.rlgc(w, &loss, 1e9);
    let (e, o) = g.pair_rlgc(w, 2e-3, &loss, 1e9);
    for m in [e, o] {
        assert!((m.r / one.r - 1.0).abs() < 0.05, "{} {}", m.r, one.r);
        // Kirschning and Jansen's even mode keeps about 10 % more of its
        // field in the dielectric than the single line at s/h = 10.
        assert!((m.g / one.g - 1.0).abs() < 0.15, "{} {}", m.g, one.g);
    }
    // Each mode's L and C make its impedance.
    let c = g.coupled(w, 0.15e-3);
    let (e, o) = g.pair_rlgc(w, 0.15e-3, &loss, 1e9);
    assert!(((o.l / o.c).sqrt() / c.odd - 1.0).abs() < 1e-12);
    assert!(((e.l / e.c).sqrt() / c.even - 1.0).abs() < 1e-12);
}
