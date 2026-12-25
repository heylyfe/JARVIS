//! In-memory [`FsBackend`] used by tests and benchmarks.
//!
//! The fake supports failure injection (fail the next N atomic writes,
//! renames or reads), a read log (to prove large files are loaded lazily),
//! direct out-of-band manipulation (to simulate another program such as
//! Obsidian editing a vault file), and a logical clock so modification
//! times are deterministic.

use crate::fs::{FileMeta, FsBackend};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

/// A scheduled failure for the fake backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The next `n` atomic writes fail after the temp file was written,
    /// leaving the original untouched and a torn temp file behind.
    AtomicWriteTimes(usize),
    /// The next `n` renames fail.
    RenameTimes(usize),
    /// The next `n` reads of any file fail.
    ReadTimes(usize),
    /// The next `n` reads of this specific path fail.
    ReadPathTimes(PathBuf, usize),
}

#[derive(Debug, Default)]
struct Inner {
    files: HashMap<PathBuf, Vec<u8>>,
    dirs: HashSet<PathBuf>,
    modified: HashMap<PathBuf, u64>,
    clock: u64,
    failures: Vec<Failure>,
    read_log: Vec<(PathBuf, u64, usize)>,
    /// Temp files left behind by failed atomic writes (torn writes).
    temp_files: HashMap<PathBuf, Vec<u8>>,
}

/// In-memory file system with failure injection. Clone shares the same
/// underlying store, so a "crashed" app instance and its replacement see
/// the same files.
#[derive(Debug, Default)]
pub struct FakeFs {
    inner: Mutex<Inner>,
}

/// The fake disk has no drives: on Windows `C:/note.md` and `/note.md` are the
/// same file here, so tests can write paths one way everywhere.
fn key(path: &Path) -> PathBuf {
    path.components()
        .filter(|part| !matches!(part, Component::Prefix(_)))
        .collect()
}

impl FakeFs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Schedule a failure.
    pub fn fail(&self, failure: Failure) {
        self.inner.lock().unwrap().failures.push(failure);
    }

    /// All reads so far as `(path, offset, len)`, for lazy-load assertions.
    pub fn read_log(&self) -> Vec<(PathBuf, u64, usize)> {
        self.inner.lock().unwrap().read_log.clone()
    }

    pub fn clear_read_log(&self) {
        self.inner.lock().unwrap().read_log.clear();
    }

    /// Total bytes read so far.
    pub fn bytes_read(&self) -> u64 {
        self.inner
            .lock()
            .unwrap()
            .read_log
            .iter()
            .map(|(_, _, len)| *len as u64)
            .sum()
    }

    /// Write a file directly, as another program would (no failure
    /// schedule, bumps the logical clock). Used to simulate external edits.
    pub fn put_file_direct(&self, path: &Path, data: &[u8]) {
        let path = &key(path);
        let mut inner = self.inner.lock().unwrap();
        inner.clock += 1;
        let clock = inner.clock;
        inner.files.insert(path.to_path_buf(), data.to_vec());
        inner.modified.insert(path.to_path_buf(), clock);
        if let Some(parent) = path.parent() {
            inner.dirs.insert(parent.to_path_buf());
        }
    }

    /// Delete a file directly, as another program would.
    pub fn delete_direct(&self, path: &Path) {
        let path = &key(path);
        let mut inner = self.inner.lock().unwrap();
        inner.files.remove(path);
        inner.modified.remove(path);
    }

    /// Force a modification time (logical clock value).
    pub fn set_modified(&self, path: &Path, modified_ms: u64) {
        let path = &key(path);
        self.inner
            .lock()
            .unwrap()
            .modified
            .insert(path.to_path_buf(), modified_ms);
    }

    /// Paths of torn temp files left by failed atomic writes.
    pub fn temp_files(&self) -> Vec<PathBuf> {
        self.inner
            .lock()
            .unwrap()
            .temp_files
            .keys()
            .cloned()
            .collect()
    }

    /// All tracked file paths.
    pub fn file_paths(&self) -> Vec<PathBuf> {
        self.inner.lock().unwrap().files.keys().cloned().collect()
    }

    fn take_failure(inner: &mut Inner, kind: &str, path: &Path) -> Option<Failure> {
        let pos = inner.failures.iter().position(|f| match (f, kind) {
            (Failure::AtomicWriteTimes(_), "write") => true,
            (Failure::RenameTimes(_), "rename") => true,
            (Failure::ReadTimes(_), "read") => true,
            (Failure::ReadPathTimes(p, _), "read") => key(p) == path,
            _ => false,
        });
        pos.map(|i| inner.failures.remove(i))
    }

    fn decrement(failure: Failure) -> Option<Failure> {
        match failure {
            Failure::AtomicWriteTimes(n) if n > 1 => Some(Failure::AtomicWriteTimes(n - 1)),
            Failure::RenameTimes(n) if n > 1 => Some(Failure::RenameTimes(n - 1)),
            Failure::ReadTimes(n) if n > 1 => Some(Failure::ReadTimes(n - 1)),
            Failure::ReadPathTimes(p, n) if n > 1 => Some(Failure::ReadPathTimes(p, n - 1)),
            _ => None,
        }
    }
}

