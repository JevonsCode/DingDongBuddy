//! Bounded, aligned comparisons for linked files and saved prompt revisions.
use crate::design::{Palette, icon, label, row};
use gpui::{prelude::*, *};

// Adjacent equal or edited lines share one block. Rendering whole blocks keeps
// the two sides aligned even if long lines wrap or a paragraph is inserted.
#[derive(Debug, PartialEq)]
pub(crate) struct DiffBlock {
    left: String,
    right: String,
    has_left: bool,
    has_right: bool,
    pub(crate) equal: bool,
}

pub(crate) fn compare_text(left: &str, right: &str) -> Vec<DiffBlock> {
    // The file picker commonly reads CRLF while the embedded editor uses LF.
    // Compare logical lines without rewriting either version.
    fn lines(text: &str) -> Vec<&str> {
        text.split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .collect()
    }
    let left = lines(left);
    let right = lines(right);
    let (m, n) = (left.len(), right.len());
    let mut blocks = Vec::new();
    let mut emit = |a: std::ops::Range<usize>, b: std::ops::Range<usize>, equal| {
        if !a.is_empty() || !b.is_empty() {
            blocks.push(DiffBlock {
                has_left: !a.is_empty(),
                has_right: !b.is_empty(),
                left: left[a].join("\n"),
                right: right[b].join("\n"),
                equal,
            });
        }
    };
    // Bound work on tiny-line or machine-generated files. For a very large
    // diff retain the common context and show the complete edited region.
    if m.max(n) > 256 {
        let common = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
        let end = left[common..]
            .iter()
            .rev()
            .zip(right[common..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        emit(0..common, 0..common, true);
        emit(common..m - end, common..n - end, false);
        emit(m - end..m, n - end..n, true);
        return blocks;
    }
    let mut matches = vec![vec![0u16; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            matches[i][j] = if left[i] == right[j] {
                1 + matches[i + 1][j + 1]
            } else {
                matches[i + 1][j].max(matches[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < m || j < n {
        let (a, b) = (i, j);
        while i < m && j < n && left[i] == right[j] {
            i += 1;
            j += 1;
        }
        emit(a..i, b..j, true);
        let (a, b) = (i, j);
        while (i < m || j < n) && (i == m || j == n || left[i] != right[j]) {
            if j == n || i < m && matches[i + 1][j] >= matches[i][j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        emit(a..i, b..j, false);
    }
    blocks
}

pub(crate) fn version_title(title: &'static str, glyph: &'static str, p: Palette) -> Div {
    row()
        .flex_1()
        .min_w_0()
        .gap(px(8.))
        .px(px(14.))
        .h(px(40.))
        .bg(rgb(p.bg))
        .child(icon(
            glyph,
            if glyph == "circle-check" {
                p.success
            } else {
                p.sub
            },
            16.,
        ))
        .child(
            label(title, 13., p.ink)
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1()
                .min_w_0()
                .line_clamp(1)
                .text_ellipsis(),
        )
}

pub(crate) fn comparison_block(chunk: &DiffBlock, incoming: bool, p: Palette) -> Div {
    let pane = |text: &str, present: bool, added: bool| {
        let changed = !chunk.equal && present;
        let fill = if added { p.success_bg } else { p.danger_bg };
        let ink = if added { p.success } else { p.danger };
        row()
            .items_start()
            .min_w_0()
            .flex_1()
            .px(px(9.))
            .py(px(7.))
            .gap(px(5.))
            .when(changed, |v| v.bg(rgb(fill)))
            .child(
                label(
                    if !changed {
                        ""
                    } else if added {
                        "+"
                    } else {
                        "−"
                    },
                    15.,
                    ink,
                )
                .w(px(15.))
                .flex_shrink_0()
                .font_weight(FontWeight::BOLD)
                .text_center(),
            )
            .child(
                label(text.to_owned(), 14., p.ink)
                    .line_height(px(23.))
                    .min_w_0()
                    .flex_1(),
            )
    };
    div()
        .flex()
        .flex_row()
        .w_full()
        .flex_shrink_0()
        .child(pane(&chunk.left, chunk.has_left, incoming))
        .child(div().w(px(1.)).flex_shrink_0().bg(rgb(p.divider)))
        .child(pane(&chunk.right, chunk.has_right, !incoming))
}

#[cfg(test)]
mod tests {
    use super::compare_text;
    #[test]
    fn diff_keeps_the_context_of_insertions_removals_and_edits() {
        let parts = compare_text(
            "common\nnew\nshared\nend",
            "common\nold\nshared\nremoved\nend",
        );
        assert_eq!(parts.len(), 5);
        assert!(parts[0].equal && parts[2].equal && parts[4].equal);
        assert!(!parts[1].equal && !parts[3].equal);
        assert_eq!(parts[1].left, "new");
        assert_eq!(parts[1].right, "old");
        assert_eq!(parts[3].left, "");
        assert_eq!(parts[3].right, "removed");
        let parts = compare_text("new\nA\nB\nC", "A\nB\nC");
        assert_eq!(parts[0].left, "new");
        assert_eq!(parts[0].right, "");
        assert_eq!(parts[1].left, "A\nB\nC");
    }

    #[test]
    fn mixed_line_endings_do_not_obscure_actual_changes_or_blank_lines() {
        let diff = compare_text("Title\r\nNew\r\nBody\r\n\r\nEnd", "Title\nOld\nBody\nEnd");
        assert_eq!(diff.len(), 5);
        assert!(diff[0].equal && diff[2].equal && diff[4].equal);
        assert_eq!(diff[1].left, "New");
        assert_eq!(diff[1].right, "Old");
        assert!(diff[3].has_left && !diff[3].has_right);
        assert!(diff[3].left.is_empty());
    }

    #[test]
    fn large_previews_keep_the_entire_changed_region_in_a_single_block() {
        let head = "A\n".repeat(400);
        let parts = compare_text(&format!("{head}one\ntwo\nend"), &format!("{head}old\nend"));
        assert_eq!(parts.len(), 3);
        assert!(parts[0].equal && parts[2].equal);
        assert_eq!(parts[1].left, "one\ntwo");
        assert_eq!(parts[1].right, "old");
        assert_eq!(compare_text(&head, &head).len(), 1);
    }
}
