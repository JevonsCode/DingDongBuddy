use super::*;
use crate::clipboard::{self, Payload};
use anyhow::Result;
use image::{ImageFormat, Rgb, RgbImage};
use std::io::Cursor;

fn panorama() -> Result<Vec<u8>> {
    let image = RgbImage::from_fn(300, 24, |x, _| {
        if (138..162).contains(&x) {
            Rgb([0, 255, 0])
        } else {
            Rgb([255, 0, 0])
        }
    });
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

#[test]
fn stored_png_header_and_square_are_separate_from_the_original() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let input = panorama()?;
    let payload = Payload {
        body: "剪贴板图片".into(),
        kind: "image".into(),
        formats: vec![(clipboard::PNG.into(), input.clone())],
    };
    store.capture_payload(&payload, "fixture")?;
    let row = store.list(Section::Clipboard, "", "image", 1)?.remove(0);
    let reader = Store::reader(dir.path())?;
    let mut key = Key::new(&row);
    let v = load::preview(&reader.db, &key)?;
    assert_eq!(
        (v.format, v.size, v.bytes),
        ("PNG", Some((300, 24)), Some(input.len() as u64))
    );
    let image = v.image.unwrap();
    let width = image.size(0).width.0 as usize;
    assert!(width == image.size(0).height.0 as usize && width <= 60);
    let center = (width / 2 * width + width / 2) * 4;
    assert_eq!(
        &image.as_bytes(0).unwrap()[center..center + 4],
        &[0, 255, 0, 255]
    );
    assert_eq!(store.formats(&row)?.first().unwrap().1, input);
    key.updated += 1;
    assert!(load::preview(&reader.db, &key).is_err());
    Ok(())
}

#[test]
fn preview_cache_is_bounded_even_for_missing_files() {
    let mut cache = Cache::default();
    for id in 0..KEEP + 5 {
        let key = Key {
            section: Section::Clipboard,
            id: id.to_string(),
            updated: 0,
        };
        cache.remember(key, ImagePreview::default());
    }
    assert_eq!(cache.entries.len(), KEEP);
    assert_eq!(cache.entries.back().unwrap().0.id, "5");
    cache.queue.push_back(cache.entries[0].0.clone());
    cache.bounds = Some((0, 9));
    let revision = cache.revision.load(Ordering::Relaxed);
    cache.cancel();
    assert!(cache.bounds.is_none() && cache.queue.is_empty());
    assert_ne!(cache.revision.load(Ordering::Relaxed), revision);
}

#[test]
fn truncated_and_non_image_shell_payloads_are_not_paths() {
    let mut payload = clipboard::files_bytes(&[r"C:\sample.png".into()]).unwrap();
    payload.truncate(payload.len() - 4);
    assert!(local::first_file(&payload).is_err());
    assert!(
        local::first_file(&clipboard::files_bytes(&[r"C:\other.txt".into()]).unwrap()).is_err()
    );
}

#[cfg(windows)]
#[test]
fn network_aliases_streams_and_device_names_are_never_opened() {
    for text in [
        r"\\machine\shared\image.png",
        r"\\?\UNC\machine\shared\image.jpg",
        r"\\.\PhysicalDrive0\sample.png",
        r"relative\file.png",
        r"C:\folder\..\picture.png",
        r"C:\NUL.png",
        r"C:\com1.jpg",
        r"C:\secret.txt:picture.png",
    ] {
        assert!(local::open(std::path::Path::new(text)).is_err());
    }
}

#[cfg(windows)]
#[test]
fn shell_only_device_transfer_is_previewed_without_importing_a_blob() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let folder = dir.path().join("Device Transfers");
    std::fs::create_dir(&folder)?;
    let path = folder.join("1798352195389-1f6d150-clipboard.png");
    let input = panorama()?;
    std::fs::write(&path, &input)?;
    let body = path.to_string_lossy().into_owned();
    let paths = clipboard::files_bytes(std::slice::from_ref(&body)).unwrap();
    let payload = Payload {
        body,
        kind: "image".into(),
        formats: vec![(clipboard::FILES.into(), paths)],
    };
    store.capture_payload(&payload, "fixture")?;
    let row = store.list(Section::Clipboard, "", "image", 1)?.remove(0);
    let reader = Store::reader(dir.path())?;
    let v = load::preview(&reader.db, &Key::new(&row))?;
    assert_eq!(
        (v.format, v.size, v.bytes),
        ("PNG", Some((300, 24)), Some(input.len() as u64))
    );
    let thumb = v.image.unwrap();
    assert_eq!(thumb.size(0).width.0, 24);
    assert_eq!(thumb.size(0).height.0, 24);
    assert!(
        thumb
            .as_bytes(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&p| p == [0, 255, 0, 255])
    );
    assert!(store.thumbnail(&row)?.is_none());
    assert_eq!(store.formats(&row)?, payload.formats);
    std::fs::remove_file(path)?;
    assert!(load::preview(&reader.db, &Key::new(&row)).is_err());
    Ok(())
}

#[test]
fn bgra_thumbnail_keeps_alpha_and_has_its_own_atlas_identity() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut bytes = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(10, 10, image::Rgba([17, 91, 223, 79]))
        .write_to(&mut bytes, ImageFormat::Png)?;
    let payload = Payload {
        body: "剪贴板图片".into(),
        kind: "image".into(),
        formats: vec![(clipboard::PNG.into(), bytes.into_inner())],
    };
    store.capture_payload(&payload, "fixture")?;
    let mut row = store.list(Section::Clipboard, "", "image", 1)?.remove(0);
    let key = Key::new(&row);
    let a = load::preview(&store.db, &key)?.image.unwrap();
    let b = load::preview(&store.db, &key)?.image.unwrap();
    assert_ne!(a.id, b.id);
    assert_eq!(&a.as_bytes(0).unwrap()[..4], &[223, 91, 17, 79]);
    let mut cache = Cache::default();
    cache.remember(key, ImagePreview::default());
    assert!(cache.touch(&row));
    cache.entries[0].2 -= Duration::from_secs(5);
    assert!(!cache.touch(&row));
    cache.remember(
        Key::new(&row),
        ImagePreview {
            image: Some(a),
            ..Default::default()
        },
    );
    assert!(cache.touch(&row));
    row.updated += 1;
    assert!(!cache.touch(&row));
    Ok(())
}
