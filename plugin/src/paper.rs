//! The paper sizes, with the media names that Open CAD Studio writes to a page
//! setup.
//!
//! A name holds the size in its own unit and always upright, such as
//! `ISO_A4_(210.00_x_297.00_MM)`; a wide page is one that the plot turns.

use std::sync::OnceLock;

#[derive(Copy, Clone, PartialEq, Eq, Debug, Hash, serde::Serialize, serde::Deserialize)]
pub enum PaperUnits {
    Millimeters,
    Inches,
}

use PaperUnits::{Inches as INCH, Millimeters as MM};

impl PaperUnits {
    pub fn to_mm(self, value: f64) -> f64 {
        match self {
            MM => value,
            INCH => value * 25.4,
        }
    }

    pub fn of_mm(self, value: f64) -> f64 {
        value / self.to_mm(1.0)
    }

    /// How a size in this unit is written, with its unit.
    fn number(self, value: f64) -> String {
        match self {
            INCH => format!("{value:.2}"),
            MM => format!("{}", (value * 100.0).round() / 100.0),
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Orientation {
    Portrait,
    Landscape,
}

/// Sheets of one size differ in the edge that a printer leaves free.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum PaperVariant {
    Standard,
    FullBleed,
    Expand,
}

#[derive(Clone, PartialEq, Debug)]
pub struct PaperSize {
    /// The media name of a page setup.
    pub canonical: String,
    /// The name without the size: `ISO A4`.
    pub label: String,
    pub variant: PaperVariant,
    /// Upright, in `units`.
    pub width: f64,
    pub height: f64,
    pub units: PaperUnits,
}

impl PaperSize {
    fn new(name: &str, variant: PaperVariant, (w, h): (f64, f64), units: PaperUnits) -> Self {
        let unit = if units == MM { "MM" } else { "Inches" };
        Self {
            canonical: format!("{name}_({w:.2}_x_{h:.2}_{unit})"),
            label: name.replace('_', " "),
            variant,
            width: w,
            height: h,
            units,
        }
    }

    /// Upright, in millimetres.
    pub fn portrait_mm(&self) -> (f64, f64) {
        (self.units.to_mm(self.width), self.units.to_mm(self.height))
    }

    /// `ISO A4 (210 × 297 mm)`.
    pub fn display(&self) -> String {
        let (w, h) = (self.units.number(self.width), self.units.number(self.height));
        let unit = if self.units == MM { "mm" } else { "in" };
        format!("{} ({w} × {h} {unit})", self.label)
    }

    /// A size of no list.
    pub fn custom(width: f64, height: f64, units: PaperUnits) -> Self {
        let name = match units {
            MM => "UserDefinedMetric",
            INCH => "UserDefinedInches",
        };
        let size = (width.min(height), width.max(height));
        Self::new(name, PaperVariant::Standard, size, units)
    }
}

/// Series, sheet, width, height, unit, and whether it has the two variants.
const ROWS: &[(&str, &str, f64, f64, PaperUnits, bool)] = &[
    ("ISO", "A0", 841.0, 1189.0, MM, true),
    ("ISO", "A1", 594.0, 841.0, MM, true),
    ("ISO", "A2", 420.0, 594.0, MM, true),
    ("ISO", "A3", 297.0, 420.0, MM, true),
    ("ISO", "A4", 210.0, 297.0, MM, true),
    ("ISO", "A5", 148.0, 210.0, MM, false),
    ("ISO", "B0", 1000.0, 1414.0, MM, false),
    ("ISO", "B1", 707.0, 1000.0, MM, false),
    ("ISO", "B2", 500.0, 707.0, MM, false),
    ("ISO", "B3", 353.0, 500.0, MM, false),
    ("ISO", "B4", 250.0, 353.0, MM, false),
    ("ISO", "B5", 176.0, 250.0, MM, false),
    ("ANSI", "A", 8.5, 11.0, INCH, true),
    ("ANSI", "B", 11.0, 17.0, INCH, true),
    ("ANSI", "C", 17.0, 22.0, INCH, true),
    ("ANSI", "D", 22.0, 34.0, INCH, true),
    ("ANSI", "E", 34.0, 44.0, INCH, true),
    ("ARCH", "A", 9.0, 12.0, INCH, true),
    ("ARCH", "B", 12.0, 18.0, INCH, true),
    ("ARCH", "C", 18.0, 24.0, INCH, true),
    ("ARCH", "D", 24.0, 36.0, INCH, true),
    ("ARCH", "E", 36.0, 48.0, INCH, true),
    ("ARCH", "E1", 30.0, 42.0, INCH, true),
    ("JIS", "B0", 1030.0, 1456.0, MM, false),
    ("JIS", "B1", 728.0, 1030.0, MM, false),
    ("JIS", "B2", 515.0, 728.0, MM, false),
    ("JIS", "B3", 364.0, 515.0, MM, false),
    ("JIS", "B4", 257.0, 364.0, MM, false),
    ("JIS", "B5", 182.0, 257.0, MM, false),
    ("Letter", "", 8.5, 11.0, INCH, false),
    ("Legal", "", 8.5, 14.0, INCH, false),
    ("Tabloid", "", 11.0, 17.0, INCH, false),
];

/// The sheets: those of one series together, the plain ones first.
pub fn catalog() -> &'static [PaperSize] {
    static CATALOG: OnceLock<Vec<PaperSize>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut series: Vec<&str> = Vec::new();
        for row in ROWS {
            if !series.contains(&row.0) {
                series.push(row.0);
            }
        }
        let mut sizes = Vec::new();
        for own in series {
            for (variant, infix) in [
                (PaperVariant::Standard, ""),
                (PaperVariant::Expand, "expand_"),
                (PaperVariant::FullBleed, "full_bleed_"),
            ] {
                for &(name, sheet, w, h, units, twins) in ROWS.iter().filter(|row| row.0 == own) {
                    if variant != PaperVariant::Standard && !twins {
                        continue;
                    }
                    let name = match sheet {
                        "" => name.to_string(),
                        _ => format!("{name}_{infix}{sheet}"),
                    };
                    sizes.push(PaperSize::new(&name, variant, (w, h), units));
                }
            }
        }
        sizes
    })
}

