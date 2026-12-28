//! Runs the plugin in a real, headless Open CAD Studio. `OCS_BIN` names the
//! program; without it the tests are skipped.

use ocs_plugin_api::host::document::io::dwg::DwgReader;
use ocs_plugin_api::host::document::objects::ObjectType;
use ocs_plugin_api::host::document::{CadDocument, Handle};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const ID: &str = "opencad.sheet_builder";

struct Host {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    dir: tempfile::TempDir,
    requests: u32,
}

fn library() -> PathBuf {
    let name = format!("{}ocs_sheet_builder{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    // Cargo puts the library for the tests beside the test program.
    std::env::current_exe().unwrap().with_file_name(name)
}

/// Where the plugin keeps its settings, with `home` as the folder of the user.
fn settings_file(home: &Path) -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.to_path_buf()
    };
    base.join("ocs-sheet-builder").join("settings.json")
}

impl Host {
    /// Without the window that opens for each new layout.
    fn start() -> Option<Host> {
        Self::start_with(false)
    }

    fn start_with(open_for_new: bool) -> Option<Host> {
        let Some(bin) = std::env::var_os("OCS_BIN") else {
            eprintln!("skipped: OCS_BIN is not set");
            return None;
        };
        let dir = tempfile::tempdir().unwrap();
        // Never the plugin folder or the settings of the user.
        let plugins = dir.path().join("plugins");
        let own = plugins.join(ID);
        std::fs::create_dir_all(&own).unwrap();
        let library = library();
        let name = library.file_name().unwrap().to_str().unwrap().to_owned();
        std::fs::copy(&library, own.join(&name)).unwrap();
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin.toml"), own.join("plugin.toml")).unwrap();
        let digest: String = Sha256::digest(std::fs::read(&library).unwrap()).iter().map(|b| format!("{b:02x}")).collect();
        let lock = json!({"version": 1, "plugins": {ID: {"sha256": digest, "library": name}}});
        std::fs::write(plugins.join("plugin.lock.json"), lock.to_string()).unwrap();
        let settings = json!({"open_for_new": open_for_new});
        let file = settings_file(dir.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, settings.to_string()).unwrap();
        let mut child = Command::new(bin)
            .arg("--serve")
            .env("OCS_PLUGINS_DIR", &plugins)
            .env("HOME", dir.path())
            .env("APPDATA", dir.path())
            .env("LOCALAPPDATA", dir.path())
            .env("XDG_CONFIG_HOME", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut host = Host { child, input, output, dir, requests: 0 };
        let ready = host.answer();
        assert_eq!(ready["ok"], true, "{ready}");
        host.fresh();
        Some(host)
    }

    /// A new drawing in millimetres.
    fn fresh(&mut self) {
        self.op(json!({"op": "new"}));
        self.run("INSUNITS 4");
    }

    fn answer(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
    }

    fn op(&mut self, request: Value) -> Value {
        writeln!(self.input.as_mut().unwrap(), "{request}").unwrap();
        self.answer()
    }

    /// A request that changes something, in its envelope.
    fn act(&mut self, mut request: Value) -> Value {
        let state = self.op(json!({"protocol": 1, "op": "state"}));
        self.requests += 1;
        request["protocol"] = json!(1);
        request["request_id"] = json!(format!("test-{}", self.requests));
        request["document_id"] = state["document_id"].clone();
        self.op(request)
    }

    /// Runs a command, which must not fail.
    fn run(&mut self, line: &str) -> Value {
        self.act(json!({"op": "run", "cmd": line}))
    }

    /// Runs a command that asks, with an answer for each prompt.
    fn steps(&mut self, line: &str, answers: impl IntoIterator<Item = Value>) {
        let start = self.act(json!({"op": "start", "cmd": line}));
        assert_eq!(start["ok"], true, "{line}: {}", start["error"]);
        for mut answer in answers {
            answer["op"] = json!("input");
            let done = self.act(answer.clone());
            assert_eq!(done["ok"], true, "{line}, {answer}: {}", done["error"]);
        }
    }

    /// The window of the plugin; null when none is open.
    fn window(&mut self) -> Value {
        self.op(json!({"protocol": 1, "op": "state"}))["plugin_dialog"].clone()
    }

    fn send(&mut self, value: &str) -> Value {
        self.act(json!({"op": "action", "name": "plugin_dialog", "value": value}))
    }

    /// Sets controls and presses buttons: `id=value`, `button=id`, `submit`.
    fn all(&mut self, values: &[&str]) {
        for value in values {
            let answer = self.send(value);
            assert!(answer["error"].is_null(), "{value}: {}", answer["error"]);
        }
    }

    /// What control `id` of the window shows.
    fn shown(&mut self, id: &str) -> String {
        fn find(values: &Value, id: &str) -> Option<Value> {
            let own = values.as_object()?;
            own.get(id).cloned().or_else(|| own.values().find_map(|own| find(&own["Fields"], id)))
        }
        let window = self.window();
        let own = find(&window["values"], id).unwrap_or_else(|| panic!("no {id}: {}", window["values"]));
        let text = own["Text"].as_str().or(own["Choice"]["text"].as_str());
        text.map_or_else(|| own.to_string(), str::to_string)
    }

    fn title(&mut self) -> String {
        self.window()["title"].as_str().unwrap_or_default().to_string()
    }

    /// What the window says is missing.
    fn problem(&mut self) -> String {
        self.shown("problem")
    }

    /// Finishes a title block with these changes, without going to a sheet.
    fn build(&mut self, name: &str, changes: &[&str]) {
        self.run("TITLEBLOCK");
        self.all(changes);
        self.all(&["button=step_4", &format!("name={name}"), "place=0", "submit"]);
        assert!(self.window().is_null(), "{}", self.window()["values"]);
    }

    /// Puts block `name` on a new sheet.
    fn put(&mut self, block: &str, sheet: &str, values: &[&str]) {
        self.run("TITLEBLOCKPLACE");
        self.all(&[&format!("block={block}"), "sheet=New sheet", &format!("name={sheet}")]);
        self.all(values);
        self.all(&["submit"]);
        assert!(self.window().is_null(), "{}", self.window()["values"]);
    }

    /// Opens the wizard for a change, at the cells.
    fn change(&mut self, name: &str) {
        self.run("TITLEBLOCKMANAGE");
        self.all(&[&format!("design={name}")]);
        assert_eq!(self.title(), "Title block");
        self.all(&["button=step_2"]);
    }

    /// Chooses the cell with this label.
    fn cell(&mut self, label: &str) {
        self.pick("cell", label);
    }

    /// Chooses a cell in list `id`. The names have the number of the cell.
    fn pick(&mut self, id: &str, label: &str) {
        let window = self.window().to_string();
        let end = format!(". {label}\"");
        let at = window.find(&end).unwrap_or_else(|| panic!("no cell {label}"));
        let start = window[..at].rfind('"').unwrap() + 1;
        let name = window[start..at + end.len() - 1].to_string();
        self.all(&[&format!("{id}={name}")]);
    }

    fn finish(&mut self) {
        self.all(&["button=step_4", "submit"]);
        assert!(self.window().is_null(), "{}", self.window()["values"]);
    }

    fn cancel(&mut self) {
        self.all(&["cancel"]);
        assert!(self.window().is_null());
    }

    fn query(&mut self, kind: &str) -> Vec<Value> {
        let all = self.op(json!({"op": "query", "detail": "full", "type": kind, "limit": 1000}));
        all["entities"].as_array().unwrap_or_else(|| panic!("{all}")).clone()
    }

    /// How many objects the drawing holds.
    fn total(&mut self) -> u64 {
        let all = self.op(json!({"op": "query", "limit": 1}));
        all["total"].as_u64().or(all["count"].as_u64()).unwrap_or_else(|| panic!("{all}"))
    }

    fn layouts(&mut self) -> Vec<Value> {
        self.op(json!({"protocol": 1, "op": "layouts"}))["layouts"].as_array().unwrap().clone()
    }

    /// The title block on layout `sheet`, by the value of its sheet cell.
    fn insert(&mut self, sheet: &str) -> Value {
        let all = self.query("Insert");
        let own = all.iter().find(|own| own["attributes"]["SHEET"] == sheet);
        own.unwrap_or_else(|| panic!("nothing on {sheet}: {all:?}")).clone()
    }

    fn value(&mut self, sheet: &str, tag: &str) -> String {
        let own = self.insert(sheet)["attributes"][tag].clone();
        own.as_str().unwrap_or("(none)").to_string()
    }

    /// The viewports of `sheet` without the one of the sheet itself.
    fn views(&mut self, sheet: &str) -> Vec<Value> {
        let owner = self.insert(sheet)["owner"].clone();
        let mut all = self.query("Viewport");
        all.retain(|own| own["owner"] == owner && own["properties"]["id"] != 1);
        all
    }

    fn set(&mut self, handle: &Value, updates: &[(&str, Value)]) {
        let updates: Vec<_> =
            updates.iter().map(|(path, value)| json!({"path": path, "value": value})).collect();
        let answer = self.act(json!({"op": "set_properties", "collection": "entities", "handle": handle, "updates": updates}));
        assert_eq!(answer["ok"], true, "{answer}");
    }

    /// Gives a viewport the scale 1:`ratio`, and waits for the plugin.
    fn scale(&mut self, view: &Value, ratio: f64) {
        let height = view["properties"]["height"].as_f64().unwrap();
        self.set(&view["handle"], &[
            ("/view_height", json!(height * ratio)),
            ("/custom_scale", json!(1.0 / ratio)),
        ]);
        self.settle();
    }

    fn settle(&mut self) {
        let done = self.op(json!({"op": "plugin_wait", "quiet_ms": 200, "timeout_ms": 5000}));
        assert_eq!(done["ok"], true, "{done}");
    }

    fn line(&mut self, to: [f64; 2]) {
        self.act(json!({"op": "entities_create", "layout": "Model", "entities": [{"type": "Line", "start": [0, 0], "end": to}]}));
    }

    fn undo(&mut self) {
        assert_eq!(self.act(json!({"op": "undo"}))["ok"], true);
        self.settle();
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn page(&mut self, layout: &str) -> Value {
        let all = self.op(json!({"protocol": 1, "op": "page_setup_get", "layout": layout}));
        all["page_setup"].clone()
    }

    /// The drawing as another program reads it.
    fn saved(&mut self) -> CadDocument {
        // The program keeps a file that is open for itself.
        let file = self.file(&format!("saved-{}.dwg", self.requests));
        let saved = self.act(json!({"op": "save", "path": file}));
        assert_eq!(saved["ok"], true, "{saved}");
        DwgReader::from_file(&file).unwrap().read().unwrap()
    }

    fn reopen(&mut self, name: &str) {
        let path = self.file(name);
        let saved = self.act(json!({"op": "save", "path": path}));
        assert_eq!(saved["ok"], true, "{saved}");
        let opened = self.act(json!({"op": "open", "path": path}));
        assert_eq!(opened["ok"], true, "{opened}");
        self.settle();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.input.take();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_beginner_goes_from_the_wizard_to_a_filled_sheet() {
    let Some(mut host) = Host::start() else { return };
    host.run("TITLEBLOCK");
    for _ in 0..4 {
        host.all(&["submit"]);
    }
    host.all(&["name=Büro A", "submit"]);
    assert_eq!(host.title(), "Set up a sheet");
    host.all(&["name=S-01", "shared_0=Tower", "value_TITLE_1=50% \"plan\" of it", "submit"]);
    assert!(host.window().is_null());
    let own = host.insert("S-01");
    assert_eq!(own["block"], "Büro A");
    assert_eq!(own["layer"], "TITLEBLOCK");
    assert_eq!(own["attributes"]["PROJECT"], "Tower");
    assert_eq!(own["attributes"]["TITLE_1"], "50% \"plan\" of it");
    assert_eq!(own["bounds"]["max"], json!([410.0, 287.0, 0.0]));
    assert_eq!(host.views("S-01").len(), 1);
    // An empty drawing has a view that can move.
    assert_eq!(host.views("S-01")[0]["properties"]["status"]["locked"], false);
    // The sheet is one undo step, and the block is another.
    host.undo();
    assert!(host.query("Insert").is_empty());
    assert_eq!(host.layouts().len(), 2);
    assert!(!host.query("Attribute Definition").is_empty());
    host.undo();
    assert_eq!(host.total(), 0);
    assert!(host.query("Attribute Definition").is_empty());
}

#[test]
fn cancel_changes_nothing() {
    let Some(mut host) = Host::start() else { return };
    host.run("TITLEBLOCK");
    host.all(&["button=step_1", "button=corner_block", "button=step_2", "button=add"]);
    host.cancel();
    host.run("TITLEBLOCKMANAGE");
    host.cancel();
    assert_eq!(host.total(), 0);
    assert!(host.query("Attribute Definition").is_empty());
}

#[test]
fn sheets_keep_every_value_through_a_design_change_in_one_step() {
    let Some(mut host) = Host::start() else { return };
    host.build("Title Büro (1)", &[]);
    for sheet in ["S-01", "S-02", "S-03"] {
        let drawn = format!("value_DRAWN={sheet}");
        host.put("Title Büro (1)", sheet, &[&drawn, "value_TITLE_1=Plan", "value_TITLE_2=Level"]);
    }
    host.change("Title Büro (1)");
    // The cell gets another name, another place and another size.
    host.cell("DRAWN BY");
    host.all(&["more=1", "tag=author"]);
    host.pick("swap", "SHEET");
    host.all(&["button=step_1", "area_height=45"]);
    host.finish();
    let total = host.total();
    for sheet in ["S-01", "S-02", "S-03"] {
        assert_eq!(host.value(sheet, "AUTHOR"), sheet);
        assert_eq!(host.value(sheet, "TITLE_2"), "Level");
        assert_eq!(host.value(sheet, "DRAWN"), "(none)");
    }
    host.undo();
    assert_eq!(host.value("S-03", "DRAWN"), "S-03");
    assert_eq!(host.value("S-03", "AUTHOR"), "(none)");
    assert_eq!(host.total(), total);
}

#[test]
fn a_removed_cell_with_values_asks_first() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.put("Company", "S-01", &["value_DRAWN=TH"]);
    host.change("Company");
    host.cell("CHECKED BY");
    host.all(&["button=remove", "button=step_4"]);
    assert_eq!(host.problem(), "", "it is empty on every sheet");
    host.all(&["button=step_2"]);
    host.cell("DRAWN BY");
    host.all(&["button=remove", "button=step_4", "submit"]);
    assert!(host.problem().contains("Confirm"), "{}", host.problem());
    host.all(&["accept_loss=1", "submit"]);
    assert!(host.window().is_null());
    assert_eq!(host.value("S-01", "DRAWN"), "(none)");
}

#[test]
fn values_that_become_shared_are_chosen_and_then_follow_the_property() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.put("Company", "S-01", &["value_DRAWN=Ann"]);
    host.put("Company", "S-02", &["value_DRAWN=Bob"]);
    host.change("Company");
    host.cell("DRAWN BY");
    host.all(&["source=Same on every sheet", "property=Author", "button=step_4"]);
    assert!(host.problem().contains("Choose the value"), "{}", host.problem());
    host.all(&["join_0=Bob", "submit"]);
    assert!(host.window().is_null());
    for sheet in ["S-01", "S-02"] {
        assert_eq!(host.value(sheet, "DRAWN"), "Bob");
    }
    host.run("TITLEBLOCKMANAGE");
    assert_eq!(host.shown("shared_2"), "Bob");
    host.all(&["shared_2=Cleo", "submit"]);
    assert_eq!(host.shown("notice"), "The values are saved.");
    host.cancel();
    assert_eq!(host.value("S-01", "DRAWN"), "Cleo");
    // And back: each sheet keeps what it shows, and the property lets it be.
    host.change("Company");
    host.cell("DRAWN BY");
    host.all(&["source=Different on each sheet"]);
    host.finish();
    host.run("TITLEBLOCKMANAGE");
    host.all(&["shared_0=Tower", "button=page_sheets"]);
    host.cancel();
    assert_eq!(host.value("S-01", "DRAWN"), "Cleo");
}

#[test]
fn the_values_of_sheets_are_saved_in_one_step() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    host.put("Company", "S-02", &[]);
    host.run("TITLEBLOCKMANAGE");
    host.all(&["button=page_sheets"]);
    // Sheet, title in two lines, drawn, checked, date, scale.
    host.all(&["sheets_0=0,3,Ann", "sheets_0=1,3,Bob", "sheets_0=0,1,50% plan of it", "submit"]);
    assert_eq!(host.shown("notice"), "The values are saved.");
    host.cancel();
    assert_eq!(host.value("S-01", "TITLE_1"), "50% plan of it");
    assert_eq!((host.value("S-01", "DRAWN"), host.value("S-02", "DRAWN")), ("Ann".into(), "Bob".into()));
    host.undo();
    assert_eq!((host.value("S-01", "DRAWN"), host.value("S-02", "DRAWN")), Default::default());
}

#[test]
fn a_revision_goes_on_the_picked_sheets_and_says_when_one_goes() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    host.put("Company", "S-02", &[]);
    host.run("TITLEBLOCKMANAGE");
    host.all(&["button=page_revisions"]);
    for no in ["A", "B", "C", "D"] {
        host.all(&[&format!("revision_0={no}")]);
        assert_eq!(host.shown("full").is_empty(), no != "D");
        host.all(&["button=add_revision"]);
        assert!(host.shown("notice").contains("Revision added"), "{}", host.shown("notice"));
        // A second click must not add it again.
        assert_eq!(host.shown("revision_0"), "");
        if no == "A" {
            host.all(&["picked=1"]);
        }
    }
    host.cancel();
    let numbers = |host: &mut Host, sheet: &str| [1, 2, 3].map(|row| host.value(sheet, &format!("REV{row}_NO")));
    assert_eq!(numbers(&mut host, "S-01"), ["B", "C", "D"]);
    assert_eq!(numbers(&mut host, "S-02"), ["A", "", ""]);
}

