use super::*;
use crate::bridge::library_api::{delivery, document};
use crate::store::{Item, Section};
use tempfile::tempdir;

const BODY: &str = "---\nname: reviewer\ndescription: Review draft\n---\nSample";
fn fixture(store: &Store, id: &str, project: &Path, enabled: bool) -> Result<Item> {
    let doc = json!({"id":id,"title":id,"type":"skill","enabled":enabled,
        "content":BODY,"createdAt":"2026-12-31T00:00:00Z","updatedAt":"2026-12-31T00:00:00Z",
        "skillDeliveryByAgent":{"codex":"nativeProject"},"skillProjectPaths":[project],"strictProjectSkill":true});
    document::insert_resource(&store.db, &doc)?;
    let updated = store.db.query_row(
        "SELECT updated FROM items WHERE section='library' AND id=?1",
        [id],
        |r| r.get(0),
    )?;
    Ok(Item {
        section: Section::Library,
        id: id.to_owned(),
        kind: "skill".into(),
        title: id.into(),
        body: String::new(),
        groups: vec![],
        source: String::new(),
        updated,
        pinned: false,
        enabled,
        copies: 0,
    })
}

#[test]
fn list_switch_rechecks_user_intent_and_deploys_latest_state() -> Result<()> {
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let mut card = fixture(&s, "a", &project, false)?;
    let before = document::get(&s.db, "a")?.unwrap();
    let path = project.join(".agents/skills/reviewer/SKILL.md");
    toggle_skill(&s.dir, &card)?;
    assert_eq!(fs::read_to_string(&path)?, BODY);
    assert!(toggle_skill(&s.dir, &card).is_err());
    sync(&s, &before)?;
    assert_eq!(fs::read_to_string(&path)?, BODY);
    card.enabled = true;
    toggle_skill(&s.dir, &card)?;
    assert!(!path.exists());
    assert_eq!(document::get(&s.db, "a")?.unwrap(), before);
    assert!(!pending(&s.db, "a")?);
    Ok(())
}

#[test]
fn same_destination_rejected_even_before_first_receipt_and_across_simultaneous_switches()
-> Result<()> {
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let a = fixture(&s, "a", &project, true)?;
    let b = fixture(&s, "b", &project, false)?;
    assert_eq!(toggle_skill(&s.dir, &b).unwrap_err().to_string(), COLLISION);
    assert!(!project.join(".agents").exists());
    assert_eq!(document::get(&s.db, "b")?.unwrap()["enabled"], false);
    toggle_skill(&s.dir, &a)?;
    let mut a = a;
    a.enabled = false;
    let barrier = std::sync::Barrier::new(2);
    let dir = &s.dir;
    std::thread::scope(|scope| {
        let jobs = [&a, &b].map(|card| {
            let start = &barrier;
            scope.spawn(move || {
                start.wait();
                toggle_skill(dir, card)
            })
        });
        let results = jobs.map(|j| j.join().unwrap());
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "{results:?}"
        );
        assert_eq!(
            results
                .into_iter()
                .find_map(Result::err)
                .unwrap()
                .to_string(),
            COLLISION
        );
    });
    let count: i64 = s.db.query_row(
        "SELECT count(*) FROM api_skill_targets WHERE owned IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(count, 1);
    assert_eq!(
        fs::read_to_string(project.join(".agents/skills/reviewer/SKILL.md"))?,
        BODY
    );
    Ok(())
}

