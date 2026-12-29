//! What the windows write to the drawing and to the library, with the calls of
//! the program. Each action is one undo step, and one that fails leaves the
//! drawing as it was.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use ocs_plugin_api::host::{
    CommandRequest, HostApi, HostSettingValue, LayerConfig, TableOperation as Op,
};

use crate::document::entities::{
    AttributeEntity, HorizontalAlignment, Insert, Text, TextHorizontalAlignment, Viewport,
};
use crate::document::objects::ObjectType;
use crate::document::types::Vector3;
use crate::document::{Document, EntityType, Handle};
use crate::drawing::{self, parts, scale_tags, TitleSheet};
use crate::library;
use crate::manage::ValuesRequest;
use crate::page::{self, Present};
use crate::paper::PaperUnits;
use crate::place::{Origin, PlaceRequest, ViewRequest};
use crate::title_block::block::{self, same, same_block, Logo, LAYER};
use crate::title_block::change::{add_revision, carry, change, replaced, Change, Values};
use crate::title_block::layout::{layout, Layout};
use crate::title_block::{store, Design, Source};
use crate::wizard::BuildRequest;

/// The name of the undo step of a change to the title blocks.
pub const UNDO: &str = "TITLEBLOCK";
/// The narrowest a text gets to fit its cell.
const NARROWEST: f64 = 0.7;
/// The height at which texts are measured.
const MEASURED: f64 = 10.0;

type Result<T> = std::result::Result<T, String>;

fn refused(error: impl std::fmt::Display) -> String {
    tf!("Open CAD Studio refused a step: {}", error)
}

/// The calls that change the drawing. It knows whether one did.
pub struct Writer<'a> {
    host: &'a mut dyn HostApi,
    wrote: bool,
    /// The widths of texts by text and style, at the height [`MEASURED`].
    widths: HashMap<(String, String), f64>,
}

/// Runs `action` as one undo step of the drawing.
pub fn step<T>(
    host: &mut dyn HostApi,
    action: impl FnOnce(&mut Writer) -> Result<T>,
) -> Result<T> {
    host.begin_undo_group(UNDO);
    let mut writer = Writer { host, wrote: false, widths: HashMap::new() };
    let result = action(&mut writer);
    let Writer { host, wrote, .. } = writer;
    host.end_undo_group();
    // Without a change of ours the last undo step is one of the user.
    if result.is_err() && wrote {
        let _ = host.run_command(CommandRequest::RunQuiet { line: "U".into() });
    }
    result
}

/// Writes scales as a part of change `version` of the drawing `tab`. A title
/// block that cannot change now stays as it is.
pub fn follow_scales(
    host: &mut dyn HostApi,
    tab: u64,
    version: u64,
    changes: &[(Handle, Vec<(String, String)>)],
) {
    host.begin_undo_group_joining(UNDO, tab, version);
    let mut writer = Writer { host, wrote: false, widths: HashMap::new() };
    for (insert, values) in changes {
        let _ = writer.set_values(*insert, values);
    }
    writer.host.end_undo_group();
}

/// Whether the value of `attribute` comes from a field.
fn has_field(document: &Document, attribute: &AttributeEntity) -> bool {
    let own = attribute.common.xdictionary_handle;
    own.and_then(|own| document.objects.get(&own))
        .is_some_and(|own| matches!(own, ObjectType::Dictionary(own) if own.get("ACAD_FIELD").is_some()))
}

/// The reference `handle` of `document`.
fn insert(document: &Document, handle: Handle) -> Option<&Insert> {
    match document.get_entity(handle) {
        Some(EntityType::Insert(own)) => Some(own),
        _ => None,
    }
}

/// The references to block `name`, also those on no layout.
fn references<'a>(document: &'a Document, name: &'a str) -> impl Iterator<Item = &'a Insert> {
    document.entities().filter_map(move |entity| match entity {
        EntityType::Insert(own) if same_block(&own.block_name, name) => Some(&**own),
        _ => None,
    })
}

/// The name of the block as the drawing spells it.
fn spelled(document: &Document, name: &str) -> Option<String> {
    document.block_records.get(name).map(|own| own.name.clone())
}

/// Where a viewport goes, in the units of its layout.
#[derive(Clone, Copy)]
struct Space {
    center: Vector3,
    size: (f64, f64),
}

/// The gap between a title block and the viewports in its free space.
pub fn gap([left, bottom, right, top]: [f64; 4]) -> f64 {
    5.0_f64.min((right - left).min(top - bottom) * 0.1)
}

impl Space {
    /// In `free`, given in millimetres from the `corner` of the paper as left,
    /// bottom, right and top, with a gap around it.
    fn new([left, bottom, right, top]: [f64; 4], corner: (f64, f64), unit: f64) -> Self {
        let gap = gap([left, bottom, right, top]);
        Self::exact([left + gap, bottom + gap, right - gap, top - gap], corner, unit)
    }

    /// The same without a gap.
    fn exact([left, bottom, right, top]: [f64; 4], corner: (f64, f64), unit: f64) -> Self {
        let middle = |a: f64, b: f64| (a + b) / 2.0 * unit;
        Self {
            center: Vector3::new(corner.0 + middle(left, right), corner.1 + middle(bottom, top), 0.0),
            size: ((right - left) * unit, (top - bottom) * unit),
        }
    }
}

/// The title block `name` of `design` at the corner of the paper of `page`.
fn reference(name: &str, design: &Design, page: &crate::document::objects::Layout) -> Insert {
    let (x, y) = page::paper_corner(page);
    let mut own = Insert::new(name, Vector3::new(x, y, 0.0));
    own.common.layer = LAYER.to_string();
    // The block is in the units of the design, and the page keeps its own.
    let scale = design.sheet.units.to_mm(1.0) * page::units_in_mm(page);
    own.set_scale_unchecked(scale, scale, scale);
    own
}

