use super::*;

fn collect_pages(
    s: &Store,
    section: Section,
    f: &Filters,
    step: usize,
) -> Result<Vec<(Section, String)>> {
    let mut result = Vec::new();
    let mut anchor = None;
    loop {
        let page = s.page(section, f, anchor.as_ref(), step)?;
        assert!(page.rows.len() <= step);
        result.extend(page.rows.into_iter().map(|i| (i.section, i.id)));
        anchor = page.next;
        if anchor.is_none() {
            return Ok(result);
        }
    }
}

#[test]
fn keyset_ties_rich_filters_and_literal_search_match_independent_oracle() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut s = Store::open(d.path(), false)?;
    let tx = s.db.transaction()?;
    let docs = [
        "说明甲乙丙 完成 100%_ Ångström ABC",
        "ab甲乙 文件 \"交付\" 图🪟像",
        "记录 a_b ~ 片段 résumé",
        "快照 ABC\\new 内容",
        "只有后缀 _xyz",
    ];
    let mut records = Vec::new();
    for n in 0..163 {
        let id = format!("sample-{n:03}");
        let body = docs[n % docs.len()].to_owned();
        let source = if n % 3 == 0 { "设备甲" } else { "设备乙" };
        let kind = if n % 2 == 0 { "text" } else { "code" };
        let stamp = (n / 8) as i64;
        let pinned = n % 13 == 0;
        let copies = (n % 7 + 1) as u32;
        tx.execute(
            "INSERT INTO items VALUES('clip',?1,?2,'',?3,'[]',?4,?5,?6,1,?7)",
            params![id, kind, body, source, stamp, pinned, copies],
        )?;
        records.push((
            id,
            format!("\n{body}\n[]\n{source}\n").to_lowercase(),
            kind,
            source,
            stamp,
            pinned,
            copies,
        ));
    }
    refresh_search(&tx)?;
    tx.commit()?;
    let ro = Store::reader(d.path())?;
    for term in [
        "",
        "乙",
        "甲乙",
        "甲乙丙",
        "%_",
        "_",
        "ÅNGSTRÖM",
        "\"交付\"",
        "🪟",
        "a_b",
        "RÉSUMÉ",
        "ABC\\new",
        "不存在",
    ] {
        for (kind, source, by_count) in [
            ("", "", false),
            ("code", "设备乙", true),
            (":pinned", "", false),
        ] {
            let f = Filters {
                text: term.into(),
                category: kind.into(),
                source: source.into(),
                copies_first: by_count,
                ..Default::default()
            };
            let mut expected: Vec<_> = records
                .iter()
                .filter(|r| {
                    r.1.contains(&term.to_lowercase())
                        && (kind.is_empty() || r.2 == kind || (kind == ":pinned" && r.5))
                        && (source.is_empty() || r.3 == source)
                })
                .collect();
            expected.sort_by(|a, b| {
                b.5.cmp(&a.5)
                    .then_with(|| {
                        if by_count {
                            b.6.cmp(&a.6)
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
                    .then_with(|| b.4.cmp(&a.4))
                    .then_with(|| a.0.cmp(&b.0))
            });
            let want = expected
                .iter()
                .map(|r| (Section::Clipboard, r.0.clone()))
                .collect::<Vec<_>>();
            assert_eq!(
                collect_pages(&ro, Section::Clipboard, &f, 7)?,
                want,
                "term={term}, kind={kind}, source={source}"
            );
        }
    }
    let mut first = s
        .page(Section::Clipboard, &Filters::default(), None, 1)?
        .rows
        .remove(0);
    let old = first.id.clone();
    first.title = "更新后的罕见标题".into();
    first.body = "新正文".into();
    s.put(Section::Clipboard, &first)?;
    assert_eq!(ro.list(Section::Clipboard, "罕见", "", 2)?[0].id, old);
    s.remove(Section::Clipboard, &old)?;
    assert!(ro.list(Section::Clipboard, "罕见", "", 2)?.is_empty());
    Ok(())
}

#[test]
fn library_filter_counts_match_all_pages_and_follow_edits() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut s = Store::open(d.path(), false)?;
    let tx = s.db.transaction()?;
    tx.execute_batch(r#"
        INSERT INTO items VALUES('library','dingdong.builtin.sample','skill','','','["System"]','',0,0,1,1);
        INSERT INTO items VALUES('library','server','mcp','','','["MCP","Alpha"]','',0,0,1,1);
        INSERT INTO items VALUES('library','skill','skill','','','["Skills","Beta","Zed"]','',0,1,0,1);
        INSERT INTO item_meta(section,id,document) VALUES('library','skill','{"scope":{"agents":["sample"]}}');
        INSERT INTO items VALUES('library','old','knowledge','','','["Zed","Only legacy"]','',0,1,1,1);
        INSERT INTO items VALUES('clip','clip','text','','','["Zed"]','',0,1,1,1);
    "#)?;
    for i in 0..108 {
        tx.execute(r#"INSERT INTO items VALUES('library',?1,'prompt','示例 100%_','','["Prompts","Zed"," Zed ","中文%_"," "]','',1,0,?2,1)"#, params![format!("row-{i}"),i%2==0])?;
    }
    refresh_search(&tx)?;
    tx.commit()?;
    let reader = Store::reader(d.path())?;
    let info = reader.library_overview()?;
    assert_eq!(reader.configurable_count()?, 111);
    assert_eq!((info.total, info.enabled, info.pinned), (111, 56, 1));
    assert_eq!(
        info.groups,
        [
            ("Zed".into(), 109),
            ("中文%_".into(), 108),
            ("Beta".into(), 1),
            ("Alpha".into(), 1)
        ]
    );
    let count = |category: &str, text: &str| -> Result<i64> {
        Ok(collect_pages(
            &reader,
            Section::Library,
            &Filters {
                category: category.into(),
                text: text.into(),
                ..Default::default()
            },
            50,
        )?
        .len() as i64)
    };
    for (name, n) in info.groups {
        assert_eq!(count(&format!(":group:{name}"), "")?, n);
    }
    assert_eq!(count(":configurable-enabled", "")?, info.enabled);
    assert_eq!(count(":configurable-enabled", "示例 100%_")?, 54);
    assert_eq!(count(":configurable-pinned", "")?, info.pinned);
    let tx = s.db.transaction()?;
    tx.execute_batch(
        r#"UPDATE items SET enabled=1,groups='["Changed"]' WHERE id='skill';
        DELETE FROM items WHERE id='server';"#,
    )?;
    refresh_search(&tx)?;
    tx.commit()?;
    let updated = reader.library_overview()?;
    assert_eq!(
        updated.groups,
        [
            ("Zed".into(), 108),
            ("中文%_".into(), 108),
            ("Changed".into(), 1)
        ]
    );
    assert_eq!(count(":configurable-enabled", "")?, 56);
    assert_eq!(reader.configurable_count()?, 110);
    let page = reader.page(
        Section::Library,
        &Filters {
            category: ":configurable-enabled".into(),
            text: "Changed".into(),
            ..Default::default()
        },
        None,
        50,
    )?;
    assert_eq!(page.rows.len(), 1);
    for manager in [true, false] {
        let details = reader.resource_card_details(&page.rows, manager)?;
        assert!(details["skill"].scoped);
        assert_eq!(
            details["skill"].stats.as_ref().map(|s| s.scope),
            manager.then_some("限定范围")
        );
    }
    Ok(())
}

#[test]
fn selective_text_search_uses_rowids_without_reusing_probe_results() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    store.db.execute_batch(
        "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<300)
         INSERT INTO items(section,id,kind,title,body,groups,source,updated)
         SELECT 'clip',printf('%03d',n),'text','通用标题',
             CASE WHEN n IN (157,232) THEN '独特记号' ELSE '一般' END, '[]','fixture',n FROM seq",
    )?;
    refresh_search(&store.db)?;
    let reader = Store::reader(dir.path())?;
    for (query, rare) in [
        ("通用", false),
        ("独特", true),
        ("未出现过", true),
        ("独特记号", true),
    ] {
        let f = Filters {
            text: query.to_owned(),
            ..Default::default()
        };
        let (sql, binds) = reader.page_query(Section::Clipboard, &f, None, 1)?;
        let plan = reader
            .db
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
            .query_map(rusqlite::params_from_iter(binds), |r| r.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join("\n");
        if rare {
            assert!(
                plan.contains("SEARCH c USING INTEGER PRIMARY KEY"),
                "{plan}"
            );
        } else {
            assert!(plan.contains("cards_manual_order"), "{plan}");
        }
    }
    let f = Filters {
        text: "独特".into(),
        ..Default::default()
    };
    let (sql, binds) = reader.page_query(Section::Clipboard, &f, None, 1)?;
    store
        .db
        .execute("UPDATE items SET body='独特' WHERE id='300'", [])?;
    refresh_search(&store.db)?;
    let latest: String = reader
        .db
        .query_row(&sql, rusqlite::params_from_iter(binds), |r| r.get(0))?;
    assert_eq!(latest, "300");
    assert_eq!(
        collect_pages(&reader, Section::Clipboard, &f, 1)?,
        ["300", "232", "157"].map(|id| (Section::Clipboard, id.to_owned()))
    );
    Ok(())
}
#[test]
fn replacing_contentless_indexes_removes_short_and_long_tokens_before_and_after_reopen()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut store = Store::open(temp.path(), false)?;
    store.capture("旧字 old-long-needle", "text", "fixture")?;
    let tx = store.db.transaction()?;
    tx.execute(
        "UPDATE items SET title='标题', body='新词 fresh-needle' WHERE section='clip'",
        [],
    )?;
    refresh_search(&tx)?;
    tx.commit()?;
    for query in ["旧", "旧字", "old-long"] {
        assert!(
            store.list(Section::Clipboard, query, "", 3)?.is_empty(),
            "{query}"
        );
    }
    drop(store);
    let store = Store::open(temp.path(), false)?;
    for query in ["新", "新词", "fresh-needle"] {
        assert_eq!(
            store.list(Section::Clipboard, query, "", 3)?.len(),
            1,
            "{query}"
        );
    }
    Ok(())
}

#[test]
fn private_clipboards_stay_available_for_restoration_and_out_of_search_cards() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path(), false)?;
    let secret = "token: ONLY_FOR_TEST_交付凭据";
    db.capture_payload(&crate::clipboard::Payload::text(secret.into()), "测试来源")?;
    let page = db.page(Section::Clipboard, &Filters::default(), None, 10)?;
    let item = &page.rows[0];
    assert_eq!(item.kind, "sensitive");
    assert_eq!(item.title, "API 密钥或令牌");
    assert!(item.body.is_empty());
    assert_eq!(db.body(Section::Clipboard, &item.id)?, secret);
    db.assign_groups(item, &["示例组".into()])?;
    // Simulate a previous preview which had classified and indexed this text as an ordinary URL.
    db.db.execute(
        "UPDATE items SET kind='url',title=body WHERE section='archive'",
        [],
    )?;
    db.db.execute(
        "DELETE FROM settings WHERE key='search-clipboard-private-v1'",
        [],
    )?;
    refresh_search(&db.db)?;
    drop(db);
    let db = Store::open(dir.path(), false)?;
    for section in [Section::Clipboard, Section::Archive] {
        for query in ["交", "交付", "ONLY_FOR_TEST"] {
            let filter = Filters {
                text: query.into(),
                ..Default::default()
            };
            assert!(
                db.page(section, &filter, None, 10)?.rows.is_empty(),
                "{}",
                query
            );
        }
        let item = db
            .page(section, &Filters::default(), None, 10)?
            .rows
            .remove(0);
        assert_eq!(item.kind, "sensitive");
        assert!(item.body.is_empty());
        assert!(!item.title.contains("ONLY_FOR_TEST"));
        assert_eq!(db.body(section, &item.id)?, secret);
    }
    Ok(())
}