/// The plain sheet of this size in millimetres, either way up.
pub fn match_dimensions_mm(w: f64, h: f64) -> Option<&'static PaperSize> {
    let (short, long) = (w.min(h), w.max(h));
    catalog().iter().find(|paper| {
        let (w, h) = paper.portrait_mm();
        paper.variant == PaperVariant::Standard && (w - short).abs() <= 0.5 && (h - long).abs() <= 0.5
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_has_the_media_name_of_the_program() {
        let of = |label: &str| catalog().iter().find(|own| own.label == label).unwrap();
        assert_eq!(of("ISO A3").canonical, "ISO_A3_(297.00_x_420.00_MM)");
        assert_eq!(of("ANSI full bleed B").canonical, "ANSI_full_bleed_B_(11.00_x_17.00_Inches)");
        assert_eq!(of("ISO A3").display(), "ISO A3 (297 × 420 mm)");
        assert_eq!(of("ARCH D").display(), "ARCH D (24.00 × 36.00 in)");
        assert_eq!(
            PaperSize::custom(500.0, 300.0, MM).canonical,
            "UserDefinedMetric_(300.00_x_500.00_MM)"
        );
        let mut names: Vec<_> = catalog().iter().map(|own| &own.canonical).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), catalog().len());
    }

    #[test]
    fn a_size_finds_its_sheet_either_way_up() {
        assert_eq!(match_dimensions_mm(420.0, 297.0).unwrap().label, "ISO A3");
        assert_eq!(match_dimensions_mm(215.9, 279.4).unwrap().label, "ANSI A");
        assert!(match_dimensions_mm(300.0, 500.0).is_none());
    }
}
