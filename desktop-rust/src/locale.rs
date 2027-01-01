//! Localize interface copy while leaving clipboard and resource data verbatim.
mod catalog;
use crate::store::Store;
use gpui::SharedString;
use std::sync::{
    LazyLock,
    atomic::{AtomicU8, Ordering},
};

pub(crate) const KEY: &str = "dingdong.language";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Preference {
    System,
    English,
    Chinese,
    Spanish,
}

impl Preference {
    pub(crate) fn from_value(value: Option<&str>) -> Self {
        match value {
            Some("en") => Self::English,
            Some("zh") => Self::Chinese,
            Some("es") => Self::Spanish,
            _ => Self::System,
        }
    }
    fn storage_value(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::English => Some("en"),
            Self::Chinese => Some("zh"),
            Self::Spanish => Some("es"),
        }
    }
    pub(crate) fn read(store: &Store) -> Self {
        Self::from_value(store.setting(KEY).as_deref())
    }
}

#[cfg(windows)]
fn system_language() -> Preference {
    // A LANGID's low ten bits identify its primary language regardless of region.
    match unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x03ff {
        0x04 => Preference::Chinese,
        0x0a => Preference::Spanish,
        _ => Preference::English,
    }
}
#[cfg(not(windows))]
fn system_language() -> Preference {
    let os = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(std::env::var_os)
        .find(|v| !v.is_empty());
    let value = os.and_then(|v| v.into_string().ok()).unwrap_or_default();
    match value.split(['-', '_', '.']).next() {
        Some("zh") => Preference::Chinese,
        Some("es") => Preference::Spanish,
        _ => Preference::English,
    }
}

static ACTIVE: LazyLock<AtomicU8> = LazyLock::new(|| AtomicU8::new(system_language() as u8));
pub(crate) fn language_code() -> &'static str {
    match ACTIVE.load(Ordering::Acquire) {
        n if n == Preference::Chinese as u8 => "zh",
        n if n == Preference::Spanish as u8 => "es",
        _ => "en",
    }
}
fn apply(preference: Preference) {
    let language = if preference == Preference::System {
        system_language()
    } else {
        preference
    };
    ACTIVE.store(language as u8, Ordering::Release);
    gpui_component::set_locale(match language {
        Preference::Chinese => "zh-CN",
        _ => language_code(),
    });
}
pub(crate) fn load(store: &Store) {
    apply(Preference::read(store));
}
/// The startup window can appear before a large library finishes migration.
pub(crate) fn load_startup(profile: &std::path::Path) {
    use rusqlite::{Connection, OpenFlags};
    let saved = Connection::open_with_flags(
        profile.join("dingdong.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .and_then(|db| {
        db.busy_timeout(std::time::Duration::ZERO)?;
        db.query_row("SELECT value FROM settings WHERE key=?", [KEY], |row| {
            row.get::<_, String>(0)
        })
    })
    .ok();
    apply(Preference::from_value(saved.as_deref()));
}
pub(crate) fn save(store: &Store, preference: Preference) -> anyhow::Result<()> {
    persist(store, preference)?;
    apply(preference);
    Ok(())
}
fn persist(store: &Store, preference: Preference) -> anyhow::Result<()> {
    let tx = store.db.unchecked_transaction()?;
    if let Some(value) = preference.storage_value() {
        tx.execute("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [KEY,value])?;
    } else {
        tx.execute("DELETE FROM settings WHERE key=?", [KEY])?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO imported(section,id) VALUES('presentation',?)",
        [KEY],
    )?;
    tx.commit()?;
    Ok(())
}

fn for_language(code: &str, source: &'static str) -> &'static str {
    if code == "zh" {
        return source;
    }
    catalog::MESSAGES
        .binary_search_by_key(&source, |row| row.0)
        .map_or(source, |i| {
            let entry = catalog::MESSAGES[i];
            if code == "es" { entry.2 } else { entry.1 }
        })
}
pub(crate) fn ui(source: &'static str) -> &'static str {
    for_language(language_code(), source)
}

pub(crate) fn search_term(source: &str) -> Option<&'static str> {
    search_term_in(language_code(), source)
}

pub(crate) fn search_term_in(language: &str, source: &str) -> Option<&'static str> {
    let index = catalog::MESSAGES
        .binary_search_by(|row| row.0.cmp(source))
        .ok()?;
    let (zh, en, es) = catalog::MESSAGES[index];
    Some(match language {
        "zh" => zh,
        "es" => es,
        _ => en,
    })
}

/// Only compile-time UI literals enter the catalog. Owned database and user strings bypass it.
pub(crate) trait DisplayText {
    fn display(self) -> SharedString;
}
impl DisplayText for &'static str {
    fn display(self) -> SharedString {
        ui(self).into()
    }
}
impl DisplayText for String {
    fn display(self) -> SharedString {
        self.into()
    }
}
impl DisplayText for SharedString {
    fn display(self) -> SharedString {
        self
    }
}

