//! A footprint's model where the board puts it, in metres: the one
//! meaning both products give KiCad's model transform (design 1037).
//! A model point is turned about x, then y, then z by the footprint's
//! `rotation_mdeg` negated (KiCad's angles turn clockwise looking down
//! each axis), moved by its `offset_nm` (KiCad's model frame is y up and
//! z out of the board, so the numbers are used as written), then placed
//! as the part is: turned over about the board's x axis when on the
//! bottom (y and z reversed, its z from the board's bottom face), turned
//! by the part's rotation, and moved to the part's place. Deterministic
//! (`ryu-math`'s `sin_cos`); a quarter turn is exact. `tests/kicad.rs`
//! holds it to KiCad 9.0.8's own export (plan 1183 Task 6).

use crate::{Frame, Model, Part, Side};

/// A rigid motion: `p -> r p + t`, metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub r: [[f64; 3]; 3],
    pub t: [f64; 3],
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        r: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        t: [0.0; 3],
    };

    /// Where `p` goes.
    pub fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        let mut out = self.t;
        for (i, o) in out.iter_mut().enumerate() {
            for (j, pj) in p.iter().enumerate() {
                *o += self.r[i][j] * pj;
            }
        }
        out
    }

    /// `self` after `first`.
    pub fn after(&self, first: &Pose) -> Pose {
        let mut r = [[0.0; 3]; 3];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = (0..3).map(|k| self.r[i][k] * first.r[k][j]).sum();
            }
        }
        Pose {
            r,
            t: self.apply(first.t),
        }
    }

    fn translation(t: [f64; 3]) -> Pose {
        Pose {
            t,
            ..Pose::IDENTITY
        }
    }

    /// A turn of `mdeg` millidegrees about axis `axis` (0, 1, 2),
    /// counterclockwise looking down it; quarter turns exact.
    fn turn(axis: usize, mdeg: i64) -> Pose {
        let m = mdeg.rem_euclid(360_000);
        let (s, c) = match m {
            0 => (0.0, 1.0),
            90_000 => (1.0, 0.0),
            180_000 => (0.0, -1.0),
            270_000 => (-1.0, 0.0),
            _ => ryu_math::sin_cos(m as f64 * std::f64::consts::PI / 180_000.0),
        };
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut r = Pose::IDENTITY.r;
        r[a][a] = c;
        r[a][b] = -s;
        r[b][a] = s;
        r[b][b] = c;
        Pose { r, t: [0.0; 3] }
    }
}

const NM: f64 = 1e-9;

/// The model of `m` where `part` puts it on a board `thickness_nm`
/// thick, with the board's top face at z = 0; `None` when the model is
/// scaled (ryucad's placements are rigid).
pub fn model_pose(part: &Part, m: &Model, thickness_nm: i64) -> Option<Pose> {
    if m.scale_ppm != [1_000_000; 3] {
        return None;
    }
    // Negated after reducing to a turn, so no angle overflows.
    let neg = |a: i64| -a.rem_euclid(360_000);
    let rot = Pose::turn(2, neg(m.rotation_mdeg[2]))
        .after(&Pose::turn(1, neg(m.rotation_mdeg[1])))
        .after(&Pose::turn(0, neg(m.rotation_mdeg[0])));
    let o = m.offset_nm;
    let local =
        Pose::translation([o[0] as f64 * NM, o[1] as f64 * NM, o[2] as f64 * NM]).after(&rot);
    let side = match part.side {
        Side::Top => Pose::IDENTITY,
        Side::Bottom => Pose::translation([0.0, 0.0, -(thickness_nm as f64) * NM])
            .after(&Pose::turn(0, 180_000)),
    };
    let place = Pose::translation([part.at[0] as f64 * NM, part.at[1] as f64 * NM, 0.0])
        .after(&Pose::turn(2, part.rotation_mdeg));
    Some(place.after(&side).after(&local))
}

/// A matrix entry within `2^-26` of 0 or ±1 is that value: the
/// quaternion's 2^-30 rounding moves its entries by less.
fn snap(v: f64) -> f64 {
    const NEAR: f64 = 1.0 / (1u64 << 26) as f64;
    for t in [0.0, 1.0, -1.0] {
        if (v - t).abs() < NEAR {
            return t;
        }
    }
    v
}

