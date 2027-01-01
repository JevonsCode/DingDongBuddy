use super::{EditField, Item, Page, Section, visible_title};
use gpui::px;

fn clip(kind: &str) -> Item {
    Item {
        section: Section::Clipboard,
        id: "id".into(),
        kind: kind.into(),
        title: "fixture".into(),
        body: "private test payload".into(),
        groups: Vec::new(),
        source: "fixture".into(),
        updated: 0,
        pinned: false,
        enabled: true,
        copies: 1,
    }
}

#[test]
fn hidden_records_have_no_text_viewer_and_cannot_open_body_editors() {
    let hidden = clip("sensitive");
    assert!(Page::Detail(hidden.clone()).preview_text().is_none());
    assert!(!visible_title(&hidden).contains(&hidden.title));
    for page in [
        Page::ClipboardEdit(hidden.clone(), EditField::Text),
        Page::SavePrompt(hidden.clone()),
        Page::OrganizeClip(hidden.clone()),
    ] {
        assert!(page.requires_hidden_body());
    }
    assert!(!Page::Group(hidden.clone()).requires_hidden_body());
    assert!(!Page::Share(hidden).requires_hidden_body());
    for kind in ["image", "mcp"] {
        assert!(Page::Detail(clip(kind)).preview_text().is_none());
    }
    let text = clip("text");
    assert_eq!(
        Page::Detail(text.clone()).preview_text(),
        Some(text.body.as_str())
    );
}

#[test]
fn manager_records_open_separately_and_only_track_the_selected_row() {
    let item = clip("text");
    let record = Page::ClipRecord(item.clone());
    assert!(record.available_in_clipboard_mode());
    assert_ne!(record.slot(), Page::Detail(item.clone()).slot());
    assert_eq!(record.size(), (660., 640.));
    assert!(record.previews_item(&item));
    let mut other = item;
    other.section = Section::Archive;
    assert!(!record.previews_item(&other));
    assert!(Page::ClipRecord(clip("sensitive")).preview_text().is_none());
}

#[test]
fn changes_in_one_record_do_not_close_another_preview() {
    let item = clip("text");
    let preview = Page::Detail(item.clone());
    assert!(preview.previews_item(&item));
    let mut different = item.clone();
    different.id = "other".into();
    assert!(!preview.previews_item(&different));
    let mut archive = item;
    archive.section = Section::Archive;
    assert!(!preview.previews_item(&archive));
}

#[test]
fn dialog_windows_do_not_reuse_incompatible_editors_and_preserve_minimum_sizes() {
    let item = clip("text");
    let mut keys = std::collections::HashSet::new();
    keys.insert(Page::New.slot());
    for page in [
        Page::Scope(item.clone()),
        Page::SavePrompt(item.clone()),
        Page::ClipboardEdit(item.clone(), EditField::Text),
        Page::ClipboardEdit(item.clone(), EditField::Title),
        Page::Group(item.clone()),
        Page::OrganizeClip(item.clone()),
        Page::Share(item.clone()),
        Page::Delete(item.section, item),
        Page::ClipOrganizer,
    ] {
        assert!(keys.insert(page.slot()));
        assert!(page.editor_dialog() && page.immersive_preview());
        let size = page.size();
        let min = page.editor_min_size();
        assert!(min.width <= px(size.0) && min.height <= px(size.1));
    }
    assert!(!Page::Settings.editor_dialog());
    assert!(!Page::Manager.editor_dialog());
}

#[test]
fn standalone_drafts_intercept_close_without_double_framing_settings() {
    let resource = clip("text");
    for page in [
        Page::New,
        Page::Edit(resource.clone()),
        Page::Scope(resource),
    ] {
        assert!(page.guards_close() && page.editor_dialog());
        let min = page.editor_min_size();
        let (width, height) = page.size();
        assert!(min.width <= px(width) && min.height <= px(height));
    }
    for page in [
        Page::Settings,
        Page::Devices,
        Page::Reminders,
        Page::Voice(7),
    ] {
        assert!(page.guards_close());
        assert!(!page.editor_dialog());
    }
    // AdapterView owns its own close callback, including YAML discard.
    assert!(!Page::AgentAdapters.guards_close());
}

#[cfg(windows)]
#[test]
fn standalone_workspaces_extend_the_caption_without_stealing_editor_guards() {
    for page in [
        Page::Manager,
        Page::ManagerAt(crate::resource_manager::Destination::Folder),
        Page::Settings,
        Page::Development,
        Page::Agents,
        Page::AgentApi,
        Page::AgentAdapters,
        Page::Reminders,
        Page::Voice(1),
        Page::Devices,
        Page::Detail(clip("text")),
        Page::Qr(
            qrcode::QrCode::new("example").unwrap().into(),
            Section::Clipboard,
        ),
    ] {
        assert!(page.immersive_preview(), "{}", page.caption());
        assert!(!page.editor_dialog());
    }
    // The manager intercepts the native close directly, including dirty drafts.
    assert!(!Page::Manager.guards_close());
}

#[test]
fn qr_actions_require_a_portable_encodable_body() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = super::Store::open(dir.path(), false)?;
    for kind in ["file", "file-url", "image", "mcp", "sensitive"] {
        assert!(super::preview_code(&db, &clip(kind)).is_none());
    }
    let mut item = clip("text");
    assert_eq!(Page::Detail(item.clone()).size(), (304., 420.));
    item.section = Section::Archive;
    for body in [
        "".into(),
        " \n\t".into(),
        "a".repeat(2400),
        "0".repeat(7090),
    ] {
        item.body = body;
        assert!(super::preview_code(&db, &item).is_none());
    }
    item.body = "  合成测试\n".into();
    let code = super::preview_code(&db, &item).unwrap();
    let viewer = Page::Qr(code, item.section);
    assert_eq!(viewer.size(), (620., 680.));
    assert!(viewer.preview_text().is_none());
    Ok(())
}

#[test]
fn privacy_changes_block_stale_cards_and_local_attachments() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = super::Store::open(dir.path(), false)?;
    db.db.execute_batch(
        "INSERT INTO items VALUES('clip','id','text','QA','qa sample','[]','QA',0,0,1,1)",
    )?;
    let old = clip("text");
    assert_eq!(db.card_body(&old)?, "qa sample");
    db.db
        .execute_batch("UPDATE items SET kind='sensitive' WHERE id='id'")?;
    assert!(db.card_body(&old).is_err());
    let mut hidden = clip("sensitive");
    hidden.body.clear();
    assert!(super::preview_code(&db, &hidden).is_some());
    assert!(hidden.body.is_empty());
    db.db
        .execute_batch("INSERT INTO clipboard_formats VALUES('clip','id','CF_HDROP',x'00')")?;
    assert!(super::preview_code(&db, &hidden).is_none());
    db.db.execute_batch(
        r#"DELETE FROM clipboard_formats;
        INSERT INTO item_meta(section,id,tags) VALUES('clip','id','["file-url","image"]')"#,
    )?;
    assert!(super::preview_code(&db, &hidden).is_none());
    db.db
        .execute_batch("DELETE FROM item_meta; UPDATE items SET updated=42 WHERE id='id'")?;
    assert!(db.card_body(&hidden).is_err());
    assert!(super::preview_code(&db, &hidden).is_none());
    Ok(())
}
