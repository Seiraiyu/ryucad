//! The JLCMC page reader (ryucad 46.E): the server-rendered state is read
//! as data from bytes off the network, so it never panics, never recurses
//! without bound, and refuses with a reason.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = ryucad::components::nuxt::read(text);
    let _ = ryucad::components::jlcmc::page(text, "EDLA", "fuzz");
    let _ = ryucad::components::jlcmc::page_answer(data, "EDLA", "fuzz");
    for loc in ryucad::components::jlcmc::locs(text) {
        let _ = ryucad::components::jlcmc::listed(&loc);
    }
});