/// The left, bottom, right and top of a viewport.
fn sides(view: &Value) -> [f64; 4] {
    let own = |path: &str| {
        let value = view["properties"].pointer(path).and_then(Value::as_f64);
        value.unwrap_or_else(|| panic!("{path}: {view}"))
    };
    let (x, y) = (own("/center/x"), own("/center/y"));
    let (w, h) = (own("/width") / 2.0, own("/height") / 2.0);
    [x - w, y - h, x + w, y + h]
}

fn place_on_layout1(host: &mut Host, more: &[&str]) {
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Company", "sheet=Layout1"]);
    host.all(more);
    host.all(&["submit"]);
    assert!(host.window().is_null(), "{}", host.window()["values"]);
}

fn open_layout1(host: &mut Host) {
    // As a click on its tab does; the request for it only looks at the layout.
    host.run("-LAYOUT S Layout1");
    host.settle();
    assert!(!host.query("Viewport").is_empty());
}

/// The program gives a layout a viewport when it is opened first, and that one
/// knows of no title block.
#[test]
fn a_viewport_that_was_there_goes_in_the_free_space() {
    for opened in [false, true] {
        let Some(mut host) = Host::start() else { return };
        host.line([10_000.0, 5_000.0]);
        host.build("Company", &[]);
        host.put("Company", "Made", &[]);
        let right = sides(&host.views("Made")[0]);
        if opened {
            open_layout1(&mut host);
        }
        place_on_layout1(&mut host, &[]);
        let views = host.views("Layout1");
        assert_eq!(views.len(), 1);
        for (own, right) in sides(&views[0]).iter().zip(right) {
            assert!((own - right).abs() < 0.01, "{views:?} for {right:?}");
        }
        assert_eq!(host.value("Layout1", "SCALE"), host.value("Made", "SCALE"));
        host.undo();
        if opened {
            let handle = &views[0]["handle"];
            let all = host.query("Viewport");
            let own = all.iter().find(|own| own["handle"] == *handle).unwrap();
            assert!(sides(own)[1] < 40.0, "{own}");
        }
    }
}

#[test]
fn a_viewport_keeps_what_someone_chose() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    open_layout1(&mut host);
    let view = first_view(&mut host);
    move_view(&mut host, &view);
    place_on_layout1(&mut host, &["fit=0"]);
    let view = host.views("Layout1").remove(0);
    assert!(sides(&view)[1] < 40.0, "it was not to change");
    host.scale(&view, 200.0);
    place_on_layout1(&mut host, &[]);
    let view = host.views("Layout1").remove(0);
    assert!(sides(&view)[1] > 40.0, "{view}");
    assert_eq!(host.value("Layout1", "SCALE"), "1:200");
    // With two of them only the user knows where they belong.
    let made = host.act(json!({"op": "viewport_create", "layout": "Layout1", "rect": [10, 10, 100, 100]}));
    assert_eq!(made["ok"], true, "{made}");
    let sizes = |host: &mut Host| host.views("Layout1").iter().map(sides).collect::<Vec<_>>();
    let before = sizes(&mut host);
    assert_eq!(before.len(), 2);
    place_on_layout1(&mut host, &[]);
    assert_eq!(sizes(&mut host), before);
}

#[test]
fn the_scale_follows_its_viewport_in_the_same_undo_step() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    let first = host.value("S-01", "SCALE");
    assert!(first.starts_with("1:") && first != "1:1", "{first}");
    let view = host.views("S-01").remove(0);
    assert_eq!(view["properties"]["status"]["locked"], true);
    host.scale(&view, 73.0);
    assert_eq!(host.value("S-01", "SCALE"), "1:73");
    host.undo();
    assert_eq!(host.value("S-01", "SCALE"), first, "one undo step");
    // A scale that somebody typed stays, and the window tells of it.
    let insert = host.insert("S-01");
    let at = insert["properties"]["attributes"].as_array().unwrap().iter().position(|own| own["tag"] == "SCALE");
    host.set(&insert["handle"], &[(&format!("/attributes/{}/value", at.unwrap()), json!("1:99"))]);
    host.scale(&view, 20.0);
    assert_eq!(host.value("S-01", "SCALE"), "1:99");
    host.run("TITLEBLOCKMANAGE");
    host.all(&["button=page_sheets"]);
    assert!(host.window()["values"]["sheets_0"].to_string().contains("Shows 1:99, is 1:20"));
    host.all(&["button=scales"]);
    assert_eq!(host.shown("notice"), "Corrected scales: 1");
    host.cancel();
    assert_eq!(host.value("S-01", "SCALE"), "1:20");
    // Without a viewport there is no scale.
    let gone = host.act(json!({"op": "entities_delete", "handles": [view["handle"]]}));
    assert_eq!(gone["result"]["erased"], 1, "{gone}");
    host.settle();
    assert_eq!(host.value("S-01", "SCALE"), "NTS");
}

#[test]
fn a_drawing_that_is_opened_follows_its_viewports_too() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    host.reopen("a.dwg");
    let view = host.views("S-01").remove(0);
    host.scale(&view, 73.0);
    assert_eq!(host.value("S-01", "SCALE"), "1:73");
}

