//! Where the paper of a layout is, and which scales a drawing has: the same
//! rules as the program's own.

use std::collections::BTreeMap;

use crate::document::entities::Viewport;
use crate::document::objects::{Layout, ObjectType, Scale, XRecordValue};
use crate::document::types::Handle;
use crate::document::{Document, EntityType};
use crate::paper::{self, PaperSize, PaperUnits};

/// The layouts of the drawing without the model, in the order of their tabs.
pub fn layouts(document: &Document) -> Vec<&Layout> {
    let mut found: Vec<&Layout> = document
        .objects
        .values()
        .filter_map(|object| match object {
            ObjectType::Layout(own) if !own.name.eq_ignore_ascii_case("Model") => Some(&**own),
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| (a.tab_order, &a.name).cmp(&(b.tab_order, &b.name)));
    found
}

pub fn layout<'a>(document: &'a Document, name: &str) -> Option<&'a Layout> {
    layouts(document).into_iter().find(|own| own.name == name)
}

/// The page as it is seen, in millimetres; none when it was never set up.
pub fn page_mm(layout: &Layout) -> Option<(f64, f64)> {
    let (w, h) = (layout.paper_width, layout.paper_height);
    if w.min(h) <= 1.0 {
        return None;
    }
    // 1 and 3 are a quarter turn.
    Some(if layout.plot_rotation % 2 == 1 { (h, w) } else { (w, h) })
}

/// Texts, numbers and integers, each with its code.
pub type Setup = (Vec<(i16, String)>, Vec<(i16, f64)>, Vec<(i16, i16)>);

/// The page setup that gives `layout` a page of `size` millimetres, as the
/// host's `LayoutSetPlotSettings` takes it: texts, numbers and integers. With
/// `units` the page is set up anew, 1:1 in them; without, the layout is in use
/// and keeps its units and its plot scale.
pub fn setup(
    layout: &Layout,
    size: (f64, f64),
    units: Option<PaperUnits>,
) -> Setup {
    // The medium is stored upright, turned a quarter for a wide page.
    let (short, long) = (size.0.min(size.1), size.0.max(size.1));
    let own = units.unwrap_or(match layout.plot_paper_units {
        0 => PaperUnits::Inches,
        _ => PaperUnits::Millimeters,
    });
    let known = paper::match_dimensions_mm(short, long).filter(|known| {
        let (w, h) = known.portrait_mm();
        (w - short).abs() < 0.01 && (h - long).abs() < 0.01
    });
    let medium = known.cloned().unwrap_or_else(|| {
        PaperSize::custom(own.of_mm(short), own.of_mm(long), own)
    });
    let texts = vec![(4, medium.canonical)];
    let mut numbers = vec![(44, short), (45, long)];
    let mut integers = vec![(73, i16::from(size.0 > size.1))];
    if units.is_some() {
        /// The bit of the plot flags for a scale of the standard list.
        const STANDARD: i32 = 16;
        numbers.extend([(142, 1.0), (143, 1.0), (147, 1.0)]);
        integers.extend([
            (70, (layout.plot_flags.to_bits() | STANDARD) as i16),
            (72, i16::from(own == PaperUnits::Millimeters)),
            // 1:1 in that list.
            (75, 16),
        ]);
    }
    (texts, numbers, integers)
}

fn window(l: &Layout) -> Option<[f64; 4]> {
    let own = [
        l.plot_window_min_x,
        l.plot_window_min_y,
        l.plot_window_max_x,
        l.plot_window_max_y,
    ];
    (l.plot_type == 4 && own[2] > own[0] && own[3] > own[1]).then_some(own)
}

/// Left, bottom, right and top of the page as it is seen, in millimetres.
fn margins(l: &Layout) -> [f64; 4] {
    let (left, bottom) = (l.plot_margin_left, l.plot_margin_bottom);
    let (right, top) = (l.plot_margin_right, l.plot_margin_top);
    match l.plot_rotation {
        1 => [top, left, bottom, right],
        2 => [right, top, left, bottom],
        3 => [bottom, right, top, left],
        _ => [left, bottom, right, top],
    }
}

fn is_fitted(l: &Layout) -> bool {
    l.plot_flags.use_standard_scale && l.plot_scale_type == 0
}

