//! Looks for newer versions of the AI engines on this PC when JARVIS starts.
//! It only tells: nothing is downloaded, installed or changed.

use notifications_core::settings::default_config;
use notifications_core::{
    DeliveryBackend, FixedActivity, Notification, Notifier, Outcome, PolicyState, Severity, Source,
    SystemPresenceSource,
};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Unsloth has a new version almost every day, so one message a week.
const BETWEEN: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const TIMEOUT: Duration = Duration::from_secs(10);
/// PyPI's answer is about half a megabyte.
const MOST: u64 = 4 * 1024 * 1024;

const LLAMA_CPP: &str = "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest";
const STRATA: &str = "https://api.github.com/repos/Niko1221/Strata/releases/latest";
const UNSLOTH: &str = "https://pypi.org/pypi/unsloth/json";

#[derive(Debug, PartialEq)]
struct Engine {
    name: &'static str,
    installed: String,
    /// Where its makers say which version is the newest.
    address: &'static str,
}

/// Runs on a thread of its own, so JARVIS never waits for it. Without
/// internet it says nothing.
pub fn look_for_engine_updates(llama_server: Option<PathBuf>) {
    let look = move || {
        let news = news(installed(llama_server.as_deref()), newest);
        if news.is_empty() {
            return;
        }
        let body = format!("{} Nothing was installed.", news.join(" "));
        eprintln!("Newer AI engines: {body}");
        #[cfg(windows)]
        show(&body);
    };
    let thread = std::thread::Builder::new().name("engine-updates".into());
    if let Err(error) = thread.spawn(look) {
        eprintln!("jarvis-host: cannot look for engine updates: {error}");
    }
}

#[cfg(windows)]
fn show(body: &str) {
    use notifications_core::windows::{ToastBackend, WindowsPresence, DEFAULT_AUMID};
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let told = Path::new(&local).join("LyfeOS/jarvis/engine-updates-told");
    match ToastBackend::new(DEFAULT_AUMID) {
        Ok(backend) => tell(body, &told, backend, Box::new(WindowsPresence)),
        Err(error) => eprintln!("jarvis-host: {error}"),
    }
}

/// Shows it, unless the last one was less than a week ago.
#[cfg_attr(not(windows), allow(dead_code))]
fn tell(
    body: &str,
    told: &Path,
    backend: impl DeliveryBackend,
    presence: Box<dyn SystemPresenceSource>,
) {
    let last = std::fs::metadata(told).and_then(|file| file.modified());
    if last.is_ok_and(|last| last.elapsed().is_ok_and(|age| age < BETWEEN)) {
        return;
    }
    let shown = || -> Result<Outcome, String> {
        let source = Source::new("jarvis").map_err(|error| error.to_string())?;
        let title = "Newer AI engines are out";
        let note = Notification::new(source, Severity::Info, title).body(body);
        let activity = Box::new(FixedActivity(PolicyState::Normal));
        let mut notifier = Notifier::new(default_config(), backend, activity, presence);
        let receipt = notifier.notify(note, daily_core::time::system_now().notification_time());
        Ok(receipt.map_err(|error| error.to_string())?.outcome)
    };
    match shown() {
        Ok(Outcome::Shown | Outcome::Silent(_)) => {
            let folder = told.parent().map_or(Ok(()), std::fs::create_dir_all);
            // Windows keeps the old date of an empty file that is written empty again.
            if let Err(error) = folder.and_then(|()| std::fs::write(told, "told")) {
                eprintln!("jarvis-host: cannot remember the message: {error}");
            }
        }
        Ok(_) => {}
        Err(error) => eprintln!("jarvis-host: {error}"),
    }
}

/// One sentence for each engine with a newer version.
fn news(engines: Vec<Engine>, newest: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let engines = engines.into_iter();
    engines
        .filter_map(|engine| {
            // Only the number is used, never other words from the internet.
            let newest = number(&newest(engine.address)?)?;
            let old = number(&engine.installed);
            let newer = old.as_deref().is_none_or(|old| parts(&newest) > parts(old));
            let (name, old) = (engine.name, old.unwrap_or(engine.installed));
            newer.then(|| format!("{name} {newest}, you have {old}."))
        })
        .collect()
}

/// `1.2.0` in `v1.2.0-dev`. llama.cpp's old build numbers have no dot.
fn number(version: &str) -> Option<String> {
    let version = version.trim().trim_start_matches('v');
    let end = version.find(|c: char| !c.is_ascii_digit() && c != '.');
    let number = version[..end.unwrap_or(version.len())].trim_matches('.');
    (number.contains('.') && number.len() < 30).then(|| number.to_string())
}

fn parts(number: &str) -> Vec<u64> {
    let mut parts: Vec<u64> = number.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    while parts.last() == Some(&0) {
        parts.pop();
    }
    parts
}

fn newest(address: &str) -> Option<String> {
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
    let answer = agent
        .get(address)
        .set(
            "User-Agent",
            concat!("jarvis-host/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .ok()?
        .into_reader()
        .take(MOST);
    let answer: Value = serde_json::from_reader(answer).ok()?;
    let version = answer["tag_name"].as_str();
    Some(version.or(answer["info"]["version"].as_str())?.to_string())
}

fn installed(llama_server: Option<&Path>) -> Vec<Engine> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let found = [
        ("llama.cpp", llama_server.and_then(llama_version), LLAMA_CPP),
        ("Strata", strata_version(), STRATA),
        (
            "Unsloth",
            home.and_then(|home| unsloth_version(&home)),
            UNSLOTH,
        ),
    ];
    let engine = |(name, installed, address): (_, Option<String>, _)| {
        installed.map(|installed| Engine {
            name,
            installed,
            address,
        })
    };
    found.into_iter().filter_map(engine).collect()
}

/// What a small program prints, without a window.
fn printed(command: &mut Command) -> Option<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.stdin(Stdio::null()).output().ok()?;
    let all = [output.stdout, output.stderr].concat();
    Some(String::from_utf8_lossy(&all).into_owned())
}

