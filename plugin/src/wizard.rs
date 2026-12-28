//! What the title block wizard holds, and what each control does to it. How
//! it looks is in [`crate::wizard_view`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::drawing::{lost_lines, name_problem, shared_values, Block, Drawing};
use crate::entry;
use crate::library;
use crate::logo;
use crate::paper::{self, Orientation, PaperUnits};
use crate::title_block::block::Logo;
use crate::title_block::change::{change, Change, Join, Values};
use crate::title_block::edit::Direction;
use crate::title_block::layout::{layout, Layout};
use crate::title_block::{
    Align, Axis, Content, Design, Field, Sheet, Source, Style, MOST_REVISIONS,
};

pub const LAST_STEP: usize = 4;

/// A number with a box of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Number {
    Width,
    Height,
    Left,
    Right,
    Top,
    Bottom,
    AreaWidth,
    AreaHeight,
    TextHeight,
    Share,
}

/// What a design starts from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    New,
    Change(String),
    Copy(String),
    Library(String),
}

/// What is in a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Value,
    Text,
    Logo,
    Revisions,
    Empty,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Step(usize),
    Start(Start),
    Paper(String),
    Turn,
    Number(Number, String),
    Weight(i16),
    Style(Style),
    Select(u32),
    Swap(u32, u32),
    /// A click or a drag in the picture: what, and where.
    Point(String, Vec<[f32; 2]>),
    Move(Direction),
    Split(Axis),
    Add,
    Remove,
    More(bool),
    Kind(Kind),
    Label(String),
    Tag(String),
    Text(String),
    Lines(u8),
    Align(Align),
    Source(Source),
    Property(String),
    TextStyle(String),
    Logo(PathBuf),
    RemoveLogo,
    Name(String),
    ToDrawing(bool),
    ToLibrary(bool),
    Folder(PathBuf),
    Replace(bool),
    Place(bool),
    Join(String, String),
    AcceptLoss(bool),
    /// Something to leave alone, such as a path that is half typed.
    Nothing,
    Finish,
}

/// What Finish does.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildRequest {
    pub name: String,
    pub design: Design,
    pub logo: Option<Logo>,
    /// The block is in the drawing and its sheets follow.
    pub change: bool,
    pub to_drawing: bool,
    /// The folder to save it in.
    pub library: Option<PathBuf>,
    /// The values chosen for properties that sheets had their own of.
    pub shared: Vec<(String, String)>,
}

/// The step with the cells.
pub(crate) const CELLS: usize = 2;

pub struct State {
    pub(crate) drawing: Drawing,
    pub(crate) start: Start,
    pub design: Design,
    pub(crate) logo: Option<Logo>,
    pub(crate) note: Option<String>,
    pub(crate) step: usize,
    pub(crate) selected: u32,
    /// The cell that the user drags, and the one under the pointer.
    pub(crate) drag: Option<(u32, Option<u32>)>,
    pub(crate) more: bool,
    /// The number being typed.
    pub(crate) typed: Option<(Number, String)>,
    /// The words of the selected fixed text, as they are typed.
    pub(crate) words: String,
    /// The cells whose names follow their labels.
    auto: BTreeSet<u32>,
    /// The cells are not those of the style any more.
    touched: bool,
    pub(crate) name: String,
    pub(crate) to_drawing: bool,
    pub(crate) to_library: bool,
    pub(crate) replace: bool,
    pub(crate) place: bool,
    joined: Vec<(String, String)>,
    pub(crate) accept_loss: bool,
    /// Why the last action did nothing.
    pub error: Option<String>,
}

fn new_design(inches: bool) -> Design {
    let units = if inches {
        PaperUnits::Inches
    } else {
        PaperUnits::Millimeters
    };
    let (short, long) = if inches { (22.0, 34.0) } else { (297.0, 420.0) };
    let papers = paper::catalog();
    let paper = papers
        .iter()
        .find(|paper| paper.units == units && (paper.width, paper.height) == (short, long))
        .unwrap_or(&papers[0]);
    Design::start(
        new_id(),
        Sheet::new(paper, Orientation::Landscape),
        Style::BottomStrip,
    )
}

