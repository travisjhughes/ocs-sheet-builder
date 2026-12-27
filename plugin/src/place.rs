//! The window that puts a title block on a sheet and fills it in
//! (TITLEBLOCKPLACE).

use std::collections::BTreeMap;

use ocs_plugin_api::dialog::{ControlWidth, DialogControl, VerticalAlign};

use crate::drawing::{lost_lines, shared_values, Block, Drawing, TitleSheet};
use crate::form::{danger, group, line, note, sketch, Form};
use crate::frames::Arrangement;
use crate::library;
use crate::page::Room;
use crate::preview::Preview;
use crate::questions;
use crate::title_block::block::{same, same_block};
use crate::title_block::change::{carry, replaced, Change, Join, Values};
use crate::title_block::layout::{layout, Layout};
use crate::title_block::{Design, Source};
use crate::wizard::BuildRequest;

/// A title block to place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Drawing(String),
    Library(String),
}

/// What to do with a library title block when the drawing has another one of
/// its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    UseDrawing,
    /// The sheets that have the old one follow.
    Update,
    NewName,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Choose(Choice),
    Clash(Clash),
    /// A layout of the drawing, or none for a new one.
    Layout(Option<String>),
    Name(String),
    Page(bool),
    Fit(bool),
    Value(String, String),
    Shared(String, String),
    /// The value of a property that sheets had their own of.
    Join(String, String),
    AcceptLoss(bool),
    Apply,
}

/// The block a title block comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// It is in the drawing.
    Drawing(String),
    /// Goes into the drawing under this name.
    New(String, Box<Block>),
    /// Takes the place of the one of its name.
    Update(Box<BuildRequest>),
}

/// A viewport to make.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewRequest {
    /// Left, bottom, right and top in millimetres from the corner of the paper.
    pub frame: [f64; 4],
    /// The name of its view template.
    pub template: Option<String>,
    /// The name of its scale; none for the one that shows all of the model.
    pub scale: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaceRequest {
    pub from: Origin,
    pub layout: String,
    pub new: bool,
    pub page: bool,
    /// Makes the viewport fit in the free space.
    pub fit: bool,
    /// The viewports of the sheet; none to leave those that are there.
    pub views: Option<Vec<ViewRequest>>,
    pub values: Values,
    pub shared: Vec<(String, String)>,
}

pub struct State {
    drawing: Drawing,
    choice: Option<Choice>,
    loaded: Option<Block>,
    clash: Option<Clash>,
    layout: Option<String>,
    name: String,
    page: bool,
    fit: bool,
    values: Values,
    shared: BTreeMap<String, String>,
    joined: Vec<(String, String)>,
    accept_loss: bool,
    pub error: Option<String>,
}

/// A value to fill in: its key, what to ask for and what it is now.
type Row = (String, String, String);

impl State {
    /// `block` is the one to start with, and `current` the layout on screen.
    pub fn new(drawing: Drawing, block: Option<&str>, current: &str) -> Self {
        let choice = block
            .and_then(|name| drawing.block(name))
            .or(drawing.blocks.first())
            .map(|block| Choice::Drawing(block.name.clone()));
        let names: Vec<String> = drawing
            .layouts
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        Self {
            layout: names.iter().find(|name| *name == current).cloned(),
            name: Drawing::free_name(&t!("Sheet"), &names),
            choice,
            loaded: None,
            clash: None,
            page: true,
            fit: true,
            values: Values::new(),
            shared: BTreeMap::new(),
            joined: Vec::new(),
            accept_loss: false,
            error: None,
            drawing,
        }
    }

    pub fn edit(&mut self, message: Msg) {
        use Msg as M;
        self.error = None;
        // What goes is asked again for another choice.
        if matches!(message, M::Choose(_) | M::Clash(_) | M::Layout(_)) {
            self.accept_loss = false;
        }
        match message {
            M::Choose(choice) => {
                self.loaded = None;
                self.clash = None;
                self.choice = Some(choice);
                if let Some(Choice::Library(name)) = &self.choice {
                    let folder = self.drawing.library.clone().unwrap_or_default();
                    match library::read(&folder, name) {
                        Ok(block) => self.loaded = Some(block),
                        Err(error) => {
                            self.choice = None;
                            self.error = Some(error);
                        }
                    }
                }
            }
            M::Clash(clash) => self.clash = Some(clash),
            M::Layout(layout) => {
                self.layout = layout;
                // The form shows what that sheet has.
                self.values.clear();
            }
            M::Name(name) => self.name = name,
            M::Page(page) => self.page = page,
            M::Fit(fit) => self.fit = fit,
            M::Value(tag, value) => {
                self.values.insert(tag, value);
            }
            M::Shared(property, value) => {
                self.shared.insert(property, value);
            }
            M::Join(property, value) => {
                self.joined.retain(|(own, _)| *own != property);
                self.joined.push((property, value));
            }
            M::AcceptLoss(on) => self.accept_loss = on,
            M::Apply => {}
        }
    }