/// The units of the layout in a millimetre of its paper.
pub fn units_in_mm(l: &Layout) -> f64 {
    let page_unit = if l.plot_paper_units == 0 { 25.4 } else { 1.0 };
    if !is_fitted(l) {
        let (paper, units) = (l.plot_scale_numerator, l.plot_scale_denominator);
        if paper > 1e-12 && units > 1e-12 {
            let mm = paper / units * page_unit;
            if mm > 1e-9 {
                return 1.0 / mm;
            }
        }
        return 1.0;
    }
    if let (Some([x0, y0, x1, y1]), Some((w, h))) = (window(l), page_mm(l)) {
        // The window fills the area that the printer reaches.
        let [left, bottom, right, top] = margins(l);
        let mm = ((w - left - right).max(1e-9) / (x1 - x0))
            .min((h - bottom - top).max(1e-9) / (y1 - y0));
        return 1.0 / mm.max(1e-9);
    }
    1.0 / page_unit
}

/// The lower left corner of the paper in the units of the layout.
pub fn paper_corner(l: &Layout) -> (f64, f64) {
    if l.paper_width <= 1e-6 || l.paper_height <= 1e-6 {
        return (0.0, 0.0);
    }
    let (w, h) = if l.plot_rotation % 2 == 1 {
        (l.paper_height, l.paper_width)
    } else {
        (l.paper_width, l.paper_height)
    };
    let unit = units_in_mm(l);
    let (w, h) = (w * unit, h * unit);
    let [left, bottom, right, top] = margins(l);
    let centred = l.plot_flags.plot_centered;
    if let Some([x0, y0, x1, y1]) = window(l) {
        return if centred {
            (
                (x0 + x1 - w) / 2.0 + (right - left) / 2.0 * unit,
                (y0 + y1 - h) / 2.0 + (top - bottom) / 2.0 * unit,
            )
        } else {
            (x0 - l.plot_origin_x * unit, y0 - l.plot_origin_y * unit)
        };
    }
    // Other plots than one of the layout keep the corner of the plotted area
    // as the origin of the paper image, and the page setup leaves the limits
    // around the paper.
    let origin = l.paper_image_origin_x.abs() > 1e-9 || l.paper_image_origin_y.abs() > 1e-9;
    let span = (l.max_limits.0 - l.min_limits.0, l.max_limits.1 - l.min_limits.1);
    let spans = (span.0 - w).abs() <= w * 1e-4 && (span.1 - h).abs() <= h * 1e-4;
    if (l.plot_type != 5 || origin) && spans {
        return l.min_limits;
    }
    let area = match l.plot_type {
        1 => Some((
            (l.min_extents.0, l.min_extents.1),
            (l.max_extents.0, l.max_extents.1),
        )),
        2 => Some((l.min_limits, l.max_limits)),
        _ => None,
    };
    let area = area.filter(|(min, max)| {
        centred && max.0 > min.0 && max.1 > min.1 && max.0 - min.0 < 1e20
    });
    if let Some((min, max)) = area {
        let (paper, units) = (l.plot_scale_numerator, l.plot_scale_denominator);
        let ratio = if is_fitted(l) && paper > 1e-12 && units > 1e-12 {
            paper / units
        } else {
            1.0
        };
        let unit = unit / ratio;
        return (
            (min.0 + max.0 - w / ratio) / 2.0 + (right - left) / 2.0 * unit,
            (min.1 + max.1 - h / ratio) / 2.0 + (top - bottom) / 2.0 * unit,
        );
    }
    (
        -l.paper_image_origin_x - (l.plot_origin_x + left) * unit,
        -l.paper_image_origin_y - (l.plot_origin_y + bottom) * unit,
    )
}

/// The viewport that is the paper itself, which shows no model.
fn paper_viewport(document: &Document, layout: &Layout) -> Handle {
    let own = |handle: &Handle| match document.get_entity(*handle) {
        Some(EntityType::Viewport(vp)) if vp.common.owner_handle == layout.block_record => {
            Some((*handle, vp.id))
        }
        _ => None,
    };
    let members = document
        .block_records
        .iter()
        .find(|record| record.handle == layout.block_record)
        .map_or(&[][..], |record| record.entity_handles.as_slice());
    let listed: Vec<_> = layout.viewports.iter().filter_map(own).collect();
    let held: Vec<_> = members.iter().filter_map(own).collect();
    // All with 2 and up were added before the layout was opened first.
    let mut ids = listed.iter().chain(&held).map(|(_, id)| *id).peekable();
    if ids.peek().is_some() && ids.all(|id| id > 1) {
        return Handle::NULL;
    }
    // Some files number the paper 2, so the order goes before the number.
    listed
        .first()
        .or(held.first())
        .map_or(Handle::NULL, |(handle, _)| *handle)
}

