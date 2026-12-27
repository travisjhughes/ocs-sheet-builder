//! What the windows need to know of the drawing and of the library.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::document::entities::Insert;
use crate::document::tables::normalize_name;
use crate::document::types::Handle;
use crate::document::{Document, EntityType};
use crate::page;
use crate::title_block::block::{self, same, same_block, Logo, LAYER};
use crate::title_block::change::{Change, Join, Values};
use crate::title_block::layout::{layout, Layout};
use crate::title_block::{Design, Source};

/// A title block of the drawing or of the library.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub name: String,
    pub design: Design,
    pub logo: Option<Logo>,
    /// Someone changed the block without the wizard.
    pub by_hand: bool,
}

/// A title block on a layout, or loose in the model or in another block.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleSheet {
    /// The layout, or the block that a loose one is in.
    pub layout: String,
    /// The block of that layout.
    pub owner: Handle,
    pub insert: Handle,
    pub block: String,
    pub values: Values,
    /// The scale of the sheet's viewports; none without a cell for it.
    pub scale: Option<String>,
}

pub fn scale_tags(layout: &Layout) -> impl Iterator<Item = String> + '_ {
    layout
        .values
        .iter()
        .filter(|value| value.source == Source::Scale)
        .map(|value| value.tag.to_uppercase())
}

impl TitleSheet {
    /// The scale the sheet shows, when it is a wrong one.
    pub fn wrong_scale<'a>(&'a self, layout: &Layout) -> Option<&'a str> {
        // "As noted" can be there in another language.
        let words = |scale: &str| {
            !scale.trim().is_empty()
                && scale != page::NO_SCALE
                && !scale.contains(|c: char| c.is_numeric())
        };
        let right = self.scale.as_ref()?;
        scale_tags(layout)
            .filter_map(|tag| self.values.get(&tag))
            .find(|shown| *shown != right && !(words(shown) && words(right)))
            .map(String::as_str)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Drawing {
    pub blocks: Vec<Block>,
    pub sheets: Vec<TitleSheet>,
    /// The title blocks in the model or in other blocks.
    pub loose: Vec<TitleSheet>,
    /// All names a new block cannot have.
    pub block_names: Vec<String>,
    /// The layouts with their pages in millimetres.
    pub layouts: Vec<(String, Option<(f64, f64)>)>,
    /// The viewports of the layouts.
    pub windows: BTreeMap<String, page::Windows>,
    pub present: BTreeMap<String, page::Present>,
    /// The layouts with nothing on them whose page no user chose.
    pub fresh: BTreeSet<String>,
    /// The layouts whose paper is in inches.
    pub inch_pages: BTreeSet<String>,
    /// The view templates.
    pub templates: Vec<page::Template>,
    /// The names of the scales to choose from.
    pub scales: Vec<String>,
    pub properties: Vec<(String, String)>,
    pub text_styles: Vec<String>,
    pub inches: bool,
    pub library: Option<PathBuf>,
    /// The names of the drawings in the library folder.
    pub files: Vec<String>,
    /// The switch of the user: the window opens for each new layout.
    pub open_for_new: bool,
}

/// The parts of the title block `name` as `document` has it.
pub fn parts(document: &Document, name: &str) -> Option<Layout> {
    layout(&block::design_of(document.entities_in_block(name))?.ok()?).ok()
}

pub fn attribute_values(insert: &Insert) -> Values {
    let own = insert.attributes.iter();
    own.map(|own| (own.tag.to_uppercase(), own.get_value().to_string()))
        .collect()
}