#[test]
fn native_target_change_on_conflict_keeps_group_and_prior_installation() -> Result<()> {
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    let p = temp.path().join("project");
    let other = temp.path().join("other");
    for dir in [&p, &other] {
        fs::create_dir(dir)?;
    }
    let a = fixture(&s, "a", &p, false)?;
    let b = fixture(&s, "b", &other, false)?;
    toggle_skill(&s.dir, &a)?;
    toggle_skill(&s.dir, &b)?;
    let before = document::get(&s.db, "b")?;
    let req = json!({"agentId":"codex","mode":"nativeProject","projectPaths":[p,other]});
    let (code, reply) = delivery::configure(&s, "b", &req)?;
    assert_eq!(code, 409);
    assert_eq!(reply["code"], "skill_destination_conflict");
    assert_eq!(document::get(&s.db, "b")?, before);
    assert!(resources::groups(&s.db)?.is_empty());
    for dir in [&p, &other] {
        assert_eq!(
            fs::read_to_string(dir.join(".agents/skills/reviewer/SKILL.md"))?,
            BODY
        );
    }
    Ok(())
}
#[test]
fn native_project_alias_keeps_the_owner_and_cannot_claim_a_peer_installation() -> Result<()> {
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    let project = temp.path().join("Test Project");
    fs::create_dir(&project)?;
    let alias = project.join(".");
    let a = fixture(&s, "a", &alias, false)?;
    let b = fixture(&s, "b", &project, false)?;
    toggle_skill(&s.dir, &a)?;
    let skill = project.join(".agents/skills/reviewer/SKILL.md");
    let before = fs::metadata(&skill)?.modified()?;
    let first = document::get(&s.db, "a")?.unwrap();
    let canonical = display_path(&project.canonicalize()?);
    assert_ne!(first["skillProjectPaths"][0], canonical);
    let mut proposed = document::get(&s.db, "b")?.unwrap();
    proposed["enabled"] = json!(true);
    proposed["skillProjectPaths"] = json!([canonical]);
    assert!(occupied(&s, &proposed)?);
    // A receipt must still protect the directory while a withdrawal is pending.
    s.db.execute(
        "UPDATE items SET enabled=0 WHERE section='library' AND id='a'",
        [],
    )?;
    assert!(occupied(&s, &proposed)?);
    s.db.execute(
        "UPDATE items SET enabled=1 WHERE section='library' AND id='a'",
        [],
    )?;
    let req = json!({"agentId":"codex","mode":"nativeProject","projectPaths":[project]});
    assert_eq!(delivery::configure(&s, "a", &req)?.0, 200);
    assert_eq!(fs::read_to_string(&skill)?, BODY);
    assert_eq!(fs::metadata(&skill)?.modified()?, before);
    assert!(!pending(&s.db, "a")?);
    assert_eq!(toggle_skill(&s.dir, &b).unwrap_err().to_string(), COLLISION);
    let mut enabled = a;
    enabled.enabled = true;
    enabled.updated = s.db.query_row(
        "SELECT updated FROM items WHERE section='library' AND id='a'",
        [],
        |r| r.get(0),
    )?;
    toggle_skill(&s.dir, &enabled)?;
    assert!(!skill.exists());
    Ok(())
}

#[test]
fn disabling_preexisting_failed_install_clears_only_its_own_attempt() -> Result<()> {
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    let p = temp.path().join("east");
    fs::create_dir(&p)?;
    let a = fixture(&s, "a", &p, false)?;
    toggle_skill(&s.dir, &a)?;
    let b = fixture(&s, "b", &p, true)?;
    let before = records(&s.db, "a")?;
    sync(&s, &document::get(&s.db, "b")?.unwrap())?;
    assert!(pending(&s.db, "b")?);
    assert_eq!(records(&s.db, "b")?.0[0]["status"], "ownershipConflict");
    fs::write(
        p.join(".agents/skills/reviewer/SKILL.md"),
        "original owner edited",
    )?;
    toggle_skill(&s.dir, &b)?;
    assert!(!pending(&s.db, "b")?);
    assert_eq!(records(&s.db, "b")?.0[0]["status"], "absent");
    assert_eq!(records(&s.db, "a")?, before);
    assert_eq!(
        fs::read_to_string(p.join(".agents/skills/reviewer/SKILL.md"))?,
        "original owner edited"
    );
    Ok(())
}

