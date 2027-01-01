use super::{Filters, Item, Section, Store, catalog};
use anyhow::Result;
#[test]
fn saved_editor_reloads_one_live_revision_without_copying_mcp_into_selection() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let store = Store::open(folder.path(), false)?;
    let load = |editor| super::ResourceManager::local_resource(&store, "saved", editor);
    store.db.execute(
        "INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies)
         VALUES('library','saved','mcp','One','{}','[]','fixture',1,0,1,0)",
        [],
    )?;
    let config = r#"{"command":"synthetic","args":["example"]}"#;
    store.db.execute(
        "UPDATE items SET title='Two',body=?1,updated=2,pinned=1,enabled=0 WHERE section='library' AND id='saved'",
        [config],
    )?;
    let (card, body) = load(true)?;
    assert_eq!(body, config);
    assert!(card.body.is_empty() && card.pinned && !card.enabled);
    assert_eq!((card.title.as_str(), card.updated), ("Two", 2));
    let (summary, body) = load(false)?;
    assert!(summary.body.is_empty() && body.is_empty());
    store.db.execute(
        "UPDATE items SET kind='sensitive' WHERE section='library' AND id='saved'",
        [],
    )?;
    assert!(matches!(
        load(true),
        Err(rusqlite::Error::QueryReturnedNoRows)
    ));
    Ok(())
}

#[test]
fn table_count_selection_and_export_match_every_page_and_exclude_private_mcp_text() -> Result<()> {
    let tempdir = tempfile::tempdir()?;
    let store = Store::open(tempdir.path(), false)?;
    let mut marked = Vec::new();
    for n in 0..135 {
        let kind = match n {
            0..=106 => "prompt",
            107..=119 => "skill",
            120..=129 => "mcp",
            130..=132 => "knowledge",
            _ => "clipboard",
        };
        let id = format!("fixture-{n:03}");
        let body = if kind == "mcp" {
            r#"{"headers":{"Authorization":"fixtureSecretValue"}}"#.to_owned()
        } else if n % 3 == 0 {
            format!("resource 资源管理器 {n}")
        } else {
            format!("plain {n}")
        };
        let item = Item {
            section: Section::Library,
            id: id.clone(),
            kind: kind.to_owned(),
            title: format!("Example {n}"),
            body,
            groups: vec![],
            source: "synthetic".into(),
            updated: i64::from(n),
            pinned: n % 7 == 0,
            enabled: true,
            copies: 0,
        };
        store.put(Section::Library, &item)?;
        if n % 2 == 0 {
            marked.push(id);
        }
    }
    store.db.execute("INSERT INTO resource_evidence(resource_id,client,project,event,ok,at,detail,count) VALUES('fixture-110','test','','loaded',0,0,'',1)", [])?;
    let issues = Filters {
        category: "skill".into(),
        issues_only: true,
        inspected_issue_ids: vec![
            "fixture-018".into(),
            "fixture-109".into(),
            "fixture-110".into(),
            "external-only".into(),
        ],
        ..Default::default()
    };
    let ids = catalog::visible_ids(&store.db, &issues)?;
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&"fixture-109".to_string()) && ids.contains(&"fixture-110".to_string()));
    assert_eq!(
        catalog::matched_summary(&store.db, &issues, &marked)?,
        (2, 1)
    );
    assert_eq!(
        store
            .page(Section::Library, &issues, None, 10)?
            .rows
            .into_iter()
            .map(|v| v.id)
            .collect::<Vec<_>>(),
        ids
    );
    for (category, query, expected) in [
        (":configurable", "", 130),
        ("prompt", "", 107),
        ("skill", "", 13),
        ("mcp", "", 10),
        (":configurable-pinned", "", 19),
        (":configurable", "resource", 40),
        (":configurable", "资", 40),
        (":configurable", "资源", 40),
        (":configurable", "资源管理", 40),
        (":configurable", "fixtureSecretValue", 0),
        ("mcp", "fixtureSecretValue", 0),
    ] {
        let filter = Filters {
            category: category.into(),
            text: query.into(),
            ..Default::default()
        };
        let ids = catalog::visible_ids(&store.db, &filter)?;
        let summary = catalog::matched_summary(&store.db, &filter, &marked)?;
        assert_eq!(
            catalog::matched_summary(&store.db, &filter, &[])?,
            (expected, 0)
        );
        let mut repeated = marked.clone();
        repeated.extend(marked.iter().cloned());
        assert_eq!(
            catalog::matched_summary(&store.db, &filter, &repeated)?,
            summary
        );
        assert_eq!(ids.len(), expected, "{category} {query}");
        assert_eq!(
            summary,
            (ids.len(), ids.iter().filter(|i| marked.contains(i)).count())
        );
        let mut page_ids = Vec::new();
        let mut after = None;
        loop {
            let page = store.page(Section::Library, &filter, after.as_ref(), 17)?;
            page_ids.extend(page.rows.into_iter().map(|item| item.id));
            match page.next {
                Some(cursor) => after = Some(cursor),
                None => break,
            }
        }
        assert_eq!(ids, page_ids);
    }
    Ok(())
}

