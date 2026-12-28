mod model;
use self::model::{Mode, Model};
use crate::{
    design::{Palette, column, focusable_control, icon, label, row, segment, segment_strip},
    panel::Panel,
    resource_manager::widgets,
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};
pub(in crate::panel) struct McpForm {
    root: Value,
    base: Model,
    mode: Mode,
    command: Entity<InputState>,
    args: Entity<InputState>,
    env: Entity<InputState>,
    url: Entity<InputState>,
    headers: Entity<InputState>,
    bearer: Entity<InputState>,
    raw: Entity<InputState>,
    previews: std::collections::HashMap<EntityId, (SharedString, String)>,
}
impl McpForm {
    pub(in crate::panel) fn new(
        visible: &str,
        existing: bool,
        w: &mut Window,
        c: &mut Context<Panel>,
    ) -> Self {
        let root = serde_json::from_str(visible).unwrap_or_else(|_| json!({}));
        let mut base = model::decode(&root);
        if visible.is_empty() && !existing {
            base.mode = Mode::Stdio;
        }
        let mut input = |v: &str, multi| {
            let field = c.new(|c| {
                InputState::new(w, c)
                    .multi_line(multi)
                    .default_value(v.to_owned())
            });
            c.subscribe(&field, |_, _, e: &InputEvent, c| {
                if matches!(e, InputEvent::Change) {
                    c.notify()
                }
            })
            .detach();
            field
        };
        let mut form = Self {
            mode: base.mode,
            command: input(&base.command, false),
            args: input(&base.args, true),
            env: input(&base.env, true),
            url: input(&base.url, false),
            headers: input(&base.headers, true),
            bearer: input(&base.bearer, false),
            raw: input(visible, true),
            base,
            root,
            previews: Default::default(),
        };
        if existing {
            for field in [
                &form.command,
                &form.args,
                &form.env,
                &form.url,
                &form.headers,
                &form.bearer,
                &form.raw,
            ] {
                if field == &form.raw && form.mode != Mode::Raw {
                    continue;
                }
                let canonical = field.read(c).value();
                if let Some(masked) = widgets::masked_preview(&canonical) {
                    let excerpt = masked.chars().take(512).collect();
                    form.previews
                        .insert(field.entity_id(), (canonical, excerpt));
                }
            }
        }
        form
    }
    fn values(&self, c: &App) -> Model {
        let get = |e: &Entity<InputState>| e.read(c).value().to_string();
        Model {
            mode: self.mode,
            command: get(&self.command),
            args: get(&self.args),
            env: get(&self.env),
            url: get(&self.url),
            headers: get(&self.headers),
            bearer: get(&self.bearer),
        }
    }
    pub(in crate::panel) fn encoded(&self, c: &App) -> Result<String, String> {
        if self.mode == Mode::Raw {
            Ok(self.raw.read(c).value().trim().to_owned())
        } else {
            model::encode(&self.root, &self.base, &self.values(c))
        }
    }
    pub(in crate::panel) fn signature(&self, c: &App) -> SharedString {
        let v = self.values(c);
        json!([
            format!("{:?}", v.mode),
            v.command,
            v.args,
            v.env,
            v.url,
            v.headers,
            v.bearer,
            self.raw.read(c).value().as_ref()
        ])
        .to_string()
        .into()
    }
    fn set_mode(
        &mut self,
        mode: Mode,
        w: &mut Window,
        c: &mut Context<Panel>,
    ) -> Result<(), String> {
        if self.mode == mode {
            return Ok(());
        }
        if mode == Mode::Raw {
            let serialized = self.encoded(c)?;
            self.raw.update(c, |v, c| v.set_value(serialized, w, c));
        } else if self.mode == Mode::Raw {
            let raw = self.raw.read(c).value();
            if !raw.trim().is_empty() {
                let doc = crate::mcp::input::document(raw.as_ref())?;
                let model = model::decode(&doc);
                if model.mode == Mode::Raw {
                    return Err("此配置请继续使用原始配置编辑".into());
                }
                for (field, value) in [
                    (&self.command, &model.command),
                    (&self.args, &model.args),
                    (&self.env, &model.env),
                    (&self.url, &model.url),
                    (&self.headers, &model.headers),
                    (&self.bearer, &model.bearer),
                ] {
                    field.update(c, |v, c| v.set_value(value.clone(), w, c));
                }
                self.base = model;
                self.root = doc;
            }
        }
        self.mode = mode;
        Ok(())
    }
    pub(in crate::panel) fn render(&self, p: Palette, c: &mut Context<Panel>) -> AnyElement {
        let mut modes = segment_strip(p);
        for (mode, id, name) in [
            (Mode::Stdio, "mcp-stdio", "标准输入输出"),
            (Mode::Http, "mcp-http", "流式 HTTP"),
            (Mode::Raw, "mcp-raw", "粘贴配置"),
        ] {
            modes = modes.child(segment(
                id,
                name,
                self.mode == mode,
                p,
                c.listener(move |s, _, w, c| {
                    if let Some(form) = s.form.as_mut().and_then(|f| f.mcp.as_mut()) {
                        s.error = form.set_mode(mode, w, c).err().unwrap_or_default();
                    }
                    c.notify()
                }),
            ));
        }
        let fields: &[(&'static str, &Entity<InputState>, f32)] = match self.mode {
            Mode::Stdio => &[
                ("命令", &self.command, 32.),
                ("参数（每行一个）", &self.args, 84.),
                ("环境变量（KEY=VALUE）", &self.env, 90.),
            ],
            Mode::Http => &[
                ("服务器 URL", &self.url, 32.),
                ("请求头（KEY=VALUE）", &self.headers, 112.),
                ("令牌环境变量", &self.bearer, 32.),
            ],
            Mode::Raw => &[("JSON、TOML 或 YAML 配置", &self.raw, 272.)],
        };
        let mut v = column().w_full().flex_shrink_0().gap(px(14.)).child(
            row()
                .gap(px(12.))
                .flex_wrap()
                .child(label("传输方式", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(modes),
        );
        for (index, &(name, field, height)) in fields.iter().enumerate() {
            // The preview never becomes an InputState value. A mode switch
            // can edit the canonical draft, so compare it before rendering.
            let preview = self
                .previews
                .get(&field.entity_id())
                .filter(|(original, _)| field.read(c).value() == *original);
            let control = if let Some((_, text)) = preview {
                let field = field.clone();
                focusable_control(row().id(("mcp-protected", index)), p)
                    .w_full()
                    .min_w_0()
                    .gap(px(9.))
                    .px(px(11.))
                    .py(px(8.))
                    .rounded(px(9.))
                    .bg(rgb(p.bg))
                    .cursor_pointer()
                    .hover(move |v| v.bg(rgb(p.selection)))
                    .child(icon("lock-keyhole", p.sub, 14.))
                    .child(
                        label(text.clone(), 13., p.sub)
                            .min_w_0()
                            .flex_1()
                            .line_clamp(if height > 40. { 3 } else { 1 })
                            .text_ellipsis()
                            .line_height(px(19.)),
                    )
                    .child(
                        label("编辑", 13., p.accent)
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .on_click(c.listener(move |s, _, w, c| {
                        if let Some(form) = s.form.as_mut().and_then(|f| f.mcp.as_mut()) {
                            form.previews.remove(&field.entity_id());
                            field.update(c, |i, c| i.focus(w, c));
                            c.notify();
                        }
                    }))
                    .into_any_element()
            } else {
                Input::new(field)
                    .h(px(height))
                    .text_size(px(14.))
                    .into_any_element()
            };
            v = v.child(
                column()
                    .w_full()
                    .gap(px(6.))
                    .flex_shrink_0()
                    .child(label(name, 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(control),
            );
        }
        v.when(
            !self.root.as_object().is_some_and(|obj| obj.is_empty()),
            |v| {
                v.child(
                    row()
                        .gap(px(7.))
                        .child(icon("lock-keyhole", p.sub, 15.))
                        .child(
                            label("输入有效配置，保留占位符会保留原凭据", 12., p.sub)
                                .min_w_0()
                                .flex_1()
                                .line_height(px(18.)),
                        ),
                )
            },
        )
        .into_any_element()
    }
}
