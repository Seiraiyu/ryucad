//! Microsoft compound files from bytes (ryueda 11.C): the bytes as they
//! are, and a valid file built by ryu-cfb's writer with the bytes laid
//! over it at an offset they choose, so the tables are reached. Every
//! entry walked and every stream read: each a value or a typed error.
//! Any panic, hang or unbounded allocation is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_cfb::Cfb;

fn exercise(bytes: &[u8]) {
    if let Ok(c) = Cfb::parse(bytes) {
        for (path, i) in c.walk() {
            let _ = c.read(i);
            let _ = c.stream(&path);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    exercise(data);
    let Some((&at, rest)) = data.split_first() else {
        return;
    };
    let mut b = ryu_cfb::testing::Builder::default();
    b.stream("FileHeader", b"|HEADER=x|");
    b.stream("C/Data", &[1u8; 5000]);
    b.stream("C/Small", &[2u8; 100]);
    let mut file = b.build();
    let start = (usize::from(at) * 16) % file.len();
    for (k, x) in rest.iter().enumerate() {
        if let Some(slot) = file.get_mut(start + k) {
            *slot = *x;
        }
    }
    exercise(&file);
});
