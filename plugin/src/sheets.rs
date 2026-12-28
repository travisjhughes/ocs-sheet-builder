//! The title blocks for Plan Sheets: which ones fit a paper, and drawing the
//! picked one on the sheets.
//!
//! One is known by its name alone. A title block of the library that comes into
//! the drawing stays the same choice that way.

use std::path::Path;

use ocs_plugin_api::host::HostApi;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::document::Document;
use crate::library::{self, Cache};
use crate::title_block::block::{self, same_block};
use crate::title_block::layout::layout;
use crate::title_block::Design;
use crate::write;

/// What Plan Sheets asks for.
#[derive(Deserialize)]
struct Asked {
    paper: Paper,
}

/// In millimetres, as the sheet lies.
#[derive(Deserialize)]
struct Paper {
    width: f64,
    height: f64,
}

/// The sheets that Plan Sheets made.
#[derive(Deserialize)]
struct Made {
    id: String,
    sheets: Vec<Sheet>,
    /// Those that the set had before.
    kept: Vec<Sheet>,
}

#[derive(Deserialize)]
struct Sheet {
    layout: String,
}

/// Whether the sheet of `design` has the size `paper`, in millimetres.
pub fn fits(design: &Design, paper: (f64, f64)) -> bool {
    let own = design.sheet.size_mm();
    (own.0 - paper.0).abs() <= 0.5 && (own.1 - paper.1).abs() <= 0.5
}

/// The margins of Plan Sheets that keep the views in the free space.
fn margins(design: &Design) -> Option<Value> {
    let free = layout(design).ok()?.free_mm(design);
    let ([left, bottom, right, top], gap) = (free, write::gap(free));
    let (width, height) = design.sheet.size_mm();
    Some(json!({
        "left": left + gap,
        "right": width - right + gap,
        "top": height - top + gap,
        "bottom": bottom + gap,
    }))
}

fn is_taken(document: &Document, name: &str) -> bool {
    document.block_records.iter().any(|own| same_block(&own.name, name))
}

/// The title blocks of the drawing and of the library `folder` for the paper of
/// `request`.
pub fn setups(
    document: &Document,
    folder: Option<&Path>,
    files: &mut Cache,
    request: &Value,
) -> Result<Value, String> {
    let Paper { width, height } = Asked::deserialize(request).map_err(|e| e.to_string())?.paper;
    let entry = |name: &str, design: &Design| {
        let margins = margins(design).filter(|_| fits(design, (width, height)))?;
        Some(json!({ "id": name, "label": name, "margins": margins }))
    };
    let own = block::designs(document).into_iter();
    let mut found: Vec<Value> =
        own.filter_map(|(name, design)| entry(&name, &design.ok()?)).collect();
    if let Some(folder) = folder {
        // The drawing takes only one block of a name, and has its own.
        for name in library::files(folder).iter().filter(|name| !is_taken(document, name)) {
            // A damaged file is told in the window that picks files.
            let own = files.read(folder, name).ok();
            found.extend(own.and_then(|own| entry(name, &own.design)));
        }
    }
    Ok(Value::Array(found))
}

