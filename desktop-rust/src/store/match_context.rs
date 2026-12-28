use unicode_segmentation::UnicodeSegmentation;

pub(super) const MAX_LINE_BYTES: usize = 720;

/// Find in folded text but cut in the original. A single source character
/// can grow during lowercasing. Avoid splitting a combining mark or emoji.
pub(super) fn excerpt(text: &str, lower_query: &str) -> Option<String> {
    if text.is_empty() || lower_query.is_empty() {
        return None;
    }
    let start = text.to_lowercase().find(lower_query)?;
    let offset = if text.is_ascii() {
        start
    } else {
        let mut folded = 0;
        text.char_indices().find_map(|(i, c)| {
            folded += c.to_lowercase().map(char::len_utf8).sum::<usize>();
            (folded > start).then_some(i)
        })?
    };
    // Search backwards only over the lead-in, even on very long inputs.
    let mut cursor = unicode_segmentation::GraphemeCursor::new(offset, text.len(), true);
    let mut left = offset;
    for _ in 0..7 {
        let Some(prev) = cursor.prev_boundary(text, 0).ok()? else {
            break;
        };
        if offset - prev > 96 {
            break;
        }
        left = prev;
    }
    let mut right = left;
    for piece in text[left..].graphemes(true).take(115) {
        if right + piece.len() - left > MAX_LINE_BYTES {
            break;
        }
        right += piece.len();
    }
    if right <= offset {
        return None;
    }
    let mut s = String::new();
    if left > 0 {
        s.push('…');
    }
    s.push_str(&text[left..right].replace(['\r', '\n', '\t'], " "));
    if right < text.len() {
        s.push('…');
    }
    Some(s)
}
