// SPDX-License-Identifier: AGPL-3.0-only
//! Stage, check, and swap a self-update without trusting the archive bytes alone.
//!
//! The installed binary stays in place until the extracted executable starts and
//! reports the version that was downloaded. The previous file is copied aside
//! first so `self-update --rollback` can put it back.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

const SMOKE_TIMEOUT: Duration = Duration::from_secs(20);
const LOCK_STALE_AFTER: Duration = Duration::from_secs(15 * 60);

/// Exclusive lock for one install or rollback. Released when dropped.
#[must_use = "dropping the lock releases it"]
pub struct UpdateLock {
    path: PathBuf,
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn acquire_update_lock(path: &Path) -> Result<UpdateLock> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create update lock directory `{}`",
                parent.display()
            )
        })?;
    }

    for _ in 0..2 {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut file) => {
                let _ = writeln!(file, "{}", std::process::id());
                return Ok(UpdateLock {
                    path: path.to_path_buf(),
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if lock_is_stale(path) {
                    let _ = fs::remove_file(path);
                    continue;
                }
                bail!(
                    "another self-update is already running (lock `{}`)",
                    path.display()
                );
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("failed to create update lock `{}`", path.display()));
            }
        }
    }

    bail!(
        "another self-update is already running (lock `{}`)",
        path.display()
    )
}

fn lock_is_stale(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return true;
    };
    let Ok(modified) = metadata.modified() else {
        return false;
    };
    modified
        .elapsed()
        .map(|age| age > LOCK_STALE_AFTER)
        .unwrap_or(false)
}

/// True when `stdout` from `mvs-manager --version` reports `expected_version` exactly.
pub fn version_output_matches(stdout: &str, expected_version: &str) -> bool {
    let expected_version = expected_version.trim().trim_start_matches('v');
    if expected_version.is_empty() {
        return false;
    }
    let expected_line = format!("mvs-manager {expected_version}");
    stdout.lines().any(|line| {
        let line = line.trim();
        line == expected_line || line.split_whitespace().next_back() == Some(expected_version)
    })
}

/// Run `path --version` and require it to exit 0 reporting `expected_version`.
pub fn smoke_test_binary(path: &Path, expected_version: &str) -> Result<()> {
    let mut child = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("staged binary failed to start: {}", path.display()))?;

    let started = Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None if started.elapsed() > SMOKE_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                bail!(
                    "staged binary `{}` did not exit within {}s",
                    path.display(),
                    SMOKE_TIMEOUT.as_secs()
                );
            }
            None => thread::sleep(Duration::from_millis(20)),
        }
    };

    let mut stdout = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_string(&mut stdout)?;
    }
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_string(&mut stderr)?;
    }

    if !status.success() {
        bail!(
            "staged binary `{}` --version exited {status}: {}",
            path.display(),
            stderr.trim()
        );
    }
    if !version_output_matches(&stdout, expected_version) {
        bail!(
            "staged binary `{}` reported `{}`, expected version {expected_version}",
            path.display(),
            stdout.trim()
        );
    }
    Ok(())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .with_context(|| format!("failed to read `{}` for checksum", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(lower_hex(hasher.finalize().as_slice()))
}

/// Copy `src` to `dest`, replacing any file already there, and return the SHA-256 of the copy.
pub fn copy_with_hash(src: &Path, dest: &Path) -> Result<String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create backup directory `{}`", parent.display()))?;
    }
    if dest.exists() {
        fs::remove_file(dest)
            .with_context(|| format!("failed to replace backup `{}`", dest.display()))?;
    }
    fs::copy(src, dest)
        .with_context(|| format!("failed to copy `{}` to `{}`", src.display(), dest.display()))?;
    sha256_file(dest)
}

fn lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mvs-self-update-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn version_output_matches_the_clap_line_only() {
        assert!(version_output_matches("mvs-manager 2.6.2\n", "2.6.2"));
        assert!(version_output_matches("mvs-manager 2.6.2\r\n", "v2.6.2"));
        assert!(!version_output_matches("mvs-manager 2.6.20\n", "2.6.2"));
        assert!(!version_output_matches("mvs-manager 2.6.2\n", ""));
        assert!(!version_output_matches("", "2.6.2"));
    }

    #[test]
    fn replace_executable_swaps_contents_and_removes_the_temp_file() {
        let dir = temp_dir("replace");
        let src = dir.join("src");
        let dest = dir.join("mvs-manager");
        fs::write(&src, b"new").unwrap();
        fs::write(&dest, b"old").unwrap();

        crate::install_release::replace_executable(&src, &dest).unwrap();

        assert_eq!(fs::read(&dest).unwrap(), b"new");
        assert!(!dir.join(".mvs-manager.mvs-new").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_with_hash_matches_the_source_bytes() {
        let dir = temp_dir("hash");
        let src = dir.join("src");
        let dest = dir.join("nested").join("backup");
        fs::write(&src, b"payload").unwrap();

        let hash = copy_with_hash(&src, &dest).unwrap();

        assert_eq!(hash, sha256_file(&src).unwrap());
        assert_eq!(fs::read(&dest).unwrap(), b"payload");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_lock_blocks_a_second_acquire_and_a_stale_lock_does_not() {
        let dir = temp_dir("lock");
        let path = dir.join("update.lock");
        let held = acquire_update_lock(&path).unwrap();
        let blocked = acquire_update_lock(&path);
        assert!(blocked.is_err());
        drop(held);

        fs::write(&path, b"1\n").unwrap();
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 60))
            .unwrap();
        drop(file);
        let recovered = acquire_update_lock(&path).unwrap();
        drop(recovered);
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn smoke_test_accepts_a_binary_that_reports_the_expected_version() {
        let dir = temp_dir("smoke");
        let ok = dir.join("ok");
        let wrong = dir.join("wrong");
        let failed = dir.join("failed");
        fs::write(&ok, "#!/bin/sh\necho 'mvs-manager 1.2.3'\n").unwrap();
        fs::write(&wrong, "#!/bin/sh\necho 'mvs-manager 9.9.9'\n").unwrap();
        fs::write(&failed, "#!/bin/sh\necho 'mvs-manager 1.2.3'\nexit 1\n").unwrap();
        for path in [&ok, &wrong, &failed] {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).unwrap();
        }

        smoke_test_binary(&ok, "1.2.3").unwrap();
        assert!(smoke_test_binary(&wrong, "1.2.3").is_err());
        assert!(smoke_test_binary(&failed, "1.2.3").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
