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
fn load(store: &Store, section: Section, id: &str) -> DraftResult<String> {
    let (kind, body): (String, Option<String>) = store.db.query_row(
        "SELECT kind, CASE WHEN length(CAST(body AS BLOB)) <= ?3 THEN body END
         FROM items i WHERE i.section=?1 AND i.id=?2 AND i.kind<>'sensitive'
          AND NOT EXISTS (SELECT 1 FROM item_meta m,json_each(m.tags) t
              WHERE m.section=i.section AND m.id=i.id AND t.type='text' AND clip_sensitive_tag(t.value))",
        rusqlite::params![section.key(), id, MAX_BYTES as i64],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ).map_err(|_| CHANGED)?;
    let body = body.ok_or(TOO_LARGE)?;
    if !supported(section, &kind)
        || body.trim().is_empty()
        || body.contains('\0')
        || private_title(&body).is_some()
    {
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
        let mut starts = vec![0];
        let characters = if text.is_ascii() && !text.contains('\r') {
            starts.extend((PREVIEW_CHARS..text.len()).step_by(PREVIEW_CHARS));
            text.len()
        } else {
            let mut count = 0;
            for (index, (offset, _)) in text.grapheme_indices(true).enumerate() {
                if index > 0 && index % PREVIEW_CHARS == 0 {
                    starts.push(offset);
                }
                count = index + 1;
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
        let body = load(store, item.section, &item.id)?;
        if self.parts.iter().map(|v| v.body.len()).sum::<usize>() + body.len() > MAX_BYTES {
            return Err(TOO_LARGE);
        }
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
        let mut text = String::new();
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
        let text = self
            .verify(store)
            .and_then(|()| self.joined())
            .map_err(|message| anyhow::anyhow!("{}", crate::locale::ui(message)))?;
        write(&text)?;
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
        let previous = self.parts.len();
        self.parts
            .retain(|v| load(store, v.section, &v.id).is_ok_and(|body| body == v.body));
        if self.parts.len() != previous {
            self.preview = None;
            return Err(CHANGED);
        }
        Ok(())
    }
}