/// The title blocks on the layouts in the order of the tabs, and the loose
/// ones.
pub fn title_sheets(document: &Document) -> (Vec<TitleSheet>, Vec<TitleSheet>) {
    let designs: BTreeMap<String, Option<Layout>> = block::designs(document)
        .into_iter()
        .map(|(name, design)| {
            let parts = design.ok().and_then(|design| layout(&design).ok());
            (normalize_name(&name), parts)
        })
        .collect();
    if designs.is_empty() {
        return Default::default();
    }
    let layouts = page::layouts(document);
    let views = page::views(document);
    let (mut sheets, mut loose) = (Vec::new(), Vec::new());
    for entity in document.entities() {
        let EntityType::Insert(insert) = entity else {
            continue;
        };
        let Some(parts) = designs.get(&normalize_name(&insert.block_name)) else {
            continue;
        };
        let owner = insert.common.owner_handle;
        let mut sheet = TitleSheet {
            layout: String::new(),
            owner,
            insert: insert.common.handle,
            block: insert.block_name.clone(),
            values: attribute_values(insert),
            scale: None,
        };
        if let Some(tab) = layouts.iter().position(|own| own.block_record == owner) {
            sheet.layout.clone_from(&layouts[tab].name);
            let scaled = parts.as_ref().is_some_and(|own| scale_tags(own).next().is_some());
            let own = views.get(&owner).map_or(&[][..], Vec::as_slice);
            sheet.scale = scaled.then(|| page::sheet_scale(document, own));
            sheets.push((tab, sheet));
        } else {
            let mut records = document.block_records.iter();
            let own = records.find(|own| own.handle == owner);
            sheet.layout = own
                .map(|own| own.name.as_str())
                .filter(|name| !name.starts_with('*'))
                .unwrap_or("Model")
                .to_string();
            loose.push(sheet);
        }
    }
    sheets.sort_by_key(|(tab, sheet)| (*tab, sheet.insert));
    loose.sort_by_key(|sheet| sheet.insert);
    (sheets.into_iter().map(|(_, sheet)| sheet).collect(), loose)
}

/// Why no title block of the drawing can change now, as far as its layers
/// tell.
pub fn locked(document: &Document, sheets: &[TitleSheet]) -> Option<String> {
    let closed = |name: &str| {
        let layer = document.layers.get(name);
        layer.is_some_and(|own| own.is_locked() || own.is_frozen())
    };
    let own = sheets.iter().filter_map(|sheet| {
        let entity = document.get_entity(sheet.insert)?;
        Some(entity.common().layer.as_str())
    });
    let name = std::iter::once(LAYER).chain(own).find(|name| closed(name))?;
    Some(tf!(
        "Unlock and thaw layer \"{}\" first: the title blocks are on it.",
        name
    ))
}

impl Drawing {
    /// The drawing without the library.
    pub fn read(document: &Document) -> Self {
        let blocks = block::designs(document)
            .into_iter()
            .filter_map(|(name, design)| {
                let design = design.ok()?;
                Some(Block {
                    logo: block::logo_of(document.entities_in_block(&name)),
                    by_hand: block::edited_by_hand(document, &name, &design),
                    name,
                    design,
                })
            })
            .collect();
        let (sheets, loose) = title_sheets(document);
        let names = document.block_records.iter().map(|own| own.name.clone());
        Self {
            blocks,
            sheets,
            loose,
            block_names: names.collect(),
            layouts: page::layouts(document)
                .into_iter()
                .map(|own| (own.name.clone(), page::page_mm(own)))
                .collect(),
            windows: page::layouts(document)
                .into_iter()
                .map(|own| (own.name.clone(), page::windows(document, own)))
                .collect(),
            present: page::layouts(document)
                .into_iter()
                .map(|own| (own.name.clone(), page::present(document, own)))
                .collect(),
            fresh: page::layouts(document)
                .into_iter()
                .filter(|own| page::page_mm(own).is_none() || page::is_untouched(document, own, &[]))
                .map(|own| own.name.clone())
                .collect(),
            inch_pages: page::layouts(document)
                .into_iter()
                .filter(|own| own.plot_paper_units == 0)
                .map(|own| own.name.clone())
                .collect(),
            templates: page::templates(document),
            scales: page::scales(document).into_iter().map(|(name, _)| name).collect(),
            properties: document.summary_info.custom_properties.clone(),
            text_styles: document
                .text_styles
                .iter()
                .filter(|style| !style.name.is_empty() && !style.name.contains('|'))
                .map(|style| style.name.clone())
                .collect(),
            inches: page::is_imperial(document) == Some(true),
            library: None,
            files: Vec::new(),
            open_for_new: false,
        }
    }

    pub fn block(&self, name: &str) -> Option<&Block> {
        self.blocks
            .iter()
            .find(|block| same_block(&block.name, name))
    }