/// Viewports with paper units for one unit of the model, in the unit of
/// [`paper_in_unit`].
pub type Views = Vec<(Handle, f64)>;

/// The viewports that show the model, by the block of their layout.
pub fn views(document: &Document) -> BTreeMap<Handle, Views> {
    let papers: BTreeMap<Handle, (Handle, f64)> = layouts(document)
        .into_iter()
        .map(|own| (own.block_record, (paper_viewport(document, own), page_unit(document, own))))
        .collect();
    let mut found: BTreeMap<Handle, Views> = BTreeMap::new();
    for entity in document.entities() {
        let EntityType::Viewport(vp) = entity else {
            continue;
        };
        let (handle, owner) = (vp.common.handle, vp.common.owner_handle);
        let Some((_, unit)) = papers.get(&owner).filter(|(paper, _)| *paper != handle) else {
            continue;
        };
        if vp.status.is_off {
            continue;
        }
        let scale = scale_of(vp) / unit;
        if scale.is_finite() && scale > 0.0 {
            found.entry(owner).or_default().push((handle, scale));
        }
    }
    found
}

/// The viewports of a layout, and where its paper is.
#[derive(Clone, Debug, PartialEq)]
pub struct Windows {
    corner: (f64, f64),
    /// The units of the layout in a millimetre.
    unit: f64,
    views: Vec<Window>,
}

#[derive(Clone, Debug, PartialEq)]
struct Window {
    handle: Handle,
    /// Left, bottom, right and top.
    sides: [f64; 4],
    /// It has a shape of its own, or its size belongs to a set of sheets.
    fixed: bool,
}

/// How the viewports of a layout stand to the free space of a title block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// They are all in it.
    Enough,
    /// This is the only one, and it can be made to fit.
    Fit(Handle),
    /// They reach out of it, and only the user knows where they belong.
    Crowded,
}

pub fn windows(document: &Document, layout: &Layout) -> Windows {
    /// Marks the viewports of Plan Sheets, whose match lines need their size.
    const PLAN_SHEETS: &str = "OCS_PLANSHEETS";
    let views = views(document).remove(&layout.block_record).unwrap_or_default();
    let own = views.into_iter().filter_map(|(handle, _)| {
        let EntityType::Viewport(vp) = document.get_entity(handle)? else {
            return None;
        };
        let (x, y, w, h) = (vp.center.x, vp.center.y, vp.width / 2.0, vp.height / 2.0);
        let mut records = vp.common.extended_data.records().iter();
        Some(Window {
            handle,
            sides: [x - w, y - h, x + w, y + h],
            fixed: !vp.clip_boundary_handle.is_null()
                || records.any(|own| own.application_name == PLAN_SHEETS),
        })
    });
    Windows {
        views: own.collect(),
        corner: paper_corner(layout),
        unit: units_in_mm(layout),
    }
}

impl Windows {
    /// `free` is the free space in millimetres from the corner of the paper:
    /// left, bottom, right and top.
    pub fn room(&self, free: [f64; 4]) -> Room {
        // A viewport can lie on the line of the border.
        let edge = 0.5 * self.unit;
        let [left, bottom, right, top] = free.map(|own| own * self.unit);
        let (x, y) = self.corner;
        let inside = |own: &Window| {
            own.sides[0] >= x + left - edge
                && own.sides[1] >= y + bottom - edge
                && own.sides[2] <= x + right + edge
                && own.sides[3] <= y + top + edge
        };
        match self.views.as_slice() {
            all if all.iter().all(inside) => Room::Enough,
            [own] if !own.fixed => Room::Fit(own.handle),
            _ => Room::Crowded,
        }
    }
}

/// The units of the layout in an inch (or a millimetre) of paper, whichever
/// [`paper_in_unit`] gives. It is not 1 on a page in the other system, such as
/// the one in millimetres that the program gives a drawing in inches.
///
/// A plot at half the size changes nothing: a scale is that of the full sheet.
pub fn page_unit(document: &Document, layout: &Layout) -> f64 {
    const INCH: f64 = 25.4;
    let near = |mm: f64| (0.25..=4.0).contains(&(mm * units_in_mm(layout)));
    match is_imperial(document) {
        Some(true) if near(1.0) => INCH,
        Some(false) if near(INCH) => 1.0 / INCH,
        _ => 1.0,
    }
}

