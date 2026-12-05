//! Altium libraries from bytes (ryueda 11.C): the bytes as a whole
//! `.SchLib`, `.PcbLib` and `.IntLib`, and the bytes as one stream (a
//! component's `Data`, a footprint's `Data`, `Library/Data`, a model, an
//! IntLib entry) inside a valid file built by ryu-cfb's writer, so the
//! record readers are reached. Each read gives a value or a typed fault,
//! and every component and footprint read is mapped. Any panic is a bug.
//! 11.D extends it to projects.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_cfb::testing::Builder;
use ryueda::altium::units::Rounding;
use ryueda::altium::{intlib, pcblib, schlib};

fn text(b: &[u8]) -> Vec<u8> {
    let mut out = ((b.len() + 1) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(b);
    out.push(0);
    out
}

fn block(b: &[u8]) -> Vec<u8> {
    let mut out = (b.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(b);
    out
}

fn string_block(s: &str) -> Vec<u8> {
    let mut b = vec![s.len() as u8];
    b.extend_from_slice(s.as_bytes());
    block(&b)
}

fn sch_file(data: &[u8]) -> Vec<u8> {
    let mut b = Builder::default();
    b.stream(
        "FileHeader",
        &text(b"|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0|FontIdCount=1|Size1=10|CompCount=1|LibRef0=C|AliasCount0=1|Comp0Alias0=D"),
    );
    b.stream("C/Data", data);
    b.build()
}

fn pcb_file(data: &[u8], library: Option<&[u8]>, model: Option<&[u8]>) -> Vec<u8> {
    let mut b = Builder::default();
    let mut head = vec![27, 0, 0, 0, 27];
    head.extend_from_slice(b"PCB 6.0 Binary Library File");
    b.stream("FileHeader", &head);
    let lib = library.map(<[u8]>::to_vec).unwrap_or_else(|| {
        let mut l = block(b"|KIND=x\0");
        l.extend(1u32.to_le_bytes());
        l.extend(string_block("F"));
        l
    });
    b.stream("Library/Data", &lib);
    let mut d = string_block("F");
    d.extend_from_slice(data);
    b.stream("F/Data", &d);
    b.stream("F/Parameters", &block(b"|HEIGHT=1mm\0"));
    if let Some(m) = model {
        let mut r = b"EMBED=TRUE|ID={M}|NAME=m.step".to_vec();
        r.push(0);
        let mut md = (r.len() as u32).to_le_bytes().to_vec();
        md.extend(r);
        b.stream("Library/Models/Data", &md);
        b.stream("Library/Models/0", m);
    }
    b.build()
}

fn exercise_sch(bytes: &[u8]) {
    if let Ok(l) = schlib::read(bytes) {
        for c in &l.components {
            let _ = schlib::symbol_of(c, &l.fonts, &mut Rounding::default());
        }
    }
}

fn exercise_pcb(bytes: &[u8]) {
    if let Ok(l) = pcblib::read(bytes) {
        let mech: pcblib::Mechanical = [(13, "fab".to_owned())].into();
        for f in &l.footprints {
            if let Ok((_, bodies)) = pcblib::to_footprint(
                f,
                &mech,
                &mut Rounding::default(),
                &mut pcblib::Noted::default(),
            ) {
                for b in bodies {
                    let _ = l.model_bytes(&b.model_id);
                }
            }
        }
        let _ = l.model_bytes("{M}");
    }
}

fn exercise_int(bytes: &[u8]) {
    if let Ok(l) = intlib::read(bytes) {
        for s in &l.schlibs {
            for c in &s.components {
                let _ = schlib::symbol_of(c, &s.fonts, &mut Rounding::default());
            }
        }
        for p in &l.pcblibs {
            for f in &p.footprints {
                let _ = pcblib::to_footprint(
                    f,
                    &pcblib::Mechanical::new(),
                    &mut Rounding::default(),
                    &mut pcblib::Noted::default(),
                );
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&which, rest)) = data.split_first() else {
        return;
    };
    match which % 7 {
        0 => exercise_sch(rest),
        1 => exercise_pcb(rest),
        2 => exercise_int(rest),
        3 => exercise_sch(&sch_file(rest)),
        4 => exercise_pcb(&pcb_file(rest, None, None)),
        5 => exercise_pcb(&pcb_file(&[], Some(rest), Some(rest))),
        _ => {
            let mut b = Builder::default();
            b.stream("SchLib/0.schlib", rest);
            let mut p = vec![0];
            p.extend(pcb_file(rest, None, None));
            b.stream("PCBLib/0.pcblib", &p);
            exercise_int(&b.build());
        }
    }
});