pub(crate) fn item_count(count: usize, more: bool) -> String {
    localized_item_count(language_code(), count, more)
}

fn localized_item_count(language: &str, count: usize, more: bool) -> String {
    if count == 1 && !more {
        return for_language(language, "1 项").to_owned();
    }
    let n = format!("{count}{}", if more { "+" } else { "" });
    expand(for_language(language, "{count} 项"), &[("count", &n)])
}

pub(crate) fn message(source: &'static str, values: &[(&str, &str)]) -> String {
    expand(ui(source), values)
}
fn expand(mut template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    while let Some((head, rest)) = template.split_once('{') {
        let Some((name, following)) = rest.split_once('}') else {
            break;
        };
        out.push_str(head);
        if let Some((_, value)) = values.iter().find(|(key, _)| *key == name) {
            out.push_str(value);
        } else {
            out.push('{');
            out.push_str(name);
            out.push('}');
        }
        template = following;
    }
    out.push_str(template);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flutter_preferences_roundtrip_and_system_keeps_the_user_choice_after_reimport()
    -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let old = tempfile::tempdir()?;
        std::fs::write(
            old.path().join("shared_preferences.json"),
            r#"{"dingdong.language":"es"}"#,
        )?;
        let mut store = Store::open(root.path(), false)?;
        assert_eq!(Preference::read(&store), Preference::System);
        crate::legacy::import(&mut store, old.path())?;
        assert_eq!(
            Preference::read(&Store::reader(root.path())?),
            Preference::Spanish
        );
        persist(&store, Preference::English)?;
        assert_eq!(
            Preference::read(&Store::reader(root.path())?),
            Preference::English
        );
        persist(&store, Preference::System)?;
        assert_eq!(store.setting(KEY), None);
        crate::legacy::import(&mut store, old.path())?;
        assert_eq!(
            Preference::read(&Store::reader(root.path())?),
            Preference::System
        );
        Ok(())
    }
    #[test]
    fn item_count_distinguishes_singletons_from_partial_results() {
        assert_eq!(localized_item_count("zh", 1, false), "1 项");
        assert_eq!(localized_item_count("en", 1, false), "1 item");
        assert_eq!(localized_item_count("es", 1, false), "1 elemento");
        assert_eq!(localized_item_count("es", 2, false), "2 elementos");
        assert_eq!(localized_item_count("en", 1, true), "1+ items");
    }

    #[test]
    fn catalog_is_sorted_and_parameters_are_inserted_verbatim() {
        assert!(
            catalog::MESSAGES
                .windows(2)
                .all(|rows| rows[0].0 < rows[1].0)
        );
        assert_eq!(for_language("en", "设置"), "Settings");
        assert_eq!(for_language("es", "设置"), "Ajustes");
        assert_eq!(for_language("zh", "设置"), "设置");
        assert_eq!(String::from("设置").display().as_ref(), "设置");
        let raw = "设置 {{count}} / 中文.txt";
        assert_eq!(
            expand(
                "Project: {name} · {count}",
                &[("name", raw), ("count", "3")]
            ),
            "Project: 设置 {{count}} / 中文.txt · 3"
        );
    }
}
