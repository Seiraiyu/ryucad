//! A netlist using a vendor-style model file, read and flattened end to
//! end: includes, library sections, continuations, comments, PSpice's
//! `PARAMS:`, `VALUE` and `TABLE`, and SPICE2's `POLY`.

use ryu_spice::analysis::Analysis;
use ryu_spice::circuit::FlatKind;
use ryu_spice::flatten::{Overrides, flatten};
use ryu_spice::netlist::{ParseOptions, parse};

const MODELS: &[u8] = b"* RYU_OPAMP: a macromodel written for ryu-spice's tests\n\
.SUBCKT RYU_OPAMP in+ in- vcc vee out PARAMS: GAIN=1e5 RO=75\n\
* the input stage\n\
Rin in+ in- 10Meg\n\
E1 int 0 VALUE = { LIMIT(GAIN*V(in+,in-), V(vee), V(vcc)) }\n\
Ro int out {RO} ; output resistance\n\
D1 out vcc DLIM\n\
D2 vee out DLIM\n\
.model DLIM D(IS=1e-14\n\
+ N=1.0)\n\
.ENDS RYU_OPAMP\n\
.lib TT\n\
.model QTYP NPN (IS=6.734f BF=416.4)\n\
.endl\n\
.lib FF\n\
.model QTYP NPN (IS=6.734f BF=600)\n\
.endl\n";

const DECK: &[u8] = b"inverting amplifier\n\
.include \"ryu_opamp.lib\"\n\
.lib ryu_opamp.lib TT\n\
.param rf=100k rin={rf/10}\n\
VCC vcc 0 15\n\
VEE vee 0 -15\n\
VIN in 0 DC 0.1 AC 1 SIN(0 0.1 1k)\n\
R1 in inv {rin}\n\
R2 inv out {rf}\n\
XU1 0 inv vcc vee out RYU_OPAMP GAIN=2e5\n\
Q1 c b 0 QTYP\n\
G1 c 0 TABLE {V(out)} = (-15, -1m) (15, 1m)\n\
F1 b 0 POLY(2) VCC VEE 0 1m 2m\n\
.op\n\
.ac dec 10 1 1meg\n\
.tran 10u 5m\n\
.print tran v(out)\n\
.end\n";

fn files(path: &str, _: Option<&str>) -> Option<Vec<u8>> {
    (path == "ryu_opamp.lib").then(|| MODELS.to_vec())
}

#[test]
fn an_amplifier_with_a_vendor_model_reads_and_flattens() {
    let c = parse(
        DECK,
        &ParseOptions {
            title: true,
            include: &files,
        },
    )
    .unwrap();
    assert_eq!(c.title, "inverting amplifier");
    assert_eq!(c.analyses.len(), 3);
    assert!(matches!(c.analyses[1].0, Analysis::Ac(_)));
    assert_eq!(c.warnings.len(), 1);
    assert_eq!(c.subckts[0].name, "ryu_opamp");
    assert_eq!(c.subckts[0].models[0].params.len(), 2);

    let f = flatten(&c, &Overrides::default()).unwrap();
    let names: Vec<&str> = f.elements.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "vcc", "vee", "vin", "r1", "r2", "xu1.rin", "xu1.e1", "xu1.ro", "xu1.d1", "xu1.d2",
            "q1", "g1", "f1"
        ]
    );
    assert_eq!(
        f.nodes,
        ["0", "vcc", "vee", "in", "inv", "out", "xu1.int", "c", "b"]
    );
    let kind = |n: &str| &f.elements.iter().find(|e| e.name == n).unwrap().kind;
    assert_eq!(*kind("r1"), FlatKind::R { a: 3, b: 4, r: 1e4 });
    assert_eq!(
        *kind("xu1.ro"),
        FlatKind::R {
            a: 6,
            b: 5,
            r: 75.0
        }
    );
    let FlatKind::B { expr, voltage, .. } = kind("xu1.e1") else {
        panic!()
    };
    assert!(*voltage);
    assert_eq!(
        *expr,
        ryu_spice::expr::parse("limit(2e5*V(0, inv), V(vee), V(vcc))").unwrap()
    );
    let FlatKind::D { model, .. } = kind("xu1.d1") else {
        panic!()
    };
    assert_eq!((model.get("is"), model.get("n")), (Some(1e-14), Some(1.0)));
    let FlatKind::Q { model, s, .. } = kind("q1") else {
        panic!()
    };
    assert_eq!((model.get("bf"), *s), (Some(416.4), 0));
    let FlatKind::V { src, .. } = kind("vin") else {
        panic!()
    };
    assert_eq!((src.dc, src.ac_mag), (0.1, 1.0));
    // F1's POLY over two currents: 0 + 1m·I(vcc) + 2m·I(vee).
    let FlatKind::B { expr, voltage, .. } = kind("f1") else {
        panic!()
    };
    assert!(!*voltage);
    let c = expr
        .compile(&|_| None, &|s| match s {
            "vcc" => Some(10),
            "vee" => Some(11),
            _ => None,
        })
        .unwrap();
    let mut g = [0.0; 2];
    let mut x = [0.0; 12];
    x[10] = 2.0;
    x[11] = 3.0;
    assert_eq!(c.eval(&x, 0.0, &mut g), 1e-3 * 2.0 + 2e-3 * 3.0);
    assert_eq!(g, [1e-3, 2e-3]);
}
