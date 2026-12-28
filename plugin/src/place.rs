//! The window that sets up a sheet: its title block with the values, its page
//! and its viewports (TITLEBLOCKPLACE).

use std::collections::BTreeMap;
use std::iter::once;

use ocs_plugin_api::dialog::{ControlWidth, DialogControl, VerticalAlign};

use crate::drawing::{lost_lines, shared_values, Block, Drawing, TitleSheet};
use crate::form::{danger, group, line, note, sketch, Form};
use crate::frames::Arrangement;
use crate::library;
use crate::page::{bare_free, bare_page, Present, Room};
use crate::preview::{self, Preview};
use crate::questions;
use crate::title_block::block::{same, same_block};
use crate::title_block::change::{carry, replaced, Change, Join, Values};
use crate::title_block::layout::{layout, Layout};
use crate::title_block::{Design, Source};
use crate::wizard::BuildRequest;

/// A title block to place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// A sheet with viewports only.
    None,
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
    Arrange(Arrangement),
    /// The view template of a viewport.
    Template(usize, Option<String>),
    /// The scale of a viewport; none for the one that shows all of the model.
    Scale(usize, Option<String>),
    Value(String, String),
    Shared(String, String),
    /// The value of a property that sheets had their own of.
    Join(String, String),
    AcceptLoss(bool),
    /// Whether the window opens for each new layout.
    Auto(bool),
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
    /// None for a sheet without a title block.
    pub from: Option<Origin>,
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
    /// What the user chose, if anything.
    arrange: Option<Arrangement>,
    /// The template and the scale of each viewport, also of those that the
    /// arrangement does not have now.
    views: Vec<(Option<String>, Option<String>)>,
    values: Values,
    shared: BTreeMap<String, String>,
    joined: Vec<(String, String)>,
    accept_loss: bool,
    /// It opened by itself.
    greets: bool,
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
            .map_or(Choice::None, |block| Choice::Drawing(block.name.clone()));
        let names: Vec<String> = drawing
            .layouts
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        let most = Arrangement::ALL.iter().map(|own| own.count()).max().unwrap_or(0);
        let mut own = Self {
            layout: names.iter().find(|name| *name == current).cloned(),
            name: Drawing::free_name(&t!("Sheet"), &names),
            choice: Some(choice),
            loaded: None,
            clash: None,
            page: true,
            fit: true,
            arrange: None,
            views: vec![(None, None); most],
            values: Values::new(),
            shared: BTreeMap::new(),
            joined: Vec::new(),
            accept_loss: false,
            greets: false,
            error: None,
            drawing,
        };
        own.keep_title_block();
        own
    }

    /// The window that opens by itself for the new layout `current`.
    pub fn greeting(drawing: Drawing, current: &str) -> Self {
        Self { greets: true, ..Self::new(drawing, None, current) }
    }

    /// Takes in the drawing of now when the page or the viewports of the sheet
    /// changed while the window was open, and tells whether they did.
    pub fn is_outdated(&mut self, now: Drawing) -> bool {
        let Some(name) = &self.layout else { return false };
        let sheet = |own: &Drawing| {
            let page = own.layouts.iter().find(|(own, _)| own == name).map(|(_, page)| *page);
            let present = own.present.get(name).copied();
            (page, present, own.fresh.contains(name), own.inch_pages.contains(name))
        };
        if sheet(&self.drawing) == sheet(&now) {
            return false;
        }
        self.drawing = now;
        self.keep_title_block();
        self.error = Some(t!("The sheet has changed. Look at it again.").into_owned());
        true
    }

    /// A sheet that has a title block does not go without one: to take it away
    /// is not the work of this window.
    fn keep_title_block(&mut self) {
        if let (Some(Choice::None), Some(sheet)) = (&self.choice, self.present()) {
            let own = self.drawing.block(&sheet.block);
            self.choice = own.map(|own| Choice::Drawing(own.name.clone()));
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
                self.keep_title_block();
            }
            M::Name(name) => self.name = name,
            M::Page(page) => self.page = page,
            M::Fit(fit) => self.fit = fit,
            M::Arrange(own) => self.arrange = Some(own),
            M::Template(n, own) => self.views[n].0 = own,
            // That of the template is no choice of the user.
            M::Scale(n, _) if self.template_scale(n).is_some() => {}
            M::Scale(n, own) => self.views[n].1 = own,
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
            M::Auto(on) => self.drawing.open_for_new = on,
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
            (Some(_), None) => self.layout.is_some(),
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

    /// The page of the sheet without a title block, and whether it is in
    /// inches.
    fn bare(&self) -> ((f64, f64), bool) {
        let own = self.layout.as_ref().filter(|name| !self.drawing.fresh.contains(*name));
        own.and_then(|name| {
            let (_, page) = self.drawing.layouts.iter().find(|(own, _)| own == name)?;
            Some(((*page)?, self.drawing.inch_pages.contains(name)))
        })
        .unwrap_or((bare_page(self.drawing.inches), self.drawing.inches))
    }

    /// The space for the viewports, all as left, bottom, right and top in
    /// millimetres from the corner of the paper.
    fn free(&self) -> Option<[f64; 4]> {
        if self.choice == Some(Choice::None) {
            let (size, inches) = self.bare();
            return Some(bare_free(size, inches));
        }
        Some(self.parts()?.free_mm(self.design()?))
    }

    /// The arrangement of the viewports; none when the layout has viewports of
    /// the user, which stay.
    fn arrangement(&self) -> Option<Arrangement> {
        let first = match self.layout.as_ref().map(|name| self.drawing.present.get(name)) {
            Some(Some(Present::Kept)) => return None,
            // The user can have it so on purpose.
            Some(None | Some(Present::Nothing)) => Arrangement::None,
            None | Some(Some(Present::Unopened | Present::First(_))) => Arrangement::One,
        };
        Some(self.arrange.unwrap_or(first))
    }

    /// The scale that the template of viewport `n` gives it.
    fn template_scale(&self, n: usize) -> Option<&String> {
        let name = self.views[n].0.as_ref()?;
        self.drawing.templates.iter().find(|own| own.name == *name)?.scale.as_ref()
    }

    /// The scales to choose from for viewport `n`.
    fn scale_options(&self, n: usize) -> Vec<(Option<String>, String)> {
        let own = |name: &String| (Some(name.clone()), name.clone());
        match self.template_scale(n) {
            Some(name) => vec![own(name)],
            None => once((None, t!("Automatic").into_owned()))
                .chain(self.drawing.scales.iter().map(own))
                .collect(),
        }
    }

    /// The viewports to make; none when those of the layout stay.
    fn view_requests(&self) -> Result<Option<Vec<ViewRequest>>, String> {
        let (Some(arrangement), Some(free)) = (self.arrangement(), self.free()) else {
            return Ok(None);
        };
        let frames = arrangement.frames(free).ok_or_else(|| {
            t!("The viewports would be too small. Choose fewer of them.").into_owned()
        })?;
        let views = frames.into_iter().enumerate().map(|(n, frame)| {
            let (template, scale) = self.views[n].clone();
            let scale = scale.filter(|_| self.template_scale(n).is_none());
            ViewRequest { frame, template, scale }
        });
        Ok(Some(views.collect()))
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
            (Some(Choice::None), _) => None,
            (Some(Choice::Drawing(name)), _) => Some(Origin::Drawing(name.clone())),
            (Some(Choice::Library(_)), None) => {
                return Err(t!("Choose a title block.").into_owned());
            }
            (Some(Choice::Library(_)), Some(loaded)) => {
                let name = loaded.name.clone();
                let ours = self.drawing.block(&name).is_some();
                Some(match (self.clashes(), self.clash) {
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
                })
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
        let views = self.view_requests()?;
        // The layout has no viewport of the program that could go.
        let none = views.as_ref().is_none_or(|own| {
            let present = self.layout.as_ref().and_then(|own| self.drawing.present.get(own));
            own.is_empty() && !matches!(present, Some(Present::First(_)))
        });
        if from.is_none() && !new && none {
            return Err(t!("Choose a title block or an arrangement of viewports.").into_owned());
        }
        let (shared, own) = self.rows();
        Ok(PlaceRequest {
            from,
            layout: name,
            new,
            page: self.page && self.other_page(),
            fit: self.fit,
            views,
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
        if self.present().is_none() {
            blocks.insert(0, (Choice::None, t!("None").into_owned()));
        }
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
        let arrangement = self.arrangement();
        if let Some(own) = &arrangement {
            let options = Arrangement::ALL.iter().map(|own| (*own, own.label())).collect();
            let label = t!("Viewports");
            top.push(form.choice("arrange", &label, options, Some(own), Msg::Arrange));
        }
        let mut controls = Vec::new();
        if clashes {
            controls.push(danger(t!("The drawing has a different block with this name.")));
        }
        controls.push(group("place", None, top));
        controls.extend(self.view_controls(form, arrangement.map_or(0, Arrangement::count)));
        if self.present().is_some() {
            controls.push(note(t!(
                "It takes the place of the title block on this sheet. Values with the same name stay."
            )));
        }
        if self.layout.is_some() && self.other_page() {
            let label = t!("Give the sheet the paper size of the title block");
            controls.push(form.check("page", &label, self.page, Some(Msg::Page)));
        }
        let room = if arrangement.is_some() { Room::Enough } else { self.room() };
        match room {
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

    /// The template and the scale of the first `count` viewports.
    fn view_controls(&self, form: &mut Form<Msg>, count: usize) -> Vec<DialogControl> {
        let mut groups = Vec::new();
        if count == 0 {
            return groups;
        }
        let label = |n: usize| tf!("View {}", n + 1);
        if !self.drawing.templates.is_empty() {
            let own = (0..count).map(|n| {
                let names = self.drawing.templates.iter();
                let names = names.map(|own| (Some(own.name.clone()), own.name.clone()));
                let options = once((None, t!("None").into_owned())).chain(names).collect();
                let send = move |own| Msg::Template(n, own);
                let id = format!("template_{}", n + 1);
                form.choice(&id, &label(n), options, Some(&self.views[n].0), send)
            });
            let own = own.collect();
            groups.push(group("templates", Some(t!("View template").into_owned()), own));
        }
        let own = (0..count).map(|n| {
            let locked = self.template_scale(n).cloned();
            let picked = locked.or_else(|| self.views[n].1.clone());
            let send = move |own| Msg::Scale(n, own);
            let id = format!("scale_{}", n + 1);
            form.choice(&id, &label(n), self.scale_options(n), Some(&picked), send)
        });
        let own = own.collect();
        groups.push(group("scales", Some(t!("Scale").into_owned()), own));
        groups
    }

    pub fn form(&self) -> Form<Msg> {
        const PICTURE: (f32, f32) = (440.0, 420.0);
        let accept = if self.layout.is_none() { t!("Create") } else { t!("Set up") };
        // The layout stays as it is.
        let close = if self.greets { t!("Skip") } else { t!("Cancel") };
        let mut form = Form::new(&t!("Set up a sheet"), &accept, &close, 900.0);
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
        let frames = self.arrangement().zip(self.free());
        let frames = frames.and_then(|(own, free)| own.frames(free)).unwrap_or_default();
        let bare = || match self.choice {
            Some(Choice::None) => preview::page(self.bare().0, &frames, PICTURE),
            _ => Vec::new(),
        };
        let items = self.design().map_or_else(bare, |design| {
            let own = Preview {
                design,
                has_logo: true,
                selected: None,
                problem: None,
                target: None,
                near: false,
                values: Some(self.shown_values()),
                frames: frames.clone(),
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
        let label = t!("Open this window for each new layout");
        let auto = form.check("auto", &label, self.drawing.open_for_new, Some(Msg::Auto));
        form.push(auto);
        let problem = self.error.clone().or(self.request().err());
        form.push(line("problem", problem.unwrap_or_default()));
        form
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::{Present, Template};
    use crate::paper::{catalog, Orientation};
    use crate::title_block::{Sheet, Style};

    fn block(name: &str, sheet: Sheet) -> Block {
        let design = Design::start("a".into(), sheet, Style::BottomStrip);
        Block { name: name.into(), design, logo: None, by_hand: false }
    }

    fn a_block() -> Block {
        block("Company", Sheet::new(&catalog()[0], Orientation::Landscape))
    }

    fn templates() -> Vec<Template> {
        let own = |name: &str, scale: Option<&str>| Template {
            name: name.into(),
            scale: scale.map(str::to_string),
        };
        vec![own("T1", None), own("Floor plan", Some("1:100"))]
    }

    fn drawing(blocks: Vec<Block>) -> Drawing {
        Drawing {
            blocks,
            templates: templates(),
            scales: vec!["1:100".into(), "1:50".into()],
            ..Drawing::default()
        }
    }

    #[test]
    fn the_window_starts_on_none_without_title_blocks() {
        assert_eq!(State::new(drawing(vec![]), None, "").choice, Some(Choice::None));
        let own = State::new(drawing(vec![a_block()]), None, "");
        assert_eq!(own.choice, Some(Choice::Drawing("Company".into())));
    }

    #[test]
    fn a_template_with_a_scale_locks_the_scale() {
        let mut own = State::new(drawing(vec![a_block()]), None, "");
        own.edit(Msg::Scale(0, Some("1:50".into())));
        own.edit(Msg::Template(0, Some("Floor plan".into())));
        assert_eq!(own.scale_options(0), [(Some("1:100".to_string()), "1:100".to_string())]);
        // A click on the only row is no choice for later.
        own.edit(Msg::Scale(0, Some("1:100".into())));
        let view = own.request().unwrap().views.unwrap().remove(0);
        assert_eq!((view.template.as_deref(), view.scale), (Some("Floor plan"), None));
        own.edit(Msg::Template(0, Some("T1".into())));
        assert_eq!(own.scale_options(0).len(), 3);
        assert_eq!(own.request().unwrap().views.unwrap()[0].scale.as_deref(), Some("1:50"));
    }

    #[test]
    fn choices_of_a_view_come_back_with_the_arrangement() {
        let mut own = State::new(drawing(vec![a_block()]), None, "");
        own.edit(Msg::Arrange(Arrangement::Four));
        own.edit(Msg::Scale(3, Some("1:50".into())));
        own.edit(Msg::Arrange(Arrangement::One));
        assert_eq!(own.request().unwrap().views.unwrap().len(), 1);
        own.edit(Msg::Arrange(Arrangement::Four));
        assert_eq!(own.request().unwrap().views.unwrap()[3].scale.as_deref(), Some("1:50"));
    }

    #[test]
    fn too_many_views_are_refused() {
        let mut own = State::new(drawing(vec![]), None, "");
        own.drawing.layouts = vec![("Small".into(), Some((80.0, 60.0)))];
        own.drawing.present.insert("Small".into(), Present::Nothing);
        own.edit(Msg::Layout(Some("Small".into())));
        assert_eq!(own.arrangement(), Some(Arrangement::None));
        assert!(own.request().is_err(), "there is nothing to do");
        own.edit(Msg::Arrange(Arrangement::One));
        assert_eq!(own.request().unwrap().views.unwrap()[0].frame, [14.0, 14.0, 66.0, 46.0]);
        own.edit(Msg::Arrange(Arrangement::Four));
        assert!(own.request().unwrap_err().contains("too small"));
    }

    #[test]
    fn the_margin_without_a_title_block_goes_by_the_page() {
        let mut own = State::new(drawing(vec![]), None, "");
        assert_eq!(own.free(), Some([10.0, 10.0, 287.0, 200.0]));
        own.drawing.inches = true;
        assert!((own.free().unwrap()[2] - 266.7).abs() < 1e-9);
        // A layout in use has a page of its own.
        own.drawing.layouts = vec![("A3".into(), Some((420.0, 297.0)))];
        own.drawing.present.insert("A3".into(), Present::Nothing);
        own.edit(Msg::Layout(Some("A3".into())));
        assert_eq!(own.free(), Some([10.0, 10.0, 410.0, 287.0]));
        own.drawing.inch_pages.insert("A3".into());
        assert!((own.free().unwrap()[0] - 12.7).abs() < 1e-9);
        own.drawing.fresh.insert("A3".into());
        assert!((own.free().unwrap()[2] - 266.7).abs() < 1e-9, "it gets the page of a new one");
    }

    #[test]
    fn the_buttons_say_what_they_do() {
        let labels = |own: &State| {
            let def = own.form().def;
            (def.submit_label, def.cancel_label)
        };
        let mut all = drawing(vec![a_block()]);
        all.layouts = vec![("A".into(), Some((297.0, 210.0)))];
        let mut own = State::new(all.clone(), None, "");
        assert_eq!(labels(&own), ("Create".into(), "Cancel".into()));
        own.edit(Msg::Layout(Some("A".into())));
        assert_eq!(labels(&own), ("Set up".into(), "Cancel".into()));
        let own = State::greeting(all, "A");
        assert_eq!(labels(&own), ("Set up".into(), "Skip".into()));
    }
}