#[test]
fn mcp_list_and_search_keep_configuration_inside_the_editor() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let mut store = Store::open(profile.path(), false)?;
    let raw = r#"{"env":{"PRIVATE_HEADER":"甲乙不可外显"}}"#;
    let item = Item {
        section: Section::Library,
        id: "local-mcp".into(),
        kind: "mcp".into(),
        title: "开发工具".into(),
        body: raw.into(),
        groups: vec!["服务".into()],
        source: "本地".into(),
        updated: 1,
        enabled: true,
        pinned: false,
        copies: 1,
    };
    store.put(Section::Library, &item)?;
    // Simulate list data left by a profile built before MCP bodies were omitted.
    let tx = store.db.transaction()?;
    tx.execute(
        "DELETE FROM settings WHERE key='search-mcp-public-fields-v1'",
        [],
    )?;
    tx.execute(
        "UPDATE list_cards SET preview='旧正文' WHERE id='local-mcp'",
        [],
    )?;
    tx.commit()?;
    drop(store);
    let store = Store::open(profile.path(), false)?;
    for (term, count) in [
        ("", 1),
        ("开发", 1),
        ("服务", 1),
        ("甲", 0),
        ("甲乙", 0),
        ("不可外显", 0),
    ] {
        let page = store.page(
            Section::Library,
            &Filters {
                text: term.into(),
                ..Default::default()
            },
            None,
            50,
        )?;
        assert_eq!(page.rows.len(), count);
        assert!(page.rows.iter().all(|row| row.body.is_empty()));
    }
    assert_eq!(store.body(Section::Library, &item.id)?, raw);
    let mut updated = item.clone();
    updated.body = r#"{"command":"node","args":["agent"]}"#.into();
    store.put_if_body(Section::Library, &updated, Some(raw))?;
    assert!(
        store
            .put_if_body(Section::Library, &item, Some(raw))
            .is_err()
    );
    assert_eq!(store.body(Section::Library, &item.id)?, updated.body);
    Ok(())
}
#[test]
fn resource_cards_keep_credentials_in_the_explicit_editor() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut s = Store::open(d.path(), false)?;
    let tx = s.db.transaction()?;
    let config = r#"{"command":"synthetic-server","env":{"TOKEN":"test-secret"}}"#;
    tx.execute(
        "INSERT INTO items VALUES('library','service','mcp','MCP',?1,'[]','本地',1,0,1,1)",
        [config],
    )?;
    refresh_search(&tx)?;
    tx.commit()?;
    let item = s
        .page(Section::Library, &Filters::default(), None, 1)?
        .rows
        .remove(0);
    assert_eq!(item.summary(), "MCP 服务配置");
    assert_eq!(s.body(Section::Library, "service")?, config);
    Ok(())
}

