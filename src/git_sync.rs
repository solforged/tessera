//! Default-space Git sync (Forgejo / remote hub) with deterministic conflict
//! resolution for generated `log.md` and `index.md` files, plus cross-platform
//! scheduling (macOS `launchd` and Linux `systemd --user` timers).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::calendar;
use crate::config::{AppConfig, LOCAL_CONFIG_FILE, home_dir, shared_cache_dir};
use crate::dream::harvest::load_dream_state;
use crate::error::{Result, TesseraError, validation};
use crate::lock::{
    WriteLock, git_cmd_unsigned, git_commit_files, is_auto_commit_message, with_auto_trailer,
};
use crate::policy;
use crate::wiki_ops::render_indexes;

pub const SYNC_LAUNCH_AGENT_LABEL: &str = "io.sowilo.tessera.sync";
pub const SYNC_SYSTEMD_UNIT: &str = "tessera-sync";
const MANAGED_LAUNCH_AGENT_LABELS: &[&str] = &[SYNC_LAUNCH_AGENT_LABEL, "dev.mise.tessera-sync"];
const MANAGED_SYSTEMD_TIMERS: &[&str] =
    &["tessera-sync.timer", "dev.mise.tessera-sync-timer.timer"];
pub const DEFAULT_SYNC_INTERVAL: u64 = 120;
pub const DEFAULT_SYNC_THROTTLE: u64 = 15;
const MAX_PUSH_RETRY_ATTEMPTS: usize = 3;
const MAX_REBASE_COMMITS: usize = 16;

const PROTECTED_TOP_LEVEL: &[&str] = &[
    ".git",
    ".wiki-write.lock",
    ".vaults",
    "personal",
    "work",
    LOCAL_CONFIG_FILE,
];

pub fn sync_cache_dir() -> PathBuf {
    shared_cache_dir().join("sync")
}

