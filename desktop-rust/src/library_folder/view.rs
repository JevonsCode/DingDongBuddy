use super::*;
use crate::{
    design::*,
    locale::{message, ui},
    resource_manager::comparison::{DiffBlock, compare_text, comparison_block, version_title},
    resource_manager::widgets::{self, GUTTER, action},
};
use gpui::{prelude::*, *};
use gpui_component::{
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
};
mod detail;

enum Action {
    Refresh,
    Set(Config),
    Create,
    Pull(Vec<Row>),
    Publish(Row),
    KeepBoth(Row),
}

pub(crate) struct Changed;
impl EventEmitter<Changed> for FolderView {}

pub(crate) enum OpenLocal {
    Edit(String),
    Scope(String),
}
impl EventEmitter<OpenLocal> for FolderView {}

struct Preview {
    row: Row,
    path: String,
    sharing: usize,
    masked_changes: Vec<&'static str>,
    local: String,
    disk: String,
    comparison: Vec<DiffBlock>,
    truncated: bool,
}
fn display(kind: Kind, text: &str, truncated: &mut bool) -> String {
    let safe = if kind == Kind::Tool {
        // The export template has machine-readable substitution markers. Never
        // substitute real values back into the read-only review surface.
        crate::mcp::masked::template(text)
            .map(|safe| widgets::masked_preview(&safe).unwrap_or(safe))
            .unwrap_or_else(|_| ui("无法预览工具配置").to_owned())
    } else {
        text.to_owned()
    };
    let mut excerpt = safe.chars().take(4000).collect::<String>();
    if excerpt.len() < safe.len() {
        *truncated = true;
        excerpt.push('…');
    }
    excerpt
}

// Return only public field categories. Never retain credentials, config keys
// supplied by users, or fragments of a command in the comparison model.
fn changed_categories(local: &str, disk: &str, member: &str) -> Vec<&'static str> {
    fn read(raw: &str, member: &str) -> Option<Value> {
        let mut data: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
        if !member.is_empty() {
            data = data.get_mut("mcpServers")?.get_mut(member)?.take();
        }
        Some(data)
    }
    let (Some(local), Some(disk)) = (read(local, member), read(disk, member)) else {
        return vec![];
    };
    let (Some(local), Some(disk)) = (local.as_object(), disk.as_object()) else {
        return vec![];
    };
    let mut result = vec![];
    for key in local.keys().chain(disk.keys()) {
        if local.get(key) == disk.get(key) {
            continue;
        }
        let label = match key.as_str() {
            "url" | "httpUrl" | "serverUrl" => "服务地址",
            "headers" | "http_headers" | "env_http_headers" => "请求头",
            "command" | "args" => "命令与参数",
            "env" | "environment" => "环境变量",
            _ => "其他设置",
        };
        if !result.contains(&label) {
            result.push(label);
        }
    }
    result
}

// Prefer whole directory names and keep the leaf visible even on very long paths.
fn compact_path(full: &str) -> String {
    const LIMIT: usize = 58;
    let count = full.chars().count();
    if count <= LIMIT {
        return full.to_owned();
    }
    let base = full.find(['\\', '/']).map_or("", |index| &full[..=index]);
    let budget = LIMIT.saturating_sub(base.chars().count() + 1);
    for (index, _) in full.match_indices(['\\', '/']) {
        let tail = &full[index..];
        if tail.chars().count() <= budget {
            return format!("{base}…{tail}");
        }
    }
    format!(
        "…{}",
        full.chars().skip(count - LIMIT + 1).collect::<String>()
    )
}

fn kind_title(kind: Kind) -> &'static str {
    match kind {
        Kind::Prompt => "提示词",
        Kind::Skill => "技能包",
        Kind::Tool => "MCP 工具",
    }
}

fn matches_query(item: &Row, query: &str) -> bool {
    query.is_empty()
        || item.title.to_lowercase().contains(query)
        || item
            .local_title
            .as_ref()
            .is_some_and(|name| name.to_lowercase().contains(query))
        || item.key.path.to_lowercase().contains(query)
        || item.key.member.to_lowercase().contains(query)
        || item.kind.key().contains(query)
        || ui(kind_title(item.kind)).to_lowercase().contains(query)
        || ui(item.label()).to_lowercase().contains(query)
}

// The visible index moves when a new file arrives or a sync changes a row's
// priority. A linked MCP entry is identified by both the file and the member.
fn same_entry(previous: &Row, candidate: &Row) -> bool {
    if previous.state == State::Library {
        previous.id == candidate.id
    } else {
        previous.key.identity() == candidate.key.identity()
    }
}

fn selection_after_scan(
    previous: &Review,
    selected: &BTreeSet<usize>,
    next: &Review,
) -> BTreeSet<usize> {
    let skipped = if previous.config.root == next.config.root {
        previous
            .rows
            .iter()
            .enumerate()
            .filter(|(i, row)| row.automatic() && !selected.contains(i))
            .map(|(_, row)| row.key.identity())
            .collect::<BTreeSet<_>>()
    } else {
        BTreeSet::new()
    };
    next.rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.automatic() && !skipped.contains(&row.key.identity()))
        .map(|(i, _)| i)
        .collect()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct AutoImpact {
    new: usize,
    updates: usize,
    extra: usize,
}

impl AutoImpact {
    fn review(rows: &[Row], selected: &BTreeSet<usize>, visible: &[usize]) -> Option<Self> {
        let mut impact = Self::default();
        for (index, row) in rows.iter().enumerate().filter(|(_, row)| row.automatic()) {
            if row.state == State::New {
                impact.new += 1;
            } else {
                impact.updates += 1;
            }
            if !selected.contains(&index) || visible.binary_search(&index).is_err() {
                impact.extra += 1;
            }
        }
        (impact.extra > 0).then_some(impact)
    }
}

fn status_view(item: &Row, p: Palette) -> Div {
    let color = match item.state {
        State::Same => p.success,
        State::Invalid | State::Conflict => p.danger,
        State::New | State::Changed | State::LocalEdit => p.accent,
        _ => p.sub,
    };
    let glyph = match item.state {
        State::Same => "circle-check",
        State::Conflict | State::Invalid => "circle-alert",
        State::Changed | State::LocalEdit => "file-diff",
        State::Missing | State::Removed => "unlink",
        State::New => "plus",
        State::Library => "monitor",
    };
    row()
        .gap(px(6.))
        .flex_shrink_0()
        .child(icon(glyph, color, 15.))
        .child(label(item.label(), 12., color).font_weight(FontWeight::MEDIUM))
}