#[test]
fn archived_and_older_unarchived_groups_survive_paging_and_resource_sort_is_stable() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut s = Store::open(d.path(), false)?;
    let tx = s.db.transaction()?;
    tx.execute_batch(r#"
        INSERT INTO items VALUES('clip','same','text','历史','内容','["设计"]','本地',42,0,1,1);
        INSERT INTO items VALUES('clip','original','text','原始','原始条目','["设计"]','本地',42,0,1,1);
        INSERT INTO items VALUES('archive','same','text','保存','快照','["设计"]','本地',42,0,1,1);
        INSERT INTO item_meta(section,id,origin) VALUES('archive','same','original');
        INSERT INTO items VALUES('library','r-b','skill','B','b','[]','本地',0,0,1,1);
        INSERT INTO items VALUES('library','r-a','prompt','A','a','[]','本地',100,1,1,1);
        INSERT INTO item_meta(section,id,document) VALUES('library','r-b','{"sortOrder":0}'),('library','r-a','{"sortOrder":1}');
    "#)?;
    refresh_search(&tx)?;
    tx.commit()?;
    let f = Filters {
        category: ":group:设计".into(),
        source: "本地".into(),
        ..Default::default()
    };
    let mut expected = vec![
        (Section::Archive, "same".into()),
        (Section::Clipboard, "same".into()),
    ];
    for copies_first in [true, false] {
        assert_eq!(
            collect_pages(
                &s,
                Section::Clipboard,
                &Filters {
                    copies_first,
                    ..f.clone()
                },
                1
            )?,
            expected
        );
    }
    assert_eq!(s.groups(Section::Clipboard)?, ["设计"]);
    expected = vec![
        (Section::Library, "r-b".into()),
        (Section::Library, "r-a".into()),
    ];
    assert_eq!(
        collect_pages(&s, Section::Library, &Filters::default(), 1)?,
        expected
    );
    Ok(())
}