#[test]
fn a_new_title_block_on_a_sheet_takes_the_values_and_gives_its_page() {
    let Some(mut host) = Host::start() else { return };
    host.build("One", &[]);
    host.put("One", "S-01", &["value_DRAWN=TH"]);
    host.build("Two", &["button=turn", "button=step_1", "button=corner_block"]);
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Two", "sheet=S-01"]);
    assert_eq!(host.shown("value_DRAWN"), "TH");
    host.all(&["page=1", "submit"]);
    assert!(host.window().is_null());
    assert_eq!(host.query("Insert").len(), 1);
    assert_eq!(host.insert("S-01")["block"], "Two");
    assert_eq!(host.value("S-01", "DRAWN"), "TH");
    assert_eq!(host.views("S-01").len(), 1);
    assert_eq!(host.insert("S-01")["bounds"]["max"], json!([287.0, 410.0, 0.0]));
    let page = host.page("S-01");
    assert_eq!((page["orientation"].as_str(), page["paper_height_mm"].as_f64()), (Some("portrait"), Some(420.0)));
}

#[test]
fn an_inch_block_has_its_size_on_a_page_in_millimetres() {
    let Some(mut host) = Host::start() else { return };
    host.build("Inch", &["paper=ANSI D (22.00 × 34.00 in)", "right=25.4mm"]);
    host.put("Inch", "S-01", &[]);
    let own = host.insert("S-01");
    let right = own["bounds"]["max"][0].as_f64().unwrap();
    assert!((right - 33.0 * 25.4).abs() < 0.01, "{right}");
}

#[test]
fn a_long_value_gets_narrower_and_then_is_told() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.put("Company", "S-01", &["value_DRAWN=TH"]);
    let width = |host: &mut Host| {
        let own = host.insert("S-01")["properties"]["attributes"].clone();
        let own = own.as_array().unwrap().iter().find(|own| own["tag"] == "DRAWN").cloned();
        own.unwrap()["width_factor"].as_f64().unwrap()
    };
    assert_eq!(width(&mut host), 1.0);
    let mut narrower = false;
    for n in (6..40).step_by(2) {
        host.run("TITLEBLOCKMANAGE");
        host.all(&["button=page_sheets"]);
        host.all(&[&format!("sheets_0=0,3,{}", "M".repeat(n)), "submit"]);
        let told = host.shown("notice").contains("S-01");
        host.cancel();
        let factor = width(&mut host);
        narrower |= factor < 1.0 && factor > 0.7 && !told;
        if told {
            assert_eq!(factor, 0.7);
            assert!(narrower, "it was told before it was made narrower");
            return;
        }
    }
    panic!("40 letters fit");
}

#[test]
fn the_library_keeps_a_title_block_and_the_drawing_stays_as_it_is() {
    let Some(mut host) = Host::start() else { return };
    let folder = host.file("Büro 1");
    std::fs::create_dir(&folder).unwrap();
    host.run("TITLEBLOCK");
    host.all(&["button=step_4", "name=Company", "to_drawing=0", "to_library=1"]);
    assert!(host.problem().contains("folder"), "{}", host.problem());
    host.all(&[&format!("folder={}", folder.display()), "submit"]);
    assert!(host.window().is_null(), "{}", host.window()["values"]);
    assert_eq!(host.total(), 0);
    assert!(host.query("Attribute Definition").is_empty());
    let file = folder.join("Company.dwg");
    assert!(file.is_file());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    // Another drawing takes it from there. The folder is remembered.
    host.fresh();
    host.put("Library: \"Company\"", "S-01", &["shared_0=Tower"]);
    assert_eq!(host.value("S-01", "PROJECT"), "Tower");
    // The same one again is no clash.
    host.put("Library: \"Company\"", "S-02", &[]);
    // A file with its name is asked for.
    host.run("TITLEBLOCK");
    host.all(&["start=Library: \"Company\"", "button=step_1", "area_height=45", "button=step_4"]);
    host.all(&["name=Company", "to_drawing=0", "to_library=1"]);
    assert!(host.problem().contains("has a file"), "{}", host.problem());
    host.all(&["replace=1", "submit"]);
    assert!(host.window().is_null());
    // The drawing has another edition of it now.
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Library: \"Company\"", "sheet=S-02"]);
    assert!(host.problem().contains("Choose what to do"), "{}", host.problem());
    host.all(&["clash=Replace it on all sheets", "submit"]);
    assert!(host.window().is_null(), "{}", host.window()["values"]);
    assert_eq!(host.value("S-01", "PROJECT"), "Tower");
    assert_eq!(host.query("Insert").len(), 2);
    // The open drawing is not written over.
    let opened = host.act(json!({"op": "open", "path": file}));
    assert_eq!(opened["ok"], true);
    let before = std::fs::read(&file).unwrap();
    host.run("TITLEBLOCK");
    host.all(&["button=step_4", "name=Company", "to_drawing=0", "to_library=1", "replace=1", "submit"]);
    assert_eq!(host.problem(), "Cannot write to the current drawing file.");
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn a_file_from_the_library_goes_in_with_the_insert_command() {
    let Some(mut host) = Host::start() else { return };
    let folder = host.file("lib");
    std::fs::create_dir(&folder).unwrap();
    host.run("TITLEBLOCK");
    host.all(&["button=step_4", "name=Company", "to_drawing=0", "to_library=1"]);
    host.all(&[&format!("folder={}", folder.display()), "submit"]);
    host.fresh();
    host.run(&format!("-INSERT \"{}\" 0,0 1 1 0", folder.join("Company.dwg").display()));
    let all = host.query("Insert");
    // The values that are filled in are.
    assert_eq!(all[0]["attributes"]["SHEET"], "Model");
    // And the windows know it.
    host.put("Company", "S-01", &[]);
}

#[test]
fn a_file_that_is_no_title_block_says_so() {
    let Some(mut host) = Host::start() else { return };
    let folder = host.file("lib");
    std::fs::create_dir(&folder).unwrap();
    host.line([1.0, 1.0]);
    host.act(json!({"op": "save", "path": folder.join("plain.dwg")}));
    std::fs::write(folder.join("bad.dwg"), b"AC1032 nothing").unwrap();
    host.run("TITLEBLOCK");
    host.all(&["button=step_4", "to_library=1", &format!("folder={}", folder.display()), "button=step_0"]);
    for (name, words) in [("plain", "was not made with"), ("bad", "Cannot read")] {
        host.all(&[&format!("start=Library: \"{name}\"")]);
        assert!(host.problem().contains(words), "{}", host.problem());
        assert_eq!(host.shown("start"), "New title block");
    }
}

#[test]
fn a_saved_drawing_opens_with_its_title_blocks() {
    for name in ["a.dwg", "a.dxf"] {
        let Some(mut host) = Host::start() else { return };
        host.line([10_000.0, 5_000.0]);
        host.build("Company", &[]);
        host.put("Company", "S-01", &["value_DRAWN=TH", "shared_0=Tower"]);
        let before = (host.insert("S-01")["bounds"].clone(), host.value("S-01", "SCALE"));
        host.reopen(name);
        assert_eq!(host.value("S-01", "DRAWN"), "TH");
        assert_eq!((host.insert("S-01")["bounds"].clone(), host.value("S-01", "SCALE")), before);
        // The values still come from their fields, and the design is there.
        host.run("TITLEBLOCKMANAGE");
        assert_eq!(host.shown("shared_0"), "Tower");
        host.all(&["shared_0=Bridge", "submit", "design=Company", "button=step_4"]);
        assert!(!host.window().to_string().contains("without the wizard"), "{name}");
        host.cancel();
        assert_eq!(host.value("S-01", "PROJECT"), "Bridge", "{name}");
    }
}

#[test]
fn what_cannot_change_now_says_why() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.run("SCRIPTCOMMANDS 0");
    host.run("TITLEBLOCK");
    assert!(host.window().is_null());
    host.run("SCRIPTCOMMANDS 1");
    host.run("TITLEBLOCK");
    assert!(!host.window().is_null());
    host.cancel();
    host.run("-LAYER LOCK TITLEBLOCK ");
    host.run("TITLEBLOCKPLACE");
    assert!(host.window().is_null());
    host.run("-LAYER UNLOCK TITLEBLOCK ");
    host.run("TITLEBLOCKPLACE");
    assert!(!host.window().is_null());
    host.cancel();
    host.run("-BEDIT Company");
    host.run("TITLEBLOCK");
    assert!(host.window().is_null());
}

#[test]
fn a_logo_stays_with_the_block() {
    let Some(mut host) = Host::start() else { return };
    let svg = host.file("logo büro.svg");
    std::fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#cc0000"/><circle cx="10" cy="10" r="5" fill="white"/></svg>"##).unwrap();
    let png = host.file("logo.png");
    image::RgbImage::from_pixel(80, 40, image::Rgb([220, 30, 30])).save(&png).unwrap();
    host.run("TITLEBLOCK");
    host.all(&["button=step_3", "logo=/no/such/file.png"]);
    assert!(!host.window().to_string().contains("The title block has a logo"));
    host.all(&[&format!("logo={}", svg.display()), "button=step_4", "name=Lines", "submit"]);
    host.all(&["name=S-01", "submit"]);
    host.build("Picture", &["button=step_3", &format!("logo={}", png.display())]);
    host.put("Picture", "S-02", &[]);
    host.reopen("a.dwg");
    assert_eq!(host.query("Hatch").len(), 2);
    assert_eq!(host.query("Ole2Frame").len(), 1);
    for name in ["Lines", "Picture"] {
        host.change(name);
        host.all(&["button=step_3"]);
        assert!(host.window().to_string().contains("The title block has a logo"), "{name}");
        host.finish();
    }
    assert_eq!(host.query("Hatch").len(), 2);
    assert_eq!(host.query("Ole2Frame").len(), 1);
}