/// Whether someone gave `vp` a scale, a turn or a view. The program zooms a
/// viewport of its own to the model.
pub fn is_chosen(document: &Document, vp: &Viewport, page_unit: f64) -> bool {
    let direction = vp.view_direction;
    let is_plan = direction.x.abs() + direction.y.abs() < 1e-9 && direction.z > 0.0;
    // The program itself takes a scale of the list in the units of the page.
    let scale = scale_of(vp);
    let is = |own: f64, scale: f64| (own / scale - 1.0).abs() < 1e-6;
    vp.status.locked
        || !is_plan
        || vp.twist_angle.abs() > 1e-9
        || scales(document).iter().any(|(_, own)| is(*own, scale) || is(*own * page_unit, scale))
}

/// All viewports of `layout` but the paper itself, also those that are off.
pub fn viewports(document: &Document, layout: &Layout) -> Vec<Handle> {
    let paper = paper_viewport(document, layout);
    let own = document.entities().filter_map(|own| match own {
        EntityType::Viewport(own) => Some(&own.common),
        _ => None,
    });
    own.filter(|own| own.owner_handle == layout.block_record && own.handle != paper)
        .map(|own| own.handle)
        .collect()
}

/// The viewports that a layout already has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Present {
    /// The program gives the layout one when it is opened first.
    Unopened,
    Nothing,
    /// Only the one that the program makes when a layout is opened first, and
    /// nobody changed it.
    First(Handle),
    /// Someone made or changed them.
    Kept,
}

pub fn present(document: &Document, layout: &Layout) -> Present {
    /// Links a viewport to its view template.
    const LINK: &str = "OCS_VIEW_TEMPLATE";
    let own = viewports(document, layout);
    let vp = match own.first().map(|own| document.get_entity(*own)) {
        Some(Some(EntityType::Viewport(own))) => own,
        // The paper itself comes with the first look at the layout.
        _ if paper_viewport(document, layout).is_null() => return Present::Unopened,
        _ => return Present::Nothing,
    };
    let linked = vp.common.xdictionary_handle.is_some_and(|own| {
        matches!(document.objects.get(&own), Some(ObjectType::Dictionary(own)) if own.get(LINK).is_some())
    });
    let unit = units_in_mm(layout);
    let as_made = page_mm(layout).is_some_and(|(w, h)| {
        let ((w, h), (x, y)) = ((w * unit, h * unit), paper_corner(layout));
        let near = |own: f64, right: f64, whole: f64| (own - right).abs() <= whole * 1e-3;
        near(vp.width, w * 0.8, w)
            && near(vp.height, h * 0.8, h)
            && near(vp.center.x, x + w / 2.0, w)
            && near(vp.center.y, y + h / 2.0, h)
    });
    if own.len() == 1
        && as_made
        && !linked
        && vp.clip_boundary_handle.is_null()
        && !is_chosen(document, vp, page_unit(document, layout))
    {
        Present::First(vp.common.handle)
    } else {
        Present::Kept
    }
}

/// Whether `layout` is as the program made it: its page, and nothing on it but
/// the first viewport and the title blocks `ours`.
pub fn is_untouched(document: &Document, layout: &Layout, ours: &[Handle]) -> bool {
    let a4 = page_mm(layout).is_some_and(|(w, h)| {
        (w - 297.0).abs() < 0.01 && (h - 210.0).abs() < 0.01
    });
    if !a4 || layout.plot_paper_units != 1 || (units_in_mm(layout) - 1.0).abs() > 1e-9 {
        return false;
    }
    present(document, layout) != Present::Kept && is_bare(document, layout, ours)
}

/// Whether nothing is on `layout` but viewports and the title blocks `ours`.
pub fn is_bare(document: &Document, layout: &Layout, ours: &[Handle]) -> bool {
    document
        .entities()
        .filter(|own| own.common().owner_handle == layout.block_record)
        .filter(|own| !ours.contains(&own.common().handle))
        .all(|own| matches!(own, EntityType::Viewport(_)))
}

/// The page of a new sheet without a title block: A4, or Letter in a drawing
/// in inches.
pub fn bare_page(inches: bool) -> (f64, f64) {
    if inches {
        (279.4, 215.9)
    } else {
        (297.0, 210.0)
    }
}

/// The free space of a sheet without a title block, all as left, bottom, right
/// and top in millimetres from the corner of the paper.
pub fn bare_free((width, height): (f64, f64), inches: bool) -> [f64; 4] {
    let margin = if inches { 12.7 } else { 10.0 };
    [margin, margin, width - margin, height - margin]
}

/// A view template of the program, as far as a new viewport needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub name: String,
    /// The name of the scale that it gives its viewports.
    pub scale: Option<String>,
}

