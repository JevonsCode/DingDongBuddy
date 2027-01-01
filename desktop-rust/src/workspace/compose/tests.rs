use super::*;

#[test]
fn stale_card_cannot_select_replaced_body_even_when_timestamp_matches() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let item = card("a", "text", "Displayed");
    store.put(item.section, &item)?;
    let rows = store
        .page(Section::Clipboard, &Default::default(), None, 50)?
        .rows;
    store.put(item.section, &card("a", "text", "Changed"))?;
    let mut draft = Composer::default();
    assert_eq!(draft.toggle(&store, &rows[0]), Err(CHANGED));
    assert!(draft.is_empty());
    Ok(())
}

#[test]
fn disabled_clipboard_or_bad_tags_do_not_authorize_a_pending_copy() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut draft = Composer::default();
    for id in ["first", "second"] {
        let item = card(id, "text", id);
        store.put(item.section, &item)?;
        draft.toggle(&store, &item).unwrap();
    }
    draft.preview().unwrap();
    store.db.execute(
        "INSERT INTO item_meta(section,id,tags) VALUES('clip','first','{}')",
        [],
    )?;
    assert!(draft.copy_to(&store, |_| panic!("invalid tags")).is_err());
    assert!(!draft.reviewing());
    assert_eq!(draft.joined().unwrap(), "second");
    draft.preview().unwrap();
    crate::clipboard_mode::Modules {
        clipboard: false,
        ..Default::default()
    }
    .save(&store)?;
    assert!(draft.copy_to(&store, |_| panic!("clipboard off")).is_err());
    assert!(!draft.reviewing());
    assert!(draft.is_empty());
    assert!(
        draft
            .toggle(&store, &card("second", "text", "second"))
            .is_err()
    );
    Ok(())
}

#[test]
#[ignore = "synthetic composition read and write benchmark"]
fn bench_draft_verification() -> anyhow::Result<()> {
    use std::time::Instant;
    for len in [64usize, 16384] {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let mut draft = Composer::default();
        for i in 0..MAX_PARTS {
            let item = card(
                &i.to_string(),
                "text",
                &format!("{i} {}", "sample ".repeat(len / 7)),
            );
            store.put(item.section, &item)?;
        }
        for row in store
            .page(Section::Clipboard, &Default::default(), None, MAX_PARTS)?
            .rows
        {
            draft.toggle(&store, &row).unwrap();
        }
        let expected = draft.joined().unwrap();
        draft.preview().unwrap();
        let mut times = vec![];
        let mut copy = vec![];
        for _ in 0..31 {
            let start = Instant::now();
            draft.verify(&store).unwrap();
            times.push(start.elapsed().as_micros());
            let start = Instant::now();
            assert_eq!(
                draft.copy_to(&store, |s| {
                    assert_eq!(s, expected);
                    Ok(())
                })?,
                MAX_PARTS
            );
            copy.push(start.elapsed().as_micros());
        }
        times.sort_unstable();
        copy.sort_unstable();
        println!(
            "DRAFT bytes={} parts={} verify_us p50={} p95={} reviewed_copy_us p50={} p95={}",
            expected.len(),
            MAX_PARTS,
            times[15],
            times[29],
            copy[15],
            copy[29]
        );
    }
    Ok(())
}

fn card(id: &str, kind: &str, body: &str) -> Item {
    Item {
        section: Section::Clipboard,
        id: id.into(),
        kind: kind.into(),
        title: "片段".into(),
        body: body.into(),
        groups: vec![],
        source: "test".into(),
        updated: 42,
        pinned: false,
        enabled: true,
        copies: 1,
    }
}

