//! Keep the right-click menu and the keyboard action list in sync.
//! Build descriptors for a specific projected item, never for a global clipboard value.
use super::*;
use gpui_component::{Icon, menu::PopupMenu};
mod panel;

pub(super) use panel::ActionPanel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Paste,
    Plain,
    Preview,
    Copy,
    Pin,
    Edit,
    EditTitle,
    EditText,
    UsePrompt,
    CopyTemplate,
    Toggle,
    SavePrompt,
    Groups,
    Organize,
    Share,
    Delete,
    Compose,
    ReviewCompose,
    CancelCompose,
    Filters,
    Manager,
    Folder,
    Connections,
    Reminders,
    FindActivity,
    Settings,
    Shortcuts,
    Switch(usize),
}

#[derive(Clone, Copy, Debug)]
struct Action {
    kind: Command,
    name: &'static str,
    glyph: &'static str,
    shortcut: &'static str,
    keywords: &'static str,
}

impl Action {
    const fn new(
        kind: Command,
        name: &'static str,
        glyph: &'static str,
        shortcut: &'static str,
        keywords: &'static str,
    ) -> Self {
        Self {
            kind,
            name,
            glyph,
            shortcut,
            keywords,
        }
    }
    fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let text = format!(
            "{} {} {} {}",
            self.name,
            crate::locale::ui(self.name),
            self.shortcut,
            self.keywords
        )
        .to_lowercase();
        query.split_whitespace().all(|word| text.contains(word))
    }
}

fn contextual(item: &Item, only: bool, template: bool) -> Vec<Action> {
    use Command::*;
    let mut list = Vec::new();
    let private = item.kind == "sensitive";
    if item.section == Section::Library {
        if only {
            return list;
        }
        if template {
            list.push(Action::new(
                UsePrompt,
                "填写模板",
                "text-cursor-input",
                "Enter",
                "preview template 填写 提示词",
            ));
        }
        list.push(Action::new(
            if template { CopyTemplate } else { Copy },
            if template {
                "复制模板原文"
            } else if item.kind == "mcp" {
                "复制配置模板"
            } else {
                "复制"
            },
            "copy",
            if template { "" } else { "Enter" },
            "copy",
        ));
        list.push(Action::new(Edit, "编辑", "edit", "", "edit 修改"));
        list.push(if item.enabled {
            Action::new(Toggle, "停用", "pause", "", "disable 关闭")
        } else {
            Action::new(Toggle, "启用", "circle-play", "", "enable 打开")
        });
    } else {
        list.push(Action::new(
            Paste,
            "粘贴",
            "clipboard-paste",
            "Enter",
            "paste 使用",
        ));
        if !matches!(item.kind.as_str(), "file" | "image") {
            list.push(Action::new(
                Plain,
                "粘贴为纯文本",
                "text",
                "Shift+Enter",
                "paste plain 无格式",
            ));
        }
        list.push(Action::new(
            Copy,
            "复制",
            "copy",
            keyboard::key_hint("⌘↩", "Ctrl+Enter"),
            "copy ctrl+enter",
        ));
        list.push(Action::new(
            Preview,
            "预览",
            "eye",
            "Space",
            "preview detail 查看 详情",
        ));
        list.push(Action::new(
            Pin,
            if item.pinned {
                "取消固定"
            } else {
                "固定"
            },
            "pin",
            "",
            "pin 置顶 收藏",
        ));
        if !private {
            if !only {
                list.push(Action::new(
                    SavePrompt,
                    "存为 Prompt",
                    "prompt",
                    "",
                    "save prompt 提示词 资源库",
                ));
            }
            list.push(Action::new(
                Organize,
                "整理条目",
                "tags",
                "",
                "organize 分类 标签",
            ));
        }
        list.push(Action::new(
            EditTitle,
            if item.title.is_empty() {
                "添加标题"
            } else {
                "编辑标题"
            },
            "add_title",
            "",
            "edit title 重命名",
        ));
        if !private {
            list.push(Action::new(
                EditText,
                "编辑文本",
                "edit",
                "",
                "edit text 正文 修改",
            ));
        }
        list.push(Action::new(
            Groups,
            "编辑分组",
            "path",
            "",
            "group 分组 归档",
        ));
        list.push(Action::new(
            Share,
            "发送到设备",
            "share",
            "",
            "share send 分享 手机",
        ));
    }
    list.push(Action::new(Delete, "删除", "delete", "", "delete 移除"));
    list
}

