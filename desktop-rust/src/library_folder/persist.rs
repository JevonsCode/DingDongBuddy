use super::*;
use crate::skill_packages::{self, pin_selected_directory, valid_slug};
use rusqlite::{Transaction, TransactionBehavior};
use std::{fs, io::Write};

fn begin<'a>(store: &'a Store, config: &Config) -> Result<Transaction<'a>> {
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    ensure!(
        config.active() && Config::load(store)? == *config,
        "文件夹设置已变化，请刷新"
    );
    ensure!(
        !crate::clipboard_mode::enabled(store),
        "纯剪贴板模式已暂停同步"
    );
    Ok(tx)
}

fn path_in_use(
    tx: &Transaction<'_>,
    config: &Config,
    path: &str,
    member: Option<&str>,
) -> Result<bool> {
    // A new export reserves the entire file. An import can add a single
    // member to an existing multi-server file. Missing files retain ownership.
    let query = if cfg!(windows) {
        "SELECT EXISTS(SELECT 1 FROM library_folder_links WHERE root=?1 AND case_fold(path)=case_fold(?2) AND (?3 IS NULL OR member=?3))"
    } else {
        "SELECT EXISTS(SELECT 1 FROM library_folder_links WHERE root=?1 AND path=?2 AND (?3 IS NULL OR member=?3))"
    };
    Ok(tx.query_row(query, params![config.name(), path, member], |r| r.get(0))?)
}

