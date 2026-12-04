//! IDs for imported design and board objects: the same source gives the
//! same IDs, so an update (ryueda 11.B) finds its objects again. Ten
//! characters of RFC 4648's base32 alphabet, lowercased, as
//! `name::random` gives them. The derivation is part of the file format:
//! changing it orphans every recorded import's objects.

use crate::id::Id;

const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// The ID of the `kind` object the import `name` keys by `key`.
pub fn derived(name: &str, kind: &str, key: &str) -> Id {
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.import.1\0");
    for part in [name, kind, key] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    let b = h.finalize();
    let bits = u64::from_le_bytes(b.as_bytes()[..8].try_into().expect("8 bytes"));
    let text: String = (0..10)
        .map(|i| BASE32[((bits >> (5 * i)) & 31) as usize] as char)
        .collect();
    Id::parse(&text, "imported object").expect("base32 IDs are IDs")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `derived("demo", "net", "x")` is: pinned, since recorded
    /// imports find their objects by it.
    const PINNED: &str = "tktevhnic5";

    #[test]
    fn derived_ids_are_stable_ids_of_ten_base32() {
        let a = derived("demo", "net", "/1f2e/3c4d:SDA");
        assert_eq!(a, derived("demo", "net", "/1f2e/3c4d:SDA"));
        assert_ne!(a, derived("demo", "net", "/1f2e/3c4d:SCL"));
        assert_ne!(a, derived("other", "net", "/1f2e/3c4d:SDA"));
        assert_ne!(a, derived("demo", "component", "/1f2e/3c4d:SDA"));
        // Lengths keep the parts apart: ("ab", "c") isn't ("a", "bc").
        assert_ne!(derived("ab", "c", "d"), derived("a", "bc", "d"));
        let s = a.as_str();
        assert_eq!(s.len(), 10);
        assert!(s.bytes().all(|c| BASE32.contains(&c)));
        assert_eq!(derived("demo", "net", "x").as_str(), PINNED);
    }
}
