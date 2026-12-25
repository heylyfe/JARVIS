//! How apps share a file: one saves at a time, and a save is whole or not there.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);
/// A save takes milliseconds, but a slow disk with several apps saving at
/// once can take longer. After this, the other app has likely hung.
const PATIENCE: Duration = Duration::from_secs(15);

/// How long a reader may be in the way of a save.
#[cfg(windows)]
const READER: Duration = Duration::from_secs(1);
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;

/// Whoever holds it is the only app that may change the file. The system frees
/// it when the app ends, also after a crash. The lock is a file of its own,
/// because the real one is replaced on every save.
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

impl Lock {
    /// Waits for the app that holds it, but not for ever.
    pub fn of(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut name = OsString::from(path);
        name.push(".lock");
        let file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(name)?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(TryLockError::Error(error)) => return Err(error),
                Err(TryLockError::WouldBlock) if start.elapsed() < PATIENCE => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "another app is saving and does not finish",
                    ))
                }
            }
        }
    }
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let temporary = sibling_path(path, "tmp");
    let result = write_new_file(&temporary, bytes).and_then(|_| replace_file(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn sibling_path(path: &Path, kind: &str) -> PathBuf {
    let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let mut name = path
        .file_name()
        .unwrap_or_else(|| OsStr::new("config.json"))
        .to_os_string();
    name.push(format!(".{kind}.{}.{id}", std::process::id()));
    path.with_file_name(name)
}

fn write_new_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(unix)]
fn replace_file(temporary: &Path, path: &Path) -> io::Result<()> {
    fs::rename(temporary, path)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::File::open(parent)?.sync_all()?;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file(temporary: &Path, path: &Path) -> io::Result<()> {
    // std's rename replaces the target in one step on Windows
    // (MOVEFILE_REPLACE_EXISTING). Moving the old file aside first left a
    // window where a crash lost the file and the next load saw no settings.
    let start = Instant::now();
    loop {
        match fs::rename(temporary, path) {
            // Another app reads the old file at this moment.
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied
                    || error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) =>
            {
                if start.elapsed() > READER {
                    return Err(error);
                }
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn replace_file(_temporary: &Path, _path: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "file replacement is unsupported on this platform",
    ))
}
