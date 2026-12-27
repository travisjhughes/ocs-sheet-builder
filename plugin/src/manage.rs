//! The window that keeps the title blocks of the drawing up to date
//! (TITLEBLOCKMANAGE): shared values, the values of each sheet, revisions and
//! the scale each sheet shows.

use std::collections::{BTreeMap, BTreeSet};

use ocs_plugin_api::dialog::DialogControl;

use crate::document::Handle;
use crate::drawing::{Drawing, TitleSheet};
use crate::form::{columns, danger, group, line, note, row, sketch, Form};
use crate::title_block::block::{same, same_block};
use crate::title_block::change::revisions_full;
use crate::title_block::layout::Layout;
use crate::title_block::Source;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Shared,
    Sheets,
    Revisions,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Page(Page),
    Shared(String, String),
    Value(Handle, String, String),
    Revision(usize, String),
    /// The sheets that get the revision.
    Pick(BTreeSet<Handle>),
    /// Writes the shared values and those of the sheets.
    Save,
    AddRevision,
    /// Makes the sheets show the scale of their viewports.
    CorrectScales,
    /// Opens the wizard for this block.
    Edit(String),
}

/// Shared values and values of sheets to write.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValuesRequest {
    pub shared: Vec<(String, String)>,
    pub sheets: Vec<(Handle, Vec<(String, String)>)>,
}

pub struct State {
    drawing: Drawing,
    parts: BTreeMap<String, Layout>,
    page: Page,
    shared: BTreeMap<String, String>,
    values: BTreeMap<(Handle, String), String>,
    pub revision: [String; 4],
    pub picked: BTreeSet<Handle>,
    /// What the last action did, or why it did nothing.
    pub notice: Option<Result<String, String>>,
}

impl State {
    pub fn new(drawing: Drawing) -> Self {
        let mut state = Self {
            parts: BTreeMap::new(),
            page: Page::Shared,
            shared: BTreeMap::new(),
            values: BTreeMap::new(),
            revision: Default::default(),
            picked: drawing.sheets.iter().map(|sheet| sheet.insert).collect(),
            notice: None,
            drawing: Drawing::default(),
        };
        state.set_drawing(drawing);
        state
    }

    /// Takes the drawing as it is after a change. What was typed is in it.
    pub fn set_drawing(&mut self, drawing: Drawing) {
        self.parts = drawing
            .blocks
            .iter()
            .filter_map(|block| Some((block.name.to_uppercase(), drawing.parts(&block.name)?)))
            .collect();
        self.drawing = drawing;
    }

    /// Forgets what was typed, once it is written.
    pub fn saved(&mut self) {
        self.shared.clear();
        self.values.clear();
    }

    pub fn sheets(&self) -> &[TitleSheet] {
        &self.drawing.sheets
    }

    fn parts(&self, sheet: &TitleSheet) -> Option<&Layout> {
        self.parts.get(&sheet.block.to_uppercase())
    }

    pub fn edit(&mut self, message: Msg) {
        use Msg as M;
        self.notice = None;
        match message {
            M::Page(page) => self.page = page,
            M::Shared(property, value) => {
                self.shared.insert(property, value);
            }
            M::Value(insert, tag, value) => {
                self.values.insert((insert, tag), value);
            }
            M::Revision(column, value) => {
                if let Some(own) = self.revision.get_mut(column) {
                    *own = value;
                }
            }
            M::Pick(picked) => self.picked = picked,
            M::Save | M::AddRevision | M::CorrectScales | M::Edit(_) => {}
        }
    }

    /// The shared values by property: what to ask for and the value.
    pub fn shared(&self) -> Vec<(String, String, String)> {
        let mut rows: Vec<(String, String, String)> = Vec::new();
        for value in self.parts.values().flat_map(|parts| &parts.values) {
            let Source::Shared(property) = &value.source else {
                continue;
            };
            if rows.iter().any(|(own, ..)| same(own, property)) {
                continue;
            }
            let typed = self.shared.get(property).cloned();
            let now = typed.unwrap_or_else(|| self.drawing.property(property).to_string());
            rows.push((property.clone(), value.prompt.clone(), now));
        }
        rows
    }

    /// The columns of the table of block `name`: the tag and what it asks for.
    fn columns(&self, name: &str) -> Vec<(String, String)> {
        let mut columns: Vec<(String, String)> = Vec::new();
        for value in self.parts.get(&name.to_uppercase()).iter().flat_map(|own| &own.values) {
            let tag = value.tag.to_uppercase();
            let typed = value.source.is_typed() && !value.revision;
            if typed && !columns.iter().any(|(own, _)| *own == tag) {
                columns.push((tag, value.prompt.clone()));
            }
        }
        columns
    }

