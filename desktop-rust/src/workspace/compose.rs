//! Ordered, in-memory text selection. List cards contain only a short preview;
//! resolve the original by (section, id) and recheck it before copying.
#[cfg(test)]
mod tests;
mod view;

use crate::{
    classify::private_title,
    store::{Item, Section, Store},
};
use gpui::SharedString;
use unicode_segmentation::UnicodeSegmentation;

// Keep synchronous preview and reorder work bounded, even with large files
// copied as text. The clipboard always gets the complete approved selection.
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_PARTS: usize = 100;
const PREVIEW_CHARS: usize = 4096;

const UNSUPPORTED: &str = "只能拼接非敏感文本";
const CHANGED: &str = "有条目已变更或移除，请重新选择";
const RETRY: &str = "暂时无法核对拼接内容，请稍后重试。";
const TOO_LARGE: &str = "拼接最多支持 100 段、4 MB 文本";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Separator {
    #[default]
    Line,
    Paragraph,
    Space,
    None,
    Numbered,
}

impl Separator {
    fn between(self) -> &'static str {
        match self {
            Self::Line | Self::Numbered => "\n",
            Self::Paragraph => "\n\n",
            Self::Space => " ",
            Self::None => "",
        }
    }
}

struct Segment {
    section: Section,
    id: String,
    title: String,
    body: String,
}

fn supported(section: Section, kind: &str) -> bool {
    matches!(section, Section::Clipboard | Section::Archive)
        && matches!(
            kind,
            "text" | "code" | "json" | "command" | "url" | "email" | "path"
        )
}

pub(super) fn eligible(item: &Item) -> bool {
    supported(item.section, &item.kind)
}

type DraftResult<T> = Result<T, &'static str>;

/// Never read a newly protected item's text into the draft, even if the
/// virtualized card predates a change in another window.
fn load(store: &Store, item: &Item, remaining: usize) -> DraftResult<String> {
    let tx = store.db.unchecked_transaction().map_err(|_| CHANGED)?;
    crate::store::clipboard_edit::check_card(&tx, item).map_err(|_| CHANGED)?;
    let body: Option<String> = tx
        .query_row(
            "SELECT CASE WHEN octet_length(body) <= ?3 THEN body END
         FROM items WHERE section=?1 AND id=?2",
            rusqlite::params![item.section.key(), item.id, remaining as i64],
            |r| r.get(0),
        )
        .map_err(|_| CHANGED)?;
    tx.commit().map_err(|_| CHANGED)?;
    let body = body.ok_or(TOO_LARGE)?;
    if body.trim().is_empty() || body.contains('\0') || private_title(&body).is_some() {
        return Err(UNSUPPORTED);
    }
    Ok(body)
}

#[derive(Default)]
pub(super) struct Composer {
    parts: Vec<Segment>,
    separator: Separator,
    preview: Option<Preview>,
    order_scroll: gpui::ScrollHandle,
    result_scroll: gpui::ScrollHandle,
}

struct Preview {
    text: SharedString,
    source: SharedString,
    starts: Vec<usize>,
    page: usize,
    characters: usize,
}

impl Preview {
    // Retain page starts, not a second set of full text fragments. Layout
    // only has to measure one page even for the 4 MiB draft limit.
    fn new(text: String) -> Self {
        // Prefer a whole line near the page boundary. Never trim the delimiter
        // or split a grapheme to do so, even on a very long single line.
        const LOOKBACK: usize = PREVIEW_CHARS / 16;
        let mut starts = vec![0];
        let characters = if text.is_ascii() && !text.contains('\r') {
            let mut start = 0;
            while start + PREVIEW_CHARS < text.len() {
                let end = start + PREVIEW_CHARS;
                let tail = end - LOOKBACK;
                start = text[tail..end].rfind('\n').map_or(end, |i| tail + i + 1);
                starts.push(start);
            }
            text.len()
        } else {
            let mut count = 0;
            let mut start = 0;
            let mut line = (0, 0);
            for (index, (offset, cluster)) in text.grapheme_indices(true).enumerate() {
                if index - start == PREVIEW_CHARS {
                    let next = if index - line.0 < LOOKBACK {
                        line
                    } else {
                        (index, offset)
                    };
                    start = next.0;
                    starts.push(next.1);
                }
                count = index + 1;
                if cluster.ends_with('\n') {
                    line = (count, offset + cluster.len());
                }
            }
            count
        };
        let source: SharedString = text.into();
        let mut preview = Self {
            text: source.clone(),
            source,
            starts,
            page: 0,
            characters,
        };
        if preview.starts.len() > 1 {
            preview.goto(0);
        }
        preview
    }

