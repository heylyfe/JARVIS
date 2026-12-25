mod common;

use common::abs;
use notepad::clipboard::{ClipboardImage, ImageError};
use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::fs::{FsBackend, RealFs};
use notepad::vault::inbox::attach_screenshot;
use notepad::vault::VaultError;
use std::path::Path;
use std::sync::Arc;

fn image() -> ClipboardImage {
    ClipboardImage::from_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 128]).expect("valid RGBA image")
}

#[test]
fn rgba_bitmap_round_trips_through_a_windows_dib() {
    let image = image();
    let bmp = image.as_bytes();
    assert_eq!(&bmp[..2], b"BM");
    assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 54);
    assert_eq!(&bmp[54..58], &[0, 0, 255, 255]);
    assert_eq!(&bmp[58..62], &[0, 255, 0, 128]);
    let rebuilt = ClipboardImage::from_dib(&bmp[14..]).expect("valid DIB");
    assert_eq!(rebuilt.as_bytes(), bmp);
    assert_eq!(rebuilt.extension(), "bmp");
}

#[test]
fn invalid_images_are_rejected() {
    assert_eq!(
        ClipboardImage::from_rgba(2, 2, &[0; 4]).unwrap_err(),
        ImageError::InvalidDimensions
    );
    assert_eq!(
        ClipboardImage::from_dib(&[0; 40]).unwrap_err(),
        ImageError::InvalidDib("header size is invalid")
    );
    assert_eq!(
        ClipboardImage::from_png(b"not a png").unwrap_err(),
        ImageError::InvalidPng
    );

    let mut png = vec![0; 24];
    png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    png[12..16].copy_from_slice(b"IHDR");
    png[16..20].copy_from_slice(&1u32.to_be_bytes());
    png[20..24].copy_from_slice(&1u32.to_be_bytes());
    let image = ClipboardImage::from_png(&png).expect("PNG header");
    assert_eq!(image.extension(), "png");
    assert_eq!(image.as_bytes(), png);
    png[16..20].copy_from_slice(&0u32.to_be_bytes());
    assert_eq!(
        ClipboardImage::from_png(&png).unwrap_err(),
        ImageError::InvalidDimensions
    );
}

#[test]
fn paste_inserts_markdown_and_never_overwrites_an_attachment() {
    let fs = Arc::new(FakeFs::new());
    let root = &abs("/vault");
    fs.put_file_direct(&root.join("Note.md"), b"hello");
    let mut app = App::new(fs.clone(), Config::for_data_dir(abs("/data")));
    app.open_vault(root).expect("open vault");
    let id = app.open_file(&root.join("Note.md")).expect("open note");
    app.set_caret(id, 5).expect("caret");

    let first = app.paste_image(&image()).expect("first paste");
    let second = app.paste_image(&image()).expect("second paste");
    assert_eq!(first, "![](Attachments/clipboard.bmp)");
    assert_eq!(second, "![](Attachments/clipboard-2.bmp)");
    assert_eq!(
        app.tab_mut(id).unwrap().buffer.text().unwrap(),
        "hello![](Attachments/clipboard.bmp)![](Attachments/clipboard-2.bmp)"
    );
    assert_eq!(
        fs.read_all(&root.join("Attachments/clipboard.bmp"))
            .unwrap(),
        image().as_bytes()
    );
    assert_eq!(
        fs.read_all(&root.join("Attachments/clipboard-2.bmp"))
            .unwrap(),
        image().as_bytes()
    );
}

#[test]
fn paste_from_inbox_uses_a_relative_attachment_link() {
    let fs = Arc::new(FakeFs::new());
    let root = &abs("/vault");
    fs.put_file_direct(&root.join("Inbox/Note.md"), b"note");
    let mut app = App::new(fs.clone(), Config::for_data_dir(abs("/data")));
    app.open_vault(root).unwrap();
    let id = app.open_file(&root.join("Inbox/Note.md")).unwrap();
    app.set_caret(id, 4).unwrap();
    let markdown = app.paste_image(&image()).unwrap();
    assert_eq!(markdown, "![](../Attachments/clipboard.bmp)");
    assert_eq!(
        app.tab_mut(id).unwrap().buffer.text().unwrap(),
        "note![](../Attachments/clipboard.bmp)"
    );
    assert!(fs.exists(&root.join("Attachments/clipboard.bmp")));
}

#[test]
fn paste_rejects_files_outside_the_open_vault() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(abs("/vault/Note.md").as_path(), b"note");
    fs.put_file_direct(abs("/outside.txt").as_path(), b"outside");
    let mut app = App::new(fs.clone(), Config::for_data_dir(abs("/data")));
    app.open_vault(abs("/vault").as_path()).unwrap();
    app.open_file(abs("/outside.txt").as_path()).unwrap();
    let error = app.paste_image(&image()).unwrap_err().to_string();
    assert!(error.contains("outside the open vault"), "{error}");
    assert!(!fs.exists(abs("/vault/Attachments/clipboard.bmp").as_path()));
}

#[test]
fn screenshot_attachments_are_validated_and_never_overwritten() {
    let fs = Arc::new(FakeFs::new());
    let root = &abs("/vault");
    let mut png = vec![0; 24];
    png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    png[12..16].copy_from_slice(b"IHDR");
    png[16..20].copy_from_slice(&1u32.to_be_bytes());
    png[20..24].copy_from_slice(&1u32.to_be_bytes());

    let first = attach_screenshot(fs.as_ref(), root, "screenshot-test", &png).unwrap();
    let mut second_png = png.clone();
    second_png.push(1);
    let second = attach_screenshot(fs.as_ref(), root, "screenshot-test", &second_png).unwrap();
    assert_eq!(first, "Attachments/screenshot-test.png");
    assert_eq!(second, "Attachments/screenshot-test-2.png");
    assert_eq!(fs.read_all(&root.join(first)).unwrap(), png);
    assert_eq!(fs.read_all(&root.join(second)).unwrap(), second_png);
    assert!(matches!(
        attach_screenshot(fs.as_ref(), root, "../escape", &png),
        Err(VaultError::InvalidPath(_))
    ));
    assert!(matches!(
        attach_screenshot(fs.as_ref(), root, "screenshot-test", b"not a png"),
        Err(VaultError::InvalidImage(_))
    ));
    assert!(matches!(
        attach_screenshot(fs.as_ref(), Path::new("relative"), "screenshot-test", &png),
        Err(VaultError::InvalidPath(_))
    ));
}

#[test]
fn real_filesystem_create_new_preserves_an_existing_file() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("notepad-write-new-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("attachment.bmp");
    let fs = RealFs::new();
    fs.write_new(&path, b"original").unwrap();
    let error = fs.write_new(&path, b"replacement").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs.read_all(&path).unwrap(), b"original");
    assert!(path.exists());
    std::fs::remove_dir_all(root).unwrap();
}
