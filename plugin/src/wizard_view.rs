//! How the title block wizard looks: the steps, the picture and the controls
//! of the step.

use ocs_plugin_api::dialog::{DialogControl, TextStyle};

use crate::form::{columns, danger, group, line, note, row, sketch, words, Form};
use crate::paper::{self, PaperUnits};
use crate::preview::Preview;
use crate::questions;
use crate::title_block::edit::Direction;
use crate::title_block::{Align, Axis, Cell, Content, Field, Source, Style, MOST_REVISIONS};
use crate::wizard::{Kind, Msg, Number, Start, State, CELLS, LAST_STEP};

/// The lineweights of the border, in hundredths of a millimetre.
const WEIGHTS: [i16; 7] = [25, 35, 50, 70, 100, 140, 200];
const WIDTH: f32 = 860.0;
/// The picture, inside the edges of the window.
const PICTURE: (f32, f32) = (WIDTH - 40.0, 270.0);

type Controls = Vec<DialogControl>;

fn numbers(most: u8) -> Vec<(u8, String)> {
    (1..=most).map(|n| (n, n.to_string())).collect()
}

fn kind_name(kind: Kind) -> String {
    match kind {
        Kind::Value => t!("Value"),
        Kind::Text => t!("Fixed text"),
        Kind::Logo => t!("Logo"),
        Kind::Revisions => t!("Revisions"),
        Kind::Empty => t!("Empty"),
    }
    .into_owned()
}

/// The cells by number and what they have, in reading order.
fn cell_names(cells: &[&Cell]) -> Vec<(u32, String)> {
    let name = |cell: &Cell| {
        let short = |text: &str| {
            let line = text.lines().next().unwrap_or_default().trim();
            line.chars().take(30).collect::<String>()
        };
        match &cell.content {
            Content::Field(own) if own.label.trim().is_empty() => own.tag.clone(),
            Content::Field(own) => short(&own.label),
            Content::Text { text, .. } if !text.trim().is_empty() => short(text),
            Content::Text { .. } => kind_name(Kind::Text),
            Content::Logo => kind_name(Kind::Logo),
            Content::Revisions { .. } => kind_name(Kind::Revisions),
            Content::Empty => kind_name(Kind::Empty),
        }
    };
    let all = cells.iter().enumerate();
    all.map(|(n, cell)| (cell.id, format!("{}. {}", n + 1, name(cell)))).collect()
}

impl State {
    fn number(&self, form: &mut Form<Msg>, id: &str, label: &str, number: Number) -> DialogControl {
        let label = match (number, self.design.sheet.units) {
            (Number::Share, _) => label.to_string(),
            (_, PaperUnits::Millimeters) => format!("{label} (mm)"),
            (_, PaperUnits::Inches) => format!("{label} (in)"),
        };
        let shown = self.shown(number);
        form.text(id, &label, &shown, move |text| Msg::Number(number, text))
    }

    fn start_choice(&self, form: &mut Form<Msg>) -> Option<DialogControl> {
        let drawing = &self.drawing;
        if drawing.blocks.is_empty() && drawing.files.is_empty() {
            return None;
        }
        let mut options = vec![(Start::New, t!("New title block").into_owned())];
        for block in &drawing.blocks {
            let name = &block.name;
            options.push((Start::Change(name.clone()), tf!("Change \"{}\"", name)));
            options.push((Start::Copy(name.clone()), tf!("Copy of \"{}\"", name)));
        }
        let files = drawing.files.iter();
        options.extend(files.map(|own| (Start::Library(own.clone()), tf!("Library: \"{}\"", own))));
        let label = t!("Start from");
        Some(form.choice("start", &label, options, Some(&self.start), Msg::Start))
    }