pub fn sync_cache_dir_for(cfg: &AppConfig, override_dir: Option<&Path>) -> PathBuf {
    override_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| cfg.cache_dir.join("sync"))
}

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub remote: String,
    pub pull_only: bool,
    pub push_only: bool,
    pub autocommit: bool,
    pub autocommit_source: Option<String>,
    pub coalesce: bool,
    pub cache_dir_override: Option<PathBuf>,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            remote: "origin".into(),
            pull_only: false,
            push_only: false,
            autocommit: false,
            autocommit_source: None,
            coalesce: true,
            cache_dir_override: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitSyncState {
    #[serde(rename = "lastRunAt")]
    pub last_run_at: Option<String>,
    #[serde(rename = "lastSucceededAt")]
    pub last_succeeded_at: Option<String>,
    #[serde(rename = "lastStatus")]
    pub last_status: Option<String>,
    #[serde(rename = "lastReason")]
    pub last_reason: Option<String>,
    #[serde(rename = "lastError")]
    pub last_error: Option<String>,
    pub remote: Option<String>,
    #[serde(rename = "remoteUrl")]
    pub remote_url: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub pulled: Option<bool>,
    #[serde(rename = "mergeMode")]
    pub merge_mode: Option<String>,
    pub reindexed: Option<bool>,
    pub pushed: Option<bool>,
    #[serde(default)]
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleStatus {
    pub backend: String,
    pub label: String,
    pub path: PathBuf,
    pub installed: bool,
    pub loaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitSyncStatus {
    pub root: PathBuf,
    pub is_repo: bool,
    pub remote: String,
    pub remote_url: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub dirty: bool,
    pub has_remote_ref: bool,
    pub ahead: usize,
    pub behind: usize,
    pub schedule: ScheduleStatus,
    pub state: GitSyncState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncOutcome {
    pub status: String,
    pub reason: Option<String>,
    pub at: String,
    pub root: PathBuf,
    pub remote: String,
    pub remote_url: String,
    pub branch: String,
    pub head_before: Option<String>,
    pub head: Option<String>,
    pub pulled: bool,
    pub merge_mode: Option<String>,
    pub reindexed: bool,
    pub pushed: bool,
    #[serde(default)]
    pub autocommitted: bool,
    #[serde(default)]
    pub coalesced: usize,
}

/// Formats human-readable status lines for the last recorded sync run and any conflict/error.
pub fn format_sync_state_lines(state: &GitSyncState) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(status) = &state.last_status {
        let mut line = match &state.last_run_at {
            Some(at) => format!("Last sync: {status} ({at})"),
            None => format!("Last sync: {status}"),
        };
        if let Some(reason) = &state.last_reason {
            line.push_str(&format!(" — {reason}"));
        }
        lines.push(line);
    }
    if !state.conflicts.is_empty() {
        lines.push(format!("Conflicts: {}", state.conflicts.join(", ")));
    }
    if let Some(err) = &state.last_error {
        lines.push(format!("Error:     {err}"));
    }
    lines
}

fn is_push_retryable(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    [
        "non-fast-forward",
        "fetch first",
        "cannot lock ref",
        "stale info",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn load_sync_state(cache_dir: &Path) -> GitSyncState {
    fs::read_to_string(cache_dir.join("state.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_sync_state(cache_dir: &Path, state: &GitSyncState) -> Result<()> {
    fs::create_dir_all(cache_dir)?;
    let path = cache_dir.join("state.json");
    let tmp = cache_dir.join(format!("state.json.tmp.{}", std::process::id()));
    fs::write(&tmp, format!("{}\n", serde_json::to_string_pretty(state)?))?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

struct DirLock {
    dir: PathBuf,
}

impl Drop for DirLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn try_acquire_lock(cache_dir: &Path, name: &str) -> Result<Option<DirLock>> {
    fs::create_dir_all(cache_dir)?;
    let lock_dir = cache_dir.join(name);
    let pid_file = lock_dir.join("pid");
    for _ in 0..2 {
        match fs::create_dir(&lock_dir) {
            Ok(()) => {
                let _ = fs::write(&pid_file, format!("{}\n", std::process::id()));
                return Ok(Some(DirLock { dir: lock_dir }));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = fs::read_to_string(&pid_file)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .map(|pid| !is_pid_alive(pid))
                    .unwrap_or(true);
                if !stale {
                    return Ok(None);
                }
                let _ = fs::remove_dir_all(&lock_dir);
            }
            Err(e) => return Err(TesseraError::Io(e)),
        }
    }
    Ok(None)
}

#[cfg(target_os = "linux")]
fn is_pid_alive(pid: u32) -> bool {
    pid > 0 && Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(target_os = "linux"))]
fn is_pid_alive(pid: u32) -> bool {
    pid > 0
        && Command::new("ps")
            .args(["-p", &pid.to_string()])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(true)
}

fn git_run(dir: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("TESSERA_DEFAULT_ONLY", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
}

fn is_repo_root(dir: &Path) -> bool {
    let Ok(out) = git_run(dir, &["rev-parse", "--show-toplevel"]) else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let top = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    match (fs::canonicalize(&top), fs::canonicalize(dir)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn current_branch(dir: &Path) -> Option<String> {
    let out = git_run(dir, &["symbolic-ref", "--short", "HEAD"]).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn rev_parse(dir: &Path, spec: &str) -> Option<String> {
    let out = git_run(dir, &["rev-parse", "--verify", "--quiet", spec]).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn is_lock_alive(cache_dir: &Path, name: &str) -> bool {
    let lock_dir = cache_dir.join(name);
    if !lock_dir.exists() {
        return false;
    }
    let pid_file = lock_dir.join("pid");
    fs::read_to_string(&pid_file)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .is_some_and(is_pid_alive)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingDebounce {
    first_ms: i64,
    last_ms: i64,
}

/// True when background auto-sync triggers are explicitly disabled via `TESSERA_NO_AUTO_SYNC`.
pub fn is_auto_sync_disabled() -> bool {
    env::var("TESSERA_NO_AUTO_SYNC").ok().is_some_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// True when `remote` is configured on `root` (local-only, no network I/O).
pub fn has_remote(root: &Path, remote: &str) -> bool {
    root.join(".git").exists()
        && git_run(root, &["remote", "get-url", remote])
            .is_ok_and(|out| out.status.success() && !out.stdout.is_empty())
}

/// True when `root` has local commits ahead of `remote` (or uncommitted edits when `include_dirty`).
pub fn has_local_changes(root: &Path, remote: &str, include_dirty: bool) -> bool {
    if !is_repo_root(root) {
        return false;
    }
    if include_dirty && dirty_lines(root).is_ok_and(|lines| !lines.is_empty()) {
        return true;
    }
    let Some(branch) = current_branch(root) else {
        return false;
    };
    if rev_parse(root, "HEAD").is_none() {
        return false;
    }
    let remote_ref = format!("refs/remotes/{remote}/{branch}");
    if rev_parse(root, &remote_ref).is_none() {
        return true;
    }
    git_run(
        root,
        &["rev-list", "--count", &format!("{remote_ref}..HEAD")],
    )
    .ok()
    .filter(|out| out.status.success())
    .and_then(|out| {
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<usize>()
            .ok()
    })
    .is_some_and(|n| n > 0)
}

fn spawn_detached_sync(cfg: &AppConfig, args: &[&str]) {
    let Ok(exe) = env::current_exe() else {
        return;
    };
    let mut cmd = Command::new(exe);
    cmd.arg("--root")
        .arg(&cfg.wiki_root)
        .arg("--cache-dir")
        .arg(&cfg.cache_dir)
        .arg("--direct")
        .args(args)
        .env("TESSERA_DEFAULT_ONLY", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = cmd.spawn();
}

/// Records a local write and spawns a detached debounced sync worker if one is not already active.
pub fn schedule_debounced_sync(cfg: &AppConfig, remote: &str) {
    if !cfg.sync.auto_push || is_auto_sync_disabled() || !has_remote(&cfg.wiki_root, remote) {
        return;
    }
    let sync_cache = sync_cache_dir_for(cfg, None);
    let _ = fs::create_dir_all(&sync_cache);
    let now_ms = Timestamp::now().as_millisecond();
    let pending_path = sync_cache.join("pending.json");
    let first_ms = fs::read_to_string(&pending_path)
        .ok()
        .and_then(|s| serde_json::from_str::<PendingDebounce>(&s).ok())
        .filter(|p| p.first_ms <= now_ms)
        .map_or(now_ms, |p| p.first_ms);
    let pending = PendingDebounce {
        first_ms,
        last_ms: now_ms,
    };
    let tmp = sync_cache.join(format!("pending.json.tmp.{}", std::process::id()));
    if let Ok(encoded) = serde_json::to_string(&pending)
        && fs::write(&tmp, encoded).is_ok()
    {
        let _ = fs::rename(&tmp, &pending_path);
    }
    if !is_lock_alive(&sync_cache, "debounce.lock") {
        spawn_detached_sync(cfg, &["sync", "run", "--remote", remote, "--debounced"]);
    }
}

/// Spawns an immediate detached sync when auto-push is enabled and `remote` is configured.
pub fn trigger_sync_now(cfg: &AppConfig, remote: &str) {
    if !cfg.sync.auto_push || is_auto_sync_disabled() || !has_remote(&cfg.wiki_root, remote) {
        return;
    }
    spawn_detached_sync(cfg, &["sync", "run", "--remote", remote]);
}

/// Waits until the debounced quiet window (or `max_wait_secs` ceiling) elapses.
/// Returns `Ok(false)` when another debounce worker already owns the wait.
pub fn wait_for_debounce(cfg: &AppConfig, cache_dir_override: Option<&Path>) -> Result<bool> {
    let sync_cache = sync_cache_dir_for(cfg, cache_dir_override);
    let Some(_guard) = try_acquire_lock(&sync_cache, "debounce.lock")? else {
        return Ok(false);
    };
    let pending_path = sync_cache.join("pending.json");
    let debounce_ms = (cfg.sync.debounce_secs as i64).saturating_mul(1000);
    let max_wait_ms =
        (cfg.sync.max_wait_secs.max(cfg.sync.debounce_secs) as i64).saturating_mul(1000);
    while let Some(pending) = fs::read_to_string(&pending_path)
        .ok()
        .and_then(|s| serde_json::from_str::<PendingDebounce>(&s).ok())
    {
        let now_ms = Timestamp::now().as_millisecond();
        let target = pending
            .last_ms
            .saturating_add(debounce_ms)
            .min(pending.first_ms.saturating_add(max_wait_ms));
        if now_ms >= target {
            let _ = fs::remove_file(&pending_path);
            break;
        }
        thread::sleep(Duration::from_millis((target - now_ms) as u64));
    }
    Ok(true)
}

/// Spawns a non-blocking detached `sync run --pull` if the last sync is older than `stale_pull_secs`.
pub fn trigger_stale_pull(cfg: &AppConfig, sync_cache: &Path, now_ms: i64) {
    if cfg.sync.stale_pull_secs == 0
        || is_auto_sync_disabled()
        || !has_remote(&cfg.wiki_root, "origin")
        || is_lock_alive(sync_cache, "sync.lock")
    {
        return;
    }
    let stale_ms = (cfg.sync.stale_pull_secs as i64).saturating_mul(1000);
    let state = load_sync_state(sync_cache);
    if let Some(last_raw) = state.last_run_at.as_deref()
        && let Ok(ts) = last_raw.parse::<Timestamp>()
        && now_ms.saturating_sub(ts.as_millisecond()) < stale_ms
    {
        return;
    }
    let stamp_path = sync_cache.join("pull-trigger.ms");
    if let Some(prev_ms) = fs::read_to_string(&stamp_path)
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        && now_ms.saturating_sub(prev_ms) < stale_ms
    {
        return;
    }
    let _ = fs::create_dir_all(sync_cache);
    let tmp = sync_cache.join(format!("pull-trigger.ms.tmp.{}", std::process::id()));
    if fs::write(&tmp, format!("{now_ms}\n")).is_ok() {
        let _ = fs::rename(&tmp, &stamp_path);
    }
    spawn_detached_sync(cfg, &["sync", "run", "--pull"]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DirtyEntry {
    x: char,
    y: char,
    path: String,
    orig_path: Option<String>,
}

impl DirtyEntry {
    fn is_unmerged(&self) -> bool {
        self.x == 'U'
            || self.y == 'U'
            || (self.x == 'A' && self.y == 'A')
            || (self.x == 'D' && self.y == 'D')
    }

    fn is_deleted(&self) -> bool {
        self.y == 'D' || (self.x == 'D' && self.y == ' ')
    }
}

fn parse_porcelain_z(raw: &[u8]) -> Vec<DirtyEntry> {
    let mut parts = raw.split(|&b| b == 0).peekable();
    let mut out = Vec::new();
    while let Some(chunk) = parts.next() {
        if chunk.len() < 4 || chunk[2] != b' ' {
            continue;
        }
        let x = chunk[0] as char;
        let y = chunk[1] as char;
        let path = String::from_utf8_lossy(&chunk[3..]).into_owned();
        let orig_path = if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            parts
                .next()
                .map(|p| String::from_utf8_lossy(p).into_owned())
        } else {
            None
        };
        if path == ".wiki-write.lock" || path.starts_with(".wiki-write.lock/") {
            continue;
        }
        out.push(DirtyEntry {
            x,
            y,
            path,
            orig_path,
        });
    }
    out
}

fn dirty_entries(dir: &Path) -> Result<Vec<DirtyEntry>> {
    let out = git_run(dir, &["status", "--porcelain", "-uall", "-z"])?;
    if !out.status.success() {
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    Ok(parse_porcelain_z(&out.stdout))
}

fn is_protected_path(cfg: &AppConfig, rel: &str) -> bool {
    let first = rel.split('/').next().unwrap_or("");
    PROTECTED_TOP_LEVEL.contains(&first) || cfg.private_areas.contains(first)
}

fn path_label(rel: &str) -> String {
    for prefix in [
        "concepts/",
        "entities/",
        "projects/",
        "investigations/",
        "sources/",
    ] {
        if rel.starts_with(prefix)
            && let Some(stripped) = rel.strip_suffix(".md")
        {
            return stripped.to_owned();
        }
    }
    if rel.starts_with("tasks/") {
        return "tasks".into();
    }
    if rel.starts_with("cards/") {
        return "cards".into();
    }
    if rel.starts_with(".tessera/events/") {
        return "events".into();
    }
    rel.to_owned()
}

fn summarize_targets(paths: &[String]) -> String {
    let primary: Vec<&String> = paths.iter().filter(|p| !is_generated_path(p)).collect();
    let chosen: Vec<&str> = if primary.is_empty() {
        paths.iter().map(String::as_str).collect()
    } else {
        primary.into_iter().map(String::as_str).collect()
    };
    let mut labels = Vec::new();
    let mut seen = BTreeSet::new();
    for rel in chosen {
        let label = path_label(rel);
        if seen.insert(label.clone()) {
            labels.push(label);
        }
    }
    match labels.len() {
        0 => "wiki".into(),
        1 => labels[0].clone(),
        2..=3 => labels.join(", "),
        n => format!("{} and {} more", labels[0], n - 1),
    }
}

fn format_autocommit_message(paths: &[String], source: Option<&str>) -> String {
    let summary = summarize_targets(paths);
    let suffix = source
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!(" ({s})"))
        .unwrap_or_default();
    let mut msg = format!("Edit {summary}{suffix}");
    let listed: Vec<&String> = paths.iter().filter(|p| !is_generated_path(p)).collect();
    if listed.len() > 3 {
        msg.push('\n');
        for p in listed {
            msg.push_str(&format!("\n- {p}"));
        }
    }
    msg
}

fn format_coalesced_message(subjects: &[String], paths: &[String]) -> String {
    let mut unique = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in subjects {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed == "Rebuild the index" {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            unique.push(trimmed.to_owned());
        }
    }
    if unique.is_empty() {
        return with_auto_trailer("Rebuild the index");
    }
    if unique.len() == 1 {
        return with_auto_trailer(&unique[0]);
    }
    if unique.len() == 2 && unique[0].len() + unique[1].len() + 2 <= 72 {
        return with_auto_trailer(&format!("{}; {}", unique[0], unique[1]));
    }
    let mut msg = format!("Update {}\n", summarize_targets(paths));
    for subject in &unique {
        msg.push_str(&format!("\n- {subject}"));
    }
    with_auto_trailer(&msg)
}

fn autocommit_dirty_tree(cfg: &AppConfig, source: Option<&str>) -> Result<(bool, bool)> {
    let root = &cfg.wiki_root;
    let _wlock = WriteLock::acquire(root)?;
    let entries = dirty_entries(root)?;
    if entries.is_empty() {
        return Ok((false, false));
    }
    for entry in &entries {
        if entry.is_unmerged() {
            return Err(TesseraError::Git(format!(
                "refusing to autocommit unresolved conflict in {}",
                entry.path
            )));
        }
        if is_protected_path(cfg, &entry.path)
            || entry
                .orig_path
                .as_deref()
                .is_some_and(|p| is_protected_path(cfg, p))
        {
            return Err(TesseraError::Policy(format!(
                "refusing to autocommit protected path {}",
                entry.path
            )));
        }
        if !entry.is_deleted() {
            let abs = root.join(&entry.path);
            if let Ok(bytes) = fs::read(&abs)
                && let Ok(text) = std::str::from_utf8(&bytes)
                && policy::contains_secret(text)
            {
                return Err(TesseraError::Policy(format!(
                    "refusing to autocommit {}: potential secret detected",
                    entry.path
                )));
            }
        }
    }

    let mut commit_rels = BTreeSet::new();
    let mut summary_rels = Vec::new();
    for entry in &entries {
        commit_rels.insert(entry.path.clone());
        summary_rels.push(entry.path.clone());
        if let Some(orig) = &entry.orig_path {
            commit_rels.insert(orig.clone());
        }
    }
    let mut wrote_indexes = false;
    if commit_rels.iter().any(|p| !is_generated_path(p)) {
        for abs in write_changed_indexes(cfg)? {
            let rel = abs
                .strip_prefix(root)
                .unwrap_or(&abs)
                .to_string_lossy()
                .replace('\\', "/");
            commit_rels.insert(rel);
            wrote_indexes = true;
        }
    }

    let msg = format_autocommit_message(&summary_rels, source);
    let abs_paths: Vec<PathBuf> = commit_rels.iter().map(|r| root.join(r)).collect();
    let committed = git_commit_files(root, &abs_paths, &msg)?;
    Ok((committed, committed && wrote_indexes))
}

fn protected_dream_commits(sync_cache: &Path) -> BTreeSet<String> {
    let Some(dream_dir) = sync_cache.parent().map(|p| p.join("dream")) else {
        return BTreeSet::new();
    };
    load_dream_state(&dream_dir)
        .runs
        .into_iter()
        .filter(|r| !r.reverted)
        .flat_map(|r| r.commits)
        .collect()
}

fn commit_field(root: &Path, sha: &str, fmt: &str) -> Option<String> {
    let out = git_run(root, &["log", "-1", &format!("--format={fmt}"), sha]).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Squashes contiguous unpushed `Tessera-Auto: true` commits immediately below `HEAD`
/// into one commit, stopping at merge commits, manual commits, or protected dream SHAs.
fn coalesce_unpushed_auto_commits(
    root: &Path,
    remote_sha: &str,
    protected: &BTreeSet<String>,
) -> Result<usize> {
    let Some(orig_head) = rev_parse(root, "HEAD") else {
        return Ok(0);
    };
    if orig_head == remote_sha {
        return Ok(0);
    }
    let out = git_run(
        root,
        &["rev-list", "--parents", &format!("{remote_sha}..HEAD")],
    )?;
    if !out.status.success() {
        return Ok(0);
    }
    let mut run: Vec<(String, String)> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 2 {
            break;
        }
        let (sha, parent) = (parts[0], parts[1]);
        if protected.contains(sha) {
            break;
        }
        let Some(body) = commit_field(root, sha, "%B") else {
            break;
        };
        if !is_auto_commit_message(&body) {
            break;
        }
        run.push((sha.to_owned(), parent.to_owned()));
    }
    if run.len() < 2 {
        return Ok(0);
    }
    let squash_base = run.last().expect("non-empty run").1.clone();
    // Skip squashing if the burst cancels out to an empty net diff (e.g. write + undo).
    let net_diff = git_run(root, &["diff", "--quiet", &squash_base, "HEAD"])?;
    if net_diff.status.success() {
        return Ok(0);
    }

    let mut subjects = Vec::with_capacity(run.len());
    for (sha, _) in run.iter().rev() {
        if let Some(subj) = commit_field(root, sha, "%s") {
            subjects.push(subj.trim().to_owned());
        }
    }
    let names_out = git_run(root, &["diff", "--name-only", &squash_base, "HEAD"])?;
    let paths: Vec<String> = String::from_utf8_lossy(&names_out.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let msg = format_coalesced_message(&subjects, &paths);

    let reset = git_run(root, &["reset", "--soft", &squash_base])?;
    if !reset.status.success() {
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&reset.stderr).trim().to_owned(),
        ));
    }
    let commit = git_cmd_unsigned(root)
        .args(["commit", "--quiet", "-m", &msg])
        .output()?;
    if !commit.status.success() {
        let _ = git_run(root, &["reset", "--soft", &orig_head]);
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&commit.stderr).trim().to_owned(),
        ));
    }
    Ok(run.len())
}

#[derive(Debug)]
enum RebaseOutcome {
    Rebased,
    RebasedAuto,
    Conflict(Vec<String>),
    NotEligible,
}

fn unmerged_paths(root: &Path) -> Result<Vec<String>> {
    let out = git_run(root, &["diff", "--name-only", "--diff-filter=U"])?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}

fn count_rebase_eligible_commits(
    root: &Path,
    remote_sha: &str,
    protected: &BTreeSet<String>,
) -> Option<usize> {
    let out = git_run(
        root,
        &["rev-list", "--parents", &format!("{remote_sha}..HEAD")],
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut count = 0usize;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 2 || protected.contains(parts[0]) {
            return None;
        }
        let body = commit_field(root, parts[0], "%B")?;
        if !is_auto_commit_message(&body) {
            return None;
        }
        count += 1;
        if count > MAX_REBASE_COMMITS {
            return None;
        }
    }
    (count > 0).then_some(count)
}

fn try_rebase_auto_commits(
    cfg: &AppConfig,
    remote_sha: &str,
    remote_ref: &str,
    protected: &BTreeSet<String>,
) -> Result<RebaseOutcome> {
    let root = &cfg.wiki_root;
    let Some(count) = count_rebase_eligible_commits(root, remote_sha, protected) else {
        return Ok(RebaseOutcome::NotEligible);
    };
    let mut step = git_cmd_unsigned(root)
        .args(["rebase", "--quiet", remote_ref])
        .output()?;
    if step.status.success() {
        return Ok(RebaseOutcome::Rebased);
    }
    for _ in 0..(count + 4) {
        let unmerged = unmerged_paths(root)?;
        if !unmerged.is_empty() {
            if !stage_resolved_generated_conflicts(cfg, &unmerged)? {
                let _ = git_run(root, &["rebase", "--abort"]);
                return Ok(RebaseOutcome::Conflict(unmerged));
            }
            step = git_cmd_unsigned(root)
                .env("GIT_EDITOR", "true")
                .args(["rebase", "--continue"])
                .output()?;
            if step.status.success() {
                return Ok(RebaseOutcome::RebasedAuto);
            }
            continue;
        }
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&step.stdout),
            String::from_utf8_lossy(&step.stderr)
        )
        .to_ascii_lowercase();
        if combined.contains("nothing to commit")
            || combined.contains("empty")
            || combined.contains("no changes")
        {
            step = git_cmd_unsigned(root).args(["rebase", "--skip"]).output()?;
            if step.status.success() {
                return Ok(RebaseOutcome::RebasedAuto);
            }
            continue;
        }
        let _ = git_run(root, &["rebase", "--abort"]);
        return Ok(RebaseOutcome::NotEligible);
    }
    let _ = git_run(root, &["rebase", "--abort"]);
    Ok(RebaseOutcome::NotEligible)
}

fn dirty_lines(dir: &Path) -> Result<Vec<String>> {
    Ok(dirty_entries(dir)?
        .into_iter()
        .map(|e| format!("{}{} {}", e.x, e.y, e.path))
        .collect())
}

/// Deterministically merges two OKF `log.md` files by `## YYYY-MM-DD` section
/// (newest dates first, deduplicating bullets per date). Returns `None` on non-standard prose.
pub fn merge_log_markdown(ours: &str, theirs: &str) -> Option<String> {
    let parse = |raw: &str| -> Option<(String, BTreeMap<String, Vec<String>>)> {
        let mut title = "# Update Log".to_owned();
        let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut current: Option<String> = None;
        for raw_line in raw.replace("\r\n", "\n").lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if current.is_none() && trimmed.starts_with("# ") {
                title = trimmed.to_owned();
                continue;
            }
            if let Some(date) = trimmed.strip_prefix("## ").map(str::trim) {
                if calendar::validate_civil_date(date).is_err() {
                    return None;
                }
                current = Some(date.to_owned());
                sections.entry(date.to_owned()).or_default();
                continue;
            }
            if let Some(bullet) = trimmed
                .strip_prefix("* ")
                .or_else(|| trimmed.strip_prefix("- "))
                && let Some(date) = &current
            {
                sections
                    .entry(date.clone())
                    .or_default()
                    .push(bullet.trim().to_owned());
                continue;
            }
            return None;
        }
        Some((title, sections))
    };

    let (title_a, sec_a) = parse(ours)?;
    let (title_b, sec_b) = parse(theirs)?;
    let mut dates: Vec<String> = sec_a
        .keys()
        .chain(sec_b.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    dates.sort_by(|a, b| b.cmp(a));

    let mut lines = vec![if !title_a.is_empty() {
        title_a
    } else {
        title_b
    }];
    for date in dates {
        let mut seen = BTreeSet::new();
        let mut merged = Vec::new();
        for item in sec_a
            .get(&date)
            .into_iter()
            .flatten()
            .chain(sec_b.get(&date).into_iter().flatten())
        {
            if seen.insert(item.clone()) {
                merged.push(item.clone());
            }
        }
        if merged.is_empty() {
            continue;
        }
        lines.push(String::new());
        lines.push(format!("## {date}"));
        lines.push(String::new());
        for entry in merged {
            lines.push(format!("* {entry}"));
        }
    }
    Some(format!("{}\n", lines.join("\n")))
}

fn is_generated_path(rel: &str) -> bool {
    rel == "index.md" || rel.ends_with("/index.md") || rel == "log.md"
}

fn write_changed_indexes(cfg: &AppConfig) -> Result<Vec<PathBuf>> {
    let mut changed = Vec::new();
    for (abs, text) in render_indexes(cfg, "default", Timestamp::now().as_millisecond())? {
        let prev = fs::read_to_string(&abs).ok();
        if prev.as_deref() == Some(text.as_str()) {
            continue;
        }
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&abs, &text)?;
        changed.push(abs);
    }
    Ok(changed)
}

fn stage_resolved_generated_conflicts(cfg: &AppConfig, unmerged: &[String]) -> Result<bool> {
    if unmerged.is_empty() || !unmerged.iter().all(|p| is_generated_path(p)) {
        return Ok(false);
    }
    let root = &cfg.wiki_root;
    let mut to_stage: Vec<String> = unmerged.to_vec();

    if unmerged.iter().any(|p| p == "log.md") {
        let ours = git_run(root, &["show", ":2:log.md"])?;
        let theirs = git_run(root, &["show", ":3:log.md"])?;
        if !ours.status.success() || !theirs.status.success() {
            return Ok(false);
        }
        let Some(merged) = merge_log_markdown(
            &String::from_utf8_lossy(&ours.stdout),
            &String::from_utf8_lossy(&theirs.stdout),
        ) else {
            return Ok(false);
        };
        fs::write(root.join("log.md"), merged)?;
    }
    if unmerged.iter().any(|p| p == "index.md") {
        let base = git_run(root, &["show", ":2:index.md"])?;
        let chosen = if base.status.success() {
            base
        } else {
            git_run(root, &["show", ":3:index.md"])?
        };
        if chosen.status.success() {
            fs::write(root.join("index.md"), &chosen.stdout)?;
        }
    }

    for abs in write_changed_indexes(cfg)? {
        let rel = abs
            .strip_prefix(root)
            .unwrap_or(&abs)
            .to_string_lossy()
            .replace('\\', "/");
        if !to_stage.contains(&rel) {
            to_stage.push(rel);
        }
    }

    let mut add_args = vec!["add", "-A", "--"];
    for s in &to_stage {
        add_args.push(s.as_str());
    }
    let add = git_run(root, &add_args)?;
    if !add.status.success() {
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&add.stderr).trim().to_owned(),
        ));
    }
    Ok(true)
}

fn resolve_generated_conflicts(cfg: &AppConfig, unmerged: &[String]) -> Result<bool> {
    if !stage_resolved_generated_conflicts(cfg, unmerged)? {
        return Ok(false);
    }
    let commit = git_cmd_unsigned(&cfg.wiki_root)
        .args(["commit", "--quiet", "--no-edit"])
        .output()?;
    if !commit.status.success() {
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&commit.stderr).trim().to_owned(),
        ));
    }
    Ok(true)
}

pub fn sync_default(
    cfg: &AppConfig,
    remote: &str,
    pull_only: bool,
    push_only: bool,
    cache_dir_override: Option<&Path>,
) -> Result<SyncOutcome> {
    sync_with_options(
        cfg,
        &SyncOptions {
            remote: remote.to_owned(),
            pull_only,
            push_only,
            cache_dir_override: cache_dir_override.map(Path::to_path_buf),
            ..SyncOptions::default()
        },
    )
}

pub fn sync_with_options(cfg: &AppConfig, opts: &SyncOptions) -> Result<SyncOutcome> {
    let remote = opts.remote.as_str();
    let pull_only = opts.pull_only;
    let push_only = opts.push_only;
    if pull_only && push_only {
        return Err(validation("sync takes at most one of --pull or --push"));
    }
    let root = &cfg.wiki_root;
    let cache_dir = sync_cache_dir_for(cfg, opts.cache_dir_override.as_deref());
    let at = Timestamp::now().to_string();

    if !is_repo_root(root) {
        return Err(validation(format!(
            "{} is not a Git repository",
            root.display()
        )));
    }
    let branch = current_branch(root).ok_or_else(|| {
        validation(format!(
            "{} is on a detached HEAD; check out a branch before syncing",
            root.display()
        ))
    })?;
    let remote_res = git_run(root, &["remote", "get-url", remote])?;
    if !remote_res.status.success() {
        return Err(validation(format!(
            "no git remote \"{remote}\" configured in {}",
            root.display()
        )));
    }
    let remote_url = String::from_utf8_lossy(&remote_res.stdout)
        .trim()
        .to_owned();

    let Some(_sync_lock) = try_acquire_lock(&cache_dir, "sync.lock")? else {
        return Ok(SyncOutcome {
            status: "skipped".into(),
            reason: Some("another sync is already in progress".into()),
            at,
            root: root.clone(),
            remote: remote.to_owned(),
            remote_url,
            branch,
            head_before: None,
            head: None,
            pulled: false,
            merge_mode: None,
            reindexed: false,
            pushed: false,
            autocommitted: false,
            coalesced: 0,
        });
    };

    let mut state = load_sync_state(&cache_dir);
    state.last_run_at = Some(at.clone());
    state.remote = Some(remote.to_owned());
    state.remote_url = Some(remote_url.clone());
    state.branch = Some(branch.clone());

    let mut autocommitted = false;
    let mut reindexed = false;
    let dirty_before = dirty_lines(root)?;
    if !dirty_before.is_empty() {
        if opts.autocommit {
            match autocommit_dirty_tree(cfg, opts.autocommit_source.as_deref()) {
                Ok((committed, wrote_indexes)) => {
                    autocommitted = committed;
                    reindexed = wrote_indexes;
                }
                Err(err) => {
                    state.last_status = Some("error".into());
                    state.last_error = Some(err.to_string());
                    let _ = save_sync_state(&cache_dir, &state);
                    return Err(err);
                }
            }
        } else {
            let sample = dirty_before
                .iter()
                .take(5)
                .map(|l| l.trim())
                .collect::<Vec<_>>()
                .join(", ");
            let reason = format!("working tree has uncommitted changes ({sample})");
            state.last_status = Some("skipped".into());
            state.last_reason = Some(reason.clone());
            let _ = save_sync_state(&cache_dir, &state);
            return Ok(SyncOutcome {
                status: "skipped".into(),
                reason: Some(reason),
                at,
                root: root.clone(),
                remote: remote.to_owned(),
                remote_url,
                branch,
                head_before: None,
                head: None,
                pulled: false,
                merge_mode: None,
                reindexed: false,
                pushed: false,
                autocommitted: false,
                coalesced: 0,
            });
        }
    }

    let protected = protected_dream_commits(&cache_dir);
    let remote_ref = format!("refs/remotes/{remote}/{branch}");
    let mut head_before: Option<String> = None;
    let mut head_after = String::new();
    let mut pulled = false;
    let mut merge_mode: Option<String> = None;
    let mut pushed = false;
    let mut coalesced = 0usize;

    for attempt in 1..=MAX_PUSH_RETRY_ATTEMPTS {
        if !push_only {
            let fetch = git_run(root, &["fetch", "--quiet", "--prune", remote])?;
            if !fetch.status.success() {
                let err = format!(
                    "git fetch {remote} failed: {}",
                    String::from_utf8_lossy(&fetch.stderr).trim()
                );
                state.last_status = Some("error".into());
                state.last_error = Some(err.clone());
                let _ = save_sync_state(&cache_dir, &state);
                return Err(TesseraError::Git(err));
            }
        }

        let remote_sha;
        {
            let _wlock = WriteLock::acquire(root)?;
            let dirty_now = dirty_lines(root)?;
            if !dirty_now.is_empty() {
                let reason = "working tree changed during fetch; skipping merge".to_owned();
                state.last_status = Some("skipped".into());
                state.last_reason = Some(reason.clone());
                let _ = save_sync_state(&cache_dir, &state);
                return Ok(SyncOutcome {
                    status: "skipped".into(),
                    reason: Some(reason),
                    at,
                    root: root.clone(),
                    remote: remote.to_owned(),
                    remote_url,
                    branch,
                    head_before,
                    head: None,
                    pulled,
                    merge_mode,
                    reindexed,
                    pushed: false,
                    autocommitted,
                    coalesced,
                });
            }

            let mut cur_head = rev_parse(root, "HEAD")
                .ok_or_else(|| validation(format!("{} has no commits yet", root.display())))?;
            if head_before.is_none() {
                head_before = Some(cur_head.clone());
            }
            remote_sha = rev_parse(root, &remote_ref);

            if !pull_only
                && opts.coalesce
                && let Some(rsha) = remote_sha.as_deref()
            {
                let squashed = coalesce_unpushed_auto_commits(root, rsha, &protected)?;
                if squashed > 0 {
                    coalesced += squashed;
                    cur_head = rev_parse(root, "HEAD").unwrap_or(cur_head);
                }
            }

            let mut this_pulled = false;

            if !push_only
                && let Some(rsha) = &remote_sha
                && rsha != &cur_head
            {
                let already = git_run(root, &["merge-base", "--is-ancestor", rsha, "HEAD"])?
                    .status
                    .success();
                if !already {
                    let can_ff = git_run(root, &["merge-base", "--is-ancestor", "HEAD", rsha])?
                        .status
                        .success();
                    if can_ff {
                        let ff = git_run(root, &["merge", "--quiet", "--ff-only", &remote_ref])?;
                        if !ff.status.success() {
                            return Err(TesseraError::Git(
                                String::from_utf8_lossy(&ff.stderr).trim().to_owned(),
                            ));
                        }
                        this_pulled = true;
                        merge_mode = Some("fast-forward".into());
                    } else {
                        let mut rebased = false;
                        if opts.coalesce {
                            match try_rebase_auto_commits(cfg, rsha, &remote_ref, &protected)? {
                                RebaseOutcome::Rebased => {
                                    this_pulled = true;
                                    merge_mode = Some("rebase".into());
                                    rebased = true;
                                }
                                RebaseOutcome::RebasedAuto => {
                                    this_pulled = true;
                                    merge_mode = Some("rebase-auto".into());
                                    rebased = true;
                                }
                                RebaseOutcome::Conflict(unmerged) => {
                                    let list = unmerged.join(", ");
                                    let err = format!(
                                        "merge conflicts in {list}; rebase aborted to keep the wiki clean. Resolve manually with: git -C {} merge {remote}/{branch}",
                                        root.display()
                                    );
                                    state.last_status = Some("conflict".into());
                                    state.last_error = Some(err.clone());
                                    state.conflicts = unmerged;
                                    let _ = save_sync_state(&cache_dir, &state);
                                    return Err(TesseraError::Git(err));
                                }
                                RebaseOutcome::NotEligible => {}
                            }
                        }
                        if !rebased {
                            let merge = git_cmd_unsigned(root)
                                .args([
                                    "merge",
                                    "--quiet",
                                    "--no-edit",
                                    "-m",
                                    &format!("Merge wiki changes from {remote}"),
                                    &remote_ref,
                                ])
                                .output()?;
                            if merge.status.success() {
                                this_pulled = true;
                                merge_mode = Some("merge".into());
                            } else {
                                let unmerged = unmerged_paths(root)?;
                                if resolve_generated_conflicts(cfg, &unmerged)? {
                                    this_pulled = true;
                                    merge_mode = Some("merge-auto".into());
                                } else {
                                    let _ = git_run(root, &["merge", "--abort"]);
                                    let list = unmerged.join(", ");
                                    let err = format!(
                                        "merge conflicts in {list}; merge aborted to keep the wiki clean. Resolve manually with: git -C {} merge {remote}/{branch}",
                                        root.display()
                                    );
                                    state.last_status = Some("conflict".into());
                                    state.last_error = Some(err.clone());
                                    state.conflicts = unmerged;
                                    let _ = save_sync_state(&cache_dir, &state);
                                    return Err(TesseraError::Git(err));
                                }
                            }
                        }
                    }
                }
            }

            if this_pulled {
                pulled = true;
                let changed = write_changed_indexes(cfg)?;
                if !changed.is_empty() {
                    let rels: Vec<String> = changed
                        .iter()
                        .map(|p| {
                            p.strip_prefix(root)
                                .unwrap_or(p)
                                .to_string_lossy()
                                .replace('\\', "/")
                        })
                        .collect();
                    let mut add_args = vec!["add", "-A", "--"];
                    for r in &rels {
                        add_args.push(r.as_str());
                    }
                    let _ = git_run(root, &add_args)?;
                    let now_head = rev_parse(root, "HEAD");
                    let can_amend = matches!(
                        merge_mode.as_deref(),
                        Some("rebase" | "rebase-auto" | "merge" | "merge-auto")
                    ) && now_head.as_deref() != remote_sha.as_deref()
                        && now_head.as_deref().is_some_and(|h| !protected.contains(h));
                    let cm_out = if can_amend {
                        git_cmd_unsigned(root)
                            .args(["commit", "--quiet", "--amend", "--no-edit"])
                            .output()?
                    } else {
                        let msg = with_auto_trailer("Rebuild the index");
                        let mut cm = git_cmd_unsigned(root);
                        cm.args(["commit", "--quiet", "-m", &msg, "--"]);
                        for r in &rels {
                            cm.arg(r);
                        }
                        cm.output()?
                    };
                    if !cm_out.status.success() {
                        return Err(TesseraError::Git(
                            String::from_utf8_lossy(&cm_out.stderr).trim().to_owned(),
                        ));
                    }
                    reindexed = true;
                }
            }

            head_after = rev_parse(root, "HEAD").unwrap_or(cur_head);
        }

        if pull_only || (!push_only && remote_sha.as_deref() == Some(head_after.as_str())) {
            break;
        }

        let has_upstream = git_run(
            root,
            &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
        )?
        .status
        .success();
        let refspec = format!("HEAD:refs/heads/{branch}");
        let mut args = vec!["push", "--quiet"];
        if !has_upstream {
            args.push("-u");
        }
        args.push(remote);
        args.push(&refspec);
        let push = git_run(root, &args)?;
        if push.status.success() {
            pushed = true;
            break;
        }
        let stderr = String::from_utf8_lossy(&push.stderr).trim().to_owned();
        if !push_only && attempt < MAX_PUSH_RETRY_ATTEMPTS && is_push_retryable(&stderr) {
            continue;
        }
        let err = format!("git push {remote} failed: {stderr}");
        state.last_status = Some("error".into());
        state.last_error = Some(err.clone());
        state.conflicts.clear();
        let _ = save_sync_state(&cache_dir, &state);
        return Err(TesseraError::Git(err));
    }

    state.last_status = Some("ok".into());
    state.last_succeeded_at = Some(at.clone());
    state.last_reason = None;
    state.last_error = None;
    state.conflicts.clear();
    state.head = Some(head_after.clone());
    state.pulled = Some(pulled);
    state.merge_mode = merge_mode.clone();
    state.reindexed = Some(reindexed);
    state.pushed = Some(pushed);
    let _ = save_sync_state(&cache_dir, &state);

    Ok(SyncOutcome {
        status: "ok".into(),
        reason: None,
        at,
        root: root.clone(),
        remote: remote.to_owned(),
        remote_url,
        branch,
        head_before,
        head: Some(head_after),
        pulled,
        merge_mode,
        reindexed,
        pushed,
        autocommitted,
        coalesced,
    })
}

pub fn git_sync_status(
    cfg: &AppConfig,
    remote: &str,
    cache_dir_override: Option<&Path>,
) -> Result<GitSyncStatus> {
    let root = &cfg.wiki_root;
    let cache_dir = sync_cache_dir_for(cfg, cache_dir_override);
    let is_repo = is_repo_root(root);
    let branch = if is_repo { current_branch(root) } else { None };
    let remote_url = if is_repo {
        git_run(root, &["remote", "get-url", remote])
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
    } else {
        None
    };
    let head = if is_repo {
        rev_parse(root, "HEAD")
    } else {
        None
    };
    let dirty = if is_repo {
        dirty_lines(root).map(|l| !l.is_empty()).unwrap_or(false)
    } else {
        false
    };

    let mut ahead = 0;
    let mut behind = 0;
    let mut has_remote_ref = false;
    if let (true, Some(br), Some(_)) = (is_repo, &branch, &remote_url) {
        let rref = format!("refs/remotes/{remote}/{br}");
        if rev_parse(root, &rref).is_some() {
            has_remote_ref = true;
            if let Ok(out) = git_run(
                root,
                &[
                    "rev-list",
                    "--left-right",
                    "--count",
                    &format!("HEAD...{rref}"),
                ],
            ) && out.status.success()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                let mut parts = text.split_whitespace();
                ahead = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                behind = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            }
        }
    }

    Ok(GitSyncStatus {
        root: root.clone(),
        is_repo,
        remote: remote.to_owned(),
        remote_url,
        branch,
        head,
        dirty,
        has_remote_ref,
        ahead,
        behind,
        schedule: sync_schedule_status(),
        state: load_sync_state(&cache_dir),
    })
}

