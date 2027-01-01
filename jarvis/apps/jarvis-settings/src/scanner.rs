//! Model folder scanning and the GGUF header check.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::settings::JarvisSettings;
use crate::storage::human_bytes;

const MAX_FILES: usize = 500;
const MAX_DEPTH: usize = 6;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportedModel {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub format: String,
    pub version: u32,
    pub tensor_count: u64,
    pub metadata_count: u64,
    pub added_from: PathBuf,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ScanFinding {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: u64,
    pub size_text: String,
    pub ok: bool,
    pub format: String,
    pub version: Option<u32>,
    pub tensor_count: Option<u64>,
    pub metadata_count: Option<u64>,
    pub problem: Option<String>,
    pub already_imported: bool,
    pub in_models_folder: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ScanReport {
    pub folder: PathBuf,
    /// `.gguf` files checked.
    pub scanned_files: usize,
    /// True when the scan stopped at the file cap.
    pub truncated: bool,
    pub findings: Vec<ScanFinding>,
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GgufInfo {
    pub version: u32,
    pub tensor_count: u64,
    pub metadata_count: u64,
    pub size_bytes: u64,
}

/// The identity fields of a GGUF header: what the model says it is. Used only
/// when a catalog file has the right size but may hold another model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct GgufIdentity {
    architecture: Option<String>,
    name: Option<String>,
    basename: Option<String>,
    size_label: Option<String>,
}

impl GgufIdentity {
    fn is_empty(&self) -> bool {
        self.architecture.is_none()
            && self.name.is_none()
            && self.basename.is_none()
            && self.size_label.is_none()
    }

    fn text(&self) -> String {
        [&self.architecture, &self.name, &self.basename, &self.size_label]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn label(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(name) = &self.name {
            parts.push(name.clone());
        } else if let Some(basename) = &self.basename {
            parts.push(basename.clone());
        }
        for extra in [&self.architecture, &self.size_label].into_iter().flatten() {
            if !parts.iter().any(|part| part.eq_ignore_ascii_case(extra)) {
                parts.push(extra.clone());
            }
        }
        if parts.is_empty() {
            "another model".to_string()
        } else {
            parts.join(" / ")
        }
    }
}

const IDENTITY_KEYS: [&str; 4] = [
    "general.architecture",
    "general.name",
    "general.basename",
    "general.size_label",
];
/// Identity metadata sits at the start of the GGUF file. This cap keeps a
/// damaged file from making the scan read forever.
const MAX_IDENTITY_BYTES: u64 = 1024 * 1024;

fn take_bytes(file: &mut File, read: &mut u64, limit: u64, bytes: &mut [u8]) -> bool {
    if *read + bytes.len() as u64 > limit {
        return false;
    }
    if file.read_exact(bytes).is_err() {
        return false;
    }
    *read += bytes.len() as u64;
    true
}

fn read_u32(file: &mut File, read: &mut u64, limit: u64) -> Option<u32> {
    let mut bytes = [0u8; 4];
    take_bytes(file, read, limit, &mut bytes).then(|| u32::from_le_bytes(bytes))
}

fn read_gguf_string(file: &mut File, read: &mut u64, limit: u64) -> Option<String> {
    let mut length = [0u8; 8];
    if !take_bytes(file, read, limit, &mut length) {
        return None;
    }
    let length = u64::from_le_bytes(length);
    if length > 1024 || *read + length > limit {
        return None;
    }
    let mut bytes = vec![0u8; length as usize];
    if !take_bytes(file, read, limit, &mut bytes) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn skip_gguf_value(file: &mut File, read: &mut u64, limit: u64, kind: u32, depth: u32) -> bool {
    let fixed = match kind {
        0 | 1 | 7 => 1usize,
        2 | 3 => 2,
        4 | 5 | 6 => 4,
        10 | 11 | 12 => 8,
        8 => {
            let mut length = [0u8; 8];
            if !take_bytes(file, read, limit, &mut length) {
                return false;
            }
            let mut left = u64::from_le_bytes(length);
            if *read + left > limit {
                return false;
            }
            let mut buffer = [0u8; 1024];
            while left > 0 {
                let chunk = left.min(buffer.len() as u64) as usize;
                if !take_bytes(file, read, limit, &mut buffer[..chunk]) {
                    return false;
                }
                left -= chunk as u64;
            }
            return true;
        }
        9 => {
            if depth >= 2 {
                return false;
            }
            let Some(element) = read_u32(file, read, limit) else {
                return false;
            };
            let mut count = [0u8; 8];
            if !take_bytes(file, read, limit, &mut count) {
                return false;
            }
            let count = u64::from_le_bytes(count);
            if count > 256 {
                return false;
            }
            for _ in 0..count {
                if !skip_gguf_value(file, read, limit, element, depth + 1) {
                    return false;
                }
            }
            return true;
        }
        _ => return false,
    };
    let mut bytes = vec![0u8; fixed];
    take_bytes(file, read, limit, &mut bytes)
}

/// Reads the first GGUF metadata entries for the model's identity. Best effort:
/// unusual or cut metadata just yields no identity, so the header and size
/// checks still decide on their own.
fn read_gguf_identity(path: &Path) -> Option<GgufIdentity> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let limit = length.min(MAX_IDENTITY_BYTES);
    let mut read = 0u64;
    let mut header = [0u8; 24];
    if !take_bytes(&mut file, &mut read, limit, &mut header) {
        return None;
    }
    if &header[0..4] != b"GGUF" {
        return None;
    }
    let metadata_count = u64::from_le_bytes(header[16..24].try_into().ok()?);
    let mut identity = GgufIdentity::default();
    for _ in 0..metadata_count.min(64) {
        let Some(key) = read_gguf_string(&mut file, &mut read, limit) else {
            break;
        };
        let Some(kind) = read_u32(&mut file, &mut read, limit) else {
            break;
        };
        if IDENTITY_KEYS.contains(&key.as_str()) && kind == 8 {
            let Some(value) = read_gguf_string(&mut file, &mut read, limit) else {
                break;
            };
            match key.as_str() {
                "general.architecture" => identity.architecture = Some(value),
                "general.name" => identity.name = Some(value),
                "general.basename" => identity.basename = Some(value),
                "general.size_label" => identity.size_label = Some(value),
                _ => {}
            }
        } else if !skip_gguf_value(&mut file, &mut read, limit, kind, 0) {
            break;
        }
    }
    (!identity.is_empty()).then_some(identity)
}

/// A size-like part of a match keyword, such as `0.6b`, `1.7b` or `12b`.
fn is_size_token(text: &str) -> bool {
    let Some(number) = text.strip_suffix('b') else {
        return false;
    };
    !number.is_empty()
        && number
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '.')
        && number.chars().any(|ch| ch.is_ascii_digit())
}

/// A catalog file with the exact listed size can still hold another model.
/// The GGUF metadata says what the file is; flag only a clear contradiction.
fn wrong_model_problem(
    identity: &GgufIdentity,
    model_name: &str,
    keywords: &[&str],
) -> Option<String> {
    let text = identity.text().to_ascii_lowercase();
    if text.trim().is_empty() {
        return None;
    }
    let family_match = keywords.iter().any(|keyword| {
        keyword
            .split('+')
            .filter(|part| !is_size_token(part))
            .all(|part| text.contains(&part.to_ascii_lowercase()))
    });
    let expected_sizes: Vec<String> = keywords
        .iter()
        .flat_map(|keyword| keyword.split('+'))
        .filter(|part| is_size_token(part))
        .map(|part| part.to_ascii_lowercase())
        .collect();
    let found_sizes: Vec<String> = text
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.'))
        .filter(|token| is_size_token(token))
        .map(str::to_string)
        .collect();
    let wrong_size = !expected_sizes.is_empty()
        && !found_sizes.is_empty()
        && !found_sizes
            .iter()
            .any(|found| expected_sizes.iter().any(|expected| expected == found));
    if family_match && !wrong_size {
        return None;
    }
    Some(format!(
        "The GGUF metadata says this is {} ({}), not {}. The file has the right size but holds a different model.",
        identity.label(),
        identity.text(),
        model_name
    ))
}

/// Removes the Windows `\\?\` prefix that `canonicalize` adds.
pub fn clean_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

fn canonical(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok().map(|p| clean_path(&p))
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (canonical(a), canonical(b)) {
        (Some(a), Some(b)) => {
            if cfg!(windows) {
                a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
            } else {
                a == b
            }
        }
        _ => a == b,
    }
}

/// Checks a GGUF file's format, version, header counts and size.
pub fn inspect_gguf(path: &Path) -> Result<GgufInfo, String> {
    let metadata = fs::metadata(path).map_err(|error| format!("Cannot read file: {error}"))?;
    if !metadata.is_file() {
        return Err("Not a regular file.".to_string());
    }
    let size = metadata.len();
    if size < 24 {
        return Err(format!(
            "File is only {} bytes; too small to hold a GGUF header.",
            size
        ));
    }
    let mut file = File::open(path).map_err(|error| format!("Cannot open file: {error}"))?;
    let mut header = [0u8; 24];
    file.read_exact(&mut header)
        .map_err(|error| format!("Cannot read the header: {error}"))?;
    if &header[0..4] != b"GGUF" {
        return Err(format!(
            "Not a GGUF file: it starts with {:02X?} instead of \"GGUF\".",
            &header[0..4]
        ));
    }
    let version = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    if !(1..=3).contains(&version) {
        return Err(format!(
            "Unsupported GGUF version {version}; Jarvis checks versions 1 to 3."
        ));
    }
    let tensor_count = u64::from_le_bytes(header[8..16].try_into().unwrap());
    let metadata_count = u64::from_le_bytes(header[16..24].try_into().unwrap());
    if tensor_count == 0 {
        return Err("GGUF header lists 0 tensors; this is not a usable model.".to_string());
    }
    // Every tensor record needs at least 24 bytes and every metadata entry at
    // least 12; a file shorter than that is cut off or corrupt.
    let minimum = tensor_count
        .saturating_mul(24)
        .saturating_add(metadata_count.saturating_mul(12))
        .saturating_add(24);
    if size < minimum {
        return Err(format!(
            "Header is cut off: it lists {} tensors and {} metadata entries, which needs at least {} bytes, but the file is {}.",
            tensor_count,
            metadata_count,
            minimum,
            size
        ));
    }
    Ok(GgufInfo {
        version,
        tensor_count,
        metadata_count,
        size_bytes: size,
    })
}

/// Scans a folder recursively for `.gguf` models.
pub fn scan_folder(
    folder: &Path,
    imported: &[ImportedModel],
    models_dir: &Path,
) -> Result<ScanReport, String> {
    scan(folder, imported, models_dir, &[])
}

/// Scans the Jarvis models folder, leaving out the `engines` and `downloads`
/// folders that live beside the model files.
pub fn scan_models_folder(
    folder: &Path,
    imported: &[ImportedModel],
    models_dir: &Path,
) -> Result<ScanReport, String> {
    scan(folder, imported, models_dir, &["engines", "downloads", "speech"])
}

fn scan(
    folder: &Path,
    imported: &[ImportedModel],
    models_dir: &Path,
    skip_top: &[&str],
) -> Result<ScanReport, String> {
    if !folder.exists() {
        return Err(format!("Folder not found: {}", folder.display()));
    }
    if !folder.is_dir() {
        return Err(format!("This is not a folder: {}", folder.display()));
    }
    let folder_clean = canonical(folder).unwrap_or_else(|| folder.to_path_buf());
    let models_clean = canonical(models_dir).unwrap_or_else(|| models_dir.to_path_buf());
    let imported_clean: BTreeSet<PathBuf> = imported
        .iter()
        .filter_map(|model| canonical(&model.path).or_else(|| Some(clean_path(&model.path))))
        .collect();

    let mut files: Vec<PathBuf> = Vec::new();
    let mut unreadable: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(folder.to_path_buf(), 0)];
    let mut truncated = false;
    while let Some((dir, depth)) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) => {
                // The folder the person asked to check must never look empty
                // just because it cannot be read. A nested folder is noted.
                if dir == folder {
                    return Err(format!("Cannot read folder {}: {error}", folder.display()));
                }
                unreadable.push(dir);
                continue;
            }
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else { continue };
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if depth == 0 && skip_top.iter().any(|skip| skip.eq_ignore_ascii_case(&name)) {
                    continue;
                }
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if file_type.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
            {
                if files.len() >= MAX_FILES {
                    truncated = true;
                    continue;
                }
                files.push(path);
            }
        }
    }
    files.sort_by(|a, b| {
        let an = a.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let bn = b.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        an.cmp(&bn).then_with(|| a.cmp(b))
    });

    let mut findings = Vec::with_capacity(files.len());
    for path in &files {
        let clean = canonical(path).unwrap_or_else(|| path.clone());
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let inspected = inspect_gguf(path).map(|info| {
            let size_problem = crate::catalog::catalog_file_size(&name).and_then(
                |(expected_name, expected_size)| {
                    (info.size_bytes != expected_size).then(|| {
                        format!(
                            "Wrong file size for {}: expected {} bytes ({}), found {} bytes ({}). The file is incomplete or damaged.",
                            expected_name,
                            expected_size,
                            human_bytes(expected_size),
                            info.size_bytes,
                            human_bytes(info.size_bytes)
                        )
                    })
                },
            );
            let problem = size_problem.or_else(|| {
                let (model_name, keywords) = crate::catalog::catalog_model_identity(&name)?;
                let identity = read_gguf_identity(path)?;
                wrong_model_problem(&identity, model_name, keywords)
            });
            (info, problem)
        });
        match inspected {
            Ok((info, problem)) => findings.push(ScanFinding {
                path: clean_path(&clean),
                name,
                size_bytes,
                size_text: human_bytes(size_bytes),
                ok: problem.is_none(),
                format: format!("GGUF v{}", info.version),
                version: Some(info.version),
                tensor_count: Some(info.tensor_count),
                metadata_count: Some(info.metadata_count),
                problem,
                already_imported: imported_clean.contains(&clean),
                in_models_folder: clean.starts_with(&models_clean),
            }),
            Err(problem) => findings.push(ScanFinding {
                path: clean_path(&clean),
                name,
                size_bytes,
                size_text: human_bytes(size_bytes),
                ok: false,
                format: "Unknown".to_string(),
                version: None,
                tensor_count: None,
                metadata_count: None,
                problem: Some(problem),
                already_imported: imported_clean.contains(&clean),
                in_models_folder: clean.starts_with(&models_clean),
            }),
        }
    }
    let valid = findings.iter().filter(|finding| finding.ok).count();
    let invalid = findings.len() - valid;
    let mut note = if findings.is_empty() {
        "No .gguf model files found in this folder.".to_string()
    } else {
        let mut note = format!(
            "{} .gguf file{} checked: {} ready to add, {} with a problem.",
            findings.len(),
            if findings.len() == 1 { "" } else { "s" },
            valid,
            invalid
        );
        if truncated {
            note.push_str(&format!(" Only the first {MAX_FILES} files were checked."));
        }
        note
    };
    if !unreadable.is_empty() {
        let names: Vec<String> = unreadable
            .iter()
            .map(|folder| folder.display().to_string())
            .collect();
        note.push_str(&format!(
            " Could not read {} folder{}: {}.",
            unreadable.len(),
            if unreadable.len() == 1 { "" } else { "s" },
            names.join(", ")
        ));
    }
    Ok(ScanReport {
        folder: clean_path(&folder_clean),
        scanned_files: findings.len(),
        truncated,
        findings,
        note,
    })
}