    fn sheet_page(&self, form: &mut Form<Msg>) -> Controls {
        let mut page: Controls = Vec::new();
        if let Some(start) = self.start_choice(form) {
            page.push(group("from", None, vec![start]));
        }
        if self.locked() {
            page.push(note(tf!(
                "The title block is in use (sheets: {}), so its paper stays. For another paper, start from a copy.",
                self.sheets().len()
            )));
            return page;
        }
        let papers = paper::catalog().iter().map(|own| (own.display(), own.display())).collect();
        let paper = form.choice("paper", &t!("Paper size"), papers, self.paper().as_ref(), Msg::Paper);
        let width = self.number(form, "width", &t!("Width"), Number::Width);
        let height = self.number(form, "height", &t!("Height"), Number::Height);
        let turn = form.button("turn", &t!("Turn"), Some(Msg::Turn));
        let left = self.number(form, "left", &t!("Left margin"), Number::Left);
        let right = self.number(form, "right", &t!("Right margin"), Number::Right);
        let top = self.number(form, "top", &t!("Top margin"), Number::Top);
        let bottom = self.number(form, "bottom", &t!("Bottom margin"), Number::Bottom);
        page.push(columns(vec![
            vec![group("page", None, vec![paper, width, height])],
            vec![group("margins", None, vec![left, right, top, bottom])],
        ]));
        page.push(row(vec![turn, note(t!("Changes between landscape and portrait."))]));
        page
    }

    fn style_page(&self, form: &mut Form<Msg>) -> Controls {
        let mut styles = Vec::new();
        for (id, style) in ["bottom_strip", "right_strip", "corner_block"].iter().zip(Style::ALL) {
            let (name, about) = match style {
                Style::BottomStrip => {
                    (t!("Bottom strip"), t!("Along the lower edge. For wide drawings."))
                }
                Style::RightStrip => {
                    (t!("Right strip"), t!("Along the right edge. For tall drawings."))
                }
                Style::CornerBlock => {
                    (t!("Corner block"), t!("In the lower right corner. The most room."))
                }
            };
            let button = form.page(id, &name, style == self.design.style, Msg::Style(style));
            styles.push(vec![button, note(about)]);
        }
        let mut sizes = Vec::new();
        if self.design.style != Style::RightStrip {
            sizes.push(self.number(form, "area_height", &t!("Block height"), Number::AreaHeight));
        }
        if self.design.style != Style::BottomStrip {
            sizes.push(self.number(form, "area_width", &t!("Block width"), Number::AreaWidth));
        }
        let weights = WEIGHTS.iter().map(|own| (*own, format!("{:.2} mm", f64::from(*own) / 100.0)));
        let weight = Some(&self.design.sheet.weight);
        let label = t!("Border line");
        let border = form.choice("weight", &label, weights.collect(), weight, Msg::Weight);
        vec![
            columns(styles),
            note(t!("Another style starts with its own cells.")),
            columns(vec![
                vec![group("sizes", None, sizes)],
                vec![group("border", None, vec![border])],
            ]),
        ]
    }

    /// The program does not tell of a click in the picture, so the cells are
    /// chosen from a list.
    fn cells_page(&self, form: &mut Form<Msg>) -> Controls {
        let cells = cell_names(&self.design.cells());
        let mut others = cells.clone();
        others.retain(|(id, _)| *id != self.selected);
        let selected = self.selected;
        let cell = form.choice("cell", &t!("Cell"), cells, Some(&selected), Msg::Select);
        let label = t!("Change places with");
        let swap = form.choice("swap", &label, others, None, move |to| Msg::Swap(selected, to));

        let mut moves = vec![note(t!("Move"))];
        for (id, sign, to) in [
            ("move_left", "\u{2190}", Direction::Left),
            ("move_right", "\u{2192}", Direction::Right),
            ("move_up", "\u{2191}", Direction::Up),
            ("move_down", "\u{2193}", Direction::Down),
        ] {
            moves.push(form.button(id, sign, Some(Msg::Move(to))));
        }
        moves.push(form.button("split_row", &t!("Split side by side"), Some(Msg::Split(Axis::Row))));
        let label = t!("Split in two rows");
        moves.push(form.button("split_column", &label, Some(Msg::Split(Axis::Column))));
        moves.push(form.button("add", &t!("Add"), Some(Msg::Add)));
        moves.push(form.button("remove", &t!("Remove"), Some(Msg::Remove)));

        let kinds = self.kinds().into_iter().map(|own| (own, kind_name(own))).collect();
        let kind = form.choice("kind", &t!("The cell has"), kinds, Some(&self.kind()), Msg::Kind);
        let (mut left, mut right) = (vec![cell, kind], vec![swap]);
        match self.content() {
            Some(Content::Field(own)) => self.value_controls(form, own, &mut left, &mut right),
            Some(Content::Text { align, .. }) => {
                left.push(self.number(form, "text_height", &t!("Text height"), Number::TextHeight));
                left.push(align_choice(form, *align));
                right.push(form.area("words", &t!("Text"), &self.words, Msg::Text));
            }
            Some(Content::Revisions { rows, .. }) => {
                let all = numbers(MOST_REVISIONS);
                right.push(form.choice("rows", &t!("Rows"), all, Some(rows), Msg::Lines));
            }
            _ => {}
        }
        let mut page = vec![
            row(moves),
            columns(vec![
                vec![group("cell_left", None, left)],
                vec![group("cell_right", None, right)],
            ]),
            form.check("more", &t!("More settings"), self.more, Some(Msg::More)),
        ];
        if self.more {
            let styles = self.drawing.text_styles.iter().map(|own| (own.clone(), own.clone()));
            let own = Some(&self.design.text_style);
            let label = t!("Text style");
            let style = form.choice("text_style", &label, styles.collect(), own, Msg::TextStyle);
            let share = self.number(form, "share", &t!("Share of the row"), Number::Share);
            let mut right = vec![style];
            if let Some(Content::Field(own)) = self.content() {
                right.push(form.text("tag", &t!("Short name"), &own.tag, Msg::Tag));
            }
            page.push(columns(vec![
                vec![group("more_left", None, vec![share])],
                vec![group("more_right", None, right)],
            ]));
        }
        page
    }