    fn goto(&mut self, page: usize) {
        let Some(&start) = self.starts.get(page) else {
            return;
        };
        let end = self
            .starts
            .get(page + 1)
            .copied()
            .unwrap_or(self.source.len());
        self.page = page;
        self.text = self.source[start..end].to_owned().into();
    }
}

#[derive(Clone, Copy)]
enum Edit {
    Up,
    Down,
    Remove,
    MoveTo(usize),
}

impl Composer {
    pub(super) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub(super) fn position(&self, item: &Item) -> Option<usize> {
        self.parts
            .iter()
            .position(|v| v.section == item.section && v.id == item.id)
    }

    pub(super) fn reviewing(&self) -> bool {
        self.preview.is_some()
    }

    fn toggle(&mut self, store: &Store, item: &Item) -> DraftResult<()> {
        self.preview = None;
        if let Some(i) = self.position(item) {
            self.parts.remove(i);
            return Ok(());
        }
        if !eligible(item) {
            return Err(UNSUPPORTED);
        }
        if self.parts.len() >= MAX_PARTS {
            return Err(TOO_LARGE);
        }
        let used = self.parts.iter().map(|v| v.body.len()).sum::<usize>();
        let body = load(store, item, MAX_BYTES - used)?;
        self.parts.push(Segment {
            section: item.section,
            id: item.id.clone(),
            title: crate::classify::title(&body),
            body,
        });
        Ok(())
    }

