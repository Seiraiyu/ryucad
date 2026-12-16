//! A title-block template from bytes (plan 18.A): a hand edit, a newer
//! ryueda, a torn write. It reads or is a typed refusal; one that checks
//! clean draws both of its blocks, the same twice, and the markup pass
//! leaves no `~{` in a drawn text. Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(t) = ryueda::doc::read::<ryueda::title_block::Template>(
        data,
        "t.json",
        ryueda::title_block::KIND,
        ryueda::title_block::FORMAT,
    ) else {
        return;
    };
    if !t.check().is_empty() {
        return;
    }
    let a3 = [420_000_000, 297_000_000];
    let v = ryueda::title_block::Values::default();
    let none = std::collections::BTreeMap::new();
    let look = ryusch::style::Look::default();
    for first in [true, false] {
        let a = ryueda::title_block::block_items(a3, t.variant(first), &v, &none, &look);
        let b = ryueda::title_block::block_items(a3, t.variant(first), &v, &none, &look);
        assert_eq!(a, b);
        for it in &a {
            if let ryusch::paint::Item::Text { text, .. } = it {
                assert!(!ryusch::markup::has(text), "{text}");
            }
        }
    }
});