// ---- Cross-platform scheduling (macOS launchd / Linux systemd --user) ---------------------------

fn systemd_user_dir() -> PathBuf {
    home_dir().join(".config/systemd/user")
}

fn launch_agent_plist(label: &str) -> PathBuf {
    home_dir().join(format!("Library/LaunchAgents/{label}.plist"))
}

fn sync_schedule_status_with(
    dir: &Path,
    backend: &str,
    candidates: &[&str],
    suffix: &str,
    is_loaded: impl Fn(&str) -> bool,
) -> ScheduleStatus {
    let mut first_installed: Option<ScheduleStatus> = None;
    for &label in candidates {
        let path = dir.join(format!("{label}{suffix}"));
        if !path.exists() {
            continue;
        }
        let loaded = is_loaded(label);
        let status = ScheduleStatus {
            backend: backend.into(),
            label: label.into(),
            path,
            installed: true,
            loaded,
        };
        if loaded {
            return status;
        }
        if first_installed.is_none() {
            first_installed = Some(status);
        }
    }
    first_installed.unwrap_or_else(|| {
        let label = candidates[0];
        ScheduleStatus {
            backend: backend.into(),
            label: label.into(),
            path: dir.join(format!("{label}{suffix}")),
            installed: false,
            loaded: false,
        }
    })
}

