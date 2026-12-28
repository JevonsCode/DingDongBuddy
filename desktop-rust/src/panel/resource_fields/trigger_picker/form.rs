use super::*;
struct RuleRow {
    field: String,
    op: String,
    input: Entity<InputState>,
}
pub(super) struct GroupForm {
    pub(super) original: Option<Group>,
    name: Entity<InputState>,
    rules: Vec<RuleRow>,
}
fn create_input(
    value: &str,
    hint: &'static str,
    w: &mut Window,
    c: &mut Context<Picker>,
) -> Entity<InputState> {
    let input = c.new(|c| {
        InputState::new(w, c)
            .placeholder(crate::locale::ui(hint))
            .default_value(value.to_owned())
    });
    c.subscribe(&input, |_, _, event: &InputEvent, c| {
        if matches!(event, InputEvent::Change) {
            c.notify();
        }
    })
    .detach();
    input
}
impl GroupForm {
    pub(super) fn changed(&self, exact: bool, c: &App) -> bool {
        let name = self.name.read(c).value();
        if let Some(group) = &self.original {
            return name.as_ref() != group.name
                || self.rules.len() != group.rules.len()
                || self.rules.iter().zip(&group.rules).any(|(draft, rule)| {
                    draft.field != rule.field
                        || draft.op != rule.operator
                        || draft.input.read(c).value().as_ref() != rule.value
                });
        }
        !name.is_empty()
            || self.rules.len() != 1
            || self.rules.iter().any(|draft| {
                draft.field != "projectPath"
                    || draft.op != if exact { "equals" } else { "contains" }
                    || !draft.input.read(c).value().is_empty()
            })
    }
    pub(super) fn new(
        group: Option<Group>,
        exact: bool,
        w: &mut Window,
        c: &mut Context<Picker>,
    ) -> Self {
        let text = group.as_ref().map_or("", |g| g.name.as_str());
        let name = create_input(text, "分组名称", w, c);
        name.update(c, |s, c| s.focus(w, c));
        let mut rules: Vec<_> = group
            .iter()
            .flat_map(|g| &g.rules)
            .map(|r| RuleRow {
                field: r.field.clone(),
                op: r.operator.clone(),
                input: create_input(&r.value, "条件值", w, c),
            })
            .collect();
        if rules.is_empty() {
            rules.push(Self::new_rule(exact, w, c));
        }
        Self {
            original: group,
            name,
            rules,
        }
    }
    fn new_rule(exact: bool, w: &mut Window, c: &mut Context<Picker>) -> RuleRow {
        RuleRow {
            field: "projectPath".into(),
            op: if exact { "equals" } else { "contains" }.into(),
            input: create_input("", "条件值", w, c),
        }
    }
    pub(super) fn payload(&self, exact: bool, c: &App) -> Result<Value> {
        let name = self.name.read(c).value().trim().to_owned();
        ensure!(!name.is_empty(), "请输入触发分组名称");
        let rules = self
            .rules
            .iter()
            .filter_map(|r| {
                let value = r.input.read(c).value().trim().to_owned();
                (!value.is_empty()).then(|| Rule {
                    field: r.field.clone(),
                    operator: r.op.clone(),
                    value,
                })
            })
            .collect::<Vec<_>>();
        ensure!(!rules.is_empty(), "请至少填写一条完整规则");
        ensure!(
            !exact || rules.iter().all(exact_rule),
            "每条规则都需要一个已存在的绝对项目目录"
        );
        Ok(json!({"name":name,"rules":rules}))
    }
    fn criterion(i: usize, active: &str, is_field: bool, c: &Context<Picker>) -> AnyElement {
        use gpui_component::{
            Sizable,
            button::{Button, ButtonVariants},
            menu::{DropdownMenu, PopupMenuItem},
        };
        let values: &'static [&str] = if is_field {
            &["projectPath", "repositoryUrl", "source"]
        } else {
            &["contains", "equals"]
        };
        let name = move |key: &str| ui(if is_field { field(key) } else { operator(key) });
        let selected = active.to_owned();
        let owner = c.weak_entity();
        Button::new((if is_field { "rule-field" } else { "rule-op" }, i))
            .small()
            .ghost()
            .dropdown_caret(true)
            .label(name(active))
            .dropdown_menu(move |mut menu, _, _| {
                for &key in values {
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name(key))
                            .checked(selected == key)
                            .on_click(move |_, w, c| {
                                let _ = owner.update(c, |s, c| {
                                    if let Some(rule) =
                                        s.draft.as_mut().and_then(|f| f.rules.get_mut(i))
                                    {
                                        if is_field {
                                            rule.field = key.into()
                                        } else {
                                            rule.op = key.into()
                                        }
                                        rule.input.update(c, |input, c| input.focus(w, c));
                                        c.notify();
                                    }
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
    pub(super) fn render(&self, exact: bool, p: Palette, c: &mut Context<Picker>) -> AnyElement {
        let mut form = column()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(
                column()
                    .gap(px(6.))
                    .child(label("分组名称", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(Input::new(&self.name)),
            )
            .child(
                label("满足任一条件", 13., p.ink)
                    .font_weight(FontWeight::SEMIBOLD)
                    .pt(px(3.)),
            );
        for (i, r) in self.rules.iter().enumerate() {
            let mut types = row().w_full().gap(px(7.)).flex_wrap();
            if exact {
                types = types.child(label("项目路径 · 等于", 13., p.sub));
            } else {
                types = types
                    .child(
                        row()
                            .rounded(px(8.))
                            .bg(rgb(p.field))
                            .p(px(2.))
                            .child(Self::criterion(i, &r.field, true, c)),
                    )
                    .child(
                        row()
                            .rounded(px(8.))
                            .bg(rgb(p.field))
                            .p(px(2.))
                            .child(Self::criterion(i, &r.op, false, c)),
                    );
            }
            if self.rules.len() > 1 {
                types = types.child(div().flex_1()).child(tile(
                    ("remove-trigger-rule", i),
                    "close",
                    "移除条件",
                    p.sub,
                    p.surface,
                    p,
                    c.listener(move |s, _, _, c| {
                        if let Some(f) = &mut s.draft
                            && i < f.rules.len()
                        {
                            f.rules.remove(i);
                        }
                        s.regain_focus = true;
                        c.notify();
                    }),
                ));
            }
            let mut entry = row()
                .gap(px(7.))
                .child(div().flex_1().min_w_0().child(Input::new(&r.input)));
            if r.field == "projectPath" {
                let input = r.input.clone();
                entry = entry.child(button(
                    ("pick-trigger-folder", i),
                    "选择目录",
                    false,
                    p,
                    c.listener(move |_, _, w, c| {
                        let choose = c.prompt_for_paths(PathPromptOptions {
                            files: false,
                            directories: true,
                            multiple: false,
                            prompt: Some(ui("选择项目目录").into()),
                        });
                        let input = input.downgrade();
                        c.spawn_in(w, async move |_, c| {
                            if let Ok(Ok(Some(mut paths))) = choose.await
                                && let Some(path) = paths.pop()
                            {
                                let _ = c.update(|w, a| {
                                    input.update(a, |f, c| {
                                        f.set_value(path.to_string_lossy().into_owned(), w, c)
                                    })
                                });
                            }
                        })
                        .detach();
                    }),
                ));
            }

            form = form.child(
                column()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(7.))
                    .child(types)
                    .child(entry),
            );
        }
        form.child(row().child(widgets::action(
            "add-trigger-rule",
            "plus",
            "添加条件",
            false,
            p,
            c.listener(move |s, _, w, c| {
                let rule = Self::new_rule(exact, w, c);
                if let Some(f) = &mut s.draft {
                    rule.input.update(c, |v, c| v.focus(w, c));
                    f.rules.push(rule);
                }
                c.notify();
            }),
        )))
        .into_any_element()
    }
}