    fn value(&self, sheet: &TitleSheet, tag: &str) -> Option<String> {
        let parts = self.parts(sheet)?;
        let typed = parts
            .values
            .iter()
            .any(|value| value.source.is_typed() && value.tag.eq_ignore_ascii_case(tag));
        typed.then(|| {
            let own = self.values.get(&(sheet.insert, tag.to_string()));
            own.or_else(|| sheet.values.get(tag))
                .cloned()
                .unwrap_or_default()
        })
    }

    /// What was typed and is not in the drawing.
    pub fn values_request(&self) -> ValuesRequest {
        let mut sheets: BTreeMap<Handle, Vec<(String, String)>> = BTreeMap::new();
        for ((insert, tag), value) in &self.values {
            let sheet = self.drawing.sheets.iter().find(|own| own.insert == *insert);
            if sheet.is_some_and(|sheet| sheet.values.get(tag) != Some(value)) {
                let own = sheets.entry(*insert).or_default();
                own.push((tag.clone(), value.clone()));
            }
        }
        ValuesRequest {
            shared: self
                .shared
                .iter()
                .filter(|(property, value)| self.drawing.property(property) != *value)
                .map(|(property, value)| (property.clone(), value.clone()))
                .collect(),
            sheets: sheets.into_iter().collect(),
        }
    }

    /// Whether something typed is not in the drawing yet.
    pub fn unsaved(&self) -> bool {
        self.values_request() != ValuesRequest::default()
    }

    /// The sheets that show a wrong scale, with the one they show.
    pub fn wrong_scales(&self) -> Vec<(&TitleSheet, &str)> {
        self.drawing
            .sheets
            .iter()
            .filter_map(|sheet| Some((sheet, sheet.wrong_scale(self.parts(sheet)?)?)))
            .collect()
    }

    fn rows_of(&self, sheet: &TitleSheet) -> u8 {
        let block = self.drawing.block(&sheet.block);
        block.map_or(0, |block| block.design.revision_rows())
    }

    /// The picked sheets that have a table of revisions.
    pub fn revised(&self) -> Vec<Handle> {
        self.drawing
            .sheets
            .iter()
            .filter(|sheet| self.picked.contains(&sheet.insert) && self.rows_of(sheet) > 0)
            .map(|sheet| sheet.insert)
            .collect()
    }

    /// The picked sheets whose oldest revision goes.
    pub fn full(&self) -> Vec<&str> {
        self.drawing
            .sheets
            .iter()
            .filter(|sheet| {
                self.picked.contains(&sheet.insert)
                    && revisions_full(&sheet.values, self.rows_of(sheet))
            })
            .map(|sheet| sheet.layout.as_str())
            .collect()
    }

    fn can_revise(&self) -> bool {
        self.revision.iter().any(|text| !text.trim().is_empty()) && !self.revised().is_empty()
    }
}


impl State {
    fn shared_page(&self, form: &mut Form<Msg>) {
        form.push(note(t!("A change shows on every sheet.")));
        // The window keeps the height of its first page, which is this one, and
        // the other pages have more.
        let shared = self.shared();
        let room = 260.0 - 32.0 * shared.len() as f32;
        let mut rows = Vec::new();
        for (n, (property, prompt, value)) in shared.into_iter().enumerate() {
            rows.push(form.text(&format!("shared_{n}"), &prompt, &value, move |value| {
                Msg::Shared(property.clone(), value)
            }));
        }
        if !rows.is_empty() {
            form.push(group("shared", None, rows));
        }
        if room > 0.0 {
            form.push(sketch("room", (1.0, room), Vec::new()));
        }
    }