#[test]
fn edited_native_copy_blocks_deletion_and_restores_other_installations() -> Result<()> {
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    let paths = ["one", "two"].map(|id| temp.path().join(id));
    for (id, p) in ["a", "b"].into_iter().zip(paths.iter()) {
        fs::create_dir(p)?;
        toggle_skill(&s.dir, &fixture(&s, id, p, false)?)?;
    }
    let [one, two] = paths.map(|p| p.join(".agents/skills/reviewer/SKILL.md"));
    fs::write(&two, "local edit")?;
    let result = remove_after_withdrawal::<()>(&s, &["a", "b"], || panic!("should retain both"))?;
    assert!(result.is_none());
    assert_eq!(fs::read_to_string(&one)?, BODY);
    assert_eq!(fs::read_to_string(&two)?, "local edit");
    assert_eq!(super::super::crud::delete(&s, "b")?.0, 409);
    assert!(document::get(&s.db, "b")?.is_some());
    fs::write(&two, BODY)?;
    assert_eq!(super::super::crud::delete(&s, "b")?.0, 200);
    assert!(!two.exists());
    assert!(document::get(&s.db, "b")?.is_none());
    Ok(())
}
#[test]
fn editing_or_rebinding_a_trigger_group_cannot_displace_other_projects() -> Result<()> {
    use crate::bridge::library_api::triggers;
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    let a = temp.path().join("east");
    let b = temp.path().join("west");
    let mut groups = Vec::new();
    for (id, path) in [("a", &a), ("b", &b)] {
        fs::create_dir(path)?;
        fixture(&s, id, path, false)?;
        let request =
            json!({"agentId":"codex","mode":"nativeProject","enabled":true,"projectPaths":[path]});
        let (code, r) = delivery::configure(&s, id, &request)?;
        assert_eq!(code, 200);
        groups.push(
            r["item"]["triggerGroupIds"][0]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let original = document::get(&s.db, "b")?;
    let all = resources::groups(&s.db)?;
    let edit = json!({"rules":[{"field":"projectPath","operator":"equals","value":a}]});
    let bind = json!({"triggerGroupIds":[groups[0]],"strictProjectSkill":true});
    for (code, reply) in [
        triggers::route(&s, "PATCH", Some(&groups[1]), false, &edit)?,
        triggers::bind(&s, "b", &bind)?,
    ] {
        assert_eq!(code, 409);
        assert_eq!(reply["code"], "skill_destination_conflict");
    }
    assert_eq!(document::get(&s.db, "b")?, original);
    assert_eq!(
        serde_json::to_value(resources::groups(&s.db)?)?,
        serde_json::to_value(all)?
    );
    assert!(!pending(&s.db, "b")?);
    for p in [a, b] {
        assert_eq!(
            fs::read_to_string(p.join(".agents/skills/reviewer/SKILL.md"))?,
            BODY
        );
    }
    Ok(())
}
#[test]
fn missing_description_uses_title_for_unclaimed_native_destination() -> Result<()> {
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let peer = fixture(&s, "peer", &project, true)?;
    let mut doc = document::get(&s.db, &peer.id)?.unwrap();
    doc["title"] = json!("Reviewer");
    doc["content"] = json!("---\nname: other\n---\nNo description");
    document::replace_resource(&s.db, &doc)?;
    let b = fixture(&s, "b", &project, false)?;
    assert_eq!(toggle_skill(&s.dir, &b).unwrap_err().to_string(), COLLISION);
    assert!(!project.join(".agents").exists());
    Ok(())
}

#[test]
fn one_recovery_error_does_not_cancel_later_restorations() -> Result<()> {
    let temp = tempdir()?;
    let s = Store::open(&temp.path().join("profile"), false)?;
    for id in ["a", "b"] {
        let p = temp.path().join(id);
        fs::create_dir(&p)?;
        toggle_skill(&s.dir, &fixture(&s, id, &p, false)?)?;
    }
    let failure=remove_after_withdrawal::<()>(&s,&["a","b"],||{
        s.db.execute_batch("CREATE TEMP TRIGGER fail_a BEFORE INSERT ON api_skill_targets WHEN new.resource_id='a' BEGIN SELECT RAISE(ABORT,'first restore failed'); END;")?;
        anyhow::bail!("original delete failure")
    }).unwrap_err();
    assert_eq!(failure.to_string(), "original delete failure");
    assert!(!temp.path().join("a/.agents/skills/reviewer").exists());
    assert_eq!(
        fs::read_to_string(temp.path().join("b/.agents/skills/reviewer/SKILL.md"))?,
        BODY
    );
    Ok(())
}
