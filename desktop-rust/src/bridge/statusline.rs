use anyhow::Result;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::io::Read;

use std::time::Duration;

use serde_json::{Value, json};

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct State {
    receipt: Value,
    hash: String,
    current: bool,
    skills: std::collections::BTreeSet<String>,
    mcps: std::collections::BTreeSet<String>,
}

fn unsafe_char(c: char) -> bool {
    c.is_control()
        || c == '\u{061C}'
        || c == '\u{200B}'
        || c == '\u{200E}'
        || c == '\u{200F}'
        || ('\u{2028}'..='\u{202E}').contains(&c)
        || ('\u{2060}'..='\u{2069}').contains(&c)
        || c == '\u{FEFF}'
}

fn text(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    if s.len() > 128 {
        return None;
    }
    for c in s.chars() {
        if unsafe_char(c) {
            return None;
        }
    }
    Some(s.to_string())
}

fn clean(input: &Value) -> Value {
    let mut out = json!({});
    let ps = input["prompts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(text)
        .take(24)
        .collect::<Vec<_>>();
    let mut left = 24 - ps.len();
    if !ps.is_empty() {
        out["prompts"] = json!(ps);
    }
    for group in ["skills", "mcps"] {
        let mut map = serde_json::Map::new();
        for (k, v) in input[group].as_object().into_iter().flatten() {
            if left == 0 {
                break;
            }
            if k.is_empty() || k.len() > 160 || k.chars().any(unsafe_char) {
                continue;
            }
            if let Some(token) = text(v) {
                map.insert(k.clone(), json!(token));
                left -= 1;
            }
        }
        if !map.is_empty() {
            out[group] = Value::Object(map);
        }
    }
    if input["tokens"] == true {
        out["tokens"] = json!(true);
    }
    out
}

fn key(input: &Value) -> Option<String> {
    let session_id = input
        .get("session_id")
        .and_then(Value::as_str)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .filter(|s| {
            s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })?;

    let envroot = std::env::var("CLAUDE_PROJECT_DIR").ok();
    let project = [
        input["workspace"]["project_dir"].as_str(),
        envroot.as_deref(),
        input["cwd"].as_str(),
        input["workspace"]["current_dir"].as_str(),
    ]
    .into_iter()
    .flatten()
    .find(|s| std::path::Path::new(s).is_absolute())?
    .to_owned();
    let path = project.replace('\\', "/");
    let path = path.trim_end_matches('/');
    let path = if path.is_empty() { "/" } else { path };
    let path = if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_string()
    };

    Some(super::content_version(&("claude-code", session_id, path)))
}

fn result(v: &Value) -> Option<Value> {
    if v["isError"] == true || v["is_error"] == true {
        return None;
    }
    for obj in [v, &v["structuredContent"]] {
        if obj["status"].is_string() {
            return Some(obj.clone());
        }
    }
    let parse = |t: &str| {
        serde_json::from_str::<Value>(t)
            .ok()
            .filter(|r| r["status"].is_string())
    };
    if let Some(s) = v.as_str() {
        return parse(s);
    }
    let list = v.as_array().or_else(|| v["content"].as_array())?;
    list.iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .find_map(parse)
}

fn update(s: &mut State, e: &Value) {
    let event = e["hook_event_name"].as_str().unwrap_or("");
    if event == "UserPromptSubmit" {
        s.current = false;
        s.skills.clear();
        s.mcps.clear();
        return;
    }
    if !matches!(event, "PostToolUse" | "PostToolUseFailure") {
        return;
    }
    let Some((ns, tool)) = e["tool_name"]
        .as_str()
        .and_then(|n| n.strip_prefix("mcp__"))
        .and_then(|n| n.split_once("__"))
    else {
        return;
    };
    let server = ns.to_ascii_lowercase().replace('_', "-");
    let own = matches!(server.as_str(), "dingdong" | "dingdong-preview");
    if own && tool == "dingdong_bridge" {
        let previously_current = s.current;
        s.current = false;

        if event == "PostToolUse"
            && let Some(reply) = result(&e["tool_response"]).filter(|r| r["status"] == "ok")
        {
            let next = reply["hash"].as_str().unwrap_or("");
            if next.len() == 12 && next.bytes().all(|b| b.is_ascii_hexdigit()) {
                if reply["statusLine"].is_object() {
                    s.receipt = clean(&reply["statusLine"]);
                    s.hash = next.into();
                    s.current = true;
                } else if reply["unchanged"] == true && !s.hash.is_empty() && s.hash == next {
                    s.current = true;
                }
            }
        }
        if !s.current || !previously_current {
            s.skills.clear();
            s.mcps.clear();
        } else {
            s.skills.retain(|id| s.receipt["skills"].get(id).is_some());
            s.mcps.retain(|id| s.receipt["mcps"].get(id).is_some());
        }

        return;
    }
    if !s.current {
        return;
    }
    if own && tool == "dingdong_load_skill" && event == "PostToolUse" {
        if let Some(reply) = result(&e["tool_response"]).filter(|r| r["status"] == "ok")
            && let Some(id) = reply["skill"]["id"].as_str()
            && s.receipt["skills"].get(id).is_some()
        {
            s.skills.insert(id.to_string());
        }
    } else if !own && !tool.is_empty() && s.receipt["mcps"].get(&server).is_some() {
        s.mcps.insert(server);
    }
}

