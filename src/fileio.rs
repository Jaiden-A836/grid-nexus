//! Reading and atomically writing files on disk.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Files larger than this are refused instead of being loaded into memory.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    let meta = fs::metadata(path).with_context(|| format!("cannot open {}", path.display()))?;
    if meta.is_dir() {
        bail!("{} is a directory", path.display());
    }
    if meta.len() > MAX_FILE_BYTES {
        bail!(
            "{} is too large ({} MiB; limit {} MiB)",
            path.display(),
            meta.len() / (1024 * 1024),
            MAX_FILE_BYTES / (1024 * 1024)
        );
    }
    fs::read(path).with_context(|| format!("cannot read {}", path.display()))
}

/// Writes `bytes` to a temporary file beside `target`, then renames it over the target, so a
/// failure never leaves a truncated file. Symlinks are followed and permissions preserved.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    let target: PathBuf = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let dir = target
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .context("path has no file name")?;
    let tmp = dir.join(format!(".{name}.grid-tmp-{}", std::process::id()));
    if fs::metadata(&target).is_ok_and(|m| m.permissions().readonly()) {
        bail!("{} is read-only", target.display());
    }
    let result = (|| -> Result<()> {
        let mut f =
            fs::File::create(&tmp).with_context(|| format!("cannot write in {}", dir.display()))?;
        f.write_all(bytes)?;
        f.sync_all()?;
        if let Ok(meta) = fs::metadata(&target) {
            let _ = fs::set_permissions(&tmp, meta.permissions());
        }
        fs::rename(&tmp, &target)
            .with_context(|| format!("cannot replace {}", target.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Expands a leading `~` and makes the path absolute without requiring it to exist.
pub fn resolve_user_path(input: &str) -> PathBuf {
    let p = if input == "~" || input.starts_with("~/") || input.starts_with("~\\") {
        match dirs::home_dir() {
            Some(home) => home.join(input[1..].trim_start_matches(['/', '\\'])),
            None => PathBuf::from(input),
        }
    } else {
        PathBuf::from(input)
    };
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grid-nexus-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_file() {
        let d = temp_dir("atomic");
        let f = d.join("a.txt");
        write_atomic(&f, b"one").unwrap();
        write_atomic(&f, b"two").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"two");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn read_only_files_are_not_replaced() {
        let d = temp_dir("readonly");
        let f = d.join("ro.txt");
        fs::write(&f, "keep").unwrap();
        let mut perms = fs::metadata(&f).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&f, perms.clone()).unwrap();
        assert!(write_atomic(&f, b"new").is_err());
        assert_eq!(fs::read(&f).unwrap(), b"keep");
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&f, perms).unwrap();
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn directories_and_missing_files_are_errors() {
        let d = temp_dir("read");
        assert!(read_file(&d).is_err());
        assert!(read_file(&d.join("nope")).is_err());
        fs::remove_dir_all(&d).unwrap();
    }
}