fn tools(tab: usize, only: bool, composing: bool) -> Vec<Action> {
    use Command::*;
    let mut commands = Vec::new();
    if tab == 0 && !only {
        commands.push(Action::new(
            FindActivity,
            "搜索通知",
            "search",
            keyboard::key_hint("⌘F", "Ctrl+F"),
            "find notifications 查询 历史 ctrl+f",
        ));
    }
    if tab == 2 {
        if composing {
            commands.push(Action::new(
                ReviewCompose,
                "预览拼接",
                "eye",
                "",
                "preview compose review 预览 选择",
            ));
            commands.push(Action::new(
                CancelCompose,
                "取消拼接",
                "close",
                "Esc",
                "cancel compose",
            ));
        } else {
            commands.push(Action::new(
                Compose,
                "拼接",
                "compose",
                keyboard::key_hint("⌘⇧J", "Ctrl+Shift+J"),
                "compose join 合并 多选 ctrl+shift+j",
            ));
        }
        commands.push(Action::new(
            Filters,
            "筛选",
            "filter",
            keyboard::key_hint("⌘R", "Ctrl+R"),
            "filter 筛选 来源 ctrl+r",
        ));
    }
    if only {
        commands.push(Action::new(
            Manager,
            "剪贴板历史",
            "history",
            "",
            "history clipboard",
        ));
    } else {
        commands.push(Action::new(
            Manager,
            "资源管理",
            "manage",
            "",
            "manager 管理器",
        ));
        commands.push(Action::new(
            Folder,
            "资源文件夹",
            "folder-sync",
            "",
            "folder skills tools prompts 同步 目录",
        ));
        commands.push(Action::new(
            Reminders,
            "提醒设置",
            "bell",
            "",
            "notifications alerts sounds 声音",
        ));
        for (index, name, glyph, keys) in [
            (0, "动态", "today", "inbox 通知"),
            (1, "资源库", "library", "library 资料"),
            (2, "剪贴板", "clipboard", "clipboard 粘贴板"),
        ] {
            if index != tab {
                commands.push(Action::new(Switch(index), name, glyph, "", keys));
            }
        }
    }
    commands.push(Action::new(
        Connections,
        "设备",
        "connections",
        "",
        "devices 手机 配对",
    ));
    commands.push(Action::new(
        Settings,
        "设置",
        "settings",
        "",
        "settings appearance theme 主题",
    ));
    commands.push(Action::new(
        Shortcuts,
        "键盘快捷键",
        "keyboard",
        "",
        "keyboard shortcuts keys hotkey atajos teclado 快捷键 热键 唤起",
    ));
    commands
}

pub(super) fn menu_for(
    mut menu: PopupMenu,
    item: &Item,
    owner: &WeakEntity<Workspace>,
    cx: &App,
) -> PopupMenu {
    let Some(view) = owner.upgrade() else {
        return menu;
    };
    let workspace = view.read(cx);
    let commands = if workspace.current_composer().is_some() {
        vec![Action::new(
            Command::CancelCompose,
            "取消拼接",
            "close",
            "Esc",
            "cancel",
        )]
    } else {
        workspace.item_commands(item)
    };
    menu = menu.min_w(px(174.)).max_h(px(360.)).scrollable(true);
    let item = Arc::new(item.clone());
    for action in commands {
        if matches!(
            action.kind,
            Command::Delete | Command::SavePrompt | Command::Pin
        ) {
            menu = menu.separator();
        }
        let selected = item.clone();
        let owner = owner.clone();
        menu = menu.item(
            PopupMenuItem::new(crate::locale::ui(action.name))
                .icon(Icon::default().path(symbol_path(action.glyph)))
                .on_click(move |_, w, c| {
                    let _ = owner.update(c, |s, c| {
                        s.perform(action.kind, Some((*selected).clone()), w, c)
                    });
                }),
        );
    }
    menu
}