fn render(s: &State, host: &Value) -> String {
    if !s.current {
        return "DingDong · 本轮未加载".into();
    }
    let mut parts: Vec<String> = s.receipt["prompts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(text)
        .collect();
    for (group, marked) in [("skills", &s.skills), ("mcps", &s.mcps)] {
        for (id, v) in s.receipt[group].as_object().into_iter().flatten() {
            if let Some(mut token) = text(v) {
                if marked.contains(id) {
                    token.push('*');
                }
                parts.push(token);
            }
        }
    }
    let content = if parts.is_empty() {
        "本轮无可见资源".into()
    } else {
        parts.join(" | ")
    };
    let mut line = format!("DingDong · {content}");
    if s.receipt["tokens"] == true {
        for (key, name) in [
            ("total_input_tokens", "输入"),
            ("total_output_tokens", "输出"),
        ] {
            if let Some(n) = host["context_window"][key].as_u64().filter(|n| *n > 0) {
                line.push_str(&format!(" · {name} {n}"));
            }
        }
    }
    line
}

pub(crate) fn run(profile: &std::path::Path, hook: bool) -> Result<()> {
    let mut input = String::new();
    std::io::stdin()
        .take(1_048_577)
        .read_to_string(&mut input)?;

    if input.len() > 1_048_576 {
        return Ok(());
    }

    let Ok(input) = serde_json::from_str::<Value>(&input) else {
        return Ok(());
    };
    let Some(key) = key(&input) else {
        return Ok(());
    };
    let db_path = profile.join("claude-receipts.sqlite3");
    if profile.join("dingdong.sqlite3").is_file()
        && crate::store::Store::reader(profile)
            .map(|store| !crate::clipboard_mode::Modules::load(&store).library)
            .unwrap_or(true)
    {
        if !hook {
            print!("DingDong · 内容管理已关闭");
        }
        return Ok(());
    }

    if !hook {
        if !db_path.exists() {
            print!("DingDong · 本轮未加载");
            return Ok(());
        }

        let db = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(2))?;

        let state = read_state(&db, &key)?;
        print!("{}", render(&state, &input));
        return Ok(());
    }

    std::fs::create_dir_all(profile)?;

    let mut db = Connection::open(&db_path)?;
    db.busy_timeout(Duration::from_secs(2))?;

    db.execute(
        "CREATE TABLE IF NOT EXISTS receipts(scope TEXT PRIMARY KEY, state TEXT NOT NULL, updated INTEGER NOT NULL)",
        [],
    )?;

    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut state = read_state(&tx, &key)?;
    update(&mut state, &input);
    let encoded = serde_json::to_string(&state)?;
    tx.execute(
    "INSERT INTO receipts(scope,state,updated) VALUES(?1,?2,?3) ON CONFLICT(scope) DO UPDATE SET state=excluded.state,updated=excluded.updated",
    rusqlite::params![key, encoded, chrono::Utc::now().timestamp_millis()],
)?;
    tx.execute(
    "DELETE FROM receipts WHERE scope IN (SELECT scope FROM receipts ORDER BY updated DESC,scope LIMIT -1 OFFSET 128)",
    [],
)?;
    tx.commit()?;
    Ok(())
}

fn read_state(db: &rusqlite::Connection, k: &str) -> anyhow::Result<State> {
    let raw: Option<String> = db
        .query_row("SELECT state FROM receipts WHERE scope = ?1", [k], |row| {
            row.get(0)
        })
        .optional()?;

    match raw {
        Some(s) => {
            let parsed: State = serde_json::from_str(&s).unwrap_or_default();
            Ok(parsed)
        }
        None => Ok(State::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_hash_and_stars() {
        let mut s = State::default();
        let r = json!({"skills":{"sk":"♦ A"},"mcps":{"dingdong-test-abc":"♠ B"}});
        update(&mut s, &json!({"hook_event_name":"UserPromptSubmit"}));
        update(
            &mut s,
            &json!({"hook_event_name":"PostToolUse","tool_name":"mcp__dingdong__dingdong_bridge","tool_response":{"status":"ok","hash":"123456abcdef","statusLine":r}}),
        );
        update(
            &mut s,
            &json!({"hook_event_name":"PostToolUse","tool_name":"mcp__dingdong__dingdong_load_skill","tool_response":{"status":"ok","skill":{"id":"sk"}}}),
        );
        assert!(render(&s, &json!({})).contains("♦ A*"));
        update(
            &mut s,
            &json!({"hook_event_name":"PostToolUseFailure","tool_name":"mcp__dingdong-test-abc__echo"}),
        );
        assert!(render(&s, &json!({})).contains("♠ B*"));
        update(
            &mut s,
            &json!({"hook_event_name":"PostToolUse","tool_name":"mcp__dingdong__dingdong_bridge","tool_response":{"status":"ok","hash":"123456abcdef","unchanged":true}}),
        );
        assert!(render(&s, &json!({})).contains("♦ A*") && render(&s, &json!({})).contains("♠ B*"));
        update(&mut s, &json!({"hook_event_name":"UserPromptSubmit"}));
        update(
            &mut s,
            &json!({"hook_event_name":"PostToolUse","tool_name":"mcp__dingdong__dingdong_bridge","tool_response":{"status":"ok","hash":"123456abcdef","unchanged":true}}),
        );
        assert!(
            !render(&s, &json!({})).contains("♦ A*") && !render(&s, &json!({})).contains("♠ B*")
        );
        assert_eq!(
            clean(&json!({"prompts":["bad\u{001b}","good"]})),
            json!({"prompts":["good"]})
        );
    }
}
