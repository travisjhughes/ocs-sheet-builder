//! The picture of a title block in the windows, as lines and texts that the
//! program draws.

use ocs_plugin_api::dialog::SketchItem;

use crate::title_block::block::fit;
use crate::title_block::change::Values;
use crate::title_block::layout::{bare_cells, layout, Label, Layout, Rect};
use crate::title_block::{Align, Design, Source};

type Colour = Option<[u8; 3]>;

/// The colour of the letters of the program, light or dark.
const INK: Colour = None;
const FAINT: Colour = Some([128, 128, 128]);
const MARK: Colour = Some([0, 122, 230]);
const DANGER: Colour = Some([220, 60, 50]);
const TARGET: Colour = Some([20, 150, 90]);
/// The most items that the program takes.
const MOST: usize = 4096;

pub struct Preview<'a> {
    pub design: &'a Design,
    pub has_logo: bool,
    /// The cell to mark.
    pub selected: Option<u32>,
    /// The cell with a problem.
    pub problem: Option<u32>,
    /// The cell that changes places with the marked one, if the user lets go now.
    pub target: Option<u32>,
    /// Only the cells, larger.
    pub near: bool,
    /// What the sheet shows, when the form is filled in.
    pub values: Option<Values>,
    /// The viewports, all as left, bottom, right and top in millimetres.
    pub frames: Vec<[f64; 4]>,
}

/// The picture of a sheet of `width` and `height` millimetres that has no title
/// block, in `size` pixels.
pub fn page(
    (width, height): (f64, f64),
    frames: &[[f64; 4]],
    size: (f32, f32),
) -> Vec<SketchItem> {
    let paper = Rect { x: 0.0, y: 0.0, w: width.max(1e-6), h: height.max(1e-6) };
    let mut pen = Pen { view: View::of(paper, size), items: Vec::new() };
    pen.rect(paper, FAINT, 1);
    pen.frames(frames);
    pen.items
}

/// Where the sheet is in the picture.
struct View {
    scale: f64,
    /// Of the lower left corner of the paper.
    origin: (f64, f64),
}

impl View {
    /// Shows `part` in the middle of `size`.
    fn of(part: Rect, size: (f32, f32)) -> Self {
        const EDGE: f64 = 8.0;
        let room = Rect {
            x: EDGE,
            y: EDGE,
            w: (f64::from(size.0) - 2.0 * EDGE).max(1.0),
            h: (f64::from(size.1) - 2.0 * EDGE).max(1.0),
        };
        let own = fit((part.w, part.h), room);
        let scale = own.w / part.w;
        Self { scale, origin: (own.x - part.x * scale, own.y + own.h + part.y * scale) }
    }

    fn point(&self, (x, y): (f64, f64)) -> [f32; 2] {
        [(self.origin.0 + x * self.scale) as f32, (self.origin.1 - y * self.scale) as f32]
    }

    /// The place on the sheet of a point of the picture.
    fn sheet(&self, [x, y]: [f32; 2]) -> (f64, f64) {
        ((f64::from(x) - self.origin.0) / self.scale, (self.origin.1 - f64::from(y)) / self.scale)
    }
}

/// About how wide `text` is at a height of 1: the program does not tell.
fn width(text: &str) -> f32 {
    text.chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | ' ' => 0.3,
            'm' | 'w' | 'M' | 'W' | '@' => 0.85,
            c if c.is_uppercase() => 0.65,
            // The letters of East Asia fill a square.
            c if c as u32 >= 0x1100 => 1.0,
            _ => 0.55,
        })
        .sum()
}

struct Pen {
    view: View,
    items: Vec<SketchItem>,
}

impl Pen {
    /// The outline of `rect`, `thick` lines of a pixel inside each other.
    fn rect(&mut self, rect: Rect, color: Colour, thick: u8) {
        let [x0, y1] = self.view.point((rect.x, rect.y));
        let [x1, y0] = self.view.point((rect.right(), rect.top()));
        for n in 0..thick {
            let n = f32::from(n);
            let (x0, y0, x1, y1) = (x0 + n, y0 + n, x1 - n, y1 - n);
            let points = vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
            self.items.push(SketchItem::Polyline { points, closed: true, color });
        }
    }