impl FsBackend for FakeFs {
    fn meta(&self, path: &Path) -> io::Result<FileMeta> {
        let path = &key(path);
        let inner = self.inner.lock().unwrap();
        match inner.files.get(path) {
            Some(data) => Ok(FileMeta {
                len_bytes: data.len() as u64,
                modified_ms: inner.modified.get(path).copied().unwrap_or(0),
            }),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("not found: {}", path.display()),
            )),
        }
    }

    fn read_at(&self, path: &Path, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let path = &key(path);
        let mut inner = self.inner.lock().unwrap();
        inner.read_log.push((path.to_path_buf(), offset, len));
        if let Some(f) = Self::take_failure(&mut inner, "read", path) {
            if let Some(rest) = Self::decrement(f) {
                inner.failures.push(rest);
            }
            return Err(io::Error::other("injected read failure"));
        }
        match inner.files.get(path) {
            Some(data) => {
                let start = offset as usize;
                if start >= data.len() {
                    return Ok(Vec::new());
                }
                let end = (start + len).min(data.len());
                Ok(data[start..end].to_vec())
            }
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("not found: {}", path.display()),
            )),
        }
    }

    fn write_atomic(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let path = &key(path);
        let mut inner = self.inner.lock().unwrap();
        if let Some(f) = Self::take_failure(&mut inner, "write", path) {
            if let Some(rest) = Self::decrement(f) {
                inner.failures.push(rest);
            }
            // Simulate a torn write: the temp file exists, the target is
            // untouched.
            inner
                .temp_files
                .insert(crate::fs::temp_path_for(path), data.to_vec());
            return Err(io::Error::other("injected atomic write failure"));
        }
        inner.clock += 1;
        let clock = inner.clock;
        inner.files.insert(path.to_path_buf(), data.to_vec());
        inner.modified.insert(path.to_path_buf(), clock);
        if let Some(parent) = path.parent() {
            inner.dirs.insert(parent.to_path_buf());
        }
        Ok(())
    }

    fn write_new(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let path = &key(path);
        let mut inner = self.inner.lock().unwrap();
        if inner.files.contains_key(path) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "target exists",
            ));
        }
        inner.clock += 1;
        let clock = inner.clock;
        inner.files.insert(path.to_path_buf(), data.to_vec());
        inner.modified.insert(path.to_path_buf(), clock);
        if let Some(parent) = path.parent() {
            inner.dirs.insert(parent.to_path_buf());
        }
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (&key(from), &key(to));
        let mut inner = self.inner.lock().unwrap();
        if let Some(f) = Self::take_failure(&mut inner, "rename", from) {
            if let Some(rest) = Self::decrement(f) {
                inner.failures.push(rest);
            }
            return Err(io::Error::other("injected rename failure"));
        }
        if inner.files.contains_key(to) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "target exists",
            ));
        }
        match inner.files.remove(from) {
            Some(data) => {
                inner.clock += 1;
                let clock = inner.clock;
                inner.files.insert(to.to_path_buf(), data);
                let modified = inner.modified.remove(from).unwrap_or(0);
                inner.modified.insert(to.to_path_buf(), clock.max(modified));
                if let Some(parent) = to.parent() {
                    inner.dirs.insert(parent.to_path_buf());
                }
                Ok(())
            }
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "rename source missing",
            )),
        }
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (&key(from), &key(to));
        let mut inner = self.inner.lock().unwrap();
        if inner.files.contains_key(to) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "target exists",
            ));
        }
        match inner.files.get(from) {
            Some(data) => {
                let data = data.clone();
                inner.clock += 1;
                let clock = inner.clock;
                inner.files.insert(to.to_path_buf(), data);
                inner.modified.insert(to.to_path_buf(), clock);
                if let Some(parent) = to.parent() {
                    inner.dirs.insert(parent.to_path_buf());
                }
                Ok(())
            }
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "copy source missing",
            )),
        }
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let path = &key(path);
        let mut inner = self.inner.lock().unwrap();
        inner.temp_files.remove(path);
        match inner.files.remove(path) {
            Some(_) => {
                inner.modified.remove(path);
                Ok(())
            }
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "remove target missing",
            )),
        }
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        let path = &key(path);
        let mut inner = self.inner.lock().unwrap();
        let mut cur = Some(path.as_path());
        while let Some(p) = cur {
            inner.dirs.insert(p.to_path_buf());
            cur = p.parent();
        }
        Ok(())
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let path = &key(path);
        let inner = self.inner.lock().unwrap();
        if !inner.dirs.contains(path) && !inner.files.keys().any(|f| f.parent() == Some(path)) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("dir not found: {}", path.display()),
            ));
        }
        let mut out: Vec<PathBuf> = inner
            .files
            .keys()
            .filter(|f| f.parent() == Some(path))
            .cloned()
            .collect();
        out.extend(
            inner
                .dirs
                .iter()
                .filter(|d| d.parent() == Some(path) && *d != path)
                .cloned(),
        );
        Ok(out)
    }

    fn exists(&self, path: &Path) -> bool {
        let path = &key(path);
        let inner = self.inner.lock().unwrap();
        inner.files.contains_key(path) || inner.dirs.contains(path)
    }

    fn is_file(&self, path: &Path) -> bool {
        let path = &key(path);
        self.inner.lock().unwrap().files.contains_key(path)
    }
}