#[test]
fn a_new_sheet_shows_a_model_that_is_larger_than_the_listed_scales() {
    let Some(mut host) = Host::start() else { return };
    host.line([123_456_789.0, 1_000.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    let own = host.views("S-01")[0]["properties"].clone();
    let number = |name: &str| own[name].as_f64().unwrap();
    assert!(number("width") * number("view_height") / number("height") >= 123_456_789.0);
    assert_eq!(own["status"]["locked"], true);
}

#[test]
fn a_sheet_in_inches_has_a_scale_of_its_list() {
    let Some(mut host) = Host::start() else { return };
    host.run("INSUNITS 1");
    host.run("MEASUREMENT 0");
    host.line([600.0, 300.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    let scale = host.value("S-01", "SCALE");
    assert!(scale.contains('"'), "{scale}");
}

/// The paper that the viewport of `sheet` has for one unit of the model, both
/// in inches, from the units of the page.
fn true_scale(host: &mut Host, sheet: &str) -> f64 {
    let view = host.views(sheet).remove(0);
    let own = |key: &str| view["properties"][key].as_f64().unwrap();
    let raw = own("height") / own("view_height");
    let inches = host.saved().objects.values().any(|own| {
        matches!(own, ObjectType::Layout(own) if own.name == sheet && own.plot_paper_units == 0)
    });
    if inches { raw } else { raw / 25.4 }
}

/// The program gives each layout a page in millimetres, also in a drawing in
/// inches. The scale in the title block is the one on the paper all the same.
#[test]
fn a_layout_of_the_program_has_the_scale_that_its_title_block_says() {
    for (opened, more) in [(true, &["page=1"][..]), (false, &["page=1"]), (true, &["page=0"])] {
        let Some(mut host) = Host::start() else { return };
        host.run("INSUNITS 1");
        host.run("MEASUREMENT 0");
        host.line([1200.0, 600.0]);
        host.build("Company", &["paper=ANSI D (22.00 × 34.00 in)"]);
        host.put("Company", "Made", &[]);
        let quarter = "1/4\" = 1'-0\"";
        assert_eq!(host.value("Made", "SCALE"), quarter);
        if opened {
            open_layout1(&mut host);
        }
        place_on_layout1(&mut host, more);
        let wide = host.insert("Layout1")["bounds"]["max"][0].as_f64().unwrap();
        assert_eq!(wide < 40.0, more == ["page=1"], "{more:?}: {wide}");
        assert_eq!(host.value("Layout1", "SCALE"), quarter, "{more:?}");
        let own = true_scale(&mut host, "Layout1");
        assert!((own * 48.0 - 1.0).abs() < 1e-6, "{more:?}: {own}");
        // It follows the viewport in the units of its own page.
        let view = host.views("Layout1").remove(0);
        host.scale(&view, if wide < 40.0 { 96.0 } else { 96.0 / 25.4 });
        assert_eq!(host.value("Layout1", "SCALE"), "1/8\" = 1'-0\"", "{more:?}");
        // Someone chose it now, so a title block that is placed again keeps it.
        place_on_layout1(&mut host, &[]);
        assert_eq!(host.value("Layout1", "SCALE"), "1/8\" = 1'-0\"", "{more:?}");
    }
}

/// What is on a layout has its size in the units of the page.
#[test]
fn a_layout_with_something_on_it_keeps_its_units() {
    let Some(mut host) = Host::start() else { return };
    host.run("INSUNITS 1");
    host.run("MEASUREMENT 0");
    host.line([1200.0, 600.0]);
    host.build("Company", &["paper=ANSI D (22.00 × 34.00 in)"]);
    open_layout1(&mut host);
    host.act(json!({"op": "entities_create", "layout": "Layout1", "entities": [{"type": "Line", "start": [0, 0], "end": [100, 50]}]}));
    place_on_layout1(&mut host, &["page=1"]);
    let wide = host.insert("Layout1")["bounds"]["max"][0].as_f64().unwrap();
    assert!(wide > 800.0, "{wide}");
    assert_eq!(host.value("Layout1", "SCALE"), "1/4\" = 1'-0\"");
    let own = true_scale(&mut host, "Layout1");
    assert!((own * 48.0 - 1.0).abs() < 1e-6, "{own}");
}

/// The only viewport of a drawing that has no title block yet.
fn first_view(host: &mut Host) -> Value {
    let mut all = host.query("Viewport");
    all.retain(|own| own["properties"]["id"] != 1);
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

/// Moves a viewport a little, which makes it one of the user.
fn move_view(host: &mut Host, view: &Value) {
    let x = view["properties"]["center"]["x"].as_f64().unwrap();
    host.set(&view["handle"], &[("/center/x", json!(x + 5.0))]);
}

/// The list of the program gives 1:96 as 1/96 of the unit of the page, whatever
/// that is. On paper it is that only in inches. Both are a choice.
#[test]
fn a_chosen_scale_stays_on_a_page_in_the_other_system() {
    for (ratio, shown) in [(96.0 / 25.4, "1/8\" = 1'-0\""), (96.0, "1:2438.4")] {
        let Some(mut host) = Host::start() else { return };
        host.run("INSUNITS 1");
        host.run("MEASUREMENT 0");
        host.line([1200.0, 600.0]);
        host.build("Company", &["paper=ANSI A (8.50 × 11.00 in)"]);
        open_layout1(&mut host);
        let view = first_view(&mut host);
        host.scale(&view, ratio);
        place_on_layout1(&mut host, &["page=1"]);
        let new = host.views("Layout1").remove(0);
        assert_ne!(sides(&new), sides(&view), "it is to fit");
        let own = |key: &str| new["properties"][key].as_f64().unwrap();
        assert!((own("view_height") / own("height") / ratio - 1.0).abs() < 1e-9, "{new}");
        assert_eq!(host.value("Layout1", "SCALE"), shown);
    }
}

/// A viewport that is to stay as it is has its size in the units of the page.
#[test]
fn a_viewport_that_does_not_move_keeps_the_units_of_its_page() {
    let Some(mut host) = Host::start() else { return };
    host.run("INSUNITS 1");
    host.run("MEASUREMENT 0");
    host.line([1200.0, 600.0]);
    host.build("Company", &["paper=ANSI D (22.00 × 34.00 in)"]);
    open_layout1(&mut host);
    let view = first_view(&mut host);
    move_view(&mut host, &view);
    let before = sides(&first_view(&mut host));
    place_on_layout1(&mut host, &["page=1", "fit=0"]);
    assert_eq!(sides(&host.views("Layout1")[0]), before);
    let wide = host.insert("Layout1")["bounds"]["max"][0].as_f64().unwrap();
    assert!(wide > 800.0, "{wide}");
}

/// A viewport that someone moved is no longer the one the program made, so its
/// layout is in use and keeps its units.
#[test]
fn the_first_viewport_of_the_program_is_known() {
    for (moved, units) in [(0.0, 0), (5.0, 1)] {
        let Some(mut host) = Host::start() else { return };
        host.run("INSUNITS 1");
        host.run("MEASUREMENT 0");
        host.line([1200.0, 600.0]);
        host.build("Company", &["paper=ANSI D (22.00 × 34.00 in)"]);
        open_layout1(&mut host);
        let view = first_view(&mut host);
        let x = view["properties"]["center"]["x"].as_f64().unwrap();
        host.set(&view["handle"], &[("/center/x", json!(x + moved))]);
        place_on_layout1(&mut host, &["page=1"]);
        let saved = host.saved();
        let own = saved.objects.values().find_map(|own| match own {
            ObjectType::Layout(own) if own.name == "Layout1" => Some(own.plot_paper_units),
            _ => None,
        });
        assert_eq!(own, Some(units), "moved by {moved}");
    }
}

#[test]
fn a_sheet_in_inches_of_an_empty_drawing_is_at_full_size() {
    let Some(mut host) = Host::start() else { return };
    host.run("INSUNITS 1");
    host.run("MEASUREMENT 0");
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    let own = true_scale(&mut host, "S-01");
    assert!((own - 1.0).abs() < 1e-6, "{own}");
}

#[test]
fn a_name_in_other_capitals_is_the_same_block() {
    let Some(mut host) = Host::start() else { return };
    host.build("BÜRO", &[]);
    host.run("TITLEBLOCK");
    host.all(&["button=step_4", "name=Büro"]);
    assert!(host.problem().contains("Use another name"), "{}", host.problem());
}

#[test]
fn a_title_block_in_the_model_follows_a_change() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.run("-INSERT Company 0,0 1 1 0");
    let own = host.query("Insert").remove(0);
    let at = own["properties"]["attributes"].as_array().unwrap().iter().position(|own| own["tag"] == "DRAWN");
    host.set(&own["handle"], &[(&format!("/attributes/{}/value", at.unwrap()), json!("TH"))]);
    host.change("Company");
    host.cell("DRAWN BY");
    host.all(&["more=1", "tag=AUTHOR"]);
    host.finish();
    assert_eq!(host.query("Insert")[0]["attributes"]["AUTHOR"], "TH");
}

#[test]
fn a_change_of_the_design_waits_for_unsaved_values() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    host.run("TITLEBLOCKMANAGE");
    host.all(&["shared_0=Tower", "design=Company"]);
    assert_eq!(host.title(), "Manage title blocks");
    assert_eq!(host.shown("notice"), "Save the values first.");
    assert_eq!(host.shown("shared_0"), "Tower");
    host.all(&["submit", "design=Company"]);
    assert_eq!(host.title(), "Title block");
}

#[test]
fn a_shared_value_finds_its_property_in_any_spelling() {
    let Some(mut host) = Host::start() else { return };
    host.run("TITLEBLOCK");
    host.all(&["button=step_2"]);
    host.cell("PROJECT");
    host.all(&["property= Jöb "]);
    host.all(&["button=step_4", "name=One", "place=0", "submit"]);
    host.put("One", "S-01", &["shared_0=Bridge"]);
    assert_eq!(host.value("S-01", "PROJECT"), "Bridge");
    host.run("TITLEBLOCK");
    host.all(&["button=step_2"]);
    host.cell("PROJECT");
    host.all(&["property=JÖB"]);
    host.all(&["button=step_4", "name=Two", "place=0", "submit"]);
    host.put("Two", "S-02", &[]);
    assert_eq!(host.value("S-02", "PROJECT"), "Bridge");
}

#[test]
fn the_file_name_comes_without_its_folder() {
    let Some(mut host) = Host::start() else { return };
    host.run("TITLEBLOCK");
    host.all(&["button=step_2"]);
    host.cell("DRAWN BY");
    host.all(&["source=Filled in: name of the file", "button=step_4", "name=Company", "place=0", "submit"]);
    host.put("Company", "S-01", &[]);
    host.reopen("House.dwg");
    host.run("REGEN");
    assert_eq!(host.value("S-01", "DRAWN"), "House.dwg");
}

#[test]
fn a_new_value_gets_its_short_name_from_its_label() {
    let Some(mut host) = Host::start() else { return };
    host.run("TITLEBLOCK");
    host.all(&["button=step_2"]);
    host.cell("CHECKED BY");
    host.all(&["button=add", "kind=Value", "more=1", "label=Job no."]);
    assert_eq!(host.shown("tag"), "JOB_NO");
    // A name that is taken counts up.
    host.all(&["label=Drawn"]);
    assert_eq!(host.shown("tag"), "DRAWN_2");
    // A label of a cell that is there does not change its name.
    host.cell("CLIENT");
    host.all(&["more=1", "label=Customer"]);
    assert_eq!(host.shown("tag"), "CLIENT");
}

#[test]
fn a_wrong_number_keeps_the_last_good_one_and_stops_the_step() {
    let Some(mut host) = Host::start() else { return };
    host.run("TITLEBLOCK");
    // The step does not change, and the window says why.
    for bad in ["2x", "400"] {
        host.all(&[&format!("left={bad}"), "submit"]);
        assert_eq!(host.shown("left"), bad);
        assert!(!host.problem().is_empty(), "{bad}");
    }
    host.all(&["left=25"]);
    assert_eq!(host.problem(), "");
    host.all(&["submit"]);
    assert!(host.window()["values"].to_string().contains("area_height"));
}

#[test]
fn a_sheet_keeps_no_fields_of_its_old_title_block() {
    let Some(mut host) = Host::start() else { return };
    host.build("One", &[]);
    host.put("One", "S-01", &[]);
    host.build("Two", &["button=turn"]);
    let fields = |host: &mut Host| {
        let own = host.saved();
        own.objects.values().filter(|own| matches!(own, ObjectType::Field(_))).count()
    };
    let before = fields(&mut host);
    for _ in 0..2 {
        for block in ["Two", "One"] {
            host.run("TITLEBLOCKPLACE");
            host.all(&[&format!("block={block}"), "sheet=S-01", "submit"]);
            assert!(host.window().is_null());
        }
    }
    assert_eq!(fields(&mut host), before);
}

#[test]
fn a_library_title_block_of_someone_else_never_moves_a_value() {
    let Some(mut host) = Host::start() else { return };
    let folder = host.file("lib");
    std::fs::create_dir(&folder).unwrap();
    // Theirs has the same name, and other values in the same cells.
    host.run("TITLEBLOCK");
    host.all(&["button=step_2"]);
    host.cell("DRAWN BY");
    host.all(&["more=1", "tag=OTHER"]);
    host.cell("CHECKED BY");
    host.all(&["more=1", "tag=DRAWN", "button=step_4", "name=Company", "to_drawing=0", "to_library=1"]);
    host.all(&[&format!("folder={}", folder.display()), "submit"]);
    assert!(host.window().is_null());
    host.build("Company", &[]);
    host.put("Company", "S-01", &["value_DRAWN=TH", "value_CHECKED=KM"]);
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Library: \"Company\"", "clash=Replace it on all sheets", "sheet=New sheet", "name=S-02"]);
    // It has no cell for the one who checked it.
    assert!(host.problem().contains("Confirm"), "{}", host.problem());
    host.all(&["accept_loss=1", "submit"]);
    assert!(host.window().is_null(), "{}", host.window()["values"]);
    assert_eq!(host.value("S-01", "DRAWN"), "TH");
    assert_eq!(host.value("S-01", "OTHER"), "");
    assert_eq!(host.value("S-01", "CHECKED"), "(none)");
}

#[test]
fn a_library_file_that_cannot_be_written_leaves_no_part() {
    let Some(mut host) = Host::start() else { return };
    let folder = host.file("lib");
    // A folder has the name of the file.
    std::fs::create_dir_all(folder.join("Taken.dwg")).unwrap();
    host.run("TITLEBLOCK");
    host.all(&["button=step_4", "name=Taken", "to_drawing=0", "to_library=1"]);
    host.all(&[&format!("folder={}", folder.display()), "submit"]);
    assert!(host.problem().contains("Cannot save"), "{}", host.problem());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
}

#[test]
fn a_new_paper_keeps_the_units_and_the_views_of_a_sheet() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    // A sheet in inches in a drawing in millimetres.
    host.run("INSUNITS 1");
    host.build("Inches", &[]);
    host.put("Inches", "S-01", &[]);
    host.run("INSUNITS 4");
    host.build("Metric", &[]);
    let units = |host: &mut Host| {
        host.saved().objects.values().find_map(|own| match own {
            ObjectType::Layout(own) if own.name == "S-01" => Some(own.plot_paper_units),
            _ => None,
        })
    };
    assert_eq!(units(&mut host), Some(0), "the sheet is not in inches");
    let views = host.views("S-01");
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Metric", "sheet=S-01", "fit=0", "submit"]);
    assert!(host.window().is_null());
    assert_eq!(units(&mut host), Some(0));
    let page = host.page("S-01");
    assert_eq!((page["paper_width_mm"].as_f64(), page["paper_height_mm"].as_f64()), (Some(297.0), Some(420.0)));
    let place = |own: &Value| ["center", "width", "height", "view_height"].map(|key| own["properties"][key].clone());
    assert_eq!(host.views("S-01").iter().map(place).collect::<Vec<_>>(), views.iter().map(place).collect::<Vec<_>>());
    let wide = host.insert("S-01")["bounds"]["max"][0].as_f64().unwrap();
    assert!((wide - 410.0 / 25.4).abs() < 1e-6, "{wide}");
    // Larger than the new paper, the viewport gets smaller and keeps its scale.
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Metric", "sheet=S-01", "submit"]);
    let own = host.views("S-01").remove(0);
    assert!(sides(&own)[2] < 410.0 / 25.4, "{own}");
    let scale = |own: &Value| {
        let size = |key: &str| own["properties"][key].as_f64().unwrap();
        size("height") / size("view_height")
    };
    assert!((scale(&own) / scale(&views[0]) - 1.0).abs() < 1e-9);
}

