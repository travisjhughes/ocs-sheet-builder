//! A dialog of the program whose controls carry the messages they send, so
//! that a window says what it shows and never how that changes.

use std::collections::HashMap;
use std::path::PathBuf;

use ocs_plugin_api::dialog::{
    list_row_id, ButtonStyle, ControlWidth, DialogActionResponse, DialogControl as C, DialogDef,
    DialogEvent, DialogRow, DialogValue as V, PointerUse, SketchItem, TableColumnKind, TextStyle,
};

/// The button that the program draws at the bottom.
const ACCEPT: &str = "accept";

type Send<T, M> = Box<dyn Fn(T) -> M + std::marker::Send>;
type Cell = (usize, usize, String);

enum Bind<M> {
    Button(M),
    Text(Send<String, M>),
    Check(Send<bool, M>),
    Choice(Vec<M>),
    Rows(Send<Vec<usize>, M>),
    /// The path, and whether it was picked and not typed.
    Path(Send<(PathBuf, bool), M>),
    Table(Send<Cell, M>),
    /// The action and the points of it.
    Pointer(Send<(String, Vec<[f32; 2]>), M>),
}

pub struct Form<M> {
    pub def: DialogDef,
    binds: HashMap<String, Bind<M>>,
}

impl<M: Clone + std::marker::Send + 'static> Form<M> {
    /// A window with `accept` on its main button and `close` on the other.
    pub fn new(title: &str, accept: &str, close: &str, width: f32) -> Self {
        let mut def = DialogDef::new(title);
        def.submit_label = accept.to_string();
        def.cancel_label = close.to_string();
        def.width = Some(width);
        def.validate_on_submit = true;
        Self { def, binds: HashMap::new() }
    }

    pub fn push(&mut self, control: C) {
        self.def.rows.push(DialogRow::single(control));
    }

    /// What the main button sends.
    pub fn accept(&mut self, message: M) {
        self.binds.insert(ACCEPT.to_string(), Bind::Button(message));
    }

    /// A button; without a message it is grey.
    pub fn button(&mut self, id: &str, label: &str, message: Option<M>) -> C {
        self.styled(id, label, false, message)
    }

    /// One of the pages of a window.
    pub fn page(&mut self, id: &str, label: &str, on: bool, message: M) -> C {
        self.styled(id, label, on, Some(message))
    }

    fn styled(&mut self, id: &str, label: &str, on: bool, message: Option<M>) -> C {
        match message {
            Some(message) => {
                self.binds.insert(id.to_string(), Bind::Button(message));
            }
            None => self.def.disabled.push(id.to_string()),
        }
        C::StyledButton {
            id: id.to_string(),
            label: label.to_string(),
            style: if on { ButtonStyle::Primary } else { ButtonStyle::Normal },
            action: None,
            align_h: None,
            width: None,
        }
    }

    pub fn text(
        &mut self,
        id: &str,
        label: &str,
        value: &str,
        send: impl Fn(String) -> M + std::marker::Send + 'static,
    ) -> C {
        self.binds.insert(id.to_string(), Bind::Text(Box::new(send)));
        C::Text { id: id.to_string(), label: label.to_string(), default: value.to_string() }
    }

    pub fn area(
        &mut self,
        id: &str,
        label: &str,
        value: &str,
        send: impl Fn(String) -> M + std::marker::Send + 'static,
    ) -> C {
        self.binds.insert(id.to_string(), Bind::Text(Box::new(send)));
        C::TextArea {
            id: id.to_string(),
            label: label.to_string(),
            default: value.to_string(),
            lines: 3,
        }
    }

    pub fn check(
        &mut self,
        id: &str,
        label: &str,
        on: bool,
        send: Option<impl Fn(bool) -> M + std::marker::Send + 'static>,
    ) -> C {
        match send {
            Some(send) => {
                self.binds.insert(id.to_string(), Bind::Check(Box::new(send)));
            }
            None => self.def.disabled.push(id.to_string()),
        }
        C::Checkbox { id: id.to_string(), label: label.to_string(), default: on }
    }

    /// The sketch `id` tells of clicks and drags.
    pub fn pointer(
        &mut self,
        id: &str,
        send: impl Fn((String, Vec<[f32; 2]>)) -> M + std::marker::Send + 'static,
    ) {
        self.binds.insert(id.to_string(), Bind::Pointer(Box::new(send)));
        self.def.pointer.insert(id.to_string(), PointerUse::Live);
    }

    /// A list to choose one of `options` from. None is shown as chosen when
    /// `picked` is not one of them.
    pub fn choice<T: PartialEq>(
        &mut self,
        id: &str,
        label: &str,
        options: Vec<(T, String)>,
        picked: Option<&T>,
        send: impl Fn(T) -> M,
    ) -> C {
        let at = options.iter().position(|(own, _)| Some(own) == picked);
        // The program shows nothing for a row that is not there.
        let default_index = at.unwrap_or(options.len());
        let (messages, options) = options.into_iter().map(|(own, name)| (send(own), name)).unzip();
        self.binds.insert(id.to_string(), Bind::Choice(messages));
        C::Choice { id: id.to_string(), label: label.to_string(), options, default_index }
    }

    /// A list with a mark for each row; `rows` are its name, whether it has
    /// the mark and whether it can have one.
    pub fn marks(
        &mut self,
        id: &str,
        label: &str,
        rows: Vec<(String, bool, bool)>,
        send: impl Fn(Vec<usize>) -> M + std::marker::Send + 'static,
    ) -> C {
        self.binds.insert(id.to_string(), Bind::Rows(Box::new(send)));
        for (n, (.., can)) in rows.iter().enumerate() {
            if !can {
                self.def.disabled.push(list_row_id(id, n));
            }
        }
        let on = rows.iter().enumerate().filter(|(_, own)| own.1).map(|(n, _)| n);
        C::ListBox {
            id: id.to_string(),
            label: label.to_string(),
            default_selected: on.collect(),
            options: rows.into_iter().map(|(name, ..)| name).collect(),
            multi_select: true,
            height: Some(180.0),
        }
    }

    pub fn file(
        &mut self,
        id: &str,
        label: &str,
        (kind, extensions): (&str, &[&str]),
        send: impl Fn((PathBuf, bool)) -> M + std::marker::Send + 'static,
    ) -> C {
        self.binds.insert(id.to_string(), Bind::Path(Box::new(send)));
        C::FilePicker {
            id: id.to_string(),
            label: label.to_string(),
            default_path: String::new(),
            filter_name: kind.to_string(),
            extensions: extensions.iter().map(|own| own.to_string()).collect(),
            save: false,
        }
    }

    pub fn folder(
        &mut self,
        id: &str,
        label: &str,
        path: &str,
        send: impl Fn((PathBuf, bool)) -> M + std::marker::Send + 'static,
    ) -> C {
        self.binds.insert(id.to_string(), Bind::Path(Box::new(send)));
        C::FolderPicker {
            id: id.to_string(),
            label: label.to_string(),
            default_path: path.to_string(),
        }
    }

    /// A table; `columns` are the headings and whether a person types there.
    pub fn table(
        &mut self,
        id: &str,
        label: &str,
        columns: Vec<(String, bool)>,
        rows: Vec<Vec<String>>,
        send: impl Fn(Cell) -> M + std::marker::Send + 'static,
    ) -> C {
        self.binds.insert(id.to_string(), Bind::Table(Box::new(send)));
        let kind = |typed: &bool| match typed {
            true => TableColumnKind::Text,
            false => TableColumnKind::ReadOnly,
        };
        C::TypedTable {
            id: id.to_string(),
            label: Some(label.to_string()),
            columns: columns.iter().map(|(_, typed)| kind(typed)).collect(),
            headers: columns.into_iter().map(|(name, _)| name).collect(),
            rows,
            allow_add: false,
            allow_delete: false,
        }
    }

    /// The messages of `event`, those of the tables first: the program tells
    /// of a typed cell only with the next event.
    pub fn messages(&self, event: &DialogEvent) -> Vec<M> {
        let mut messages = Vec::new();
        let mut on_screen = HashMap::new();
        flat(&event.current_values, &mut on_screen);
        walk(&self.def, &mut |own| {
            let C::TypedTable { id, rows, .. } = own else { return };
            let (Some(Bind::Table(send)), Some(V::Table(now))) =
                (self.binds.get(id), on_screen.get(id))
            else {
                return;
            };
            for (r, (old, new)) in rows.iter().zip(now).enumerate() {
                for (c, (old, new)) in old.iter().zip(new).enumerate() {
                    if old != new {
                        messages.push(send((r, c, new.clone())));
                    }
                }
            }
        });
        let value = event.value.as_ref();
        messages.extend(match (self.binds.get(&event.control_id), value) {
            (Some(Bind::Button(message)), _) => Some(message.clone()),
            (Some(Bind::Text(send)), Some(V::Text(text))) => Some(send(text.clone())),
            (Some(Bind::Check(send)), Some(V::Bool(on))) => Some(send(*on)),
            (Some(Bind::Choice(all)), Some(V::Choice { index, .. })) => all.get(*index).cloned(),
            (Some(Bind::Rows(send)), Some(V::MultiChoice { indices, .. })) => {
                Some(send(indices.clone()))
            }
            (Some(Bind::Path(send)), Some(V::FilePath(path))) => {
                Some(send((PathBuf::from(path), event.action == "pick")))
            }
            (Some(Bind::Pointer(send)), Some(V::PreviewPoints(points))) => {
                Some(send((event.action.clone(), points.clone())))
            }
            _ => None,
        });
        messages
    }

    /// What makes the program show `self` after `old`. With the same controls
    /// only their values go, so that the one in use keeps its place.
    pub fn answer(&self, old: &Self, event: &DialogEvent) -> DialogActionResponse {
        if skeleton(&self.def) != skeleton(&old.def) {
            return DialogActionResponse::ReplaceDialog(Box::new(self.def.clone()));
        }
        let mut before = values(&old.def);
        // What is typed is on the screen, whatever the window made of it.
        flat(&event.current_values, &mut before);
        let mut changed: HashMap<String, V> = values(&self.def)
            .into_iter()
            .filter(|(id, value)| before.get(id) != Some(value))
            .collect();
        for (list, on) in [(&self.def.disabled, false), (&old.def.disabled, true)] {
            for id in list {
                if self.def.disabled.contains(id) != old.def.disabled.contains(id) {
                    changed.insert(format!("{id}:enabled"), V::Enabled(on));
                }
            }
        }
        DialogActionResponse::UpdateValues(changed)
    }
}

