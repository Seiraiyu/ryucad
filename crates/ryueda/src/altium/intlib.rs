//! `.IntLib`: Altium's integrated libraries. Neither AltiumSharp nor
//! python-altium reads them; what is here is observed only, from two
//! files (francescosacco's `Chyao Shiunn Electronics.IntLib`, CC0-1.0, and
//! raphaelchang's `Inductors.IntLib`, MIT): a compound file whose
//! `SchLib/<n>.schlib` and `PCBLib/<n>.pcblib` streams are one flag byte
//! (0: the rest as it is; 2: the rest a zlib stream) and a whole
//! `.SchLib` or `.PcbLib`. Any other flag is refused: nothing else has
//! been seen. `LibCrossRef.Txt` and `Parameters   .bin` aren't read
//! (their fields are inferred, not known).

use super::pcblib::{self, PcbLib};
use super::schlib::{self, SchLib};
use super::{Bad, inflate, stream};

/// The largest embedded library inflated.
pub const LIBRARY_LIMIT: usize = 1 << 30;

/// An integrated library's embedded libraries, in stream order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IntLib {
    pub schlibs: Vec<SchLib>,
    pub pcblibs: Vec<PcbLib>,
}

/// An embedded library's bytes: its flag, then raw or zlib bytes.
fn unwrap(name: &str, s: &[u8]) -> Result<Vec<u8>, Bad> {
    match s.split_first() {
        Some((0, rest)) => Ok(rest.to_vec()),
        Some((2, rest)) => inflate(name, rest, LIBRARY_LIMIT),
        Some((f, _)) => Err(Bad::new(
            name,
            0,
            "inflate",
            format!("an embedded library's flag is {f}, not 0 or 2"),
        )),
        None => Err(Bad::new(name, 0, "inflate", "an empty embedded library")),
    }
}

/// An `.IntLib` from its bytes.
pub fn read(bytes: &[u8]) -> Result<IntLib, Bad> {
    let c = ryu_cfb::Cfb::parse(bytes).map_err(|e| super::cfb_bad(&e, ""))?;
    let mut out = IntLib::default();
    let mut found = false;
    for (path, _) in c.walk() {
        let lower = path.to_ascii_lowercase();
        let (is_sch, is_pcb) = (
            lower.starts_with("schlib/") && lower.ends_with(".schlib"),
            lower.starts_with("pcblib/") && lower.ends_with(".pcblib"),
        );
        if !(is_sch || is_pcb) {
            continue;
        }
        found = true;
        let inner = unwrap(&path, &stream(&c, &path)?)?;
        if is_sch {
            out.schlibs
                .push(schlib::read(&inner).map_err(|b| b.inside(&path))?);
        } else {
            out.pcblibs
                .push(pcblib::read(&inner).map_err(|b| b.inside(&path))?);
        }
    }
    if !found {
        return Err(Bad::new(
            "",
            0,
            "not_compound",
            "not an integrated library: no SchLib or PCBLib streams",
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::altium::pcblib::tests as pt;
    use crate::altium::schlib::text_record;

    fn schlib_bytes() -> Vec<u8> {
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream(
            "FileHeader",
            &text_record(b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|CompCount=1|LibRef0=R"),
        );
        b.stream(
            "R/Data",
            &text_record(b"|RECORD=1|LibReference=R|PartCount=2"),
        );
        b.build()
    }

    #[test]
    fn an_intlib_holds_whole_libraries_raw_or_zlib() {
        let pcb = pt::library(
            &[(
                "R0402",
                pt::track(33, [0, 0], [100_000, 0], 10_000),
                "|PATTERN=R0402",
            )],
            &[],
        );
        let mut sch = vec![2];
        sch.extend(miniz_oxide::deflate::compress_to_vec_zlib(
            &schlib_bytes(),
            6,
        ));
        let mut pcbs = vec![0];
        pcbs.extend(&pcb);
        let mut b = ryu_cfb::testing::Builder::default();
        b.stream("SchLib/0.schlib", &sch);
        b.stream("PCBLib/0.pcblib", &pcbs);
        b.stream("Version.Txt", &[0, 2, 0, 0, 0]);
        let lib = read(&b.build()).unwrap();
        assert_eq!(lib.schlibs[0].components[0].lib_ref, "R");
        assert_eq!(lib.pcblibs[0].footprints[0].name, "R0402");
        let mut bad = ryu_cfb::testing::Builder::default();
        let mut three = vec![3];
        three.extend(&pcb);
        bad.stream("PCBLib/0.pcblib", &three);
        let e = read(&bad.build()).err().unwrap();
        assert_eq!(
            (e.reason, e.stream.as_str()),
            ("inflate", "PCBLib/0.pcblib")
        );
        let mut none = ryu_cfb::testing::Builder::default();
        none.stream("Version.Txt", &[0]);
        assert_eq!(read(&none.build()).err().unwrap().reason, "not_compound");
    }
}
