//! Scratch (#2803): the slow boolean of runaway_finds_end_under_the_caps alone: its time and its work.
use ryukei::boolean::boolean_with;
use ryukei::name::OpKey;
use ryukei::work::Work;
#[test]
fn one() {
    let hex = concat!("01000000000000090a00000000ffffffffffffffffffffffffffffffffffffffffffffff",
        "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        "ffffffffffffffffffffffffffffffffffffffffffff0000000000000000000000000000",
        "000000000500000000",
    );
    let data: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
    let case = ryukei_testkit::boolean_bytes::general_case(&data[1..]).expect("operands");
    let w = Work::unlimited();
    let t = std::time::Instant::now();
    let got = boolean_with(OpKey(9), case.op, &case.target, &case.tools(), &w);
    println!("ONE {:.1} s spent {} projections {} {:?}", t.elapsed().as_secs_f64(), w.spent(), w.projections(), got.map(|(b, _)| b.faces().count()));
}
