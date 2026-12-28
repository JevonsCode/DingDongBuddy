use crate::store::Store;
use anyhow::Result;
use rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};

fn label(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| {
            (!c.is_control() || c.is_whitespace())
                && !matches!(
                    *c,
                    '\u{061c}'
                        | '\u{200b}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{202a}'..='\u{202e}'
                        | '\u{2060}'..='\u{2069}'
                        | '\u{feff}'
                )
        })
        .collect();
    let normalized = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let mut out: String = chars.by_ref().take(8).collect();
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

fn markdown(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\\' | '*' | '_' | '[' | ']' | '\u{60}' | '|' => {
                out.push('\\');
                out.push(c);
            }
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn valid_symbol(text: &str) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    !text.is_empty()
        && text.chars().count() <= 16
        && text.graphemes(true).count() == 1
        && text.chars().all(|c| {
            !c.is_control()
                && !c.is_whitespace()
                && !matches!(c, '|' | '*' | '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
}

pub(crate) fn symbols(store: &Store) -> Value {
    let raw = store
        .setting("dingdong.agentApi.conversationFooterSymbols")
        .and_then(|s| serde_json::from_str::<Value>(&s).ok());
    let values = match raw {
        Some(Value::String(text)) => serde_json::from_str(&text).ok(),
        other => other,
    };
    let values = values.as_ref().and_then(Value::as_object);
    let mut result = Map::new();
    for (key, default) in [("prompt", "♥"), ("skill", "♦"), ("mcp", "♠")] {
        let symbol = values
            .and_then(|map| map.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| valid_symbol(s))
            .unwrap_or(default);
        result.insert(key.into(), Value::String(symbol.into()));
    }
    Value::Object(result)
}

struct Badge {
    kind: String,
    id: String,
    server: String,
    token: String,
}

fn badge(
    store: &Store,
    id: &str,
    kind: &str,
    symbols: &Value,
    use_markdown: bool,
) -> Result<Option<Badge>> {
    let mut stmt = store.db.prepare_cached(
        "SELECT c.title, \
         CASE WHEN json_valid(m.document) THEN json_extract(m.document, '$.agentSessionName') END, \
         COALESCE(CASE WHEN json_valid(m.document) THEN json_extract(m.document, '$.hideInAgentConversation') END, 0) \
         FROM list_cards c \
         LEFT JOIN item_meta m ON m.section = c.section AND m.id = c.id \
         WHERE c.section = 'library' AND c.id = ?1",
    )?;

    let row = stmt
        .query_row((id,), |row| {
            let title: String = row.get(0)?;
            let alias: Option<String> = row.get(1)?;
            let hidden: bool = row.get(2)?;
            Ok((title, alias, hidden))
        })
        .optional()?;

    let (title, alias, hidden) = match row {
        Some(r) => r,
        None => return Ok(None),
    };

    if hidden || title.trim().is_empty() {
        return Ok(None);
    }

    if kind != "skill" && kind != "prompt" && kind != "mcp" {
        return Ok(None);
    }

    let symbol = symbols[kind].as_str().unwrap_or(match kind {
        "skill" => "♦",
        "prompt" => "♥",
        "mcp" => "♠",
        _ => "",
    });

    let label_str = label(
        alias
            .as_deref()
            .filter(|a| !a.trim().is_empty())
            .unwrap_or(&title),
    );
    if label_str.is_empty() {
        return Ok(None);
    }

    let token = if use_markdown {
        format!("{} {}", markdown(symbol), markdown(&label_str))
    } else {
        format!("{} {}", symbol, label_str)
    };

    let server = if kind == "mcp" {
        crate::store::resources::server_name(&title, id)
    } else {
        String::new()
    };

    Ok(Some(Badge {
        kind: kind.to_string(),
        id: id.to_string(),
        server,
        token,
    }))
}

pub(super) fn catalog(store: &Store, source: &str, active: &Value) -> Result<Value> {
    let client = super::scope::client_id(source);
    let sym = symbols(store);
    let mut badges = Vec::new();
    let categories = [("prompts", "prompt"), ("skills", "skill"), ("mcps", "mcp")];

    for (category, kind) in categories {
        for candidate in active[category].as_array().into_iter().flatten() {
            if badges.len() >= 24 {
                break;
            }
            if let Some(id) = candidate["id"].as_str()
                && let Some(badge) = badge(store, id, kind, &sym, client == "codex")?
            {
                badges.push(badge);
            }
        }
    }

    let tokens = badges.iter().map(|b| b.token.clone()).collect::<Vec<_>>();
    let show_tokens = store
        .setting("dingdong.agentApi.showConversationTokenUsage")
        .is_none_or(|v| v == "true");

    if client == "claude-code" {
        let mut obj = Map::new();

        let mut prompt_tokens = Vec::new();
        let mut skill_map = Map::new();
        let mut mcp_map = Map::new();

        for badge in &badges {
            match badge.kind.as_str() {
                "prompt" => prompt_tokens.push(badge.token.clone()),
                "skill" => {
                    skill_map.insert(badge.id.clone(), json!(badge.token));
                }
                "mcp" => {
                    mcp_map.insert(badge.server.clone(), json!(badge.token));
                }
                _ => {}
            }
        }

        if !prompt_tokens.is_empty() {
            obj.insert("prompts".to_string(), json!(prompt_tokens));
        }
        if !skill_map.is_empty() {
            obj.insert("skills".to_string(), json!(skill_map));
        }
        if !mcp_map.is_empty() {
            obj.insert("mcps".to_string(), json!(mcp_map));
        }
        if show_tokens {
            obj.insert("tokens".to_string(), json!(true));
        }

        Ok(json!({"statusLine":obj}))
    } else {
        if badges.is_empty() {
            Ok(json!({}))
        } else {
            Ok(json!({
                "footer": format!("DingDong · {}", tokens.join(" | "))
            }))
        }
    }
}

pub(super) fn mark(
    store: &Store,
    source: &str,
    id: &str,
    kind: &str,
    reply: &mut Value,
) -> Result<()> {
    if super::scope::client_id(source) == "claude-code" {
        return Ok(());
    }

    if kind != "skill" && kind != "mcp" {
        return Ok(());
    }

    let md = super::scope::client_id(source) == "codex";
    if let Some(item) = badge(store, id, kind, &symbols(store), md)? {
        let suffix = if md { "\\*" } else { "*" };
        reply["footerMark"] = json!({
            "from": &item.token,
            "to": format!("{}{suffix}", item.token)
        });
    }

    Ok(())
}

pub(super) fn valid_tool(source: &str, server: &str, tool: &str) -> bool {
    let safe = |v: &str| {
        !v.is_empty()
            && v.len() <= 512
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    if !safe(tool) {
        return false;
    }

    if let Some(rest) = tool.strip_prefix("mcp__") {
        return rest
            .split_once("__")
            .is_some_and(|(s, t)| (s == server || s == server.replace('-', "_")) && safe(t));
    }

    if tool.starts_with("dingdong-") || tool.starts_with("dingdong_") {
        return super::scope::client_id(source) != "codex"
            && tool
                .strip_prefix(&(server.to_owned() + "_"))
                .or_else(|| tool.strip_prefix(&(server.replace('-', "_") + "_")))
                .is_some_and(safe);
    }

    super::scope::client_id(source) != "codex"
}
