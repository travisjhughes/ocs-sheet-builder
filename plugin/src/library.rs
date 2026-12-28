//! The library: a folder of drawings with one title block each.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::document::fields::NewField;
use crate::document::io::dwg::{DwgReader, DwgWriter};
use crate::document::tables::{AppId, Layer};
use crate::document::{Document, EntityType};
use crate::drawing::Block;
use crate::title_block::block::{self, APP, LAYER};
use crate::title_block::layout::Layout;
use crate::title_block::store::StoreError;
use crate::title_block::Design;

/// The names of the drawings in `folder`.
pub fn files(folder: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let extension = path.extension().and_then(|own| own.to_str());
            extension.is_some_and(|own| own.eq_ignore_ascii_case("dwg")) && path.is_file()
        })
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_string()))
        .filter(|name| !name.starts_with('.'))
        .collect();
    files.sort_by_cached_key(|name| name.to_lowercase());
    files
}

pub fn path(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.dwg"))
}

/// Whether two paths are of one file on a system that ignores capitals.
pub fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Reads title block `name` of the library `folder`.
pub fn read(folder: &Path, name: &str) -> Result<Block, String> {
    let file = path(folder, name);
    // A damaged file can stop the reader in ways it does not report.
    let read = std::panic::catch_unwind(|| DwgReader::from_file(&file).and_then(|mut own| own.read()));
    let document = match read {
        Ok(Ok(document)) => document,
        Ok(Err(error)) => return Err(tf!("Cannot read \"{}\": {}", name, error)),
        Err(_) => return Err(tf!("Cannot read \"{}\": {}", name, t!("the file is damaged"))),
    };
    let model = || document.entities_in_block("*Model_Space");
    match block::design_of(model()) {
        Some(Ok(design)) => Ok(Block {
            name: name.to_string(),
            design,
            logo: block::logo_of(model()),
            by_hand: false,
        }),
        Some(Err(StoreError::NewerVersion)) => {
            Err(tf!("\"{}\" was made with a newer version of the program.", name))
        }
        Some(Err(_)) | None => Err(tf!("\"{}\" was not made with the title block wizard.", name)),
    }
}

/// The time of the last change and the size of a file.
type Stamp = (Option<SystemTime>, u64);

/// The files that were read. A file that did not change is not read again.
#[derive(Default)]
pub struct Cache(HashMap<PathBuf, (Stamp, Result<Block, String>)>);

impl Cache {
    /// The same as [`read`].
    pub fn read(&mut self, folder: &Path, name: &str) -> Result<&Block, String> {
        let file = path(folder, name);
        let stamp = std::fs::metadata(&file).map(|own| (own.modified().ok(), own.len()));
        let stamp = stamp.unwrap_or_default();
        if self.0.get(&file).is_none_or(|own| own.0 != stamp) {
            self.0.insert(file.clone(), (stamp, read(folder, name)));
        }
        self.0[&file].1.as_ref().map_err(String::clone)
    }
}

/// The drawing of a title block with `entities`. `source` gives its text style.
fn drawing(source: &Document, design: &Design, parts: &Layout, entities: Vec<EntityType>) -> Document {
    let mut file = Document::new();
    if let Some(style) = source.text_styles.get(&design.text_style) {
        if !file.text_styles.contains(&style.name) {
            let mut style = style.clone();
            style.handle = file.allocate_handle();
            let _ = file.text_styles.add(style);
        }
    }
    let mut layer = Layer::new(LAYER);
    layer.handle = file.allocate_handle();
    let _ = file.layers.add(layer);
    let mut app = AppId::new(APP);
    app.handle = file.allocate_handle();
    let _ = file.app_ids.add(app);
    let mut definitions = Vec::new();
    for entity in entities {
        let tag = match &entity {
            EntityType::AttributeDefinition(own) => Some(own.tag.clone()),
            _ => None,
        };
        if let (Ok(handle), Some(tag)) = (file.add_entity(entity), tag) {
            definitions.push((tag, handle));
        }
    }
    let own = &mut file.summary_info.custom_properties;
    for property in design.properties() {
        if !own.iter().any(|(name, _)| block::same(name, property)) {
            own.push((property.trim().to_string(), String::new()));
        }
    }
    for value in &parts.values {
        let host = definitions.iter().find(|(tag, _)| *tag == value.tag);
        if let (Some(code), Some((_, host))) = (value.source.code(), host) {
            file.set_text_field(*host, "%<\\_FldIdx 0>%", vec![NewField::new(code, "----")]);
        }
    }
    // Without units it comes into any drawing at the size it has.
    file.header.insertion_units = 0;
    file.header.measurement = source.header.measurement;
    let sheet = &design.sheet;
    file.header.model_space_extents_min.x = 0.0;
    file.header.model_space_extents_min.y = 0.0;
    file.header.model_space_extents_max.x = sheet.width;
    file.header.model_space_extents_max.y = sheet.height;
    file
}

/// Writes the title block to `folder`. `entities` are those of its block.
pub fn write(
    source: &Document,
    folder: &Path,
    name: &str,
    design: &Design,
    parts: &Layout,
    entities: Vec<EntityType>,
) -> Result<PathBuf, String> {
    let file = drawing(source, design, parts, entities);
    let path = path(folder, name);
    // A write that fails leaves the old file as it was.
    let part = folder.join(format!(".{name}.{}.dwg", std::process::id()));
    let written = DwgWriter::write_to_file(&part, &file)
        .map_err(|error| error.to_string())
        .and_then(|()| std::fs::rename(&part, &path).map_err(|error| error.to_string()));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&part);
        return Err(tf!("Cannot save \"{}\": {}", path.display(), error));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paper::{catalog, Orientation};
    use crate::title_block::layout::layout;
    use crate::title_block::{Sheet, Style};

    #[test]
    fn a_title_block_comes_back_from_its_file() {
        let folder = tempfile::tempdir().unwrap();
        let sheet = Sheet::new(&catalog()[0], Orientation::Landscape);
        let design = Design::start("a".into(), sheet, Style::BottomStrip);
        let parts = layout(&design).unwrap();
        let source = Document::new();
        let entities = block::entities(&source, &design, &parts, None).unwrap();
        let name = "Büro \"1\"".replace('"', "'");
        let own = write(&source, folder.path(), &name, &design, &parts, entities).unwrap();
        assert!(own.is_file());
        assert_eq!(files(folder.path()), std::slice::from_ref(&name));
        let back = read(folder.path(), &name).unwrap();
        assert_eq!(back.design, design);
        let file = DwgReader::from_file(&own).unwrap().read().unwrap();
        let fields = file.objects.values().filter(|own| {
            matches!(own, crate::document::objects::ObjectType::Field(_))
        });
        // One holds the text and one the code, for each value that is filled in.
        let filled = parts.values.iter().filter(|own| own.source.code().is_some()).count();
        assert_eq!(fields.count(), 2 * filled);
    }

    #[test]
    fn a_file_of_something_else_names_itself() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("bad.dwg"), b"AC1032 nothing").unwrap();
        assert!(read(folder.path(), "bad").unwrap_err().contains("bad"));
        DwgWriter::write_to_file(folder.path().join("plain.DWG"), &Document::new()).unwrap();
        assert_eq!(files(folder.path()), ["bad", "plain"]);
        assert!(read(folder.path(), "missing").is_err());
    }
}