/// The templates of the drawing. A scale that the drawing does not have any
/// more is left out, as the program does not set it.
pub fn templates(document: &Document) -> Vec<Template> {
    let own = document.named_objects_dictionary().and_then(|own| own.get("OCS_VIEW_TEMPLATES"));
    let Some(ObjectType::XRecord(own)) = own.and_then(|own| document.objects.get(&own)) else {
        return Vec::new();
    };
    // Another record than one of the program.
    if own.entries.first().is_none_or(|own| own.code != 300) {
        return Vec::new();
    }
    let mut found: Vec<Template> = Vec::new();
    for entry in &own.entries {
        match (entry.code, &entry.value, found.last_mut()) {
            (300, XRecordValue::String(name), _) => {
                found.push(Template { name: name.clone(), scale: None });
            }
            (301, XRecordValue::String(scale), Some(own)) => own.scale = Some(scale.clone()),
            _ => {}
        }
    }
    for own in &mut found {
        own.scale = own.scale.take().filter(|name| scale_named(document, name).is_some());
    }
    found
}

/// The paper units that `vp` has for one unit of the model.
pub fn scale_of(vp: &Viewport) -> f64 {
    if vp.view_height.abs() > 1e-9 {
        vp.height / vp.view_height
    } else if vp.custom_scale.abs() > 1e-9 {
        vp.custom_scale
    } else {
        1.0
    }
}

/// Whether the drawing is in inches (or feet), in millimetres (or metres), or
/// does not say.
pub fn is_imperial(document: &Document) -> Option<bool> {
    match document.header.insertion_units {
        1..=3 | 8..=10 | 21..=24 => Some(true),
        4..=7 | 11..=20 => Some(false),
        0 if document.header.measurement == 1 => Some(false),
        _ => None,
    }
}

/// Inches or millimetres of paper in one unit of the drawing, at 1:1.
pub fn paper_in_unit(document: &Document) -> f64 {
    const FOOT: f64 = 304.8;
    const SURVEY_FOOT: f64 = 1_200_000.0 / 3937.0;
    let mm = match document.header.insertion_units {
        1 => 25.4,
        2 => FOOT,
        3 => FOOT * 5280.0,
        4 => 1.0,
        5 => 10.0,
        6 => 1000.0,
        7 => 1e6,
        8 => 25.4e-6,
        9 => 25.4e-3,
        10 => FOOT * 3.0,
        11 => 1e-7,
        12 => 1e-6,
        13 => 1e-3,
        14 => 100.0,
        15 => 1e4,
        16 => 1e5,
        17 => 1e12,
        18 => 149_597_870_700_000.0,
        19 => 9.460_730_472_580_8e18,
        20 => 3.085_677_581_491_367e19,
        21 => SURVEY_FOOT,
        22 => SURVEY_FOOT / 12.0,
        23 => SURVEY_FOOT * 3.0,
        24 => SURVEY_FOOT * 5280.0,
        _ => return 1.0,
    };
    if is_imperial(document) == Some(true) {
        mm / 25.4
    } else {
        mm
    }
}

const METRIC: &[(&str, f64)] = &[
    ("1:1000", 0.001),
    ("1:500", 0.002),
    ("1:200", 0.005),
    ("1:100", 0.01),
    ("1:50", 0.02),
    ("1:25", 0.04),
    ("1:20", 0.05),
    ("1:10", 0.1),
    ("1:5", 0.2),
    ("1:2", 0.5),
    ("1:1", 1.0),
    ("2:1", 2.0),
    ("5:1", 5.0),
    ("10:1", 10.0),
];

const IMPERIAL: &[(&str, f64)] = &[
    ("1/128\" = 1'-0\"", 1.0 / 1536.0),
    ("1/64\" = 1'-0\"", 1.0 / 768.0),
    ("1/32\" = 1'-0\"", 1.0 / 384.0),
    ("1/16\" = 1'-0\"", 1.0 / 192.0),
    ("3/32\" = 1'-0\"", 1.0 / 128.0),
    ("1/8\" = 1'-0\"", 1.0 / 96.0),
    ("3/16\" = 1'-0\"", 1.0 / 64.0),
    ("1/4\" = 1'-0\"", 1.0 / 48.0),
    ("3/8\" = 1'-0\"", 1.0 / 32.0),
    ("1/2\" = 1'-0\"", 1.0 / 24.0),
    ("3/4\" = 1'-0\"", 1.0 / 16.0),
    ("1\" = 1'-0\"", 1.0 / 12.0),
    ("1-1/2\" = 1'-0\"", 1.0 / 8.0),
    ("3\" = 1'-0\"", 1.0 / 4.0),
    ("6\" = 1'-0\"", 1.0 / 2.0),
    ("1'-0\" = 1'-0\"", 1.0),
];

