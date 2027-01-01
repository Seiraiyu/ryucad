//! IPC-2581 from any writer (ryueda 11.E): the bytes as a whole file, and
//! as one element's attributes swapped into a fixture (the first byte
//! picks the element), and as the artwork of a negative plane (ryueda
//! 16.K), each parsed by `ryu_ipc2581::parse` and imported by
//! `ryueda::ipc2581::read` over a file of this process's. Each gives a
//! value or a typed fault; any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_session::job::Job;
use std::path::PathBuf;
use std::sync::OnceLock;

const FIXTURES: [&str; 2] = [
    include_str!("../../crates/ryueda/tests/data/ipc2581/allegro-small.xml"),
    include_str!("../../crates/ryueda/tests/data/ipc2581/capture-small.xml"),
];

fn file() -> &'static PathBuf {
    static F: OnceLock<PathBuf> = OnceLock::new();
    F.get_or_init(|| {
        std::env::temp_dir().join(format!("ryueda-fuzz-ipc2581-{}.xml", std::process::id()))
    })
}

fn read(text: &str) {
    let _ = ryu_ipc2581::parse::parse(text);
    std::fs::write(file(), text).unwrap();
    let _ = ryueda::ipc2581::read(file(), &Job::default());
}

/// The first fixture with its bottom layer a negative plane drawn from
/// `bytes`: outlines, lines, plain clearances and flashes that join it, on
/// a grid that runs past the board's edge.
fn negative(bytes: &[u8]) -> String {
    let mut sets = String::new();
    let at = |b: u8| {
        let (x, y) = (f64::from(b % 16), f64::from(b / 16));
        (x * 0.15 - 0.1, y * 0.12 - 0.1)
    };
    for d in bytes.chunks_exact(4).take(24) {
        let net = ["GND", "VO", "SIG"][usize::from(d[0] / 4) % 3];
        let ((x, y), (u, v)) = (at(d[1]), at(d[2]));
        sets.push_str(&match d[0] % 4 {
            0 => format!("<Set net=\"{net}\" padUsage=\"VIA\"><Pad><Location x=\"{x:.3}\" y=\"{y:.3}\"/><StandardPrimitiveRef id=\"CIRCLE_J\"/></Pad></Set>"),
            1 => format!("<Set net=\"{net}\" padUsage=\"VIA\"><Pad><Location x=\"{x:.3}\" y=\"{y:.3}\"/><UserPrimitiveRef id=\"FULL\"/></Pad></Set>"),
            2 => format!("<Set><Features><Location x=\"0.0\" y=\"0.0\"/><Polyline><PolyBegin x=\"{x:.3}\" y=\"{y:.3}\"/><PolyStepSegment x=\"{u:.3}\" y=\"{v:.3}\"/><LineDescRef id=\"ROUND_8\"/></Polyline></Features></Set>"),
            _ => {
                let (p, q) = at(d[3]);
                format!("<Set><Features><Location x=\"0.0\" y=\"0.0\"/><Contour><Polygon><PolyBegin x=\"{x:.3}\" y=\"{y:.3}\"/><PolyStepSegment x=\"{u:.3}\" y=\"{v:.3}\"/><PolyStepSegment x=\"{p:.3}\" y=\"{q:.3}\"/><PolyStepSegment x=\"{x:.3}\" y=\"{y:.3}\"/><FillDescRef id=\"SOLID_FILL\"/></Polygon></Contour></Features></Set>")
            }
        });
    }
    const FULL: &str = "<DictionaryUser units=\"INCH\"><EntryUser id=\"FULL\"><UserSpecial><Contour><Polygon><PolyBegin x=\"0\" y=\"-0.012\"/><PolyStepCurve x=\"0\" y=\"0.012\" centerX=\"0\" centerY=\"0\" clockwise=\"true\"/><PolyStepCurve x=\"0\" y=\"-0.012\" centerX=\"0\" centerY=\"0\" clockwise=\"true\"/></Polygon></Contour></UserSpecial></EntryUser></DictionaryUser>";
    let whole = FIXTURES[0].replacen(
        "<DictionaryStandard",
        &format!("{FULL}<DictionaryStandard"),
        1,
    );
    let whole = whole.replace(
        "name=\"BOTTOM\" layerFunction=\"CONDUCTOR\" side=\"BOTTOM\" polarity=\"POSITIVE\"",
        "name=\"BOTTOM\" layerFunction=\"PLANE\" side=\"BOTTOM\" polarity=\"NEGATIVE\"",
    );
    let open = "<LayerFeature layerRef=\"BOTTOM\">";
    let from = whole.find(open).unwrap() + open.len();
    let to = from + whole[from..].find("</LayerFeature>").unwrap();
    whole[..from].to_owned() + &sets + &whole[to..]
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else {
        return;
    };
    read(&String::from_utf8_lossy(data));
    read(&negative(rest));
    // One element's attributes replaced by the rest.
    let fixture = FIXTURES[usize::from(pick) % FIXTURES.len()];
    let opens: Vec<usize> = fixture.match_indices('<').map(|(i, _)| i).collect();
    let Some(&at) = opens.get(usize::from(pick / 2) * 7 % opens.len().max(1)) else {
        return;
    };
    let after = &fixture[at..];
    let Some(name_end) = after.find(|c: char| c.is_whitespace() || c == '>' || c == '/') else {
        return;
    };
    let Some(close) = after.find('>') else { return };
    if close <= name_end {
        return;
    }
    let attrs = String::from_utf8_lossy(rest);
    let swapped = format!(
        "{}{} {}{}",
        &fixture[..at],
        &after[..name_end],
        attrs.replace('>', ""),
        &after[close..]
    );
    read(&swapped);
});