#[test]
fn pending_cards_do_not_consume_page_slots_or_hide_archive_namesakes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    store.db.execute_batch(
        "INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES
        ('clip','a','text','a','public','[]','QA',5),
        ('clip','b','text','b','public','[]','QA',4),
        ('clip','c','text','c','public','[]','QA',3),
        ('clip','d','text','d','public','[]','QA',2),
        ('clip','e','text','e','public','[]','QA',1),
        ('archive','a','text','a','public','[\"Work\"]','QA',1);
        INSERT INTO item_meta(section,id,tags) VALUES ('clip','b','[\"insensitive\"]');",
    )?;
    refresh_search(&store.db)?;
    store.db.execute(
        "UPDATE items SET body='changed' WHERE section='clip' AND id IN ('a','c')",
        [],
    )?;
    let reader = Store::reader(dir.path())?;
    let (sql, binds) = reader.page_query(Section::Clipboard, &Filters::default(), None, 2)?;
    let plan = reader
        .db
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
        .query_map(rusqlite::params_from_iter(binds), |r| r.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .join("\n");
    assert!(plan.contains("cards_manual_order"), "{plan}");
    assert!(
        !plan.contains("TEMP B-TREE") && !plan.contains("SCAN raw") && !plan.contains("SCAN meta"),
        "{plan}"
    );
    for term in ["", "ub", "public"] {
        let filters = Filters {
            text: term.into(),
            ..Default::default()
        };
        for size in [1, 2] {
            assert_eq!(
                collect_pages(&reader, Section::Clipboard, &filters, size)?,
                ["b", "d", "e"].map(|id| (Section::Clipboard, id.to_owned()))
            );
        }
    }
    assert_eq!(
        reader.phone_item(Section::Archive, "a")?["content"],
        "public"
    );
    refresh_search(&store.db)?;
    assert_eq!(reader.list(Section::Clipboard, "changed", "", 5)?.len(), 2);
    Ok(())
}