    fn joined(&self) -> DraftResult<String> {
        if self.parts.is_empty() {
            return Err("请先选择文字");
        }
        let mut text = String::with_capacity(
            self.parts.iter().map(|p| p.body.len()).sum::<usize>()
                + self.separator.between().len() * (self.parts.len() - 1),
        );
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                text.push_str(self.separator.between());
            }
            if self.separator == Separator::Numbered {
                text.push_str(&format!("{}. ", i + 1));
            }
            text.push_str(&part.body);
        }
        // Separators and generated ordinals also count toward the copy budget.
        if text.len() > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        // Two individually harmless fragments can form a secret when joined.
        if private_title(&text).is_some() {
            return Err(UNSUPPORTED);
        }
        Ok(text)
    }

    fn copy_to(
        &mut self,
        store: &Store,
        write: impl FnOnce(&str) -> anyhow::Result<()>,
    ) -> anyhow::Result<usize> {
        let error = |message| anyhow::anyhow!("{}", crate::locale::ui(message));
        self.verify(store).map_err(error)?;
        // Mutations either rebuild or invalidate preview. Its source is the
        // exact approved string, including all pages and generated ordinals.
        if let Some(preview) = &self.preview {
            write(&preview.source)?;
        } else {
            write(&self.joined().map_err(error)?)?;
        }
        Ok(self.parts.len())
    }

    fn set_separator(&mut self, next: Separator) -> DraftResult<()> {
        let previous = self.separator;
        self.separator = next;
        if let Err(error) = self.preview() {
            self.separator = previous;
            self.preview()?;
            return Err(error);
        }
        Ok(())
    }

    fn preview(&mut self) -> DraftResult<()> {
        self.preview = None;
        let text = self.joined()?;
        self.result_scroll.set_offset(gpui::Point::default());
        self.preview = Some(Preview::new(text));
        Ok(())
    }

    fn turn_page(&mut self, page: usize) {
        if let Some(view) = &mut self.preview
            && page < view.starts.len()
        {
            view.goto(page);
            self.result_scroll.set_offset(gpui::Point::default());
        }
    }

    fn edit(&mut self, index: usize, action: Edit) -> DraftResult<()> {
        if index >= self.parts.len() {
            return Ok(());
        }
        let mut removed = None;
        let dest = match action {
            Edit::Remove => {
                removed = Some(self.parts.remove(index));
                if self.parts.is_empty() {
                    self.preview = None;
                    return Ok(());
                }
                index.min(self.parts.len() - 1)
            }
            Edit::Up if index > 0 => index - 1,
            Edit::Down if index + 1 < self.parts.len() => index + 1,
            Edit::MoveTo(dest) if dest != index && dest < self.parts.len() => dest,
            _ => return Ok(()),
        };
        if removed.is_none() {
            let part = self.parts.remove(index);
            self.parts.insert(dest, part);
        }
        // A deletion or move can bring fragments of sensitive text together.
        // If the composed result is unsafe, restore the last safe ordering.
        if let Err(error) = self.preview() {
            let part = removed.unwrap_or_else(|| self.parts.remove(dest));
            self.parts.insert(index, part);
            self.preview()?;
            return Err(error);
        }
        self.order_scroll.scroll_to_item(dest);
        Ok(())
    }

    fn verify(&mut self, store: &Store) -> DraftResult<()> {
        if self.parts.is_empty() {
            return Ok(());
        }
        let valid = self.current_parts(store).map_err(|_| {
            self.preview = None;
            RETRY
        })?;
        let previous = self.parts.len();
        let mut keep = valid.into_iter();
        self.parts.retain(|_| keep.next().unwrap_or(false));
        if self.parts.len() != previous {
            self.preview = None;
            return Err(CHANGED);
        }
        Ok(())
    }

    // One snapshot for the module switch and the entire selection. Only keys
    // and byte lengths cross the JSON boundary. Compare SQLite's borrowed bytes
    // to already approved text before advancing the cursor, without cloning or
    // reclassifying each body. Every missing or protected slot stays false.
    fn current_parts(&self, store: &Store) -> anyhow::Result<[bool; MAX_PARTS]> {
        let keys = self
            .parts
            .iter()
            .map(|v| (v.section.key(), &v.id, v.body.len()))
            .collect::<Vec<_>>();
        let mut valid = [false; MAX_PARTS];
        let tx = store.db.unchecked_transaction()?;
        if !crate::clipboard_mode::Modules::read(&tx)?.clipboard {
            return Ok(valid);
        }
        let sql = format!(
            "SELECT k.key, c.kind, i.body
             FROM json_each(?1) k
             JOIN list_cards c ON c.section=json_extract(k.value,'$[0]') AND c.id=json_extract(k.value,'$[1]')
             JOIN items i ON i.section=c.section AND i.id=c.id
             WHERE c.kind <> 'sensitive' AND octet_length(i.body)=json_extract(k.value,'$[2]')
               AND {} AND {}",
            Store::CLIP_PROJECTION_READY, Store::CURRENT_CLIP_CARD
        );
        {
            let mut stmt = tx.prepare_cached(&sql)?;
            let mut rows = stmt.query([serde_json::to_string(&keys)?])?;
            while let Some(row) = rows.next()? {
                let index = row.get::<_, u32>(0)? as usize;
                let part = &self.parts[index];
                valid[index] = supported(part.section, row.get_ref(1)?.as_str()?)
                    && matches!(row.get_ref(2)?, rusqlite::types::ValueRef::Text(body) if body == part.body.as_bytes());
            }
        }
        tx.commit()?;
        Ok(valid)
    }
}
