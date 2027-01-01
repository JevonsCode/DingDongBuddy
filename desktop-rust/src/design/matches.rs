//! Style the safe list projection only. This code never fetches full clipboard
//! payloads or server configuration in an attempt to show a search hit.
use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) struct Matches(String, usize);

impl Matches {
    pub(crate) fn new(query: &str) -> Self {
        Self(query.trim().to_lowercase(), 30)
    }

    // Two narrow characters take roughly the width of one CJK character.
    // Keep the whole prefix if there is enough room after fixed controls.
    pub(crate) fn for_width(mut self, width: Pixels) -> Self {
        self.1 = (f32::from(width) / 6.8).floor().max(16.) as usize;
        self
    }

    pub(crate) fn contains(&self, haystack: &str) -> bool {
        !self.0.is_empty() && haystack.to_lowercase().contains(&self.0)
    }

    // Only substitute the ephemeral excerpt when neither visible line explains
    // the result. The original title, edit target and copy payload stay intact.
    pub(crate) fn resource_summary(
        &self,
        title: &str,
        summary: String,
        context: Option<&str>,
    ) -> String {
        if let Some(line) = context
            && self.contains(line)
            && !self.contains(title)
            && !self.contains(&summary)
        {
            return line.to_owned();
        }
        summary
    }

    // GPUI expects non-overlapping UTF-8 byte ranges in the ORIGINAL string.
    // Lowercase can change byte length and even turn one scalar into several.
    // Snap boundaries to whole grapheme clusters, including emoji and accents.
    fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        if self.0.is_empty() {
            return vec![];
        }
        let folded = text.to_lowercase();
        let mut hits = folded
            .match_indices(&self.0)
            .map(|(i, q)| i..i + q.len())
            .peekable();
        if hits.peek().is_none() {
            return vec![];
        }
        if text.is_ascii() {
            return hits.take(64).collect();
        }
        let mut ranges: Vec<Range<usize>> = vec![];
        let mut pos = 0;
        for (i, g) in text.grapheme_indices(true) {
            let end = pos
                + g.chars()
                    .flat_map(char::to_lowercase)
                    .map(char::len_utf8)
                    .sum::<usize>();
            if hits.peek().is_some_and(|r| r.start < end && r.end > pos) {
                if let Some(prev) = ranges.last_mut().filter(|r| r.end == i) {
                    prev.end = i + g.len();
                } else {
                    ranges.push(i..i + g.len());
                }
            }
            while hits.peek().is_some_and(|r| r.end <= end) {
                hits.next();
            }
            if hits.peek().is_none() || ranges.len() >= 64 {
                break;
            }
            pos = end;
        }
        ranges
    }

    fn excerpt(&self, text: String) -> (String, Vec<Range<usize>>) {
        let mut ranges = self.ranges(&text);
        if let Some(first) = ranges.first() {
            // Keep the hit on screen even when it occurs after a long prefix.
            let units: usize = text[..first.end]
                .graphemes(true)
                .map(|g| if g.is_ascii() { 1 } else { 2 })
                .sum();
            if units > self.1
                && let Some((left, _)) = text[..first.start].grapheme_indices(true).nth_back(4)
                && left > 0
            {
                const SKIP: &str = "…";
                for range in &mut ranges {
                    range.start = range.start - left + SKIP.len();
                    range.end = range.end - left + SKIP.len();
                }
                return (format!("{SKIP}{}", &text[left..]), ranges);
            }
        }
        (text, ranges)
    }

    pub(crate) fn line(&self, text: String, size: f32, tint: u32, p: Palette) -> Div {
        let (text, ranges) = self.excerpt(text);
        if ranges.is_empty() {
            return label(text, size, tint);
        }
        let style = HighlightStyle {
            color: Some(rgb(p.accent_hover).into()),
            font_weight: Some(FontWeight::NORMAL),
            background_color: Some(rgb(p.match_bg).into()),
            ..Default::default()
        };
        div()
            .text_size(px(size))
            .line_height(px(size + 5.))
            .text_color(rgb(tint))
            .child(StyledText::new(text).with_highlights(ranges.into_iter().map(|r| (r, style))))
    }
}

#[cfg(test)]
mod tests {
    use super::Matches;
    fn chunks(text: &str, query: &str) -> Vec<String> {
        Matches::new(query)
            .ranges(text)
            .into_iter()
            .map(|r| text[r].to_owned())
            .collect()
    }

    #[test]
    fn resource_lines_prefer_a_visible_hit_over_the_extra_excerpt() {
        let q = Matches::new("aurora");
        let line = "…see Aurora at the end";
        let hit = Some(line);
        assert_eq!(q.resource_summary("文档", "开头".into(), hit), line);
        assert_eq!(q.resource_summary("AURORA", "开头".into(), hit), "开头");
        assert_eq!(
            q.resource_summary("文档", "Aurora 项目".into(), hit),
            "Aurora 项目"
        );
        assert_eq!(
            q.resource_summary("文档", "开头".into(), Some("旧查询")),
            "开头"
        );
        assert_eq!(q.resource_summary("文档", "开头".into(), None), "开头");
    }

    #[test]
    fn matches_literal_queries_without_regex_or_ascii_case_bias() {
        assert_eq!(chunks("hello.RUST#rust", " RUST "), vec!["RUST", "rust"]);
        assert_eq!(chunks("目标[2] 🌀 测试", "[2]"), vec!["[2]"]);
        assert_eq!(chunks("ÄÖ 检查 UI", "äö"), vec!["ÄÖ"]);
        assert!(chunks("unfiltered", "  ").is_empty());
        assert!(chunks("abc", "%").is_empty());
    }

    #[test]
    fn highlights_graphemes_even_when_case_changes_length() {
        assert_eq!(chunks("İzmir, İ", "i"), vec!["İ", "i", "İ"]);
        assert_eq!(chunks("İstanbul XX", "xX"), vec!["XX"]);
        assert_eq!(chunks("小👩🏾‍💻猫", "💻"), vec!["👩🏾‍💻"]);
        assert_eq!(chunks("Cafe\u{301} ☕", "e"), vec!["e\u{301}"]);
    }

    #[test]
    fn starts_near_first_hit_and_keeps_all_original_ranges_valid() {
        let (s, ranges) = Matches::new("设计")
            .excerpt("这是一段很长很长的文本一二三四五六七八九十设计文档和设计图".into());
        assert_eq!(s, "…六七八九十设计文档和设计图");
        assert_eq!(ranges.len(), 2);
        for r in ranges {
            assert_eq!(&s[r], "设计");
        }
        let short = "来自浏览器的一段文案 north-1";
        assert_eq!(Matches::new("north-1").excerpt(short.into()).0, short);
        let raw = "a".repeat(500);
        assert_eq!(Matches::new("a").ranges(&raw).len(), 64);
    }
}
