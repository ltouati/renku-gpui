// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Shared, `#![forbid(unsafe_code)]` defensive OS and filesystem helpers used
//! across RenkuOS GPUI shell applications (safe locale sanitization, absolute
//! `$HOME` resolution, bounded `O_NOFOLLOW` file reads, and symlink-safe
//! `O_CREAT | O_EXCL | O_NOFOLLOW` atomic writes).

#![forbid(unsafe_code)]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

#[cfg(unix)]
const OS_O_NOFOLLOW: i32 = libc::O_NOFOLLOW;
#[cfg(unix)]
const OS_O_NONBLOCK: i32 = libc::O_NONBLOCK;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Normalizes an untrusted locale string (`LC_ALL`/`LC_MESSAGES`/`LANG`/`--locale`)
/// to a safe 2-to-3 ASCII lowercase language code, falling back to `"en"`.
/// Rejects path separators, `..`, digits, and arbitrary suffixes so locale
/// values can never traverse catalog directories.
pub fn safe_locale_code(raw: &str) -> String {
    let base = raw
        .split(['_', '.', '@', '-'])
        .next()
        .unwrap_or("en")
        .trim()
        .to_ascii_lowercase();
    if (2..=3).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_lowercase()) {
        base
    } else {
        "en".to_string()
    }
}

/// Returns `$HOME` if set to a non-empty normalized absolute path free of `..`
/// traversal segments, otherwise `fallback`.
pub fn user_home_dir(fallback: &str) -> PathBuf {
    if let Some(raw) = std::env::var_os("HOME") {
        let p = PathBuf::from(&raw);
        let has_parent_dir = p.components().any(|c| matches!(c, Component::ParentDir));
        #[cfg(unix)]
        let has_nul = {
            use std::os::unix::ffi::OsStrExt;
            raw.as_bytes().contains(&0)
        };
        #[cfg(not(unix))]
        let has_nul = false;
        if !raw.is_empty() && !has_nul && p.is_absolute() && !has_parent_dir {
            return p;
        }
    }
    PathBuf::from(fallback)
}

/// Opens `path` without following symlinks and without blocking on FIFOs
/// (`O_NOFOLLOW | O_NONBLOCK`), verifies it is a regular file, and reads at
/// most `max_bytes`.
pub fn read_bounded_bytes_nofollow(path: &Path, max_bytes: usize) -> io::Result<Vec<u8>> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(OS_O_NOFOLLOW | OS_O_NONBLOCK);
    let file = opts.open(path)?;
    let md = file.metadata()?;
    if !md.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to read non-regular file",
        ));
    }
    let limit = (max_bytes as u64).saturating_add(1);
    let mut buf = Vec::with_capacity(md.len().min(max_bytes as u64) as usize);
    file.take(limit).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds maximum allowed size",
        ));
    }
    Ok(buf)
}

/// Opens `path` without following symlinks or blocking on FIFOs, verifies it is
/// a regular file, and reads at most `max_bytes` into a UTF-8 string.
pub fn read_bounded_file_nofollow(path: &Path, max_bytes: usize) -> io::Result<String> {
    let buf = read_bounded_bytes_nofollow(path, max_bytes)?;
    String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Creates `dir` and missing parents with private mode `0700` on Unix, rejecting
/// symlinked target directories and failing closed if overly permissive existing
/// modes cannot be tightened to `0700`.
pub fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    if let Ok(md) = fs::symlink_metadata(dir) {
        if md.file_type().is_symlink() || !md.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "target directory is a symlink or non-directory",
            ));
        }
        #[cfg(unix)]
        if (md.mode() & 0o077) != 0 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            let recheck = fs::symlink_metadata(dir)?;
            if recheck.file_type().is_symlink() || !recheck.is_dir() || (recheck.mode() & 0o077) != 0
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory permissions could not be tightened to 0700",
                ));
            }
        }
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(dir)?;
    let md = fs::symlink_metadata(dir)?;
    if md.file_type().is_symlink() || !md.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "created path is not a real directory",
        ));
    }
    Ok(())
}

