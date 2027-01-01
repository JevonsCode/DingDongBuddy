mod model;
pub(in crate::panel) use self::model::Mode;
use self::model::Model;
use crate::{
    design::{
        CODE_FONT, Palette, column, focusable_control, icon, label, row, segment, segment_strip,
        wrapped_field,
    },
    panel::Panel,
    resource_manager::widgets,
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};
pub(in crate::panel) struct McpForm {
    root: Value,
    base: Model,
    generated: SharedString,
    stdio_source: Option<model::Source>,
    http_source: Option<model::Source>,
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
    // Only for a freshly loaded form. Its raw field already holds the masked template.
    pub(super) fn show_saved_raw(&mut self) {
        self.mode = Mode::Raw;
    }
    pub(in crate::panel) fn mode(&self) -> Mode {
        self.mode
    }
    pub(in crate::panel) fn empty(mode: Mode, w: &mut Window, c: &mut Context<Panel>) -> Self {
        let mut form = Self::new("", false, w, c);
        form.mode = mode;
        form
    }
    pub(super) fn has_input(&self, c: &App) -> bool {
        [
            &self.command,
            &self.args,
            &self.env,
            &self.url,
            &self.headers,
            &self.bearer,
            &self.raw,
        ]
        .into_iter()
        .any(|field| field.read(c).text().len() > 0)
    }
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
        let mut input = |v: &str, multi, hint: &'static str| {
            let field = c.new(|c| {
                InputState::new(w, c)
                    .multi_line(multi)
                    // GPUI on Windows shapes placeholder text as one run,
                    // even in a multiline input. Keep localized hints on one line.
                    .placeholder(hint.lines().next().unwrap_or_default())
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
            generated: visible.to_owned().into(),
            stdio_source: None,
            http_source: None,
            command: input(
                &base.command,
                false,
                crate::locale::ui("可执行文件路径、npx 或 uvx"),
            ),
            args: input(&base.args, true, "@example/mcp"),
            env: input(&base.env, true, "KEY=value"),
            url: input(&base.url, false, "https://…/mcp"),
            headers: input(&base.headers, true, "X-Region=cn"),
            bearer: input(&base.bearer, false, "MCP_TOKEN"),
            raw: input(visible, true, r#"{ "mcpServers": { … } }"#),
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
            self.serialize(&self.values(c))
        }
    }
    fn serialize(&self, draft: &Model) -> Result<String, String> {
        let source = match draft.mode {
            Mode::Http => self.http_source.as_ref(),
            Mode::Stdio => self.stdio_source.as_ref(),
            Mode::Raw => None,
        };
        if let Some(src) = source {
            model::encode(&src.doc, &src.model, draft)
        } else {
            model::encode(&self.root, &self.base, draft)
        }
    }
    pub(in crate::panel) fn signature(&self, c: &App) -> SharedString {
        let v = self.values(c);
        let raw = self.raw.read(c).value();
        json!([
            format!("{:?}", v.mode),
            v.command,
            v.args,
            v.env,
            v.url,
            v.headers,
            v.bearer,
            (raw != self.generated).then_some(raw.as_ref()),
            self.stdio_source.as_ref().map(|s| &s.doc),
            self.http_source.as_ref().map(|s| &s.doc)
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
        let raw = self.raw.read(c).value();
        if mode == Mode::Raw {
            // Only mirror structured fields while the raw editor has never
            // diverged from the generated text. Never parse a partial draft
            // just to leave that editor.
            if raw == self.generated {
                let draft = self.values(c);
                let serialized = if draft.blank(self.mode) {
                    String::new()
                } else {
                    self.serialize(&draft)?
                };
                if serialized.as_str() != raw.as_ref() {
                    self.raw.update(c, |v, c| v.set_value(serialized, w, c));
                    self.generated = self.raw.read(c).value();
                }
            }
        } else if self.mode == Mode::Raw {
            let slot = match mode {
                Mode::Stdio => &self.stdio_source,
                Mode::Http => &self.http_source,
                Mode::Raw => unreachable!(),
            };
            if raw != self.generated
                && slot.is_none()
                && self.base.blank(mode)
                && let Some(source) = self.values(c).prefill(mode, raw.as_ref())
            {
                let model = &source.model;
                let fields = if mode == Mode::Stdio {
                    [
                        (&self.command, &model.command),
                        (&self.args, &model.args),
                        (&self.env, &model.env),
                    ]
                } else {
                    [
                        (&self.url, &model.url),
                        (&self.headers, &model.headers),
                        (&self.bearer, &model.bearer),
                    ]
                };
                for (field, value) in fields {
                    field.update(c, |v, c| v.set_value(value.clone(), w, c));
                }
                if mode == Mode::Stdio {
                    self.stdio_source = Some(source)
                } else {
                    self.http_source = Some(source)
                }
            } else if slot.is_none()
                && self.base.mode == Mode::Raw
                && !self.root.as_object().is_some_and(|o| o.is_empty())
            {
                // Keep native or multiline values in raw form unless the user
                // supplies a valid, representable replacement for this tab.
                return Err("此配置请继续使用原始配置编辑".into());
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
                ("参数（每行一个）", &self.args, 104.),
                ("环境变量（KEY=VALUE）", &self.env, 104.),
            ],
            Mode::Http => &[
                ("服务器 URL", &self.url, 32.),
                ("请求头（KEY=VALUE）", &self.headers, 92.),
                ("令牌环境变量", &self.bearer, 32.),
            ],
            Mode::Raw => &[("JSON、TOML 或 YAML 配置", &self.raw, 220.)],
        };
        let mut v = column().w_full().flex_shrink_0().gap(px(14.)).child(
            row()
                .gap(px(12.))
                .flex_wrap()
                .child(label("传输方式", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(modes)
                .when(self.raw.read(c).value() != self.generated, |line| {
                    line.child(label("只保存当前选中的配置", 12., p.sub))
                }),
        );
        let mut pair = row()
            .w_full()
            .flex_shrink_0()
            .items_start()
            .flex_wrap()
            .gap(px(12.));
        for (index, &(name, field, height)) in fields.iter().enumerate() {
            let style = |input: Input| {
                input
                    .font_family(CODE_FONT)
                    .h(px(height))
                    .text_size(px(14.))
            };
            let multiline = [&self.args, &self.env, &self.headers, &self.raw].contains(&field);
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
                            .line_clamp(if multiline { 3 } else { 1 })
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
            } else if multiline {
                wrapped_field(field, style).into_any_element()
            } else {
                style(Input::new(field)).into_any_element()
            };
            let field_group = column()
                .min_w_0()
                .gap(px(6.))
                .child(label(name, 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(control);
            if index == 0 {
                v = v.child(field_group.w_full().flex_shrink_0());
            } else {
                // Two equal fields at 420px and above, stacked below that.
                pair = pair.child(field_group.flex_basis(px(204.)).flex_grow());
            }
        }
        if fields.len() > 1 {
            v = v.child(pair);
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