/// A number that no other design has.
fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

/// `label` as the name of a value: capitals, without spaces.
fn tag_of(label: &str) -> String {
    let words: Vec<String> = label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_uppercase)
        .collect();
    words.join("_")
}

impl State {
    pub fn new(drawing: Drawing) -> Self {
        let mut state = Self {
            design: new_design(drawing.inches),
            start: Start::New,
            logo: None,
            note: None,
            step: 0,
            selected: 1,
            drag: None,
            more: false,
            typed: None,
            words: String::new(),
            auto: BTreeSet::new(),
            touched: false,
            name: String::new(),
            to_drawing: true,
            to_library: false,
            replace: false,
            place: true,
            joined: Vec::new(),
            accept_loss: false,
            error: None,
            drawing,
        };
        state.name = state.free_name();
        state
    }

    /// The wizard for a change of block `name`.
    pub fn change(drawing: Drawing, name: &str) -> Self {
        let mut state = Self::new(drawing);
        state.begin(Start::Change(name.to_string()));
        state
    }

    fn free_name(&self) -> String {
        Drawing::free_name(&t!("Title block"), &self.drawing.block_names)
    }

    /// The block whose sheets follow.
    pub(crate) fn changed(&self) -> Option<&Block> {
        match &self.start {
            Start::Change(name) => self.drawing.block(name),
            _ => None,
        }
    }

    /// The names of the sheets with the changed block, and their values.
    pub(crate) fn sheets(&self) -> Vec<(String, Values)> {
        let Some(block) = self.changed() else {
            return Vec::new();
        };
        self.drawing.uses(&block.name)
    }

    /// The paper stays: the block is on sheets of its size.
    pub fn locked(&self) -> bool {
        !self.sheets().is_empty()
    }

    fn take(&mut self, block: &Block) {
        self.design = block.design.clone();
        self.logo.clone_from(&block.logo);
        self.note = None;
        self.touched = true;
        self.auto.clear();
        self.joined.clear();
        self.accept_loss = false;
        self.typed = None;
        self.select_first();
    }

    fn select_first(&mut self) {
        let first = self.design.cells().first().map_or(0, |cell| cell.id);
        self.select(first);
    }

    fn select(&mut self, id: u32) {
        self.selected = id;
        self.words = match self.content() {
            Some(Content::Text { text, .. }) => text.clone(),
            _ => String::new(),
        };
    }

    /// A click chooses a cell; a drag onto another cell changes the places of
    /// the two.
    fn point(&mut self, action: &str, points: &[[f32; 2]]) {
        if self.step != CELLS {
            return;
        }
        let (picture, size) = self.picture();
        let cells: Vec<_> = points.iter().map(|at| picture.cell_at(size, *at)).collect();
        match (action, &cells[..]) {
            ("click", [Some(id)]) => self.select(*id),
            ("drag", [Some(from), to]) => self.drag = Some((*from, to.filter(|to| to != from))),
            ("drop", [Some(from), Some(to)]) if from != to => self.edit(Msg::Swap(*from, *to)),
            _ => {}
        }
    }

    /// Starts from `start`.
    fn begin(&mut self, start: Start) {
        let copied = match &start {
            Start::New => {
                self.design = new_design(self.drawing.inches);
                self.logo = None;
                self.note = None;
                self.touched = false;
                self.auto.clear();
                self.name = self.free_name();
                self.typed = None;
                self.select_first();
                None
            }
            Start::Change(name) | Start::Copy(name) => {
                let Some(block) = self.drawing.block(name).cloned() else {
                    return;
                };
                self.take(&block);
                self.name.clone_from(&block.name);
                matches!(start, Start::Copy(_)).then_some(block.name)
            }
            Start::Library(name) => {
                let folder = self.drawing.library.clone().unwrap_or_default();
                match library::read(&folder, name) {
                    Ok(block) => self.take(&block),
                    Err(error) => {
                        self.begin(Start::New);
                        self.error = Some(error);
                        return;
                    }
                }
                self.name = Drawing::free_name(name, &self.drawing.block_names);
                None
            }
        };
        if let Some(name) = copied {
            self.name = Drawing::free_name(&name, &self.drawing.block_names);
            self.design.id = new_id();
        }
        self.start = start;
    }