fn current(tx: &Transaction<'_>, config: &Config, row: &Row) -> Result<Option<Value>> {
    if row.state == State::New {
        ensure!(
            !path_in_use(tx, config, &row.key.path, Some(&row.key.member))?,
            "关联已变化，请刷新"
        );
    } else if row.state != State::Library {
        let linked = tx
            .query_row(
                "SELECT path,member,base FROM library_folder_links WHERE root=? AND id=?",
                params![config.name(), row.id],
                |r| {
                    Ok((
                        Key {
                            path: r.get(0)?,
                            member: r.get(1)?,
                        },
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        ensure!(
            linked.is_some_and(|(key, base)| key.identity() == row.key.identity()
                && row.base.as_ref() == Some(&base)),
            "关联已变化，请刷新"
        );
    } else {
        ensure!(
            !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM library_folder_links WHERE root=? AND id=?)",
                (config.name(), &row.id),
                |r| r.get::<_, bool>(0)
            )?,
            "资源已关联，请刷新"
        );
    }
    local_document(tx, row)
}

pub(super) fn local_document(db: &Connection, row: &Row) -> Result<Option<Value>> {
    let doc = document::get(db, &row.id)?;
    if let Some(doc) = &doc {
        let body = doc["content"].as_str().context("资源正文缺失")?;
        let digest = local_digest(db, row.kind, &row.id, body)?;
        if let Some(target) = row.reviewed.as_deref() {
            ensure!(
                *target == ReviewedTarget::from_document(doc),
                "本地名称或适用规则已变化，请刷新后重新确认。"
            );
        }
        ensure!(
            row.local.as_ref() == Some(&digest)
                && doc["type"] == row.kind.key()
                && doc["enabled"] == row.enabled,
            "本地资源已变化，请刷新"
        );
    } else {
        ensure!(row.local.is_none(), "本地资源已移除，请刷新");
    }
    Ok(doc)
}

fn link(
    tx: &Transaction<'_>,
    config: &Config,
    row: &Row,
    file: &scan::FileItem,
    id: &str,
) -> Result<()> {
    if matches!(row.state, State::New | State::Library) {
        tx.execute("INSERT INTO library_folder_links(root,path,member,id,kind,title,base) VALUES(?,?,?,?,?,?,?)",
            params![config.name(),file.key.path,file.key.member,id,file.kind.key(),file.title,file.digest])?;
    } else {
        // Update by the previously verified ID, even for a case-only rename
        // or a keep-both import that changes which copy owns the link.
        ensure!(tx.execute("UPDATE library_folder_links SET path=?,id=?,title=?,base=? WHERE root=? AND id=? AND base=?",
            params![file.key.path,id,file.title,file.digest,config.name(),row.id,row.base])? == 1, "关联已变化，请刷新");
    }
    Ok(())
}

pub(super) fn accept_common_version(store: &Store, config: &Config, row: &Row) -> Result<()> {
    ensure!(
        row.state == State::Same && row.disk == row.local,
        "内容不一致，请刷新"
    );
    let file = scan::read(&config.root, row)?;
    let tx = begin(store, config)?;
    current(&tx, config, row)?.context("本地内容已移除")?;
    link(&tx, config, row, &file, &row.id)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn pull(store: &Store, config: &Config, row: &Row, manual: bool) -> Result<()> {
    ensure!(
        row.automatic()
            || manual && matches!(row.state, State::Conflict | State::Removed | State::Changed),
        "请先检查该项"
    );
    scan::check_root(store, &config.root)?;
    let file = scan::read(&config.root, row)?;
    incoming(store, config, row, file, false)
}

pub(super) fn keep_both(store: &Store, config: &Config, row: &Row) -> Result<()> {
    ensure!(row.state == State::Conflict, "仅冲突项可另存");
    scan::check_root(store, &config.root)?;
    let file = scan::read(&config.root, row)?;
    incoming(store, config, row, file, true)
}

fn incoming(
    store: &Store,
    config: &Config,
    row: &Row,
    file: scan::FileItem,
    copy: bool,
) -> Result<()> {
    let mut package = if row.kind == Kind::Skill {
        let source = config.root.join(&file.key.path);
        let dir = source.parent().context("缺少 Skill 目录")?;
        let record = if !copy && let Some(mut record) = skill_store::load(store, &row.id)? {
            let update = record.history.check_selected(dir)?;
            record.history.apply_reviewed(&update, &file.digest)?;
            record.source = dir.to_owned();
            record
        } else {
            let mut draft = skill_store::SkillRecord::draft(store, None, dir)?;
            if !copy && row.local.is_some() {
                draft.id = row.id.clone();
            }
            draft.title = file.title.clone();
            draft
        };
        ensure!(
            record.history.current_digest() == file.digest,
            "Skill 已变化，请刷新"
        );
        Some(record)
    } else {
        None
    };
    let tx = begin(store, config)?;
    let existing = current(&tx, config, row)?.filter(|_| !copy);
    let now = chrono::Utc::now().to_rfc3339();
    let id = if let Some(ref doc) = package {
        doc.id.clone()
    } else if existing.is_some() {
        row.id.clone()
    } else {
        store.new_id()?
    };
    if let Some(package) = package.as_mut() {
        skill_store::save_in(&tx, package, skill_store::WriteAction::Content)?;
        if existing.is_none() {
            tx.execute(
                "UPDATE items SET enabled=0 WHERE section='library' AND id=?",
                [&id],
            )?;
        }
    } else {
        let is_new = existing.is_none();
        let mut doc = existing.unwrap_or_else(|| {
            json!({
                "id":id,"type":file.kind.key(),"title":file.title,"source":"资源文件夹",
                "createdAt":now,"enabled":false,"pinned":false,"activation":"taskMatch"
            })
        });
        doc["content"] = json!(file.body);
        doc["updatedAt"] = json!(now);
        if is_new {
            document::insert_resource(&tx, &doc)?;
        } else {
            document::replace_resource(&tx, &doc)?;
        }
    }
    link(&tx, config, row, &file, &id)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn initialize(store: &Store, config: &Config) -> Result<()> {
    scan::check_root(store, &config.root)?;
    let _pins = pin_selected_directory(&config.root)?;
    for kind in Kind::ALL {
        let dir = config.root.join(kind.dir());
        if !dir.try_exists()? {
            fs::create_dir(&dir)?;
        }
        pin_selected_directory(&dir).context("目录不可用或为链接")?;
    }
    Ok(())
}

fn safe_name(title: &str) -> String {
    let cleaned = title
        .chars()
        .take(75)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    let stem = cleaned.trim_matches([' ', '-']);
    if stem.is_empty() || valid_slug(stem).is_err() {
        "resource".into()
    } else {
        stem.to_string()
    }
}

pub(super) fn new_path(row: &Row, doc: &Value) -> String {
    let title = doc["title"].as_str().unwrap_or_default();
    let name = safe_name(title);
    match row.kind {
        Kind::Prompt => format!("prompts/{name}.md"),
        Kind::Skill => format!("skills/{name}/SKILL.md"),
        Kind::Tool => format!(
            "tools/{}.json",
            crate::store::resources::server_name(title, &row.id)
        ),
    }
}

pub(super) fn publish(store: &Store, config: &Config, row: &Row) -> Result<()> {
    ensure!(
        matches!(row.state, State::Library | State::LocalEdit),
        "仅可写入没有冲突的资源"
    );
    scan::check_root(store, &config.root)?;
    let tx = begin(store, config)?;
    let doc = current(&tx, config, row)?.context("本地内容已移除")?;
    let body = doc["content"].as_str().context("缺少本地正文")?;
    let rel = if row.state == State::Library {
        new_path(row, &doc)
    } else {
        row.key.path.clone()
    };
    skill_packages::valid_relative(&rel)?;
    if row.state == State::Library {
        ensure!(
            !path_in_use(&tx, config, &rel, None)?,
            "目标路径已关联其他资源，请先修改标题"
        );
    }
    let root = &config.root;
    let path = root.join(&rel);
    let dir = path.parent().context("文件路径无效")?;
    let group = root.join(row.kind.dir());
    if row.state == State::Library && !group.try_exists()? {
        let _guard = pin_selected_directory(root)?;
        fs::create_dir(&group)?;
    }
    let mut member = String::new();
    if row.kind == Kind::Skill {
        let parent = dir.parent().context("缺少 Skill 目录")?;
        let slug = dir
            .file_name()
            .and_then(|s| s.to_str())
            .context("目录名称无效")?;
        valid_slug(slug)?;
        if let Some(snapshot) = skill_store::active_snapshot(store, &row.id)? {
            ensure!(snapshot.body()? == body, "Skill 正文与附件版本不一致");
            skill_packages::publish_owned(&snapshot, parent, slug, row.disk.as_deref())?;
        } else {
            ensure!(
                row.state == State::Library && !dir.try_exists()?,
                "已有同名文件，请先修改标题"
            );
            ensure!(body.len() <= 4 * 1024 * 1024, "Skill 正文超过 4 MB");
            let _parent_guard = pin_selected_directory(parent)?;
            fs::create_dir(dir)?;
            write_text(&path, body, None)?;
            // Give a previously text-only Skill a real package history so the
            // next scan compares like for like, including any future assets.
            let mut record = skill_store::SkillRecord::draft(store, None, dir)?;
            record.id = row.id.clone();
            record.title = row.title.clone();
            skill_store::save_in(&tx, &mut record, skill_store::WriteAction::Content)?;
        }
    } else {
        ensure!(
            body.len() <= 4 * 1024 * 1024 && !body.contains('\0'),
            "不支持超过 4 MB 或二进制内容"
        );
        if row.kind == Kind::Tool {
            // Never replace a multi-server file with one entry.
            let raw: Value = serde_json::from_str(body.trim_start_matches('\u{feff}'))
                .context("导出需要 JSON 对象")?;
            let parsed = crate::mcp::Server::parse(
                body,
                path.file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or("server"),
            )
            .map_err(|_| anyhow::anyhow!("请检查 MCP 格式"))?;
            if raw.get("mcpServers").is_some() {
                member = parsed.name;
            }
            ensure!(
                raw.is_object() && raw.get("servers").is_none(),
                "请转换为单个 MCP 配置"
            );
        }
        if row.state == State::LocalEdit {
            let original = scan::text(&path)?;
            scan::read(root, row)?;
            ensure!(member == row.key.member, "工具名称已改变，请直接编辑源配置");
            let mut text = body.to_owned();
            if !member.is_empty() {
                let mut all: Value = serde_json::from_str(original.trim_start_matches('\u{feff}'))?;
                let key = if all.get("mcpServers").is_some() {
                    "mcpServers"
                } else {
                    "servers"
                };
                ensure!(all[key].get(&member).is_some(), "工具集合已变化");
                let current: Value = serde_json::from_str(body.trim_start_matches('\u{feff}'))?;
                all[key][&member] = current["mcpServers"][&member].clone();
                text = serde_json::to_string_pretty(&all)?;
            }
            write_text(&path, &text, Some(&original))?;
        } else {
            write_text(&path, body, None)?;
        }
    }
    let result = scan::load_one(root, &rel, row.kind, &member)?;
    link(&tx, config, row, &result, &row.id)?;
    tx.commit()?;
    Ok(())
}

fn write_text(path: &Path, body: &str, previous: Option<&str>) -> Result<()> {
    let parent = path.parent().context("文件夹不可用")?;
    let pins = pin_selected_directory(parent)?;
    // Windows requires write sharing on the parent for an atomic child
    // rename. Keep the validated ancestors and deny parent deletion.
    #[cfg(windows)]
    let _pins = {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        let mut pins = pins;
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .custom_flags(0x00200000 | 0x02000000)
            .open(parent)?;
        let meta = handle.metadata()?;
        ensure!(
            meta.is_dir() && meta.file_attributes() & 0x400 == 0,
            "目录不能是链接"
        );
        pins.pop();
        pins.push(handle);
        pins
    };
    #[cfg(not(windows))]
    let _pins = pins;
    ensure!(body.len() <= 4 * 1024 * 1024, "文件超过 4 MB");
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(body.as_bytes())?;
    temp.as_file().sync_all()?;
    let temp = temp.into_temp_path();
    if let Some(previous) = previous {
        ensure!(scan::text(path)? == previous, "文件已变化，请重新检查");
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)
            .context("无法新建，可能已有同名文件")?;
    }
    Ok(())
}
