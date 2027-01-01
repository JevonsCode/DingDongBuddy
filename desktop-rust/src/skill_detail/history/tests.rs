use super::{ChangeKind, PREVIEW_BYTES, PackageHistory, Pair, Preview};
use anyhow::Result;
use std::fs;

#[test]
fn compare_any_pair_both_directions_and_read_only_the_selected_file() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    fs::write(dir.join("SKILL.md"), "alpha\nstart\n")?;
    fs::write(
        dir.join("large.txt"),
        vec![b'a'; PREVIEW_BYTES as usize + 1],
    )?;
    fs::write(dir.join("asset.dat"), [0, 1, 2, 3])?;
    fs::create_dir(dir.join("empty"))?;
    let mut history = PackageHistory::import_selected(dir)?;
    fs::write(dir.join("SKILL.md"), "alpha\nmiddle\n")?;
    fs::remove_dir(dir.join("empty"))?;
    fs::write(dir.join("asset.dat"), [0, 3, 4])?;
    fs::remove_file(dir.join("large.txt"))?;
    fs::write(dir.join("notes.txt"), "hello")?;
    let second = history.check_selected(dir)?;
    history.apply_reviewed(&second, second.digest())?;
    fs::write(dir.join("SKILL.md"), "alpha\r\nmiddle\r\n")?;
    let third = history.check_selected(dir)?;
    history.apply_reviewed(&third, third.digest())?;
    let objects = history.current().objects()?;
    let before = objects.payload_bytes_read();
    let pair = Pair::load(&history, [0, 1])?;
    assert_eq!(objects.payload_bytes_read(), before);
    assert_eq!(pair.changes.len(), 5);
    assert!(matches!(pair.preview("large.txt")?, Preview::Large));
    assert!(matches!(pair.preview("empty/")?, Preview::Directory));
    assert_eq!(objects.payload_bytes_read(), before);
    let Preview::Text(rows) = pair.preview("SKILL.md")? else {
        panic!("expected text preview")
    };
    assert!(rows.iter().any(|r| !r.equal));
    assert_eq!(objects.payload_bytes_read() - before, 25);
    assert!(matches!(pair.preview("asset.dat")?, Preview::Binary));
    let reversed = Pair::load(&history, [1, 0])?;
    let find =
        |pair: &Pair, name: &str| pair.changes.iter().find(|f| f.path == name).unwrap().change;
    assert_eq!(find(&pair, "empty/"), ChangeKind::Removed);
    assert_eq!(find(&reversed, "empty/"), ChangeKind::Added);
    assert_eq!(find(&pair, "notes.txt"), ChangeKind::Added);
    assert_eq!(find(&reversed, "notes.txt"), ChangeKind::Removed);
    assert!(Pair::load(&history, [1, 1])?.changes.is_empty());
    assert!(matches!(
        Pair::load(&history, [1, 2])?.preview("SKILL.md")?,
        Preview::LineEndings
    ));
    assert!(Pair::load(&history, [1, 3]).is_err());
    assert_eq!(history.current_digest(), third.digest());
    Ok(())
}

#[test]
fn corrupt_or_missing_attachment_does_not_move_the_active_revision() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    fs::write(dir.join("SKILL.md"), "previous")?;
    fs::write(dir.join("notes.txt"), b"first")?;
    let mut history = PackageHistory::import_selected(dir)?;
    let target = history.current_digest().to_owned();
    let snapshot = history.current();
    let file = snapshot
        .objects()?
        .directory()
        .join("blobs")
        .join(&snapshot.files()["notes.txt"].hash);
    fs::write(dir.join("SKILL.md"), "current")?;
    fs::write(dir.join("notes.txt"), b"later")?;
    let review = history.check_selected(dir)?;
    history.apply_reviewed(&review, review.digest())?;
    let original = history.to_header()?;
    fs::write(&file, b"other")?;
    assert!(Pair::load(&history, [0, 1])?.preview("notes.txt").is_err());
    assert!(history.restore(&target).is_err());
    assert_eq!(history.to_header()?, original);
    fs::remove_file(&file)?;
    assert!(history.restore(&target).is_err());
    assert_eq!(history.current().body()?, "current");
    assert_eq!(history.to_header()?, original);
    fs::write(file, b"first")?;
    assert!(history.restore(&target)?);
    assert_eq!(history.current().body()?, "previous");
    assert_eq!(history.revision_digests().len(), 3);
    Ok(())
}