    /// Whether the drawing has a different block with the name of the library
    /// one.
    fn clashes(&self) -> bool {
        self.loaded
            .as_ref()
            .is_some_and(|loaded| match self.drawing.block(&loaded.name) {
                Some(own) => {
                    (&own.design.id, &own.design.edition)
                        != (&loaded.design.id, &loaded.design.edition)
                }
                None => self.drawing.is_taken(&loaded.name),
            })
    }

    /// The design that goes on the sheet.
    fn design(&self) -> Option<&Design> {
        match (&self.choice, &self.loaded) {
            (Some(Choice::Drawing(name)), _) => Some(&self.drawing.block(name)?.design),
            (Some(Choice::Library(_)), Some(loaded)) => match self.clash {
                Some(Clash::UseDrawing) => Some(&self.drawing.block(&loaded.name)?.design),
                _ => Some(&loaded.design),
            },
            _ => None,
        }
    }

    fn parts(&self) -> Option<Layout> {
        layout(self.design()?).ok()
    }

    /// The page of the chosen layout is not that of the design.
    fn other_page(&self) -> bool {
        let page = self.layout.as_ref().and_then(|name| {
            let (_, page) = self.drawing.layouts.iter().find(|(own, _)| own == name)?;
            *page
        });
        match (self.design(), page) {
            (Some(design), Some(page)) => {
                let (w, h) = design.sheet.size_mm();
                (page.0 - w).abs() > 0.5 || (page.1 - h).abs() > 0.5
            }
            (_, None) => self.layout.is_some(),
            (None, _) => false,
        }
    }

    /// The room for the viewports that are on the chosen layout.
    fn room(&self) -> Room {
        let windows = self.layout.as_ref().and_then(|name| self.drawing.windows.get(name));
        match (windows, self.design(), self.parts()) {
            (Some(windows), Some(design), Some(parts)) => windows.room(parts.free_mm(design)),
            _ => Room::Enough,
        }
    }

    /// The title block that is on the layout.
    fn present(&self) -> Option<&TitleSheet> {
        let name = self.layout.as_ref()?;
        let mut sheets = self.drawing.sheets.iter();
        sheets.find(|sheet| sheet.layout == *name)
    }

    /// The title block of the drawing that the library one takes the place
    /// of, on all sheets.
    fn updated(&self) -> Option<&Block> {
        let update = self.clashes() && self.clash == Some(Clash::Update);
        self.drawing
            .block(&self.loaded.as_ref().filter(|_| update)?.name)
    }

    fn update_change(&self) -> Option<(Change, Vec<(String, Values)>)> {
        let own = self.updated()?;
        let change = replaced(&layout(&own.design).ok()?, &self.parts()?);
        Some((change, self.drawing.uses(&own.name)))
    }

    fn joins(&self) -> Vec<(Join, Option<String>)> {
        self.update_change().map_or(Vec::new(), |(change, sheets)| {
            self.drawing.chosen(&change, &sheets, &self.joined)
        })
    }

    /// The typed values that have no place in the new title block.
    fn losses(&self) -> Vec<String> {
        let update = self.update_change();
        let mut lines = update.map_or(Vec::new(), |(change, sheets)| lost_lines(&change, &sheets));
        let updated = self.updated().map(|own| own.name.as_str());
        let present = self.present().filter(|sheet| {
            // Those of an updated one are in the list.
            !updated.is_some_and(|own| same_block(own, &sheet.block))
        });
        if let (Some(sheet), Some(new)) = (present, self.parts()) {
            if let Some(old) = self.drawing.parts(&sheet.block) {
                let (_, gone) = carry(&old, &new, &sheet.values);
                lines.extend(
                    gone.into_iter()
                        .map(|(prompt, value)| format!("{}: {prompt}: {value}", sheet.layout)),
                );
            }
        }
        lines
    }