    fn value_controls(
        &self,
        form: &mut Form<Msg>,
        own: &Field,
        left: &mut Controls,
        right: &mut Controls,
    ) {
        let shared = match &own.source {
            Source::Shared(name) => Source::Shared(name.clone()),
            _ => Source::Shared(String::new()),
        };
        let sources = [
            (Source::Sheet, t!("Different on each sheet")),
            (shared, t!("Same on every sheet")),
            (Source::LayoutName, t!("Filled in: name of the sheet")),
            (Source::FileName, t!("Filled in: name of the file")),
            (Source::PlotDate, t!("Filled in: date of the plot")),
            (Source::SaveDate, t!("Filled in: date of the last save")),
            (Source::Scale, t!("Filled in: scale of the sheet")),
        ]
        .map(|(source, name)| (source, name.into_owned()));
        let label = t!("Value");
        left.push(form.choice("source", &label, sources.to_vec(), Some(&own.source), Msg::Source));
        left.push(self.number(form, "text_height", &t!("Text height"), Number::TextHeight));
        right.push(form.text("label", &t!("Label"), &own.label, Msg::Label));
        if let Source::Shared(name) = &own.source {
            right.push(form.text("property", &t!("Name of the value"), name, Msg::Property));
        }
        right.push(align_choice(form, own.align));
        right.push(form.choice("lines", &t!("Lines"), numbers(4), Some(&own.lines), Msg::Lines));
    }

    fn logo_page(&self, form: &mut Form<Msg>) -> Controls {
        let mut page = vec![note(t!(
            "Choose an SVG, PNG or JPEG file. It is kept in the drawing. You can go on without one."
        ))];
        if !self.design.cells().iter().any(|cell| cell.content == Content::Logo) {
            page.push(note(t!("No cell has a logo. Go back to the cells and give one a logo.")));
            return page;
        }
        let label = match self.logo {
            Some(_) => t!("Choose another file"),
            None => t!("Choose a file"),
        };
        let kinds = ["svg", "png", "jpg", "jpeg", "SVG", "PNG", "JPG", "JPEG"];
        // A path that is typed counts when there is a file.
        let file = form.file("logo", &label, (&t!("Pictures"), &kinds), |(path, picked)| {
            match picked || path.is_file() {
                true => Msg::Logo(path),
                false => Msg::Nothing,
            }
        });
        page.push(group("logo_file", None, vec![file]));
        if self.logo.is_some() {
            let remove = form.button("logo_remove", &t!("Remove the logo"), Some(Msg::RemoveLogo));
            let there = words(t!("The title block has a logo."), TextStyle::Success);
            page.push(row(vec![there, remove]));
        }
        if let Some(own) = &self.note {
            page.push(note(own.clone()));
        }
        page
    }