pub fn sync_schedule_status() -> ScheduleStatus {
    if cfg!(target_os = "macos") {
        let dir = home_dir().join("Library/LaunchAgents");
        sync_schedule_status_with(
            &dir,
            "launchd",
            MANAGED_LAUNCH_AGENT_LABELS,
            ".plist",
            |l| {
                Command::new("launchctl")
                    .args(["list", l])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
            },
        )
    } else {
        let dir = systemd_user_dir();
        sync_schedule_status_with(&dir, "systemd", MANAGED_SYSTEMD_TIMERS, "", |unit| {
            Command::new("systemctl")
                .args(["--user", "is-active", "--quiet", unit])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        })
    }
}

pub fn install_sync_schedule(
    cfg: &AppConfig,
    remote: &str,
    interval_secs: u64,
) -> Result<ScheduleStatus> {
    if interval_secs < 30 {
        return Err(validation("--interval must be at least 30 seconds"));
    }
    let bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("tessera"));
    if cfg!(target_os = "macos") {
        let plist_path = launch_agent_plist(SYNC_LAUNCH_AGENT_LABEL);
        if let Some(p) = plist_path.parent() {
            fs::create_dir_all(p)?;
        }
        let log_path = sync_cache_dir().join("launchd.log");
        fs::create_dir_all(sync_cache_dir())?;
        let mut args = vec![
            bin.to_string_lossy().to_string(),
            "sync".into(),
            "run".into(),
        ];
        if remote != "origin" {
            args.push("--remote".into());
            args.push(remote.to_owned());
        }
        let args_xml = args
            .iter()
            .map(|a| format!("\t\t<string>{}</string>", xml_escape(a)))
            .collect::<Vec<_>>()
            .join("\n");
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n<dict>\n\
             \t<key>Label</key><string>{SYNC_LAUNCH_AGENT_LABEL}</string>\n\
             \t<key>ProgramArguments</key><array>\n{args_xml}\n\t</array>\n\
             \t<key>StartInterval</key><integer>{interval_secs}</integer>\n\
             \t<key>ThrottleInterval</key><integer>{DEFAULT_SYNC_THROTTLE}</integer>\n\
             \t<key>EnvironmentVariables</key><dict>\n\
             \t\t<key>TESSERA_DEFAULT_ONLY</key><string>1</string>\n\
             \t\t<key>GIT_TERMINAL_PROMPT</key><string>0</string>\n\
             \t\t<key>TESSERA_HOME</key><string>{}</string>\n\
             \t</dict>\n\
             \t<key>StandardOutPath</key><string>{}</string>\n\
             \t<key>StandardErrorPath</key><string>{}</string>\n\
             </dict>\n</plist>\n",
            xml_escape(&cfg.wiki_root.to_string_lossy()),
            xml_escape(&log_path.to_string_lossy()),
            xml_escape(&log_path.to_string_lossy()),
        );
        fs::write(&plist_path, plist)?;
        let _ = Command::new("launchctl")
            .args(["unload", &plist_path.to_string_lossy()])
            .output();
        let _ = Command::new("launchctl")
            .args(["load", "-w", &plist_path.to_string_lossy()])
            .output();
    } else {
        let dir = systemd_user_dir();
        fs::create_dir_all(&dir)?;
        let remote_flag = if remote != "origin" {
            format!(" --remote {remote}")
        } else {
            String::new()
        };
        let service = format!(
            "[Unit]\nDescription=Tessera default-space Git sync\n\n\
             [Service]\nType=oneshot\n\
             Environment=TESSERA_DEFAULT_ONLY=1\n\
             Environment=GIT_TERMINAL_PROMPT=0\n\
             Environment=TESSERA_HOME={}\n\
             ExecStart={} sync run{remote_flag}\n",
            cfg.wiki_root.display(),
            bin.display(),
        );
        let timer = format!(
            "[Unit]\nDescription=Periodic Tessera Git sync\n\n\
             [Timer]\nOnBootSec=2min\nOnUnitActiveSec={interval_secs}s\nPersistent=true\n\n\
             [Install]\nWantedBy=timers.target\n"
        );
        fs::write(dir.join(format!("{SYNC_SYSTEMD_UNIT}.service")), service)?;
        fs::write(dir.join(format!("{SYNC_SYSTEMD_UNIT}.timer")), timer)?;
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        let _ = Command::new("systemctl")
            .args([
                "--user",
                "enable",
                "--now",
                &format!("{SYNC_SYSTEMD_UNIT}.timer"),
            ])
            .output();
    }
    Ok(sync_schedule_status())
}