/// Draws the picked title block on the sheets of `request`, and returns what to
/// tell.
pub fn draw(
    host: &mut dyn HostApi,
    folder: Option<&Path>,
    files: &mut Cache,
    request: &Value,
) -> Result<Vec<String>, String> {
    let made = Made::deserialize(request).map_err(|error| error.to_string())?;
    let tabs: Vec<String> = made.sheets.into_iter().chain(made.kept).map(|own| own.layout).collect();
    let name = made.id.as_str();
    let document = host.document();
    if is_taken(document, name) {
        let Some(Ok(design)) = block::design_of(document.entities_in_block(name)) else {
            return Err(tf!("\"{}\" is not a title block.", name));
        };
        return write::on_sheets(host, name, &design, None, &tabs);
    }
    let gone = || tf!("Title block \"{}\" is not in the drawing or in the library.", name);
    let folder = folder.filter(|own| library::path(own, name).is_file()).ok_or_else(gone)?;
    let own = files.read(folder, name)?;
    write::on_sheets(host, name, &own.design, Some(own), &tabs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paper::{catalog, Orientation, PaperSize};
    use crate::title_block::{Sheet, Style};

    fn paper(name: &str) -> &'static PaperSize {
        catalog().iter().find(|own| own.display().contains(name)).expect(name)
    }

    fn design(name: &str, lies: Orientation) -> Design {
        Design::start("a".into(), Sheet::new(paper(name), lies), Style::BottomStrip)
    }

    /// The drawing of `design`, as the library keeps it.
    fn save(folder: &Path, name: &str, design: &Design) {
        let source = Document::new();
        let parts = layout(design).unwrap();
        let entities = block::entities(&source, design, &parts, None).unwrap();
        library::write(&source, folder, name, design, &parts, entities).unwrap();
    }

    fn ask(document: &Document, folder: &Path, files: &mut Cache, size: (f64, f64)) -> Vec<Value> {
        let request = json!({"paper": {"width": size.0, "height": size.1}});
        let own = setups(document, Some(folder), files, &request).unwrap();
        own.as_array().unwrap().clone()
    }

    fn names(found: &[Value]) -> Vec<&str> {
        found.iter().map(|own| own["id"].as_str().unwrap()).collect()
    }

    #[test]
    fn only_title_blocks_of_that_paper_are_offered() {
        let folder = tempfile::tempdir().unwrap();
        save(folder.path(), "lying", &design("A3", Orientation::Landscape));
        save(folder.path(), "upright", &design("A3", Orientation::Portrait));
        save(folder.path(), "small", &design("A4", Orientation::Landscape));
        let (drawing, mut files) = (Document::new(), Cache::default());
        let mut at = |size| {
            let found = ask(&drawing, folder.path(), &mut files, size);
            names(&found).join(" ")
        };
        assert_eq!(at((420.0, 297.0)), "lying");
        assert_eq!(at((420.4, 296.6)), "lying");
        assert_eq!(at((420.6, 297.0)), "");
        assert_eq!(at((297.0, 420.0)), "upright");
        assert_eq!(at((297.0, 210.0)), "small");
    }

    #[test]
    fn margins_are_the_free_space_and_a_gap() {
        let design = design("A3", Orientation::Landscape);
        let [left, bottom, right, top] = layout(&design).unwrap().free_mm(&design);
        assert!(bottom > 20.0, "the strip is there: {bottom}");
        let own = margins(&design).unwrap();
        let near = |side: &str, right: f64| {
            let own = own[side].as_f64().unwrap();
            assert!((own - right).abs() < 1e-9, "{side}: {own}, not {right}");
        };
        near("left", left + 5.0);
        near("bottom", bottom + 5.0);
        near("right", 420.0 - right + 5.0);
        near("top", 297.0 - top + 5.0);
    }

    #[test]
    fn a_block_of_the_drawing_goes_before_a_file_of_its_name() {
        let folder = tempfile::tempdir().unwrap();
        save(folder.path(), "Büro 'A3'", &design("A3", Orientation::Landscape));
        save(folder.path(), "Other", &design("A3", Orientation::Landscape));
        let mut drawing = Document::new();
        let mut record = crate::document::tables::BlockRecord::new("OTHER");
        record.handle = drawing.allocate_handle();
        drawing.block_records.add(record).unwrap();
        // It is a block without a design, and its name is taken.
        let found = ask(&drawing, folder.path(), &mut Cache::default(), (420.0, 297.0));
        assert_eq!(names(&found), ["Büro 'A3'"]);
    }

    #[test]
    fn a_damaged_file_is_left_out() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("bad.dwg"), b"AC1032 nothing").unwrap();
        save(folder.path(), "good", &design("A3", Orientation::Landscape));
        let found = ask(&Document::new(), folder.path(), &mut Cache::default(), (420.0, 297.0));
        assert_eq!(names(&found), ["good"]);
    }

    #[test]
    fn a_changed_file_is_read_again() {
        let folder = tempfile::tempdir().unwrap();
        let (drawing, mut files) = (Document::new(), Cache::default());
        save(folder.path(), "one", &design("A3", Orientation::Landscape));
        assert_eq!(ask(&drawing, folder.path(), &mut files, (420.0, 297.0)).len(), 1);
        save(folder.path(), "one", &design("A4", Orientation::Landscape));
        let file = std::fs::File::options().write(true).open(folder.path().join("one.dwg"));
        // Some systems count the time in steps of two seconds.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        file.unwrap().set_modified(later).unwrap();
        assert!(ask(&drawing, folder.path(), &mut files, (420.0, 297.0)).is_empty());
        assert_eq!(ask(&drawing, folder.path(), &mut files, (297.0, 210.0)).len(), 1);
    }

    #[test]
    fn a_question_without_a_paper_is_an_error() {
        let own = setups(&Document::new(), None, &mut Cache::default(), &json!({}));
        assert!(own.is_err());
    }
}