/// The program gives the values of a framed group inside that of the group.
fn flat(values: &HashMap<String, V>, all: &mut HashMap<String, V>) {
    for (id, value) in values {
        match value {
            V::Fields(own) => flat(own, all),
            other => {
                all.insert(id.clone(), other.clone());
            }
        }
    }
}

fn inner(control: &C) -> Option<&Vec<C>> {
    match control {
        C::Row { controls, .. }
        | C::Column { controls, .. }
        | C::Fields { controls, .. }
        | C::Sized { controls, .. } => Some(controls),
        _ => None,
    }
}

fn walk<'a>(def: &'a DialogDef, see: &mut dyn FnMut(&'a C)) {
    fn each<'a>(controls: &'a [C], see: &mut dyn FnMut(&'a C)) {
        for control in controls {
            see(control);
            each(inner(control).map_or(&[], Vec::as_slice), see);
        }
    }
    def.rows.iter().for_each(|row| each(&row.controls, see));
}

/// The values the controls of `def` start with, as the program reports them.
fn values(def: &DialogDef) -> HashMap<String, V> {
    let mut all = HashMap::new();
    walk(def, &mut |control| {
        let (id, value) = match control {
            C::Text { id, default, .. } | C::TextArea { id, default, .. } => {
                (id, V::Text(default.clone()))
            }
            C::Label { id, text, .. } => (id, V::Text(text.clone())),
            C::Checkbox { id, default, .. } => (id, V::Bool(*default)),
            C::Choice { id, options, default_index, .. } => {
                let text = options.get(*default_index).cloned().unwrap_or_default();
                (id, V::Choice { index: *default_index, text })
            }
            C::ListBox { id, options, default_selected, .. } => {
                let texts = default_selected.iter().filter_map(|n| options.get(*n).cloned());
                (id, V::MultiChoice { indices: default_selected.clone(), texts: texts.collect() })
            }
            C::FilePicker { id, default_path, .. } | C::FolderPicker { id, default_path, .. } => {
                (id, V::FilePath(default_path.clone()))
            }
            C::TypedTable { id, rows, .. } => (id, V::Table(rows.clone())),
            C::Sketch { id, items, .. } => (id, V::Sketch(items.clone())),
            _ => return,
        };
        all.insert(id.clone(), value);
    });
    all
}

