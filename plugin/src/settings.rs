//! What the plugin remembers between two sessions: the folder of the library,
//! and whether its window opens for each new layout.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub library: Option<PathBuf>,
    pub open_for_new: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { library: None, open_for_new: true }
    }
}

/// The place where each system keeps the settings of a person.
fn file() -> Option<PathBuf> {
    let from = |name: &str| std::env::var_os(name).filter(|own| !own.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        from("APPDATA")?
    } else if cfg!(target_os = "macos") {
        from("HOME")?.join("Library/Application Support")
    } else {
        from("XDG_CONFIG_HOME").or_else(|| Some(from("HOME")?.join(".config")))?
    };
    Some(base.join("ocs-sheet-builder").join("settings.json"))
}

fn read_from(file: &Path) -> Settings {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

fn write_to(file: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(file, serde_json::to_string_pretty(settings)?)
}

/// The library folder, when it is there: a drive can be away.
pub fn library() -> Option<PathBuf> {
    read_from(&file()?).library.filter(|own| own.is_dir())
}

/// Changes a part of the settings, and the others stay.
fn change(file: &Path, change: impl FnOnce(&mut Settings)) {
    let mut own = read_from(file);
    change(&mut own);
    // Without it the user sets it again.
    let _ = write_to(file, &own);
}

/// Remembers the folder.
pub fn set_library(folder: &Path) {
    if let Some(file) = file() {
        change(&file, |own| own.library = Some(folder.to_path_buf()));
    }
}

/// Whether the window opens for each new layout.
pub fn opens_for_new() -> bool {
    file().is_none_or(|file| read_from(&file).open_for_new)
}

pub fn set_opens_for_new(on: bool) {
    if let Some(file) = file() {
        change(&file, |own| own.open_for_new = on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_and_a_bad_file_is_no_problem() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a").join("settings.json");
        assert_eq!(read_from(&file), Settings::default());
        let own = Settings { library: Some("C:\\Büro \"x\"".into()), open_for_new: false };
        write_to(&file, &own).unwrap();
        assert_eq!(read_from(&file), own);
        std::fs::write(&file, "{").unwrap();
        assert_eq!(read_from(&file), Settings::default());
    }

    /// A file of before the switch, and a change of one setting.
    #[test]
    fn each_setting_changes_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.json");
        std::fs::write(&file, r#"{"library": "/a"}"#).unwrap();
        assert!(read_from(&file).open_for_new);
        change(&file, |own| own.open_for_new = false);
        assert_eq!(read_from(&file), Settings { library: Some("/a".into()), open_for_new: false });
        change(&file, |own| own.library = Some("/b".into()));
        assert_eq!(read_from(&file), Settings { library: Some("/b".into()), open_for_new: false });
    }
}