#[test]
fn ordering_is_by_selection_across_sections_and_preview_preserves_whitespace() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let code = card("shared", "code", "    x();\n");
    let mut url = card("shared", "url", "https://example.org");
    url.section = Section::Archive;
    store.put(code.section, &code)?;
    store.put(url.section, &url)?;
    let code = store
        .page(Section::Clipboard, &Default::default(), None, 1)?
        .rows
        .remove(0);
    let mut draft = Composer::default();
    assert!(draft.joined().is_err());
    draft.toggle(&store, &url).unwrap();
    draft.toggle(&store, &code).unwrap();
    assert_eq!(draft.joined().unwrap(), "https://example.org\n    x();\n");
    draft.edit(1, Edit::Up).unwrap();
    assert_eq!(
        draft.preview.as_ref().unwrap().text.as_ref(),
        "    x();\n\nhttps://example.org"
    );
    draft.separator = Separator::Numbered;
    draft.edit(0, Edit::Down).unwrap();
    assert_eq!(
        draft.joined().unwrap(),
        "1. https://example.org\n2.     x();\n"
    );
    draft.separator = Separator::Paragraph;
    assert_eq!(draft.joined().unwrap(), "https://example.org\n\n    x();\n");
    draft.separator = Separator::Space;
    assert_eq!(draft.joined().unwrap(), "https://example.org     x();\n");
    draft.toggle(&store, &url).unwrap();
    assert_eq!(draft.position(&url), None);
    assert_eq!(draft.position(&code), Some(0));
    draft.edit(0, Edit::Remove).unwrap();
    assert!(draft.parts.is_empty());
    assert!(!draft.reviewing());
    Ok(())
}

#[test]
fn draft_checks_actual_sources_and_drops_changed_deleted_or_reclassified_parts()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut draft = Composer::default();
    for id in ["delete", "edit", "hide", "keep"] {
        let item = card(id, "text", id);
        store.put(item.section, &item)?;
        draft.toggle(&store, &item).unwrap();
    }
    draft.preview().unwrap();
    store.remove(Section::Clipboard, "delete")?;
    store.put(Section::Clipboard, &card("edit", "text", "changed"))?;
    store.put(Section::Clipboard, &card("hide", "sensitive", "hide"))?;
    assert_eq!(draft.verify(&store), Err(CHANGED));
    assert!(!draft.reviewing());
    assert_eq!(draft.joined().unwrap(), "keep");
    assert!(draft.verify(&store).is_ok());
    Ok(())
}

#[test]
fn private_binary_empty_and_composed_secrets_are_never_offered() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut draft = Composer::default();
    for kind in ["sensitive", "image", "file", "mcp", "unknown"] {
        let item = card(kind, kind, "example");
        store.put(item.section, &item)?;
        assert!(draft.toggle(&store, &item).is_err());
        assert!(draft.toggle(&store, &card(kind, "text", "stale")).is_err());
    }
    for body in ["     ", "has\0nul", "password=not_a_real_password"] {
        let item = card("body", "text", body);
        store.put(item.section, &item)?;
        assert!(draft.toggle(&store, &item).is_err());
    }
    assert!(draft.parts.is_empty());
    for body in ["pass", "word=not_a_real_password"] {
        let item = card(body, "text", body);
        store.put(item.section, &item)?;
        draft.toggle(&store, &item).unwrap();
    }
    draft.preview().unwrap();
    assert_eq!(draft.set_separator(Separator::None), Err(UNSUPPORTED));
    assert!(draft.reviewing());
    assert_eq!(draft.joined().unwrap(), "pass\nword=not_a_real_password");
    draft.separator = Separator::None;
    assert_eq!(draft.joined(), Err(UNSUPPORTED));
    assert_eq!(draft.preview(), Err(UNSUPPORTED));
    assert!(!draft.reviewing());
    Ok(())
}

#[test]
fn preview_budget_does_not_truncate_the_text_being_copied() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let body = format!("{}END", "👩‍💻".repeat(PREVIEW_CHARS));
    let item = card("large", "text", &body);
    store.put(item.section, &item)?;
    let item = store
        .page(Section::Clipboard, &Default::default(), None, 1)?
        .rows
        .remove(0);
    assert!(item.body.len() < body.len());
    let mut draft = Composer::default();
    draft.toggle(&store, &item).unwrap();
    draft.preview().unwrap();
    let displayed = draft.preview.as_ref().unwrap();
    assert_eq!(displayed.starts.len(), 2);
    assert_eq!(displayed.characters, PREVIEW_CHARS + 3);
    assert!(displayed.text.ends_with("👩‍💻"));
    draft.turn_page(1);
    assert_eq!(draft.preview.as_ref().unwrap().text.as_ref(), "END");
    draft.turn_page(2);
    assert_eq!(draft.preview.as_ref().unwrap().page, 1);
    assert_eq!(draft.joined().unwrap(), body);
    draft.copy_to(&store, |s| {
        assert_eq!(s, body);
        assert!(store.db.is_autocommit());
        Ok(())
    })?;
    Ok(())
}