#[test]
fn a_smaller_title_block_asks_before_values_go() {
    let Some(mut host) = Host::start() else { return };
    host.build("One", &[]);
    host.put("One", "S-01", &["value_TITLE_1=Plan", "value_TITLE_2=East"]);
    host.run("TITLEBLOCKMANAGE");
    host.all(&["button=page_revisions"]);
    for no in ["A", "B", "C"] {
        host.all(&[&format!("revision_0={no}"), "button=add_revision"]);
    }
    host.cancel();
    host.run("TITLEBLOCK");
    host.all(&["button=step_2"]);
    host.cell("Revisions");
    host.all(&["rows=2", "button=step_4", "name=Two", "place=0", "submit"]);
    assert!(host.window().is_null());
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Two", "sheet=S-01", "submit"]);
    assert!(host.problem().contains("Confirm"), "{}", host.problem());
    assert_eq!(host.insert("S-01")["block"], "One");
    host.all(&["accept_loss=1", "submit"]);
    assert!(host.window().is_null());
    assert_eq!(host.value("S-01", "TITLE_2"), "East");
    // The newest ones stay.
    assert_eq!([1, 2].map(|row| host.value("S-01", &format!("REV{row}_NO"))), ["B", "C"]);
}

#[test]
fn a_sheet_with_two_scales_says_so_in_any_language() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    host.run("MVIEW 100,100 150,150");
    host.settle();
    assert_eq!(host.views("S-01").len(), 2);
    assert_eq!(host.value("S-01", "SCALE"), "As noted");
    let insert = host.insert("S-01");
    let at = insert["properties"]["attributes"].as_array().unwrap().iter().position(|own| own["tag"] == "SCALE");
    for (shown, wrong) in [("Wie angegeben", false), ("1:50", true)] {
        host.set(&insert["handle"], &[(&format!("/attributes/{}/value", at.unwrap()), json!(shown))]);
        host.run("TITLEBLOCKMANAGE");
        host.all(&["button=page_sheets"]);
        assert_eq!(host.window()["values"]["sheets_0"].to_string().contains("Shows "), wrong);
        host.cancel();
    }
}

/// How long the steps take in a large drawing: `cargo test --release large -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn a_large_drawing() {
    let Some(mut host) = Host::start() else { return };
    let file = host.file("large.dwg");
    let mut large = CadDocument::new();
    large.header.insertion_units = 4;
    for n in 0..100_000 {
        let at = f64::from(n);
        let line = ocs_plugin_api::host::document::entities::Line::from_coords(at, 0.0, 0.0, at, 5000.0, 0.0);
        large.add_entity(ocs_plugin_api::host::document::EntityType::Line(line)).unwrap();
    }
    ocs_plugin_api::host::document::io::dwg::DwgWriter::write_to_file(&file, &large).unwrap();
    fn time<T>(what: &str, step: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let done = step();
        println!("TIME {:>8.0} ms  {what}", start.elapsed().as_secs_f64() * 1000.0);
        done
    }
    time("open the drawing", || assert_eq!(host.act(json!({"op": "open", "path": file}))["ok"], true));
    host.settle();
    let edit = |host: &mut Host, what: &str| {
        for _ in 0..2 {
            time(what, || {
                host.line([10.0, 10.0]);
                host.settle();
            });
        }
    };
    edit(&mut host, "a line, no title block (with 200 ms of waiting)");
    time("open the wizard", || host.run("TITLEBLOCK"));
    time("one edit in it", || host.all(&["left=21"]));
    time("finish", || host.all(&["button=step_4", "name=Company", "place=0", "submit"]));
    time("open Place", || host.run("TITLEBLOCKPLACE"));
    time("one edit in it", || host.all(&["name=S-01"]));
    time("place it", || host.all(&["submit"]));
    assert!(host.window().is_null());
    time("place the second", || host.put("Company", "S-02", &["value_DRAWN=TH"]));
    time("place 18 more", || {
        for n in 3..=20 {
            host.put("Company", &format!("S-{n:02}"), &[]);
        }
    });
    edit(&mut host, "a line, with title blocks (with 200 ms of waiting)");
    let view = host.views("S-01").remove(0);
    time("a viewport scale (with 200 ms of waiting)", || host.scale(&view, 73.0));
    assert_eq!(host.value("S-01", "SCALE"), "1:73");
    time("open Manage", || host.run("TITLEBLOCKMANAGE"));
    host.all(&["button=page_sheets"]);
    time("save values", || host.all(&["sheets_0=0,3,Ann", "sheets_0=19,3,Bob", "submit"]));
    host.cancel();
    host.change("Company");
    host.cell("DRAWN BY");
    host.all(&["label=Author"]);
    time("change the design of 20 sheets", || host.finish());
    time("undo it", || host.undo());
}

#[test]
fn a_title_block_that_comes_without_the_plugin_is_followed() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    // It goes, and an undo and a redo bring it back.
    for _ in 0..2 {
        host.undo();
    }
    assert!(host.query("Attribute Definition").is_empty());
    for _ in 0..2 {
        assert_eq!(host.act(json!({"op": "redo"}))["ok"], true);
        host.settle();
    }
    let view = host.views("S-01").remove(0);
    host.scale(&view, 73.0);
    assert_eq!(host.value("S-01", "SCALE"), "1:73");
    // What the plugin writes after an undo would take the redo away.
    host.undo();
    assert_eq!(host.act(json!({"op": "redo"}))["ok"], true);
    host.settle();
    assert_eq!(host.value("S-01", "SCALE"), "1:73");
}

#[test]
fn a_user_in_a_viewport_places_and_changes_title_blocks() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &["value_DRAWN=TH"]);
    host.run("MSPACE");
    host.put("Company", "S-02", &[]);
    assert_eq!(host.value("S-02", "SHEET"), "S-02");
    host.run("MSPACE");
    host.change("Company");
    host.cell("DRAWN BY");
    host.all(&["label=Author"]);
    host.finish();
    assert_eq!(host.value("S-01", "DRAWN"), "TH");
    host.act(json!({"op": "layout_set_current", "layout": "S-01"}));
    host.run("MSPACE");
    // On the sheet itself it works, or it says why and changes nothing.
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Company", "sheet=S-01", "value_DRAWN=KM", "submit"]);
    let done = host.window().is_null();
    assert!(done || host.problem().contains("Leave the viewport"), "{}", host.problem());
    if !done {
        host.cancel();
    }
    assert_eq!(host.value("S-01", "DRAWN"), if done { "KM" } else { "TH" });
    assert_eq!(host.query("Insert").len(), 2);
}

/// An old file has no scales, and the notes in a viewport follow one all the
/// same.
#[test]
fn a_drawing_without_a_scale_list_gets_a_linked_scale() {
    let Some(mut host) = Host::start() else { return };
    let file = host.file("old.dxf");
    let lines = [
        "0", "SECTION", "2", "HEADER", "9", "$ACADVER", "1", "AC1015", "9", "$INSUNITS", "70", "4",
        "9", "$MEASUREMENT", "70", "1", "0", "ENDSEC", "0", "SECTION", "2", "ENTITIES", "0", "LINE",
        "8", "0", "10", "0", "20", "0", "11", "10000", "21", "5000", "0", "ENDSEC", "0", "EOF", "",
    ];
    std::fs::write(&file, lines.join("\n")).unwrap();
    let opened = host.act(json!({"op": "open", "path": file}));
    assert_eq!(opened["ok"], true, "{opened}");
    host.settle();
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    let shown = host.value("S-01", "SCALE");
    assert_eq!(linked(&mut host, "S-01"), [shown]);
}

/// The names of the scales that the viewports of `sheet` are linked to.
fn linked(host: &mut Host, sheet: &str) -> Vec<String> {
    let views = host.views(sheet);
    let saved = host.saved();
    let name = |view: &Value| {
        let handle = view["handle"].as_str().unwrap().trim_start_matches("0x");
        let handle = Handle::new(u64::from_str_radix(handle, 16).unwrap());
        let own = saved.viewport_annotation_scale(handle).and_then(|own| saved.objects.get(&own));
        match own {
            Some(ObjectType::Scale(own)) => own.name.clone(),
            _ => "(none)".to_string(),
        }
    };
    views.iter().map(name).collect()
}