/// True when `path` is inside `folder` (both resolved when possible).
pub fn is_inside(path: &Path, folder: &Path) -> bool {
    let path_clean = canonical(path).unwrap_or_else(|| clean_path(path));
    let folder_clean = canonical(folder).unwrap_or_else(|| clean_path(folder));
    path_clean.starts_with(&folder_clean)
}

/// Adds the valid models found by a scan to the Jarvis settings. Only files
/// inside `folder` are accepted, and each file is checked again first.
pub fn add_imported(
    settings: &mut JarvisSettings,
    folder: &Path,
    paths: &[PathBuf],
) -> Result<Vec<ImportedModel>, String> {
    if !folder.is_dir() {
        return Err(format!("Folder not found: {}", folder.display()));
    }
    let folder_clean = canonical(folder).ok_or_else(|| format!("Cannot read folder: {}", folder.display()))?;
    let mut added = Vec::new();
    for path in paths {
        let resolved = canonical(path).ok_or_else(|| format!("File not found: {}", path.display()))?;
        if !resolved.starts_with(&folder_clean) {
            return Err(format!(
                "{} is not inside the scanned folder. Scan its folder first.",
                path.display()
            ));
        }
        if settings
            .imported_models
            .iter()
            .any(|existing| same_path(&existing.path, &resolved))
        {
            continue;
        }
        if added
            .iter()
            .any(|existing: &ImportedModel| same_path(&existing.path, &resolved))
        {
            continue;
        }
        let info = inspect_gguf(&resolved)
            .map_err(|problem| format!("{}: {problem}", path.display()))?;
        let name = resolved
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| resolved.display().to_string());
        let model = ImportedModel {
            name,
            path: clean_path(&resolved),
            size_bytes: info.size_bytes,
            format: format!("GGUF v{}", info.version),
            version: info.version,
            tensor_count: info.tensor_count,
            metadata_count: info.metadata_count,
            added_from: clean_path(&folder_clean),
        };
        added.push(model);
    }
    settings.imported_models.extend(added.iter().cloned());
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_gguf(version: u32, tensors: u64, metadata: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&version.to_le_bytes());
        bytes.extend_from_slice(&tensors.to_le_bytes());
        bytes.extend_from_slice(&metadata.to_le_bytes());
        bytes.resize(1024 + tensors as usize * 32, 0xAB);
        bytes
    }

    #[test]
    fn accepts_a_good_gguf_header() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("model.gguf");
        fs::write(&file, fake_gguf(3, 2, 3)).unwrap();
        let info = inspect_gguf(&file).unwrap();
        assert_eq!(info.version, 3);
        assert_eq!(info.tensor_count, 2);
        assert_eq!(info.metadata_count, 3);
    }

    #[test]
    fn rejects_bad_magic_versions_small_files_and_cut_headers() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.gguf");
        fs::write(&bad, b"NOPE12345678901234567890").unwrap();
        assert!(inspect_gguf(&bad).unwrap_err().contains("Not a GGUF file"));
        let small = dir.path().join("small.gguf");
        fs::write(&small, b"GGUF").unwrap();
        assert!(inspect_gguf(&small).unwrap_err().contains("too small"));
        let version = dir.path().join("version.gguf");
        fs::write(&version, fake_gguf(9, 1, 1)).unwrap();
        assert!(inspect_gguf(&version).unwrap_err().contains("Unsupported GGUF version 9"));
        let zero = dir.path().join("zero.gguf");
        fs::write(&zero, fake_gguf(3, 0, 1)).unwrap();
        assert!(inspect_gguf(&zero).unwrap_err().contains("0 tensors"));
        let cut = dir.path().join("cut.gguf");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&1000u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.resize(100, 0);
        fs::write(&cut, bytes).unwrap();
        assert!(inspect_gguf(&cut).unwrap_err().contains("cut off"));
    }

    #[test]
    fn scan_models_folder_finds_nested_models_skips_engines_and_reports_problems() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let nested = models.join("brains");
        let engines = models.join("engines/llama.cpp/b1");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&engines).unwrap();
        fs::write(nested.join("custom-model.gguf"), fake_gguf(3, 4, 2)).unwrap();
        fs::write(models.join("broken.gguf"), b"not a model at all, sorry!").unwrap();
        fs::write(models.join("notes.txt"), b"ignore me").unwrap();
        fs::write(engines.join("something.gguf"), fake_gguf(3, 1, 1)).unwrap();
        let report = scan_models_folder(&models, &[], &models).unwrap();
        assert_eq!(report.scanned_files, 2);
        let good = report.findings.iter().find(|f| f.ok).unwrap();
        assert_eq!(good.name, "custom-model.gguf");
        assert!(good.in_models_folder);
        assert!(!good.already_imported);
        assert_eq!(good.format, "GGUF v3");
        assert_eq!(good.tensor_count, Some(4));
        let bad = report.findings.iter().find(|f| !f.ok).unwrap();
        assert_eq!(bad.name, "broken.gguf");
        assert!(bad.problem.as_ref().unwrap().contains("Not a GGUF file"));
        assert!(report.note.contains("1 ready to add, 1 with a problem"));
    }

    #[test]
    fn scan_flags_a_catalog_model_with_the_wrong_file_size() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        fs::create_dir_all(&models).unwrap();
        let fake = models.join("LFM3-1.7B-Q4_K_M.gguf");
        fs::write(&fake, fake_gguf(3, 2, 1)).unwrap();
        let report = scan_models_folder(&models, &[], &models).unwrap();
        assert_eq!(report.scanned_files, 1);
        let finding = &report.findings[0];
        assert!(!finding.ok, "a wrong-size catalog file must not be ready to add");
        let problem = finding.problem.as_deref().unwrap_or("");
        assert!(problem.contains("Wrong file size for LFM3-1.7B-Q4_K_M.gguf"), "{problem}");
        assert!(problem.contains("expected 1099627808 bytes"), "{problem}");
        assert!(problem.contains("incomplete or damaged"), "{problem}");
        assert!(report.note.contains("0 ready to add, 1 with a problem"), "{}", report.note);
    }

    fn write_gguf_with_identity(path: &Path, architecture: &str, name: &str, size: u64) {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(&2u64.to_le_bytes());
        for (key, value) in [("general.architecture", architecture), ("general.name", name)] {
            bytes.extend_from_slice(&(key.len() as u64).to_le_bytes());
            bytes.extend_from_slice(key.as_bytes());
            bytes.extend_from_slice(&8u32.to_le_bytes());
            bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
            bytes.extend_from_slice(value.as_bytes());
        }
        let mut file = File::create(path).unwrap();
        use std::io::Write as _;
        file.write_all(&bytes).unwrap();
        // Sparse to the catalog size: only the header is really written.
        file.set_len(size).unwrap();
    }

    #[test]
    fn scan_flags_a_right_size_catalog_file_that_holds_the_wrong_model() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        fs::create_dir_all(&models).unwrap();
        let expected = crate::catalog::catalog_file_size("Qwen3-0.6B-Q4_K_M.gguf").unwrap().1;
        let named = models.join("Qwen3-0.6B-Q4_K_M.gguf");
        write_gguf_with_identity(&named, "llama", "Llama 3 8B", expected);
        let report = scan_models_folder(&models, &[], &models).unwrap();
        let finding = &report.findings[0];
        assert!(!finding.ok, "the right size must not hide the wrong model");
        let problem = finding.problem.as_deref().unwrap_or("");
        assert!(problem.contains("right size but holds a different model"), "{problem}");
        assert!(problem.contains("Llama 3 8B"), "{problem}");
        assert!(problem.contains("not Qwen3 0.6B"), "{problem}");

        // The same file name with Qwen3 metadata and the same size is fine.
        let good_dir = tempfile::tempdir().unwrap();
        let good_models = good_dir.path().join("models");
        fs::create_dir_all(&good_models).unwrap();
        write_gguf_with_identity(
            &good_models.join("Qwen3-0.6B-Q4_K_M.gguf"),
            "qwen3",
            "Qwen3-0.6B",
            expected,
        );
        let report = scan_models_folder(&good_models, &[], &good_models).unwrap();
        assert!(report.findings[0].ok, "{:?}", report.findings[0].problem);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_folder_is_reported_instead_of_looking_empty() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("secret");
        fs::create_dir_all(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let result = scan_folder(&locked, &[], &dir.path().join("models"));
        // Put the permission back first so the temp folder can always be cleaned.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let error = result.expect_err("an unreadable folder must be an error, not an empty scan");
        assert!(error.contains("Cannot read folder"), "{error}");
        assert!(error.contains("secret"), "{error}");
    }

    #[test]
    fn scan_empty_and_missing_folders() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        let report = scan_folder(&empty, &[], &dir.path().join("models")).unwrap();
        assert_eq!(report.scanned_files, 0);
        assert!(report.note.contains("No .gguf"));
        assert!(scan_folder(&dir.path().join("nope"), &[], &empty).is_err());
    }

    #[test]
    fn import_checks_files_and_rejects_paths_outside_the_scanned_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("downloads");
        let other = dir.path().join("other");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&other).unwrap();
        let good = folder.join("Qwen3-1.7B-Q4_K_M.gguf");
        fs::write(&good, fake_gguf(3, 2, 1)).unwrap();
        let bad = folder.join("bad.gguf");
        fs::write(&bad, b"nope").unwrap();
        let outside = other.join("outside.gguf");
        fs::write(&outside, fake_gguf(3, 2, 1)).unwrap();
        let mut settings = JarvisSettings::defaults(dir.path().join("models"));
        let added = add_imported(&mut settings, &folder, &[good.clone(), good.clone()]).unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].name, "Qwen3-1.7B-Q4_K_M.gguf");
        assert_eq!(settings.imported_models.len(), 1);
        // Second time is a no-op.
        let again = add_imported(&mut settings, &folder, &[good.clone()]).unwrap();
        assert!(again.is_empty());
        assert!(add_imported(&mut settings, &folder, &[bad]).is_err());
        let escape = add_imported(&mut settings, &folder, &[outside]).unwrap_err();
        assert!(escape.contains("not inside the scanned folder"), "{escape}");
    }
}