#[test]
fn writes_once_after_review_and_never_after_a_sensitive_tag_change() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut draft = Composer::default();
    for (id, body) in [("a", "标题"), ("b", "    保留缩进")] {
        let item = card(id, "text", body);
        store.put(item.section, &item)?;
        draft.toggle(&store, &item).unwrap();
    }
    draft.edit(1, Edit::Up).unwrap();
    draft.set_separator(Separator::Numbered).unwrap();
    assert!(
        draft
            .copy_to(&store, |_| anyhow::bail!("temporary clipboard failure"))
            .is_err()
    );
    assert!(draft.reviewing());
    let mut output = vec![];
    assert_eq!(
        draft.copy_to(&store, |candidate| {
            output.push(candidate.to_owned());
            Ok(())
        })?,
        2
    );
    assert_eq!(output, ["1.     保留缩进\n2. 标题"]);
    store.db.execute(
        r#"INSERT INTO item_meta(section,id,tags) VALUES('clip','b','[" Sensitive "]')
        ON CONFLICT(section,id) DO UPDATE SET tags=excluded.tags"#,
        [],
    )?;
    assert!(
        draft
            .copy_to(&store, |_| panic!("must not publish stale, protected text"))
            .is_err()
    );
    assert_eq!(draft.parts.len(), 1);
    assert!(!draft.reviewing());
    Ok(())
}

#[test]
fn dropping_on_a_position_inserts_instead_of_swapping_and_updates_numbers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut draft = Composer::default();
    for body in ["A", "B", "C", "D"] {
        let item = card(body, "text", body);
        store.put(item.section, &item)?;
        draft.toggle(&store, &item).unwrap();
    }
    draft.set_separator(Separator::Numbered).unwrap();
    draft.edit(3, Edit::MoveTo(1)).unwrap();
    assert_eq!(
        draft.preview.as_ref().unwrap().text.as_ref(),
        "1. A\n2. D\n3. B\n4. C"
    );
    draft.edit(0, Edit::MoveTo(3)).unwrap();
    draft.edit(2, Edit::MoveTo(67)).unwrap();
    draft.edit(99, Edit::MoveTo(0)).unwrap();
    assert_eq!(draft.joined().unwrap(), "1. D\n2. B\n3. C\n4. A");
    Ok(())
}

#[test]
fn unsafe_reorder_and_deletion_restore_the_safe_preview() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut draft = Composer::default();
    for body in ["pass", " - ", "word=not_a_real_password"] {
        let item = card(body, "text", body);
        store.put(item.section, &item)?;
        draft.toggle(&store, &item).unwrap();
    }
    draft.set_separator(Separator::None).unwrap();
    for edit in [Edit::Remove, Edit::Down, Edit::MoveTo(2)] {
        assert_eq!(draft.edit(1, edit), Err(UNSUPPORTED));
        let preview = draft.preview.as_ref().unwrap();
        assert_eq!(preview.text.as_ref(), "pass - word=not_a_real_password");
        assert_eq!(draft.joined().unwrap(), preview.text.as_ref());
    }
    Ok(())
}

