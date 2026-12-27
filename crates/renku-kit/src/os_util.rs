// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Shared, `#![forbid(unsafe_code)]` defensive OS and filesystem helpers used
//! across RenkuOS GPUI shell applications (safe locale sanitization, absolute
//! `$HOME` resolution, bounded `O_NOFOLLOW` file reads, and symlink-safe
//! `O_CREAT | O_EXCL | O_NOFOLLOW` atomic writes).

#![forbid(unsafe_code)]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

#[cfg(target_os = "haiku")]
const OS_O_NOFOLLOW: i32 = 0x0008_0000;
#[cfg(target_os = "linux")]
const OS_O_NOFOLLOW: i32 = 0o400_000;
#[cfg(all(unix, not(any(target_os = "haiku", target_os = "linux"))))]
const OS_O_NOFOLLOW: i32 = 0;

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

/// Returns `$HOME` if set to a non-empty absolute path, otherwise `fallback`.
pub fn user_home_dir(fallback: &str) -> PathBuf {
    if let Ok(raw) = std::env::var("HOME") {
        let p = PathBuf::from(&raw);
        if !raw.is_empty() && p.is_absolute() {
            return p;
        }
    }
    PathBuf::from(fallback)
}

/// Opens `path` without following symlinks (on Unix), verifies it is a regular
/// file, and reads at most `max_bytes` into a UTF-8 string.
pub fn read_bounded_file_nofollow(path: &Path, max_bytes: usize) -> io::Result<String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    if OS_O_NOFOLLOW != 0 {
        opts.custom_flags(OS_O_NOFOLLOW);
    }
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
    String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Creates `dir` and missing parents with private mode `0700` on Unix.
pub fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(dir)
}

/// Atomically writes `data` to `path` using a unique `O_CREAT | O_EXCL | O_NOFOLLOW`
/// (`0600`) temporary file in the target directory, calling `sync_all()` before
/// `rename()` and removing the temporary file on any failure.
pub fn atomic_write_private(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    create_private_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;

    let stem = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("renku_file");
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);

    let mut chosen_tmp: Option<(PathBuf, File)> = None;
    for _ in 0..16 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{stem}.tmp.{pid}.{nanos:x}.{seq}"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
            if OS_O_NOFOLLOW != 0 {
                opts.custom_flags(OS_O_NOFOLLOW);
            }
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
    Ok(())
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
    fn atomic_write_private_roundtrips_and_read_bounded_rejects_oversize_and_symlinks() {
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
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
