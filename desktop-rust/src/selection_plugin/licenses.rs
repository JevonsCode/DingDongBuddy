use super::view::SelectionSettings;
use crate::design::*;
use anyhow::Result;
use flate2::read::GzDecoder;
use gpui::{prelude::*, *};
use serde::Deserialize;

#[derive(Deserialize)]
struct Package(String, String, String, Vec<usize>);

pub(super) struct Notices {
    packages: Vec<Package>,
    texts: Vec<String>,
    page: usize,
    selected: Option<usize>,
}

impl Notices {
    pub(super) fn load() -> Result<Self> {
        let compressed = include_bytes!("../../assets/licenses/windows.json.gz");
        let (packages, texts) = serde_json::from_reader(GzDecoder::new(&compressed[..]))?;
        Ok(Self {
            packages,
            texts,
            page: 0,
            selected: None,
        })
    }

    pub(super) fn render(&self, p: Palette, c: &mut Context<SelectionSettings>) -> Stateful<Div> {
        const PAGE: usize = 30;
        let mut body = column()
            .id(("bundled-licenses", self.selected.unwrap_or(usize::MAX)))
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(10.))
            .p(px(12.))
            .child(
                row()
                    .gap(px(10.))
                    .child(button(
                        "back-license",
                        "返回",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            if let Some(notices) = &mut s.licenses
                                && notices.selected.take().is_some()
                            {
                                c.notify();
                                return;
                            }
                            s.licenses = None;
                            c.notify();
                        }),
                    ))
                    .child(label("开源许可", 18., p.ink).font_weight(FontWeight::SEMIBOLD)),
            );
        if let Some(package) = self.selected.and_then(|i| self.packages.get(i)) {
            body = body
                .child(label(format!("{} {}", package.0, package.1), 16., p.ink))
                .child(label(package.2.clone(), 12., p.sub));
            for notice in package.3.iter().filter_map(|i| self.texts.get(*i)) {
                body = body.child(label(notice.clone(), 12., p.ink));
            }
            return body;
        }
        let pages = self.packages.len().div_ceil(PAGE);
        body = body.child(
            row()
                .gap(px(8.))
                .when(self.page > 0, |r| {
                    r.child(button(
                        "notices-prev",
                        "上一页",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            if let Some(n) = &mut s.licenses {
                                n.page = n.page.saturating_sub(1);
                            }
                            c.notify();
                        }),
                    ))
                })
                .child(label(format!("{} / {pages}", self.page + 1), 12., p.sub))
                .when(self.page + 1 < pages, |r| {
                    r.child(button(
                        "notices-next",
                        "下一页",
                        false,
                        p,
                        c.listener(move |s, _, _, c| {
                            if let Some(n) = &mut s.licenses {
                                n.page = (n.page + 1).min(pages - 1);
                            }
                            c.notify();
                        }),
                    ))
                }),
        );
        let mut list = form_card(p);
        for (i, package) in self
            .packages
            .iter()
            .enumerate()
            .skip(self.page * PAGE)
            .take(PAGE)
        {
            list = list.child(
                row()
                    .id(("license-package", i))
                    .px(px(12.))
                    .py(px(7.))
                    .gap(px(10.))
                    .cursor_pointer()
                    .hover(move |r| r.bg(rgb(p.field)))
                    .child(
                        label(format!("{} {}", package.0, package.1), 12., p.ink)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(label(package.2.clone(), 11., p.sub))
                    .on_click(c.listener(move |s, _, _, c| {
                        if let Some(n) = &mut s.licenses {
                            n.selected = Some(i);
                        }
                        c.notify();
                    })),
            );
        }
        body.child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::Notices;
    #[test]
    fn windows_manifest_contains_the_ui_and_attributed_selection_code() {
        let data = Notices::load().unwrap();
        for name in ["gpui", "gpui-component", "dingdong", "selection-hook"] {
            assert!(data.packages.iter().any(|p| p.0 == name && !p.2.is_empty()));
        }
        assert!(
            data.packages
                .iter()
                .all(|p| p.3.iter().all(|id| *id < data.texts.len()))
        );
        let selection = data
            .packages
            .iter()
            .find(|p| p.0 == "selection-hook")
            .unwrap();
        assert!(data.texts[selection.3[0]].contains("Copyright (c) 2025 0xfullex"));
    }
}
