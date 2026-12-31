
pub fn zz_clear(s: &mut crate::session::Session) -> (usize, usize, usize, usize) {
    let k = std::mem::take(s.caches_mut().file_styles_mut());
    let layers = || k.0.values().filter_map(|(_, l)| l.as_ref());
    (
        k.0.len(),
        layers().count(),
        layers().map(|l| l.solids.len() + l.faces.len() + l.occurrences.len()).sum(),
        k.0.values().flat_map(|(m, _)| m).map(|m| m.solids.len()).sum(),
    )
}
