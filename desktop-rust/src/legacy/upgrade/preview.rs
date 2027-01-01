use super::*;
use serde::de::{Deserializer, IgnoredAny};

// Stream entries without retaining any clipboard body or resource contents.
#[derive(Default)]
struct Count(usize);
impl<'de> serde::Deserialize<'de> for Count {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = Count;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array")
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Count, A::Error> {
                let mut total = 0;
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    total += 1;
                }
                Ok(Count(total))
            }
        }
        d.deserialize_seq(Entries)
    }
}
#[derive(serde::Deserialize, Default)]
struct Feed {
    activities: Count,
}

impl Source {
    fn list<T: serde::de::DeserializeOwned + Default>(&self, name: &str) -> Result<T> {
        if !self.folder.join(name).try_exists()? {
            return Ok(T::default());
        }
        let f = crate::skill_packages::open_selected_child(&self.folder, name)?;
        Ok(serde_json::from_reader(BufReader::new(f))?)
    }

    fn counts(&self, remember: bool) -> Result<[i64; 4]> {
        let _pin = self
            .folder
            .try_exists()?
            .then(|| crate::skill_packages::pin_selected_directory(&self.folder))
            .transpose()?;
        self.generation()?;
        let path = self.folder.join("clipboard-history.sqlite");
        let (history, archive) = if path.is_file() {
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            db.pragma_update(None, "trusted_schema", false)?;
            let tx = db.unchecked_transaction()?;
            let history =
                tx.query_row("SELECT count(*) FROM ZCLIPBOARDRECORD", [], |r| r.get(0))?;
            let archive=if tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='ZCLIPBOARDARCHIVE')",[],|r|r.get::<_,bool>(0))? {
                tx.query_row("SELECT count(*) FROM ZCLIPBOARDARCHIVE",[],|r|r.get(0))?
            }else{0};
            (history, archive)
        } else {
            (0, 0)
        };
        let resources = self.list::<Count>("resource-library.json")?.0;
        let activity =
            if remember && !shortcuts::old_activity_disabled(&self.folder, self.preferences()) {
                self.list::<Feed>("agent-activity.json")?.activities.0
            } else {
                0
            };
        Ok([history, archive, resources as i64, activity as i64])
    }
    pub(crate) fn preview(&self, remember: bool) -> String {
        let mut text = match self.counts(remember) {
            Ok([history, archives, resources, activity]) => crate::locale::message(
                "旧库预览 · 历史 {history} · 归档 {archives} · 资源 {resources} · 动态 {activity}",
                &[
                    ("history", &history.to_string()),
                    ("archives", &archives.to_string()),
                    ("resources", &resources.to_string()),
                    ("activity", &activity.to_string()),
                ],
            ),
            Err(_) => crate::locale::ui("无法完整预览，请先检查旧版资料。").to_owned(),
        };
        if self
            .folder
            .join(crate::resource_transfer::HISTORY_FILE)
            .is_file()
        {
            text.push_str(crate::locale::ui(" · 含资源导入历史"));
        }
        text
    }
}