/// Atomically writes `data` to `path` using a unique `O_CREAT | O_EXCL | O_NOFOLLOW`
/// (`0600`) temporary file in the target directory, calling `sync_all()` before
/// `rename()`, syncing the parent directory, and removing the temporary file on
/// any failure. Rejects symlinked parent directories and symlinked targets.
pub fn atomic_write_private(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    create_private_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;

    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err("refusing to overwrite symlink target".to_string());
    }

    let stem = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("renku_file");
    let pid = std::process::id();

    let mut chosen_tmp: Option<(PathBuf, File)> = None;
    for _ in 0..16 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{stem}.tmp.{pid}.{nanos:x}.{seq}"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
            opts.custom_flags(OS_O_NOFOLLOW);
        }
        match opts.open(&candidate) {
            Ok(f) => {
                chosen_tmp = Some((candidate, f));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("open temp file failed: {e}")),
        }
    }

    let Some((tmp_path, mut file)) = chosen_tmp else {
        return Err("failed to allocate unique temporary file".to_string());
    };

    let write_res = (|| -> io::Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("write temp file failed: {e}"));
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("rename temp file failed: {e}"));
    }
    let mut dir_opts = OpenOptions::new();
    dir_opts.read(true);
    #[cfg(unix)]
    dir_opts.custom_flags(OS_O_NOFOLLOW);
    if let Ok(dir_fd) = dir_opts.open(parent) {
        let _ = dir_fd.sync_all();
    }
    Ok(())
}

/// Opens `path` privately for writing (`0600`, `O_NOFOLLOW | O_NONBLOCK`,
/// truncating any existing regular file) inside a `0700` parent directory.
/// Rejects symlinks, FIFOs, and non-regular files.
pub fn open_private_file_trunc(path: &Path) -> io::Result<File> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "path has no parent directory")
    })?;
    create_private_dir_all(parent)?;
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
        opts.custom_flags(OS_O_NOFOLLOW | OS_O_NONBLOCK);
    }
    let file = opts.open(path)?;
    let md = file.metadata()?;
    if !md.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to write non-regular file",
        ));
    }
    #[cfg(unix)]
    if (md.mode() & 0o077) != 0 {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

/// Creates a brand-new private regular file at `path` (`O_CREAT | O_EXCL |
/// O_NOFOLLOW | O_NONBLOCK`, mode `0600`) inside a `0700` parent directory.
/// Fails if `path` already exists or is a symlink.
pub fn create_private_new_file(path: &Path) -> io::Result<File> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "path has no parent directory")
    })?;
    create_private_dir_all(parent)?;
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
        opts.custom_flags(OS_O_NOFOLLOW | OS_O_NONBLOCK);
    }
    let file = opts.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "created path is not a regular file",
        ));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_locale_code_rejects_traversal_and_keeps_valid_langs() {
        assert_eq!(safe_locale_code("fr_FR.UTF-8"), "fr");
        assert_eq!(safe_locale_code("JA-jp"), "ja");
        assert_eq!(safe_locale_code("ast_ES"), "ast");
        assert_eq!(safe_locale_code("../../etc/passwd"), "en");
        assert_eq!(safe_locale_code("en/../../tmp"), "en");
        assert_eq!(safe_locale_code("123"), "en");
        assert_eq!(safe_locale_code(""), "en");
    }

    #[test]
    fn atomic_write_private_roundtrips_and_rejects_symlinks_and_oversize() {
        let dir = std::env::temp_dir().join(format!("renku_kit_os_util_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("settings.json");

        atomic_write_private(&file, b"{\"ok\":true}").expect("atomic write succeeds");
        let got = read_bounded_file_nofollow(&file, 64).expect("bounded read succeeds");
        assert_eq!(got, "{\"ok\":true}");
        assert!(read_bounded_file_nofollow(&file, 4).is_err());

        #[cfg(unix)]
        {
            let link = dir.join("link.json");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(read_bounded_file_nofollow(&link, 64).is_err());
            assert!(atomic_write_private(&link, b"nope").is_err());

            let dir_link = dir.join("linked_dir");
            std::os::unix::fs::symlink(&dir, &dir_link).unwrap();
            assert!(create_private_dir_all(&dir_link).is_err());
            assert!(atomic_write_private(&dir_link.join("x.json"), b"nope").is_err());

            let priv_log = dir.join("private.log");
            let f = open_private_file_trunc(&priv_log).expect("open_private_file_trunc");
            assert_eq!(f.metadata().unwrap().mode() & 0o777, 0o600);
            assert!(open_private_file_trunc(&link).is_err());

            let exclusive = dir.join("exclusive.reg");
            let f2 = create_private_new_file(&exclusive).expect("create_private_new_file");
            assert_eq!(f2.metadata().unwrap().mode() & 0o777, 0o600);
            // Second exclusive create must fail (O_EXCL)
            assert!(create_private_new_file(&exclusive).is_err());
            assert!(create_private_new_file(&link).is_err());
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