/// `def` without what [`values`] tells of it.
fn skeleton(def: &DialogDef) -> DialogDef {
    fn clear(control: &mut C) {
        match control {
            C::Row { controls, .. }
            | C::Column { controls, .. }
            | C::Fields { controls, .. }
            | C::Sized { controls, .. } => controls.iter_mut().for_each(clear),
            C::Text { default: text, .. }
            | C::TextArea { default: text, .. }
            | C::Label { text, .. }
            | C::FilePicker { default_path: text, .. }
            | C::FolderPicker { default_path: text, .. } => text.clear(),
            C::Checkbox { default, .. } => *default = false,
            C::Choice { default_index, .. } => *default_index = 0,
            C::ListBox { default_selected, .. } => default_selected.clear(),
            C::TypedTable { rows, .. } => rows.iter_mut().flatten().for_each(String::clear),
            C::Sketch { items, .. } => items.clear(),
            _ => {}
        }
    }
    let mut own = def.clone();
    own.disabled.clear();
    own.rows.iter_mut().flat_map(|row| &mut row.controls).for_each(clear);
    own
}

pub fn sketch(id: &str, (width, height): (f32, f32), items: Vec<SketchItem>) -> C {
    C::Sketch { id: id.to_string(), width, height, items }
}

pub fn words(text: impl Into<String>, style: TextStyle) -> C {
    C::StyledText { text: text.into(), style, align_h: None }
}

