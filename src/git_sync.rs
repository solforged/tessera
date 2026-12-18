//! Default-space Git sync (Forgejo / remote hub) with deterministic conflict
//! resolution for generated `log.md` and `index.md` files, plus cross-platform
//! scheduling (macOS `launchd` and Linux `systemd --user` timers).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::calendar;
use crate::config::{AppConfig, home_dir, shared_wiki_cache_dir};
use crate::error::{Result, TesseraError, validation};
use crate::lock::{WriteLock, git_cmd_unsigned};
use crate::wiki_ops::render_indexes;

pub const SYNC_LAUNCH_AGENT_LABEL: &str = "io.sowilo.memory-wiki.sync";
pub const SYNC_SYSTEMD_UNIT: &str = "tessera-sync";
const MANAGED_LAUNCH_AGENT_LABELS: &[&str] =
    &[SYNC_LAUNCH_AGENT_LABEL, "dev.mise.memory-wiki-sync"];
const MANAGED_SYSTEMD_TIMERS: &[&str] = &[
    "tessera-sync.timer",
    "dev.mise.memory-wiki-sync-timer.timer",
];
pub const DEFAULT_SYNC_INTERVAL: u64 = 600;
pub const DEFAULT_SYNC_THROTTLE: u64 = 15;
const MAX_PUSH_RETRY_ATTEMPTS: usize = 3;

pub fn sync_cache_dir() -> PathBuf {
    shared_wiki_cache_dir().join("sync")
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
        .env("MEMORY_WIKI_DEFAULT_ONLY", "1")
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

fn dirty_lines(dir: &Path) -> Result<Vec<String>> {
    let out = git_run(dir, &["status", "--porcelain"])?;
    if !out.status.success() {
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    let lines = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty() && !l.trim_start().starts_with("?? .wiki-write.lock"))
        .map(str::to_owned)
        .collect();
    Ok(lines)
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

fn resolve_generated_conflicts(cfg: &AppConfig, unmerged: &[String]) -> Result<bool> {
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

    let mut add_args = vec!["add", "--"];
    for s in &to_stage {
        add_args.push(s.as_str());
    }
    let add = git_run(root, &add_args)?;
    if !add.status.success() {
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&add.stderr).trim().to_owned(),
        ));
    }
    let commit = git_cmd_unsigned(root)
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
    if pull_only && push_only {
        return Err(validation("sync takes at most one of --pull or --push"));
    }
    let root = &cfg.wiki_root;
    let cache_dir = cache_dir_override
        .map(Path::to_path_buf)
        .unwrap_or_else(sync_cache_dir);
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
        });
    };

    let mut state = load_sync_state(&cache_dir);
    state.last_run_at = Some(at.clone());
    state.remote = Some(remote.to_owned());
    state.remote_url = Some(remote_url.clone());
    state.branch = Some(branch.clone());

    let dirty_before = dirty_lines(root)?;
    if !dirty_before.is_empty() {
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
        });
    }

    let remote_ref = format!("refs/remotes/{remote}/{branch}");
    let mut head_before: Option<String> = None;
    let mut head_after = String::new();
    let mut pulled = false;
    let mut merge_mode: Option<String> = None;
    let mut reindexed = false;
    let mut pushed = false;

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
                });
            }

            let cur_head = rev_parse(root, "HEAD")
                .ok_or_else(|| validation(format!("{} has no commits yet", root.display())))?;
            if head_before.is_none() {
                head_before = Some(cur_head.clone());
            }
            remote_sha = rev_parse(root, &remote_ref);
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
                            let unmerged_out =
                                git_run(root, &["diff", "--name-only", "--diff-filter=U"])?;
                            let unmerged: Vec<String> =
                                String::from_utf8_lossy(&unmerged_out.stdout)
                                    .lines()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_owned)
                                    .collect();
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
                    let mut add_args = vec!["add", "--"];
                    for r in &rels {
                        add_args.push(r.as_str());
                    }
                    let _ = git_run(root, &add_args)?;
                    let mut cm = git_cmd_unsigned(root);
                    cm.args(["commit", "--quiet", "-m", "Rebuild the index", "--"]);
                    for r in &rels {
                        cm.arg(r);
                    }
                    let cm_out = cm.output()?;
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
    })
}

pub fn git_sync_status(
    cfg: &AppConfig,
    remote: &str,
    cache_dir_override: Option<&Path>,
) -> Result<GitSyncStatus> {
    let root = &cfg.wiki_root;
    let cache_dir = cache_dir_override
        .map(Path::to_path_buf)
        .unwrap_or_else(sync_cache_dir);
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
             \t\t<key>MEMORY_WIKI_DEFAULT_ONLY</key><string>1</string>\n\
             \t\t<key>GIT_TERMINAL_PROMPT</key><string>0</string>\n\
             \t\t<key>MEMORY_WIKI_HOME</key><string>{}</string>\n\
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
             Environment=MEMORY_WIKI_DEFAULT_ONLY=1\n\
             Environment=GIT_TERMINAL_PROMPT=0\n\
             Environment=MEMORY_WIKI_HOME={}\n\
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

        fs::write(tmp.path().join("dev.mise.memory-wiki-sync-timer.timer"), "").unwrap();
        let nomos =
            sync_schedule_status_with(tmp.path(), "systemd", MANAGED_SYSTEMD_TIMERS, "", |u| {
                u == "dev.mise.memory-wiki-sync-timer.timer"
            });
        assert_eq!(nomos.label, "dev.mise.memory-wiki-sync-timer.timer");
        assert!(nomos.installed && nomos.loaded);

        // An unloaded tessera timer does not shadow an active nomos timer.
        fs::write(tmp.path().join("tessera-sync.timer"), "").unwrap();
        let preferred =
            sync_schedule_status_with(tmp.path(), "systemd", MANAGED_SYSTEMD_TIMERS, "", |u| {
                u == "dev.mise.memory-wiki-sync-timer.timer"
            });
        assert_eq!(preferred.label, "dev.mise.memory-wiki-sync-timer.timer");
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
}
