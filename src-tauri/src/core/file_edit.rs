use serde::Serialize;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::error::AppError;

pub const MAX_EDIT_BYTES: usize = 1024 * 1024;

// Library edits acquire the repository lock before this lock.
static EDIT_LOCK: Mutex<()> = Mutex::new(());

const BOM: char = '\u{FEFF}';

/// A checked write returns the saved text or the current text on conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum FileWriteOutcome {
    Saved { contents: String },
    Conflict { current: String },
}

impl FileWriteOutcome {
    pub fn is_saved(&self) -> bool {
        matches!(self, Self::Saved { .. })
    }
}

pub fn write_destination(path: &Path) -> Result<PathBuf, AppError> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        Ok(std::fs::canonicalize(path)?)
    } else {
        Ok(path.to_path_buf())
    }
}

fn read_bounded_utf8(path: &Path, too_large_message: &str) -> Result<String, AppError> {
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_EDIT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_EDIT_BYTES {
        return Err(AppError::too_large(too_large_message));
    }
    String::from_utf8(bytes).map_err(|_| AppError::invalid_input("Not a text file"))
}

/// Reads a UTF-8 file within the editor's size limit.
pub fn read_text_file(path: &Path) -> Result<String, AppError> {
    if std::fs::metadata(path)?.len() > MAX_EDIT_BYTES as u64 {
        return Err(AppError::too_large("File is too large to open"));
    }
    read_bounded_utf8(path, "File is too large to open")
}

/// Replaces a file if its text matches `expected`, ignoring the byte-order mark during comparison and preserving it on save.
pub fn write_text_file_checked(
    path: &Path,
    expected: &str,
    contents: &str,
) -> Result<FileWriteOutcome, AppError> {
    if contents.len() > MAX_EDIT_BYTES {
        return Err(AppError::too_large("File is too large to save"));
    }
    let _guard = EDIT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let target = write_destination(path)?;
    let meta = std::fs::metadata(&target)?;
    if !meta.is_file() {
        return Err(AppError::invalid_input("Not a file"));
    }
    if meta.len() > MAX_EDIT_BYTES as u64 {
        return Err(AppError::too_large("File is too large to edit"));
    }
    if meta.permissions().readonly() {
        return Err(AppError::invalid_input("File is read-only"));
    }

    let current = read_bounded_utf8(&target, "File is too large to edit")?;
    if strip_bom(&current) != strip_bom(expected) {
        return Ok(FileWriteOutcome::Conflict { current });
    }

    let new_text = if current.starts_with(BOM) && !contents.starts_with(BOM) {
        format!("{BOM}{contents}")
    } else {
        contents.to_string()
    };
    if new_text.len() > MAX_EDIT_BYTES {
        return Err(AppError::too_large("File is too large to save"));
    }

    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::Builder::new()
        .prefix(".skills-manager-edit-")
        .tempfile_in(parent)?;
    temp.write_all(new_text.as_bytes())?;
    temp.as_file().sync_all()?;
    std::fs::set_permissions(temp.path(), meta.permissions())?;
    temp.persist(&target).map_err(|e| AppError::io(e.error))?;

    Ok(FileWriteOutcome::Saved { contents: new_text })
}

/// Matches names without regard to ASCII case and returns their spelling on disk.
pub fn entries_named(dir: &Path, candidates: &[&str]) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    let mut found: Vec<String> = Vec::new();
    for candidate in candidates {
        let exact = names.iter().filter(|name| name.as_str() == *candidate);
        let folded = names
            .iter()
            .filter(|name| name.as_str() != *candidate && name.eq_ignore_ascii_case(candidate));
        for name in exact.chain(folded) {
            if !found.contains(name) {
                found.push(name.clone());
            }
        }
    }
    found
}