/// A list with ratios only: a drawing in feet and inches is offered the usual
/// scales of its own all the same, and they are linked.
#[test]
fn a_scale_that_the_list_lacks_is_linked_too() {
    let Some(mut host) = Host::start() else { return };
    host.run("INSUNITS 1");
    host.run("MEASUREMENT 0");
    host.line([1200.0, 600.0]);
    host.build("Company", &[]);
    let saved = host.saved();
    for own in saved.objects.values() {
        // The current one must stay.
        if let ObjectType::Scale(own) = own {
            if own.name != "1:1" {
                host.run(&format!("SCALELISTEDIT DELETE FORCE {}", own.name));
            }
        }
    }
    host.run("SCALELISTEDIT ADD 1:2");
    host.put("Company", "S-01", &[]);
    let shown = host.value("S-01", "SCALE");
    assert!(shown.ends_with("= 1'-0\""), "{shown}");
    assert_eq!(linked(&mut host, "S-01"), [shown]);
    // One that was added must not hide the others.
    host.run("TITLEBLOCKPLACE");
    host.all(&["sheet=New sheet"]);
    let offered = options(&mut host, "scale_1");
    host.cancel();
    assert!(offered.len() > 10, "{offered:?}");
    host.undo();
    // Both chosen.
    let chosen = ["1/4\" = 1'-0\"", "1-1/2\" = 1'-0\""];
    let [one, two] = chosen.map(String::from);
    host.put("Company", "S-02", &["arrange=2 side by side", &format!("scale_1={one}"), &format!("scale_2={two}")]);
    let own = linked(&mut host, "S-02");
    assert!(own.len() == 2 && own.contains(&one) && own.contains(&two), "{own:?}");
    host.undo();
    assert_eq!(host.layouts().len(), 2, "each sheet is one step");
}

#[test]
fn a_dxf_file_keeps_the_title_blocks() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Büro", &[]);
    host.put("Büro", "S-01", &["shared_0=Tower", "value_DRAWN=TH"]);
    host.reopen("a.dxf");
    assert_eq!(host.value("S-01", "PROJECT"), "Tower");
    host.change("Büro");
    host.cell("DRAWN BY");
    host.all(&["more=1", "tag=AUTHOR"]);
    host.finish();
    assert_eq!(host.value("S-01", "AUTHOR"), "TH");
    let view = host.views("S-01").remove(0);
    host.scale(&view, 73.0);
    assert_eq!(host.value("S-01", "SCALE"), "1:73");
}

/// The paper units for one unit of the model in each viewport of the drawing,
/// from left to right and then down.
fn factors(host: &mut Host) -> Vec<f64> {
    let mut all = host.query("Viewport");
    all.retain(|own| own["properties"]["id"] != 1);
    all.sort_by(|a, b| {
        let ([ax, _, _, ay], [bx, _, _, by]) = (sides(a), sides(b));
        by.round().total_cmp(&ay.round()).then(ax.total_cmp(&bx))
    });
    let own = |view: &Value, key: &str| view["properties"][key].as_f64().unwrap();
    all.iter().map(|view| own(view, "height") / own(view, "view_height")).collect()
}

fn near(own: &[f64], right: &[f64]) -> bool {
    own.len() == right.len() && own.iter().zip(right).all(|(a, b)| (a / b - 1.0).abs() < 1e-6)
}

/// The names in list `id` of the window.
fn options(host: &mut Host, id: &str) -> Vec<String> {
    fn find(value: &Value, id: &str) -> Option<Value> {
        match value {
            Value::Object(own) if own.get("id").is_some_and(|own| own == id) && own.contains_key("options") => {
                Some(own["options"].clone())
            }
            Value::Object(own) => own.values().find_map(|own| find(own, id)),
            Value::Array(own) => own.iter().find_map(|own| find(own, id)),
            _ => None,
        }
    }
    let window = host.window();
    let own = find(&window, id).unwrap_or_default();
    own.as_array().into_iter().flatten().map(|own| own.as_str().unwrap().to_string()).collect()
}

/// A page without a title block goes by the drawing, not by the program.
#[test]
fn a_sheet_without_a_title_block() {
    for (inches, page, right) in [
        (false, (297.0, 210.0), [15.0, 15.0, 282.0, 195.0]),
        (true, (279.4, 215.9), [17.7, 17.7, 261.7, 198.2].map(|mm| mm / 25.4)),
    ] {
        for opened in [false, true] {
            let Some(mut host) = Host::start() else { return };
            if inches {
                host.run("INSUNITS 1");
                host.run("MEASUREMENT 0");
            }
            host.line([100.0, 50.0]);
            let sheet = if opened {
                open_layout1(&mut host);
                "Layout1"
            } else {
                "S-01"
            };
            let before = (host.total(), host.layouts().len());
            host.run("TITLEBLOCKPLACE");
            assert_eq!(host.shown("block"), "None", "the drawing has no title block");
            if opened {
                host.all(&["sheet=Layout1"]);
            } else {
                host.all(&["sheet=New sheet", "name=S-01"]);
            }
            host.all(&["submit"]);
            assert!(host.window().is_null(), "{}", host.window()["values"]);
            assert!(host.query("Insert").is_empty());
            for (own, right) in sides(&first_view(&mut host)).iter().zip(right) {
                assert!((own - right).abs() < 1e-6, "{sheet} {inches}: {own} for {right}");
            }
            let saved = host.saved();
            let own = saved.objects.values().find_map(|own| match own {
                ObjectType::Layout(own) if own.name == sheet => Some(own),
                _ => None,
            });
            let own = own.unwrap();
            assert_eq!(own.plot_paper_units == 0, inches);
            let (w, h) = (own.paper_width.max(own.paper_height), own.paper_width.min(own.paper_height));
            assert!((w - page.0).abs() < 0.01 && (h - page.1).abs() < 0.01, "{w} x {h}");
            assert!(saved.layers.get("TITLEBLOCK").is_none());
            host.undo();
            assert_eq!((host.total(), host.layouts().len()), before);
        }
    }
}

#[test]
fn none_is_not_offered_where_a_title_block_is() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    host.run("TITLEBLOCKPLACE");
    host.all(&["sheet=New sheet"]);
    assert_eq!(options(&mut host, "block"), ["None", "Company"]);
    host.all(&["block=None", "sheet=S-01"]);
    assert_eq!(options(&mut host, "block"), ["Company"]);
    assert_eq!(host.shown("block"), "Company");
    // With nothing to do the window stays.
    host.all(&["sheet=Layout1", "block=None", "arrange=No viewport"]);
    assert_eq!(host.problem(), "Choose a title block or an arrangement of viewports.");
    host.cancel();
}

#[test]
fn four_views_have_their_own_scale_and_template() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    host.run("-LAYERSTATE SAVE S1");
    host.run("VIEWTEMPLATE FROMSTATE S1 T1");
    host.run("VIEWTEMPLATE FROMSTATE S1 \"Floor plan\"");
    host.run("VIEWTEMPLATE SCALE \"Floor plan\" 1:100");
    let before = host.total();
    host.put("Company", "S-01", &[
        "arrange=4", "template_1=T1", "scale_1=1:50", "template_2=Floor plan", "scale_3=1:200",
    ]);
    let own = factors(&mut host);
    assert!(near(&own, &[0.02, 0.01, 0.005, 0.01]), "{own:?}");
    assert_eq!(host.value("S-01", "SCALE"), "As noted");
    let views = host.views("S-01");
    for view in &views {
        assert_eq!(view["properties"]["status"]["locked"], false);
        let target = &view["properties"]["view_target"];
        assert_eq!((target["x"].as_f64(), target["y"].as_f64()), (Some(5_000.0), Some(2_500.0)));
    }
    let saved = host.saved();
    let linked = saved.entities().filter(|own| {
        let own = own.common().xdictionary_handle.and_then(|own| saved.objects.get(&own));
        matches!(own, Some(ObjectType::Dictionary(own)) if own.get("OCS_VIEW_TEMPLATE").is_some())
    });
    assert_eq!(linked.count(), 2);
    host.undo();
    assert_eq!(host.total(), before);
}

/// The scales of feet and inches have spaces and quotes in their names.
#[test]
fn views_in_feet_and_inches() {
    for in_use in [false, true] {
        let Some(mut host) = Host::start() else { return };
        host.run("INSUNITS 1");
        host.run("MEASUREMENT 0");
        host.line([1200.0, 600.0]);
        host.build("Company", &["paper=ANSI D (22.00 × 34.00 in)"]);
        let two = ["arrange=2 side by side", "scale_1=1/4\" = 1'-0\"", "scale_2=1/8\" = 1'-0\""];
        if in_use {
            // What is on the layout keeps its page in millimetres.
            open_layout1(&mut host);
            host.act(json!({"op": "entities_create", "layout": "Layout1", "entities": [{"type": "Line", "start": [0, 0], "end": [100, 50]}]}));
            place_on_layout1(&mut host, &two);
        } else {
            host.put("Company", "S-01", &two);
        }
        let own = factors(&mut host);
        let unit = if in_use { 25.4 } else { 1.0 };
        assert!(near(&own, &[unit / 48.0, unit / 96.0]), "{in_use}: {own:?}");
    }
}

#[test]
fn the_first_viewport_becomes_view_1() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    open_layout1(&mut host);
    let first = first_view(&mut host)["handle"].clone();
    place_on_layout1(&mut host, &["arrange=2 side by side"]);
    let mut views = host.views("Layout1");
    assert_eq!(views.len(), 2);
    views.sort_by(|a, b| sides(a)[0].total_cmp(&sides(b)[0]));
    assert_eq!(views[0]["handle"], first);
    host.undo();
    place_on_layout1(&mut host, &["arrange=No viewport"]);
    assert!(host.views("Layout1").is_empty());
}

#[test]
fn viewports_of_the_user_stay() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    open_layout1(&mut host);
    let view = first_view(&mut host);
    host.scale(&view, 200.0);
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Company", "sheet=Layout1"]);
    assert!(options(&mut host, "arrange").is_empty());
    // A title block or nothing: there is no viewport to make.
    host.all(&["block=None"]);
    assert_eq!(host.problem(), "Choose a title block or an arrangement of viewports.");
    host.all(&["block=Company", "submit"]);
    assert_eq!(host.value("Layout1", "SCALE"), "1:200");
}

#[test]
fn one_automatic_view_is_locked_and_a_chosen_one_is_not() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    host.put("Company", "S-02", &["scale_1=1:100"]);
    for (sheet, locked) in [("S-01", true), ("S-02", false)] {
        assert_eq!(host.views(sheet)[0]["properties"]["status"]["locked"], locked, "{sheet}");
    }
}

/// Making the viewports takes the selection, and gives it back.
#[test]
fn the_selection_of_the_user_stays() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    open_layout1(&mut host);
    host.act(json!({"op": "entities_create", "layout": "Layout1", "entities": [{"type": "Line", "start": [0, 0], "end": [100, 50]}]}));
    let line = host.query("Line").into_iter().find(|own| own["space"] != "Company").unwrap()["handle"].clone();
    let done = host.act(json!({"op": "select", "handles": [line]}));
    assert_eq!(done["ok"], true, "{done}");
    place_on_layout1(&mut host, &["arrange=2 stacked"]);
    assert_eq!(host.views("Layout1").len(), 2);
    let state = host.op(json!({"protocol": 1, "op": "state"}));
    assert_eq!(state["selection"], json!([line]));
}

#[test]
fn the_switch_is_remembered() {
    let Some(mut host) = Host::start_with(true) else { return };
    let settings = settings_file(host.dir.path());
    // As a version without the switch wrote it.
    std::fs::write(&settings, json!({"library": host.dir.path()}).to_string()).unwrap();
    host.run("TITLEBLOCKPLACE");
    assert_eq!(host.shown("auto"), json!({"Bool": true}).to_string());
    host.all(&["auto=0"]);
    host.cancel();
    host.run("TITLEBLOCKPLACE");
    assert_eq!(host.shown("auto"), json!({"Bool": false}).to_string());
    host.cancel();
    let file = std::fs::read_to_string(settings).unwrap();
    let own: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(own["library"], json!(host.dir.path()));
}

/// Closes the window that opened by itself: the channel owns no command of it,
/// and cannot press its button.
fn skip(host: &mut Host) {
    let done = host.act(json!({"op": "cancel"}));
    assert_eq!(done["ok"], true, "{done}");
    assert!(host.window().is_null());
}