/// Those of `values` that somebody types in `parts`.
fn typed(parts: &Layout, values: &Values) -> Vec<(String, String)> {
    let own = parts.values.iter().filter(|value| value.source.is_typed());
    own.filter_map(|value| {
        let tag = value.tag.to_uppercase();
        let own = values.get(&tag)?.clone();
        Some((tag, own))
    })
    .collect()
}

impl Writer<'_> {
    fn document(&self) -> &Document {
        self.host.document()
    }

    fn table(&mut self, operation: Op) -> Result<Handle> {
        let made = self.host.table_operation(operation).map_err(refused)?;
        self.wrote = true;
        Ok(made)
    }

    fn run(&mut self, line: String) -> Result<()> {
        let request = CommandRequest::RunQuiet { line };
        let outcome = self.host.run_command(request).map_err(refused)?;
        self.wrote = true;
        outcome.error.map_or(Ok(()), |error| Err(refused(error)))
    }

    fn add(&mut self, entity: EntityType) -> Result<Handle> {
        let handle = self.host.add_entity(entity);
        if handle.is_null() {
            return Err(refused(t!("an object cannot be added")));
        }
        self.wrote = true;
        Ok(handle)
    }

    fn update(&mut self, entities: Vec<EntityType>) -> Result<()> {
        if entities.is_empty() {
            return Ok(());
        }
        let done = self.host.update_entities(entities);
        self.wrote |= done.contains(&true);
        if done.contains(&false) {
            return Err(refused(t!("an object cannot be changed")));
        }
        Ok(())
    }

    fn remove(&mut self, handles: Vec<Handle>) -> Result<()> {
        if handles.is_empty() {
            return Ok(());
        }
        let done = self.host.remove_entities(handles);
        self.wrote |= done.contains(&true);
        if done.contains(&false) {
            return Err(refused(t!("an object cannot be removed")));
        }
        Ok(())
    }

    /// Finds the widths of `texts`, given with their styles. The program draws
    /// the letters, so it measures them: it works out the start of a text from
    /// its right end when the start it gets cannot be right.
    fn measure(&mut self, texts: impl IntoIterator<Item = (String, String)>) -> Result<()> {
        let mut wanted: Vec<(String, String)> = texts
            .into_iter()
            .filter(|own| !own.0.trim().is_empty() && !self.widths.contains_key(own))
            .collect();
        wanted.sort();
        wanted.dedup();
        if wanted.is_empty() {
            return Ok(());
        }
        let probes = wanted.iter().map(|(text, style)| {
            let far = MEASURED * (100.0 + 10.0 * text.chars().count() as f64);
            let mut own = Text::new();
            own.value.clone_from(text);
            own.style.clone_from(style);
            own.height = MEASURED;
            own.insertion_point = Vector3::new(-far, 0.0, 0.0);
            own.alignment_point = Some(Vector3::ZERO);
            own.horizontal_alignment = TextHorizontalAlignment::Right;
            own.common.layer = LAYER.to_string();
            EntityType::Text(Box::new(own))
        });
        // Added and removed in one undo step, they leave nothing.
        let made = self.host.add_entities(probes.collect());
        let found: Vec<Option<f64>> = made
            .iter()
            .map(|handle| match self.document().get_entity(*handle) {
                Some(EntityType::Text(own)) => Some(-own.insertion_point.x),
                _ => None,
            })
            .collect();
        self.host.remove_entities(made.into_iter().filter(|own| !own.is_null()).collect());
        for (own, width) in wanted.into_iter().zip(found) {
            let width = width.ok_or_else(|| refused(t!("a text cannot be measured")))?;
            self.widths.insert(own, width);
        }
        Ok(())
    }

    fn width(&self, text: &str, style: &str, height: f64) -> f64 {
        let own = self.widths.get(&(text.to_string(), style.to_string()));
        own.copied().unwrap_or(0.0) * height / MEASURED
    }

    /// Gives the texts that end or have their middle at a point their starts,
    /// which other programs draw them from.
    fn settle(&mut self, entities: &mut [EntityType]) -> Result<()> {
        let justified = |entity: &EntityType| match entity {
            EntityType::Text(own) if own.horizontal_alignment != TextHorizontalAlignment::Left => {
                Some((own.value.clone(), own.style.clone()))
            }
            // A definition shows its tag.
            EntityType::AttributeDefinition(own)
                if own.horizontal_alignment != HorizontalAlignment::Left =>
            {
                Some((own.tag.clone(), own.text_style.clone()))
            }
            _ => None,
        };
        self.measure(entities.iter().filter_map(justified))?;
        for entity in entities {
            let Some((text, style)) = justified(entity) else { continue };
            match entity {
                EntityType::Text(own) => {
                    let width = self.width(&text, &style, own.height);
                    let middle = own.horizontal_alignment == TextHorizontalAlignment::Center;
                    own.insertion_point.x -= if middle { width / 2.0 } else { width };
                }
                EntityType::AttributeDefinition(own) => {
                    let width = self.width(&text, &style, own.height);
                    let middle = own.horizontal_alignment == HorizontalAlignment::Center;
                    own.insertion_point.x -= if middle { width / 2.0 } else { width };
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn ensure_layer(&mut self) -> Result<()> {
        if self.document().layers.get(LAYER).is_none() {
            let config = LayerConfig { name: LAYER.into(), ..Default::default() };
            self.table(Op::LayerCreate { config })?;
        }
        Ok(())
    }

    /// The objects of the block of `design`, ready for the drawing or a file.
    fn entities(
        &mut self,
        design: &Design,
        parts: &Layout,
        logo: Option<&Logo>,
    ) -> Result<Vec<EntityType>> {
        let mut made =
            block::entities(self.document(), design, parts, logo).map_err(|_| too_long())?;
        self.settle(&mut made)?;
        Ok(made)
    }

    fn set_properties(&mut self, properties: &[(String, String)]) -> Result<()> {
        if properties.is_empty() {
            return Ok(());
        }
        self.table(Op::CustomPropertiesSet { properties: properties.to_vec() })?;
        Ok(())
    }

    /// Adds the properties that `design` reads and the drawing does not have.
    fn ensure_properties(&mut self, design: &Design) -> Result<()> {
        let own = &self.document().summary_info.custom_properties;
        // A field does not find a name with spaces around it.
        let spaced = |name: &str| {
            name.trim() != name && design.properties().iter().any(|want| same(want, name))
        };
        if own.iter().any(|(name, _)| spaced(name)) {
            let all = own.iter().map(|(name, value)| {
                let name = if spaced(name) { name.trim() } else { name };
                (name.to_string(), value.clone())
            });
            let custom = Some(all.collect());
            self.table(Op::DrawingPropertiesSet {
                title: None,
                subject: None,
                author: None,
                keywords: None,
                comments: None,
                revision_number: None,
                hyperlink_base: None,
                custom,
            })?;
        }
        let mut missing: Vec<(String, String)> = Vec::new();
        for want in design.properties() {
            let known = self.document().summary_info.custom_properties.iter();
            if !known.chain(&missing).any(|(name, _)| same(name, want)) {
                missing.push((want.trim().to_string(), String::new()));
            }
        }
        self.set_properties(&missing)
    }

    /// Makes block `name` of `design`, or makes it again. The references
    /// follow with [`Writer::sync`].
    fn write_block(&mut self, name: &str, design: &Design, logo: Option<&Logo>) -> Result<()> {
        let parts = layout(design).map_err(|error| error.message())?;
        self.ensure_layer()?;
        let mut entities = self.entities(design, &parts, logo)?.into_iter();
        let known = spelled(self.document(), name);
        let name = known.clone().unwrap_or_else(|| name.to_string());
        if known.is_some() {
            let members = self.document().entities_in_block(&name);
            let members = members
                .filter(|own| !matches!(own, EntityType::Block(_) | EntityType::BlockEnd(_)))
                .map(|own| own.common().handle);
            let members = members.collect();
            self.remove(members)?;
        } else if let Some(border) = entities.next() {
            // A block needs an object of the drawing to begin with.
            let border = self.add(border)?;
            let made = self.table(Op::BlockCreate {
                name: name.clone(),
                entities: vec![border],
                base_point: [0.0; 3],
                erase_originals: true,
                description: None,
            });
            if let Err(error) = made {
                // It is still in the drawing itself.
                self.host.remove_entities(vec![border]);
                return Err(error);
            }
        }
        let mut definitions = Vec::new();
        for entity in entities {
            let tag = match &entity {
                EntityType::AttributeDefinition(own) => Some(own.tag.clone()),
                _ => None,
            };
            let handle = self.table(Op::BlockEntityAdd { block: name.clone(), entity })?;
            definitions.extend(tag.map(|tag| (tag, handle)));
        }
        self.table(Op::BlockUnitsSet { name, units: block::units(design) })?;
        self.ensure_properties(design)?;
        // Each command makes the program copy the drawing again for the next
        // question, so all is asked before the first one.
        let mut lines = Vec::new();
        for value in &parts.values {
            // A field wants the name as the drawing spells it.
            let source = match &value.source {
                Source::Shared(own) => {
                    let mut all = self.document().summary_info.custom_properties.iter();
                    let known = all.find(|(name, _)| same(name, own));
                    Source::Shared(known.map_or(own, |(name, _)| name).clone())
                }
                other => other.clone(),
            };
            let host = definitions.iter().find(|(tag, _)| *tag == value.tag);
            if let (Some(code), Some((_, host))) = (source.code(), host) {
                // The mark before the command keeps the program from trying
                // its first word alone, which shows an error. The brackets keep
                // the quotes at the end of a code.
                lines.push(format!("' -FIELD {:X} CODE %<{code}>%", host.value()));
            }
        }
        for line in lines {
            self.run(line)?;
        }
        Ok(())
    }

    /// Gives the references of block `name` the values of its definition. They
    /// keep what they have by tag.
    fn sync(&mut self, name: &str) -> Result<()> {
        let Some(name) = spelled(self.document(), name) else { return Ok(()) };
        if references(self.document(), &name).next().is_none() {
            return Ok(());
        }
        self.run(format!("ATTSYNC {name}"))
    }

    /// Makes `attributes` anew, without the fields they had.
    fn renew(&mut self, attributes: Vec<AttributeEntity>) -> Result<()> {
        self.remove(attributes.iter().map(|own| own.common.handle).collect())?;
        for mut own in attributes {
            own.common.handle = Handle::NULL;
            own.common.xdictionary_handle = None;
            self.add(EntityType::AttributeEntity(Box::new(own)))?;
        }
        Ok(())
    }

    /// Gives the attributes of the references to `name` the tags of a changed
    /// design, so that ATTSYNC finds their values. One that is not shared any
    /// more keeps what it shows, without its field.
    fn follow(&mut self, name: &str, change: &Change, new: &Layout) -> Result<()> {
        let typed: Vec<String> = new
            .values
            .iter()
            .filter(|value| value.source.code().is_none())
            .map(|value| value.tag.to_uppercase())
            .collect();
        let (mut renamed, mut plain, mut gone) = (Vec::new(), Vec::new(), Vec::new());
        let document = self.document();
        for own in references(document, name).flat_map(|own| &own.attributes) {
            let Some(to) = change.tags.get(&own.tag.to_uppercase()) else {
                gone.push(own.common.handle);
                continue;
            };
            let mut next = own.clone();
            next.tag.clone_from(to);
            if typed.contains(to) && has_field(document, own) {
                plain.push(next);
            } else if next.tag != own.tag {
                renamed.push(EntityType::AttributeEntity(Box::new(next)));
            }
        }
        self.remove(gone)?;
        self.update(renamed)?;
        self.renew(plain)
    }

    /// Writes `values` on the title block `handle`. They are plain text.
    fn set_values(&mut self, handle: Handle, values: &[(String, String)]) -> Result<()> {
        self.set_all_values(&[(handle, values.to_vec())])
    }

    /// The same for many title blocks at once: after each change the program
    /// copies all of the drawing for the next question.
    fn set_all_values(&mut self, all: &[(Handle, Vec<(String, String)>)]) -> Result<()> {
        let document = self.document();
        let (mut changed, mut plain) = (Vec::new(), Vec::new());
        let own = all.iter().filter_map(|(handle, values)| Some((insert(document, *handle)?, values)));
        for (attribute, values) in
            own.flat_map(|(own, values)| own.attributes.iter().map(move |one| (one, values)))
        {
            let new = values.iter().find(|(tag, _)| tag.eq_ignore_ascii_case(&attribute.tag));
            let Some((_, value)) = new else { continue };
            let mut next = attribute.clone();
            next.set_value(value.clone());
            if has_field(document, attribute) {
                plain.push(next);
            } else if attribute.get_value() != value {
                changed.push(EntityType::AttributeEntity(Box::new(next)));
            }
        }
        self.update(changed)?;
        self.renew(plain)
    }

    /// Makes the title blocks of `sheets` show the scale of the viewports there.
    pub fn show_scales(&mut self, sheets: &[TitleSheet]) -> Result<()> {
        let document = self.document();
        let mut tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut all = Vec::new();
        for sheet in sheets {
            let Some(scale) = &sheet.scale else { continue };
            let own = tags.entry(sheet.block.to_lowercase()).or_insert_with(|| {
                parts(document, &sheet.block).map_or(Vec::new(), |own| scale_tags(&own).collect())
            });
            let values = own.iter().map(|tag| (tag.clone(), scale.clone())).collect();
            all.push((sheet.insert, values));
        }
        self.set_all_values(&all)
    }

    /// Makes the values on the layouts narrower where their cells ask for it,
    /// and tells which still do not fit.
    pub fn fit(&mut self) -> Result<Vec<String>> {
        let document = self.document();
        let (sheets, _) = drawing::title_sheets(document);
        let mut layouts: BTreeMap<String, Option<Layout>> = BTreeMap::new();
        let mut found: Vec<(String, String, f64, AttributeEntity)> = Vec::new();
        for sheet in sheets {
            let block = sheet.block.to_lowercase();
            let own = layouts.entry(block).or_insert_with(|| parts(document, &sheet.block));
            let (Some(own), Some(insert)) = (own, insert(document, sheet.insert)) else {
                continue;
            };
            let scale = insert.x_scale().abs();
            for attribute in &insert.attributes {
                let value = own.values.iter().find(|v| v.tag.eq_ignore_ascii_case(&attribute.tag));
                if let Some(value) = value {
                    let room = value.label.width * scale;
                    let tag = value.tag.clone();
                    found.push((sheet.layout.clone(), tag, room, attribute.clone()));
                }
            }
        }
        let texts = found.iter().map(|(.., own)| (own.get_value().to_string(), own.text_style.clone()));
        self.measure(texts.collect::<Vec<_>>())?;
        let (mut lines, mut changed) = (Vec::new(), Vec::new());
        for (sheet, tag, room, mut own) in found {
            let width = self.width(own.get_value(), &own.text_style, own.height);
            let factor = if width > room { room / width } else { 1.0 };
            if factor < NARROWEST {
                lines.push(tf!("{}: \"{}\" is too long for its cell.", sheet, tag));
            }
            let factor = factor.max(NARROWEST);
            if (own.width_factor - factor).abs() > 1e-9 {
                own.width_factor = factor;
                changed.push(EntityType::AttributeEntity(Box::new(own)));
            }
        }
        self.update(changed)?;
        Ok(lines)
    }

    /// Makes the block of `request` again, and its sheets follow.
    fn change_block(
        &mut self,
        request: &BuildRequest,
        follow: fn(&Layout, &Layout) -> Change,
    ) -> Result<()> {
        let new = layout(&request.design).map_err(|error| error.message())?;
        self.set_properties(&request.shared)?;
        if let Some(old) = parts(self.document(), &request.name) {
            self.follow(&request.name, &follow(&old, &new), &new)?;
        }
        self.write_block(&request.name, &request.design, request.logo.as_ref())?;
        self.sync(&request.name)?;
        let (mut sheets, _) = drawing::title_sheets(self.document());
        sheets.retain(|sheet| same_block(&sheet.block, &request.name));
        self.show_scales(&sheets)
    }

    /// Gives layout `name` a page of `size` millimetres. `anew` also gives it
    /// the units of the drawing and the scale 1:1.
    fn set_page(&mut self, name: &str, size: (f64, f64), anew: bool) -> Result<()> {
        let document = self.document();
        let own = page::layout(document, name).ok_or_else(|| no_layout(name))?;
        let units = match page::is_imperial(document) {
            Some(true) => PaperUnits::Inches,
            _ => PaperUnits::Millimeters,
        };
        let (texts, reals, ints) = page::setup(own, size, anew.then_some(units));
        self.table(Op::LayoutSetPlotSettings { name: name.into(), texts, reals, ints })?;
        Ok(())
    }

    /// Sets up a layout: its page, its title block and its viewports. Tells
    /// whether there is a view to move to its part of the model.
    fn put(&mut self, request: &PlaceRequest, own: Option<(&str, &Design)>) -> Result<bool> {
        let tab = request.layout.as_str();
        if request.new {
            self.table(Op::LayoutCreate { name: tab.into() })?;
        }
        let sheet = page::layout(self.document(), tab).ok_or_else(|| no_layout(tab))?;
        let present = page::present(self.document(), sheet);
        let anew = request.new || page::page_mm(sheet).is_none() || {
            // Its units are no choice of the user, and its viewport, which has
            // its size in them, goes in the free space.
            let (ours, _) = drawing::title_sheets(self.document());
            let ours: Vec<_> = ours.iter().map(|sheet| sheet.insert).collect();
            (own.is_none() || request.page && (request.fit || request.views.is_some()))
                && page::is_untouched(self.document(), sheet, &ours)
        };
        if anew || request.page {
            let inches = page::is_imperial(self.document()) == Some(true);
            let size = own.map_or(page::bare_page(inches), |(_, own)| own.sheet.size_mm());
            self.set_page(tab, size, anew)?;
        }
        let selected = self.host.selection();
        self.table(Op::LayoutSetCurrent { name: tab.into() })?;
        let placed = own.map(|(name, design)| self.put_block(request, name, design)).transpose()?;
        let mut aim = false;
        if let Some(views) = &request.views {
            let first = match present {
                Present::First(handle) => Some(handle),
                // The program makes one when a layout is opened first.
                Present::Unopened => self.only_viewport(tab)?,
                Present::Nothing => None,
                // They are those of the user.
                Present::Kept => return Err(refused(tab)),
            };
            aim = self.put_views(tab, first, views)?;
        } else if let (Some((_, design)), true) = (own, request.fit) {
            let free = layout(design).ok().map(|own| own.free_mm(design));
            let own = page::layout(self.document(), tab).ok_or_else(|| no_layout(tab))?;
            let windows = page::windows(self.document(), own);
            let (corner, unit) = (page::paper_corner(own), page::units_in_mm(own));
            if let Some((free, page::Room::Fit(handle))) = free.map(|own| (own, windows.room(own))) {
                self.fit_view(handle, Space::new(free, corner, unit))?;
            }
        }
        if let Some(handle) = placed {
            let (mut sheets, _) = drawing::title_sheets(self.document());
            sheets.retain(|sheet| sheet.insert == handle);
            self.show_scales(&sheets)?;
        }
        if anew || request.page {
            // Shows all of the page. The sheet is there without it.
            let _ = self.run("ZOOM E".into());
        }
        // What the user has selected on this layout stays selected.
        let own = page::layout(self.document(), tab).ok_or_else(|| no_layout(tab))?;
        let left = selected.into_iter().filter(|handle| {
            let entity = self.document().get_entity(*handle);
            entity.is_some_and(|entity| entity.common().owner_handle == own.block_record)
        });
        let left: Vec<Handle> = left.collect();
        self.host.set_selection(&left).map_err(refused)?;
        Ok(aim)
    }

    /// The viewport of layout `tab` when it has just one.
    fn only_viewport(&self, tab: &str) -> Result<Option<Handle>> {
        let own = page::layout(self.document(), tab).ok_or_else(|| no_layout(tab))?;
        let own = page::viewports(self.document(), own);
        Ok(own.first().copied().filter(|_| own.len() == 1))
    }

    /// Puts a title block on the layout of `request`, which is on the screen.
    /// One that is there goes, and its values with the same names come along.
    fn put_block(&mut self, request: &PlaceRequest, name: &str, design: &Design) -> Result<Handle> {
        let new = layout(design).map_err(|error| error.message())?;
        let tab = request.layout.as_str();
        let document = self.document();
        let mut values = Values::new();
        let (mut sheets, _) = drawing::title_sheets(document);
        sheets.retain(|sheet| sheet.layout == tab);
        for sheet in &sheets {
            if let Some(old) = parts(document, &sheet.block) {
                values.extend(carry(&old, &new, &sheet.values).0);
            }
        }
        values.extend(request.values.clone());
        self.remove(sheets.iter().map(|sheet| sheet.insert).collect())?;

        let own = page::layout(self.document(), tab).ok_or_else(|| no_layout(tab))?;
        let record = own.block_record;
        let block = spelled(self.document(), name).unwrap_or_else(|| name.to_string());
        let entity = reference(&block, design, own);
        self.ensure_layer()?;
        let handle = self.add(EntityType::Insert(Box::new(entity)))?;
        self.check_owner(handle, record, tab)?;
        self.sync(&block)?;
        self.set_values(handle, &typed(&new, &values))?;
        Ok(handle)
    }

    /// What is added goes in the viewport that the user is in.
    fn check_owner(&self, handle: Handle, record: Handle, tab: &str) -> Result<()> {
        let owner = self.document().get_entity(handle).map(|own| own.common().owner_handle);
        if owner == Some(record) {
            return Ok(());
        }
        Err(tf!("Leave the viewport of sheet \"{}\" first.", tab))
    }

    /// Makes the viewports of layout `tab`, which is on the screen. `first` is
    /// the one that the program made, and becomes the first of them. Tells
    /// whether there is one to move to its part of the model.
    fn put_views(
        &mut self,
        tab: &str,
        mut first: Option<Handle>,
        views: &[ViewRequest],
    ) -> Result<bool> {
        let own = page::layout(self.document(), tab).ok_or_else(|| no_layout(tab))?;
        let (corner, unit) = (page::paper_corner(own), page::units_in_mm(own));
        let (record, page_unit) = (own.block_record, page::page_unit(self.document(), own));
        if views.is_empty() {
            self.remove(first.into_iter().collect())?;
            return Ok(false);
        }
        // Asked once: each command makes the program copy the drawing again.
        let model = self.extents();
        let templates = page::templates(self.document());
        let mut aim = false;
        for view in views {
            let space = Space::exact(view.frame, corner, unit);
            let mut own = match first.take() {
                Some(handle) => self.viewport(handle)?,
                None => Box::new(Viewport::new()),
            };
            own.center = space.center;
            (own.width, own.height) = space.size;
            own.view_height = own.height;
            let handle = if own.common.handle.is_null() {
                let handle = self.add(EntityType::Viewport(own))?;
                self.check_owner(handle, record, tab)?;
                handle
            } else {
                let handle = own.common.handle;
                self.update(vec![EntityType::Viewport(own)])?;
                handle
            };
            let template = view.template.as_ref();
            let template = template.and_then(|name| templates.iter().find(|own| own.name == *name));
            let wanted = template.and_then(|own| own.scale.as_ref()).or(view.scale.as_ref());
            let (name, factor) = match (wanted, model) {
                (Some(name), _) => {
                    let factor = page::scale_named(self.document(), name);
                    (Some(name.clone()), factor.ok_or_else(|| refused(name))?)
                }
                (None, Some((min, max))) => {
                    let (w, h) = (max.0 - min.0, max.1 - min.1);
                    let most = (space.size.0 / w.max(1e-9)).min(space.size.1 / h.max(1e-9));
                    page::best_scale(self.document(), most / page_unit)
                }
                // With nothing to show yet the view stays free to move.
                (None, None) => (Some("1:1".to_string()), page::paper_in_unit(self.document())),
            };
            // These commands take the selected viewport, and link the notes in
            // it to the scale and its layers to the template.
            self.host.set_selection(&[handle]).map_err(refused)?;
            // The program makes the usual scales of a drawing without any when
            // one is set inside a viewport. This is the only one so far.
            let none = |own: &ObjectType| !matches!(own, ObjectType::Scale(_));
            if self.document().objects.values().all(none) {
                self.run("MSPACE".into())?;
                let set = self.run("CANNOSCALE 1:1".into());
                self.run("PSPACE".into())?;
                set?;
            }
            // Only a scale of the list can be linked.
            let lacking = name.as_deref().map(|own| page::lacking(self.document(), own));
            for (name, ratio) in lacking.unwrap_or_default() {
                self.run(format!("SCALELISTEDIT ADD {name} {ratio}"))?;
            }
            // It takes one word. A scale of the list is known by its factor too,
            // in the units of the page.
            let word = |own: &String| !own.contains(|c: char| c.is_whitespace() || c == '"');
            self.run(match name.filter(word) {
                Some(name) => format!("VPSCALE {name}"),
                None => format!("VPSCALE {factor}"),
            })?;
            let factor = factor * page_unit;
            if let Some(name) = &view.template {
                self.run(format!("VIEWTEMPLATE LINK \"{name}\""))?;
            }
            let mut own = self.viewport(handle)?;
            let middle = model.map_or((0.0, 0.0), |(min, max)| {
                ((min.0 + max.0) / 2.0, (min.1 + max.1) / 2.0)
            });
            own.view_target = Vector3::new(middle.0, middle.1, 0.0);
            own.view_center = Vector3::ZERO;
            own.view_height = own.height / factor;
            // Only one that shows all of the model has nothing to aim at.
            own.status.locked = views.len() == 1 && wanted.is_none() && model.is_some();
            aim |= !own.status.locked && model.is_some();
            self.update(vec![EntityType::Viewport(own)])?;
        }
        Ok(aim)
    }

    /// Puts the only viewport of the layout on the screen in `space`.
    fn fit_view(&mut self, handle: Handle, space: Space) -> Result<()> {
        let mut own = self.viewport(handle)?;
        let scale = page::scale_of(&own);
        let unit = self.page_unit(&own);
        let keep = page::is_chosen(self.document(), &own, unit);
        own.center = space.center;
        (own.width, own.height) = space.size;
        own.view_height = own.height / scale;
        self.update(vec![EntityType::Viewport(own)])?;
        if keep || self.extents().is_none() {
            return Ok(());
        }
        self.show_model(handle)
    }

    /// The page unit of the layout that has `vp`.
    fn page_unit(&self, vp: &Viewport) -> f64 {
        let layouts = page::layouts(self.document());
        let own = layouts.iter().find(|own| own.block_record == vp.common.owner_handle);
        own.map_or(1.0, |own| page::page_unit(self.document(), own))
    }

    fn viewport(&self, handle: Handle) -> Result<Box<Viewport>> {
        match self.document().get_entity(handle) {
            Some(EntityType::Viewport(own)) => Ok(own.clone()),
            _ => Err(refused(t!("an object cannot be changed"))),
        }
    }

    /// Shows all of the model in the only viewport of the layout on the
    /// screen, at the largest scale of the list that shows it all.
    fn show_model(&mut self, handle: Handle) -> Result<()> {
        let own = self.viewport(handle)?;
        let (width, height) = (own.width, own.height);
        let model = self.extents().map(|(min, max)| {
            let middle = ((min.0 + max.0) / 2.0, (min.1 + max.1) / 2.0);
            (middle, (max.0 - min.0, max.1 - min.1))
        });
        let unit = self.page_unit(&own);
        let document = self.document();
        let (target, (scale, factor)) = match model {
            Some((target, (w, h))) => {
                let most = (width / w.max(1e-9)).min(height / h.max(1e-9)) / unit;
                (target, page::best_scale(document, most))
            }
            // With nothing to show yet the view stays free to move.
            None => ((0.0, 0.0), (Some("1:1".to_string()), page::paper_in_unit(document))),
        };
        let factor = factor * unit;
        // The program links the scale of the notes when a command sets the
        // scale inside the viewport. The layout has only this one.
        self.run("MSPACE".into())?;
        let named = scale.as_deref().filter(|own| !own.contains(char::is_whitespace));
        let set = match named {
            Some(name) => self.run(format!("CANNOSCALE {name}")),
            None => self
                .run("CANNOSCALE 1:1".into())
                .and_then(|()| self.run(format!("ZOOM {factor:.12}XP"))),
        };
        self.run("PSPACE".into())?;
        set?;
        let mut own = self.viewport(handle)?;
        own.view_target = Vector3::new(target.0, target.1, 0.0);
        own.view_center = Vector3::ZERO;
        own.view_height = own.height / factor;
        own.status.locked = model.is_some();
        self.update(vec![EntityType::Viewport(own)])
    }

    /// The corners of what is in the model.
    fn extents(&mut self) -> Option<((f64, f64), (f64, f64))> {
        let corner = |host: &dyn HostApi, name: &str| {
            let Some(HostSettingValue::Text(own)) = host.system_variable(name) else {
                return None;
            };
            let mut own = own.split(',').map(|n| n.trim().parse::<f64>().ok());
            Some((own.next()??, own.next()??))
        };
        let min = corner(self.host, "EXTMIN")?;
        let max = corner(self.host, "EXTMAX")?;
        let all = [min.0, min.1, max.0, max.1];
        let (w, h) = (max.0 - min.0, max.1 - min.1);
        // An empty model has corners that are turned round, or none.
        let some = all.iter().all(|n| n.is_finite() && n.abs() < 1e19);
        (some && w >= 0.0 && h >= 0.0 && w.max(h) > 1e-9).then_some((min, max))
    }
}

fn no_layout(name: &str) -> String {
    tf!("Layout \"{}\" is not in the drawing.", name)
}

fn too_long() -> String {
    t!("The design has too many cells to be kept. Remove some.").into_owned()
}

/// Whether a command waits for its next step. It would take the first command of
/// the plugin as its answer.
pub fn is_busy(host: &mut dyn HostApi) -> bool {
    // No object has this handle, so a command never gets it.
    let pick = CommandRequest::Entity { handle: Handle::NULL, point: [0.0; 3] };
    host.run_command(pick).is_err_and(|error| error.contains("does not exist"))
}

/// Why no title block can change now. Nothing changes while this is found out.
pub fn barrier(host: &mut dyn HostApi) -> Option<String> {
    // The program tells only by an error whether scripts may run commands, and
    // Enter does nothing while no command waits for it.
    let scripts = host.run_command(CommandRequest::Enter);
    if scripts.is_err_and(|error| error.contains("SCRIPTCOMMANDS")) {
        return Some(
            t!("Type SCRIPTCOMMANDS 1 on the command line first: the title blocks need commands of the program.")
                .into_owned(),
        );
    }
    let document = host.document();
    let ordinary = document.block_records.iter().find(|own| {
        !own.name.starts_with('*') && !own.name.contains('|') && !own.flags.is_xref
    });
    if let Some(name) = ordinary.map(|own| own.name.clone()) {
        // Always refused, as a block cannot hold itself, but an open block
        // editor is refused first and with other words.
        let entity = EntityType::Insert(Box::new(Insert::new(&name, Vector3::ZERO)));
        let probe = host.table_operation(Op::BlockEntityAdd { block: name, entity });
        if probe.is_err_and(|error| error.contains("block editor")) {
            return Some(t!("Close the block editor first.").into_owned());
        }
    }
    let document = host.document();
    let (mut sheets, loose) = drawing::title_sheets(document);
    sheets.extend(loose);
    drawing::locked(document, &sheets)
}

fn ready(host: &mut dyn HostApi) -> Result<()> {
    barrier(host).map_or(Ok(()), Err)
}

/// Carries out Finish of the wizard, and returns what to tell.
pub fn build(host: &mut dyn HostApi, request: &BuildRequest) -> Result<Vec<String>> {
    let parts = layout(&request.design).map_err(|error| error.message())?;
    store::to_pieces(&request.design).map_err(|_| too_long())?;
    // Also for a file: the program measures its texts.
    ready(host)?;
    let mut lines = Vec::new();
    // First: when it fails, the drawing has not changed.
    if let Some(folder) = &request.library {
        let path = library::path(folder, &request.name);
        if is_open(host, &path) {
            return Err(t!("Cannot write to the current drawing file.").into_owned());
        }
        let entities = step(host, |own| {
            own.entities(&request.design, &parts, request.logo.as_ref())
        })?;
        let source = host.document();
        library::write(source, folder, &request.name, &request.design, &parts, entities)?;
        lines.push(tf!("Title block saved: {}", path.display()));
    }
    if request.to_drawing {
        let long = step(host, |own| {
            if request.change {
                own.change_block(request, change)?;
                return own.fit();
            }
            own.write_block(&request.name, &request.design, request.logo.as_ref())?;
            Ok(Vec::new())
        })?;
        lines.push(tf!("Title block \"{}\" is in the drawing.", request.name));
        lines.extend(long);
    }
    Ok(lines)
}

/// Whether the drawing in front is the file `path`. The program does not tell
/// a plugin of the files in other tabs.
fn is_open(host: &dyn HostApi, path: &Path) -> bool {
    host.document_path(host.tab_id())
        .is_some_and(|own| library::same_path(&own, path))
}

/// Sets up a sheet.
pub fn place(host: &mut dyn HostApi, request: &PlaceRequest) -> Result<Vec<String>> {
    ready(host)?;
    let own = match &request.from {
        None => None,
        Some(Origin::Drawing(name)) => {
            let own = block::design_of(host.document().entities_in_block(name));
            let Some(Ok(design)) = own else {
                return Err(tf!("\"{}\" is not a title block.", name));
            };
            Some((name.as_str(), design))
        }
        Some(Origin::New(name, block)) => Some((name.as_str(), block.design.clone())),
        Some(Origin::Update(request)) => Some((request.name.as_str(), request.design.clone())),
    };
    if let Some((_, design)) = &own {
        layout(design).map_err(|error| error.message())?;
    }
    let own = own.as_ref().map(|(name, design)| (*name, design));
    let mut lines = step(host, |writer| {
        match (&request.from, own) {
            (Some(Origin::New(name, block)), Some((_, design))) => {
                writer.write_block(name, design, block.logo.as_ref())?;
            }
            (Some(Origin::Update(request)), _) => writer.change_block(request, replaced)?,
            _ => {}
        }
        writer.set_properties(&request.shared)?;
        let aim = writer.put(request, own)?;
        let mut lines = writer.fit()?;
        if aim {
            lines.push(t!("Pan each view to its part of the model, then lock it.").into_owned());
        }
        Ok(lines)
    })?;
    lines.insert(0, match own {
        Some((name, _)) => tf!("Title block \"{}\" is on sheet \"{}\".", name, request.layout),
        None => tf!("Sheet \"{}\" is set up.", request.layout),
    });
    Ok(lines)
}

/// Whether somebody moved, turned or scaled the title block `sheet` of `page`.
fn is_moved(
    document: &Document,
    sheet: &TitleSheet,
    page: &crate::document::objects::Layout,
) -> bool {
    let Some(own) = insert(document, sheet.insert) else { return false };
    let design = block::design_of(document.entities_in_block(&sheet.block));
    // Without its design only the place tells.
    let right = design.and_then(|own| own.ok()).map(|design| reference(&sheet.block, &design, page));
    let (x, y) = page::paper_corner(page);
    let far = 0.1 * page::units_in_mm(page);
    let scales = |own: &Insert| [own.x_scale(), own.y_scale()];
    (own.insert_point.x - x).abs() > far
        || (own.insert_point.y - y).abs() > far
        || own.rotation.abs() > 1e-6
        || right.is_some_and(|right| {
            let pairs = scales(own).into_iter().zip(scales(&right));
            pairs.into_iter().any(|(own, right)| (own - right).abs() > 1e-4 * right.abs())
        })
}

/// The title blocks that [`on_sheets`] draws.
struct Batch<'a> {
    name: &'a str,
    design: &'a Design,
    parts: Layout,
    /// The layouts of the set.
    tabs: &'a [String],
    /// Each new one with its values.
    new: Vec<(Insert, Values)>,
    /// Those that go.
    old: Vec<Handle>,
}

/// Draws the title block `name` of `design` on the layouts `tabs`, which Plan
/// Sheets made. `file` is the one of the library when the drawing does not have
/// it yet. The program holds the undo step, so what fails is removed here.
/// Returns what to tell.
pub fn on_sheets(
    host: &mut dyn HostApi,
    name: &str,
    design: &Design,
    file: Option<&drawing::Block>,
    tabs: &[String],
) -> Result<Vec<String>> {
    ready(host)?;
    let parts = layout(design).map_err(|error| error.message())?;
    let document = host.document();
    let (there, _) = drawing::title_sheets(document);
    let name = &spelled(document, name).unwrap_or_else(|| name.to_string());
    let mut lines = Vec::new();
    let mut batch = Batch { name, design, parts, tabs, new: Vec::new(), old: Vec::new() };
    for tab in tabs {
        let page = page::layout(document, tab).ok_or_else(|| no_layout(tab))?;
        if !page::page_mm(page).is_some_and(|size| crate::sheets::fits(design, size)) {
            return Err(tf!("Title block \"{}\" does not have the paper size of sheet \"{}\".", name, tab));
        }
        let own: Vec<_> = there.iter().filter(|sheet| sheet.layout == *tab).collect();
        if own.iter().any(|sheet| is_moved(document, sheet, page)) {
            lines.push(tf!("Sheet \"{}\" keeps the title block that was moved or scaled there.", tab));
            continue;
        }
        if own.len() == 1 && same_block(&own[0].block, name) {
            continue;
        }
        let mut values = Values::new();
        for sheet in own {
            if let Some(old) = drawing::parts(document, &sheet.block) {
                values.extend(carry(&old, &batch.parts, &sheet.values).0);
            }
            batch.old.push(sheet.insert);
        }
        let mut entity = reference(name, design, page);
        entity.common.owner_handle = page.block_record;
        batch.new.push((entity, values));
    }
    let known = document.block_records.get(name).is_some();
    let mut writer = Writer { host, wrote: false, widths: HashMap::new() };
    let mut added = Vec::new();
    if let Err(error) = writer.draw(batch, file, &mut added) {
        writer.host.remove_entities(added);
        if !known {
            let _ = writer.host.table_operation(Op::BlockDelete { name: name.clone() });
        }
        return Err(error);
    }
    // The title blocks are right without this.
    lines.extend(writer.fit().unwrap_or_else(|error| vec![error]));
    Ok(lines)
}

impl Writer<'_> {
    fn draw(
        &mut self,
        batch: Batch,
        file: Option<&drawing::Block>,
        added: &mut Vec<Handle>,
    ) -> Result<()> {
        if let Some(file) = file {
            self.write_block(batch.name, batch.design, file.logo.as_ref())?;
        }
        self.ensure_layer()?;
        let (new, values): (Vec<_>, Vec<_>) = batch.new.into_iter().unzip();
        if !new.is_empty() {
            let made = self.host.add_entities(new.into_iter().map(|own| EntityType::Insert(Box::new(own))).collect());
            added.extend(made.iter().filter(|own| !own.is_null()));
            if added.len() < values.len() {
                return Err(refused(t!("an object cannot be added")));
            }
            // Once for all: it goes through every title block of this name.
            self.sync(batch.name)?;
        }
        let values = values.iter().map(|own| typed(&batch.parts, own));
        self.set_all_values(&added.iter().copied().zip(values).collect::<Vec<_>>())?;
        let (mut sheets, _) = drawing::title_sheets(self.document());
        sheets.retain(|own| same_block(&own.block, batch.name) && batch.tabs.contains(&own.layout));
        self.show_scales(&sheets)?;
        // Last: until here all can go back.
        self.remove(batch.old)
    }
}

/// Writes shared values and the values of sheets.
pub fn values(host: &mut dyn HostApi, request: &ValuesRequest) -> Result<Vec<String>> {
    ready(host)?;
    step(host, |own| {
        own.set_properties(&request.shared)?;
        for (insert, values) in &request.sheets {
            own.set_values(*insert, values)?;
        }
        own.fit()
    })
}

/// Adds a revision to the title blocks `inserts`.
pub fn revise(
    host: &mut dyn HostApi,
    inserts: &[Handle],
    revision: &[String; 4],
) -> Result<Vec<String>> {
    ready(host)?;
    step(host, |own| {
        let (sheets, _) = drawing::title_sheets(own.document());
        for sheet in sheets.iter().filter(|sheet| inserts.contains(&sheet.insert)) {
            let design = block::design_of(own.document().entities_in_block(&sheet.block));
            if let Some(Ok(design)) = design {
                let values = add_revision(&sheet.values, design.revision_rows(), revision);
                own.set_values(sheet.insert, &values)?;
            }
        }
        own.fit()
    })
}

/// Makes the sheets that show a wrong scale show the right one, and returns
/// how many did.
pub fn scales(host: &mut dyn HostApi) -> Result<usize> {
    ready(host)?;
    let document = host.document();
    let (mut sheets, _) = drawing::title_sheets(document);
    sheets.retain(|sheet| {
        parts(document, &sheet.block).is_some_and(|own| sheet.wrong_scale(&own).is_some())
    });
    if !sheets.is_empty() {
        step(host, |own| {
            own.show_scales(&sheets)?;
            own.fit()
        })?;
    }
    Ok(sheets.len())
}