pub fn note(text: impl Into<String>) -> C {
    words(text, TextStyle::Muted)
}

pub fn danger(text: impl Into<String>) -> C {
    words(text, TextStyle::Danger)
}

/// A line whose words change while the window is open.
pub fn line(id: &str, text: impl Into<String>) -> C {
    C::Label { id: id.to_string(), text: text.into(), align_h: None }
}

pub fn row(controls: Vec<C>) -> C {
    C::Row { controls, align_h: None, align_v: None }
}

/// Groups of controls side by side, each with the same width.
pub fn columns(groups: Vec<Vec<C>>) -> C {
    let wide = |controls| C::Sized { controls, width: ControlWidth::Fill(1) };
    C::Row {
        controls: groups.into_iter().map(wide).collect(),
        align_h: None,
        align_v: Some(ocs_plugin_api::dialog::VerticalAlign::Top),
    }
}

/// Controls with their labels beside them, in a frame.
pub fn group(id: &str, title: Option<String>, controls: Vec<C>) -> C {
    C::Fields { id: id.to_string(), title, controls, collapsed: false }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// An event as the program sends it, with the values on the screen.
    pub fn event(def: &DialogDef, id: &str, action: &str, value: Option<V>) -> DialogEvent {
        let mut current_values = values(def);
        current_values.retain(|_, own| !matches!(own, V::Sketch(_)));
        if let Some(value) = &value {
            current_values.insert(id.to_string(), value.clone());
        }
        DialogEvent { control_id: id.into(), action: action.into(), value, current_values }
    }

    #[derive(Clone, Debug, PartialEq)]
    enum Msg {
        Name(String),
        Pick(u8),
        Cell(usize, usize, String),
        Go,
    }

    fn form(name: &str, picked: u8, go: bool, more: bool) -> Form<Msg> {
        let mut form = Form::new("T", "OK", "Cancel", 400.0);
        let name = form.text("name", "Name", name, Msg::Name);
        let options = vec![(1, "one".to_string()), (2, "two".to_string())];
        let pick = form.choice("pick", "Pick", options, Some(&picked), Msg::Pick);
        let cells = vec![vec!["A".to_string(), "x".to_string()]];
        let heads = vec![("S".to_string(), false), ("V".to_string(), true)];
        let table = form.table("table", "T", heads, cells, |(r, c, v)| Msg::Cell(r, c, v));
        let button = form.button("go", "Go", go.then_some(Msg::Go));
        form.push(columns(vec![vec![name], vec![pick]]));
        form.push(table);
        form.push(button);
        if more {
            form.push(note("more"));
        }
        form
    }

    #[test]
    fn a_control_sends_its_message() {
        let form = form("a", 1, true, false);
        let send = |id: &str, value| form.messages(&event(&form.def, id, "change", value));
        assert_eq!(send("name", Some(V::Text("b".into()))), [Msg::Name("b".into())]);
        let second = V::Choice { index: 1, text: "two".into() };
        assert_eq!(send("pick", Some(second)), [Msg::Pick(2)]);
        assert_eq!(send("go", None), [Msg::Go]);
        assert_eq!(send("other", None), []);
    }

    #[test]
    fn a_typed_cell_comes_before_the_button() {
        let form = form("a", 1, true, false);
        let mut press = event(&form.def, "go", "click", None);
        let cells = vec![vec!["A".to_string(), "y".to_string()]];
        press.current_values.insert("table".into(), V::Table(cells));
        assert_eq!(form.messages(&press), [Msg::Cell(0, 1, "y".into()), Msg::Go]);
    }

    #[test]
    fn only_other_controls_make_another_dialog() {
        let old = form("a", 1, false, false);
        let typed = event(&old.def, "name", "change", Some(V::Text("b".into())));
        // What the user typed is not sent back, so the caret stays.
        match form("b", 2, true, false).answer(&old, &typed) {
            DialogActionResponse::UpdateValues(own) => {
                assert_eq!(own.len(), 2, "{own:?}");
                assert_eq!(own["pick"], V::Choice { index: 1, text: "two".into() });
                assert_eq!(own["go:enabled"], V::Enabled(true));
            }
            other => panic!("{other:?}"),
        }
        let other = form("b", 1, false, true).answer(&old, &typed);
        assert!(matches!(other, DialogActionResponse::ReplaceDialog(_)));
    }
}
