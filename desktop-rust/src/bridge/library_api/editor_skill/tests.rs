use super::{
    super::{document, install},
    Intent,
};
use crate::store::Store;
use anyhow::{Context, Result};
use serde_json::json;
use std::fs;
#[test]
fn editor_installs_all_files_and_retains_scope_on_update() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let source = tempfile::tempdir()?;
    let store = Store::open(profile.path(), false)?;
    let body = "---\nname: qa-editor-skill\ndescription: when exercising the editor\n---\nSynthetic original";
    fs::write(source.path().join("SKILL.md"), body)?;
    fs::create_dir(source.path().join("references"))?;
    fs::write(
        source.path().join("references/sample.txt"),
        "original fixture",
    )?;
    store.db.execute(
        "INSERT INTO trigger_groups(id,name,rules) VALUES('g','Exact fixture','[]')",
        [],
    )?;
    let setup = Intent::Create {
        fields: json!({"enabled":true,"pinned":true,"hideInAgentConversation":true,"agentSessionName":"QA","note":"local note","triggerGroupIds":["g"],"title":"untrusted override","type":"mcp"}),
    };
    let input = json!({"source":source.path()});
    let (status, first) = install::install_inner(&store, &input, Some(&setup))?;
    assert_eq!(status, 201, "{first}");
    let entry = &first["item"];
    let id = entry["id"].as_str().context("resource ID")?;
    let stored = document::get(&store.db, id)?.context("saved resource")?;
    assert_eq!(stored["type"], "skill");
    assert_eq!(stored["title"], "qa-editor-skill");
    assert_eq!(stored["enabled"], true);
    assert_eq!(stored["pinned"], true);
    for key in [
        "note",
        "triggerGroupIds",
        "agentSessionName",
        "hideInAgentConversation",
    ] {
        assert_eq!(stored[key], entry[key]);
    }
    let old_digest = entry["skillPackageDigest"]
        .as_str()
        .context("digest")?
        .to_owned();
    let manifest = crate::skill_store::active_manifest(&store, id)?.context("manifest")?;
    assert!(manifest.files.contains_key("references/sample.txt"));
    assert!(install::install_inner(&store, &input, Some(&setup)).is_err());
    assert_eq!(
        store.db.query_row(
            "SELECT count(*) FROM items WHERE section='library' AND kind='skill'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    let submit = json!({"source":source.path(),"resourceId":id});
    let update = Intent::Refresh {
        id: id.into(),
        body: stored["content"].as_str().unwrap().into(),
        source: stored["updateURL"].as_str().unwrap().into(),
    };
    let newer = body.replace("Synthetic original", "Updated fixture");
    fs::write(source.path().join("SKILL.md"), &newer)?;
    fs::write(
        source.path().join("references/sample.txt"),
        "changed accessory",
    )?;
    let (code, changed) = install::install_inner(&store, &submit, Some(&update))?;
    assert_eq!(code, 200);
    assert_eq!(changed["item"]["content"], newer);
    assert_ne!(changed["item"]["skillPackageDigest"], old_digest);
    for key in [
        "enabled",
        "pinned",
        "note",
        "triggerGroupIds",
        "agentSessionName",
        "hideInAgentConversation",
    ] {
        assert_eq!(changed["item"][key], entry[key], "{key}");
    }
    assert!(install::install_inner(&store, &submit, Some(&update)).is_err());
    assert_eq!(document::get(&store.db, id)?.unwrap()["content"], newer);
    let different = tempfile::tempdir()?;
    fs::write(
        different.path().join("SKILL.md"),
        body.replace("qa-editor-skill", "another-fixture"),
    )?;
    let bad = Intent::Create {
        fields: json!({"triggerGroupIds":["removed"]}),
    };
    assert!(
        install::install_inner(&store, &json!({"source":different.path()}), Some(&bad)).is_err()
    );
    assert_eq!(
        store.db.query_row(
            "SELECT count(*) FROM items WHERE section='library' AND kind='skill'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    Ok(())
}