/// A document's `frame` as a pose: its origin, and its unit quaternion
/// (`[w, x, y, z]` in parts per 2^30) as a rotation matrix, exact for
/// the identity and quarter turns.
pub fn frame_pose(f: &Frame) -> Pose {
    let q = f.rotation_q30.map(|v| v as f64);
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let [w, x, y, z] = q.map(|v| v / n);
    let r = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
    .map(|row| row.map(snap));
    let o = f.origin_nm;
    Pose {
        r,
        t: [o[0] as f64 * NM, o[1] as f64 * NM, o[2] as f64 * NM],
    }
}

/// The frame a pose is, for a document: its rotation as a unit quaternion
/// in parts per 2^30 (Shepperd's method, from the largest of the four
/// squares so nothing cancels; `w >= 0`), its translation in nanometres.
/// `frame_pose` gives it back, exactly for the identity and quarter turns.
pub fn frame_of(p: &Pose) -> Frame {
    let r = p.r;
    let tr = r[0][0] + r[1][1] + r[2][2];
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [
            0.25 * s,
            (r[2][1] - r[1][2]) / s,
            (r[0][2] - r[2][0]) / s,
            (r[1][0] - r[0][1]) / s,
        ]
    } else if r[0][0] > r[1][1] && r[0][0] > r[2][2] {
        let s = (1.0 + r[0][0] - r[1][1] - r[2][2]).sqrt() * 2.0;
        [
            (r[2][1] - r[1][2]) / s,
            0.25 * s,
            (r[0][1] + r[1][0]) / s,
            (r[0][2] + r[2][0]) / s,
        ]
    } else if r[1][1] > r[2][2] {
        let s = (1.0 + r[1][1] - r[0][0] - r[2][2]).sqrt() * 2.0;
        [
            (r[0][2] - r[2][0]) / s,
            (r[0][1] + r[1][0]) / s,
            0.25 * s,
            (r[1][2] + r[2][1]) / s,
        ]
    } else {
        let s = (1.0 + r[2][2] - r[0][0] - r[1][1]).sqrt() * 2.0;
        [
            (r[1][0] - r[0][1]) / s,
            (r[0][2] + r[2][0]) / s,
            (r[1][2] + r[2][1]) / s,
            0.25 * s,
        ]
    };
    let sign = if q[0] < 0.0 { -1.0 } else { 1.0 };
    let unit = (1u64 << 30) as f64;
    Frame {
        origin_nm: p.t.map(|v| (v / NM).round() as i64),
        rotation_q30: q.map(|v| (sign * v * unit).round() as i64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Model, ModelRef, Part, Side};

    fn part(at: [i64; 2], rot: i64, side: Side) -> Part {
        Part {
            designator: "U1".into(),
            value: String::new(),
            footprint: "f".into(),
            at,
            rotation_mdeg: rot,
            side,
            dnp: false,
            models: vec![],
        }
    }

    fn model(offset: [i64; 3], rot: [i64; 3]) -> Model {
        Model {
            model: ModelRef::Step {
                file: "models/a.step".into(),
                blake3: "x".into(),
            },
            offset_nm: offset,
            rotation_mdeg: rot,
            scale_ppm: [1_000_000; 3],
        }
    }

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-12)
    }

    #[test]
    fn a_plain_model_sits_at_its_part() {
        let p = model_pose(
            &part([5_000_000, 2_000_000], 0, Side::Top),
            &model([0; 3], [0; 3]),
            1_600_000,
        )
        .unwrap();
        assert!(close(p.apply([0.0, 0.0, 0.0]), [0.005, 0.002, 0.0]));
        assert!(close(p.apply([0.001, 0.0, 0.0]), [0.006, 0.002, 0.0]));
    }

    #[test]
    fn a_quarter_turned_part_turns_its_model_counterclockwise() {
        let p = model_pose(
            &part([0, 0], 90_000, Side::Top),
            &model([0; 3], [0; 3]),
            1_600_000,
        )
        .unwrap();
        assert!(close(p.apply([0.001, 0.0, 0.0]), [0.0, 0.001, 0.0]));
        assert_eq!(p.r[0][0], 0.0, "a quarter turn is exact");
    }

    #[test]
    fn a_bottom_part_hangs_below_the_board_turned_over_about_x() {
        let p = model_pose(
            &part([0, 0], 0, Side::Bottom),
            &model([0; 3], [0; 3]),
            1_600_000,
        )
        .unwrap();
        // Turned over about the board's x axis: y and z reversed, from
        // the board's bottom face.
        assert!(close(
            p.apply([0.001, 0.002, 0.001]),
            [0.001, -0.002, -0.0016 - 0.001]
        ));
    }

    #[test]
    fn a_model_is_turned_then_offset() {
        let p = model_pose(
            &part([0, 0], 0, Side::Top),
            &model([1_000_000, 0, 0], [0, 0, 90_000]),
            1_600_000,
        )
        .unwrap();
        // KiCad's 90 about z is clockwise: (1, 0, 0) mm turned to
        // (0, -1, 0), then moved 1 mm in x.
        assert!(close(p.apply([0.001, 0.0, 0.0]), [0.001, -0.001, 0.0]));
    }

    #[test]
    fn an_extreme_angle_turns_and_never_overflows() {
        for a in [i64::MIN, i64::MAX, -1, 359_999] {
            let p = model_pose(
                &part([0, 0], i64::MIN, Side::Top),
                &model([0; 3], [a, a, a]),
                1_600_000,
            );
            assert!(
                p.is_some_and(|p| p.r.iter().flatten().all(|v| v.is_finite())),
                "{a}"
            );
        }
    }

    #[test]
    fn a_scaled_model_has_no_rigid_pose() {
        let mut m = model([0; 3], [0; 3]);
        m.scale_ppm = [2_000_000, 1_000_000, 1_000_000];
        assert_eq!(model_pose(&part([0, 0], 0, Side::Top), &m, 1_600_000), None);
    }

    #[test]
    fn a_frame_of_a_pose_gives_the_pose_back() {
        let exact = [
            Pose::IDENTITY,
            Pose::turn(2, 90_000),
            Pose::turn(2, 180_000),
            Pose::turn(2, 270_000),
            Pose::turn(0, 180_000),
            Pose::turn(1, 90_000).after(&Pose::turn(0, 270_000)),
        ];
        for p in exact {
            let back = frame_pose(&frame_of(&p));
            assert_eq!(back.r, p.r, "{p:?}");
        }
        let odd = Pose::turn(2, 30_000)
            .after(&Pose::turn(1, 20_000))
            .after(&Pose::turn(0, 10_000));
        let back = frame_pose(&frame_of(&odd));
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (back.r[i][j] - odd.r[i][j]).abs() < 1e-9,
                    "{back:?} {odd:?}"
                );
            }
        }
        let moved = Pose {
            r: Pose::IDENTITY.r,
            t: [0.001, 0.002, 0.003],
        };
        assert_eq!(
            frame_of(&moved).origin_nm,
            [1_000_000, 2_000_000, 3_000_000]
        );
        assert_eq!(
            frame_of(&Pose::turn(2, 90_000)).rotation_q30,
            [759_250_125, 0, 0, 759_250_125]
        );
    }

    #[test]
    fn a_frame_places_by_its_quaternion() {
        let id = frame_pose(&Frame {
            origin_nm: [1_000_000, 2_000_000, 3_000_000],
            rotation_q30: [1 << 30, 0, 0, 0],
        });
        assert!(close(id.apply([0.0; 3]), [0.001, 0.002, 0.003]));
        assert_eq!(id.r, Pose::IDENTITY.r);
        let quarter = frame_pose(&Frame {
            origin_nm: [0; 3],
            rotation_q30: [759_250_125, 0, 0, 759_250_125],
        });
        assert!(close(quarter.apply([0.001, 0.0, 0.0]), [0.0, 0.001, 0.0]));
    }
}
