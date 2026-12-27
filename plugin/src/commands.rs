//! The commands: they open the windows, and carry out what these request.
//!
//! A window has no way to the drawing. It closes with a job, and the program
//! then runs [`DO`], which does the job and opens the next window. A job that
//! cannot be done opens the same window again, with the reason.

use std::sync::{Arc, Mutex, PoisonError};

use ocs_plugin_api::dialog::{DialogActionResponse, DialogDef, DialogEvent, DialogResponse};
use ocs_plugin_api::host::{CommandStep, HostApi, HostSettingValue, InteractiveCommand};

use crate::document::Handle;
use crate::drawing::Drawing;
use crate::form::Form;
use crate::manage::{self, ValuesRequest};
use crate::page::{self, Present};
use crate::place::{self, PlaceRequest};
use crate::wizard::{self, BuildRequest};
use crate::{library, settings, write};

/// Does the job of the window that closed. Not for a person.
const DO: &str = "TITLEBLOCK_DO";

pub enum Window {
    Wizard(wizard::State),
    Place(place::State),
    Manage(manage::State),
}

/// What a window wants done.
#[derive(Debug, PartialEq)]
pub enum Job {
    /// Also whether to go on to a sheet.
    Build(Box<BuildRequest>, bool),
    Place(Box<PlaceRequest>),
    Values(ValuesRequest),
    Revise(Vec<Handle>, [String; 4]),
    Scales,
    /// The wizard takes the place of the window.
    Edit(String),
}

pub struct Pending {
    tab: u64,
    /// What was selected when the window opened: the program drops it when the
    /// window closes.
    selected: Vec<Handle>,
    window: Window,
    job: Job,
}

pub type Waiting = Arc<Mutex<Option<Pending>>>;

/// A window as a dialog of the program.
trait Pane: Send + 'static {
    type Msg: Clone + Send + 'static;
    fn form(&self) -> Form<Self::Msg>;
    /// Takes in a message. One that needs the drawing gives a job.
    fn take(&mut self, message: Self::Msg) -> Option<Job>;
    fn window(self) -> Window;
}

impl Pane for wizard::State {
    type Msg = wizard::Msg;
    fn form(&self) -> Form<Self::Msg> {
        self.form()
    }
    fn take(&mut self, message: Self::Msg) -> Option<Job> {
        match message {
            wizard::Msg::Finish => {
                let request = self.request().ok()?;
                return Some(Job::Build(Box::new(request), self.wants_place()));
            }
            wizard::Msg::Folder(folder) => {
                settings::set_library(&folder);
                self.edit(wizard::Msg::Folder(folder));
            }
            other => self.edit(other),
        }
        None
    }
    fn window(self) -> Window {
        Window::Wizard(self)
    }
}

impl Pane for place::State {
    type Msg = place::Msg;
    fn form(&self) -> Form<Self::Msg> {
        self.form()
    }
    fn take(&mut self, message: Self::Msg) -> Option<Job> {
        if message == place::Msg::Apply {
            return Some(Job::Place(Box::new(self.request().ok()?)));
        }
        // At once: the window can close without a sheet.
        if let place::Msg::Auto(on) = &message {
            settings::set_opens_for_new(*on);
        }
        self.edit(message);
        None
    }
    fn window(self) -> Window {
        Window::Place(self)
    }
}

impl Pane for manage::State {
    type Msg = manage::Msg;
    fn form(&self) -> Form<Self::Msg> {
        self.form()
    }
    fn take(&mut self, message: Self::Msg) -> Option<Job> {
        use manage::Msg;
        match message {
            Msg::Save if self.unsaved() => Some(Job::Values(self.values_request())),
            Msg::AddRevision => Some(Job::Revise(self.revised(), self.revision.clone())),
            Msg::CorrectScales => Some(Job::Scales),
            Msg::Edit(_) if self.unsaved() => {
                self.notice = Some(Err(t!("Save the values first.").into_owned()));
                None
            }
            Msg::Edit(name) => Some(Job::Edit(name)),
            Msg::Save => {
                self.notice = Some(Ok(t!("The values are saved.").into_owned()));
                None
            }
            other => {
                self.edit(other);
                None
            }
        }
    }
    fn window(self) -> Window {
        Window::Manage(self)
    }
}

