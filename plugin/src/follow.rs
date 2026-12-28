//! Keeps the scale in the title blocks right while the viewports change.
//!
//! The plugin knows the scale that each layout had last. When it changes, the
//! title block that showed it shows the new one, in the undo step of the
//! change. A scale that somebody typed stays; TITLEBLOCKMANAGE tells of it.
//!
//! The program tells of every change, and reading the drawing copies all of
//! it. So the plugin first asks for the viewports only, and reads the drawing
//! when one has another scale.

use std::collections::{BTreeMap, HashMap};

use ocs_plugin_api::host::{HostApi, HostNotification};

use crate::document::entities::Viewport;
use crate::document::{Document, EntityType, Handle};
use crate::drawing::{parts, scale_tags, title_sheets};
use crate::page;
use crate::title_block::block::{self, APP};
use crate::write;

/// The most new objects that are looked at one by one.
const MOST: usize = 200;

/// What a viewport has to do with the scale of its sheet: the block of the
/// layout, whether it is on, and its scale.
type View = (Handle, bool, u64);

fn view(own: &Viewport) -> View {
    (own.common.owner_handle, !own.status.is_off, page::scale_of(own).to_bits())
}

/// What was seen of a drawing.
#[derive(Debug, Default)]
struct Seen {
    /// The scale of each layout, by its block; none without a title block in
    /// the drawing.
    scales: Option<BTreeMap<Handle, String>>,
    views: BTreeMap<Handle, View>,
    /// The program did not answer, so the next change counts in any case.
    late: bool,
}

/// By the number of the tab.
#[derive(Default)]
pub struct Follower(HashMap<u64, Seen>);

/// The values to write on each title block.
type Changes = Vec<(Handle, Vec<(String, String)>)>;

/// Whether the drawing has a title block. An error means that the program
/// does not answer now.
pub fn has_design(host: &mut dyn HostApi) -> Result<bool, String> {
    let query = format!("{{\"xdata_app\":\"{APP}\",\"limit\":1}}");
    host.query_entities(&query).map(|page| page.count > 0)
}

fn views(host: &mut dyn HostApi) -> Result<BTreeMap<Handle, View>, String> {
    let mut found = BTreeMap::new();
    let mut next = Some(0);
    while let Some(offset) = next {
        let query = format!("{{\"type\":\"Viewport\",\"offset\":{offset},\"limit\":500}}");
        let page = host.query_entities(&query)?;
        for entity in &page.entities {
            if let EntityType::Viewport(own) = entity {
                found.insert(own.common.handle, view(own));
            }
        }
        next = page.next_offset;
    }
    Ok(found)
}

impl Seen {
    fn look(document: &Document) -> Self {
        let views = document.entities().filter_map(|own| match own {
            EntityType::Viewport(own) => Some((own.common.handle, view(own))),
            _ => None,
        });
        let has = !block::designs(document).is_empty();
        Self { scales: has.then(|| scales(document)), views: views.collect(), late: false }
    }

    /// The drawing of `host` as it is now.
    ///
    /// The program can refuse the copy of the drawing and give an empty one,
    /// without an error. The small question before it tells that.
    fn read(host: &mut dyn HostApi) -> Result<Self, String> {
        Ok(match has_design(host)? {
            true => Self::look(host.document()),
            false => Self { views: views(host)?, ..Self::default() },
        })
    }

    /// Whether a change of these objects can matter.
    fn matters(
        &self,
        host: &mut dyn HostApi,
        added: &[Handle],
        others: [&[Handle]; 2],
    ) -> Result<bool, String> {
        let known = |own: &Handle| self.views.contains_key(own);
        if added.len() > MOST || others.iter().any(|own| own.iter().any(known)) {
            return Ok(true);
        }
        if added.is_empty() {
            return Ok(false);
        }
        let new = host.entities_batch(added)?;
        Ok(new.iter().flatten().any(|own| match own {
            EntityType::Viewport(_) => true,
            // It can bring the first title block of the drawing.
            EntityType::Insert(_) => self.scales.is_none(),
            _ => false,
        }))
    }

    /// Looks again, and tells what the title blocks must show now.
    fn again(&mut self, host: &mut dyn HostApi) -> Result<Changes, String> {
        if self.scales.is_some() && views(host)? == self.views {
            return Ok(Changes::new());
        }
        let has = has_design(host)?;
        let Some(old) = self.scales.as_ref().filter(|_| has) else {
            *self = Self::read(host)?;
            return Ok(Changes::new());
        };
        let document = host.document();
        let mut changes = Changes::new();
        for sheet in title_sheets(document).0 {
            let (Some(old), Some(new)) = (old.get(&sheet.owner), &sheet.scale) else { continue };
            let Some(own) = parts(document, &sheet.block).filter(|_| old != new) else { continue };
            let shown = scale_tags(&own).filter(|tag| sheet.values.get(tag) == Some(old));
            let values: Vec<_> = shown.map(|tag| (tag, new.clone())).collect();
            if !values.is_empty() {
                changes.push((sheet.insert, values));
            }
        }
        *self = Self::look(document);
        Ok(changes)
    }
}

/// The scale of each layout, by its block.
fn scales(document: &Document) -> BTreeMap<Handle, String> {
    let views = page::views(document);
    let layouts = page::layouts(document).into_iter().map(|own| own.block_record);
    layouts
        .map(|own| (own, page::sheet_scale(document, views.get(&own).map_or(&[], Vec::as_slice))))
        .collect()
}

impl Follower {
    /// Takes in what the plugin itself did.
    pub fn look(&mut self, host: &dyn HostApi) {
        self.0.insert(host.tab_id(), Seen::look(host.document()));
    }

    pub fn notified(&mut self, host: &mut dyn HostApi, notification: &HostNotification) {
        match notification {
            HostNotification::DocumentOpened { tab_id, .. }
            | HostNotification::TabActivated { tab_id }
                if !self.0.contains_key(tab_id) =>
            {
                if let Ok(seen) = Seen::read(host) {
                    self.0.insert(*tab_id, seen);
                }
            }
            HostNotification::DocumentTabClosed { tab_id, .. } => {
                self.0.remove(tab_id);
            }
            HostNotification::DocumentChangedDelta {
                tab_id,
                version,
                added,
                modified,
                deleted,
                full_refresh_required,
                ..
            } => {
                let Some(seen) = self.0.get_mut(tab_id) else {
                    if let Ok(seen) = Seen::read(host) {
                        self.0.insert(*tab_id, seen);
                    }
                    return;
                };
                let matters = match seen.late || *full_refresh_required {
                    true => Ok(true),
                    false => seen.matters(host, added, [modified, deleted]),
                };
                let changes = match matters {
                    Ok(true) => seen.again(host),
                    Ok(false) => Ok(Changes::new()),
                    Err(error) => Err(error),
                };
                seen.late = changes.is_err();
                if let Ok(changes) = changes.as_ref().map(Vec::as_slice) {
                    if !changes.is_empty() {
                        write::follow_scales(host, *tab_id, *version, changes);
                    }
                }
            }
            _ => {}
        }
    }
}