    /// The values to type: those of the drawing, and those of the sheet.
    pub fn rows(&self) -> (Vec<Row>, Vec<Row>) {
        let (mut shared, mut own): (Vec<Row>, Vec<Row>) = Default::default();
        let Some(parts) = self.parts() else {
            return (shared, own);
        };
        for value in parts.values.iter().filter(|value| !value.revision) {
            match &value.source {
                Source::Shared(property) if !shared.iter().any(|row| same(&row.0, property)) => {
                    let typed = self.shared.get(property).cloned();
                    let now = typed.unwrap_or_else(|| self.drawing.property(property).to_string());
                    shared.push((property.clone(), value.prompt.clone(), now));
                }
                Source::Sheet => {
                    let tag = value.tag.to_uppercase();
                    let typed = self.values.get(&tag);
                    let now = typed.or_else(|| self.present()?.values.get(&tag));
                    let now = now.cloned().unwrap_or_default();
                    own.push((tag, value.prompt.clone(), now));
                }
                _ => {}
            }
        }
        (shared, own)
    }

    /// What the sheet gets, by tag.
    fn shown_values(&self) -> Values {
        let (shared, own) = self.rows();
        let mut values: Values = own
            .into_iter()
            .map(|(tag, _, value)| (tag, value))
            .collect();
        for value in self.parts().iter().flat_map(|parts| &parts.values) {
            let tag = value.tag.to_uppercase();
            match &value.source {
                Source::Shared(property) => {
                    if let Some(row) = shared.iter().find(|row| same(&row.0, property)) {
                        values.insert(tag, row.2.clone());
                    }
                }
                Source::LayoutName => {
                    let name = self.layout.as_ref().unwrap_or(&self.name);
                    values.insert(tag, name.clone());
                }
                _ => {}
            }
        }
        values
    }

    pub fn request(&self) -> Result<PlaceRequest, String> {
        let from = match (&self.choice, &self.loaded) {
            (None, _) => return Err(t!("Choose a title block.").into_owned()),
            (Some(Choice::Drawing(name)), _) => Origin::Drawing(name.clone()),
            (Some(Choice::Library(_)), None) => {
                return Err(t!("Choose a title block.").into_owned());
            }
            (Some(Choice::Library(_)), Some(loaded)) => {
                let name = loaded.name.clone();
                let ours = self.drawing.block(&name).is_some();
                match (self.clashes(), self.clash) {
                    (false, _) if ours => Origin::Drawing(name),
                    (false, _) => Origin::New(name, Box::new(loaded.clone())),
                    (true, None) => {
                        return Err(t!(
                            "Choose what to do with the other title block of this name."
                        )
                        .into_owned());
                    }
                    (true, Some(Clash::NewName)) => {
                        let name = Drawing::free_name(&name, &self.drawing.block_names);
                        Origin::New(name, Box::new(loaded.clone()))
                    }
                    (true, Some(Clash::Update)) if ours => Origin::Update(Box::new(BuildRequest {
                        name,
                        design: loaded.design.clone(),
                        logo: loaded.logo.clone(),
                        change: true,
                        to_drawing: true,
                        library: None,
                        shared: shared_values(self.joins())?,
                    })),
                    (true, _) => Origin::Drawing(name),
                }
            }
        };
        if let Some(Err(error)) = self.design().map(layout) {
            return Err(error.message());
        }
        let new = self.layout.is_none();
        let name = self.layout.clone().unwrap_or(self.name.trim().to_string());
        if new {
            let bad = name.is_empty()
                || name.chars().count() > 255
                || name
                    .chars()
                    .any(|c| "<>/\\\":;?*|=`,".contains(c) || c.is_control());
            if bad {
                return Err(t!("Enter a name for the sheet.").into_owned());
            }
            let taken = |own: &str| own.to_lowercase() == name.to_lowercase();
            if taken("Model") || self.drawing.layouts.iter().any(|(own, _)| taken(own)) {
                return Err(
                    tf!("The drawing has a sheet \"{}\". Use another name.", name),
                );
            }
        }
        if !self.losses().is_empty() && !self.accept_loss {
            return Err(t!("Confirm that the values listed here can be removed.").into_owned());
        }
        let free = self.design().zip(self.parts()).map(|(design, parts)| parts.free_mm(design));
        let views = free.filter(|_| new).map(|free| {
            let frames = Arrangement::One.frames(free).ok_or_else(|| {
                t!("The viewports would be too small. Choose fewer of them.").into_owned()
            })?;
            let view = |frame| ViewRequest { frame, template: None, scale: None };
            Ok::<_, String>(frames.into_iter().map(view).collect())
        });
        let (shared, own) = self.rows();
        Ok(PlaceRequest {
            from,
            layout: name,
            new,
            page: self.page && self.other_page(),
            fit: self.fit,
            views: views.transpose()?,
            values: own
                .into_iter()
                .map(|(tag, _, value)| (tag, value))
                .collect(),
            shared: shared
                .into_iter()
                .filter(|(property, _, value)| self.drawing.property(property) != value)
                .map(|(property, _, value)| (property, value))
                .collect(),
        })
    }
}


