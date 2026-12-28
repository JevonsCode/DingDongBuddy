use super::Res;
use jsonc_parser::{
    ParseOptions,
    cst::{CstInputValue, CstRootNode},
};
use serde_json::Value;

pub(super) fn merge(raw: &str, key: &str, name: &str, want: &Value) -> Res<Option<String>> {
    let root = CstRootNode::parse(
        if raw.trim().is_empty() { "{}" } else { raw },
        &ParseOptions::default(),
    )
    .map_err(|_| "项目 JSON/JSONC 格式无效")?;
    let object = root.object_value_or_create().ok_or("项目配置必须为对象")?;
    unique(&object, key)?;
    let servers = object
        .object_value_or_create(key)
        .ok_or("MCP 配置项必须为对象")?;
    unique(&servers, name)?;
    if let Some(existing) = servers.get(name) {
        let node = existing.value().ok_or("服务配置不完整")?;
        let prior: Value =
            jsonc_parser::parse_to_serde_value(&node.to_string(), &ParseOptions::default())
                .map_err(|_| "服务配置无效")?;
        return if &prior == want {
            Ok(None)
        } else {
            Err("同名服务配置冲突".into())
        };
    }
    servers.append(name, as_input(want));
    Ok(Some(root.to_string()))
}

pub(crate) fn as_input(v: &Value) -> CstInputValue {
    match v {
        Value::Null => CstInputValue::Null,
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => CstInputValue::Number(n.to_string()),
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Array(items) => CstInputValue::Array(items.iter().map(as_input).collect()),
        Value::Object(map) => {
            CstInputValue::Object(map.iter().map(|(k, v)| (k.clone(), as_input(v))).collect())
        }
    }
}

pub(crate) fn unique(obj: &jsonc_parser::cst::CstObject, key: &str) -> Res<()> {
    if obj
        .properties()
        .into_iter()
        .filter(|p| p.decoded_name().as_deref() == Some(key))
        .take(2)
        .count()
        > 1
    {
        return Err("重复的键名".into());
    }
    Ok(())
}
