use super::*;
use crate::geom::Vector3;
fn case(c: &[f64; 8]) -> (Body, Body) {
    let cone = crate::primitive::cone(OpKey(1), c[0], c[1], &Rigid::IDENTITY)
        .unwrap()
        .0;
    let b = crate::primitive::block(
        OpKey(2),
        c[2],
        c[3],
        c[4],
        &Rigid::translation(Vector3::new(c[5], c[6], c[7])),
    )
    .unwrap()
    .0;
    (cone, b)
}
#[test]
fn zz_dump() {
    let cs = [[
        0.1,
        0.03,
        0.0028,
        0.0008,
        0.4 * (0.03 * (1.0 - 0.8)),
        0.8 * 0.1 - 0.0028,
        -0.2 * 0.0008,
        0.03 * (1.0 - 0.8) - 0.4 * (0.03 * (1.0 - 0.8)) - 60e-9,
    ]];
    for c in &cs {
        println!("=== {c:?}");
        let (cone, b) = case(c);
        let tools = [Tool {
            key: ToolKey(1),
            body: &b,
            place: Rigid::IDENTITY,
        }];
        let m = &Meter::free();
        let ops = place::operands(&cone, &tools).unwrap();
        for f in ops[1].faces() {
            println!(
                " box face {f:?} {:?}",
                ops[1].surfaces[ops[1].faces[f].surface]
            );
        }
        let mut table =
            table::build_capped(&ops, table::Scope::Operands, None, None, None, m).unwrap();
        for (g, e) in table.edges.iter().enumerate() {
            if e.members
                .iter()
                .any(|m| matches!(m, table::Member::Stretch { .. }))
                || table.suspect.contains(&g)
            {
                let mid = e.curve.point((e.interval[0] + e.interval[1]) / 2.0);
                println!(
                    " ge{g} v{}-{} sus {} len {:.3e} tol {:.1e} mid {mid:?} {:?}",
                    e.start,
                    e.end,
                    table.suspect.contains(&g),
                    e.curve
                        .point(e.interval[0])
                        .distance(e.curve.point(e.interval[1])),
                    e.tolerance,
                    e.members
                );
            }
        }
        for (g, v) in table.vertices.iter().enumerate() {
            println!(" gv{g} {v:?}");
        }
        for (f, w) in &table.faces {
            println!(" face {f:?} loops {:?} interior {:?}", w.loops, w.interior);
        }
        let pieces = crate::split::split_all(&ops, &table, m).unwrap();
        table.suspect.clear();
        let classes = classify::classify(&ops, &table, &pieces, m).unwrap();
        for (p, c) in pieces.iter().zip(&classes) {
            println!(" piece {:?} {:?} -> {c:?}", p.face, p.loops);
        }
    }
}
#[test]
fn zz_six() {
    let cs = [
        [
            0.1,
            0.04624173064532193,
            0.0001659202751571061,
            0.0001241938939150163,
            0.006204897220011764,
            0.03274211394609792,
            -2.483877878300326e-5,
            0.03102448710005882,
        ],
        [
            0.1,
            0.023010208670266895,
            0.0003437101904328223,
            0.0006326435629442164,
            0.0013288334009762858,
            0.07078142344007257,
            -0.0003163217814721082,
            0.006644197004881429,
        ],
        [
            0.01,
            0.002519340271858545,
            0.0010662395738868127,
            4.5001860764681135e-5,
            8.270372937014658e-7,
            0.006717246562762436,
            -4.5001860764681135e-5,
            0.0008260372937014658,
        ],
    ];
    for c in &cs {
        let (cone, b) = case(c);
        let tools = [Tool {
            key: ToolKey(1),
            body: &b,
            place: Rigid::IDENTITY,
        }];
        for op in [BooleanOp::Unite, BooleanOp::Intersect, BooleanOp::Subtract] {
            println!(
                "{op:?} {:?}",
                boolean(OpKey(100), op, &cone, &tools)
                    .map(|x| x.0.faces().count())
                    .map_err(|e| format!("{e:?}").chars().take(30).collect::<String>())
            );
        }
    }
}
#[test]
fn zz_37() {
    for l in std::fs::read_to_string("/tmp/s2344/w37.txt")
        .unwrap()
        .lines()
    {
        let w: Vec<f64> = l
            .replace("e-", " -")
            .replace(|c: char| c.is_alphabetic(), " ")
            .split_whitespace()
            .map(|x| x.parse().unwrap())
            .collect();
        let (r, h, fx, e) = (w[0], w[1], w[2], w[3]);
        let (ww, d, off) = if fx == 0.8 {
            (0.0028, 0.0008, 0.2)
        } else if fx == 0.6 {
            (0.002, 0.002, 0.5)
        } else {
            (0.003, 0.001, 0.35)
        };
        let top = h * (1.0 - fx);
        let lz = 0.4 * top;
        let (cone, b) = case(&[r, h, ww, d, lz, fx * r, -off * d, top - lz + e * 1e-9]);
        let tools = [Tool {
            key: ToolKey(1),
            body: &b,
            place: Rigid::IDENTITY,
        }];
        let m = &Meter::free();
        let look = || {
            boolean_look_in(OpKey(100), BooleanOp::Unite, &cone, &tools, None, &[], m)
                .map(|x| x.0.faces().count())
                .map_err(|e| format!("{e:?}").chars().take(30).collect::<String>())
        };
        println!("Z {l} first {:?} second {:?}", look(), m.second_look(look));
    }
}
