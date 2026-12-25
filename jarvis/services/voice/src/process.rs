use crate::audio::CancellationToken;
use crate::process_tree::ProcessTree;
use crate::resources::{ResourceSampler, ResourceUsage};
use std::fmt::{Display, Formatter};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(crate) enum ProcessError {
    Spawn(String),
    Wait(String),
    Timeout(Duration),
    Cancelled,
}

impl Display for ProcessError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(message) | Self::Wait(message) => f.write_str(message),
            Self::Timeout(duration) => write!(f, "process exceeded {} ms", duration.as_millis()),
            Self::Cancelled => write!(f, "cancelled"),
        }
    }
}

pub(crate) struct CommandOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub resources: ResourceUsage,
}

pub(crate) fn run_command(
    executable: &Path,
    arguments: &[String],
    cancel: &CancellationToken,
    timeout: Duration,
) -> Result<CommandOutput, ProcessError> {
    let mut command = Command::new(executable);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = ProcessTree::spawn(&mut command).map_err(|error| {
        ProcessError::Spawn(format!(
            "failed to start {}: {error}",
            executable.display()
        ))
    })?;
    let stdout = child.stdout.take().map(|pipe| {
        thread::spawn(move || read_capped(pipe))
    });
    let stderr = child.stderr.take().map(|pipe| {
        thread::spawn(move || read_capped(pipe))
    });
    let started = Instant::now();
    let mut resource_sampler = ResourceSampler::new("child-process-tree-sampled");
    resource_sampler.sample(child.id());
    let mut failure = None;
    let status = loop {
        resource_sampler.sample(child.id());
        if cancel.is_cancelled() {
            child.kill();
            failure = Some(ProcessError::Cancelled);
            break child.wait().ok();
        }
        if started.elapsed() >= timeout {
            child.kill();
            failure = Some(ProcessError::Timeout(timeout));
            break child.wait().ok();
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(error) => {
                child.kill();
                let _ = child.wait();
                failure = Some(ProcessError::Wait(format!(
                    "failed to wait for {}: {error}",
                    executable.display()
                )));
                break None;
            }
        }
    };
    if let Some(error) = failure {
        return Err(error);
    }
    let stdout = join_output(stdout);
    let stderr = join_output(stderr);
    let status = status.ok_or_else(|| {
        ProcessError::Wait(format!("process status unavailable: {}", executable.display()))
    })?;
    Ok(CommandOutput {
        status,
        stdout,
        stderr,
        resources: resource_sampler.finish(),
    })
}

fn read_capped(mut reader: impl Read) -> std::io::Result<Vec<u8>> {
    const CAPACITY: usize = 1024 * 1024;
    let mut retained = Vec::new();
    let mut buffer = [0_u8; 8192];
    let mut truncated = false;
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        let remaining = CAPACITY.saturating_sub(retained.len());
        if remaining > 0 {
            let retained_count = count.min(remaining);
            retained.extend_from_slice(&buffer[..retained_count]);
        }
        if count > remaining {
            truncated = true;
        }
    }
    if truncated {
        retained.extend_from_slice(b"\n[output truncated]");
    }
    Ok(retained)
}

fn join_output(handle: Option<thread::JoinHandle<std::io::Result<Vec<u8>>>>) -> Vec<u8> {
    handle
        .and_then(|handle| handle.join().ok())
        .and_then(|result| result.ok())
        .unwrap_or_default()
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

pub(crate) struct TempDirectory {
    path: PathBuf,
}

impl TempDirectory {
    pub(crate) fn new() -> std::io::Result<Self> {
        let base = std::env::temp_dir();
        for _ in 0..100 {
            let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("lyfe-voice-{}-{counter}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
                    }
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not allocate a unique temporary directory",
        ))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
