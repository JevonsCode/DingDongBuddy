use super::fetch;
use crate::{bridge::library_api::editor_groups, store::Store};
use anyhow::{Context, Result};
use serde_json::{Value, json};

#[test]
fn rule_search_exact_filter_and_stale_edits() -> Result<()> {
    let db = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let store = Store::open(db.path(), false)?;
    let payload = json!({"name":"QA team","rules":[{"field":"source","operator":"contains","value":"Agent Test"},{"field":"repositoryUrl","operator":"equals","value":"https://example.invalid/tool"}]});
    let first = editor_groups(&store, "POST", None, &payload, None)?;
    let group = &first["group"];
    let id = group["id"].as_str().context("ID")?;
    let revision = group["updatedAt"].as_str().context("revision")?;
    let exact = editor_groups(
        &store,
        "POST",
        None,
        &json!({"name":"Exact QA","rules":[{"field":"projectPath","operator":"equals","value":project.path()}]}),
        None,
    )?;
    let list = fetch(&store, false)?;
    assert_eq!(list.len(), 2);
    assert!(
        list.iter()
            .any(|g| g.lookup.contains("agent test") && g.lookup.contains("example.invalid"))
    );
    let strict = fetch(&store, true)?;
    assert_eq!(strict.len(), 1);
    assert_eq!(strict[0].id, exact["group"]["id"]);
    let changed = editor_groups(
        &store,
        "PATCH",
        Some(id),
        &json!({"name":"Renamed"}),
        Some(revision),
    )?;
    assert_eq!(changed["group"]["rules"], payload["rules"]);
    let latest = changed["group"]["updatedAt"]
        .as_str()
        .context("latest revision")?;
    assert!(editor_groups(&store, "DELETE", Some(id), &Value::Null, Some(revision)).is_err());
    assert!(
        fetch(&store, false)?
            .iter()
            .any(|g| g.id == id && g.name == "Renamed")
    );
    editor_groups(&store, "DELETE", Some(id), &Value::Null, Some(latest))?;
    assert!(fetch(&store, false)?.iter().all(|g| g.id != id));
    Ok(())
}
