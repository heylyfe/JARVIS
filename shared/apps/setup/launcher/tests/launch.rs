use std::fs;
use std::path::Path;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn app(root: &Path, exe: &str) {
    fs::write(root.join("launch.json"), format!("{{\"exe\":\"{exe}\"}}")).unwrap();
    for id in [A, B] {
        let dir = root.join("releases").join(id).join("payload/bin");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("app.exe"), id).unwrap();
    }
    activate(root, A);
}

fn activate(root: &Path, id: &str) {
    let pointer = format!("{{\"format\":\"app-current-v1\",\"release\":\"{id}\"}}");
    fs::write(root.join("current.json"), pointer).unwrap();
}

#[test]
fn follows_the_active_release() {
    let dir = tempfile::tempdir().unwrap();
    app(dir.path(), "bin/app.exe");
    let exe = setup_launcher::resolve(dir.path()).unwrap();
    assert!(exe.ends_with(format!("releases/{A}/payload/bin/app.exe")));
    // The Updater activates a newer release: the same launcher follows it.
    activate(dir.path(), B);
    let exe = setup_launcher::resolve(dir.path()).unwrap();
    assert!(exe.ends_with(format!("releases/{B}/payload/bin/app.exe")));
}

#[test]
fn refuses_damaged_or_hostile_state() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    app(root, "bin/app.exe");
    for exe in [
        "bin/app.bat",
        "bin/app.cmd",
        "../app.exe",
        "bin/../../x.exe",
        "/bin/app.exe",
        "bin\\app.exe",
        "C:/x.exe",
        "",
    ] {
        fs::write(
            root.join("launch.json"),
            format!("{{\"exe\":\"{}\"}}", exe.replace('\\', "\\\\")),
        )
        .unwrap();
        assert!(setup_launcher::resolve(root).is_err(), "{exe}");
    }
    fs::write(root.join("launch.json"), "{\"exe\":\"bin/app.exe\"}").unwrap();
    for pointer in [
        "{\"format\":\"app-current-v1\",\"release\":\"../../etc\"}",
        "{\"format\":\"other\",\"release\":\"aaaa\"}",
        "not json",
    ] {
        fs::write(root.join("current.json"), pointer).unwrap();
        assert!(setup_launcher::resolve(root).is_err(), "{pointer}");
    }
    activate(root, A);
    fs::remove_file(root.join("releases").join(A).join("payload/bin/app.exe")).unwrap();
    assert!(setup_launcher::resolve(root)
        .unwrap_err()
        .contains("app.exe"));
    fs::write(root.join("current.json"), vec![b' '; 5000]).unwrap();
    assert!(setup_launcher::resolve(root)
        .unwrap_err()
        .contains("too large"));
}

/// Runs the real launcher binary and checks it starts the active release with
/// the arguments it was given.
#[cfg(unix)]
#[test]
fn starts_the_app_with_its_arguments() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    app(root, "bin/app.exe");
    let script = root.join("releases").join(A).join("payload/bin/app.exe");
    let out = root.join("out.txt");
    fs::write(
        &script,
        format!("#!/bin/sh\nprintf '%s|' \"$@\" > '{}'\n", out.display()),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let launcher = root.join("launch");
    fs::copy(env!("CARGO_BIN_EXE_launch"), &launcher).unwrap();

    let status = std::process::Command::new(&launcher)
        .args(["a b", "c\"d"])
        .status()
        .unwrap();
    assert!(status.success());
    for _ in 0..100 {
        if out.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(fs::read_to_string(&out).unwrap(), "a b|c\"d|");

    fs::remove_file(root.join("current.json")).unwrap();
    assert!(!std::process::Command::new(&launcher)
        .status()
        .unwrap()
        .success());
}