    /// One table for each title block, as its sheets have the same values.
    fn sheets_page(&self, form: &mut Form<Msg>) {
        let wrong = self.wrong_scales();
        for (n, block) in self.drawing.blocks.iter().enumerate() {
            let all = self.drawing.sheets.iter();
            let sheets: Vec<_> = all.filter(|own| same_block(&own.block, &block.name)).collect();
            if sheets.is_empty() {
                continue;
            }
            let columns = self.columns(&block.name);
            let mut heads = vec![(t!("Sheet").into_owned(), false)];
            heads.extend(columns.iter().map(|(_, prompt)| (prompt.clone(), true)));
            heads.push((t!("Scale").into_owned(), false));
            let rows: Vec<_> = sheets.iter().map(|sheet| {
                let mut cells = vec![sheet.layout.clone()];
                let values = columns.iter().map(|(tag, _)| self.value(sheet, tag));
                cells.extend(values.map(Option::unwrap_or_default));
                let bad = wrong.iter().find(|(own, _)| own.insert == sheet.insert);
                cells.push(match (bad, &sheet.scale) {
                    (Some((_, shown)), Some(right)) => tf!("Shows {}, is {}", shown, right),
                    (_, scale) => scale.clone().unwrap_or_default(),
                });
                cells
            }).collect();
            let inserts: Vec<Handle> = sheets.iter().map(|sheet| sheet.insert).collect();
            let tags: Vec<String> = columns.into_iter().map(|(tag, _)| tag).collect();
            let id = format!("sheets_{n}");
            let table = form.table(&id, &block.name, heads, rows, move |(r, c, value)| {
                // The first column is the name of the sheet.
                Msg::Value(inserts[r], tags[c - 1].clone(), value)
            });
            form.push(table);
        }
        if !wrong.is_empty() {
            let label = t!("Correct the scales");
            let button = form.button("scales", &label, Some(Msg::CorrectScales));
            let words = danger(tf!("Sheets with a wrong scale: {}", wrong.len()));
            form.push(row(vec![words, button]));
        }
    }

    fn revisions_page(&self, form: &mut Form<Msg>) {
        let labels = [t!("Rev"), t!("Date"), t!("Description"), t!("By")];
        let mut fields = Vec::new();
        for (n, label) in labels.into_iter().enumerate() {
            let id = format!("revision_{n}");
            let send = move |value| Msg::Revision(n, value);
            fields.push(form.text(&id, &label, &self.revision[n], send));
        }
        let sheets = self.sheets();
        let rows = sheets.iter().map(|sheet| {
            let has = self.rows_of(sheet) > 0;
            (sheet.layout.clone(), has && self.picked.contains(&sheet.insert), has)
        });
        let inserts: Vec<Handle> = sheets.iter().map(|sheet| sheet.insert).collect();
        let all: BTreeSet<Handle> = inserts.iter().copied().collect();
        let picks = form.marks("picked", &t!("Sheets"), rows.collect(), move |rows| {
            Msg::Pick(rows.into_iter().filter_map(|n| inserts.get(n).copied()).collect())
        });
        let every = form.button("all", &t!("All"), Some(Msg::Pick(all)));
        let none = form.button("none", &t!("None"), Some(Msg::Pick(BTreeSet::new())));
        let add = self.can_revise().then_some(Msg::AddRevision);
        let add = form.button("add_revision", &t!("Add the revision"), add);
        let full = self.full();
        let words = if full.is_empty() {
            String::new()
        } else {
            tf!("The table is full, so the oldest revision is removed: {}", full.join(", "))
        };
        form.push(columns(vec![
            vec![group("revision", None, fields), line("full", words), add],
            vec![row(vec![every, none]), picks],
        ]));
    }

    pub fn form(&self) -> Form<Msg> {
        let title = t!("Manage title blocks");
        let mut form = Form::new(&title, &t!("Save"), &t!("Close"), 860.0);
        form.accept(Msg::Save);
        let mut pages = Vec::new();
        for (id, page, name) in [
            ("page_shared", Page::Shared, t!("Same on every sheet")),
            ("page_sheets", Page::Sheets, t!("Sheets")),
            ("page_revisions", Page::Revisions, t!("Revisions")),
        ] {
            pages.push(form.page(id, &name, page == self.page, Msg::Page(page)));
        }
        form.push(row(pages));
        if self.sheets().is_empty() {
            form.push(note(t!("No sheet has a title block yet.")));
        } else {
            match self.page {
                Page::Shared => self.shared_page(&mut form),
                Page::Sheets => self.sheets_page(&mut form),
                Page::Revisions => self.revisions_page(&mut form),
            }
        }
        let names = self.drawing.blocks.iter().map(|own| (own.name.clone(), own.name.clone()));
        let label = t!("Change the design of");
        let change: DialogControl = form.choice("design", &label, names.collect(), None, Msg::Edit);
        form.push(group("designs", None, vec![change]));
        let notice = match &self.notice {
            Some(Ok(words)) | Some(Err(words)) => words.clone(),
            None => String::new(),
        };
        form.push(line("notice", notice));
        form
    }
}