fn strip_bom(text: &str) -> &str {
    text.strip_prefix(BOM).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn conflict_leaves_the_file_untouched() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("SKILL.md");
        fs::write(&path, "on disk").unwrap();

        let outcome = write_text_file_checked(&path, "stale", "new").unwrap();

        assert_eq!(
            outcome,
            FileWriteOutcome::Conflict {
                current: "on disk".into()
            }
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "on disk");
    }

    #[test]
    fn saves_and_returns_what_is_on_disk() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("SKILL.md");
        fs::write(&path, "old\r\n").unwrap();

        let outcome = write_text_file_checked(&path, "old\r\n", "new\r\n").unwrap();

        assert_eq!(
            outcome,
            FileWriteOutcome::Saved {
                contents: "new\r\n".into()
            }
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "new\r\n");
        let leftovers: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(leftovers, vec![std::ffi::OsString::from("SKILL.md")]);
    }

    #[test]
    fn keeps_a_byte_order_mark_the_editor_dropped() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("SKILL.md");
        fs::write(&path, "\u{FEFF}old").unwrap();

        let outcome = write_text_file_checked(&path, "old", "new").unwrap();

        assert_eq!(
            outcome,
            FileWriteOutcome::Saved {
                contents: "\u{FEFF}new".into()
            }
        );
        assert_eq!(fs::read(&path).unwrap(), b"\xEF\xBB\xBFnew");
    }

    #[test]
    fn does_not_double_a_byte_order_mark() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("SKILL.md");
        fs::write(&path, "\u{FEFF}old").unwrap();

        write_text_file_checked(&path, "\u{FEFF}old", "\u{FEFF}new").unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"\xEF\xBB\xBFnew");
    }

    #[test]
    fn refuses_binary_and_oversized_contents() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("blob.bin");
        fs::write(&path, [0xFFu8, 0xFE, 0x00]).unwrap();
        let err = write_text_file_checked(&path, "", "x").unwrap_err();
        assert_eq!(err.message, "Not a text file");

        let text = tmp.path().join("a.md");
        fs::write(&text, "a").unwrap();
        let huge = "x".repeat(MAX_EDIT_BYTES + 1);
        assert!(write_text_file_checked(&text, "a", &huge).is_err());
        assert_eq!(fs::read_to_string(&text).unwrap(), "a");
    }

    #[test]
    fn a_kept_byte_order_mark_cannot_push_a_save_past_the_limit() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("SKILL.md");
        fs::write(&path, "\u{FEFF}old").unwrap();
        let full = "x".repeat(MAX_EDIT_BYTES);

        assert!(write_text_file_checked(&path, "old", &full).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "\u{FEFF}old");
    }

    #[test]
    fn read_text_file_refuses_what_a_save_could_not_write() {
        let tmp = tempdir().unwrap();
        let fits = tmp.path().join("fits.md");
        fs::write(&fits, "x".repeat(MAX_EDIT_BYTES)).unwrap();
        assert_eq!(read_text_file(&fits).unwrap().len(), MAX_EDIT_BYTES);

        let over = tmp.path().join("over.md");
        fs::write(&over, "x".repeat(MAX_EDIT_BYTES + 1)).unwrap();
        assert_eq!(
            read_text_file(&over).unwrap_err().message,
            "File is too large to open"
        );
        let bounded_err = read_bounded_utf8(&over, "File is too large to open").unwrap_err();
        assert_eq!(bounded_err.kind, super::super::error::ErrorKind::TooLarge);
        assert_eq!(bounded_err.message, "File is too large to open");
    }

    #[test]
    fn serializes_as_a_status_tagged_union() {
        let saved = serde_json::to_value(FileWriteOutcome::Saved {
            contents: "a".into(),
        })
        .unwrap();
        assert_eq!(saved, serde_json::json!({ "status": "saved", "contents": "a" }));
        let conflict = serde_json::to_value(FileWriteOutcome::Conflict {
            current: "b".into(),
        })
        .unwrap();
        assert_eq!(
            conflict,
            serde_json::json!({ "status": "conflict", "current": "b" })
        );
    }

    #[test]
    fn entries_named_keeps_the_spelling_on_disk() {
        let tmp = tempdir().unwrap();
        fs::write(tmp.path().join("readme.md"), "r").unwrap();
        fs::write(tmp.path().join("skill.md"), "s").unwrap();

        assert_eq!(
            entries_named(tmp.path(), &["SKILL.md", "README.md"]),
            vec!["skill.md".to_string(), "readme.md".to_string()]
        );
        assert!(entries_named(&tmp.path().join("missing"), &["SKILL.md"]).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn keeps_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("run.sh");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();

        write_text_file_checked(&path, "old", "new").unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[cfg(unix)]
    #[test]
    fn writes_through_a_symlinked_file() {
        let tmp = tempdir().unwrap();
        let real = tmp.path().join("real.md");
        let link = tmp.path().join("link.md");
        fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        write_text_file_checked(&link, "old", "new").unwrap();

        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
    }
}
