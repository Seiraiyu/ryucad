//! What is typed in a number's field, read as egui's `DragValue` reads it,
//! for the fields that must know when there is no number in them: egui
//! leaves such a field at the last number it read, so a digit typed and
//! deleted would be taken for the value.

use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;

/// A number's field that shows it rounded: give `DragValue` or `Slider`
/// both [`Shown::write`] and [`Shown::read`]. egui reads a field's text
/// again when it is left, typed in or not, so one only passed through with
/// Tab would make the number what it shows (59.03624 became 59.036, #2809).
#[derive(Debug, Default)]
pub struct Shown {
    text: RefCell<String>,
    number: Cell<f64>,
}

impl Shown {
    /// The text egui would show for `n`, kept with the number it stands for.
    pub fn write(&self, n: f64, decimals: RangeInclusive<usize>) -> String {
        let text = egui::emath::format_with_decimals_in_range(n, decimals);
        self.number.set(n);
        self.text.borrow_mut().clone_from(&text);
        text
    }

    /// As [`read`], but text that is what the field shows is its number,
    /// all of it.
    pub fn read(&self, text: &str) -> Option<f64> {
        if *self.text.borrow() == text {
            return Some(self.number.get());
        }
        read(text)
    }
}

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
    use super::{Shown, read};

    #[test]
    fn a_rounded_text_left_alone_is_the_whole_number() {
        let shown = Shown::default();
        assert_eq!(shown.write(59.036_243, 0..=3), "59.036");
        assert_eq!(shown.read("59.036"), Some(59.036_243));
        assert_eq!(shown.read("59.03"), Some(59.03));
        assert_eq!(shown.read(""), None);
    }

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
