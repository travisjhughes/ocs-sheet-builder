//! Sheet Builder, a plugin for Open CAD Studio.

// `export_plugin!` of the program makes such a function.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

#[macro_use]
mod i18n;
mod commands;
mod drawing;
mod entry;
mod follow;
mod form;
mod frames;
mod library;
mod logo;
mod manage;
mod newcomer;
mod page;
mod paper;
mod picture;
mod place;
mod preview;
mod settings;
mod sheets;
mod strip;
mod title_block;
mod wizard;
mod wizard_view;
mod write;

pub(crate) use ocs_plugin_api::host::document;

use std::sync::{Mutex, PoisonError};

use ocs_plugin_api::dialog::DialogControl;
use ocs_plugin_api::host::{BuiltinPlugin, HostApi, HostNotification};
use ocs_plugin_api::manifest::{ApiVersion, PluginManifest};
use ocs_plugin_api::ribbon::{CadModule, IconKind, ModuleEvent, RibbonGroup, RibbonItem, ToolDef};

use crate::form::{danger, group, note, Form};
use crate::title_block::change::Join;

// Keep these fields the same as in `plugin.toml`.
static MANIFEST: PluginManifest = PluginManifest {
    id: "opencad.sheet_builder",
    name: "Sheet Builder",
    version: env!("CARGO_PKG_VERSION"),
    description: "Sets up sheets: builds title blocks with borders, places and fills them, and keeps them right",
    api_version: ApiVersion::CURRENT,
    ribbon_order: 60,
    xdata_apps: &["OCS_TITLEBLOCK"],
    command_prefixes: &["TITLEBLOCK"],
};

/// The controls that ask what happens to the values on the sheets.
fn questions<M: Clone + Send + 'static>(
    form: &mut Form<M>,
    joins: Vec<(Join, Option<String>)>,
    losses: Vec<String>,
    accepted: bool,
    join: fn(String, String) -> M,
    accept: fn(bool) -> M,
) -> Vec<DialogControl> {
    let mut lists = Vec::new();
    for (n, (own, chosen)) in joins.into_iter().filter(|own| own.0.values.len() > 1).enumerate() {
        let options = own.values.iter().map(|own| (own.clone(), own.clone())).collect();
        let label = tf!("{} for all sheets", own.prompt);
        lists.push(form.choice(&format!("join_{n}"), &label, options, chosen.as_ref(), |value| {
            join(own.property.clone(), value)
        }));
    }
    let mut parts = Vec::new();
    if !lists.is_empty() {
        parts.push(group("joins", None, lists));
    }
    if !losses.is_empty() {
        parts.push(danger(t!("These values have no cell any more:")));
        parts.extend(losses.into_iter().map(note));
        parts.push(form.check("accept_loss", &t!("Remove them"), accepted, Some(accept)));
    }
    parts
}

struct Module {
    title: &'static str,
    groups: Vec<RibbonGroup>,
}

impl Module {
    fn new() -> Self {
        // The ribbon wants words that live as long as the program. It is made
        // a few times at most.
        let word = |own: std::borrow::Cow<'static, str>| -> &'static str {
            match own {
                std::borrow::Cow::Borrowed(own) => own,
                std::borrow::Cow::Owned(own) => own.leak(),
            }
        };
        let tool = |id: &'static str, label, icon: &'static [u8]| {
            RibbonItem::LargeTool(ToolDef {
                id,
                label: word(label),
                icon: IconKind::Svg(icon),
                event: ModuleEvent::Command(id.to_string()),
            })
        };
        let tools = vec![
            tool("TITLEBLOCK", t!("Title block"), include_bytes!("../assets/title_block.svg")),
            tool(
                "TITLEBLOCKPLACE",
                t!("Set up a sheet"),
                include_bytes!("../assets/title_block_place.svg"),
            ),
            tool(
                "TITLEBLOCKMANAGE",
                t!("Manage title blocks"),
                include_bytes!("../assets/title_block_manage.svg"),
            ),
        ];
        // The name of the plugin is the same in every language.
        let group = RibbonGroup { title: word(t!("Title Blocks")), tools };
        Self { title: MANIFEST.name, groups: vec![group] }
    }
}

impl CadModule for Module {
    fn id(&self) -> &'static str {
        "sheet_builder"
    }
    fn title(&self) -> &'static str {
        self.title
    }
    fn ribbon_groups(&self) -> &[RibbonGroup] {
        &self.groups
    }
}

#[derive(Default)]
struct TitleBlocks {
    waiting: commands::Waiting,
    follower: Mutex<follow::Follower>,
    newcomers: Mutex<newcomer::Newcomers>,
    files: library::Cache,
}

/// Looks at the layouts of the drawing in front, and tells for which one the
/// window opens.
fn look(newcomers: &mut newcomer::Newcomers, host: &dyn HostApi) -> Option<String> {
    let layouts = page::layouts(host.document()).into_iter();
    let layouts: Vec<_> = layouts.map(|own| (own.handle, own.name.clone())).collect();
    newcomers.look(host.tab_id(), &layouts, &commands::current(host))
}

impl BuiltinPlugin for TitleBlocks {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }
    fn ribbon(&self) -> Box<dyn CadModule> {
        Box::new(Module::new())
    }
    fn dispatch(&self, host: &mut dyn HostApi, cmd: &str) -> bool {
        let ours = commands::run(host, &self.waiting, cmd);
        if ours {
            self.follower.lock().unwrap_or_else(PoisonError::into_inner).look(host);
            // Those of the plugin are finished already.
            look(&mut self.newcomers.lock().unwrap_or_else(PoisonError::into_inner), host);
        }
        ours
    }
    fn declarations(&self) -> Option<&'static str> {
        Some(r#"{ "sheet_setup": true }"#)
    }
    fn sheet_setups(
        &mut self,
        host: &mut dyn HostApi,
        request: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let folder = settings::library();
        sheets::setups(host.document(), folder.as_deref(), &mut self.files, request)
    }
    fn on_sheets_made(
        &mut self,
        host: &mut dyn HostApi,
        request: &serde_json::Value,
    ) -> Result<(), String> {
        let folder = settings::library();
        let lines = sheets::draw(host, folder.as_deref(), &mut self.files, request);
        self.follower.get_mut().unwrap_or_else(PoisonError::into_inner).look(host);
        // These layouts have what they need.
        look(self.newcomers.get_mut().unwrap_or_else(PoisonError::into_inner), host);
        lines?.iter().for_each(|line| host.push_info(line));
        Ok(())
    }
    fn on_notification_with_host(
        &mut self,
        host: &mut dyn HostApi,
        _command_id: Option<u64>,
        notification: HostNotification,
    ) {
        let follower = self.follower.get_mut().unwrap_or_else(PoisonError::into_inner);
        follower.notified(host, &notification);
        let newcomers = self.newcomers.get_mut().unwrap_or_else(PoisonError::into_inner);
        match notification {
            HostNotification::DocumentTabClosed { tab_id, .. } => newcomers.closed(tab_id),
            HostNotification::DocumentChangedDelta { tab_id, mut added, modified, .. }
                if tab_id == host.tab_id()
                    && newcomers.asks(tab_id, &commands::current(host)) =>
            {
                if let Some(layout) = look(newcomers, host) {
                    added.extend(modified);
                    commands::greet(host, &self.waiting, &layout, &added);
                }
            }
            _ => {}
        }
    }
}

ocs_plugin_api::export_plugin!(TitleBlocks::default());
