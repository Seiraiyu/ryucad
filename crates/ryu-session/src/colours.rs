//! The colours every ryu product paints participants and highlights in,
//! in its windows and its renders alike (moved from `ryucad::render` by
//! ryueda 3.C, unchanged).

use crate::live::Style;

/// sRGB, 0 to 1.
pub type Rgb = [f32; 3];

/// Highlight colours: about to change, just changed, pointed out.
pub const PENDING: Rgb = [1.0, 0.70, 0.22];
pub const CHANGED: Rgb = [0.33, 0.78, 0.42];
pub const NOTE: Rgb = [0.30, 0.58, 1.0];

/// Participants' colours, in turn: apart from each other for colour-blind
/// eyes too. A participant's marks and pins are drawn in theirs, in the
/// window and in renders alike. Picked with ryusch's diff roles (#921,
/// ryueda-app's `core::palette_search`): CIEDE2000 at least 10 under
/// normal, protan, deutan and tritan vision against each other, ryueda's
/// selection, hover and diff marks on either paper, and ryucad-app's
/// selection, viewports and model.
pub const PARTICIPANTS: [Rgb; 6] = [
    [0.80, 0.00, 0.57],
    [0.92, 0.64, 0.00],
    [0.33, 0.45, 0.16],
    [0.39, 0.17, 0.99],
    [0.89, 0.16, 0.32],
    [0.05, 0.66, 0.47],
];

/// A participant's colour: the same everywhere, from their ID or name.
pub fn participant(id: &str) -> Rgb {
    let n: usize = id.bytes().map(usize::from).sum();
    PARTICIPANTS[n % PARTICIPANTS.len()]
}

/// A highlight's colour by style.
pub fn highlight(style: Style) -> Rgb {
    match style {
        Style::Pending => PENDING,
        Style::Changed => CHANGED,
        Style::Note => NOTE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A participant's colour is a function of their id alone.
    #[test]
    fn a_participant_s_colour_is_one_of_six_by_id() {
        assert_eq!(participant("p-1"), participant("p-1"));
        assert!(PARTICIPANTS.contains(&participant("agent")));
        assert_eq!(highlight(Style::Changed), CHANGED);
    }
}