impl Workspace {
    pub(super) fn actions_button(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        icon_control("action-panel-button", p)
            .on_click(cx.listener(|s, _, w, c| s.toggle_actions(w, c)))
            .tooltip(|w, c| {
                gpui_component::tooltip::Tooltip::element(|_, _| {
                    format!(
                        "{} · {}",
                        crate::locale::ui("操作"),
                        keyboard::key_hint("⌘K", "Ctrl K")
                    )
                })
                .build(w, c)
            })
            .child(icon("details", p.sub, 18.))
    }
    fn item_commands(&self, item: &Item) -> Vec<Action> {
        let m = self.status.clipboard_mode.modules();
        if !(if item.section == Section::Library {
            m.library
        } else {
            m.clipboard
        }) {
            return vec![];
        }
        let manual =
            item.kind == "prompt" && self.store.is_manual_template(&item.id).unwrap_or(false);
        contextual(item, !m.library, manual)
    }

    pub(super) fn perform(
        &mut self,
        action: Command,
        selected: Option<Item>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::store::clipboard_edit::{CardChange, EditField};
        use Command::*;
        match action {
            Switch(index) => self.navigate(index, w, cx),
            Manager => self.present(Page::Manager, w, cx),
            Folder => self.present(
                Page::ManagerAt(crate::resource_manager::Destination::Folder),
                w,
                cx,
            ),
            Shortcuts => self.show_shortcuts(w, cx),
            Settings => self.open_header_panel(Page::Settings, w, cx),
            Connections => self.open_header_panel(Page::Devices, w, cx),
            Reminders => self.present(Page::Reminders, w, cx),
            FindActivity => self.activity_view.update(cx, |s, c| s.find(w, c)),
            Filters => self.cycle_history_filter(cx),
            Compose | CancelCompose => self.toggle_compose(w, cx),
            ReviewCompose => self.review_clips(w, cx),
            _ => {
                let Some(item) = selected else {
                    return;
                };
                if !self.item_commands(&item).iter().any(|v| v.kind == action)
                    || !self.store.matches_card(&item).unwrap_or(false)
                {
                    self.compose_notice(
                        crate::locale::ui("条目已变化，请重新选择").to_string(),
                        cx,
                    );
                    self.reload(cx);
                    return;
                }
                match action {
                    Paste => self.write_item(&item, w, Transfer::Paste, cx),
                    Plain => self.write_item(&item, w, Transfer::PastePlain, cx),
                    Copy => self.write_item(&item, w, Transfer::Copy, cx),
                    CopyTemplate => self.transfer_card(&item, w, Transfer::Copy, cx),
                    Preview => self.present(Page::Detail(item), w, cx),
                    Edit => self.present(Page::Edit(item), w, cx),
                    EditTitle => self.present(Page::ClipboardEdit(item, EditField::Title), w, cx),
                    EditText => self.present(Page::ClipboardEdit(item, EditField::Text), w, cx),
                    SavePrompt => self.present(Page::SavePrompt(item), w, cx),
                    Groups => self.present(Page::Group(item), w, cx),
                    Organize => self.present(Page::OrganizeClip(item), w, cx),
                    Share => self.present(Page::Share(item), w, cx),
                    Delete => self.present(Page::Delete(item.section, item), w, cx),
                    UsePrompt => {
                        self.open_prompt_form(&item, w, cx);
                    }
                    Toggle if item.kind == "skill" => {
                        let dir = self.store.dir.clone();
                        let current = item;
                        let job = cx.background_executor().spawn(async move {
                            crate::bridge::library_api::toggle_skill(&dir, &current)
                        });
                        cx.spawn(async move |this, cx| {
                            let result = job.await;
                            let _ = this.update(cx, |s, c| {
                                if let Err(e) = result {
                                    let msg = e.to_string();
                                    s.compose_notice(
                                        crate::locale::search_term(&msg)
                                            .unwrap_or(&msg)
                                            .to_string(),
                                        c,
                                    );
                                }
                                s.refresh_manager(c);
                                s.refresh_manager_receipts(c);
                                s.reload(c);
                            });
                        })
                        .detach();
                    }
                    Pin | Toggle => {
                        let result = if action == Pin {
                            self.store
                                .change_clipboard_card(&item, CardChange::TogglePin)
                        } else {
                            self.store.flip(item.section, &item.id)
                        };
                        if let Err(e) = result {
                            self.notice = e.to_string();
                        }
                        self.refresh_manager(cx);
                        self.reload(cx);
                    }
                    _ => unreachable!("global command"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, Item, Section, Store, contextual, tools};
    use Command::*;

    fn item(kind: &str) -> Item {
        Item {
            section: if matches!(kind, "prompt" | "mcp" | "skill") {
                Section::Library
            } else {
                Section::Clipboard
            },
            id: "card".to_owned(),
            kind: kind.to_owned(),
            title: String::new(),
            body: String::new(),
            groups: vec![],
            source: String::new(),
            updated: 8,
            pinned: false,
            enabled: true,
            copies: 1,
        }
    }

    fn commands(kind: &str, only: bool, template: bool) -> Vec<Command> {
        contextual(&item(kind), only, template)
            .into_iter()
            .map(|a| a.kind)
            .collect()
    }

    #[test]
    fn contexts_share_defaults_and_respect_privacy() {
        let protected = commands("sensitive", false, false);
        for hidden in [Organize, EditText, SavePrompt] {
            assert!(!protected.contains(&hidden));
        }
        assert!(protected.contains(&Preview));
        assert_eq!(commands("text", false, false)[0], Paste);
        assert_eq!(tools(2, false, true)[0].kind, ReviewCompose);
        assert!(commands("text", false, false).contains(&Plain));
        for kind in ["image", "file"] {
            assert!(!commands(kind, false, false).contains(&Plain));
        }
        assert!(!commands("text", true, false).contains(&SavePrompt));
        assert!(commands("prompt", true, true).is_empty());
        assert_eq!(
            commands("prompt", false, true)[0..2],
            [UsePrompt, CopyTemplate]
        );
        assert_eq!(commands("mcp", false, false)[0], Copy);
        assert_eq!(commands("skill", false, false)[0], Copy);
        assert!(
            tools(2, true, false)
                .iter()
                .all(|a| !matches!(a.kind, Folder | Reminders | Switch(_)))
        );
    }

    #[test]
    fn action_search_uses_labels_and_shortcuts_without_indexing_private_data() {
        let mut target = item("text");
        target.body = "hidden test data".to_owned();
        target.title = "confidential title".to_owned();
        let list = contextual(&target, false, false);
        let find = |query| {
            list.iter()
                .filter(|a| a.matches(query))
                .map(|a| a.kind)
                .collect::<Vec<_>>()
        };
        assert_eq!(find("plain paste"), [Plain]);
        assert_eq!(find("存为"), [SavePrompt]);
        assert_eq!(find("shift+enter"), [Plain]);
        assert!(find("hidden test").is_empty());
        assert!(find("confidential").is_empty());
    }

    #[test]
    fn actions_reject_stale_and_reclassified_rows() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let store = Store::open(folder.path(), false)?;
        let entry = item("text");
        assert!(!store.matches_card(&entry)?);
        store.db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip','card','text','','body','[]','',8)",[])?;
        assert!(store.matches_card(&entry)?);
        for (field, value) in [("pinned", "1"), ("updated", "9"), ("kind", "'sensitive'")] {
            store.db.execute_batch(&format!("UPDATE items SET pinned=0,updated=8,kind='text';UPDATE items SET {field}={value} WHERE id='card'"))?;
            assert!(!store.matches_card(&entry)?);
        }
        Ok(())
    }
}
