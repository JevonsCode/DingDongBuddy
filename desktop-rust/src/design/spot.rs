//! Small diagrams for empty pages. These use the same artwork, icons and
//! colours as populated cards. None of the pieces is a hidden control.
use super::*;

pub(crate) enum Spot {
    Resources,
    Clipboard,
    Incoming,
    Done,
}

impl Spot {
    pub(crate) fn view(self, p: Palette) -> Div {
        let sheet = |x: f32, y: f32, glyph, ink: u32, bg: u32| {
            column()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(36.))
                .h(px(43.))
                .gap(px(4.))
                .rounded(px(9.))
                .pt(px(7.))
                .pl(px(7.))
                .bg(rgb(bg))
                .child(icon(glyph, ink, 15.))
                .child(
                    div()
                        .w(px(18.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(Hsla::from(rgb(ink)).opacity(0.52)),
                )
                .child(
                    div()
                        .w(px(12.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(Hsla::from(rgb(ink)).opacity(0.35)),
                )
        };
        let mark = |glyph, ink, bg| {
            row()
                .absolute()
                .left(px(30.))
                .top(px(6.))
                .size(px(51.))
                .rounded(px(16.))
                .justify_center()
                .bg(rgb(bg))
                .border_2()
                .border_color(rgb(p.surface))
                .child(icon(glyph, ink, 24.))
        };
        let body = div().relative().w(px(111.)).h(px(60.)).flex_shrink_0();
        match self {
            Self::Resources => {
                let a = p.kind("prompt");
                let b = p.kind("mcp");
                body.child(sheet(6., 0., "prompt", a.ink, a.badge))
                    .child(sheet(70., 4., "mcp", b.ink, b.badge))
                    .child(mark("folder-open", p.on_accent, p.accent).top(px(10.)))
            }
            Self::Clipboard => {
                let b = p.kind("skill");
                body.child(sheet(7., 6., "image", b.ink, b.badge))
                    .child(sheet(68., 0., "link-2", p.success, p.success_bg))
                    .child(mark("clipboard", p.on_accent, p.accent).top(px(9.)))
            }
            Self::Incoming | Self::Done => {
                let done = matches!(self, Self::Done);
                let (glyph, ink, bg) = if done {
                    ("check-check", p.success, p.success_bg)
                } else {
                    ("bell-ring", p.accent, p.selection)
                };
                body.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .top(px(1.))
                        .child(crate::workspace::mascot::portrait(p.dark)),
                )
                .child(
                    row()
                        .absolute()
                        .top(px(0.))
                        .left(px(65.))
                        .w(px(37.))
                        .h(px(30.))
                        .rounded(px(12.))
                        .rounded_bl(px(3.))
                        .justify_center()
                        .bg(rgb(bg))
                        .child(icon(glyph, ink, 17.)),
                )
            }
        }
    }
}
