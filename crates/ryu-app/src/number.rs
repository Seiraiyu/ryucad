//! What is typed in a number's field, read as egui's `DragValue` reads it,
//! for the fields that must know when there is no number in them: egui
//! leaves such a field at the last number it read, so a digit typed and
//! deleted would be taken for the value.

/// The number `text` says; none when it is empty or no finite number.
/// Spaces are passed over, and U+2212 is a minus.
pub fn read(text: &str) -> Option<f64> {
    let text: String = (text.chars())
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '−' { '-' } else { c })
        .collect();
    text.parse().ok().filter(|n: &f64| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::read;

    #[test]
    fn a_field_with_no_number_in_it_reads_as_none() {
        assert_eq!(read("12"), Some(12.0));
        assert_eq!(read(" 1 024.5 "), Some(1024.5));
        assert_eq!(read("−3."), Some(-3.0));
        for text in ["", "  ", "-", "5x", "inf", "nan"] {
            assert_eq!(read(text), None, "{text:?}");
        }
    }
}