#[test]
fn a_new_layout_opens_the_window() {
    let Some(mut host) = Host::start_with(true) else { return };
    host.line([10_000.0, 5_000.0]);
    host.settle();
    assert!(host.window().is_null(), "a new drawing and a line");
    host.run("-LAYOUT New Alpha");
    host.settle();
    assert_eq!(host.shown("sheet"), "Alpha");
    skip(&mut host);
    host.undo();
    assert!(host.window().is_null());
    assert_eq!(host.layouts().len(), 2);
    host.act(json!({"op": "redo"}));
    host.settle();
    assert_eq!(host.layouts().len(), 3);
    assert!(host.window().is_null(), "it is the same layout");
    host.run("-LAYOUT New Beta");
    host.settle();
    assert_eq!(host.shown("sheet"), "Beta");
    skip(&mut host);
}

#[test]
fn it_stays_closed() {
    let Some(mut host) = Host::start_with(true) else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    host.put("Company", "S-01", &[]);
    host.settle();
    let quiet = |host: &mut Host, what: &str| {
        host.settle();
        let window = host.window();
        assert!(window.is_null(), "{what}: {}", window["values"]);
    };
    quiet(&mut host, "a sheet of the window");
    host.run("-LAYOUT S Layout1");
    quiet(&mut host, "a layout that is opened first");
    host.run("-LAYOUT C S-01 S-02");
    assert_eq!(host.layouts().len(), 4, "{:?}", host.layouts());
    host.run("-LAYOUT S S-02");
    quiet(&mut host, "a copy of a sheet");
    let made = host.act(json!({"op": "layout_create", "name": "Quiet"}));
    assert_eq!(made["ok"], true, "{made}");
    quiet(&mut host, "made in the background");
    host.run("-LAYOUT S Quiet");
    quiet(&mut host, "made in the background, and opened then");
    host.reopen("a.dwg");
    quiet(&mut host, "a drawing that is opened");
    host.run("-LAYOUT S S-01");
    quiet(&mut host, "another layout of it");
    host.run("SCRIPTCOMMANDS 0");
    host.run("-LAYOUT New Off");
    quiet(&mut host, "the plugin cannot write");
    host.run("SCRIPTCOMMANDS 1");
    host.run("LAYOUTCREATEVIEWPORT 0");
    host.run("-LAYOUT New Bare");
    quiet(&mut host, "without a first viewport");
    host.run("LAYOUTCREATEVIEWPORT 1");
    host.run("TITLEBLOCKPLACE");
    host.all(&["auto=0"]);
    host.cancel();
    host.run("-LAYOUT New Last");
    quiet(&mut host, "the switch is off");
}

/// Plan Sheets makes its own viewports, also when the set is one sheet.
#[test]
fn plan_sheets_stay_closed() {
    let Some(mut host) = Host::start_with(true) else { return };
    host.line([50_000.0, 15_000.0]);
    host.settle();
    for (set, corner, sheets) in [("Two", 50_000, 2), ("One", 20_000, 1)] {
        let before = host.layouts().len();
        host.run("-LAYOUT S Model");
        let texts = ["420,297", "1:75", "10", "20", set].map(|text| json!({"kind": "text", "text": text}));
        let points = [[0, 0, 0], [corner, 15_000, 0]].map(|at| json!({"kind": "point", "point": at, "space": "wcs"}));
        host.steps("-PLANSHEETS", points.into_iter().chain(texts));
        host.settle();
        assert_eq!(host.layouts().len(), before + sheets, "{:?}", host.layouts());
        let window = host.window();
        assert!(window.is_null(), "{set}: {}", window["values"]);
    }
}

/// Section Sheets draws on its layouts and wants no viewport.
#[test]
fn section_sheets_stay_closed() {
    let Some(mut host) = Host::start_with(true) else { return };
    host.run("INSUNITS 6");
    let corners = [[-20, -30, 1], [120, -30, 1], [120, 30, 2], [-20, 30, 2]];
    let points: Vec<_> = corners.iter().map(|at| json!({"type": "Point", "location": at})).collect();
    let made = host.act(json!({"op": "entities_create", "layout": "Model", "entities": points}));
    let enter = json!({"kind": "enter"});
    let ground = json!({"kind": "selection", "handles": made["result"]["handles"]});
    host.steps("-CREATESURFACE", [ground, enter.clone(), enter.clone(), enter.clone()]);
    host.line([100.0, 0.0]);
    let line = host.query("Line").remove(0);
    let road = json!({"kind": "entity", "handle": line["handle"], "point": [0, 0, 0]});
    host.steps("CREATEALIGNMENT", [road, enter.clone(), enter]);
    host.settle();
    let before = host.layouts().len();
    let set = r#"SECTIONSHEETS ALIGNMENT "Alignment 1" SURFACE "Surface 1" COLOUR 3 CORNERS YES INTERVAL 20 LEFT 15 RIGHT 15 SCALE 200 EXAGGERATION 2 COLUMNS 2 CENTRE 100 TABLE 5 DECIMALS 3 TEXT 2 DATUM 1 PAPER 420,297 MARGIN 10 TITLEHEIGHT 20 TITLE "Road" NAME "XS""#;
    let made = host.run(set);
    assert_eq!(made["ok"], true, "{}", made["error"]);
    host.settle();
    assert!(host.layouts().len() > before, "{:?}", host.layouts());
    let window = host.window();
    assert!(window.is_null(), "{}", window["values"]);
}

/// OCS can ask for the page of a layout after the window made the sheet.
#[test]
fn a_page_setup_after_the_sheet() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &["paper=ISO A3 (297 × 420 mm)"]);
    host.put("Company", "S-01", &[]);
    host.settle();
    let scale = host.value("S-01", "SCALE");
    let before = host.page("S-01");
    let set = host.act(json!({"op": "page_setup_set", "layout": "S-01",
        "paper": "ISO_A4_(210.00_x_297.00_MM)", "orientation": "landscape", "scale": "1:1"}));
    assert_eq!(set["ok"], true, "{set}");
    host.settle();
    assert_ne!(host.page("S-01")["paper_width_mm"], before["paper_width_mm"]);
    let shown = host.value("S-01", "SCALE");
    let ratio: f64 = shown.strip_prefix("1:").unwrap_or_else(|| panic!("{shown}")).parse().unwrap();
    let view = host.views("S-01").remove(0);
    let own = |key: &str| view["properties"][key].as_f64().unwrap();
    let paper = own("height") * ratio / own("view_height");
    assert!((paper - 1.0).abs() < 1e-6, "{shown}: {view}");
    let saved = host.saved();
    let mut pages = saved.objects.values().filter_map(|own| match own {
        ObjectType::Layout(own) if own.name == "S-01" => Some(own.plot_paper_units),
        _ => None,
    });
    assert_eq!(pages.next(), Some(1), "still in millimetres");
    host.undo();
    assert_eq!(host.page("S-01"), before);
    assert_eq!(host.value("S-01", "SCALE"), scale);
    host.undo();
    assert_eq!(host.layouts().len(), 2, "the sheet goes in one step");
}

/// Writes what the page setup window of the program writes for an A4 page in
/// millimetres.
fn a4_in_millimetres(host: &mut Host, layout: &str) {
    let own = host.layouts().into_iter().find(|own| own["name"] == layout).unwrap();
    let updates = json!([
        {"path": "/plot_paper_units", "value": 1},
        {"path": "/paper_width", "value": 210.0},
        {"path": "/paper_height", "value": 297.0},
        {"path": "/paper_size", "value": "ISO_A4_(210.00_x_297.00_MM)"},
    ]);
    let set = host.act(json!({"op": "set_properties", "collection": "objects", "handle": own["handle"], "updates": updates}));
    assert_eq!(set["ok"], true, "{set}");
    host.settle();
}

/// The page setup window can still hold the page of the new layout, in the
/// other units.
#[test]
fn a_page_in_the_old_units_is_told() {
    let Some(mut host) = Host::start() else { return };
    host.run("INSUNITS 1");
    host.run("MEASUREMENT 0");
    host.line([1200.0, 600.0]);
    host.build("Company", &["paper=ANSI D (22.00 × 34.00 in)"]);
    host.put("Company", "S-01", &[]);
    host.settle();
    let manage = |host: &mut Host| {
        host.run("TITLEBLOCKMANAGE");
        host.all(&["button=page_sheets"]);
        let window = host.window().to_string();
        host.cancel();
        window
    };
    let wrong = "Sheets with a wrong scale: 1";
    assert!(!manage(&mut host).contains(wrong));
    a4_in_millimetres(&mut host, "S-01");
    let window = manage(&mut host);
    assert!(window.contains(wrong), "{window}");
}

/// A window of the program can change the page while this one is open.
#[test]
fn a_sheet_that_changed_under_the_window_is_shown_again() {
    let Some(mut host) = Host::start() else { return };
    host.line([10_000.0, 5_000.0]);
    host.build("Company", &[]);
    open_layout1(&mut host);
    let view = first_view(&mut host);
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Company", "sheet=Layout1", "arrange=2 side by side"]);
    move_view(&mut host, &view);
    let moved = sides(&first_view(&mut host));
    host.all(&["submit"]);
    assert_eq!(host.problem(), "The sheet has changed. Look at it again.");
    assert_eq!(host.query("Insert").len(), 0);
    // The viewport is one of the user now.
    assert!(options(&mut host, "arrange").is_empty());
    host.all(&["fit=0", "page=0", "submit"]);
    assert!(host.window().is_null(), "{}", host.window()["values"]);
    let views = host.views("Layout1");
    assert_eq!(views.len(), 1);
    assert_eq!(sides(&views[0]), moved);
}

/// `cargo test --test host -- --ignored an_edit --nocapture`, by hand: it
/// measures.
#[test]
#[ignore]
fn an_edit_does_not_read_the_drawing() {
    let time = |auto: bool| {
        let mut host = Host::start_with(auto)?;
        let many: Vec<Value> =
            (0..20_000).map(|n| json!({"type": "Line", "start": [n, 0], "end": [n, 9]})).collect();
        for part in many.chunks(2_000) {
            host.act(json!({"op": "entities_create", "layout": "Model", "entities": part}));
        }
        host.settle();
        let start = Instant::now();
        for n in 0..200 {
            host.line([f64::from(n), 5.0]);
        }
        host.settle();
        Some(start.elapsed().as_secs_f64())
    };
    let (Some(off), Some(on)) = (time(false), time(true)) else { return };
    eprintln!("200 lines: {off:.2} s without the window, {on:.2} s with it");
    assert!(on < off * 1.2);
}

/// Plan Sheets asks for these in turn; empty keeps what it has. Returns the
/// error at the end, or nothing.
fn plan_sheets(host: &mut Host, first: &[Value], texts: &[&str]) -> String {
    host.run("-LAYOUT S Model");
    let texts = texts.iter().map(|text| match *text {
        "" => json!({"kind": "enter"}),
        text => json!({"kind": "text", "text": text}),
    });
    let mut all: Vec<_> = first.iter().cloned().chain(texts).collect();
    let mut last = all.pop().unwrap();
    host.steps("-PLANSHEETS", all);
    last["op"] = json!("input");
    let done = host.act(last);
    host.settle();
    done["error"].as_str().unwrap_or_default().to_string()
}

/// A set "Plan" of two sheets on A3, with the margins of a title block that is
/// at the bottom.
fn two_sheets(host: &mut Host) {
    host.line([50_000.0, 15_000.0]);
    let corners = [[0, 0, 0], [50_000, 15_000, 0]];
    let corners = corners.map(|at| json!({"kind": "point", "point": at, "space": "wcs"}));
    let error = plan_sheets(host, &corners, &["420,297", "1:75", "25,15,15,60", "20", "Plan"]);
    assert_eq!(error, "");
    assert_eq!(set_sheets(host).len(), 2, "{:?}", host.layouts());
}

