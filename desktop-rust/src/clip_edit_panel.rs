use crate::{
    design::*,
    store::{Item, Store, clip_edit::ClipEdit, tags},
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use std::rc::Rc;

pub(crate) enum Action {
    Cancel,
    Save,
}
impl EventEmitter<Action> for ClipEditPanel {}

pub struct ClipEditPanel {
    store: Rc<Store>,
    item: Item,
    expected: ClipEdit,
    title: Entity<InputState>,
    body: Entity<InputState>,
    groups: Entity<InputState>,
    tags: Entity<InputState>,
    appearance: Appearance,
}

impl ClipEditPanel {
    pub(crate) fn new(
        store: Rc<Store>,
        appearance: Appearance,
        item: Item,
        expected: ClipEdit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(crate::locale::ui("标题"))
                .default_value(expected.title.clone())
        });
        let body = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(crate::locale::ui("内容"))
                .default_value(expected.body.clone())
                .multi_line(true)
        });
        let groups = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(crate::locale::ui("分组"))
                .default_value(expected.groups.join("，"))
        });
        let tags = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(crate::locale::ui("标签和别名"))
                .default_value(expected.tags.join("，"))
        });

        Self {
            store,
            item,
            expected,
            title,
            body,
            groups,
            tags,
            appearance,
        }
    }

    fn draft(&self, cx: &App) -> ClipEdit {
        ClipEdit {
            title: self.title.read(cx).value().to_string(),
            body: self.body.read(cx).value().to_string(),
            groups: tags(&self.groups.read(cx).value()),
            tags: tags(&self.tags.read(cx).value()),
        }
    }

    pub(crate) fn focus(&self, w: &mut Window, cx: &App) {
        self.title.focus_handle(cx).focus(w);
    }

    pub(crate) fn changed(&self, cx: &App) -> bool {
        self.draft(cx) != self.expected
    }

    pub(crate) fn removes_archive(&self, cx: &App) -> bool {
        self.item.section == crate::store::Section::Archive
            && tags(&self.groups.read(cx).value()).is_empty()
    }

    pub(crate) fn save(&self, cx: &App) -> anyhow::Result<()> {
        self.store
            .organize_clip(&self.item, &self.expected, &self.draft(cx))
    }
}

impl Render for ClipEditPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let field = |name: &'static str, input: &Entity<InputState>| {
            column()
                .flex_1()
                .min_w_0()
                .gap(px(6.))
                .child(label(name, 13., p.sub))
                .child(Input::new(input))
        };
        column()
            .size_full()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(12.))
            .child(
                column()
                    .gap(px(6.))
                    .child(label("标题", 13., p.sub))
                    .child(Input::new(&self.title)),
            )
            .child(
                row()
                    .gap(px(12.))
                    .child(field("分组", &self.groups))
                    .child(field("标签和别名", &self.tags)),
            )
            .child(label(
                if self.item.section == crate::store::Section::Clipboard
                    && !self.expected.groups.is_empty()
                {
                    "这里仅添加分组。要移除分组，请选择“编辑分组”。"
                } else {
                    "多个分组或标签用逗号分隔。"
                },
                12.,
                p.sub,
            ))
            .child(
                column()
                    .min_h_0()
                    .flex_1()
                    .gap(px(6.))
                    .child(label("内容", 13., p.sub))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(Input::new(&self.body).h_full()),
                    ),
            )
            .child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .child(button(
                        "cancel",
                        "取消",
                        false,
                        p,
                        cx.listener(|_, _, _, c| c.emit(Action::Cancel)),
                    ))
                    .child(button(
                        "save",
                        "保存",
                        true,
                        p,
                        cx.listener(|_, _, _, c| c.emit(Action::Save)),
                    )),
            )
    }
}
