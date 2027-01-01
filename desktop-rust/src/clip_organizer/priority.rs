use super::*;

#[derive(Clone)]
pub(super) struct RuleDrag {
    owner: EntityId,
    revision: u64,
    index: usize,
    id: String,
    name: String,
    palette: Palette,
}

impl Render for RuleDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .shadow_md()
            .rounded(px(10.))
            .bg(rgb(self.palette.surface))
            .child(icon("grip-vertical", self.palette.dim, 15.))
            .child(
                label(self.name.clone(), 13., self.palette.ink)
                    .max_w(px(210.))
                    .truncate(),
            )
    }
}

fn summary(rule: &CategoryRule) -> String {
    let mut parts = vec![if rule.kinds.is_empty() {
        ui("全部类型").to_owned()
    } else {
        rule.kinds
            .iter()
            .map(|s| ui(kind_name(s)))
            .collect::<Vec<_>>()
            .join(" · ")
    }];
    if !rule.content_pattern.is_empty() {
        parts.push(ui("内容正则表达式").into())
    }
    if !rule.source_pattern.is_empty() {
        parts.push(ui("来源正则表达式").into())
    }
    if rule.min_characters.is_some() || rule.max_characters.is_some() {
        parts.push(format!(
            "{}–{}",
            rule.min_characters.unwrap_or(0),
            rule.max_characters
                .map_or_else(|| "∞".into(), |v| v.to_string())
        ));
    }
    parts.join(" · ")
}

impl ClipOrganizer {
    pub(super) fn rule_line(
        &self,
        index: usize,
        confirming: bool,
        p: Palette,
        c: &mut Context<Self>,
    ) -> Div {
        let rule = &self.rules[index];
        let name = rule.display_name().to_owned();
        let inline_warning = confirming && self.modal.is_some();
        let detail = if inline_warning {
            ui("仅删除分类规则，剪贴板记录会保留。").to_owned()
        } else {
            summary(rule)
        };
        let detail = (inline_warning || detail != name).then_some(detail);
        let revision = self.rule_revision;
        let drag = RuleDrag {
            revision,
            owner: c.entity_id(),
            id: rule.id.clone(),
            index,
            name: name.clone(),
            palette: p,
        };
        let tile_kind = rule.kinds.first().map_or("", String::as_str);
        let kind = if tile_kind.is_empty() {
            row()
                .size(px(29.))
                .justify_center()
                .rounded(px(9.))
                .bg(rgb(p.selection))
                .child(icon("list-filter", p.accent, 16.))
        } else {
            kind_tile(tile_kind, p, 29.)
        };
        let enabled = rule.enabled;
        let interactive = !self.busy && !confirming;
        let grip = column()
            .id(("rule-priority", index))
            .w(px(25.))
            .h(px(43.))
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(1.))
            .child(label((index + 1).to_string(), 11., p.dim))
            .child(icon("grip-vertical", p.dim, 14.))
            .when(interactive, |v| {
                v.cursor_grab()
                    .tooltip(|w, c| {
                        gpui_component::tooltip::Tooltip::new(ui("调整顺序")).build(w, c)
                    })
                    .on_drag(drag, |drag, _, _, c| {
                        c.stop_propagation();
                        c.new(|_| drag.clone())
                    })
            });
        let editor = row()
            .id(("open-category", index))
            .flex_1()
            .min_w_0()
            .gap(px(10.))
            .rounded(px(8.))
            .h(px(45.))
            .child(kind)
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(label(name, 14., if enabled { p.ink } else { p.sub }).truncate())
                    .when_some(detail, |v, detail| {
                        v.child(
                            label(detail, 12., if inline_warning { p.danger } else { p.dim })
                                .truncate(),
                        )
                    }),
            )
            .when(interactive, |v| {
                v.cursor_pointer()
                    .hover(move |v| v.bg(rgb(p.field)))
                    .on_click(c.listener(move |s, _, w, c| {
                        if revision == s.rule_revision && s.allow_switch(c) {
                            s.edit_rule(s.rules.get(index).cloned(), w, c)
                        }
                    }))
            });
        row()
            .w_full()
            .h(px(54.))
            .gap(px(5.))
            .child(grip)
            .child(editor)
            .when(!confirming, |v| {
                v.child(switch_control(
                    ("enable-category", index),
                    enabled,
                    p,
                    c.listener(move |s, _, _, c| {
                        if revision != s.rule_revision || !s.allow_switch(c) {
                            return;
                        }
                        let mut rules = s.rules.clone();
                        if let Some(rule) = rules.get_mut(index) {
                            rule.enabled = !rule.enabled;
                            s.run(Change::Rules(rules), c)
                        }
                    }),
                ))
            })
    }

    pub(super) fn rule_drop(
        &self,
        item: Div,
        to: usize,
        p: Palette,
        c: &mut Context<Self>,
    ) -> AnyElement {
        let owner = c.entity_id();
        let revision = self.rule_revision;
        item.id(("rule-drop", to))
            .drag_over::<RuleDrag>(move |v, d, _, _| {
                if d.owner != owner || d.revision != revision || d.index == to {
                    return v;
                }
                if d.index < to {
                    v.border_b_2().border_color(rgb(p.accent))
                } else {
                    v.border_t_2().border_color(rgb(p.accent))
                }
            })
            .on_drop(c.listener(move |s, d: &RuleDrag, _, c| {
                if d.owner == c.entity_id()
                    && d.revision == revision
                    && revision == s.rule_revision
                    && s.rules.get(d.index).is_some_and(|r| r.id == d.id)
                    && s.allow_switch(c)
                {
                    s.move_rule(d.index, to as isize - d.index as isize, c);
                }
            }))
            .into_any_element()
    }

    pub(super) fn scroll_drag(
        &mut self,
        e: &DragMoveEvent<RuleDrag>,
        _: &mut Window,
        c: &mut Context<Self>,
    ) {
        if e.drag(c).owner == c.entity_id()
            && e.drag(c).revision == self.rule_revision
            && scroll_drag_edge(&self.list_scroll, e.event.position)
        {
            c.notify();
        }
    }
}
