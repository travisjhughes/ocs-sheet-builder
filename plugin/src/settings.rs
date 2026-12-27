//! What the plugin remembers between two sessions: the folder of the library.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub library: Option<PathBuf>,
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
    Some(base.join("ocs-title-block-builder").join("settings.json"))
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

/// Remembers the folder. Without it the user picks the folder again.
pub fn set_library(folder: &Path) {
    if let Some(file) = file() {
        let _ = write_to(&file, &Settings { library: Some(folder.to_path_buf()) });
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
        let own = Settings { library: Some("C:\\Büro \"x\"".into()) };
        write_to(&file, &own).unwrap();
        assert_eq!(read_from(&file), own);
        std::fs::write(&file, "{").unwrap();
        assert_eq!(read_from(&file), Settings::default());
    }
}
