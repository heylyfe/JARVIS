//! One program that speaks in lines of JSON, and the folder it runs in.

use serde_json::Value;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Cursor, ErrorKind, Read, Result as IoResult, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How long a read waits before it says that nothing new is there.
const POLL: Duration = Duration::from_millis(25);
const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// Reads on a thread of its own and says `WouldBlock` while nothing new is
/// there. When this is dropped, the source closes at its next piece.
pub struct Unblocked {
    pieces: Receiver<IoResult<Vec<u8>>>,
    piece: Cursor<Vec<u8>>,
}

impl Unblocked {
    pub fn new(mut source: impl Read + Send + 'static) -> Self {
        let (sender, pieces) = sync_channel(16);
        std::thread::spawn(move || {
            let mut buffer = [0; 8192];
            loop {
                let piece = match source.read(&mut buffer) {
                    Ok(0) => return,
                    Ok(length) => Ok(buffer[..length].to_vec()),
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) => Err(error),
                };
                let failed = piece.is_err();
                if sender.send(piece).is_err() || failed {
                    return;
                }
            }
        });
        Self {
            pieces,
            piece: Cursor::default(),
        }
    }
}

impl Read for Unblocked {
    fn read(&mut self, buffer: &mut [u8]) -> IoResult<usize> {
        if self.piece.position() == self.piece.get_ref().len() as u64 {
            match self.pieces.recv_timeout(POLL) {
                Ok(piece) => self.piece = Cursor::new(piece?),
                Err(RecvTimeoutError::Timeout) => return Err(ErrorKind::WouldBlock.into()),
                Err(RecvTimeoutError::Disconnected) => return Ok(0),
            }
        }
        self.piece.read(buffer)
    }
}

/// A program that answers with one JSON object per line. It ends when this is
/// dropped.
pub struct Program {
    // Dropped in this order: the folder can go only once the program ended.
    _child: Running,
    questions: Option<Sender<String>>,
    output: BufReader<Unblocked>,
    complaints: Unblocked,
    folder: Folder,
}

impl Program {
    pub fn start(mut command: Command, folder: Folder) -> Result<Self, String> {
        // With a key in reach these programs may bill it instead of the plan.
        for name in ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"] {
            command.env_remove(name);
        }
        for name in ["OPENAI_API_KEY", "CODEX_API_KEY", "MISTRAL_API_KEY"] {
            command.env_remove(name);
        }
        for name in ["ECHO_CLAUDE_KEY", "ECHO_OPENAI_KEY", "ECHO_CLOUD_KEY"] {
            command.env_remove(name);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = Running::new(
            command
                .current_dir(&folder.0)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| format!("could not start it: {error}"))?,
        );
        let mut stdin = child.child.stdin.take().expect("stdin is piped");
        let (questions, asked) = channel::<String>();
        std::thread::spawn(move || {
            for question in asked {
                if stdin.write_all(question.as_bytes()).is_err() {
                    return;
                }
            }
        });
        let complaints = Unblocked::new(child.child.stderr.take().expect("stderr is piped"));
        let output = Unblocked::new(child.child.stdout.take().expect("stdout is piped"));
        Ok(Self {
            _child: child,
            questions: Some(questions),
            output: BufReader::new(output),
            complaints,
            folder,
        })
    }

    /// The folder it runs in.
    pub fn folder(&self) -> &Path {
        &self.folder.0
    }

    pub fn ask(&self, question: String) {
        // A program that ended says so in `answer`.
        if let Some(questions) = &self.questions {
            let _ = questions.send(question);
        }
    }

    /// Ends its input. Some programs start to answer only then.
    pub fn no_more_questions(&mut self) {
        self.questions = None;
    }

    /// Reads until `on_event` says that the answer is complete. `go_on` may
    /// stop it with an error at any moment.
    pub fn answer(
        &mut self,
        timeout: Duration,
        go_on: &dyn Fn() -> Result<(), String>,
        on_event: &mut dyn FnMut(&Value) -> Result<bool, String>,
    ) -> Result<(), String> {
        let started = Instant::now();
        let mut line = Vec::new();
        let mut total = 0;
        loop {
            go_on()?;
            if started.elapsed() >= timeout {
                return Err("it took too long to answer".into());
            }
            match self.output.read_until(b'\n', &mut line) {
                Ok(0) if line.is_empty() => return Err(last_line(&mut self.complaints)),
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => continue,
                Err(_) => return Err("its answer could not be read".into()),
            }
            total += line.len();
            if total > MAX_OUTPUT_BYTES {
                return Err("its answer is too long".into());
            }
            // Anything that is not JSON is a notice, never part of the answer.
            if let Ok(event) = serde_json::from_slice(&line) {
                if on_event(&event)? {
                    return Ok(());
                }
            }
            line.clear();
        }
    }
}