fn usual(document: &Document) -> &'static [(&'static str, f64)] {
    if is_imperial(document) == Some(true) {
        IMPERIAL
    } else {
        METRIC
    }
}

/// The scales to choose from, with paper units for one unit of the model.
pub fn scales(document: &Document) -> Vec<(String, f64)> {
    let unit = paper_in_unit(document);
    let usual_ones = || usual(document).iter().map(|(name, own)| (name.to_string(), own * unit));
    let mut own: Vec<(String, f64)> = document
        .objects
        .values()
        .filter_map(|object| match object {
            ObjectType::Scale(own) if is_own(own) => {
                Some((own.name.clone(), factor_of(document, own)))
            }
            _ => None,
        })
        .filter(|(_, factor)| factor.is_finite() && *factor > 0.0)
        .collect();
    own.sort_by(|a, b| a.1.total_cmp(&b.1));
    if own.is_empty() {
        return usual_ones().collect();
    }
    // Files often have the scales of both systems.
    if let Some(imperial) = is_imperial(document) {
        let other = |name: &str| if imperial { is_ratio(name) } else { is_feet(name) };
        let mine = |name: &str| if imperial { is_feet(name) } else { is_ratio(name) };
        own.retain(|(name, _)| !other(name));
        if !own.iter().any(|(name, _)| mine(name)) {
            own.extend(usual_ones());
        }
    }
    own
}

/// The paper units for one unit of the model at scale `name`, also one that is
/// not in [`scales`] because it is of the other system.
pub fn scale_named(document: &Document, name: &str) -> Option<f64> {
    let is = |own: &str| own.eq_ignore_ascii_case(name);
    let listed = scales(document).into_iter().find(|(own, _)| is(own));
    listed.map(|(_, factor)| factor).or_else(|| {
        document.objects.values().find_map(|object| match object {
            ObjectType::Scale(own) if is_own(own) && is(&own.name) => {
                Some(factor_of(document, own)).filter(|own| own.is_finite() && *own > 0.0)
            }
            _ => None,
        })
    })
}

/// The usual scales that the drawing lacks, each with its ratio, when `name` is
/// one of them. All of them, because the list with only one would offer no
/// other from then on.
pub fn lacking(document: &Document, name: &str) -> Vec<(&'static str, String)> {
    let has = |name: &str| {
        document.objects.values().any(|object| {
            matches!(object, ObjectType::Scale(own) if own.name.eq_ignore_ascii_case(name))
        })
    };
    let own: Vec<_> = usual(document).iter().filter(|(own, _)| !has(own)).collect();
    if !own.iter().any(|(own, _)| own.eq_ignore_ascii_case(name)) {
        return Vec::new();
    }
    own.into_iter().map(|(name, own)| (*name, ratio(1.0 / own))).collect()
}

/// Not a scale that an external reference brought.
fn is_own(scale: &Scale) -> bool {
    !scale.is_temporary
        && !scale.name.contains('|')
        && !scale.name.to_ascii_uppercase().ends_with("_XREF")
}

/// A usual scale that is stored without the units of the drawing, as older
/// files have it, means the ratio on the paper.
fn factor_of(document: &Document, scale: &Scale) -> f64 {
    let stored = scale.factor();
    let bare = usual(document).iter().any(|(name, own)| {
        scale.name.eq_ignore_ascii_case(name) && (stored - own).abs() <= 1e-9 * own.max(1.0)
    });
    if bare {
        stored * paper_in_unit(document)
    } else {
        stored
    }
}

fn is_feet(name: &str) -> bool {
    name.contains('=') && name.contains('"') && name.contains('\'')
}

fn is_ratio(name: &str) -> bool {
    let number = |text: &str| text.trim().parse::<f64>().is_ok_and(|own| own > 0.0);
    name.split_once(':')
        .is_some_and(|(paper, model)| number(paper) && number(model))
}

/// The scale of a sheet that shows no model.
pub const NO_SCALE: &str = "NTS";