#[test]
fn compact_scope_combines_kind_source_and_group_across_pages() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let store = Store::open(folder.path(), false)?;
    let tx = store.db.unchecked_transaction()?;
    for (id, section, kind, source, pinned) in [
        ("first", "clip", "url", "A", 1),
        ("second", "clip", "url", "A", 1),
        ("pin", "clip", "text", "A", 1),
        ("third", "clip", "url", "B", 1),
        ("fourth", "clip", "url", "A", 0),
        ("archive", "archive", "url", "Z", 1),
        ("archive2", "archive", "url", "A", 0),
    ] {
        tx.execute(
            "INSERT INTO items VALUES(?1,?2,?3,'Sample','Public sample','[\"Work\"]',?4,10,?5,1,2)",
            params![section, id, kind, source, pinned],
        )?;
    }
    refresh_search(&tx)?;
    tx.commit()?;
    let reader = Store::reader(folder.path())?;
    let mut f = Filters {
        category: ":pinned".into(),
        source: "A".into(),
        clip_kind: "url".into(),
        ..Default::default()
    };
    let ids = |f: &Filters| -> Result<Vec<String>> {
        Ok(collect_pages(&reader, Section::Clipboard, f, 1)?
            .into_iter()
            .map(|(_, id)| id)
            .collect())
    };
    assert_eq!(ids(&f)?, ["first", "second"]);
    f.category = ":archive".into();
    assert_eq!(ids(&f)?, ["archive2"]);
    f.category = ":group:Work".into();
    let mut all = ids(&f)?;
    all.sort();
    assert_eq!(all, ["archive2", "first", "fourth", "second"]);
    f.clip_kind = "text".into();
    assert_eq!(ids(&f)?, ["pin"]);
    assert_eq!(reader.history_sources(":archive")?, ["A", "Z"]);
    assert_eq!(reader.history_sources(":group:Work")?, ["A", "B", "Z"]);
    Ok(())
}