/// An error message from outside, short and on one line.
pub fn words_of(message: &Value) -> String {
    short(message.as_str().unwrap_or("it reported an error"))
}

fn short(message: &str) -> String {
    let words = message.split_whitespace().collect::<Vec<_>>().join(" ");
    words.chars().take(200).collect()
}

/// The last thing a program that gave no answer said.
fn last_line(complaints: &mut Unblocked) -> String {
    let mut said = Vec::new();
    let mut buffer = [0; 4096];
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(1) && said.len() < 64 * 1024 {
        match complaints.read(&mut buffer) {
            Ok(0) => break,
            Ok(length) => said.extend_from_slice(&buffer[..length]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(_) => break,
        }
    }
    let said = String::from_utf8_lossy(&said).into_owned();
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    short(last.unwrap_or("it ended without an answer"))
}

/// Looks only in the folders of PATH and in the usual install folder of these
/// programs, never in the current folder.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let own = home.map(|home| PathBuf::from(home).join(".local").join("bin"));
    find_in(name, std::env::var_os("PATH").as_deref(), own)
}

fn find_in(name: &str, path: Option<&OsStr>, own: Option<PathBuf>) -> Option<PathBuf> {
    // npm installs a .cmd script.
    let endings: &[&str] = match Path::new(name).extension() {
        Some(_) => &[""],
        None if cfg!(windows) => &[".exe", ".cmd"],
        None => &[""],
    };
    std::env::split_paths(path.unwrap_or_default())
        .chain(own)
        .filter(|folder| folder.is_absolute())
        .flat_map(|folder| {
            endings
                .iter()
                .map(move |e| folder.join(format!("{name}{e}")))
        })
        .find(|file| file.is_file())
}

/// A new, empty folder for one program. It goes away with the program.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Result<Self, String> {
        let mut random = [0; 8];
        getrandom::fill(&mut random).map_err(|error| error.to_string())?;
        let name = format!("lyfeos-echo-{:016x}", u64::from_le_bytes(random));
        let path = std::env::temp_dir().join(name);
        #[cfg_attr(windows, allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
            .create(&path)
            .map_err(|error| format!("could not make a folder for the question: {error}"))?;
        Ok(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let path = self.0.join(name);
        std::fs::write(&path, bytes)
            .map_err(|error| format!("could not write the question: {error}"))?;
        Ok(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // The picture first: Windows keeps a folder that a program still uses.
        let _ = std::fs::remove_file(self.0.join("screen.jpg"));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Ends the program when the answer is complete, stopped or late.
struct Running {
    child: Child,
    #[cfg(windows)]
    _job: Option<job::Job>,
}

impl Running {
    fn new(child: Child) -> Self {
        Self {
            #[cfg(windows)]
            _job: job::Job::around(&child),
            child,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// npm's .cmd scripts start the real program as a child of theirs, so ending
/// the script alone would leave it running. Closing the job ends them all.
#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects as jobs;

    pub struct Job(HANDLE);

    // SAFETY: a job handle may be used and closed from any thread.
    unsafe impl Send for Job {}

    impl Job {
        pub fn around(child: &Child) -> Option<Self> {
            unsafe {
                let job = jobs::CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let job = Self(job);
                let mut limits = jobs::JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = jobs::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set = jobs::SetInformationJobObject(
                    job.0,
                    jobs::JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                );
                let inside = jobs::AssignProcessToJobObject(job.0, child.as_raw_handle());
                (set != 0 && inside != 0).then_some(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_found_only_in_the_folders_of_path() {
        let folder = Folder::new().unwrap();
        let file = if cfg!(windows) { "tool.cmd" } else { "tool" };
        let program = folder.write(file, b"").unwrap();
        let path = std::env::join_paths([Path::new("."), &folder.0]).unwrap();
        assert_eq!(find_in("tool", Some(&path), None), Some(program.clone()));
        assert_eq!(find_in("other", Some(&path), None), None);
        assert_eq!(find_in("tool", Some(OsStr::new(".")), None), None);
        assert_eq!(
            find_in("tool", None, Some(folder.0.clone())),
            Some(program.clone())
        );
        drop(folder);
        assert!(!program.exists());
    }
}