#[test]
fn batch_preserves_remaining_order_after_same_length_change_and_pending_edit() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut draft = Composer::default();
    let prefix = "x".repeat(256);
    for i in 0..MAX_PARTS {
        let item = card(&format!("{i:03}"), "text", &format!("{prefix} {i:03}"));
        store.put(item.section, &item)?;
    }
    for item in store
        .page(Section::Clipboard, &Default::default(), None, MAX_PARTS)?
        .rows
        .iter()
        .rev()
    {
        draft.toggle(&store, item).unwrap();
    }
    assert_eq!(draft.parts.len(), MAX_PARTS);
    draft.preview().unwrap();
    let writer = Store::open(dir.path(), false)?;
    let first = draft.parts[0].id.clone();
    let last = draft.parts[MAX_PARTS - 1].id.clone();
    writer.put(
        Section::Clipboard,
        &card(&first, "text", &format!("{prefix} END")),
    )?;
    writer.db.execute(
        "UPDATE items SET body='pending' WHERE section='clip' AND id=?",
        [&last],
    )?;
    let rest = draft.parts[1..MAX_PARTS - 1]
        .iter()
        .map(|p| p.body.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        draft
            .copy_to(&store, |_| panic!("changed after preview"))
            .is_err()
    );
    assert!(!draft.reviewing());
    assert_eq!(draft.parts.len(), MAX_PARTS - 2);
    draft.copy_to(&store, |s| {
        assert_eq!(s, rest);
        Ok(())
    })?;
    Ok(())
}

#[test]
fn temporary_read_error_hides_preview_and_allows_verification_retry() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let item = card("sample", "text", "retry");
    store.put(item.section, &item)?;
    let mut draft = Composer::default();
    draft.toggle(&store, &item).unwrap();
    draft.preview().unwrap();
    let busy = store.db.unchecked_transaction()?;
    assert!(
        draft
            .copy_to(&store, |_| panic!("no verified snapshot"))
            .is_err()
    );
    assert!(!draft.reviewing());
    busy.rollback()?;
    assert_eq!(
        draft.copy_to(&store, |s| {
            assert_eq!(s, "retry");
            Ok(())
        })?,
        1
    );
    Ok(())
}

#[test]
fn generated_delimiters_count_towards_the_copy_limit() {
    let mut draft = Composer::default();
    for (i, n) in [MAX_BYTES - 6, 6].into_iter().enumerate() {
        draft.parts.push(Segment {
            section: Section::Clipboard,
            id: i.to_string(),
            title: "Fixture".into(),
            body: ".".repeat(n),
        });
    }
    assert_eq!(draft.joined(), Err(TOO_LARGE));
    draft.separator = Separator::Numbered;
    assert_eq!(draft.joined(), Err(TOO_LARGE));
}

#[test]
fn preview_breaks_nearby_lines_and_keeps_exact_text() {
    for line in ["line of sample text\n", "片段👩‍💻\r\n"] {
        let original = line.repeat(2400);
        let mut view = Preview::new(original.clone());
        assert!(view.starts.len() > 1);
        assert_eq!(view.characters, original.graphemes(true).count());
        let mut rebuilt = String::new();
        for page in 0..view.starts.len() {
            view.goto(page);
            assert!(view.text.ends_with(line));
            assert!(view.text.graphemes(true).count() <= PREVIEW_CHARS);
            rebuilt.push_str(&view.text);
        }
        assert_eq!(rebuilt, original);
    }
}

#[test]
fn preview_pages_can_be_joined_exactly_without_splitting_clusters_or_crlf() {
    for text in [
        "A".repeat(PREVIEW_CHARS),
        "z".repeat(PREVIEW_CHARS * 3 + 1),
        format!(
            "{}\r\n{}e\u{301} 👨‍👩‍👧‍👦",
            "測".repeat(PREVIEW_CHARS - 1),
            "字".repeat(PREVIEW_CHARS - 1)
        ),
    ] {
        let mut view = Preview::new(text.clone());
        let mut rebuilt = String::new();
        assert_eq!(view.characters, text.graphemes(true).count());
        assert_eq!(view.starts.len(), view.characters.div_ceil(PREVIEW_CHARS));
        for ix in 0..view.starts.len() {
            view.goto(ix);
            assert!(view.text.graphemes(true).count() <= PREVIEW_CHARS);
            assert!(!view.text.starts_with('\n'));
            assert!(!view.text.starts_with('\u{301}'));
            rebuilt.push_str(&view.text);
        }
        assert_eq!(rebuilt, text);
    }
}