    pub(crate) fn content(&self) -> Option<&Content> {
        self.design.cell(self.selected).map(|cell| &cell.content)
    }

    fn field_mut(&mut self) -> Option<&mut Field> {
        match &mut self.design.cell_mut(self.selected)?.content {
            Content::Field(field) => Some(field),
            _ => None,
        }
    }

    /// The text in the box of `number`.
    pub fn shown(&self, number: Number) -> String {
        if let Some((_, typed)) = self.typed.as_ref().filter(|(own, _)| *own == number) {
            return typed.clone();
        }
        // The weight of a cell is found in its parts, which takes `&mut`.
        let value = match number {
            Number::Share => self.design.clone().weight(self.selected).unwrap_or(1.0),
            _ => State::number_of(&self.design, self.selected, number),
        };
        let text = format!("{value:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }

    fn number_of(design: &Design, selected: u32, number: Number) -> f64 {
        let sheet = &design.sheet;
        match number {
            Number::Width => sheet.width,
            Number::Height => sheet.height,
            Number::Left => sheet.left,
            Number::Right => sheet.right,
            Number::Top => sheet.top,
            Number::Bottom => sheet.bottom,
            Number::AreaWidth => design.area.0,
            Number::AreaHeight => design.area.1,
            Number::TextHeight => match design.cell(selected).map(|cell| &cell.content) {
                Some(Content::Field(field)) => field.height,
                Some(Content::Text { height, .. }) => *height,
                _ => 0.0,
            },
            Number::Share => 1.0,
        }
    }

    fn read(&self, number: Number, text: &str) -> Option<f64> {
        let value = match number {
            Number::Share => entry::plain(text)?,
            _ => entry::size(text, self.design.sheet.units)?,
        };
        let good = match number {
            Number::Width | Number::Height => value > 0.0 && value < 100_000.0,
            Number::Left | Number::Right | Number::Top | Number::Bottom => value >= 0.0,
            Number::Share => (0.1..=20.0).contains(&value),
            _ => value > 0.0,
        };
        (value.is_finite() && good).then_some(value)
    }

    fn set_number(&mut self, number: Number, value: f64) {
        let mut sheet = self.design.sheet.clone();
        match number {
            Number::Width => sheet.width = value,
            Number::Height => sheet.height = value,
            Number::Left => sheet.left = value,
            Number::Right => sheet.right = value,
            Number::Top => sheet.top = value,
            Number::Bottom => sheet.bottom = value,
            Number::AreaWidth => self.design.area.0 = value,
            Number::AreaHeight => self.design.area.1 = value,
            Number::TextHeight => match self
                .design
                .cell_mut(self.selected)
                .map(|cell| &mut cell.content)
            {
                Some(Content::Field(field)) => field.height = value,
                Some(Content::Text { height, .. }) => *height = value,
                _ => {}
            },
            Number::Share => {
                self.design.set_weight(self.selected, value);
            }
        }
        self.touched |= matches!(
            number,
            Number::AreaWidth | Number::AreaHeight | Number::TextHeight | Number::Share
        );
        self.go_to(sheet);
    }

    /// Goes to `sheet`; a design as its style made it is made for it again.
    fn go_to(&mut self, sheet: Sheet) {
        if sheet == self.design.sheet || self.locked() {
            return;
        }
        self.design.set_sheet(sheet);
        if !self.touched {
            self.design.restart(self.design.style);
            self.select_first();
        }
    }

    pub(crate) fn paper(&self) -> Option<String> {
        let (w, h) = self.design.sheet.size_mm();
        paper::match_dimensions_mm(w.min(h), w.max(h)).map(|paper| paper.display())
    }

    fn choose_paper(&mut self, name: &str) {
        let old = self.design.sheet.clone();
        let papers = paper::catalog();
        let Some(paper) = papers.iter().find(|paper| paper.display() == name) else {
            return;
        };
        let orientation = if old.width < old.height {
            Orientation::Portrait
        } else {
            Orientation::Landscape
        };
        let mut sheet = Sheet::new(paper, orientation);
        sheet.weight = old.weight;
        // Margins that were typed stay; those the program chose fit the units.
        let edges = |sheet: &Sheet| [sheet.left, sheet.right, sheet.top, sheet.bottom];
        let usual = papers
            .iter()
            .find(|paper| paper.units == old.units)
            .map(|paper| edges(&Sheet::new(paper, orientation)));
        if usual != Some(edges(&old)) {
            let to = |edge: f64| sheet.units.of_mm(old.units.to_mm(edge));
            let [left, right, top, bottom] = edges(&old).map(to);
            (sheet.left, sheet.right, sheet.top, sheet.bottom) = (left, right, top, bottom);
        }
        self.go_to(sheet);
    }

    pub(crate) fn kind(&self) -> Kind {
        match self.content() {
            Some(Content::Field(_)) => Kind::Value,
            Some(Content::Text { .. }) => Kind::Text,
            Some(Content::Logo) => Kind::Logo,
            Some(Content::Revisions { .. }) => Kind::Revisions,
            Some(Content::Empty) | None => Kind::Empty,
        }
    }

    /// The kinds the selected cell can have: a design has one logo and one
    /// table of revisions.
    pub(crate) fn kinds(&self) -> Vec<Kind> {
        let elsewhere = |own: fn(&Content) -> bool| {
            self.design
                .cells()
                .iter()
                .any(|cell| cell.id != self.selected && own(&cell.content))
        };
        let mut kinds = vec![Kind::Value, Kind::Text];
        if !elsewhere(|own| matches!(own, Content::Logo)) {
            kinds.push(Kind::Logo);
        }
        if !elsewhere(|own| matches!(own, Content::Revisions { .. })) {
            kinds.push(Kind::Revisions);
        }
        kinds.push(Kind::Empty);
        kinds
    }

    fn set_kind(&mut self, kind: Kind) {
        if kind == self.kind() || !self.kinds().contains(&kind) {
            return;
        }
        let height = self.design.sheet.units.of_mm(2.5);
        let label = t!("Value").to_uppercase();
        let content = match kind {
            Kind::Value => Content::Field(Field {
                tag: self.design.free_tag(&tag_of(&label), self.selected),
                label,
                lines: 1,
                height,
                align: Align::Left,
                source: Source::Sheet,
            }),
            Kind::Text => Content::Text {
                text: t!("Text").into_owned(),
                height,
                align: Align::Center,
            },
            Kind::Logo => Content::Logo,
            Kind::Revisions => Content::revisions(),
            Kind::Empty => Content::Empty,
        };
        if let Some(id) = self.design.replace(self.selected, content) {
            if kind == Kind::Value {
                self.auto.insert(id);
            }
            self.touched = true;
            self.select(id);
        }
    }

    /// Carries out what only changes the wizard.
    pub fn edit(&mut self, message: Msg) {
        self.drag = None;
        use Msg as M;
        if message == M::Nothing {
            return;
        }
        self.error = None;
        // A wrong size on this step must still stop the way to the next one.
        if !matches!(message, M::Number(..) | M::Step(_)) {
            self.typed = None;
        }
        // What a change loses is asked again after another edit.
        if !matches!(message, M::AcceptLoss(_) | M::Step(_) | M::Join(..)) {
            self.accept_loss = false;
        }
        match message {
            M::Step(step) => {
                if step <= self.step || self.step_problem(self.step).is_none() {
                    self.step = step.min(LAST_STEP);
                    self.typed = None;
                }
            }
            M::Start(start) => self.begin(start),
            M::Paper(name) => self.choose_paper(&name),
            M::Turn => {
                let mut sheet = self.design.sheet.clone();
                std::mem::swap(&mut sheet.width, &mut sheet.height);
                self.go_to(sheet);
            }
            M::Number(number, text) => {
                if let Some(value) = self.read(number, &text) {
                    self.set_number(number, value);
                }
                self.typed = Some((number, text));
            }
            M::Weight(weight) => self.design.sheet.weight = weight,
            M::Style(style) => {
                if style != self.design.style {
                    self.design.restart(style);
                    self.touched = false;
                    self.auto.clear();
                    self.select_first();
                }
            }
            M::Select(id) => self.select(id),
            M::Swap(a, b) => {
                if self.design.swap(a, b) {
                    self.touched = true;
                    self.select(a);
                }
            }
            M::Point(action, points) => self.point(&action, &points),
            M::Move(to) => self.touched |= self.design.move_cell(self.selected, to),
            M::Split(axis) => {
                let new = self.design.split_cell(self.selected, axis);
                self.added(new);
            }
            M::Add => {
                let new = self.design.add_cell(self.selected);
                self.added(new);
            }
            M::Remove => {
                if self.design.remove_cell(self.selected) {
                    self.touched = true;
                    self.select_first();
                } else {
                    self.error = Some(t!("The last cell stays.").into_owned());
                }
            }
            M::More(more) => self.more = more,
            M::Kind(kind) => self.set_kind(kind),
            M::Label(label) => {
                let id = self.selected;
                let tag = tag_of(&label);
                let auto = self.auto.contains(&id) && !tag.is_empty();
                let tag = auto.then(|| self.design.free_tag(&tag, id));
                self.with_field(|field| {
                    field.label = label;
                    if let Some(tag) = tag {
                        field.tag = tag;
                    }
                });
            }
            M::Tag(tag) => {
                self.auto.remove(&self.selected);
                self.with_field(|field| field.tag = tag.to_uppercase());
            }
            M::Text(words) => {
                if let Some(Content::Text { text, .. }) = self
                    .design
                    .cell_mut(self.selected)
                    .map(|cell| &mut cell.content)
                {
                    *text = words.trim_end().to_string();
                    self.touched = true;
                }
                self.words = words;
            }
            M::Lines(lines) => {
                if let Some(Content::Revisions { rows, .. }) = self
                    .design
                    .cell_mut(self.selected)
                    .map(|cell| &mut cell.content)
                {
                    *rows = lines.clamp(1, MOST_REVISIONS);
                    self.touched = true;
                } else {
                    self.with_field(|field| field.lines = lines.clamp(1, 4));
                }
            }
            M::Align(to) => {
                if let Some(Content::Text { align, .. }) = self
                    .design
                    .cell_mut(self.selected)
                    .map(|cell| &mut cell.content)
                {
                    *align = to;
                    self.touched = true;
                } else {
                    self.with_field(|field| field.align = to);
                }
            }
            M::Source(source) => self.with_field(|field| {
                field.source = match source {
                    // The label is a good first name.
                    Source::Shared(name) if name.is_empty() => {
                        Source::Shared(field.label.trim().to_string())
                    }
                    source => source,
                }
            }),
            M::Property(name) => self.with_field(|field| field.source = Source::Shared(name)),
            M::TextStyle(style) => self.design.text_style = style,
            M::Logo(path) => match logo::read(&path) {
                Ok(file) => {
                    self.logo = Some(file.logo);
                    self.note = file.note;
                }
                Err(error) => self.error = Some(error),
            },
            M::RemoveLogo => {
                self.logo = None;
                self.note = None;
            }
            M::Name(name) => {
                self.name = name;
                self.replace = false;
            }
            M::ToDrawing(on) => self.to_drawing = on,
            M::ToLibrary(on) => self.to_library = on,
            M::Replace(on) => self.replace = on,
            M::Place(on) => self.place = on,
            M::Join(property, value) => {
                self.joined.retain(|(own, _)| *own != property);
                self.joined.push((property, value));
            }
            M::AcceptLoss(on) => self.accept_loss = on,
            M::Folder(folder) => self.set_library(&folder),
            M::Nothing | M::Finish => {}
        }
    }

    fn with_field(&mut self, edit: impl FnOnce(&mut Field)) {
        if let Some(field) = self.field_mut() {
            edit(field);
            self.touched = true;
        }
    }

    fn added(&mut self, new: Option<u32>) {
        match new {
            Some(id) => {
                self.touched = true;
                self.select(id);
            }
            None => self.error = Some(t!("The title block has too many cells.").into_owned()),
        }
    }

    /// Takes `folder` for the library.
    fn set_library(&mut self, folder: &Path) {
        self.to_library = true;
        self.drawing.files = library::files(folder);
        self.drawing.library = Some(folder.to_path_buf());
        self.replace = false;
    }

    /// The cell a problem is in.
    pub(crate) fn problem_cell(&self) -> Option<u32> {
        layout(&self.design).err()?.cell(&self.design)
    }

    /// Why `step` cannot be left.
    pub fn step_problem(&self, step: usize) -> Option<String> {
        if let Some((number, text)) = &self.typed {
            if self.read(*number, text).is_none() {
                return Some(tf!("\"{}\" is not a size.", text.trim()));
            }
        }
        if let Err(error) = layout(&self.design) {
            return Some(error.message());
        }
        if let (2.., Some(name)) = (step, self.nameless()) {
            return Some(name);
        }
        None
    }

    fn nameless(&self) -> Option<String> {
        let bad = self.design.cells().iter().any(|cell| {
            matches!(&cell.content, Content::Field(Field { source: Source::Shared(name), .. })
                if name.trim().is_empty())
        });
        bad.then(|| t!("Give each value that is the same on every sheet a name.").into_owned())
    }

    /// The design with the names as the drawing keeps them.
    fn finished(&self) -> Design {
        let mut design = self.design.clone();
        design.trim_names();
        design
    }

    pub(crate) fn sheet_change(&self) -> Option<(Change, Vec<(String, Values)>)> {
        let old = layout(&self.changed()?.design).ok()?;
        let new: Layout = layout(&self.finished()).ok()?;
        Some((change(&old, &new), self.sheets()))
    }

    /// The values to choose from, with the one chosen.
    pub(crate) fn joins(&self) -> Vec<(Join, Option<String>)> {
        let Some((change, sheets)) = self.sheet_change() else {
            return Vec::new();
        };
        self.drawing.chosen(&change, &sheets, &self.joined)
    }

    /// The values that go, as "Sheet: name: value".
    pub fn losses(&self) -> Vec<String> {
        self.sheet_change()
            .map_or(Vec::new(), |(change, sheets)| lost_lines(&change, &sheets))
    }

    pub fn wants_place(&self) -> bool {
        self.to_drawing && self.place && !self.locked()
    }

    /// What Finish does, or what is missing.
    pub fn request(&self) -> Result<BuildRequest, String> {
        if let Some(problem) = self.step_problem(LAST_STEP) {
            return Err(problem);
        }
        let change = self.changed().is_some();
        let to_drawing = self.to_drawing || change;
        let name = self.name.trim().to_string();
        if let Some(problem) = name_problem(&name) {
            // A block that is there has its name already.
            if !change || self.to_library {
                return Err(problem);
            }
        }
        if !to_drawing && !self.to_library {
            return Err(t!("Choose where to keep the title block.").into_owned());
        }
        if to_drawing && !change && self.drawing.is_taken(&name) {
            return Err(
                tf!("Block \"{}\" is in the drawing. Use another name.", name),
            );
        }
        let library = match (self.to_library, &self.drawing.library) {
            (true, None) => return Err(t!("Choose the folder of the library.").into_owned()),
            (true, Some(_)) if self.drawing.has_file(&name) && !self.replace => {
                return Err(t!("The library has a file with this name.").into_owned());
            }
            (true, Some(folder)) => Some(folder.clone()),
            (false, _) => None,
        };
        if !self.losses().is_empty() && !self.accept_loss {
            return Err(t!("Confirm that the values listed here can be removed.").into_owned());
        }
        let shared = shared_values(self.joins())?;
        let mut design = self.finished();
        design.edition = new_id();
        Ok(BuildRequest {
            name,
            design,
            logo: self.logo.clone(),
            change,
            to_drawing,
            library,
            shared,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::title_block::layout::bare_cells;

    /// The points in the middle of the first and of the last cell, as the user
    /// sees them.
    fn ends(own: &State) -> [(u32, [f32; 2]); 2] {
        let (picture, size) = own.picture();
        let cells = bare_cells(&own.design).unwrap().1;
        [cells[0].0, cells[cells.len() - 1].0].map(|id| {
            let hits = (0..size.0 as usize).step_by(4).flat_map(|x| {
                (0..size.1 as usize).step_by(4).map(move |y| [x as f32, y as f32])
            });
            let hits: Vec<_> = hits.filter(|at| picture.cell_at(size, *at) == Some(id)).collect();
            (id, hits[hits.len() / 2])
        })
    }

    fn at_cells() -> State {
        let mut own = State::new(Drawing::default());
        own.edit(Msg::Step(CELLS));
        own
    }

    fn tell(own: &mut State, action: &str, points: &[[f32; 2]]) {
        own.edit(Msg::Point(action.into(), points.to_vec()));
    }

    #[test]
    fn a_click_chooses_the_cell() {
        let mut own = at_cells();
        for (id, at) in ends(&own) {
            tell(&mut own, "click", &[at]);
            assert_eq!(own.selected, id);
        }
        let before = own.selected;
        tell(&mut own, "click", &[[-5.0, 3.0]]);
        assert_eq!(own.selected, before);
        // The other pages show the picture only.
        own.edit(Msg::Step(1));
        let at = ends(&own)[0].1;
        tell(&mut own, "click", &[at]);
        assert_eq!(own.selected, before);
        assert!(own.form().def.pointer.is_empty());
    }

    #[test]
    fn a_drag_marks_the_target_and_a_drop_changes_the_places() {
        let mut own = at_cells();
        let [(first, a), (last, b)] = ends(&own);
        let marks = |own: &State| (own.picture().0.selected, own.picture().0.target);
        tell(&mut own, "drag", &[a, a]);
        assert_eq!(marks(&own), (Some(first), None));
        tell(&mut own, "drag", &[a, b]);
        assert_eq!(marks(&own), (Some(first), Some(last)));
        tell(&mut own, "drag", &[a, [-9.0, -9.0]]);
        assert_eq!(marks(&own), (Some(first), None));
        let design = own.design.clone();
        for (action, to) in [("drop", a), ("drop", [-9.0, -9.0]), ("drag_cancel", b)] {
            tell(&mut own, "drag", &[a, b]);
            let points = if action == "drop" { vec![a, to] } else { vec![a] };
            tell(&mut own, action, &points);
            assert_eq!(marks(&own).1, None, "{action}");
            assert!(own.design == design, "{action}");
        }
        tell(&mut own, "drop", &[a, b]);
        let [(first_now, _), (last_now, _)] = ends(&own);
        assert_eq!((first_now, last_now), (last, first));
        assert_eq!(own.selected, first);
    }
}
