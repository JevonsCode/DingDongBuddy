mod document;
mod update;
use super::super::Panel;
use crate::design::{
    CODE_FONT, Palette, column, icon, label, row, segment, segment_strip, wrapped_field,
};
use anyhow::Result;
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::json;

impl Panel {
    // Update an installed read-only body without overwriting pending title and usage edits.
    pub(crate) fn refresh_package(
        &mut self,
        saved: &crate::store::Item,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        let (crate::panel::Page::Edit(original), Some(form)) = (&mut self.page, &mut self.form)
        else {
            return;
        };
        let Some(skill) = &mut form.skill else { return };
        if original.id != saved.id || !(skill.managed || skill.installed) {
            return;
        }
        if form.title.read(c).value().as_ref() == original.title {
            form.title
                .update(c, |field, c| field.set_value(saved.title.clone(), w, c));
        }
        *original = saved.clone();
        skill
            .body
            .update(c, |field, c| field.set_value(saved.body.clone(), w, c));
        c.emit(crate::panel::EditorSourceSynced {
            title: Some(saved.title.clone().into()),
            visible: skill.signature(c),
            link: form.extra.baseline.update_url.clone(),
        });
        c.notify();
    }
}

pub(in crate::panel) struct SkillForm {
    pub(super) body: Entity<InputState>,
    initial_body: SharedString,
    source: Entity<InputState>,
    pub(in crate::panel) online: bool,
    pub(in crate::panel) installed: bool,
    pub(super) managed: bool,
    pub(in crate::panel) busy: bool,
    updated: bool,
}
pub(in crate::panel) fn has_package(db: &rusqlite::Connection, id: &str) -> Result<bool> {
    let legacy:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM item_meta WHERE section='library' AND id=? AND coalesce(json_extract(document,'$.packagePath'),'')!='')",[id],|r|r.get(0))?;
    if legacy {
        return Ok(true);
    }
    let table:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='dingdong_skill_packages_v2')",[],|r|r.get(0))?;
    if !table {
        return Ok(false);
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM dingdong_skill_packages_v2 WHERE section='library' AND id=?)",
        [id],
        |r| r.get(0),
    )?)
}
impl SkillForm {
    pub(in crate::panel) fn new(
        title: &str,
        body: &str,
        source: &str,
        managed: bool,
        w: &mut Window,
        c: &mut Context<Panel>,
    ) -> Self {
        let installed = !source.trim().is_empty();
        let text = if body.is_empty() && !installed && !managed {
            document::template(title)
        } else {
            body.to_owned()
        };
        let initial_body = if body.is_empty() {
            SharedString::from(text.clone())
        } else {
            SharedString::default()
        };
        let body = c.new(|c| InputState::new(w, c).multi_line(true).default_value(text));
        let form = Self {
            initial_body,
            body,
            source: c.new(|c| {
                InputState::new(w, c)
                    .placeholder("https://github.com/owner/repo/tree/main/skills/name")
                    .default_value(source.to_owned())
            }),
            online: installed,
            installed,
            managed,
            busy: false,
            updated: false,
        };
        for field in [&form.body, &form.source] {
            c.subscribe(field, |_, _, ev: &InputEvent, c| {
                if matches!(ev, InputEvent::Change) {
                    c.notify()
                }
            })
            .detach();
        }
        form
    }
    pub(super) fn has_input(&self, c: &App) -> bool {
        self.source.read(c).text().len() > 0
            || self.body.read(c).text() != self.initial_body.as_ref()
    }
    pub(in crate::panel) fn signature(&self, c: &App) -> SharedString {
        json!([
            self.online,
            self.source.read(c).value().as_ref(),
            self.body.read(c).value().as_ref()
        ])
        .to_string()
        .into()
    }
    pub(in crate::panel) fn encoded(
        &self,
        title: &str,
        original: Option<(&str, &str)>,
        c: &App,
    ) -> Result<String> {
        let text = self.body.read(c).value();
        if let Some((original_title, body)) = original
            && (self.installed
                || self.managed
                || (body == text.as_ref() && original_title == title))
        {
            return Ok(body.into());
        }
        document::encode(title, text.as_ref())
    }
    pub(in crate::panel) fn render(
        &self,
        title: &str,
        p: Palette,
        c: &mut Context<Panel>,
    ) -> AnyElement {
        use crate::resource_manager::widgets::action;
        let mut layout = column().w_full().min_w_0().flex_shrink_0().gap(px(16.));
        let locked = self.installed || self.managed;
        let mut source = row()
            .w_full()
            .gap(px(10.))
            .flex_wrap()
            .child(label("Skill 来源", 13., p.ink).font_weight(FontWeight::SEMIBOLD));
        if locked {
            source = source
                .child(icon("circle-check", p.success, 15.))
                .child(label(
                    if self.installed {
                        "已从来源安装"
                    } else {
                        "已导入 Skill 文件夹"
                    },
                    13.,
                    p.sub,
                ));
        } else {
            let mut modes = segment_strip(p);
            for (online, id, title) in [
                (false, "local-skill", "本地编写"),
                (true, "remote-skill", "在线同步"),
            ] {
                modes = modes.child(segment(
                    id,
                    title,
                    online == self.online,
                    p,
                    c.listener(move |s, _, _, c| {
                        if let Some(skill) = s.form.as_mut().and_then(|f| f.skill.as_mut()) {
                            skill.online = online;
                            skill.updated = false;
                        }
                        s.error.clear();
                        c.notify();
                    }),
                ));
            }
            source = source.child(modes);
        }
        if self.installed {
            let (name, description) = document::metadata(self.body.read(c).value().as_ref())
                .unwrap_or_else(|| (title.into(), String::new()));
            source = source.child(div().flex_1()).child(action(
                "refresh-skill-source",
                "refresh",
                if self.updated {
                    "已更新"
                } else {
                    "检查更新"
                },
                false,
                p,
                c.listener(|s, _, w, c| s.sync_editor_skill(false, w, c)),
            ));
            layout = layout.child(source);
            let mut metadata = column().gap(px(6.)).flex_shrink_0();
            if name != title {
                metadata =
                    metadata.child(label(name, 16., p.ink).font_weight(FontWeight::SEMIBOLD));
            }
            if !description.is_empty() {
                metadata = metadata.child(label(description, 14., p.ink).line_height(px(22.)));
            }
            layout = layout.child(metadata);
        } else {
            layout = layout.child(source);
        }
        if self.online {
            let url = self.source.clone();
            layout = layout.child(
                column()
                    .gap(px(7.))
                    .child(label("来源 URL", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                div().min_w_0().flex_1().child(
                                    Input::new(&self.source)
                                        .font_family(CODE_FONT)
                                        .disabled(self.installed),
                                ),
                            )
                            .child(action(
                                "open-skill-source",
                                "external-link",
                                "查看来源",
                                false,
                                p,
                                c.listener(move |s, _, _, c| {
                                    let raw = url.read(c).value();
                                    let link = url::Url::parse(raw.trim()).ok().filter(|v| {
                                        matches!(v.scheme(), "http" | "https")
                                            && v.host().is_some()
                                            && v.username().is_empty()
                                            && v.password().is_none()
                                    });
                                    if let Some(link) = link {
                                        c.open_url(link.as_str())
                                    } else {
                                        s.error =
                                            crate::locale::ui("请先填写有效的网页来源").into();
                                        c.notify();
                                    }
                                }),
                            )),
                    ),
            );
        }
        if !self.online || self.installed {
            let heading = if locked {
                crate::locale::ui("已安装的 SKILL.md · 只读").to_owned()
            } else {
                crate::locale::message(
                    "将保存为 SKILL.md · {name}",
                    &[("name", &document::slug(title))],
                )
            };
            layout = layout.child(
                column()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon(
                                if locked { "lock-keyhole" } else { "file-text" },
                                p.sub,
                                15.,
                            ))
                            .child(label(heading, 13., p.ink).font_weight(FontWeight::SEMIBOLD)),
                    )
                    .child(wrapped_field(&self.body, |input| {
                        input
                            .font_family(CODE_FONT)
                            .disabled(locked)
                            .h(px(if self.installed { 300. } else { 348. }))
                            .text_size(px(14.))
                            .bg(rgb(if locked { p.bg } else { p.surface }))
                    })),
            );
        }
        layout.into_any_element()
    }
}