/// `version: 1.2.0 (build 12939, commit abc)`, or `version: 10502 (abc)`
/// before llama.cpp had version numbers.
fn llama_version(server: &Path) -> Option<String> {
    let text = printed(Command::new(server).arg("--version"))?;
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("version:"))?;
    let version = line.split_whitespace().next()?;
    Some(match version.contains('.') {
        true => version.to_string(),
        false => format!("build {version}"),
    })
}

/// Its app writes its version where Windows lists installed apps.
fn strata_version() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Strata";
    let text = printed(Command::new("reg").args(["query", key, "/v", "DisplayVersion"]))?;
    let (_, version) = text.split_once("REG_SZ")?;
    Some(version.split_whitespace().next()?.to_string())
}

/// Read from a folder's name, so nothing of Unsloth is opened or started.
fn unsloth_version(home: &Path) -> Option<String> {
    let packages = home.join(".unsloth/studio/unsloth_studio/Lib/site-packages");
    let names = std::fs::read_dir(packages).ok()?.flatten();
    names
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let version = name.strip_prefix("unsloth-")?.strip_suffix(".dist-info")?;
            Some(version.to_string())
        })
        .next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use notifications_core::{FakeBackend, FixedPresence, SystemPresence};
    use std::io::Write;
    use std::time::SystemTime;

    fn engine(name: &'static str, installed: &str) -> Engine {
        let installed = installed.to_string();
        Engine {
            name,
            installed,
            address: name,
        }
    }

    #[test]
    fn only_a_newer_version_is_news() {
        let newest = |name: &str| {
            Some(match name {
                "same" => "v1.2.0".to_string(),
                "ahead" => "v1.1.9".to_string(),
                "old build" => "v1.2.0".to_string(),
                "tens" => "2026.12.15".to_string(),
                "words" => "v9.9.9 <b>run this</b>".to_string(),
                _ => return None,
            })
        };
        let engines = vec![
            engine("same", "1.2.0-dev"),
            engine("ahead", "1.2.0"),
            engine("old build", "build 10502"),
            engine("tens", "2026.12.9"),
            engine("words", "1.0.0"),
            engine("offline", "1.0.0"),
        ];
        assert_eq!(
            news(engines, newest),
            [
                "old build 1.2.0, you have build 10502.",
                "tens 2026.12.15, you have 2026.12.9.",
                "words 9.9.9, you have 1.0.0.",
            ]
        );
    }

    #[test]
    fn github_and_pypi_answers_are_understood_and_no_answer_is_silence() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let answers = [
            r#"{"tag_name":"v1.3.0","name":"x"}"#,
            r#"{"info":{"version":"2026.12.15"},"releases":{}}"#,
            r#"{"message":"rate limit"}"#,
        ];
        let serving = std::thread::spawn(move || {
            for body in answers {
                let (mut to, _) = server.accept().unwrap();
                let _ = to.read(&mut [0; 2048]);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}", body.len());
                write!(to, "{head}\r\nConnection: close\r\n\r\n{body}").unwrap();
            }
        });
        assert_eq!(newest(&address).unwrap(), "v1.3.0");
        assert_eq!(newest(&address).unwrap(), "2026.12.15");
        assert_eq!(newest(&address), None);
        serving.join().unwrap();
        assert_eq!(newest(&address), None, "nobody there");
    }

    #[test]
    fn unsloth_is_read_from_a_folder_name() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(unsloth_version(home.path()), None);
        let packages = home
            .path()
            .join(".unsloth/studio/unsloth_studio/Lib/site-packages");
        for name in ["unsloth_zoo-1.0.dist-info", "unsloth-2026.12.9.dist-info"] {
            std::fs::create_dir_all(packages.join(name)).unwrap();
        }
        assert_eq!(unsloth_version(home.path()).unwrap(), "2026.12.9");
    }

    #[test]
    fn it_tells_once_a_week() {
        let folder = tempfile::tempdir().unwrap();
        let told = folder.path().join("jarvis/told");
        let here = || Box::new(FixedPresence(SystemPresence::Available));
        tell("news", &told, FakeBackend::default(), here());
        let date = |date| {
            // Windows sets a date only through a file open for writing.
            let file = std::fs::File::options().write(true).open(&told);
            file.expect("it was told").set_modified(date).unwrap();
        };
        let first = SystemTime::now() - Duration::from_secs(3600);
        date(first);
        let time = || std::fs::metadata(&told).unwrap().modified().unwrap();
        let hour_old = time();
        tell("news", &told, FakeBackend::default(), here());
        assert_eq!(time(), hour_old, "again after an hour");
        date(first - BETWEEN);
        tell("news", &told, FakeBackend::default(), here());
        assert!(time() > hour_old, "not after a week");
    }

    /// LLAMA_SERVER names a real llama-server; needs the internet.
    #[test]
    #[ignore = "asks GitHub and PyPI"]
    fn the_real_places_answer() {
        for address in [LLAMA_CPP, STRATA, UNSLOTH] {
            eprintln!("{address}: {:?}", newest(address));
        }
        let server = std::env::var_os("LLAMA_SERVER").map(PathBuf::from);
        eprintln!("{:?}", server.and_then(|server| llama_version(&server)));
    }
}
