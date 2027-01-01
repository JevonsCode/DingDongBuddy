use super::*;
use crate::releases::{Feed, atom_beta, cached};
use std::io::Cursor;

fn version(name: &str) -> Version {
    Version {
        version: name.into(),
        page: format!("{REPO}/tag/v{name}"),
        notes: vec![],
    }
}
fn future() -> Target {
    Target::new(&version("25.0.0-beta.3"), true).unwrap()
}

#[test]
fn installed_only_and_target_is_bound_to_the_displayed_channel() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("DingDong.exe");
    fs::write(&exe, []).unwrap();
    assert!(!installed_in(&exe));
    fs::write(tmp.path().join("unins000.exe"), []).unwrap();
    assert!(!installed_in(&exe));
    fs::write(tmp.path().join("unins000.dat"), []).unwrap();
    assert!(installed_in(&exe));
    assert!(!installed_in(&tmp.path().join("other.exe")));
    for name in [
        VERSION,
        "1.12.0",
        "25.0.0-beta.3",
        "25.0.0-preview.1",
        "25.00.0",
        "25.0",
        "25.0.0+local",
        "25.0.0/other",
    ] {
        assert!(Target::new(&version(name), false).is_none(), "{name}");
    }
    assert_eq!(
        future().file(),
        "DingDong-25.0.0-beta.3-windows-x64-Setup.exe"
    );
    let mut v = version("25.0.0");
    assert!(Target::new(&v, false).is_some());
    v.page.push_str("?other");
    assert!(Target::new(&v, false).is_none());
}

#[test]
fn only_official_beta_entries_are_candidates() {
    let xml = format!(
        r#"<feed xmlns="http://www.w3.org/2005/Atom">
        <entry><link rel="alternate" href="{REPO}/tag/v25.0.0-beta.10"/></entry>
        <entry><link rel="alternate" href="{REPO}/tag/v25.0.0-beta.2"/></entry>
        <entry><link rel="alternate" href="{REPO}/tag/v99.1.1"/></entry>
        <entry><link rel="alternate" href="{REPO}/tag/v99.1.1-beta.1/other"/></entry>
        <entry><link rel="alternate" href="https://example.invalid/tag/v99.1.1-beta.1"/></entry>
        <entry><content><link rel="alternate" href="{REPO}/tag/v99.1.1-beta.1"/></content></entry>
    </feed>"#
    );
    let beta = atom_beta(&xml).unwrap().unwrap();
    assert_eq!(beta.version, "25.0.0-beta.10");
    let mut feed = Feed {
        stable: version("1.12.0"),
        beta: Some(beta),
        website: crate::releases::WEBSITE.into(),
    };
    assert_eq!(feed.target(false).version, "1.12.0");
    assert_eq!(feed.target(true).version, "25.0.0-beta.10");
    assert!(cached(&serde_json::to_string(&feed).unwrap()).is_some());
    feed.beta.as_mut().unwrap().page = "file:///invalid".into();
    assert!(cached(&serde_json::to_string(&feed).unwrap()).is_none());
}

#[test]
fn checksums_and_redirects_are_scoped_to_exact_release_assets() {
    let name = future().file();
    let hash = "f0".repeat(32);
    let line = format!("{hash}  {name}\r\n");
    assert_eq!(
        expected(&format!("{hash}  other.zip\r\n{line}"), &name).unwrap(),
        hash
    );
    assert!(expected(&line.repeat(2), &name).is_err());
    assert_eq!(expected(&line.replace("  ", " *"), &name).unwrap(), hash);
    assert!(expected(&line.replace("  ", " **"), &name).is_err());
    assert!(expected(&line.replace("Setup", "Other"), &name).is_err());
    assert!(expected(&line.replace("f0", "g0"), &name).is_err());
    let link =
        "https://release-assets.githubusercontent.com/github-production-release-asset/123/abc";
    assert!(redirect(link).is_ok());
    for other in [
        link.replace("https:", "http:"),
        link.replace(".com/", ".com.example.invalid/"),
        link.replace(".com/", ".com:7000/"),
        link.replace("github-production-release-asset", "unrelated"),
    ] {
        assert!(redirect(&other).is_err());
    }
}

#[test]
fn only_complete_verified_files_survive_until_handoff() {
    let target = future();
    let data = vec![42; 150000];
    let hash = format!("{:x}", Sha256::digest(&data));
    let size = Some(data.len() as u64);
    let mut progress = Vec::new();
    let ready = stage(
        &target,
        Cursor::new(&data),
        size,
        &hash,
        |p| {
            progress.push(p);
            Ok(())
        },
        |path, url| {
            assert_eq!(fs::read(path)?, data);
            assert_eq!(url, target.url(&target.file()));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(progress.last(), Some(&Progress::Verifying));
    assert!(progress.contains(&Progress::Download(150000, size)));
    let path = ready.dir.path().join(&ready.file);
    assert!(fs::write(&path, b"changed").is_err());
    assert!(fs::rename(&path, path.with_extension("other")).is_err());
    assert_eq!(fs::read(&path).unwrap(), data);
    drop(ready);
    assert!(!path.parent().unwrap().exists());
}

#[test]
fn truncated_cancelled_mismatched_and_post_check_changes_never_reach_open() {
    let data = b"synthetic inert fixture";
    let digest = format!("{:x}", Sha256::digest(data));
    let n = data.len() as u64;
    for len in [n - 1, n + 1] {
        assert!(
            stage(
                &future(),
                &data[..],
                Some(len),
                &digest,
                |_| Ok(()),
                |_, _| panic!()
            )
            .is_err()
        );
    }
    assert!(
        stage(
            &future(),
            &data[..],
            None,
            "wrong",
            |_| Ok(()),
            |_, _| panic!()
        )
        .is_err()
    );
    assert!(
        stage(
            &future(),
            &data[..],
            None,
            &digest,
            |_| anyhow::bail!("cancel"),
            |_, _| panic!()
        )
        .is_err()
    );
    let mut saved = None;
    let result = stage(
        &future(),
        &data[..],
        None,
        &digest,
        |_| Ok(()),
        |path, _| {
            saved = Some(path.to_owned());
            fs::write(path, b"modified")?;
            Ok(())
        },
    );
    assert!(result.is_err());
    assert!(!saved.unwrap().exists());
}

#[test]
fn cancellation_during_windows_check_drops_the_staged_file() {
    let data = b"inert test data";
    let digest = format!("{:x}", Sha256::digest(data));
    let mut saved = None;
    let checked = std::cell::Cell::new(false);
    let result = stage(
        &future(),
        &data[..],
        None,
        &digest,
        |p| {
            if checked.get() {
                assert_eq!(p, Progress::Verifying);
                anyhow::bail!("cancelled");
            }
            Ok(())
        },
        |path, _| {
            saved = Some(path.to_owned());
            checked.set(true);
            Ok(())
        },
    );
    assert!(result.is_err());
    assert!(!saved.unwrap().exists());
}
