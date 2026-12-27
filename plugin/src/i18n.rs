//! The words of the plugin in the language of the program.
//!
//! The source has them in English. `locales/<language>.json` maps each to its
//! translation, where `{0}` and so on are the places of the values.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

macro_rules! languages {
    ($($tag:literal),+ $(,)?) => {
        pub const LANGUAGES: &[(&str, &str)] =
            &[$(($tag, include_str!(concat!("../locales/", $tag, ".json")))),+];
    };
}

// English is in the source.
languages!(
    "ar-SA", "bg-BG", "cs-CZ", "de-DE", "el-GR", "es-ES", "fi-FI", "fr-FR", "hi-IN", "hu-HU",
    "it-IT", "ja-JP", "ko-KR", "lo-LA", "nl-NL", "pl-PL", "pt-BR", "ru-RU", "tr-TR", "uz-UZ",
    "vi-VN", "zh-CN", "zh-TW",
);

type Words = HashMap<String, String>;

/// The words of language `tag`, or of another land with the same language.
fn words_of(tag: &str) -> Words {
    let tag = tag.replace('_', "-").to_lowercase();
    let start = |tag: &str| tag.split('-').next().unwrap_or_default().to_string();
    // Chinese has two scripts, so the first one is not good enough for all.
    let traditional = ["zh-hk", "zh-mo", "zh-hant"].iter().any(|own| tag.starts_with(own));
    LANGUAGES
        .iter()
        .find(|(own, _)| own.to_lowercase() == tag)
        .or_else(|| LANGUAGES.iter().find(|(own, _)| traditional && *own == "zh-TW"))
        .or_else(|| LANGUAGES.iter().find(|(own, _)| start(&own.to_lowercase()) == start(&tag)))
        .and_then(|(_, file)| serde_json::from_str(file).ok())
        .unwrap_or_default()
}

pub fn text(english: &'static str) -> Cow<'static, str> {
    static WORDS: OnceLock<Words> = OnceLock::new();
    let words = WORDS.get_or_init(|| words_of(&ocs_plugin_api::host_language().unwrap_or_default()));
    words
        .get(english)
        .map_or(Cow::Borrowed(english), |own| Cow::Borrowed(own.as_str()))
}

/// Puts `values` in the places `{}`, `{0}`, `{1}` of `template`.
pub fn fill(template: &str, values: &[String]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    let mut next = 0;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('}').map(|end| at + end) else {
            break;
        };
        let place = rest[at + 1..end].parse().unwrap_or(next);
        next += 1;
        out.push_str(values.get(place).map_or("", String::as_str));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// `text` in the language of the program.
#[macro_export]
macro_rules! t {
    ($text:literal) => {
        $crate::i18n::text($text)
    };
}

/// `format!` in the language of the program, with places `{}` only.
#[macro_export]
macro_rules! tf {
    ($text:literal $(, $value:expr)+ $(,)?) => {
        $crate::i18n::fill(&$crate::i18n::text($text), &[$(ToString::to_string(&$value)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn places(text: &str) -> usize {
        text.matches('{').count()
    }

    /// Every text of the source.
    fn used() -> BTreeSet<String> {
        fn files(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    files(&path, found);
                } else if path.extension().is_some_and(|own| own == "rs") && !path.ends_with("i18n.rs") {
                    found.push(path);
                }
            }
        }
        let mut all = Vec::new();
        files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
        let mut texts = BTreeSet::new();
        for path in all {
            let source = std::fs::read_to_string(path).unwrap();
            for start in ["t!(", "tf!("] {
                for (at, _) in source.match_indices(start) {
                    // `assert!(` and `format!(` end the same way.
                    let before = source[..at].chars().next_back();
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let rest = source[at + start.len()..].trim_start();
                    let Some(rest) = rest.strip_prefix('"') else { continue };
                    let mut text = String::new();
                    let mut escaped = false;
                    for c in rest.chars() {
                        match (escaped, c) {
                            (false, '\\') => escaped = true,
                            (false, '"') => break,
                            _ => {
                                text.push(c);
                                escaped = false;
                            }
                        }
                    }
                    texts.insert(text);
                }
            }
        }
        texts
    }

    #[test]
    fn every_language_has_every_text() {
        let used = used();
        assert!(used.len() > 100, "{}", used.len());
        for (tag, file) in LANGUAGES {
            let words: Words = serde_json::from_str(file).unwrap();
            for text in &used {
                let own = words.get(text).unwrap_or_else(|| panic!("{tag}: {text}"));
                assert!(!own.trim().is_empty(), "{tag}: {text}");
                assert_eq!(places(own), places(text), "{tag}: {text}");
            }
            let old: Vec<_> = words.keys().filter(|own| !used.contains(*own)).collect();
            assert!(old.is_empty(), "{tag} has texts that nothing shows: {old:?}");
        }
    }

    #[test]
    fn values_go_to_their_places() {
        let values = ["a".to_string(), "{b}".to_string()];
        assert_eq!(fill("{}: {}.", &values), "a: {b}.");
        assert_eq!(fill("{1} \u{2013} {0}", &values), "{b} \u{2013} a");
    }

    #[test]
    fn a_language_of_another_land_is_found() {
        assert_eq!(words_of("de-AT"), words_of("de-DE"));
        assert_eq!(words_of("zh-HK"), words_of("zh-TW"));
        assert!(words_of("en-GB").is_empty() && words_of("xx").is_empty());
        assert!(!words_of("de-DE").is_empty());
    }
}