pub(crate) struct FolderView {
    language: &'static str,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    version_scroll: ScrollHandle,
    active_row: Option<usize>,
    focus_list: bool,
    reset_search: bool,
    changes_only: bool,
    checked_at: Option<String>,
    directories_ready: bool,
    dir: PathBuf,
    appearance: Appearance,
    input: Entity<InputState>,
    search: Entity<InputState>,
    plan: Review,
    selected: BTreeSet<usize>,
    library: bool,
    busy: bool,
    change_path: bool,
    message: String,
    failed: bool,
    detail: Option<Preview>,
    confirming: bool,
    awaiting_editor: bool,
    requested_source: Option<LinkedSource>,
    auto_review: Option<AutoImpact>,
}

impl FolderView {
    pub fn new(
        dir: PathBuf,
        appearance: Appearance,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Self {
        let input =
            c.new(|c| InputState::new(w, c).placeholder(ui("粘贴文件夹路径，或点击选择文件夹")));
        let search = c.new(|c| InputState::new(w, c).placeholder(ui("搜索名称、类型或路径")));
        c.subscribe(&search, |s, _, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                s.reset_position();
                c.notify();
            }
        })
        .detach();
        c.subscribe(&input, |s, _, event: &InputEvent, c| match event {
            InputEvent::PressEnter { .. } if !s.plan.config.active() || s.change_path => {
                s.bind_path(c)
            }
            InputEvent::Change => c.notify(),
            _ => {}
        })
        .detach();
        let mut view = Self {
            language: crate::locale::language_code(),
            list_focus: c.focus_handle(),
            scroll: Default::default(),
            version_scroll: ScrollHandle::new(),
            active_row: None,
            focus_list: true,
            reset_search: false,
            changes_only: false,
            checked_at: None,
            directories_ready: false,
            search,
            dir,
            appearance,
            input,
            plan: Review::default(),
            selected: BTreeSet::new(),
            library: false,
            busy: false,
            change_path: false,
            message: String::new(),
            failed: false,
            detail: None,
            confirming: false,
            awaiting_editor: false,
            requested_source: None,
            auto_review: None,
        };
        view.refresh(c);
        view
    }
    pub fn refresh(&mut self, c: &mut Context<Self>) {
        if !self.busy && !self.confirming && !self.change_path {
            self.run(Action::Refresh, c);
        }
    }
    pub(crate) fn resume_editor(&mut self, c: &mut Context<Self>) {
        if std::mem::take(&mut self.awaiting_editor) {
            self.refresh(c);
        }
    }

    pub(crate) fn reveal(&mut self, source: LinkedSource, c: &mut Context<Self>) {
        self.requested_source = Some(source);
        self.change_path = false;
        self.confirming = false;
        self.detail = None;
        self.library = false;
        self.awaiting_editor = false;
        self.refresh(c);
    }
    fn reset_position(&mut self) {
        self.auto_review = None;
        self.active_row = None;
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
    }

    pub(crate) fn handle_escape(&mut self, c: &mut Context<Self>) -> bool {
        if self.auto_review.take().is_some() {
            self.focus_list = true;
        } else if self.confirming {
            self.confirming = false;
        } else if self.detail.is_some() {
            self.detail = None;
        } else if self.change_path {
            self.change_path = false;
            self.message.clear();
        } else if self.changes_only && !self.library {
            self.changes_only = false;
            self.reset_position();
        } else {
            return false;
        }
        self.focus_list = true;
        c.notify();
        true
    }

    fn bind_path(&mut self, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let value = self.input.read(c).value().to_string();
        self.select_root(PathBuf::from(value.trim().trim_matches('"')), c);
    }

    fn choose(&mut self, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let pick = c.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(ui("选择资源文件夹").into()),
        });
        self.busy = true;
        c.notify();
        c.spawn(async move |this, c| {
            let picked = pick.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match picked {
                    Ok(Ok(Some(mut paths))) => {
                        if let Some(path) = paths.pop() {
                            s.select_root(path, c)
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        s.message = ui("无法打开文件选择器").into();
                        s.failed = true;
                    }
                }
                c.notify();
            });
        })
        .detach();
    }
    fn select_root(&mut self, root: PathBuf, c: &mut Context<Self>) {
        if root.as_os_str().is_empty() {
            self.message = ui("请选择资源文件夹").into();
            self.failed = true;
            c.notify();
            return;
        }
        self.run(Action::Set(Config { root, auto: false }), c)
    }

    fn run(&mut self, action: Action, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.confirming = false;
        self.auto_review = None;
        let refresh = matches!(action, Action::Refresh);
        self.failed = false;
        self.message.clear();
        c.notify();
        let dir = self.dir.clone();
        let current = self.plan.config.clone();
        let job = c.background_executor().spawn(async move {
            let mut changed = false;
            let mut message = String::new();
            let mut failed = false;
            let mut binding = current.clone();
            let run = (|| -> Result<Review> {
                if !matches!(action, Action::Refresh) {
                    let store = Store::open(&dir, false)?;
                    require_library(&store.db)?;
                    match action {
                        Action::Set(mut config) => {
                            if config.active() && config.root != current.root {
                                scan::check_root(&store, &config.root)?;
                                let resolved = config.root.canonicalize()?;
                                let name = resolved.to_str().context("路径编码无效")?;
                                config.root =
                                    PathBuf::from(name.strip_prefix(r"\\?\").unwrap_or(name));
                                // Reject unreadable or oversized selections before replacing the old binding.
                                scan::Scan::default().run(&config.root)?;
                            }
                            config.save(&store)?;
                        }
                        Action::Create => {
                            persist::initialize(&store, &current)?;
                            message = ui("目录已就绪").into();
                        }
                        Action::Pull(rows) => {
                            let mut count = 0;
                            let mut errors = Vec::new();
                            for row in &rows {
                                match persist::pull(&store, &current, row, true) {
                                    Ok(()) => {
                                        count += 1;
                                        changed = true;
                                    }
                                    Err(err) => {
                                        let note = err.to_string();
                                        errors.push(format!(
                                            "{} · {}",
                                            row.title,
                                            crate::locale::search_term(&note).unwrap_or(&note)
                                        ));
                                    }
                                }
                            }
                            message = format!("{} {count} / {}", ui("已同步"), rows.len());
                            if let Some(first) = errors.first() {
                                failed = true;
                                message.push_str(&format!(" · {first}"));
                            }
                        }
                        Action::KeepBoth(row) => {
                            persist::keep_both(&store, &current, &row)?;
                            message = ui("已保留本地版本，文件版本作为停用副本导入").into();
                            changed = true;
                        }
                        Action::Publish(row) => {
                            persist::publish(&store, &current, &row)?;
                            message = ui("已写入文件夹").to_owned();
                            changed = true;
                        }
                        Action::Refresh => {}
                    }
                }
                let store = Store::reader(&dir)?;
                binding = Config::load(&store)?;
                review(&store, binding.clone())
            })();
            let ready = run.as_ref().is_ok_and(|plan| {
                plan.config.active()
                    && plan.rows.is_empty()
                    && Kind::ALL
                        .iter()
                        .all(|kind| plan.config.root.join(kind.dir()).is_dir())
            });
            (run, binding, changed, message, failed, ready)
        });
        c.spawn(async move |this, c| {
            let (result, binding, changed, msg, failed, ready) = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                s.failed = failed;
                s.message = msg;
                let previous = s.detail.take();
                s.focus_list |= previous.is_some();
                match result {
                    Ok(plan) => {
                        s.directories_ready = ready;
                        let same_root = plan.config.root == s.plan.config.root;
                        let query = s.search.read(c).value().trim().to_lowercase();
                        let active = s.active_row.and_then(|offset| {
                            let index = *s.visible_indices(&query).get(offset)?;
                            s.rows().get(index).cloned()
                        });
                        if !same_root {
                            s.changes_only = false;
                            s.reset_search = true;
                            s.focus_list = true;
                            s.reset_position();
                            s.library = false;
                        }
                        s.checked_at = Some(chrono::Local::now().format("%H:%M:%S").to_string());
                        s.selected = selection_after_scan(&s.plan, &s.selected, &plan);
                        s.plan = plan;
                        s.change_path = false;
                        if let Some(source) = s.requested_source.take() {
                            if let Some(entry) = source.resolve(&s.plan).cloned() {
                                s.active_row = s
                                    .visible_indices(&query)
                                    .into_iter()
                                    .position(|i| same_entry(&entry, &s.plan.rows[i]));
                                if let Some(index) = s.active_row {
                                    s.scroll.scroll_to_item(index, ScrollStrategy::Center);
                                }
                                s.preview(entry, c);
                            } else {
                                s.failed = true;
                                s.message = ui("源文件关联已变化，请重新打开资源。").to_owned();
                            }
                        } else if same_root {
                            let anchor = previous.as_ref().map(|p| &p.row).or(active.as_ref());
                            s.active_row = anchor.and_then(|row| {
                                s.visible_indices(&query)
                                    .into_iter()
                                    .position(|i| same_entry(row, &s.rows()[i]))
                            });
                            if let Some(offset) = s.active_row {
                                s.scroll.scroll_to_item(offset, ScrollStrategy::Center);
                            }
                            if refresh
                                && let Some(previous) = previous
                                && let Some(entry) = s
                                    .rows()
                                    .iter()
                                    .find(|r| {
                                        r.state != State::Invalid && same_entry(&previous.row, r)
                                    })
                                    .cloned()
                            {
                                s.detail = Some(previous);
                                s.preview(entry, c);
                            }
                        }
                    }
                    Err(e) => {
                        s.requested_source = None;
                        if binding != s.plan.config {
                            s.reset_position();
                            s.directories_ready = false;
                            s.plan = Review {
                                config: binding,
                                ..Default::default()
                            };
                            s.selected.clear();
                        }
                        s.failed = true;
                        s.message = e.to_string();
                    }
                }
                if changed {
                    c.emit(Changed);
                }
                c.notify();
            });
        })
        .detach();
    }
    fn preview(&mut self, mut row: Row, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let root = self.plan.config.root.clone();
        let dir = self.dir.clone();
        let sharing = if row.kind == Kind::Tool && !row.key.member.is_empty() {
            self.plan
                .rows
                .iter()
                .filter(|r| r.key.path == row.key.path && r.disk.is_some())
                .count()
        } else {
            0
        };
        self.confirming = false;
        self.auto_review = None;
        self.busy = true;
        c.notify();
        let job = c.background_executor().spawn(async move {
            let store = Store::reader(&dir)?;
            require_library(&store.db)?;
            let mut truncated = false;
            let raw_file = if row.disk.is_some() {
                Some(scan::read(&root, &row)?.body)
            } else {
                None
            };
            let disk = raw_file
                .as_deref()
                .map(|text| display(row.kind, text, &mut truncated))
                .unwrap_or_default();
            let mut path = row.key.path.clone();
            let mut masked_changes = Vec::new();
            let (local, installed) = if row.local.is_some() {
                let snapshot = store.db.unchecked_transaction()?;
                let doc =
                    persist::local_document(&snapshot, &row)?.context("本地资源已移除，请刷新")?;
                let installed = if row.kind == Kind::Skill {
                    skill_store::active_manifest(&store, &row.id)?
                        .map(|v| v.files)
                        .unwrap_or_default()
                } else {
                    Default::default()
                };
                drop(snapshot);
                if row.state == State::Library {
                    path = persist::new_path(&row, &doc);
                }
                row.reviewed = Some(Box::new(ReviewedTarget::from_document(&doc)));
                let body = doc["content"].as_str().context("资源正文缺失")?;
                let local = display(row.kind, body, &mut truncated);
                if row.kind == Kind::Tool
                    && row.state != State::Same
                    && local == disk
                    && let Some(file) = raw_file.as_deref()
                {
                    masked_changes = changed_categories(body, file, &row.key.member);
                }
                (local, installed)
            } else {
                Default::default()
            };
            let (disk, local) = if row.kind == Kind::Skill {
                let source = if row.disk.is_some() {
                    let path = root.join(&row.key.path);
                    let package = crate::skill_packages::Snapshot::inspect_selected(
                        path.parent().context("缺少 Skill 目录")?,
                    )?;
                    ensure!(Some(package.digest()) == row.disk, "文件已变化，请重新检查");
                    package.files().clone()
                } else {
                    Default::default()
                };
                let list =
                    |body: String,
                     files: &BTreeMap<String, crate::skill_packages::BlobRef>,
                     other: &BTreeMap<String, crate::skill_packages::BlobRef>| {
                        if files.is_empty() {
                            return body;
                        }
                        let mut names = files
                            .iter()
                            .map(|(path, blob)| {
                                let indicator = match other.get(path) {
                                    None => "+",
                                    Some(old) if old != blob => "~",
                                    _ => "·",
                                };
                                format!("{indicator}  {path}")
                            })
                            .collect::<Vec<_>>();
                        names.sort_by_key(|name| name.starts_with('·'));
                        let suffix = if names.len() > 100 { "\n…" } else { "" };
                        names.truncate(100);
                        format!(
                            "{} {}\n{}{suffix}\n\n{body}",
                            files.len(),
                            ui("个文件"),
                            names.join("\n")
                        )
                    };
                (
                    list(disk, &source, &installed),
                    list(local, &installed, &source),
                )
            } else {
                (disk, local)
            };
            // Compare only what is safe to display. No unmasked MCP value reaches a diff row.
            let comparison = if row.local.is_some() && row.disk.is_some() && local != disk {
                compare_text(&disk, &local)
            } else {
                Vec::new()
            };
            Ok::<_, anyhow::Error>(Preview {
                row,
                path,
                sharing,
                masked_changes,
                local,
                disk,
                comparison,
                truncated,
            })
        });
        c.spawn(async move |this, c| {
            let value = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                if s.requested_source.is_some() {
                    s.refresh(c);
                    return;
                }
                match value {
                    Ok(detail) => {
                        if s.detail.is_none() {
                            s.version_scroll = ScrollHandle::new();
                        }
                        s.detail = Some(detail);
                        s.focus_list = true;
                        s.message.clear();
                        s.failed = false;
                    }
                    Err(err) => {
                        s.detail = None;
                        s.message = err.to_string();
                        s.failed = true;
                    }
                }
                c.notify()
            });
        })
        .detach();
    }

    fn path_picker(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let typed = !self.input.read(c).value().trim().is_empty();
        row()
            .w_full()
            .mt(px(9.))
            .gap(px(9.))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .text_size(px(13.))
                        .prefix(icon("path", p.sub, 17.))
                        .h(px(36.)),
                ),
            )
            .when(typed, |bar| {
                bar.child(
                    button(
                        "folder-bind",
                        "使用路径",
                        true,
                        p,
                        c.listener(|s, _, _, c| s.bind_path(c)),
                    )
                    .h(px(36.))
                    .tab_index(0),
                )
            })
            .child(
                button(
                    "folder-browse",
                    "选择文件夹",
                    !typed,
                    p,
                    c.listener(|s, _, _, c| s.choose(c)),
                )
                .h(px(36.))
                .tab_index(0),
            )
    }

    fn guide(&self, linked: bool, short: bool, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let mut examples = column()
            .w_full()
            .mt(px(if short { 12. } else { 22. }))
            .gap(px(3.))
            .child(
                label("目录结构示例", 12., p.sub)
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb(px(5.)),
            );
        for (kind, example, note) in [
            (Kind::Prompt, "prompts/会议纪要.md", "Markdown 或纯文本"),
            (
                Kind::Skill,
                "skills/review/SKILL.md",
                "保留脚本、参考和附件",
            ),
            (Kind::Tool, "tools/server.json", "支持单个服务及工具集合"),
        ] {
            examples = examples.child(
                row()
                    .min_h(px(if short { 44. } else { 54. }))
                    .gap(px(10.))
                    .py(px(4.))
                    .border_t_1()
                    .border_color(rgb(p.divider))
                    .child(kind_tile(kind.key(), p, 31.))
                    .child(
                        label(kind_title(kind), 13., p.ink)
                            .w(px(if crate::locale::language_code() == "es" {
                                130.
                            } else {
                                89.
                            }))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        label(example, 13., p.ink)
                            .flex_1()
                            .min_w_0()
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                    .child(label(note, 12., p.sub).flex_1().min_w_0().text_right()),
            );
        }
        let content = column()
            .w_full()
            .max_w(px(620.))
            .flex_shrink_0()
            .py(px(if short { 8. } else { 22. }))
            .gap(px(11.))
            .items_center()
            .when(!linked, |v| {
                v.child(
                    row()
                        .size(px(68.))
                        .mb(px(6.))
                        .rounded(px(21.))
                        .bg(rgb(p.selection))
                        .justify_center()
                        .child(icon("folder-open", p.accent, 34.)),
                )
            })
            .child(
                label(
                    if linked {
                        "文件夹中还没有资源"
                    } else {
                        "在同一个文件夹里维护 AI 资源"
                    },
                    20.,
                    p.ink,
                )
                .font_weight(FontWeight::SEMIBOLD)
                .text_center(),
            )
            .when(!linked, |v| {
                v.child(
                    label(
                        "用常用编辑器修改文件，在这里检查变化，再同步到资源库。",
                        13.,
                        p.sub,
                    )
                    .text_center(),
                )
                .child(self.path_picker(p, c))
            })
            .when(linked && !self.directories_ready, |v| {
                v.child(label("只创建缺少的目录，不会覆盖文件。", 13., p.sub))
                    .child(action(
                        "folder-create",
                        "plus",
                        "创建标准目录",
                        true,
                        p,
                        c.listener(|s, _, _, c| s.run(Action::Create, c)),
                    ))
            })
            .when(linked && self.directories_ready, |v| {
                v.child(
                    label(
                        "用常用编辑器修改文件，在这里检查变化，再同步到资源库。",
                        13.,
                        p.sub,
                    )
                    .text_center(),
                )
                .child(action(
                    "folder-open-ready",
                    "folder-open",
                    "打开目录",
                    true,
                    p,
                    c.listener(|s, _, _, c| s.open_directory(c)),
                ))
            })
            .child(examples);
        column()
            .id("folder-guide")
            .flex_1()
            .w_full()
            .min_h_0()
            .items_center()
            .overflow_y_scroll()
            .child(div().flex_1())
            .child(content)
            .child(div().flex_1())
            .into_any_element()
    }

    fn open_directory(&mut self, c: &mut Context<Self>) {
        let root = &self.plan.config.root;
        if crate::skill_packages::pin_selected_directory(root).is_ok() {
            c.open_with_system(root);
        } else {
            self.message = ui("目录不可用，请检查路径和访问权限").into();
            self.failed = true;
            c.notify();
        }
    }

    fn linked_path(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let full = self.plan.config.name().to_owned();
        let short = compact_path(&full);
        row()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .child(
                row()
                    .id("folder-open")
                    .tab_index(0)
                    .flex_1()
                    .min_w_0()
                    .h(px(34.))
                    .rounded(px(8.))
                    .gap(px(8.))
                    .px(px(6.))
                    .cursor_pointer()
                    .hover(move |v| v.bg(rgb(p.bg)))
                    .focus(move |v| v.bg(rgb(p.selection)))
                    .child(icon("folder-open", p.accent, 18.))
                    .child(
                        label(short, 13., p.ink)
                            .flex_1()
                            .min_w_0()
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                    .tooltip(move |w, c| {
                        Tooltip::new(format!("{} · {full}", ui("打开目录"))).build(w, c)
                    })
                    .on_click(c.listener(|s, _, _, c| s.open_directory(c))),
            )
            .child(
                button(
                    "folder-change",
                    "更换",
                    false,
                    p,
                    c.listener(|s, _, w, c| {
                        if s.busy {
                            return;
                        }
                        s.input.update(c, |v, c| {
                            v.set_value(s.plan.config.name().to_owned(), w, c);
                            v.focus(w, c);
                        });
                        s.change_path = true;
                        s.auto_review = None;
                        s.message.clear();
                        c.notify();
                    }),
                )
                .tab_index(0)
                .flex_shrink_0(),
            )
            .child(action(
                "folder-forget",
                "unlink",
                "解除关联",
                false,
                p,
                c.listener(|s, _, w, c| {
                    if s.busy {
                        return;
                    }
                    s.input.update(c, |v, c| v.set_value("", w, c));
                    s.run(Action::Set(Config::default()), c);
                }),
            ))
    }

    fn request_auto(&mut self, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.auto_review.take().is_some() {
            c.notify();
            return;
        }
        let mut config = self.plan.config.clone();
        if !config.auto {
            let visible = if self.library {
                vec![]
            } else {
                let query = self.search.read(c).value().trim().to_lowercase();
                self.visible_indices(&query)
            };
            if let Some(impact) = AutoImpact::review(&self.plan.rows, &self.selected, &visible) {
                self.auto_review = Some(impact);
                self.focus_list = true;
                c.notify();
                return;
            }
        }
        config.auto = !config.auto;
        self.run(Action::Set(config), c);
    }

    fn auto_notice(&self, impact: &AutoImpact, p: Palette, c: &mut Context<Self>) -> Div {
        let summary = message(
            "将导入 {new} 项，更新 {updates} 个停用项。其中 {extra} 项未勾选或已筛除。",
            &[
                ("new", &impact.new.to_string()),
                ("updates", &impact.updates.to_string()),
                ("extra", &impact.extra.to_string()),
            ],
        );
        let actions = row()
            .w_full()
            .gap(px(9.))
            .flex_shrink_0()
            .child(icon("folder-sync", p.accent, 20.))
            .child(
                label(summary, 13., p.ink)
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(19.)),
            )
            .child(
                button(
                    "folder-auto-cancel",
                    "取消",
                    false,
                    p,
                    c.listener(|s, _, _, c| {
                        s.auto_review = None;
                        s.focus_list = true;
                        c.notify();
                    }),
                )
                .flex_shrink_0(),
            )
            .child(
                button(
                    "folder-auto-confirm",
                    "确认开启",
                    true,
                    p,
                    c.listener(|s, _, _, c| {
                        if s.auto_review.take().is_some() {
                            let mut config = s.plan.config.clone();
                            config.auto = true;
                            s.run(Action::Set(config), c);
                        }
                    }),
                )
                .flex_shrink_0(),
            );
        column()
            .w_full()
            .flex_shrink_0()
            .gap(px(4.))
            .child(actions)
            .child(
                label(
                    "提示词、Skill 和 MCP 将从文件夹同步到本地。新资源默认停用，源文件保持不变。",
                    12.,
                    p.sub,
                )
                .w_full()
                .pl(px(29.))
                .line_height(px(18.)),
            )
    }

    fn header(&self, linked: bool, p: Palette, c: &mut Context<Self>) -> Div {
        let auto = self.plan.config.auto;
        let mut status = row().flex_1().min_w_0().gap(px(6.));
        if self.busy {
            status = status.child(label("处理中", 12., p.sub));
        } else if !self.failed && !self.message.is_empty() {
            let text = self.message.clone();
            status = status.child(icon("circle-check", p.success, 15.)).child(
                label(text.clone(), 13., p.success)
                    .id("folder-success")
                    .flex_1()
                    .min_w_0()
                    .line_clamp(1)
                    .text_ellipsis()
                    .tooltip(move |w, c| Tooltip::new(text.clone()).build(w, c)),
            );
        }
        let mut title = row()
            .w_full()
            .min_w_0()
            .gap(px(12.))
            .flex_shrink_0()
            .child(widgets::heading("资源文件夹", p).flex_shrink_0())
            .child(status);
        if linked {
            title = title
                .child(
                    focusable_control(row().id("folder-auto"), p)
                        .gap(px(9.))
                        .px(px(8.))
                        .h(px(34.))
                        .rounded(px(8.))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(move |v| v.bg(rgb(p.bg)))
                        .focus(move |v| v.bg(rgb(p.selection)))
                        .child(label("自动同步", 13., p.ink))
                        .child(switch_track(auto, p))
                        .tooltip(|w, c| {
                            Tooltip::new(ui(
                                "每 30 秒检查新资源和未启用项。文件移走时保留本地副本。",
                            ))
                            .build(w, c)
                        })
                        .on_click(c.listener(|s, _, _, c| s.request_auto(c))),
                )
                .child(
                    action(
                        "folder-reload",
                        "refresh",
                        "检查变化",
                        false,
                        p,
                        c.listener(|s, _, w, c| {
                            if s.active_row.is_some() {
                                w.focus(&s.list_focus);
                            }
                            s.refresh(c);
                        }),
                    )
                    .bg(rgb(p.field)),
                );
        } else if self.change_path {
            title = title.child(
                button(
                    "folder-cancel",
                    "取消",
                    false,
                    p,
                    c.listener(|s, _, _, c| {
                        s.handle_escape(c);
                    }),
                )
                .tab_index(0),
            );
        }
        column()
            .gap(px(9.))
            .flex_shrink_0()
            .child(title)
            .when(linked, |v| v.child(self.linked_path(p, c)))
    }

    fn controls(&self, narrow: bool, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let mut tabs = segment_strip(p).flex_shrink_0();
        for (index, (library, title, count)) in [
            (false, "文件夹", self.plan.rows.len()),
            (true, "本地可导出", self.plan.library.len()),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(
                segment(
                    ("folder-tab", index),
                    title,
                    self.library == library,
                    p,
                    c.listener(move |s, _, w, c| {
                        if s.library != library {
                            s.library = library;
                            s.reset_position();
                            w.focus(&s.list_focus);
                            c.notify();
                        }
                    }),
                )
                .tab_index(0)
                .h(px(30.))
                .gap(px(7.))
                .focus(move |v| v.bg(rgb(p.selection)))
                .child(label(
                    count.to_string(),
                    12.,
                    if library == self.library {
                        p.accent
                    } else {
                        p.dim
                    },
                )),
            );
        }
        let search = row()
            .min_w_0()
            .gap(px(12.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(search_input(&self.search, p, c)),
            )
            .when(!self.library, |v| {
                v.child(
                    row()
                        .id("folder-changes-only")
                        .tab_index(0)
                        .cursor_pointer()
                        .h(px(34.))
                        .px(px(6.))
                        .rounded(px(8.))
                        .gap(px(7.))
                        .hover(move |v| v.bg(rgb(p.bg)))
                        .focus(move |v| v.bg(rgb(p.selection)))
                        .child(check_mark(self.changes_only, p))
                        .child(label("仅看变化", 13., p.ink).whitespace_nowrap())
                        .on_click(c.listener(|s, _, w, c| {
                            s.changes_only = !s.changes_only;
                            s.reset_position();
                            w.focus(&s.list_focus);
                            c.notify();
                        })),
                )
            });
        if narrow {
            column()
                .gap(px(10.))
                .child(row().child(tabs))
                .child(search)
                .into_any_element()
        } else {
            row()
                .gap(px(20.))
                .child(tabs)
                .child(search.flex_1())
                .into_any_element()
        }
    }
    fn rows(&self) -> &[Row] {
        if self.library {
            &self.plan.library
        } else {
            &self.plan.rows
        }
    }

    fn visible_indices(&self, query: &str) -> Vec<usize> {
        self.rows()
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                (self.library || !self.changes_only || row.state != State::Same)
                    && matches_query(row, query)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn toggle_visible(&mut self, eligible: &[usize], c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.auto_review = None;
        if eligible.iter().all(|i| self.selected.contains(i)) {
            for i in eligible {
                self.selected.remove(i);
            }
        } else {
            self.selected.extend(eligible);
        }
        c.notify();
    }

    fn list_key(&mut self, e: &KeyDownEvent, w: &mut Window, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let key = e.keystroke.key.as_str();
        if key == "f5" {
            if self.active_row.is_some() {
                w.focus(&self.list_focus);
            }
            self.refresh(c);
            c.stop_propagation();
            return;
        }
        if e.keystroke.modifiers.control && key == "f" {
            self.search.update(c, |s, c| s.focus(w, c));
            c.stop_propagation();
            return;
        }
        if key == "down" && self.search.read(c).focus_handle(c).is_focused(w) {
            w.focus(&self.list_focus);
            self.active_row = None;
        }
        if !self.list_focus.is_focused(w) {
            return;
        }
        let query = self.search.read(c).value().trim().to_lowercase();
        let indices = self.visible_indices(&query);
        let n = indices.len();
        if n == 0 {
            return;
        }
        let current = self.active_row.unwrap_or(0).min(n - 1);
        let item = &self.rows()[indices[current]];
        match key {
            "a" if e.keystroke.modifiers.control && !self.library => {
                let eligible = indices
                    .into_iter()
                    .filter(|i| self.plan.rows[*i].automatic())
                    .collect::<Vec<_>>();
                self.toggle_visible(&eligible, c);
            }
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                let Some(next) = widgets::list_target(&self.scroll, key, self.active_row, n) else {
                    return;
                };
                self.active_row = Some(next);
                self.scroll.scroll_to_item(next, ScrollStrategy::Center);
            }
            "enter" if item.state != State::Invalid => {
                let item = item.clone();
                self.active_row = Some(current);
                self.preview(item, c)
            }
            "space" | " " if item.automatic() => {
                self.active_row = Some(current);
                self.toggle_visible(&[indices[current]], c);
            }
            _ => return,
        }
        c.stop_propagation();
        c.notify();
    }

    fn record(&self, index: usize, offset: usize, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let active = self.active_row == Some(offset);
        let item = &self.rows()[index];
        let info = if item.state == State::Library {
            format!("{}  ·  {}/", kind_name(item.kind.key()), item.kind.dir())
        } else if !item.detail.is_empty() {
            crate::locale::search_term(&item.detail)
                .map_or_else(|| item.detail.clone(), str::to_owned)
        } else if item.files > 1 {
            format!("{}  ·  {} {}", item.key.path, item.files, ui("个文件"))
        } else if let Some(name) = item
            .local_title
            .as_deref()
            .filter(|name| *name != item.title)
        {
            format!("{}  ·  {name}", item.key.path)
        } else {
            item.key.path.clone()
        };
        let selected = item.automatic() && self.selected.contains(&index);
        let review = item.clone();
        let invalid = item.state == State::Invalid;
        let hover = p.kind(item.kind.key()).card;
        row()
            .id(("folder-review", index))
            .w_full()
            .h(px(widgets::ROW_HEIGHT))
            .px(px(6.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(if active { p.accent } else { p.divider }))
            .when(active, |v| v.bg(rgb(p.selection)))
            .when(!invalid, |v| {
                focusable_control(v, p)
                    .focus(move |v| v.bg(rgb(p.selection)))
                    .cursor_pointer()
                    .hover(move |v| v.bg(rgb(if active { p.selection } else { hover })))
                    .on_click(c.listener(move |s, _, _, c| {
                        if !s.busy {
                            s.active_row = Some(offset);
                            s.preview(review.clone(), c)
                        }
                    }))
            })
            .when(!self.library, |v| {
                v.child(
                    row()
                        .id(("pick-file", index))
                        .w(px(32.))
                        .h_full()
                        .flex_shrink_0()
                        .justify_center()
                        .when(item.automatic(), |mark| {
                            mark.cursor_pointer()
                                .child(check_mark(selected, p))
                                .on_click(c.listener(move |s, _, w, c| {
                                    c.stop_propagation();
                                    s.active_row = None;
                                    w.focus(&s.list_focus);
                                    s.toggle_visible(&[index], c);
                                }))
                        }),
                )
            })
            .child(kind_tile(item.kind.key(), p, 34.))
            .child(
                column()
                    .id(("folder-entry", index))
                    .min_w_0()
                    .flex_1()
                    .gap(px(4.))
                    .child(
                        label(item.title.clone(), 14., p.ink)
                            .line_clamp(1)
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        label(info.clone(), 12., if invalid { p.danger } else { p.sub })
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                    .when(invalid || info.chars().count() > 54, |v| {
                        v.tooltip(move |w, c| Tooltip::new(info.clone()).build(w, c))
                    }),
            )
            .child(status_view(item, p))
            .child(
                row()
                    .w(px(25.))
                    .flex_shrink_0()
                    .justify_center()
                    .when(!invalid, |v| v.child(icon("chevron-right", p.dim, 16.))),
            )
            .into_any_element()
    }

    fn list(&self, indices: Vec<usize>, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let eligible = indices
            .iter()
            .copied()
            .filter(|&i| self.rows()[i].automatic())
            .collect::<Vec<_>>();
        let checked = eligible
            .iter()
            .copied()
            .filter(|i| self.selected.contains(i))
            .collect::<Vec<_>>();
        let total = eligible.len();
        let list = uniform_list(
            if self.library {
                "folder-library"
            } else {
                "folder-files"
            },
            indices.len(),
            c.processor(move |s, range: std::ops::Range<usize>, _, c| {
                range
                    .filter_map(|i| indices.get(i).map(|index| (i, *index)))
                    .map(|(i, index)| s.record(index, i, p, c))
                    .collect()
            }),
        )
        .track_scroll(self.scroll.clone())
        .size_full();
        let head = row()
            .w_full()
            .h(px(36.))
            .flex_shrink_0()
            .bg(rgb(p.bg))
            .rounded(px(9.))
            .px(px(6.))
            .gap(px(10.))
            .when(!self.library, |v| {
                v.child(widgets::select_all(
                    "folder-select",
                    total,
                    checked.len(),
                    p,
                    c.listener(move |s, _, w, c| {
                        w.focus(&s.list_focus);
                        s.toggle_visible(&eligible, c);
                    }),
                ))
            })
            .child(div().w(px(34.)))
            .child(
                label("资源", 12., p.sub)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1(),
            )
            .child(label("状态", 12., p.sub).font_weight(FontWeight::MEDIUM))
            .child(div().w(px(25.)));
        column()
            .min_h_0()
            .flex_1()
            .child(head)
            .child(scroll_region(&self.scroll, list).id("folder-list-viewport"))
            .when(!self.library, |v| {
                v.child(self.sync_bar(total, checked, p, c))
            })
            .into_any_element()
    }

    fn sync_bar(
        &self,
        total: usize,
        checked: Vec<usize>,
        p: Palette,
        c: &mut Context<Self>,
    ) -> Div {
        let auto = self.plan.config.auto;
        let actionable = total > 0
            || self
                .plan
                .rows
                .iter()
                .any(|r| r.state == State::Conflict || r.incoming() && r.enabled);
        let count = checked.len();
        let notice = if auto {
            "每 30 秒从文件夹同步全部新资源和停用项，包括未勾选的条目。"
        } else {
            "手动同步 · 文件移走或解除关联时，双方内容都会保留。"
        };
        row()
            .w_full()
            .mt(px(12.))
            .py(px(8.))
            .gap(px(12.))
            .flex_shrink_0()
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(5.))
                    .when(actionable, |v| {
                        v.child(label(
                            "新资源默认停用。已启用项和冲突需单独确认。",
                            13.,
                            p.ink,
                        ))
                    })
                    .child(label(notice, 12., p.sub)),
            )
            .when(count > 0, |v| {
                v.child(
                    button(
                        "folder-sync",
                        format!("{}  {count}", ui("同步所选")),
                        true,
                        p,
                        c.listener(move |s, _, _, c| {
                            let rows = checked
                                .iter()
                                .filter_map(|i| {
                                    s.plan.rows.get(*i).filter(|r| r.automatic()).cloned()
                                })
                                .collect();
                            s.run(Action::Pull(rows), c);
                        }),
                    )
                    .tab_index(0)
                    .h(px(36.))
                    .px(px(15.))
                    .flex_shrink_0(),
                )
            })
            .when(count == 0, |v| {
                v.when_some(self.checked_at.as_ref(), |v, time| {
                    v.child(label(
                        message("上次检查 {time}", &[("time", time)]),
                        12.,
                        p.sub,
                    ))
                })
            })
    }

    fn no_results(&self, query: &str, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let filtered = !query.is_empty();
        let changes_only = !self.library && self.changes_only;
        let (glyph, title) = if filtered {
            ("search", "没有匹配的资源")
        } else if changes_only {
            ("circle-check", "没有待处理的变化")
        } else {
            ("library", "所有本地资源都已关联，或资源库为空。")
        };
        widgets::empty_state(glyph, title, p.accent, p.selection, p)
            .when(filtered || changes_only, |v| {
                v.child(button(
                    "folder-reset-search",
                    if filtered {
                        "清除搜索和筛选"
                    } else {
                        "显示全部资源"
                    },
                    false,
                    p,
                    c.listener(|s, _, w, c| {
                        s.changes_only = false;
                        s.search.update(c, |v, c| v.set_value("", w, c));
                        s.reset_position();
                        w.focus(&s.list_focus);
                        c.notify();
                    }),
                ))
            })
            .into_any_element()
    }
}

impl Render for FolderView {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        if self.language != crate::locale::language_code() {
            self.language = crate::locale::language_code();
            self.search.update(c, |v, c| {
                v.set_placeholder(ui("搜索名称、类型或路径"), w, c)
            });
            self.input.update(c, |v, c| {
                v.set_placeholder(ui("粘贴文件夹路径，或点击选择文件夹"), w, c)
            });
        }
        if std::mem::take(&mut self.reset_search) {
            self.search.update(c, |v, c| v.set_value("", w, c));
        }
        let short = w.viewport_size().height < px(685.);
        let narrow = w.viewport_size().width < px(if self.language == "zh" { 760. } else { 990. });
        let mut page = column()
            .size_full()
            .min_w_0()
            .min_h_0()
            .px(px(GUTTER))
            .pt(px(24.))
            .pb(px(18.))
            .gap(px(18.))
            .bg(rgb(p.surface));
        if let Some(detail) = &self.detail {
            if std::mem::take(&mut self.focus_list) {
                w.focus(&self.list_focus);
            }
            return page
                .track_focus(&self.list_focus)
                .on_key_down(c.listener(|s, e: &KeyDownEvent, _, c| {
                    if e.keystroke.key == "f5" {
                        s.refresh(c);
                        c.stop_propagation();
                    } else if (e.keystroke.key == "escape" && s.handle_escape(c))
                        || scroll_page(&s.version_scroll, e)
                    {
                        c.stop_propagation();
                    }
                }))
                .child(self.review_detail(detail, p, c));
        }
        let linked = self.plan.config.active() && !self.change_path;
        page = page.child(self.header(linked, p, c));
        if self.failed && !self.message.is_empty() {
            let text = crate::locale::search_term(&self.message)
                .map_or_else(|| self.message.clone(), str::to_owned);
            page = page.child(
                row()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .child(icon("circle-alert", p.danger, 16.))
                    .child(
                        label(text.clone(), 13., p.danger)
                            .id("folder-status")
                            .flex_1()
                            .line_clamp(1)
                            .text_ellipsis()
                            .tooltip(move |w, c| Tooltip::new(text.clone()).build(w, c)),
                    )
                    .child(tile(
                        "folder-dismiss",
                        "close",
                        "关闭",
                        p.sub,
                        p.surface,
                        p,
                        c.listener(|s, _, _, c| {
                            s.message.clear();
                            c.notify();
                        }),
                    )),
            );
        }
        if !linked {
            return page.child(self.guide(false, short, p, c));
        }
        if std::mem::take(&mut self.focus_list) {
            w.focus(&self.list_focus);
        }
        let query = self.search.read(c).value().trim().to_lowercase();
        let indices = self.visible_indices(&query);
        let content = if !indices.is_empty() {
            self.list(indices, p, c)
        } else if self.library || !query.is_empty() || self.changes_only {
            self.no_results(&query, p, c)
        } else {
            self.guide(true, short, p, c)
        };
        page.on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| s.list_key(e, w, c)))
            .when_some(self.auto_review.as_ref(), |v, impact| {
                v.child(self.auto_notice(impact, p, c))
            })
            .child(self.controls(narrow, p, c))
            .child(
                column()
                    .id("folder-list-focus")
                    .track_focus(&self.list_focus)
                    .tab_index(0)
                    .flex_1()
                    .min_h_0()
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Key, Kind, Review, Row, State, compact_path, display, matches_query, same_entry,
        selection_after_scan,
    };
    use std::collections::BTreeSet;

    #[test]
    fn automatic_review_counts_only_extra_eligible_writes() {
        let rows = [
            State::New,
            State::New,
            State::Changed,
            State::Changed,
            State::Conflict,
            State::LocalEdit,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, state)| Row {
            state,
            enabled: i == 3,
            ..Default::default()
        })
        .collect::<Vec<_>>();
        let all = BTreeSet::from([0, 1, 2]);
        assert_eq!(super::AutoImpact::review(&rows, &all, &[0, 1, 2]), None);
        assert_eq!(
            super::AutoImpact::review(&rows, &all, &[0, 1]),
            Some(super::AutoImpact {
                new: 2,
                updates: 1,
                extra: 1
            })
        );
        assert_eq!(
            super::AutoImpact::review(&rows, &BTreeSet::from([0, 2]), &[1, 2, 3]),
            Some(super::AutoImpact {
                new: 2,
                updates: 1,
                extra: 2
            })
        );
        assert!(super::AutoImpact::review(&rows[3..], &BTreeSet::new(), &[]).is_none());
    }

    #[test]
    fn compact_paths_keep_complete_directory_names_and_a_readable_leaf() {
        let short = r"T:\项目\客户资料\资料库";
        assert_eq!(compact_path(short), short);
        let long = format!(r"T:\{}\客户资料\项目\资料库", "很长的目录名称".repeat(16));
        assert_eq!(compact_path(&long), r"T:\…\客户资料\项目\资料库");
        let leaf = format!("C:/{}-notes", "一".repeat(90));
        let text = compact_path(&leaf);
        assert_eq!(text.chars().count(), 58);
        assert!(text.ends_with("-notes"));
    }

    #[test]
    fn preview_limits_characters_and_masks_tool_credentials_before_diffing() {
        let mut truncated = false;
        let excerpt = display(Kind::Prompt, &"词".repeat(4002), &mut truncated);
        assert!(truncated && excerpt.ends_with('…'));
        assert_eq!(excerpt.chars().count(), 4001);
        let mut truncated = false;
        let raw = r#"{"url":"https://example.invalid/endpoint?token=QA_PARAM","headers":{"Authorization":"Bearer QA_SECRET"}}"#;
        let safe = display(Kind::Tool, raw, &mut truncated);
        assert!(!truncated && !safe.contains("QA_SECRET") && !safe.contains("QA_PARAM"));
        assert!(safe.contains("Authorization"));
        assert!(safe.contains("••••") && !safe.contains("DINGDONG_REPLACE"));
    }

    #[test]
    fn masked_differences_report_only_public_field_categories() {
        let old = r#"{"mcpServers":{"Docs":{"url":"https://example.invalid/a","headers":{"X-Secret":"private"}},"docs":{"command":"node"}}}"#;
        let new = r#"{"mcpServers":{"Docs":{"url":"https://example.invalid/b","headers":{"X-Custom":"other"}},"docs":{"command":"python"}}}"#;
        let fields = super::changed_categories(old, new, "Docs");
        assert_eq!(fields.len(), 2);
        assert!(fields.contains(&"服务地址") && fields.contains(&"请求头"));
        assert_eq!(
            super::changed_categories(old, new, "docs"),
            vec!["命令与参数"]
        );
        assert!(super::changed_categories(old, new, "absent").is_empty());
    }

    #[test]
    fn reordering_keeps_exclusions_and_never_preselects_conflicts_or_enabled_items() {
        let entry = |name, state, enabled| Row {
            key: Key::new(name, ""),
            state,
            enabled,
            ..Default::default()
        };
        let mut previous = Review::default();
        previous.config.root = "A".into();
        previous.rows = vec![
            entry("skipped", State::New, false),
            entry("a", State::New, false),
        ];
        let mut next = Review::default();
        next.config.root = "A".into();
        next.rows = vec![
            entry("a", State::Conflict, false),
            entry("active", State::Changed, true),
            entry("new", State::New, false),
            entry("skipped", State::New, false),
        ];
        let selected = BTreeSet::from([1]);
        assert_eq!(
            selection_after_scan(&previous, &selected, &next),
            BTreeSet::from([2])
        );
        next.config.root = "B".into();
        assert_eq!(
            selection_after_scan(&previous, &selected, &next),
            BTreeSet::from([2, 3])
        );
    }

    #[test]
    fn a_refreshed_selection_preserves_member_case_and_local_identity() {
        let mut source = Row {
            key: Key::new("tools/shared.json", "Docs"),
            ..Default::default()
        };
        let mut next = source.clone();
        next.state = State::LocalEdit;
        next.title = "Renamed".into();
        assert!(same_entry(&source, &next));
        assert!(matches_query(&next, "docs"));
        next.key.member = "docs".into();
        assert!(!same_entry(&source, &next));
        source.state = State::Library;
        source.id = "left".into();
        next.state = State::Library;
        next.id = "right".into();
        assert!(!same_entry(&source, &next));
        next.id.clone_from(&source.id);
        assert!(same_entry(&source, &next));
    }

    #[test]
    fn search_checks_kind_title_path_and_status() {
        let row = Row {
            title: "Team Review".to_owned(),
            key: Key::new("skills/review/SKILL.md", ""),
            kind: Kind::Skill,
            state: State::Same,
            ..Default::default()
        };
        for q in [
            "team",
            "skill",
            "review/skill.md",
            &super::ui("已同步").to_lowercase(),
        ] {
            assert!(matches_query(&row, q));
        }
        assert!(!matches_query(&row, "absent"));
    }
}
