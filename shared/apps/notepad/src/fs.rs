//! File-system abstraction so the core can be tested with a fake backend
//! that injects failures (torn writes, denied renames, disappearing files).
//!
//! [`RealFs`] is the production backend. Every write that must be crash-safe
//! goes through [`FsBackend::write_atomic`]: write a temporary file in the
//! same directory, `sync_all`, then atomically replace the target. On Windows
//! the replace uses `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING |
//! MOVEFILE_WRITE_THROUGH`; on Unix it uses `rename(2)`, which already
//! replaces.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Metadata the core needs for change detection and lazy loading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMeta {
    pub len_bytes: u64,
    /// Milliseconds since the Unix epoch. `0` when the backend cannot
    /// provide a modification time.
    pub modified_ms: u64,
}

/// The file-system surface the editor and vault use. All paths are absolute
/// or vault-relative as documented per method; the fake backend mirrors the
/// same rules.
pub trait FsBackend: Send + Sync {
    /// Length and modification time of a file.
    fn meta(&self, path: &Path) -> io::Result<FileMeta>;
    /// Read up to `len` bytes starting at `offset`. Short reads at EOF are
    /// returned as a shorter vector.
    fn read_at(&self, path: &Path, offset: u64, len: usize) -> io::Result<Vec<u8>>;
    /// Read a whole file.
    fn read_all(&self, path: &Path) -> io::Result<Vec<u8>> {
        let meta = self.meta(path)?;
        self.read_at(path, 0, meta.len_bytes as usize)
    }
    /// Atomically replace `path` with `data` (temp file + sync + replace).
    /// The previous content must survive any failure before the replace.
    fn write_atomic(&self, path: &Path, data: &[u8]) -> io::Result<()>;
    fn write_new(&self, path: &Path, data: &[u8]) -> io::Result<()>;
    /// Rename (move) a file. Must not overwrite an existing target.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Copy a file, failing if the target exists.
    fn copy(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Delete a file. Only ever called for files the app created itself
    /// (autosave temp files, conflict copies after explicit user consent).
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    /// Create a directory and its parents.
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;
    /// List the entries of a directory (full paths), unsorted.
    fn list_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>>;
    /// Whether a path exists (file or directory).
    fn exists(&self, path: &Path) -> bool;
    /// Whether a path is a regular file.
    fn is_file(&self, path: &Path) -> bool;
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Unique temp path next to `target`, so the final replace stays on the same
/// volume (a rename across volumes is not atomic).
pub fn temp_path_for(target: &Path) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let name = target
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "notepad".to_string());
    target.with_file_name(format!(".{name}.{pid}.{nanos}.{n}.tmp"))
}

/// Production backend built on `std::fs`.
pub struct RealFs;

impl RealFs {
    pub fn new() -> Self {
        Self
    }
}

impl Default for RealFs {
    fn default() -> Self {
        Self::new()
    }
}

fn modified_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(not(windows))]
fn replace_file(temp: &Path, target: &Path) -> io::Result<()> {
    fs::rename(temp, target)
}

#[cfg(windows)]
fn replace_file(temp: &Path, target: &Path) -> io::Result<()> {
    // std::fs::rename does not replace an existing file on Windows, so use
    // MoveFileExW with replace + write-through for a crash-safe replace.
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    type Bool = i32;
    type Handle = *mut c_void;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    extern "system" {
        fn MoveFileExW(existing: *const u16, replacement: *const u16, flags: u32) -> Bool;
        fn GetLastError() -> u32;
    }
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain(Some(0)).collect() };
    let from = wide(temp);
    let to = wide(target);
    // SAFETY: both pointers are NUL-terminated UTF-16 buffers that outlive
    // the call; MoveFileExW does not retain them.
    let ok = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: GetLastError takes no arguments and has no preconditions.
    let code = unsafe { GetLastError() };
    let _ = Handle::default();
    Err(io::Error::other(format!(
        "MoveFileExW failed with error {code}"
    )))
}

impl FsBackend for RealFs {
    fn meta(&self, path: &Path) -> io::Result<FileMeta> {
        let m = fs::metadata(path)?;
        Ok(FileMeta {
            len_bytes: m.len(),
            modified_ms: modified_ms(&m),
        })
    }

    fn read_at(&self, path: &Path, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        use io::{Read, Seek, SeekFrom};
        let mut f = fs::File::open(path)?;
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; len];
        let mut read = 0usize;
        while read < len {
            match f.read(&mut buf[read..]) {
                Ok(0) => break,
                Ok(n) => read += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        buf.truncate(read);
        Ok(buf)
    }

    fn write_atomic(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        use io::Write;
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let temp = temp_path_for(path);
        let result = (|| -> io::Result<()> {
            let mut f = fs::File::create(&temp)?;
            f.write_all(data)?;
            f.sync_all()?;
            drop(f);
            replace_file(&temp, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    fn write_new(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        use io::Write;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut created = false;
        let result = (|| -> io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            created = true;
            file.write_all(data)?;
            file.sync_all()?;
            Ok(())
        })();
        if result.is_err() && created {
            let _ = fs::remove_file(path);
        }
        result
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if to.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("rename target exists: {}", to.display()),
            ));
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(from, to)
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        if to.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("copy target exists: {}", to.display()),
            ));
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(from, to)?;
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(path)? {
            out.push(entry?.path());
        }
        Ok(out)
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}