struct Dialog<P: Pane> {
    tab: u64,
    selected: Vec<Handle>,
    /// Goes to `waiting` with a job.
    pane: Option<P>,
    /// What is on the screen.
    form: Form<P::Msg>,
    job: Option<Job>,
    waiting: Waiting,
}

impl<P: Pane> InteractiveCommand for Dialog<P> {
    fn prompt(&self) -> String {
        self.form.def.title.clone()
    }

    fn on_point(&mut self, _: [f64; 3]) -> CommandStep {
        CommandStep::NeedPoint
    }

    fn modal_dialog(&self) -> Option<DialogDef> {
        Some(self.form.def.clone())
    }

    fn on_dialog_action(&mut self, event: DialogEvent) -> DialogActionResponse {
        let Some(pane) = &mut self.pane else { return DialogActionResponse::Close };
        for message in self.form.messages(&event) {
            if let Some(job) = pane.take(message) {
                self.job = Some(job);
                return DialogActionResponse::Submit;
            }
        }
        let form = pane.form();
        let answer = form.answer(&self.form, &event);
        self.form = form;
        answer
    }

    fn on_dialog_response(&mut self, response: DialogResponse) -> CommandStep {
        let (Some(job), DialogResponse::Submitted(_)) = (self.job.take(), response) else {
            return CommandStep::Cancel;
        };
        let Some(pane) = self.pane.take() else { return CommandStep::Cancel };
        let selected = std::mem::take(&mut self.selected);
        let pending = Pending { tab: self.tab, selected, window: pane.window(), job };
        *self.waiting.lock().unwrap_or_else(PoisonError::into_inner) = Some(pending);
        CommandStep::Dispatch(DO.to_string())
    }
}

fn open(host: &mut dyn HostApi, waiting: &Waiting, pane: impl Pane) {
    let form = pane.form();
    let (tab, selected, waiting) = (host.tab_id(), host.selection(), waiting.clone());
    let pane = Some(pane);
    host.start_interactive(Box::new(Dialog { tab, selected, pane, form, job: None, waiting }));
}

fn show(host: &mut dyn HostApi, waiting: &Waiting, window: Window) {
    match window {
        Window::Wizard(own) => open(host, waiting, own),
        Window::Place(own) => open(host, waiting, own),
        Window::Manage(own) => open(host, waiting, own),
    }
}

/// The drawing in front, with the library.
fn read(host: &dyn HostApi) -> Drawing {
    let library = settings::library();
    Drawing {
        files: library.as_deref().map_or(Vec::new(), library::files),
        library,
        open_for_new: settings::opens_for_new(),
        ..Drawing::read(host.document())
    }
}

fn say(host: &mut dyn HostApi, lines: &[String]) {
    lines.iter().for_each(|line| host.push_info(line));
}

/// The layout on the screen.
pub fn current(host: &dyn HostApi) -> String {
    match host.system_variable("CTAB") {
        Some(HostSettingValue::Text(own)) => own,
        _ => String::new(),
    }
}

fn place_window(host: &dyn HostApi, block: Option<&str>) -> Window {
    Window::Place(place::State::new(read(host), block, &current(host)))
}

