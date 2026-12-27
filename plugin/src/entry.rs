//! Reads a typed size: `25`, `2,5`, `1/2`, `1 1/2`, `25.4 mm`, `1in` or `1"`.

use crate::paper::PaperUnits;

fn number(text: &str) -> Option<f64> {
    // `f64` also reads "nan" and "inf".
    let plain = |own: &str| {
        let good = own.chars().all(|c| c.is_ascii_digit() || ".+-".contains(c));
        good.then(|| own.parse::<f64>().ok()).flatten()
    };
    let text = text.trim().replace(',', ".");
    let Some((top, bottom)) = text.split_once('/') else {
        return plain(&text);
    };
    let bottom = plain(bottom.trim()).filter(|own| *own > 0.0)?;
    let top = top.trim();
    // "1 1/2" and "1-1/2" have a whole number before the part.
    match top.rsplit_once([' ', '-']) {
        Some((whole, top)) => Some(plain(whole.trim())? + plain(top)? / bottom),
        None => Some(plain(top)? / bottom),
    }
}

/// `text` in `units`; a size with another unit is changed to it.
pub fn size(text: &str, units: PaperUnits) -> Option<f64> {
    let text = text.trim().to_lowercase();
    let known = [("mm", 1.0), ("cm", 10.0), ("in", 25.4), ("\"", 25.4), ("\u{2033}", 25.4)];
    for (unit, mm) in known {
        if let Some(own) = text.strip_suffix(unit) {
            let own = number(own)?;
            // The way over millimetres would add an error of rounding.
            return Some(if mm == units.to_mm(1.0) { own } else { units.of_mm(own * mm) });
        }
    }
    number(&text)
}

pub fn plain(text: &str) -> Option<f64> {
    number(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PaperUnits::{Inches, Millimeters};

    #[test]
    fn a_size_is_read_as_people_write_it() {
        let mm = |text| size(text, Millimeters);
        assert_eq!(mm("25"), Some(25.0));
        assert_eq!(mm(" 2,5 "), Some(2.5));
        assert_eq!(mm("1in"), Some(25.4));
        assert_eq!(mm("2 cm"), Some(20.0));
        assert_eq!(size("1 1/2\"", Inches), Some(1.5));
        assert_eq!(size("3/4", Inches), Some(0.75));
        assert_eq!(size("25.4 mm", Inches), Some(1.0));
        for bad in ["", "x", "1/0", "1..2", "nan", "inf", "5 m", "1/2/3", "/"] {
            assert_eq!(mm(bad), None, "{bad}");
        }
    }
}