#[test]
fn usage_and_scope_share_the_page_snapshot_and_preserve_legacy_counts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let reader = Store::reader(dir.path())?;
    let mut rows = vec![];
    for (id, kind) in [
        ("one", "prompt"),
        ("two", "skill"),
        ("three", "mcp"),
        ("four", "skill"),
        ("five", "prompt"),
    ] {
        let row = Item {
            section: Section::Library,
            id: id.into(),
            kind: kind.into(),
            title: id.into(),
            body: "qa".into(),
            groups: vec![],
            source: "synthetic".into(),
            updated: 1,
            pinned: id == "one",
            enabled: true,
            copies: 0,
        };
        store.put(Section::Library, &row)?;
        store.db.execute(
            "INSERT OR REPLACE INTO item_meta(section,id,document) VALUES('library',?1,?2)",
            (
                id,
                r#"{"usageCount":11,"candidateCount":13,"invocationCount":17}"#,
            ),
        )?;
        rows.push(row);
    }
    store.db.execute_batch("
        UPDATE resource_policy SET activation='manual' WHERE id='three';
        INSERT INTO resource_scope_labels VALUES('two','project','example');
        UPDATE resource_policy SET policy=json_set(policy,'$.groups',json_array('group')) WHERE id='four';
        DELETE FROM resource_policy WHERE id='five';
        INSERT INTO resource_evidence(resource_id,client,project,event,ok,at,detail,count) VALUES
            ('one','a','','offered',1,0,'',2),('one','b','','offered',1,0,'',3),
            ('two','a','','offered',1,0,'',4),('two','b','','loaded',1,0,'',7),
            ('two','a','','loaded',0,0,'',500),
            ('three','a','','invoked',1,0,'',5),('three','b','','invoked',0,0,'',999),
            ('three','b','','connected',1,0,'',1000);")?;
    assert!(
        reader
            .resource_card_details(&rows, false)?
            .values()
            .all(|card| card.stats.is_none())
    );
    let tx = reader.db.unchecked_transaction()?;
    let page = reader.page(Section::Library, &Filters::default(), None, 50)?;
    store.db.execute(
        "UPDATE resource_evidence SET count=count+9 WHERE resource_id='one' AND client='a'",
        [],
    )?;
    let cards = reader.resource_card_details(&page.rows, true)?;
    let stats = |id: &str| {
        let v = cards[id].stats.as_ref().unwrap();
        (v.scope, v.offered, v.loaded, v.invoked)
    };
    assert_eq!(stats("one"), ("始终", 16, 11, 17));
    assert_eq!(stats("two"), ("限定范围", 17, 18, 17));
    assert_eq!(stats("three"), ("手动", 13, 11, 22));
    assert_eq!(stats("four"), ("触发组", 13, 11, 17));
    assert!(cards["five"].stats.is_none());
    tx.commit()?;
    let next = reader.resource_card_details(&[rows[0].clone(), rows[0].clone()], true)?;
    assert_eq!(next.len(), 1);
    assert_eq!(next["one"].stats.as_ref().unwrap().offered, 25);
    Ok(())
}