    /// The viewports, each with its number in the middle. They are in the
    /// units of the picture.
    fn frames(&mut self, frames: &[[f64; 4]]) {
        for (n, [left, bottom, right, top]) in frames.iter().enumerate() {
            let rect = Rect { x: *left, y: *bottom, w: right - left, h: top - bottom };
            self.rect(rect, MARK, 2);
            let least = (rect.w.min(rect.h) * self.view.scale) as f32;
            let size = (least * 0.4).clamp(9.0, 36.0);
            let text = (n + 1).to_string();
            let [x, y] = self.view.point((rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
            let at = [x - width(&text) * size / 2.0, y - size * 0.65];
            self.items.push(SketchItem::Text { at, text, size, color: MARK });
        }
    }

    fn write(&mut self, label: &Label, text: String, color: Colour) {
        if text.is_empty() {
            return;
        }
        let size = (label.height * self.view.scale * 1.35) as f32;
        let [x, y] = self.view.point(label.at);
        let start = |long: f32| match label.align {
            Align::Left => x,
            Align::Center => x - long / 2.0,
            Align::Right => x - long,
        };
        // Letters this small are only a grey line, and quicker as one.
        if size < 4.5 {
            let letters = text.chars().count() as f64 * label.height * 0.7;
            let long = (letters.min(label.width) * self.view.scale) as f32;
            let middle = y - size * 0.35;
            let from = [start(long), middle];
            let to = [from[0] + long, middle];
            self.items.push(SketchItem::Line { from, to, color: FAINT });
            return;
        }
        let at = [start(width(&text) * size), y - size];
        self.items.push(SketchItem::Text { at, text, size, color });
    }
}

impl Preview<'_> {
    /// What the value `tag` shows here.
    fn sample(&self, tag: &str, source: &Source) -> String {
        let known = self
            .values
            .as_ref()
            .and_then(|values| values.get(&tag.to_uppercase()))
            .filter(|value| !value.is_empty());
        if let Some(known) = known {
            return known.clone();
        }
        match source {
            Source::Scale => "1:50".to_string(),
            Source::LayoutName => "A-101".to_string(),
            Source::FileName => t!("File name").into_owned(),
            Source::PlotDate | Source::SaveDate => "2026-01-31".to_string(),
            // A form that is filled in shows what is missing as an empty cell.
            _ if self.values.is_some() => String::new(),
            _ => tag.to_string(),
        }
    }

    fn parts(&self, pen: &mut Pen, parts: &Layout) {
        for [from, to] in &parts.lines {
            let (from, to) = (pen.view.point(*from), pen.view.point(*to));
            pen.items.push(SketchItem::Line { from, to, color: INK });
        }
        for label in &parts.texts {
            pen.write(label, label.text.clone(), FAINT);
        }
        for value in &parts.values {
            // The table has headings enough to read it.
            if value.revision && self.values.is_none() {
                continue;
            }
            pen.write(&value.label, self.sample(&value.tag, &value.source), INK);
        }
        if let Some(room) = parts.logo {
            let height = (room.h * 0.3).min(room.w * 0.18);
            let label = Label {
                at: (room.x + room.w / 2.0, room.y + (room.h - height) / 2.0),
                text: String::new(),
                height,
                align: Align::Center,
                width: room.w,
            };
            pen.write(&label, t!("Logo").to_uppercase(), if self.has_logo { INK } else { FAINT });
        }
    }

    fn paper(&self) -> Rect {
        let sheet = &self.design.sheet;
        Rect { x: 0.0, y: 0.0, w: sheet.width.max(1e-6), h: sheet.height.max(1e-6) }
    }

    /// The part of the sheet that the picture shows, and all cells.
    fn shown(&self) -> (Rect, Vec<(u32, Rect)>) {
        match bare_cells(self.design) {
            Some((area, cells)) if self.near => (area, cells),
            Some((_, cells)) => (self.paper(), cells),
            None => (self.paper(), Vec::new()),
        }
    }

    /// The cell at a point of the picture of `size` pixels.
    pub fn cell_at(&self, size: (f32, f32), at: [f32; 2]) -> Option<u32> {
        let (part, cells) = self.shown();
        let (x, y) = View::of(part, size).sheet(at);
        let is_in = |own: &Rect| {
            (own.x..=own.right()).contains(&x) && (own.y..=own.top()).contains(&y)
        };
        cells.iter().find(|(_, own)| is_in(own)).map(|(id, _)| *id)
    }

    /// The picture in `size` pixels.
    pub fn items(&self, size: (f32, f32)) -> Vec<SketchItem> {
        let sheet = &self.design.sheet;
        let paper = self.paper();
        let (part, cells) = self.shown();
        let mut pen = Pen { view: View::of(part, size), items: Vec::new() };
        // Near the cells its edges are far outside of the picture.
        if !self.near {
            pen.rect(paper, FAINT, 1);
        }
        match layout(self.design) {
            Ok(parts) => {
                if !self.near {
                    pen.rect(parts.border, INK, if sheet.weight > 70 { 2 } else { 1 });
                }
                self.parts(&mut pen, &parts);
                if self.near {
                    pen.rect(part, INK, 1);
                }
            }
            Err(_) => cells.iter().for_each(|(_, rect)| pen.rect(*rect, INK, 1)),
        }
        // The marks are always there.
        pen.items.truncate(MOST - 32);
        let mm = |own: &[f64; 4]| own.map(|size| sheet.units.of_mm(size));
        pen.frames(&self.frames.iter().map(mm).collect::<Vec<_>>());
        for (id, color) in [(self.problem, DANGER), (self.selected, MARK), (self.target, TARGET)] {
            if let Some((_, rect)) = cells.iter().find(|(own, _)| Some(*own) == id) {
                pen.rect(*rect, color, 3);
            }
        }
        pen.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paper::{catalog, Orientation};
    use crate::title_block::{Sheet, Style};

    const SIZE: (f32, f32) = (800.0, 260.0);

    fn items(near: bool, selected: Option<u32>) -> Vec<SketchItem> {
        let sheet = Sheet::new(&catalog()[0], Orientation::Landscape);
        let design = Design::start("a".into(), sheet, Style::BottomStrip);
        let own = Preview {
            design: &design,
            has_logo: false,
            selected,
            problem: None,
            target: None,
            near,
            values: None,
            frames: Vec::new(),
        };
        own.items(SIZE)
    }

    fn check(items: Vec<SketchItem>, size: (f32, f32)) {
        for item in items {
            let points = match item {
                SketchItem::Line { from, to, .. } => vec![from, to],
                SketchItem::Polyline { points, .. } => points,
                SketchItem::Text { at, .. } => vec![at],
                SketchItem::Arc { center, .. } => vec![center],
            };
            for [x, y] in points {
                let inside = (0.0..=size.0).contains(&x) && (0.0..=size.1).contains(&y);
                assert!(inside, "{x}, {y}");
            }
        }
    }

    #[test]
    fn the_whole_picture_is_in_its_frame() {
        for near in [false, true] {
            check(items(near, Some(2)), SIZE);
        }
    }

    /// The outlines and the numbers of the viewports.
    fn frames(items: &[SketchItem]) -> (Vec<Vec<[f32; 2]>>, Vec<String>) {
        let mut found = (Vec::new(), Vec::new());
        for item in items {
            match item {
                SketchItem::Polyline { points, color: MARK, .. } => found.0.push(points.clone()),
                SketchItem::Text { text, color: MARK, .. } => found.1.push(text.clone()),
                _ => {}
            }
        }
        found
    }

    /// The frames come in millimetres, also for a sheet in inches.
    #[test]
    fn the_viewports_are_where_they_go() {
        let sheet = Sheet::new(
            catalog().iter().find(|own| own.canonical.contains("ANSI")).unwrap(),
            Orientation::Landscape,
        );
        let (w, h) = sheet.size_mm();
        let design = Design::start("a".into(), sheet, Style::BottomStrip);
        let two = vec![[0.0, 0.0, w / 2.0, h], [w / 2.0, 0.0, w, h]];
        let own = Preview {
            design: &design,
            has_logo: false,
            selected: None,
            problem: None,
            target: None,
            near: false,
            values: None,
            frames: two.clone(),
        };
        let own = own.items(SIZE);
        let bare = page((w, h), &two, SIZE);
        let (outlines, numbers) = frames(&own);
        assert_eq!(numbers, ["1", "2"]);
        assert_eq!(outlines.len(), 4, "two lines each");
        for (a, b) in outlines.iter().flatten().zip(frames(&bare).0.iter().flatten()) {
            assert!((a[0] - b[0]).abs() < 0.1 && (a[1] - b[1]).abs() < 0.1, "{a:?} {b:?}");
        }
        assert!((outlines[0][1][0] - SIZE.0 / 2.0).abs() < 0.1, "{outlines:?}");
        check(own, SIZE);
        check(bare, SIZE);
    }

    #[test]
    fn the_chosen_cell_has_a_mark() {
        assert_eq!(items(true, Some(2)).len(), items(true, None).len() + 3);
        let texts = |near| {
            let own = items(near, None);
            own.iter().filter(|own| matches!(own, SketchItem::Text { .. })).count()
        };
        // Close by the values can be read.
        assert!(texts(true) > 5, "{}", texts(true));
    }

    /// On each paper, in each style, close by and far away.
    #[test]
    fn a_point_finds_its_cell() {
        let styles = [Style::BottomStrip, Style::RightStrip, Style::CornerBlock];
        for paper in catalog() {
            for style in styles {
                let design =
                    Design::start("a".into(), Sheet::new(paper, Orientation::Landscape), style);
                let Some((_, cells)) = bare_cells(&design) else { continue };
                for near in [false, true] {
                    let own = Preview {
                        design: &design,
                        has_logo: false,
                        selected: None,
                        problem: None,
                        target: None,
                        near,
                        values: None,
                        frames: Vec::new(),
                    };
                    let view = View::of(own.shown().0, SIZE);
                    for (id, rect) in &cells {
                        let middle = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
                        let at = view.point(middle);
                        assert_eq!(own.cell_at(SIZE, at), Some(*id), "{} {near}", paper.canonical);
                    }
                    for at in [[-1.0, 5.0], [SIZE.0 + 1.0, 5.0], [1.0, 1.0]] {
                        assert_eq!(own.cell_at(SIZE, at), None, "{} {near}", paper.canonical);
                    }
                }
            }
        }
    }
}