pub fn uninstall_sync_schedule() -> Result<bool> {
    if cfg!(target_os = "macos") {
        let plist = launch_agent_plist(SYNC_LAUNCH_AGENT_LABEL);
        let _ = Command::new("launchctl")
            .args(["unload", &plist.to_string_lossy()])
            .output();
        let existed = plist.exists();
        let _ = fs::remove_file(plist);
        Ok(existed)
    } else {
        let dir = systemd_user_dir();
        let timer = dir.join(format!("{SYNC_SYSTEMD_UNIT}.timer"));
        let service = dir.join(format!("{SYNC_SYSTEMD_UNIT}.service"));
        let _ = Command::new("systemctl")
            .args([
                "--user",
                "disable",
                "--now",
                &format!("{SYNC_SYSTEMD_UNIT}.timer"),
            ])
            .output();
        let existed = timer.exists() || service.exists();
        let _ = fs::remove_file(timer);
        let _ = fs::remove_file(service);
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        Ok(existed)
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiki_ops::{CaptureRequest, capture, init_wiki};
    use tempfile::TempDir;

    #[test]
    fn merges_log_markdown_deterministically() {
        let a = "# Update Log\n\n## 2026-12-12\n\n* **Creation**: Added A.\n* Shared.\n";
        let b = "# Update Log\n\n## 2026-12-13\n\n* **Creation**: Added B.\n\n## 2026-12-12\n\n* Shared.\n* **Update**: Edited C.\n";
        let merged = merge_log_markdown(a, b).unwrap();
        assert!(merged.contains("## 2026-12-13\n\n* **Creation**: Added B."));
        assert!(merged.contains("* **Creation**: Added A."));
        assert!(merged.contains("* **Update**: Edited C."));
        assert_eq!(merged.matches("* Shared.").count(), 1);
    }

    #[test]
    fn sync_default_resolves_divergent_log_and_index_conflicts_cleanly() {
        let tmp = TempDir::new().unwrap();
        let bare = tmp.path().join("remote.git");
        let a_root = tmp.path().join("host-a");
        let b_root = tmp.path().join("host-b");

        assert!(
            Command::new("git")
                .args(["init", "--bare", "--quiet"])
                .arg(&bare)
                .status()
                .unwrap()
                .success()
        );
        init_wiki(&a_root, "human:admin", true).unwrap();
        assert!(
            Command::new("git")
                .args(["-C"])
                .arg(&a_root)
                .args(["remote", "add", "origin"])
                .arg(&bare)
                .status()
                .unwrap()
                .success()
        );

        let cfg_a = AppConfig::from_paths(a_root.clone(), tmp.path().join("cache-a")).unwrap();
        let sync1 = sync_default(
            &cfg_a,
            "origin",
            false,
            false,
            Some(&tmp.path().join("s-a")),
        )
        .unwrap();
        assert_eq!(sync1.status, "ok");
        assert!(sync1.pushed);

        assert!(
            Command::new("git")
                .args(["clone", "--quiet"])
                .arg(&bare)
                .arg(&b_root)
                .status()
                .unwrap()
                .success()
        );
        let cfg_b = AppConfig::from_paths(b_root.clone(), tmp.path().join("cache-b")).unwrap();

        // Both hosts capture different concepts simultaneously -> log.md & index.md diverge!
        capture(
            &cfg_a,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Concept".into()),
                title: Some("Alpha".into()),
                description: Some("First concept.".into()),
                ..Default::default()
            },
            true,
        )
        .unwrap();
        sync_default(
            &cfg_a,
            "origin",
            false,
            false,
            Some(&tmp.path().join("s-a")),
        )
        .unwrap();

        capture(
            &cfg_b,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Concept".into()),
                title: Some("Beta".into()),
                description: Some("Second concept.".into()),
                ..Default::default()
            },
            true,
        )
        .unwrap();
        let sync_b = sync_default(
            &cfg_b,
            "origin",
            false,
            false,
            Some(&tmp.path().join("s-b")),
        )
        .unwrap();
        assert_eq!(sync_b.status, "ok");
        assert!(sync_b.pulled);
        assert!(sync_b.pushed);
        assert!(b_root.join("concepts/alpha.md").exists());
        assert!(b_root.join("concepts/beta.md").exists());
        let log = fs::read_to_string(b_root.join("log.md")).unwrap();
        assert!(log.contains("Alpha") && log.contains("Beta"));
    }

    #[test]
    fn schedule_status_detects_nomos_managed_unit_and_prefers_loaded() {
        let tmp = TempDir::new().unwrap();
        let absent =
            sync_schedule_status_with(tmp.path(), "systemd", MANAGED_SYSTEMD_TIMERS, "", |_| false);
        assert_eq!(absent.label, "tessera-sync.timer");
        assert!(!absent.installed && !absent.loaded);

        fs::write(tmp.path().join("dev.mise.tessera-sync-timer.timer"), "").unwrap();
        let nomos =
            sync_schedule_status_with(tmp.path(), "systemd", MANAGED_SYSTEMD_TIMERS, "", |u| {
                u == "dev.mise.tessera-sync-timer.timer"
            });
        assert_eq!(nomos.label, "dev.mise.tessera-sync-timer.timer");
        assert!(nomos.installed && nomos.loaded);

        // An unloaded tessera timer does not shadow an active nomos timer.
        fs::write(tmp.path().join("tessera-sync.timer"), "").unwrap();
        let preferred =
            sync_schedule_status_with(tmp.path(), "systemd", MANAGED_SYSTEMD_TIMERS, "", |u| {
                u == "dev.mise.tessera-sync-timer.timer"
            });
        assert_eq!(preferred.label, "dev.mise.tessera-sync-timer.timer");
        assert!(preferred.loaded);
    }

    #[test]
    fn push_retry_classifies_concurrent_rejections_only() {
        assert!(is_push_retryable(
            "! [rejected] HEAD -> main (non-fast-forward)"
        ));
        assert!(is_push_retryable("! [rejected] HEAD -> main (fetch first)"));
        assert!(is_push_retryable(
            "error: cannot lock ref 'refs/heads/main'"
        ));
        assert!(is_push_retryable("! [rejected] HEAD -> main (stale info)"));
        assert!(!is_push_retryable(
            "! [remote rejected] main -> main (pre-receive hook declined)"
        ));
        assert!(!is_push_retryable("Permission denied (publickey)."));
    }

    #[test]
    fn sync_default_retries_when_remote_advances_before_push() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = TempDir::new().unwrap();
        let bare = tmp.path().join("remote.git");
        let a_root = tmp.path().join("host-a");
        let b_root = tmp.path().join("host-b");
        let marker = tmp.path().join("injected");

        assert!(
            Command::new("git")
                .args(["init", "--bare", "--quiet"])
                .arg(&bare)
                .status()
                .unwrap()
                .success()
        );
        init_wiki(&a_root, "human:admin", true).unwrap();
        assert!(
            Command::new("git")
                .args(["-C"])
                .arg(&a_root)
                .args(["remote", "add", "origin"])
                .arg(&bare)
                .status()
                .unwrap()
                .success()
        );
        let cfg_a = AppConfig::from_paths(a_root.clone(), tmp.path().join("cache-a")).unwrap();
        sync_default(
            &cfg_a,
            "origin",
            false,
            false,
            Some(&tmp.path().join("s-a")),
        )
        .unwrap();

        assert!(
            Command::new("git")
                .args(["clone", "--quiet"])
                .arg(&bare)
                .arg(&b_root)
                .status()
                .unwrap()
                .success()
        );
        let cfg_b = AppConfig::from_paths(b_root.clone(), tmp.path().join("cache-b")).unwrap();

        capture(
            &cfg_a,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Concept".into()),
                title: Some("Alpha".into()),
                description: Some("First.".into()),
                ..Default::default()
            },
            true,
        )
        .unwrap();
        capture(
            &cfg_b,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Concept".into()),
                title: Some("Beta".into()),
                description: Some("Second.".into()),
                ..Default::default()
            },
            true,
        )
        .unwrap();

        // First push from host-b lets host-a land first, triggering a real remote rejection and retry.
        let hooks_dir = tmp.path().join("b-hooks");
        fs::create_dir(&hooks_dir).unwrap();
        let hook = hooks_dir.join("pre-push");
        let script = format!(
            "#!/bin/sh\nif [ ! -f '{marker}' ]; then\n  : > '{marker}'\n  unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE\n  git -C '{a}' push --no-verify --quiet origin HEAD\nfi\nexit 0\n",
            marker = marker.display(),
            a = a_root.display(),
        );
        fs::write(&hook, script).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            Command::new("git")
                .args(["-C"])
                .arg(&b_root)
                .args(["config", "core.hooksPath"])
                .arg(&hooks_dir)
                .status()
                .unwrap()
                .success()
        );

        let outcome = sync_default(
            &cfg_b,
            "origin",
            false,
            false,
            Some(&tmp.path().join("s-b")),
        )
        .unwrap();
        assert_eq!(outcome.status, "ok");
        assert!(outcome.pulled);
        assert!(outcome.pushed);
        assert!(marker.exists());
        assert!(b_root.join("concepts/alpha.md").exists());
        assert!(b_root.join("concepts/beta.md").exists());
    }

    #[test]
    fn parses_porcelain_z_and_formats_commit_messages() {
        let raw = b" M now.md\0R  concepts/new.md\0concepts/old.md\0?? .wiki-write.lock/pid\0?? concepts/my note.md\0 D entities/gone.md\0";
        let entries = parse_porcelain_z(raw);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].path, "now.md");
        assert_eq!(entries[1].path, "concepts/new.md");
        assert_eq!(entries[1].orig_path.as_deref(), Some("concepts/old.md"));
        assert_eq!(entries[2].path, "concepts/my note.md");
        assert!(entries[3].is_deleted());

        assert_eq!(
            format_autocommit_message(
                &["projects/homelab.md".into(), "index.md".into()],
                Some("mobile")
            ),
            "Edit projects/homelab (mobile)"
        );
        let coalesced_same = format_coalesced_message(
            &[
                "Capture entities/codex-nas".into(),
                "Capture entities/codex-nas".into(),
            ],
            &["entities/codex-nas.md".into()],
        );
        assert_eq!(
            coalesced_same,
            "Capture entities/codex-nas\n\nTessera-Auto: true"
        );
        let coalesced_many = format_coalesced_message(
            &[
                "Capture projects/a".into(),
                "Capture projects/b".into(),
                "Capture projects/c".into(),
                "Rebuild the index".into(),
            ],
            &[
                "projects/a.md".into(),
                "projects/b.md".into(),
                "projects/c.md".into(),
                "index.md".into(),
            ],
        );
        assert!(coalesced_many.starts_with("Update projects/a, projects/b, projects/c\n\n- "));
        assert!(!coalesced_many.contains("Rebuild the index"));
        assert!(is_auto_commit_message(&coalesced_many));
    }

    fn init_repo_with_bare(tmp: &Path, name: &str) -> (PathBuf, AppConfig) {
        let bare = tmp.join("remote.git");
        let root = tmp.join(name);
        if !bare.exists() {
            assert!(
                Command::new("git")
                    .args(["init", "--bare", "--quiet"])
                    .arg(&bare)
                    .status()
                    .unwrap()
                    .success()
            );
            init_wiki(&root, "human:admin", true).unwrap();
            assert!(
                git_run(&root, &["remote", "add", "origin", bare.to_str().unwrap()])
                    .unwrap()
                    .status
                    .success()
            );
            let cfg =
                AppConfig::from_paths(root.clone(), tmp.join(format!("cache-{name}"))).unwrap();
            sync_default(&cfg, "origin", false, false, None).unwrap();
            return (root, cfg);
        }
        assert!(
            Command::new("git")
                .args(["clone", "--quiet"])
                .arg(&bare)
                .arg(&root)
                .status()
                .unwrap()
                .success()
        );
        let cfg = AppConfig::from_paths(root.clone(), tmp.join(format!("cache-{name}"))).unwrap();
        (root, cfg)
    }

    #[test]
    fn autocommit_handles_add_delete_and_blocks_secrets() {
        let tmp = TempDir::new().unwrap();
        let (root, cfg) = init_repo_with_bare(tmp.path(), "a");

        // Secret is rejected without committing or pushing.
        fs::create_dir_all(root.join("concepts")).unwrap();
        let note = root.join("concepts/oops.md");
        let fake_secret = ["op://", "Private/wiki/password\n"].concat();
        fs::write(&note, fake_secret).unwrap();
        let err = sync_with_options(
            &cfg,
            &SyncOptions {
                autocommit: true,
                autocommit_source: Some("mobile".into()),
                ..SyncOptions::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("secret"));
        fs::remove_file(&note).unwrap();

        // Add a valid note, commit via autocommit, and verify subject + trailer + index update.
        let valid = root.join("concepts/phone-note.md");
        fs::write(
            &valid,
            "---\ntype: Concept\ntitle: Phone Note\ndescription: Added from Android.\nstatus: draft\n---\n\nHello.\n",
        )
        .unwrap();
        let out = sync_with_options(
            &cfg,
            &SyncOptions {
                autocommit: true,
                autocommit_source: Some("mobile".into()),
                ..SyncOptions::default()
            },
        )
        .unwrap();
        assert!(out.autocommitted && out.reindexed && out.pushed);
        assert_eq!(
            commit_field(&root, "HEAD", "%s").unwrap().trim(),
            "Edit concepts/phone-note (mobile)"
        );
        assert!(
            fs::read_to_string(root.join("concepts/index.md"))
                .unwrap()
                .contains("Phone Note")
        );

        // Delete the note and verify autocommit stages and pushes the removal.
        fs::remove_file(&valid).unwrap();
        let del = sync_with_options(
            &cfg,
            &SyncOptions {
                autocommit: true,
                ..SyncOptions::default()
            },
        )
        .unwrap();
        assert!(del.autocommitted && del.pushed);
        assert!(dirty_entries(&root).unwrap().is_empty());
    }

    #[test]
    fn coalesces_unpushed_auto_commits_without_touching_manual_commits() {
        let tmp = TempDir::new().unwrap();
        let (root, cfg) = init_repo_with_bare(tmp.path(), "a");

        // Manual commit (no Tessera-Auto trailer).
        fs::write(root.join("NOTES.md"), "manual\n").unwrap();
        assert!(
            git_run(&root, &["add", "NOTES.md"])
                .unwrap()
                .status
                .success()
        );
        assert!(
            git_cmd_unsigned(&root)
                .args(["commit", "-m", "Add manual note"])
                .status()
                .unwrap()
                .success()
        );
        let manual_sha = rev_parse(&root, "HEAD").unwrap();

        // Three back-to-back automated captures.
        for (i, desc) in ["v1.", "v2.", "v3."].iter().enumerate() {
            capture(
                &cfg,
                CaptureRequest {
                    by: "antigravity/test".into(),
                    id: (i > 0).then(|| "concepts/burst".into()),
                    entry_type: Some("Concept".into()),
                    title: Some("Burst".into()),
                    description: Some((*desc).into()),
                    ..Default::default()
                },
                true,
            )
            .unwrap();
        }

        let out = sync_default(&cfg, "origin", false, false, None).unwrap();
        assert!(out.pushed);
        assert_eq!(out.coalesced, 3);
        assert_eq!(rev_parse(&root, "HEAD~1").unwrap(), manual_sha);
        assert_eq!(
            commit_field(&root, "HEAD", "%s").unwrap().trim(),
            "Capture concepts/burst"
        );
    }

    #[test]
    fn rebases_divergent_auto_commits_linearly_and_aborts_on_real_conflict() {
        let tmp = TempDir::new().unwrap();
        let (a_root, cfg_a) = init_repo_with_bare(tmp.path(), "a");
        let (b_root, cfg_b) = init_repo_with_bare(tmp.path(), "b");

        capture(
            &cfg_a,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Concept".into()),
                title: Some("One".into()),
                description: Some("First.".into()),
                ..Default::default()
            },
            true,
        )
        .unwrap();
        sync_default(&cfg_a, "origin", false, false, None).unwrap();

        capture(
            &cfg_b,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Concept".into()),
                title: Some("Two".into()),
                description: Some("Second.".into()),
                ..Default::default()
            },
            true,
        )
        .unwrap();
        let out = sync_default(&cfg_b, "origin", false, false, None).unwrap();
        assert_eq!(out.merge_mode.as_deref(), Some("rebase-auto"));
        assert!(out.pushed);
        // Strictly linear: init -> One -> Two (no merge commit, no extra index commit).
        let parents = git_run(&b_root, &["rev-list", "--merges", "--count", "HEAD"]).unwrap();
        assert_eq!(String::from_utf8_lossy(&parents.stdout).trim(), "0");
        let count = git_run(&b_root, &["rev-list", "--count", "HEAD"]).unwrap();
        assert_eq!(String::from_utf8_lossy(&count.stdout).trim(), "3");

        // Concurrent edit to the same line in now.md aborts cleanly.
        sync_default(&cfg_a, "origin", true, false, None).unwrap();
        fs::write(a_root.join("now.md"), "from a\n").unwrap();
        sync_with_options(
            &cfg_a,
            &SyncOptions {
                autocommit: true,
                ..SyncOptions::default()
            },
        )
        .unwrap();
        fs::write(b_root.join("now.md"), "from b\n").unwrap();
        let conflict = sync_with_options(
            &cfg_b,
            &SyncOptions {
                autocommit: true,
                ..SyncOptions::default()
            },
        );
        assert!(conflict.is_err());
        assert!(unmerged_paths(&b_root).unwrap().is_empty());
        assert!(dirty_entries(&b_root).unwrap().is_empty());
    }
}