impl State {
    fn choices(&self, form: &mut Form<Msg>) -> Vec<DialogControl> {
        let drawing = &self.drawing;
        let mut blocks: Vec<(Choice, String)> = drawing
            .blocks
            .iter()
            .map(|block| (Choice::Drawing(block.name.clone()), block.name.clone()))
            .collect();
        let files = drawing.files.iter();
        blocks.extend(files.map(|own| (Choice::Library(own.clone()), tf!("Library: \"{}\"", own))));
        let label = t!("Title block");
        let mut top = vec![form.choice("block", &label, blocks, self.choice.as_ref(), Msg::Choose)];
        let clashes = self.clashes();
        if clashes {
            let loaded = self.loaded.as_ref();
            let mut options = Vec::new();
            if loaded.is_some_and(|own| drawing.block(&own.name).is_some()) {
                options.push((Clash::UseDrawing, t!("Use the one in the drawing").into_owned()));
                options.push((Clash::Update, t!("Replace it on all sheets").into_owned()));
            }
            options.push((Clash::NewName, t!("Keep both, with a new name").into_owned()));
            let label = t!("What to do");
            top.push(form.choice("clash", &label, options, self.clash.as_ref(), Msg::Clash));
        }
        let mut layouts = vec![(None, t!("New sheet").into_owned())];
        let names = drawing.layouts.iter().map(|(name, _)| (Some(name.clone()), name.clone()));
        layouts.extend(names);
        top.push(form.choice("sheet", &t!("Sheet"), layouts, Some(&self.layout), Msg::Layout));
        if self.layout.is_none() {
            top.push(form.text("name", &t!("Name"), &self.name, Msg::Name));
        }
        let mut controls = Vec::new();
        if clashes {
            controls.push(danger(t!("The drawing has a different block with this name.")));
        }
        controls.push(group("place", None, top));
        if self.present().is_some() {
            controls.push(note(t!(
                "It takes the place of the title block on this sheet. Values with the same name stay."
            )));
        }
        if self.layout.is_some() && self.other_page() {
            let label = t!("Give the sheet the paper size of the title block");
            controls.push(form.check("page", &label, self.page, Some(Msg::Page)));
        }
        match self.room() {
            Room::Enough => {}
            Room::Fit(_) => {
                let label = t!("Make the viewport fit in the free space");
                controls.push(form.check("fit", &label, self.fit, Some(Msg::Fit)));
            }
            Room::Crowded => controls.push(note(t!(
                "Viewports of this sheet reach out of the free space. They stay as they are."
            ))),
        }
        controls
    }

    pub fn form(&self) -> Form<Msg> {
        const PICTURE: (f32, f32) = (440.0, 420.0);
        let title = t!("Place a title block");
        let mut form = Form::new(&title, &t!("Place"), &t!("Cancel"), 900.0);
        form.accept(Msg::Apply);
        let mut left = self.choices(&mut form);
        let (joins, losses) = (self.joins(), self.losses());
        left.extend(questions(
            &mut form,
            joins,
            losses,
            self.accept_loss,
            Msg::Join,
            Msg::AcceptLoss,
        ));
        let (shared, own) = self.rows();
        let mut rows = Vec::new();
        for (n, (property, prompt, value)) in shared.into_iter().enumerate() {
            rows.push(form.text(&format!("shared_{n}"), &prompt, &value, move |value| {
                Msg::Shared(property.clone(), value)
            }));
        }
        if !rows.is_empty() {
            left.push(group("shared", Some(t!("Same on every sheet").into_owned()), rows));
        }
        let mut rows = Vec::new();
        for (tag, prompt, value) in own {
            rows.push(form.text(&format!("value_{tag}"), &prompt, &value, move |value| {
                Msg::Value(tag.clone(), value)
            }));
        }
        if !rows.is_empty() {
            left.push(group("own", Some(t!("On this sheet").into_owned()), rows));
        }
        // Shown as the sheet gets it.
        let items = self.design().map_or(Vec::new(), |design| {
            let own = Preview {
                design,
                has_logo: true,
                selected: None,
                problem: None,
                near: false,
                values: Some(self.shown_values()),
            };
            own.items(PICTURE)
        });
        form.push(DialogControl::Row {
            controls: vec![
                DialogControl::Sized { controls: left, width: ControlWidth::Fill(1) },
                sketch("picture", PICTURE, items),
            ],
            align_h: None,
            align_v: Some(VerticalAlign::Top),
        });
        let problem = self.error.clone().or(self.request().err());
        form.push(line("problem", problem.unwrap_or_default()));
        form
    }
}
