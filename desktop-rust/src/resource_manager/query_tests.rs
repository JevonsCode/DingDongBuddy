use super::{Filters, Item, Section, Store, catalog};
use anyhow::Result;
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