/// Opens the window for `layout`, which the user just made. It says nothing when
/// it does not: nobody asked for it.
///
/// `touched` are the objects of the change. The first viewport is one of them
/// when the user makes a layout. It is not when automation made the layout in
/// the background and the user opens it later.
pub fn greet(host: &mut dyn HostApi, waiting: &Waiting, layout: &str, touched: &[Handle]) {
    if !settings::opens_for_new() {
        return;
    }
    let document = host.document();
    let new = page::layout(document, layout).is_some_and(|own| {
        matches!(page::present(document, own), Present::First(first) if touched.contains(&first))
            && page::is_bare(document, own, &[])
    });
    if !new || write::is_busy(host) || write::barrier(host).is_some() {
        return;
    }
    let state = place::State::greeting(read(host), layout);
    show(host, waiting, Window::Place(state));
}

/// Does `job` of `window` and returns the window to show next.
fn work(host: &mut dyn HostApi, window: Window, job: Job) -> Option<Window> {
    match (window, job) {
        (Window::Wizard(mut own), Job::Build(request, place)) => {
            match write::build(host, &request) {
                Ok(lines) => {
                    say(host, &lines);
                    place.then(|| place_window(host, Some(&request.name)))
                }
                Err(error) => {
                    own.error = Some(error);
                    Some(Window::Wizard(own))
                }
            }
        }
        (Window::Place(mut own), Job::Place(request)) => {
            if own.is_outdated(read(host)) {
                return Some(Window::Place(own));
            }
            match write::place(host, &request) {
                Ok(lines) => {
                    say(host, &lines);
                    None
                }
                Err(error) => {
                    own.error = Some(error);
                    Some(Window::Place(own))
                }
            }
        }
        (Window::Manage(own), job) => Some(manage_work(host, own, job)),
        (window, _) => Some(window),
    }
}

fn manage_work(host: &mut dyn HostApi, mut own: manage::State, job: Job) -> Window {
    let result = match &job {
        Job::Values(request) => write::values(host, request)
            .map(|lines| (t!("The values are saved.").into_owned(), lines)),
        Job::Revise(inserts, revision) => write::revise(host, inserts, revision)
            .map(|lines| (tf!("Revision added. Sheets: {}", inserts.len()), lines)),
        Job::Scales => {
            write::scales(host).map(|count| (tf!("Corrected scales: {}", count), Vec::new()))
        }
        Job::Edit(name) => return Window::Wizard(wizard::State::change(read(host), name)),
        Job::Build(..) | Job::Place(_) => return Window::Manage(own),
    };
    if result.is_ok() {
        own.set_drawing(read(host));
        match job {
            Job::Values(_) => own.saved(),
            // A second click must not add it again.
            Job::Revise(..) => own.revision = Default::default(),
            _ => {}
        }
    }
    own.notice = Some(result.map(|(words, lines)| {
        let all: Vec<String> = std::iter::once(words).chain(lines).collect();
        all.join(" ")
    }));
    Window::Manage(own)
}

/// Runs command `line` when it is one of the plugin.
pub fn run(host: &mut dyn HostApi, waiting: &Waiting, line: &str) -> bool {
    let name = line.trim().to_uppercase();
    if name == DO {
        let pending = waiting.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(Pending { tab, mut selected, window, job }) = pending else { return true };
        // The program brings the drawing of the window to the front.
        if tab == host.tab_id() {
            selected.retain(|own| host.document().get_entity(*own).is_some());
            // The work does not depend on it.
            let _ = host.set_selection(&selected);
            if let Some(next) = work(host, window, job) {
                show(host, waiting, next);
            }
        }
        return true;
    }
    if !["TITLEBLOCK", "TITLEBLOCKPLACE", "TITLEBLOCKMANAGE"].contains(&name.as_str()) {
        return false;
    }
    if let Some(error) = write::barrier(host) {
        host.push_error(&error);
        return true;
    }
    let window = match name.as_str() {
        "TITLEBLOCK" => Window::Wizard(wizard::State::new(read(host))),
        "TITLEBLOCKPLACE" => place_window(host, None),
        _ => Window::Manage(manage::State::new(read(host))),
    };
    show(host, waiting, window);
    true
}