    /// Whether a new block cannot have the name `name`.
    pub fn is_taken(&self, name: &str) -> bool {
        self.block_names.iter().any(|own| same_block(own, name))
    }

    /// Where block `name` is used, and the values there.
    pub fn uses(&self, name: &str) -> Vec<(String, Values)> {
        let all = self.sheets.iter().chain(&self.loose);
        all.filter(|sheet| same_block(&sheet.block, name))
            .map(|sheet| (sheet.layout.clone(), sheet.values.clone()))
            .collect()
    }

    pub fn property(&self, name: &str) -> &str {
        self.properties
            .iter()
            .find(|(own, _)| same(own, name))
            .map_or("", |(_, value)| value)
    }

    /// The parts of the design of block `name`.
    pub fn parts(&self, name: &str) -> Option<Layout> {
        layout(&self.block(name)?.design).ok()
    }

    pub fn has_file(&self, name: &str) -> bool {
        self.files.iter().any(|file| same(file, name))
    }

    /// `base`, or `base 2` and so on when `taken` has it.
    pub fn free_name(base: &str, taken: &[String]) -> String {
        std::iter::once(base.to_string())
            .chain((2..).map(|n| format!("{base} {n}")))
            .find(|name| {
                !taken
                    .iter()
                    .any(|own| same(own, name) || same_block(own, name))
            })
            .unwrap_or_default()
    }

    /// The values to choose from when sheets had their own, with the one
    /// chosen in `typed`.
    pub fn chosen(
        &self,
        change: &Change,
        sheets: &[(String, Values)],
        typed: &[(String, String)],
    ) -> Vec<(Join, Option<String>)> {
        let joins = change.joins(sheets, |name| self.property(name));
        joins
            .into_iter()
            .map(|join| {
                let chosen = match &join.values[..] {
                    [] => Some(String::new()),
                    [only] => Some(only.clone()),
                    values => typed
                        .iter()
                        .find(|(own, value)| *own == join.property && values.contains(value))
                        .map(|(_, value)| value.clone()),
                };
                (join, chosen)
            })
            .collect()
    }
}

/// The values that go with `change`, as "Sheet: name: value".
pub fn lost_lines(change: &Change, sheets: &[(String, Values)]) -> Vec<String> {
    change
        .loses(sheets)
        .into_iter()
        .map(|(sheet, prompt, value)| format!("{sheet}: {prompt}: {value}"))
        .collect()
}

/// The properties to write for `joins`, or which one is not chosen.
pub fn shared_values(
    joins: Vec<(Join, Option<String>)>,
) -> Result<Vec<(String, String)>, String> {
    let mut shared = Vec::new();
    for (join, chosen) in joins {
        let Some(value) = chosen else {
            return Err(tf!("Choose the value of \"{}\" for all sheets.", join.prompt));
        };
        if !value.is_empty() {
            shared.push((join.property, value));
        }
    }
    Ok(shared)
}

/// Why `name` cannot be the name of a block and of a file.
pub fn name_problem(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return Some(t!("Enter a name.").into_owned());
    }
    // Windows has devices of these names, with any extension.
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(stem.strip_prefix("COM").or(stem.strip_prefix("LPT")),
            Some(n) if n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    let bad = name.contains(|c: char| c.is_control() || "<>/\\\":;?*|,=`".contains(c))
        || name.chars().count() > 120
        || name.starts_with('.')
        || name.ends_with('.')
        || device;
    bad.then(|| t!("This name cannot be used. Use letters, digits, spaces, - and _.").into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_works_for_a_block_and_for_a_file_on_every_system() {
        for name in ["Title A1", "Büro-Rahmen_2", "COMPANY", "v1.2"] {
            assert_eq!(name_problem(name), None, "{name}");
        }
        for name in [
            "", "  ", "a/b", "a:b", "con", "LPT1.x", ".hidden", "end.", "a*",
        ] {
            assert!(name_problem(name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_free_name_counts_up() {
        let taken = ["title".to_string(), "Title 2".to_string()];
        assert_eq!(Drawing::free_name("Title", &taken), "Title 3");
        assert_eq!(Drawing::free_name("Other", &taken), "Other");
    }
}
