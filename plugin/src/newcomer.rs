//! Finds the layout that the user just made, for the window that opens by
//! itself.

use std::collections::{HashMap, HashSet};

use crate::document::Handle;

/// What was seen of a drawing.
#[derive(Debug, Default)]
struct Seen {
    /// All layouts since the tab opened, also those that are gone: a layout
    /// that comes back with undo or redo is no new one.
    layouts: HashSet<Handle>,
    /// The layout that was on the screen last.
    current: String,
}

/// By the number of the tab.
#[derive(Debug, Default)]
pub struct Newcomers(HashMap<u64, Seen>);

impl Newcomers {
    /// Whether the drawing must be read: another layout is on the screen than
    /// at the last look. To read it copies all of it, which is too slow for
    /// each change.
    pub fn asks(&self, tab: u64, current: &str) -> bool {
        self.0.get(&tab).is_none_or(|own| own.current != current)
    }

    /// Takes in the layouts of the drawing. The one to open the window for is
    /// the only new one, and it is on the screen. The first look at a drawing
    /// finds none.
    pub fn look(
        &mut self,
        tab: u64,
        layouts: &[(Handle, String)],
        current: &str,
    ) -> Option<String> {
        // The program can refuse the copy of the drawing, and gives an empty
        // one without an error.
        if layouts.is_empty() {
            return None;
        }
        let first = !self.0.contains_key(&tab);
        let own = self.0.entry(tab).or_default();
        own.current = current.to_string();
        let mut new = layouts.iter().filter(|(handle, _)| own.layouts.insert(*handle));
        let found = new.next().filter(|_| !first);
        // All others are taken in here too.
        let more = new.count() > 0;
        found.filter(|(_, name)| !more && name == current).map(|(_, name)| name.clone())
    }

    pub fn closed(&mut self, tab: u64) {
        self.0.remove(&tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAB: u64 = 7;

    fn all(names: &[(u64, &str)]) -> Vec<(Handle, String)> {
        names.iter().map(|(handle, name)| (Handle::new(*handle), name.to_string())).collect()
    }

    /// A drawing with one layout that was looked at.
    fn known() -> Newcomers {
        let mut own = Newcomers::default();
        assert!(own.asks(TAB, "Model"));
        assert_eq!(own.look(TAB, &all(&[(1, "A")]), "A"), None, "it was there");
        own
    }

    #[test]
    fn a_new_layout_on_the_screen_is_found_once() {
        let mut own = known();
        let now = all(&[(1, "A"), (2, "B")]);
        assert!(own.asks(TAB, "B"));
        assert_eq!(own.look(TAB, &now, "B").as_deref(), Some("B"));
        assert!(!own.asks(TAB, "B"));
        assert_eq!(own.look(TAB, &now, "B"), None);
        // Another drawing knows nothing of it.
        assert!(own.asks(TAB + 1, "B"));
    }

    #[test]
    fn one_made_in_the_background_stays_quiet() {
        let mut own = known();
        let now = all(&[(1, "A"), (2, "B")]);
        assert_eq!(own.look(TAB, &now, "A"), None);
        assert!(own.asks(TAB, "B"));
        assert_eq!(own.look(TAB, &now, "B"), None);
    }

    #[test]
    fn a_set_of_layouts_stays_quiet() {
        let mut own = known();
        let now = all(&[(1, "A"), (2, "B"), (3, "C")]);
        assert_eq!(own.look(TAB, &now, "C"), None);
        assert_eq!(own.look(TAB, &now, "B"), None);
    }

    #[test]
    fn undo_and_redo_stay_quiet() {
        let mut own = known();
        let (before, after) = (all(&[(1, "A")]), all(&[(1, "A"), (2, "B")]));
        assert!(own.look(TAB, &after, "B").is_some());
        assert_eq!(own.look(TAB, &before, "A"), None);
        assert_eq!(own.look(TAB, &after, "B"), None);
    }

    /// The program can refuse the copy of the drawing.
    #[test]
    fn an_empty_list_is_no_look() {
        let mut own = Newcomers::default();
        assert_eq!(own.look(TAB, &[], "A"), None);
        assert!(own.asks(TAB, "A"));
        assert_eq!(own.look(TAB, &all(&[(1, "A")]), "A"), None);
        assert_eq!(own.look(TAB, &[], "B"), None);
        assert!(own.asks(TAB, "B"));
        assert!(own.look(TAB, &all(&[(1, "A"), (2, "B")]), "B").is_some());
        own.closed(TAB);
        assert_eq!(own.look(TAB, &all(&[(9, "Z")]), "Z"), None);
    }
}
