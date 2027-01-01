use super::*;
use crate::locale::ui;
use gpui_component::tooltip::Tooltip;

/// Use the exact same widths and order for both the header and virtualized rows.
/// The title absorbs remaining space. Keep the enable switch at every width.
#[derive(Clone, Copy)]
pub(super) struct Columns {
    pub kind: bool,
    pub scope: bool,
    pub usage: bool,
    pub source: bool,
    pub updated: bool,
    pub usage_width: f32,
    pub text_width: Pixels,
}

pub(super) const TYPE: f32 = 76.;
pub(super) const SCOPE: f32 = 90.;
pub(super) const SOURCE: f32 = 92.;
pub(super) const DATE: f32 = 100.;
pub(super) const STATUS: f32 = 56.;
pub(super) const INSET: f32 = 6.;
pub(super) const GAP: f32 = 10.;
pub(super) const TILE: f32 = 34.;

impl Columns {
    pub fn for_width(w: f32) -> Self {
        let usage_width = match crate::locale::language_code() {
            "zh" => 136.,
            "es" => 188.,
            _ => 172.,
        };
        let available = w - usage_width;
        let mut cols = Self {
            kind: w >= 480.,
            scope: w >= 570.,
            usage: available >= 560.,
            source: available >= 660.,
            updated: available >= 780.,
            usage_width,
            text_width: px(0.),
        };
        // Match the checkbox, icon, insets and trailing padding in record().
        let mut fixed = 2. * INSET + 32. + TILE + GAP * 2. + 18. + STATUS;
        for (visible, width) in [
            (cols.kind, TYPE),
            (cols.scope, SCOPE),
            (cols.usage, usage_width),
            (cols.source, SOURCE),
            (cols.updated, DATE),
        ] {
            if visible {
                fixed += width;
            }
        }
        cols.text_width = px((w - fixed).max(1.));
        cols
    }

    pub fn header(&self, p: Palette, check: impl IntoElement) -> AnyElement {
        let caption = |title: &'static str, width| {
            label(title, 12., p.sub)
                .font_weight(FontWeight::MEDIUM)
                .flex_shrink_0()
                .w(px(width))
                .line_clamp(1)
                .text_ellipsis()
        };
        row()
            .id("manager-table-header")
            .h(px(36.))
            .flex_shrink_0()
            .rounded(px(9.))
            .bg(rgb(p.bg))
            .px(px(INSET))
            .child(check)
            .child(div().w(px(TILE + GAP * 2.)).flex_shrink_0())
            .child(
                label("资源", 12., p.sub)
                    .font_weight(FontWeight::MEDIUM)
                    .min_w_0()
                    .flex_1()
                    .line_clamp(1)
                    .text_ellipsis(),
            )
            .when(self.kind, |r| r.child(caption("类型", TYPE)))
            .when(self.scope, |r| r.child(caption("范围", SCOPE)))
            .when(self.usage, |r| r.child(usage::header(p, self.usage_width)))
            .when(self.source, |r| r.child(caption("来源", SOURCE)))
            .when(self.updated, |r| r.child(caption("更新于", DATE)))
            .child(caption("状态", STATUS).text_center())
            .into_any_element()
    }
}

pub(super) fn cell(
    id: (&'static str, usize),
    value: String,
    width: f32,
    p: Palette,
) -> Stateful<Div> {
    let title = if value.is_empty() {
        ui("—").to_owned()
    } else {
        value
    };
    label(title.clone(), 12., p.sub)
        .id(id)
        .w(px(width))
        .pr(px(10.))
        .flex_shrink_0()
        .line_clamp(1)
        .text_ellipsis()
        .tooltip(move |w, c| Tooltip::new(title.clone()).build(w, c))
}

#[cfg(test)]
mod tests {
    use super::{Columns, DATE, GAP, INSET, SCOPE, SOURCE, STATUS, TILE, TYPE};

    #[test]
    fn title_keeps_room_as_metadata_columns_appear() {
        for width in 450..=1800 {
            let c = Columns::for_width(width as f32);
            let mut occupied = 2. * INSET + 32. + TILE + 2. * GAP + STATUS;
            for (show, width) in [
                (c.kind, TYPE),
                (c.scope, SCOPE),
                (c.usage, c.usage_width),
                (c.source, SOURCE),
                (c.updated, DATE),
            ] {
                if show {
                    occupied += width;
                }
            }
            assert!(width as f32 - occupied >= 236., "{width}");
        }
    }
}
