//! Keep the same actions and ordering when a narrow window folds the group into a menu.
use super::*;
use crate::locale::ui;
use crate::resource_transfer::TransferAction;
use gpui_component::tooltip::Tooltip;

#[derive(Clone, Copy, Eq, PartialEq, Debug)]
enum Tool {
    Plugins,
    File,
    Link,
    History,
    Export,
    Skill,
    Defaults,
}

const TRANSFERS: [Tool; 4] = [Tool::File, Tool::Link, Tool::History, Tool::Export];

impl Tool {
    fn label(self, selected: bool) -> &'static str {
        match self {
            Self::Plugins => "Agent 插件",
            Self::File => "导入 JSON 文件",
            Self::Link => "从链接导入",
            Self::History => "导入历史",
            Self::Export if selected => "导出所选",
            Self::Export => "导出 JSON",
            Self::Skill => "导入 Skill",
            Self::Defaults => "补回内置资源",
        }
    }

    fn run(self, s: &mut ResourceManager, w: &mut Window, c: &mut Context<ResourceManager>) {
        if !s.on_library_list() || s.confirm_delete.is_some() || s.removing(c) {
            return;
        }
        match self {
            Self::Plugins => {
                w.focus(&s.manager_focus);
                s.show_inventory = true;
                c.notify();
            }
            Self::File => s.start_transfer(TransferAction::ImportFile, c),
            Self::Link => s.start_transfer(TransferAction::ImportLink, c),
            Self::History => s.start_transfer(TransferAction::History, c),
            Self::Export => s.start_export(c),
            Self::Skill => {
                w.focus(&s.manager_focus);
                s.new_skill = true;
                s.skill_key = None;
                c.notify();
            }
            Self::Defaults => s.start_transfer(TransferAction::Bundled, c),
        }
    }
}

#[derive(Clone, Copy)]
struct Layout {
    direct: bool,
    captions: bool,
}

impl Layout {
    fn new(width: f32, language: &str) -> Self {
        // Width excludes sidebar and gutters. Allow for a counted inbox and
        // longer localized labels before switching from icons to text.
        let (icons, labels) = match language {
            "zh" => (620., 738.),
            "es" => (710., 985.),
            _ => (685., 858.),
        };
        Self {
            direct: width >= icons,
            captions: width >= labels,
        }
    }

    fn overflow(self) -> impl Iterator<Item = Tool> {
        [Tool::Plugins]
            .into_iter()
            .chain(TRANSFERS)
            .filter(move |_| !self.direct)
            .chain([Tool::Skill, Tool::Defaults])
    }
}

impl ResourceManager {
    pub(super) fn on_library_list(&self) -> bool {
        self.destination == Destination::Resources
            && self.modules.library
            && self.transfer.is_none()
            && !self.show_inventory
            && !self.new_skill
            && self.selected.is_none()
            && self.editor.is_none()
            && self.categories.is_none()
    }

    fn transfer_buttons(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let mut group = row()
            .flex_shrink_0()
            .p(px(1.))
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(p.border))
            .bg(rgb(p.surface));
        for (index, (tool, glyph)) in TRANSFERS
            .into_iter()
            .zip([
                "arrow-down-to-line",
                "link",
                "history",
                "arrow-up-from-line",
            ])
            .enumerate()
        {
            let hint = ui(tool.label(self.marked.len() > 0));
            group = group
                .when(index > 0, |r| {
                    r.child(div().w(px(1.)).h(px(16.)).bg(rgb(p.divider)))
                })
                .child(
                    icon_control(("resource-transfer", index), p)
                        .w(px(34.))
                        .rounded(px(7.))
                        .child(icon(glyph, p.sub, 17.))
                        .tooltip(move |w, c| Tooltip::new(hint).build(w, c))
                        .on_click(cx.listener(move |s, _, w, c| tool.run(s, w, c))),
                );
        }
        group
    }

    pub(super) fn actions(&self, width: f32, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let layout = Layout::new(width, crate::locale::language_code());
        let selected = self.marked.len() > 0;
        let weak = cx.weak_entity();
        let menu = if layout.direct {
            compact_menu("manager-import", p)
                .w(px(32.))
                .tooltip(ui("更多"))
                .child(icon("details", p.sub, 18.))
        } else {
            Button::new("manager-import").ghost().child(
                row()
                    .gap(px(5.))
                    .child(label("导入与导出", 13., p.ink).whitespace_nowrap())
                    .child(icon("chevron-down", p.sub, 15.)),
            )
        }
        .dropdown_menu_with_anchor(Corner::TopRight, move |mut menu, _, _| {
            for tool in layout.overflow() {
                if !layout.direct && matches!(tool, Tool::File | Tool::Skill) {
                    menu = menu.separator();
                }
                let manager = weak.clone();
                menu = menu.item(PopupMenuItem::new(ui(tool.label(selected))).on_click(
                    move |_, w, c| {
                        let _ = manager.update(c, |s, c| tool.run(s, w, c));
                    },
                ));
            }
            menu
        });
        let inbox = cx.listener(|s, _, _, c| s.start_transfer(TransferAction::Inbox, c));
        let inbox = if layout.captions {
            widgets::action("manager-inbox", "inbox", "收件箱", false, p, inbox)
        } else {
            compact_control(row().id("manager-inbox"), p)
                .px(px(7.))
                .gap(px(4.))
                .hover(move |s| s.bg(rgb(p.field)))
                .tooltip(|w, c| Tooltip::new(ui("收件箱")).build(w, c))
                .child(icon("inbox", p.sub, 17.))
                .on_click(inbox)
        };
        row()
            .gap(px(7.))
            .flex_shrink_0()
            .child(inbox.when(self.inbox_count > 0, |v| {
                v.child(tag(self.inbox_count.to_string(), p.accent, p.selection))
            }))
            .when(layout.direct, |r| {
                let open = cx.listener(|s, _, w, c| Tool::Plugins.run(s, w, c));
                let plugins = if layout.captions {
                    widgets::action(
                        "manager-resource-plugins",
                        "plug",
                        "Agent 插件",
                        false,
                        p,
                        open,
                    )
                } else {
                    icon_control("manager-resource-plugins", p)
                        .tooltip(|w, c| Tooltip::new(ui("Agent 插件")).build(w, c))
                        .child(icon("plug", p.sub, 17.))
                        .on_click(open)
                };
                r.child(plugins).child(self.transfer_buttons(p, cx))
            })
            .child(menu)
            .child(widgets::action(
                "manager-new",
                "plus",
                "新建资源",
                true,
                p,
                cx.listener(|s, _, w, c| s.edit_resource(None, w, c)),
            ))
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::{Layout, TRANSFERS, Tool};
    #[test]
    fn every_width_has_one_route_per_command() {
        for lang in ["zh", "en", "es"] {
            for width in [480., 570., 615., 646., 680., 710., 802., 822., 980., 1010.] {
                let layout = Layout::new(width, lang);
                let mut all = vec![];
                if layout.direct {
                    all.push(Tool::Plugins);
                    all.extend(TRANSFERS);
                }
                all.extend(layout.overflow());
                assert_eq!(
                    all,
                    [
                        Tool::Plugins,
                        Tool::File,
                        Tool::Link,
                        Tool::History,
                        Tool::Export,
                        Tool::Skill,
                        Tool::Defaults
                    ]
                );
                assert!(!layout.captions || layout.direct);
            }
        }
        assert_eq!(Tool::Export.label(true), "导出所选");
        assert_eq!(Tool::Export.label(false), "导出 JSON");
    }
}
