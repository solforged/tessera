//! `.wiki-write.lock` directory lock compatible with Node `memory-wiki`
//! and unsigned local Git commits with atomic rollback on hook refusal.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::error::{Result, TesseraError};

const LOCK_DIR_NAME: &str = ".wiki-write.lock";
const STALE_FALLBACK_SECS: u64 = 15;

/// Trailer marking commits generated automatically by Tessera so unpushed bursts
/// can be safely coalesced without touching intentional manual commits.
pub const AUTO_COMMIT_TRAILER: &str = "Tessera-Auto: true";

pub struct WriteLockGuard {
    lock_dir: PathBuf,
}

pub type WriteLock = WriteLockGuard;

impl WriteLockGuard {
    pub fn acquire(area_root: &Path) -> Result<Self> {
        acquire_write_lock(area_root, Duration::from_secs(5))
    }
}

impl Drop for WriteLockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.lock_dir);
    }
}

/// Acquires `<area_root>/.wiki-write.lock` using the same mkdir+pid protocol as `memory-wiki`.
pub fn acquire_write_lock(area_root: &Path, timeout: Duration) -> Result<WriteLockGuard> {
    let lock_dir = area_root.join(LOCK_DIR_NAME);
    let pid_file = lock_dir.join("pid");
    let deadline = Instant::now() + timeout;

    loop {
        match fs::create_dir(&lock_dir) {
            Ok(()) => {
                let _ = fs::write(&pid_file, format!("{}\n", std::process::id()));
                return Ok(WriteLockGuard { lock_dir });
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = is_lock_stale(&lock_dir, &pid_file);
                if stale {
                    let _ = fs::remove_dir_all(&lock_dir);
                    continue;
                }
                if Instant::now() >= deadline {
                    return Err(TesseraError::Lock(format!(
                        "timed out waiting for write lock in {}",
                        area_root.display()
                    )));
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(err) => return Err(TesseraError::Io(err)),
        }
    }
}

fn is_lock_stale(lock_dir: &Path, pid_file: &Path) -> bool {
    if let Ok(raw) = fs::read_to_string(pid_file)
        && let Ok(pid) = raw.trim().parse::<u32>()
        && pid > 0
    {
        return !is_pid_alive(pid);
    }
    fs::metadata(lock_dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
        .is_some_and(|age| age.as_secs() > STALE_FALLBACK_SECS)
}

#[cfg(target_os = "linux")]
fn is_pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(target_os = "linux"))]
fn is_pid_alive(pid: u32) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string()])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(true)
}

/// Appends [`AUTO_COMMIT_TRAILER`] unless `message` already carries a `Tessera-Auto:` line.
pub fn with_auto_trailer(message: &str) -> String {
    let trimmed = message.trim_end();
    if is_auto_commit_message(trimmed) {
        return trimmed.to_owned();
    }
    format!("{trimmed}\n\n{AUTO_COMMIT_TRAILER}")
}

/// True if a commit message contains the automated-commit trailer.
pub fn is_auto_commit_message(message: &str) -> bool {
    message
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case(AUTO_COMMIT_TRAILER))
}

/// Commits the given area-relative paths as an unsigned automated local commit inside `repo_dir`.
/// No-op if `repo_dir` is not a Git repository or none of `rel_paths` changed.
pub fn git_commit_paths(repo_dir: &Path, rel_paths: &[&Path], message: &str) -> Result<bool> {
    if rel_paths.is_empty() || !repo_dir.join(".git").exists() {
        return Ok(false);
    }

    let mut add = git_base(repo_dir);
    add.args(["add", "-A", "--"]);
    for p in rel_paths {
        add.arg(p);
    }
    let add_out = add.output()?;
    if !add_out.status.success() {
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&add_out.stderr).trim().to_owned(),
        ));
    }

    let diff_out = git_base(repo_dir)
        .args(["diff", "--cached", "--quiet", "--"])
        .args(rel_paths)
        .output()?;
    if diff_out.status.success() {
        return Ok(false);
    }

    let full_message = with_auto_trailer(message);
    let mut commit = git_base(repo_dir);
    commit.args(["commit", "-m", &full_message, "--"]);
    for p in rel_paths {
        commit.arg(p);
    }
    let commit_out = commit.output()?;
    if !commit_out.status.success() {
        let _ = git_base(repo_dir)
            .arg("reset")
            .arg("HEAD")
            .arg("--")
            .args(rel_paths)
            .output();
        let detail = String::from_utf8_lossy(&commit_out.stderr)
            .trim()
            .to_owned();
        let fallback = String::from_utf8_lossy(&commit_out.stdout)
            .trim()
            .to_owned();
        return Err(TesseraError::Git(if detail.is_empty() {
            fallback
        } else {
            detail
        }));
    }
    Ok(true)
}

/// Commits the given absolute or repo-relative paths as an unsigned local commit inside `repo_dir`.
pub fn git_commit_files(repo_dir: &Path, paths: &[PathBuf], message: &str) -> Result<bool> {
    let rels: Vec<PathBuf> = paths
        .iter()
        .map(|p| p.strip_prefix(repo_dir).unwrap_or(p).to_path_buf())
        .collect();
    let refs: Vec<&Path> = rels.iter().map(PathBuf::as_path).collect();
    git_commit_paths(repo_dir, &refs, message)
}

/// Builds a `git` command configured for unsigned local commits inside `repo_dir`.
pub fn git_cmd_unsigned(repo_dir: &Path) -> Command {
    git_base(repo_dir)
}

fn git_base(repo_dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo_dir);
    cmd.args([
        "-c",
        "commit.gpgsign=false",
        "-c",
        "tag.gpgsign=false",
        "-c",
        "user.useConfigOnly=false",
    ]);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn write_lock_acquires_releases_and_recovers_stale_pid() {
        let tmp = TempDir::new().unwrap();
        let guard = acquire_write_lock(tmp.path(), Duration::from_millis(200)).unwrap();
        assert!(tmp.path().join(LOCK_DIR_NAME).exists());
        drop(guard);
        assert!(!tmp.path().join(LOCK_DIR_NAME).exists());

        // Simulate a dead process holding the lock.
        let lock_dir = tmp.path().join(LOCK_DIR_NAME);
        fs::create_dir(&lock_dir).unwrap();
        fs::write(lock_dir.join("pid"), "99999999\n").unwrap();
        let recovered = acquire_write_lock(tmp.path(), Duration::from_millis(200)).unwrap();
        drop(recovered);
        assert!(!tmp.path().join(LOCK_DIR_NAME).exists());
    }
}