/// The scale that a sheet with `views` shows.
pub fn sheet_scale(document: &Document, views: &[(Handle, f64)]) -> String {
    let Some((first, scale)) = views.first().copied() else {
        return NO_SCALE.to_string();
    };
    let equal = |other: f64| (other / scale - 1.0).abs() < 1e-6;
    if !views.iter().all(|(_, other)| equal(*other)) {
        return t!("As noted").into_owned();
    }
    // Two scales can be the same size under two names: the viewport knows.
    let own = document.viewport_annotation_scale(first);
    let own = own.and_then(|own| match document.objects.get(&own) {
        Some(ObjectType::Scale(own)) if equal(factor_of(document, own)) && is_own(own) => {
            Some(own.name.clone())
        }
        _ => None,
    });
    let listed = || {
        let mut scales = scales(document).into_iter();
        scales.find(|(_, factor)| equal(*factor)).map(|(name, _)| name)
    };
    own.or_else(listed)
        .unwrap_or_else(|| ratio(paper_in_unit(document) / scale))
}

/// The scale that shows the model `one` times smaller, as "1:20" or "2:1".
fn ratio(one: f64) -> String {
    let short = |n: f64| {
        let text = format!("{n:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    if one >= 1.0 - 1e-9 {
        format!("1:{}", short(one))
    } else {
        format!("{}:1", short(1.0 / one))
    }
}

/// `n` or the next larger number with two digits, such as 130 for 123.
fn round_up(n: f64) -> f64 {
    let step = 10_f64.powf(n.log10().floor() - 1.0);
    // Below 10 the digits are after the point: go by whole numbers there.
    let step = if n >= 1.0 { step.max(1.0) } else { step };
    (n / step - 1e-9).ceil() * step
}

/// The largest scale that is no larger than `most`. The name is there when the
/// list has it.
pub fn best_scale(document: &Document, most: f64) -> (Option<String>, f64) {
    let listed = scales(document)
        .into_iter()
        .filter(|(_, factor)| *factor <= most * (1.0 + 1e-9))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    match listed {
        Some((name, factor)) => (Some(name), factor),
        None => {
            let one = paper_in_unit(document);
            (None, one / round_up(one / most))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::objects::{XRecord, XRecordEntry};

    fn metres() -> Document {
        let mut document = Document::new();
        document.header.insertion_units = 6;
        document
    }

    fn bare(name: &str, paper: f64, model: f64) -> Scale {
        let mut own = Scale::new(name, paper, model);
        own.handle = Handle::new(0x5000 + model as u64);
        own
    }

    #[test]
    fn a_ratio_is_short() {
        assert_eq!(ratio(20.0), "1:20");
        assert_eq!(ratio(0.5), "2:1");
        assert_eq!(ratio(37.5), "1:37.5");
        assert_eq!(round_up(123.0), 130.0);
        assert_eq!(round_up(4.2), 5.0);
    }

    #[test]
    fn a_drawing_in_metres_has_ratios_of_the_paper() {
        let mut document = metres();
        let one = |document: &Document| {
            scales(document).into_iter().find(|(name, _)| name == "1:50").unwrap().1
        };
        assert!((one(&document) - 20.0).abs() < 1e-9);
        // The same as an older file stores it, and as the program does.
        for model in [50.0, 0.05] {
            let own = bare("1:50", 1.0, model);
            document.objects.retain(|_, own| !matches!(own, ObjectType::Scale(_)));
            document.objects.insert(own.handle, ObjectType::Scale(own));
            assert!((one(&document) - 20.0).abs() < 1e-9, "{model}");
        }
        assert_eq!(sheet_scale(&document, &[(Handle::new(1), 20.0)]), "1:50");
        assert_eq!(sheet_scale(&document, &[(Handle::new(1), 1000.0 / 37.5)]), "1:37.5");
        assert_eq!(sheet_scale(&document, &[]), "NTS");
    }

    #[test]
    fn the_best_scale_shows_all() {
        let document = metres();
        let (name, factor) = best_scale(&document, 9.0);
        assert_eq!(name.as_deref(), Some("1:200"));
        assert!((factor - 5.0).abs() < 1e-9);
        // Smaller than the list has.
        let (name, factor) = best_scale(&document, 0.123);
        assert_eq!(name, None);
        assert!(factor <= 0.123 && factor > 0.11, "{factor}");
    }

    #[test]
    fn a_page_in_the_other_system_is_converted_and_a_smaller_plot_is_not() {
        let mut drawing = Document::new();
        let mut own = Layout::new("A");
        (own.paper_width, own.paper_height) = (297.0, 420.0);
        own.plot_type = 5;
        // Unit of the drawing, inches or millimetres of the page, and the plot
        // scale as paper and layout units.
        for (insertion, page, paper, layout, unit) in [
            (1, 0, 1.0, 1.0, 1.0),
            (1, 1, 1.0, 1.0, 25.4),
            (1, 1, 1.0, 2.0, 25.4),
            (1, 1, 25.4, 1.0, 1.0),
            (2, 0, 1.0, 2.0, 1.0),
            (4, 1, 1.0, 1.0, 1.0),
            (4, 1, 1.0, 2.0, 1.0),
            (6, 0, 1.0, 1.0, 1.0 / 25.4),
            // A layout in metres is in neither.
            (6, 1, 1000.0, 1.0, 1.0),
            // The drawing does not say.
            (0, 0, 1.0, 1.0, 1.0),
            (0, 1, 1.0, 1.0, 1.0),
        ] {
            drawing.header.insertion_units = insertion;
            drawing.header.measurement = 0;
            own.plot_paper_units = page;
            (own.plot_scale_numerator, own.plot_scale_denominator) = (paper, layout);
            let found = page_unit(&drawing, &own);
            assert!((found - unit).abs() < 1e-12, "{insertion} {page} {paper}:{layout}: {found}");
        }
    }

    #[test]
    fn paper_in_inches_and_a_plot_of_a_window_are_found() {
        let mut own = Layout::new("A");
        (own.paper_width, own.paper_height) = (558.8, 863.6);
        own.plot_rotation = 1;
        own.plot_paper_units = 0;
        own.plot_type = 5;
        (own.plot_scale_numerator, own.plot_scale_denominator) = (1.0, 1.0);
        own.plot_scale_type = 16;
        assert_eq!(page_mm(&own), Some((863.6, 558.8)));
        assert!((units_in_mm(&own) - 1.0 / 25.4).abs() < 1e-12);
        own.plot_margin_top = 25.4;
        own.plot_margin_left = 12.7;
        let (x, y) = paper_corner(&own);
        assert!((x + 1.0).abs() < 1e-9 && (y + 0.5).abs() < 1e-9, "{x} {y}");
        own.plot_type = 4;
        (own.plot_window_max_x, own.plot_window_max_y) = (34.0, 22.0);
        assert_eq!(paper_corner(&own), (0.0, 0.0));
    }

    /// A drawing with these entries as its record of view templates.
    fn with_templates(entries: Vec<XRecordEntry>) -> Document {
        let mut document = Document::new();
        let handle = Handle::new(0x7000);
        let mut own = XRecord::new();
        (own.handle, own.entries) = (handle, entries);
        document.objects.insert(handle, ObjectType::XRecord(own));
        document.named_objects_dictionary_mut().unwrap().insert("OCS_VIEW_TEMPLATES", handle);
        document
    }

    #[test]
    fn templates_are_read_as_the_program_writes_them() {
        let text = |code, own: &str| XRecordEntry::string(code, own);
        let id = |own| XRecordEntry::new(160, XRecordValue::Int64(own));
        let document = with_templates(vec![
            text(300, "T1"),
            id(1),
            text(300, "T2"),
            id(2),
            text(301, "1:100"),
            text(302, "x"),
            text(300, "T3"),
            text(301, "gone"),
        ]);
        let own = |name: &str, scale: Option<&str>| Template {
            name: name.to_string(),
            scale: scale.map(str::to_string),
        };
        assert_eq!(templates(&document), [own("T1", None), own("T2", Some("1:100")), own("T3", None)]);
        assert_eq!(templates(&with_templates(vec![id(1), text(300, "T1")])), []);
        assert_eq!(templates(&Document::new()), []);
    }

    #[test]
    fn a_scale_of_the_other_system_is_found_by_its_name() {
        let mut document = Document::new();
        document.header.insertion_units = 1;
        let own = bare("1:100", 1.0, 100.0);
        document.objects.insert(own.handle, ObjectType::Scale(own));
        assert!(!scales(&document).iter().any(|(name, _)| name == "1:100"));
        assert_eq!(scale_named(&document, "1:100"), Some(0.01));
        assert!((scale_named(&document, "1/4\" = 1'-0\"").unwrap() * 48.0 - 1.0).abs() < 1e-9);
        assert_eq!(scale_named(&document, "gone"), None);
    }

    #[test]
    fn without_a_title_block_the_margin_goes_by_the_paper() {
        assert_eq!(bare_free((297.0, 210.0), false), [10.0, 10.0, 287.0, 200.0]);
        let own = bare_free((279.4, 215.9), true);
        for (own, right) in own.iter().zip([12.7, 12.7, 266.7, 203.2]) {
            assert!((own - right).abs() < 1e-9, "{own} for {right}");
        }
    }
}