    fn finish_page(&self, form: &mut Form<Msg>) -> Controls {
        let mut page = Vec::new();
        match self.changed() {
            Some(block) => {
                page.push(words(
                    tf!(
                        "\"{}\" changes in this drawing. Sheets that follow: {}",
                        block.name,
                        self.sheets().len()
                    ),
                    TextStyle::Normal,
                ));
                if block.by_hand {
                    page.push(danger(t!(
                        "Someone changed this block without the wizard. Those changes will be lost."
                    )));
                }
            }
            None => {
                let name = form.text("name", &t!("Name"), &self.name, Msg::Name);
                page.push(group("names", None, vec![name]));
                let label = t!("Keep it in this drawing");
                page.push(form.check("to_drawing", &label, self.to_drawing, Some(Msg::ToDrawing)));
            }
        }
        let label = t!("Save it in the library");
        page.push(form.check("to_library", &label, self.to_library, Some(Msg::ToLibrary)));
        if self.to_library {
            let shown = self.drawing.library.as_ref().map(|own| own.display().to_string());
            let label = t!("Choose a folder");
            let folder = form.folder("folder", &label, &shown.unwrap_or_default(), |(path, picked)| {
                match picked || path.is_dir() {
                    true => Msg::Folder(path),
                    false => Msg::Nothing,
                }
            });
            page.push(group("library", None, vec![folder]));
            if self.drawing.has_file(self.name.trim()) {
                let label = tf!("Replace the file \"{}\"", self.name.trim());
                page.push(form.check("replace", &label, self.replace, Some(Msg::Replace)));
            }
        }
        if !self.locked() {
            let on = self.place && self.to_drawing;
            let send = self.to_drawing.then_some(Msg::Place);
            page.push(form.check("place", &t!("Put it on a sheet next"), on, send));
        }
        let (joins, losses) = (self.joins(), self.losses());
        page.extend(questions(form, joins, losses, self.accept_loss, Msg::Join, Msg::AcceptLoss));
        page
    }

    pub fn form(&self) -> Form<Msg> {
        let last = self.step == LAST_STEP;
        let accept = if last { t!("Finish") } else { t!("Next") };
        let mut form = Form::new(&t!("Title block"), &accept, &t!("Cancel"), WIDTH);
        form.accept(if last { Msg::Finish } else { Msg::Step(self.step + 1) });

        let names = [t!("Sheet"), t!("Style"), t!("Cells"), t!("Logo"), t!("Finish")];
        let mut steps = Vec::new();
        for (n, name) in names.into_iter().enumerate() {
            let label = format!("{}  {name}", n + 1);
            steps.push(form.page(&format!("step_{n}"), &label, n == self.step, Msg::Step(n)));
        }
        form.push(row(steps));
        let (picture, size) = self.picture();
        form.push(sketch("picture", size, picture.items(size)));
        if self.step == CELLS {
            form.pointer("picture", |(action, points)| Msg::Point(action, points));
        }
        let page = match self.step {
            0 => self.sheet_page(&mut form),
            1 => self.style_page(&mut form),
            2 => self.cells_page(&mut form),
            3 => self.logo_page(&mut form),
            _ => self.finish_page(&mut form),
        };
        page.into_iter().for_each(|own| form.push(own));
        let problem = match &self.error {
            Some(error) => Some(error.clone()),
            None if last => self.request().err(),
            None => self.step_problem(self.step),
        };
        form.push(line("problem", problem.unwrap_or_default()));
        if let Some(back) = self.step.checked_sub(1) {
            let back = form.button("back", &t!("Back"), Some(Msg::Step(back)));
            form.push(back);
        }
        form
    }

    /// The picture of the title block, and its size.
    pub(crate) fn picture(&self) -> (Preview<'_>, (f32, f32)) {
        let cells = self.step == CELLS;
        let preview = Preview {
            design: &self.design,
            has_logo: self.logo.is_some(),
            selected: cells.then_some(self.drag.map_or(self.selected, |(from, _)| from)),
            problem: self.problem_cell(),
            target: self.drag.and_then(|(_, to)| to),
            near: cells,
            values: None,
            frames: Vec::new(),
        };
        // A long strip needs less height, which leaves the room to its settings.
        let area = crate::title_block::layout::layout(&self.design).ok().filter(|_| cells).map(|own| own.area);
        let height = area.map_or(PICTURE.1, |own| {
            (PICTURE.0 * (own.h / own.w) as f32 + 24.0).clamp(110.0, PICTURE.1)
        });
        (preview, (PICTURE.0, height))
    }
}

fn align_choice(form: &mut Form<Msg>, align: Align) -> DialogControl {
    let options = [
        (Align::Left, t!("Left")),
        (Align::Center, t!("Center")),
        (Align::Right, t!("Right")),
    ]
    .map(|(align, name)| (align, name.into_owned()));
    form.choice("align", &t!("Alignment"), options.to_vec(), Some(&align), Msg::Align)
}
