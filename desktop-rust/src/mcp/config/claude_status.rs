use anyhow::{Context, Result, anyhow};
#[cfg(windows)]
use base64::Engine;
use std::path::Path;

use serde_json::{Value, json};
use std::{fs, io::Write};
pub(crate) fn install(executable: &Path, profile: &Path, project: &Path) -> anyhow::Result<String> {
    setup(executable, profile, project, true)
}
pub(crate) fn preview(executable: &Path, profile: &Path, project: &Path) -> anyhow::Result<String> {
    setup(executable, profile, project, false)
}
fn setup(executable: &Path, profile: &Path, project: &Path, write: bool) -> anyhow::Result<String> {
    let project = project.canonicalize().map_err(anyhow::Error::msg)?;
    let dir = project.join(".claude");
    super::reject_link(&dir).map_err(anyhow::Error::msg)?;
    if write {
        fs::create_dir_all(&dir)?;
        super::reject_link(&dir).map_err(anyhow::Error::msg)?;
    }

    let target = dir.join("settings.local.json");
    let shared = dir.join("settings.json");
    super::reject_link(&target).map_err(anyhow::Error::msg)?;
    super::reject_link(&shared).map_err(anyhow::Error::msg)?;

    let _lock = if write {
        let lock_path = std::env::temp_dir().join(format!(
            "dingdong-claude-status-{}.lock",
            crate::bridge::content_version(&target.to_string_lossy())
        ));
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(anyhow::Error::msg)?;
        lock_file.lock().map_err(anyhow::Error::msg)?;
        Some(lock_file)
    } else {
        None
    };

    let raw = super::read_bounded(&target, 1_048_576).map_err(anyhow::Error::msg)?;
    let mut local = obj(raw.as_deref())?;

    let display = display_command(executable, profile)?;
    let hook = json!({
        "type": "command",
        "command": executable,
        "args": ["--claude-receipt-hook", "--profile", profile]
    });

    let raw_shared = super::read_bounded(&shared, 1_048_576).map_err(anyhow::Error::msg)?;
    let shared_doc = obj(raw_shared.as_deref())?;

    let status = local
        .get("statusLine")
        .or_else(|| shared_doc.get("statusLine"));
    if let Some(status) = status
        && (status.get("type").and_then(|t| t.as_str()) != Some("command")
            || status.get("command").and_then(|c| c.as_str()) != Some(&display))
    {
        return Ok("项目已有其他状态栏，保留原设置".into());
    }

    if local.get("disableAllHooks") == Some(&serde_json::Value::Bool(true))
        || shared_doc.get("disableAllHooks") == Some(&serde_json::Value::Bool(true))
    {
        return Ok("项目已禁用会话钩子，保留原设置".into());
    }
    if !settings(&mut local, &display, &hook)? {
        return Ok("项目状态栏已一致".into());
    }

    if !write {
        return Ok("预计更新 .claude/settings.local.json 的项目状态栏与会话钩子".into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    if raw.is_some() {
        fs::set_permissions(tmp.path(), fs::metadata(&target)?.permissions())?;
    }
    serde_json::to_writer_pretty(&mut tmp, &local)?;
    tmp.write_all(b"\n")?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    for p in [&dir, &target, &shared] {
        super::reject_link(p).map_err(anyhow::Error::msg)?;
    }
    let same = super::read_bounded(&target, 1_048_576).map_err(anyhow::Error::msg)? == raw
        && super::read_bounded(&shared, 1_048_576).map_err(anyhow::Error::msg)? == raw_shared;
    anyhow::ensure!(same, "配置被其他进程修改");
    if raw.is_some() {
        tmp.persist(&target)?;
    } else {
        tmp.persist_noclobber(&target)?;
    }
    Ok("项目状态栏已连接".into())
}
fn obj(raw: Option<&[u8]>) -> anyhow::Result<serde_json::Value> {
    let raw = match raw {
        None => return Ok(serde_json::Value::Object(serde_json::Map::new())),
        Some(raw) => raw,
    };

    let raw = raw.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(raw);

    let value = serde_json::from_slice::<serde_json::Value>(raw)
        .map_err(|_| anyhow::anyhow!("JSON 解析失败"))?;

    if !value.is_object() {
        return Err(anyhow::anyhow!("JSON 内容必须是对象"));
    }

    Ok(value)
}
fn settings(doc: &mut Value, display: &str, hook: &Value) -> Result<bool> {
    let before = doc.clone();
    doc.as_object_mut()
        .context("配置格式无效")?
        .entry("statusLine")
        .or_insert_with(|| json!({"type": "command", "command": display}));
    const MATCHER: &str = "^mcp__dingdong(?:[-_][A-Za-z0-9_-]+)?__";
    let hooks = doc
        .as_object_mut()
        .context("配置格式无效")?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("钩子格式无效")?;
    for (event, matcher) in [
        ("UserPromptSubmit", None),
        ("PostToolUse", Some(MATCHER)),
        ("PostToolUseFailure", Some(MATCHER)),
    ] {
        let groups = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .context("钩子列表格式无效")?;
        let exists = groups.iter().any(|g| {
            g["matcher"].as_str() == matcher
                && g["hooks"].as_array().is_some_and(|v| {
                    v.iter().any(|h| {
                        h["type"] == hook["type"]
                            && h["command"] == hook["command"]
                            && h["args"] == hook["args"]
                    })
                })
        });
        if !exists {
            let mut group = json!({"hooks": [hook]});
            if let Some(p) = matcher {
                group["matcher"] = json!(p);
            }
            groups.push(group);
        }
    }
    Ok(*doc != before)
}
fn display_command(executable: &Path, profile: &Path) -> Result<String> {
    let validate_path = |path: &Path| -> Result<String> {
        if !path.is_absolute() {
            return Err(anyhow!("path must be absolute: {:?}", path));
        }
        let s = path
            .to_str()
            .ok_or_else(|| anyhow!("path is not valid UTF-8: {:?}", path))?;
        if s.contains('\0') || s.contains('\r') || s.contains('\n') {
            return Err(anyhow!("path contains NUL, CR, or LF: {:?}", path));
        }
        Ok(s.to_owned())
    };

    let exe_str = validate_path(executable)?;
    let profile_str = validate_path(profile)?;

    #[cfg(windows)]
    {
        let escape_for_powershell = |s: &str| -> String { s.replace('\'', "''") };

        let exe_lit = escape_for_powershell(&exe_str);
        let profile_lit = escape_for_powershell(&profile_str);

        let script = format!(
            "[Console]::InputEncoding=[Text.UTF8Encoding]::new($false);[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);$OutputEncoding=[Text.UTF8Encoding]::new($false);$payload=[Console]::In.ReadToEnd();$payload | & '{exe_lit}' '--claude-statusline' '--profile' '{profile_lit}'; exit $LASTEXITCODE"
        );

        let byte_vec: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let encoded = base64::engine::general_purpose::STANDARD.encode(&byte_vec);

        Ok(format!(
            "powershell -NoLogo -NoProfile -NonInteractive -EncodedCommand {}",
            encoded
        ))
    }

    #[cfg(not(windows))]
    {
        let escape_single_quotes = |s: &str| -> String { s.replace('\'', "'\\''") };

        let exe_lit = escape_single_quotes(&exe_str);
        let profile_lit = escape_single_quotes(&profile_str);

        Ok(format!(
            "'{}' --claude-statusline --profile '{}'",
            exe_lit, profile_lit
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_project_entry_is_idempotent() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path();
        let dir = project.join(".claude");
        let file = dir.join("settings.local.json");
        fs::create_dir(&dir)?;
        fs::write(
            &file,
            serde_json::to_vec(
                &json!({"permissions":{"allow":["Read"]},"hooks":{"PostToolUse":[{"matcher":"Edit","hooks":[{"type":"command","command":"existing"}]}]}}),
            )?,
        )?;
        let exe = project.join("叮咚's.exe");
        let profile = project.join("临时 profile");
        assert_eq!(install(&exe, &profile, project)?, "项目状态栏已连接");
        let bytes = fs::read(&file)?;
        let v: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(v["permissions"]["allow"][0], "Read");
        assert_eq!(
            v["hooks"]["PostToolUse"][0]["hooks"][0]["command"],
            "existing"
        );
        assert!(v["hooks"].get("PreToolUse").is_none());
        for event in ["PostToolUse", "PostToolUseFailure", "UserPromptSubmit"] {
            let last = &v["hooks"][event][v["hooks"][event].as_array().unwrap().len() - 1];
            assert_eq!(
                last["hooks"][0],
                json!({"type":"command","command":exe,"args":["--claude-receipt-hook","--profile",profile]})
            );
        }
        assert_eq!(install(&exe, &profile, project)?, "项目状态栏已一致");
        assert_eq!(fs::read(&file)?, bytes);
        Ok(())
    }

    #[test]
    fn native_project_preserves_other_statusline() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path();
        let dir = project.join(".claude");
        fs::create_dir(&dir)?;
        let exe = project.join("叮咚's.exe");
        let profile = project.join("临时 profile");
        let shared = dir.join("settings.json");
        let local = dir.join("settings.local.json");
        let foreign = br#"{"statusLine":{"type":"command","command":"mine"}}"#;
        fs::write(&shared, foreign)?;
        assert_eq!(
            install(&exe, &profile, project)?,
            "项目已有其他状态栏，保留原设置"
        );
        assert!(!local.exists());
        assert_eq!(fs::read(&shared)?, foreign);
        fs::rename(&shared, &local)?;
        assert_eq!(
            install(&exe, &profile, project)?,
            "项目已有其他状态栏，保留原设置"
        );
        assert_eq!(fs::read(&local)?, foreign);
        fs::write(&local, "{invalid")?;
        assert!(install(&exe, &profile, project).is_err());
        assert_eq!(fs::read(&local)?, br#"{invalid"#);
        Ok(())
    }
}
