use super::send;
use anyhow::{Context, Result};
use serde_json::json;
use std::{fs, path::Path};

#[test]
fn library_import_export_and_duplicates() -> Result<()> {
    let dir = tempfile::tempdir().context("tempdir")?;
    let (tx, _rx) = async_channel::unbounded();
    let host =
        crate::bridge::transport::Service::start(dir.path(), 0, tx).context("start service")?;
    let port = host.port();

    let mut import_body = json!({
        "schemaVersion": 2,
        "items": [
            {
                "id": "prompt-alpha",
                "type": "prompt",
                "title": "Alpha prompt",
                "content": "Synthetic instruction alpha.",
                "group": "qa",
                "tags": ["test", "alpha"]
            },
            {
                "id": "prompt-beta",
                "type": "prompt",
                "title": "Beta prompt",
                "content": "Synthetic instruction beta.",
                "group": "qa",
                "tags": ["test", "beta"]
            }
        ]
    });
    for item in import_body["items"].as_array_mut().unwrap() {
        item["createdAt"] = json!("2026-11-01T12:00:00Z");
        item["updatedAt"] = item["createdAt"].clone();
    }
    let (status, body) =
        send(port, "POST", "/library/import", Some(&import_body)).context("import prompts")?;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["importedCount"], 2);

    let raw =
        r#"{"mcpServers":{"authored":{"command":"fixture","args":["SYNTHETIC_EXPORT_VALUE"]}}}"#;
    let (c, marker) = send(
        port,
        "POST",
        "/library",
        Some(&json!({"type":"mcp","title":"Fixture adapter","content":raw})),
    )?;
    assert_eq!(c, 201, "{marker}");
    let mid = marker["item"]["id"].as_str().context("MCP id")?;
    let (c, res) = send(port, "GET", "/library/export", None)?;
    assert_eq!(c, 200, "{res}");
    assert_eq!(res["counts"]["returned"], 3);
    assert_eq!(res["privacy"]["clipboardIncluded"], false);
    assert_eq!(
        res["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == mid)
            .unwrap()["content"],
        raw
    );
    let (c, dups) = send(port, "POST", "/library/import", Some(&import_body))?;
    assert_eq!(c, 200, "{dups}");
    assert_eq!(dups["skippedCount"], 2);
    assert_eq!(dups["duplicateIds"], json!(["prompt-alpha", "prompt-beta"]));
    import_body["items"][0]["content"] = json!("different contents");
    let (_, conflict) = send(port, "POST", "/library/import", Some(&import_body))?;
    assert_eq!(conflict["conflictIds"], json!(["prompt-alpha"]));
    let online = "https://example.invalid/qa-artifact";
    let (c, item) = send(
        port,
        "POST",
        "/library",
        Some(&json!({"type":"prompt","title":"Online","updateURL":online,"content":"inline copy"})),
    )?;
    assert_eq!(c, 201, "{item}");
    let query = format!(
        "/library/export?ids={}",
        item["item"]["id"].as_str().unwrap()
    );
    let (c, r) = send(port, "GET", &query, None)?;
    assert_eq!(c, 200, "{r}");
    assert_eq!(r["items"][0]["contentURL"], online);
    assert!(r["items"][0].get("content").is_none());
    let folder = tempfile::tempdir()?;
    fs::write(folder.path().join("QA.md"), "one synthetic prompt")?;
    fs::write(folder.path().join(".hidden.md"), "hidden")?;
    let (c, scan) = send(
        port,
        "POST",
        "/library/import",
        Some(&json!({"type":"prompt","path":folder.path()})),
    )?;
    assert_eq!(c, 200, "{scan}");
    assert_eq!(scan["importedCount"], 1);
    assert_eq!(scan["items"][0]["content"], "one synthetic prompt");
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("root", folder.path().to_str().unwrap())
        .finish();
    let (c, index) = send(port, "GET", &format!("/knowledge/index?{query}"), None)?;
    assert_eq!(c, 200, "{index}");
    assert_eq!(index["scannedCount"], 1);
    assert_eq!(index["files"][0]["summary"], "one synthetic prompt");
    Ok(())
}
const SKILL: &str =
    "---\nname: qa-package\ndescription: Authored local validation.\n---\nSynthetic body.";