fn change_set(host: &mut Host, paper: &str, scale: &str) {
    assert_eq!(change_with_error(host, paper, scale), "");
}

fn change_with_error(host: &mut Host, paper: &str, scale: &str) -> String {
    plan_sheets(host, &[], &["C", "Plan", paper, scale, "", ""])
}

/// The names of the sheets of set "Plan".
fn set_sheets(host: &mut Host) -> Vec<String> {
    let all = host.layouts();
    let names = all.iter().filter_map(|own| own["name"].as_str());
    names.filter(|name| name.starts_with("Plan ")).map(str::to_string).collect()
}

/// Picks title block `id` for the set, or another one than it has. The window
/// of Plan Sheets does this, and a program without a screen has no window: the
/// file gets what the window would store.
fn pick_for_set(host: &mut Host, id: &str) {
    use ocs_plugin_api::host::document::io::dwg::DwgWriter;
    use ocs_plugin_api::host::document::xdata::XDataValue;
    use ocs_plugin_api::host::document::EntityType;
    let mut file = host.saved();
    let marked: Vec<Handle> = file
        .entities()
        .filter(|own| matches!(own, EntityType::Viewport(_)))
        .filter(|own| own.common().extended_data.get_record("OCS_PLANSHEETS").is_some())
        .map(|own| own.common().handle)
        .collect();
    assert!(!marked.is_empty());
    for handle in marked {
        let own = file.get_entity_mut(handle).unwrap().common_mut();
        let record = own.extended_data.get_record("OCS_PLANSHEETS").unwrap();
        let mut values = record.values.clone();
        // After the name and the scale of the set.
        if matches!(values[2], XDataValue::String(_)) {
            values.drain(2..4);
        }
        values.splice(2..2, [ID, id].map(|text| XDataValue::String(text.into())));
        let mut record = record.clone();
        record.values = values;
        own.extended_data.remove_record("OCS_PLANSHEETS");
        own.extended_data.add_record(record);
    }
    // Another name each time: a file that is open is not opened again.
    let path = host.file(&format!("picked-{}.dwg", host.requests));
    DwgWriter::write_to_file(&path, &file).unwrap();
    let opened = host.act(json!({"op": "open", "path": path}));
    assert_eq!(opened["ok"], true, "{opened}");
    host.settle();
}

/// The title block on each sheet of the set, which has just one.
fn on_the_set(host: &mut Host) -> Vec<Value> {
    let sheets = set_sheets(host);
    let all = host.query("Insert");
    // The key plan of a sheet is a block too.
    let all: Vec<_> = all.iter().filter(|own| !own["attributes"]["SHEET"].is_null()).collect();
    assert_eq!(all.len(), sheets.len(), "{sheets:?}: {all:?}");
    sheets.iter().map(|name| host.insert(name)).collect()
}

#[test]
fn plan_sheets_come_with_a_title_block() {
    let Some(mut host) = Host::start_with(true) else { return };
    host.build("Company", &[]);
    two_sheets(&mut host);
    pick_for_set(&mut host, "Company");
    change_set(&mut host, "", "1:40");
    let sheets = set_sheets(&mut host);
    assert!(sheets.len() >= 4, "{sheets:?}");
    // Those that were there and the new ones have the same.
    for (own, sheet) in on_the_set(&mut host).iter().zip(&sheets) {
        let at = |axis: &str| own["properties"].pointer(&format!("/insert_point/{axis}")).unwrap().as_f64().unwrap();
        assert!(at("x").abs() < 1e-6 && at("y").abs() < 1e-6, "{sheet}: {own}");
        assert_eq!(own["attributes"]["SCALE"], "1:40", "{sheet}");
        assert_eq!(host.views(sheet).len(), 1, "{sheet}: no view of the program");
    }
    let window = host.window();
    assert!(window.is_null(), "{}", window["values"]);
}

#[test]
fn one_undo_removes_the_sheets_and_their_title_blocks() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    two_sheets(&mut host);
    pick_for_set(&mut host, "Company");
    let before = host.total();
    change_set(&mut host, "", "1:40");
    let after = host.total();
    assert!(on_the_set(&mut host).len() >= 4);
    host.undo();
    assert_eq!(set_sheets(&mut host).len(), 2);
    assert_eq!(host.total(), before);
    assert_eq!(host.act(json!({"op": "redo"}))["ok"], true);
    host.settle();
    assert_eq!(host.total(), after);
    on_the_set(&mut host);
}

#[test]
fn another_title_block_takes_the_place_of_the_old_one() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.build("Other", &["button=step_1", "button=corner_block"]);
    two_sheets(&mut host);
    pick_for_set(&mut host, "Company");
    change_set(&mut host, "", "");
    let first = host.insert("Plan 01");
    let drawn = first["attributes"].as_object().unwrap().keys().any(|own| own == "DRAWN");
    assert!(drawn, "{first}");
    host.run("TITLEBLOCKPLACE");
    host.all(&["block=Company", "sheet=Plan 01", "value_DRAWN=TH", "submit"]);
    assert!(host.window().is_null(), "{}", host.window()["values"]);
    assert_eq!(host.value("Plan 01", "DRAWN"), "TH");
    pick_for_set(&mut host, "Other");
    change_set(&mut host, "", "");
    for own in on_the_set(&mut host) {
        assert_eq!(own["properties"]["block_name"], "Other", "{own}");
    }
    assert_eq!(host.value("Plan 01", "DRAWN"), "TH");
}

#[test]
fn a_title_block_the_user_moved_stays() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.build("Other", &["button=step_1", "button=corner_block"]);
    two_sheets(&mut host);
    pick_for_set(&mut host, "Company");
    change_set(&mut host, "", "");
    let own = host.insert("Plan 01")["handle"].clone();
    host.set(&own, &[("/insert_point/x", json!(3.0))]);
    pick_for_set(&mut host, "Other");
    change_set(&mut host, "", "");
    let blocks: Vec<_> =
        on_the_set(&mut host).iter().map(|own| own["properties"]["block_name"].clone()).collect();
    assert_eq!(blocks, ["Company", "Other"]);
}

#[test]
fn a_new_paper_takes_its_own_title_block() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    host.build("Small", &["paper=ISO A4 (210 × 297 mm)"]);
    two_sheets(&mut host);
    pick_for_set(&mut host, "Company");
    change_set(&mut host, "", "");
    // The one of the set does not fit the new paper, and stays where it is.
    let error = change_with_error(&mut host, "297,210", "");
    assert!(error.contains("does not have the paper size of sheet \"Plan 0"), "{error}");
    assert_eq!(host.insert("Plan 01")["properties"]["block_name"], "Company");
    pick_for_set(&mut host, "Small");
    change_set(&mut host, "", "");
    for own in on_the_set(&mut host) {
        assert_eq!(own["properties"]["block_name"], "Small", "{own}");
    }
}

#[test]
fn a_title_block_of_the_library_comes_into_the_drawing_once() {
    let Some(mut host) = Host::start() else { return };
    let folder = host.file("Büro 1");
    std::fs::create_dir(&folder).unwrap();
    host.run("TITLEBLOCK");
    host.all(&["button=step_4", "name=Büro", "to_drawing=0", "to_library=1"]);
    host.all(&[&format!("folder={}", folder.display()), "submit"]);
    assert!(host.window().is_null(), "{}", host.window()["values"]);
    two_sheets(&mut host);
    pick_for_set(&mut host, "Büro");
    change_set(&mut host, "", "1:40");
    assert!(on_the_set(&mut host).len() >= 4);
    // The set knows it by the same name when the drawing has it.
    std::fs::remove_file(folder.join("Büro.dwg")).unwrap();
    change_set(&mut host, "", "1:30");
    on_the_set(&mut host);
    let blocks = host.saved().block_records.iter().filter(|own| own.name.contains("Büro")).count();
    assert_eq!(blocks, 1);
}

#[test]
fn a_locked_layer_keeps_the_sheets() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    two_sheets(&mut host);
    pick_for_set(&mut host, "Company");
    host.run("-LAYER LOCK TITLEBLOCK ");
    let error = change_with_error(&mut host, "", "1:40");
    assert!(error.contains("Unlock and thaw layer \"TITLEBLOCK\""), "{error}");
    assert!(set_sheets(&mut host).len() >= 4);
    let all = host.query("Insert");
    assert!(all.iter().all(|own| own["attributes"]["SHEET"].is_null()), "{all:?}");
    // One undo takes the change back, and nothing before it.
    host.undo();
    assert_eq!(set_sheets(&mut host).len(), 2);
}

/// Somebody renamed the file in the library to what no block can have.
#[test]
fn a_block_that_cannot_be_made_leaves_nothing_in_the_model() {
    let Some(mut host) = Host::start() else { return };
    let folder = host.file("Library 1");
    std::fs::create_dir(&folder).unwrap();
    host.run("TITLEBLOCK");
    host.all(&["button=step_4", "name=Office", "to_drawing=0", "to_library=1"]);
    host.all(&[&format!("folder={}", folder.display()), "submit"]);
    std::fs::rename(folder.join("Office.dwg"), folder.join("Office; new.dwg")).unwrap();
    two_sheets(&mut host);
    pick_for_set(&mut host, "Office; new");
    let before = host.total();
    let error = change_with_error(&mut host, "", "");
    assert!(error.contains("could not add the title blocks"), "{error}");
    assert_eq!(host.total(), before);
}

/// How long a large set takes: `cargo test --test host -- --ignored a_large_set`.
#[test]
#[ignore = "a measurement"]
fn a_large_set() {
    let Some(mut host) = Host::start() else { return };
    host.build("Company", &[]);
    two_sheets(&mut host);
    pick_for_set(&mut host, "Company");
    let start = Instant::now();
    change_set(&mut host, "", "1:5");
    let sheets = set_sheets(&mut host).len();
    println!("{sheets} sheets with title blocks: {:?}", start.elapsed());
    // One answer of the program does not hold them all.
    let file = host.saved();
    let scales = file.entities().filter(|own| {
        use ocs_plugin_api::host::document::EntityType::Insert;
        let Insert(own) = own else { return false };
        own.attributes.iter().any(|own| own.tag == "SCALE" && own.get_value() == "1:5")
    });
    assert_eq!(scales.count(), sheets);
}

/// The program tells the plugin where the picture is clicked. The size of the
/// picture is not part of what the window tells, so this looks for the cells.
#[test]
fn cells_change_places_in_the_picture() {
    let Some(mut host) = Host::start() else { return };
    host.run("TITLEBLOCK");
    host.all(&["button=step_1", "button=corner_block", "button=step_2"]);
    let mut found: Vec<(String, String)> = Vec::new();
    for y in (10..400).step_by(15) {
        for x in (10..600).step_by(40) {
            let at = format!("{x},{y}");
            host.all(&[&format!("picture={at}")]);
            let cell = host.shown("cell");
            if found.iter().all(|(own, _)| *own != cell) {
                found.push((cell, at));
            }
        }
    }
    assert!(found.len() > 3, "{found:?}");
    let (a, b) = (found[1].clone(), found[found.len() - 1].clone());
    let drag = format!("picture={}>{}", a.1, b.1);
    host.all(&[&drag]);
    let name = |cell: &str| cell.split_once(". ").unwrap().1.to_string();
    for (at, cell) in [(&b.1, &a.0), (&a.1, &b.0)] {
        host.all(&[&format!("picture={at}")]);
        assert_eq!(name(&host.shown("cell")), name(cell));
    }
    // A drop outside changes nothing.
    host.all(&[&format!("picture={}>-9,-9", a.1), &format!("picture={}", a.1)]);
    assert_eq!(name(&host.shown("cell")), name(&b.0));
    // The other pages do not take it.
    host.all(&["button=step_1"]);
    assert_eq!(host.send(&drag)["code"], "invalid_value");
    host.cancel();
}
