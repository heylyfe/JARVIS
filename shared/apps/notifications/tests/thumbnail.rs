use notifications_core::*;

const NOW: Now = Now {
    unix_secs: 1_000_000,
    local_minute: 720,
};

fn notification() -> Notification {
    Notification::new(
        Source::new(Source::SCREENSHOT).unwrap(),
        Severity::Info,
        "Copied",
    )
}

#[test]
fn local_thumbnail_paths_become_encoded_file_uris() {
    let windows = Thumbnail::new(r"C:\Users\Marie\Pictures\a b#.png", "Region").unwrap();
    let unix = Thumbnail::new("/tmp/a b#.png", "Region").unwrap();
    let windows_xml = toast_xml(&Delivery {
        id: 1,
        notification: &notification(),
        popup: true,
        thumbnail: Some(&windows),
        silent: false,
    });
    let unix_xml = toast_xml(&Delivery {
        id: 2,
        notification: &notification(),
        popup: true,
        thumbnail: Some(&unix),
        silent: false,
    });
    assert!(windows_xml.contains("file:///C:/Users/Marie/Pictures/a%20b%23.png"));
    assert!(unix_xml.contains("file:///tmp/a%20b%23.png"));
    assert!(windows_xml.contains("alt=\"Region\""));
    assert!(!windows_xml.contains("<audio silent=\"true\"/>"));
}

#[test]
fn thumbnail_rejects_remote_relative_and_parent_paths() {
    for path in [
        "relative.png",
        r"\\server\share\image.png",
        r"C:\images\..\secret.png",
        r"C:\images\photo.png:stream",
        "/tmp/../secret.png",
    ] {
        assert!(Thumbnail::new(path, "Region").is_err(), "accepted {path}");
    }
    assert!(Thumbnail::new("/tmp/image.png", " ").is_err());
}

#[test]
fn silent_option_mutes_sound_without_hiding_the_popup() {
    let thumbnail = Thumbnail::new("/tmp/image.png", "Copied region").unwrap();
    let xml = toast_xml(&Delivery {
        id: 3,
        notification: &notification(),
        popup: true,
        thumbnail: Some(&thumbnail),
        silent: true,
    });
    assert!(xml.contains("<image "));
    assert!(xml.contains("<audio silent=\"true\"/>"));
}

#[test]
fn notifier_passes_thumbnail_and_sound_options_to_the_backend() {
    let thumbnail = Thumbnail::new("/tmp/image.png", "Copied region").unwrap();
    let mut notifier = Notifier::new(
        notifications_core::settings::default_config(),
        FakeBackend::default(),
        Box::new(FixedActivity(PolicyState::Normal)),
        Box::new(FixedPresence(SystemPresence::Available)),
    );
    notifier
        .notify_with_options(
            notification(),
            NOW,
            NotifyOptions {
                thumbnail: Some(&thumbnail),
                silent: true,
            },
        )
        .unwrap();
    assert_eq!(notifier.backend().shown.len(), 1);
    assert!(notifier.backend().shown[0].2);
    assert_eq!(notifier.backend().silent, vec![(1, true)]);
    assert_eq!(
        notifier.backend().thumbnails,
        vec![(1, std::path::PathBuf::from("/tmp/image.png"))]
    );
    assert!(
        notifications_core::settings::default_config()
            .source(Source::SCREENSHOT)
            .enabled
    );
}