fn make_skill(root: &Path) -> Result<()> {
    fs::write(root.join("SKILL.md"), SKILL)?;
    fs::create_dir(root.join("assets"))?;
    fs::write(root.join("assets/sample.bin"), [0, 1, 2, 255])?;
    Ok(())
}
#[test]
fn skills_install_reinstall_and_conflict() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let package = tempfile::tempdir()?;
    make_skill(package.path())?;
    let (tx, _rx) = async_channel::unbounded();
    let host = crate::bridge::transport::Service::start(profile.path(), 0, tx)?;
    let port = host.port();
    let payload = json!({"source":package.path(),"tags":["primary"]});
    let (c, first) = send(port, "POST", "/library/skills/install", Some(&payload))?;
    if c != 201 {
        let diag = tempfile::tempdir()?;
        let store = crate::store::Store::open(diag.path(), false)?;
        let direct = super::super::install::install(&store, &payload);
        panic!("HTTP {c}: {first}; isolated source path diagnostic: {direct:#?}");
    }
    assert_eq!(first["status"], "created");
    assert_eq!(first["item"]["enabled"], false);
    let id = first["item"]["id"].as_str().unwrap();
    let (c, again) = send(port, "POST", "/library/skills/install", Some(&payload))?;
    assert_eq!(c, 200, "{again}");
    assert_eq!(again["status"], "unchanged");
    fs::write(package.path().join("assets/sample.bin"), [0, 1, 3, 255])?;
    let (c, updated) = send(port, "POST", "/library/skills/install", Some(&payload))?;
    assert_eq!(c, 200, "{updated}");
    assert_eq!(updated["status"], "updated");
    assert_ne!(
        first["item"]["skillPackageDigest"],
        updated["item"]["skillPackageDigest"]
    );
    assert_eq!(updated["item"]["id"], id);
    let sibling = tempfile::tempdir()?;
    make_skill(sibling.path())?;
    let (c, conflict) = send(
        port,
        "POST",
        "/library/skills/install",
        Some(&json!({"source":sibling.path()})),
    )?;
    assert_eq!(c, 409, "{conflict}");
    assert_eq!(conflict["code"], "skill_name_conflict");
    let (c, s) = send(
        port,
        "GET",
        &format!("/library/skills/{id}/deployments"),
        None,
    )?;
    assert_eq!(c, 200, "{s}");
    assert_eq!(s["deployments"], json!([]));
    assert_eq!(s["operations"], json!([]));
    assert_eq!(
        send(
            port,
            "PUT",
            &format!("/library/skills/{id}/delivery"),
            Some(&json!({"agentId":"codex","mode":"unknown"}))
        )?
        .0,
        400
    );
    Ok(())
}
#[cfg(windows)]
#[test]
fn native_project_skill_ownership() -> Result<()> {
    let key = "DINGDONG_QA_NATIVE_SKILL";
    if std::env::var_os(key).is_none() {
        let sandbox = tempfile::tempdir()?;
        let mut child = std::process::Command::new(std::env::current_exe()?);
        child
            .args([
                "--exact",
                "bridge::library_api::tests::delivery::native_project_skill_ownership",
                "--nocapture",
            ])
            .env(key, sandbox.path());
        for k in [
            "USERPROFILE",
            "HOME",
            "CODEX_HOME",
            "APPDATA",
            "LOCALAPPDATA",
            "CLAUDE_CONFIG_DIR",
        ] {
            child.env(k, sandbox.path());
        }
        let out = child.output()?;
        assert!(
            out.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return Ok(());
    }
    let sandbox = std::path::PathBuf::from(std::env::var_os(key).unwrap());
    assert!(sandbox.is_absolute() && sandbox.starts_with(std::env::temp_dir()));
    for k in [
        "USERPROFILE",
        "HOME",
        "CODEX_HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "CLAUDE_CONFIG_DIR",
    ] {
        assert_eq!(std::env::var_os(k).as_deref(), Some(sandbox.as_os_str()));
    }
    let p = sandbox.join("profile");
    let project = sandbox.join("project");
    let other = sandbox.join("other");
    let pack = sandbox.join("package");
    for d in [&p, &project, &other, &pack] {
        fs::create_dir(d)?
    }
    make_skill(&pack)?;
    let (tx, _rx) = async_channel::unbounded();
    let host = crate::bridge::transport::Service::start(&p, 0, tx)?;
    let port = host.port();
    let (c, ins) = send(
        port,
        "POST",
        "/library/skills/install",
        Some(&json!({"source":pack})),
    )?;
    assert_eq!(c, 201, "{ins}");
    let id = ins["item"]["id"].as_str().unwrap();
    let set = format!("/library/skills/{id}/delivery");
    let list = format!("/library/skills/{id}/deployments");
    let sync = format!("/library/skills/{id}/reconcile");
    let native =
        json!({"agentId":"codex","mode":"nativeProject","enabled":true,"projectPaths":[project]});
    let dynamic = json!({"agentId":"codex","mode":"dynamic","enabled":true});
    let (c, configured) = send(port, "PUT", &set, Some(&native))?;
    assert_eq!(c, 200, "{configured}");
    assert_eq!(configured["discovery"], "automaticNativeScan");
    assert_eq!(
        configured["item"]["triggerGroupIds"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (_, r) = send(port, "GET", &list, None)?;
    let obs = &r["deployments"][0];
    assert_eq!(obs["status"], "present", "{r}");
    assert_eq!(r["operations"], json!([]));
    let target = project.join(".agents/skills/qa-package");
    assert_eq!(
        fs::read(target.join("assets/sample.bin"))?,
        vec![0, 1, 2, 255]
    );
    assert!(!other.join(".agents").exists());
    let (c, wrong) = send(
        port,
        "PUT",
        &set,
        Some(&json!({"agentId":"claude-code","mode":"nativeUser"})),
    )?;
    assert_eq!(c, 409, "{wrong}");
    assert_eq!(wrong["code"], "skill_native_scope_conflict");
    let (c, wrong) = send(
        port,
        "PUT",
        &set,
        Some(&json!({"agentId":"claude-code","mode":"nativeProject","projectPaths":[other]})),
    )?;
    assert_eq!(c, 409, "{wrong}");
    assert_eq!(wrong["code"], "skill_project_scope_conflict");
    let (c, _) = send(port, "PUT", &set, Some(&dynamic))?;
    assert_eq!(c, 200);
    let (_, r) = send(port, "GET", &list, None)?;
    assert_eq!(r["deployments"][0]["status"], "absent", "{r}");
    assert!(!target.exists());
    let (c, _) = send(port, "PUT", &set, Some(&native))?;
    assert_eq!(c, 200);
    let (_, r) = send(port, "POST", &sync, Some(&json!({})))?;
    assert_eq!(r["deployments"][0]["status"], "present", "{r}");
    fs::write(target.join("assets/sample.bin"), b"user authored edit")?;
    let (c, _) = send(port, "PUT", &set, Some(&dynamic))?;
    assert_eq!(c, 200);
    let (_, r) = send(port, "GET", &list, None)?;
    assert_eq!(r["deployments"][0]["status"], "ownershipConflict", "{r}");
    assert_eq!(r["operations"][0]["desiredState"], "absent");
    assert_eq!(
        fs::read(target.join("assets/sample.bin"))?,
        b"user authored edit"
    );
    assert!(!other.join(".agents").exists());
    let qs = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("id", id)
        .append_pair("source", "codex")
        .append_pair("projectPath", project.to_str().unwrap())
        .finish();
    let load = format!("/agent/skills/load?{qs}");
    assert_eq!(send(port, "GET", &load, None)?.0, 404);
    fs::write(target.join("assets/sample.bin"), [0, 1, 2, 255])?;
    let (_, verified) = send(port, "POST", &sync, Some(&json!({})))?;
    assert_eq!(verified["deployments"][0]["status"], "absent", "{verified}");
    let (code, loaded) = send(port, "GET", &load, None)?;
    assert_eq!(code, 200, "{loaded}");
    assert!(!target.exists());
    let (c, res) = send(
        port,
        "PUT",
        &set,
        Some(&json!({"agentId":"codex","mode":"nativeUser","enabled":true})),
    )?;
    assert_eq!(c, 200, "{res}");
    let (_, r) = send(port, "GET", &list, None)?;
    assert!(
        r["deployments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["workspace"] == "user" && row["status"] == "present"),
        "{r}"
    );
    assert_eq!(
        fs::read(sandbox.join(".agents/skills/qa-package/assets/sample.bin"))?,
        [0, 1, 2, 255]
    );
    Ok(())
}
