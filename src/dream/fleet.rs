//! Multi-host dream digest transport over Git orphan refs (`refs/dream/hosts/<host>`
//! and `refs/dream/primary`), byte-compatible with Node `memory-wiki`'s fleet wire format.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::AppConfig;
use crate::dream::harvest::{
    DEFAULT_LOOKBACK_DAYS, HarvestedSession, Turn, count_substantive_turns,
};
use crate::error::{Result, TesseraError, validation};
use crate::lock::git_cmd_unsigned;
use crate::policy::{PrivateGuardCtx, private_reference, scrub_secrets};

pub const DREAM_REF_PREFIX: &str = "refs/dream/hosts/";
pub const DREAM_DIGEST_FILE: &str = "digest.json";
pub const DREAM_PRIMARY_REF: &str = "refs/dream/primary";
pub const DREAM_PRIMARY_FILE: &str = "last-run.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeafDigestPayload {
    pub version: u32,
    pub host: String,
    #[serde(rename = "generatedAt")]
    pub generated_at: String,
    pub sessions: Vec<HarvestedSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrimaryDigestPayload {
    pub version: u32,
    pub host: String,
    pub id: Option<String>,
    pub at: Option<String>,
    pub status: String,
    pub model: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub commits: Vec<String>,
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishLeafReceipt {
    pub status: String,
    pub reason: Option<String>,
    pub pushed: bool,
    pub host: String,
    pub remote: String,
    #[serde(rename = "ref")]
    pub ref_name: String,
    #[serde(rename = "contentHash")]
    pub content_hash: String,
    pub sessions: usize,
    #[serde(rename = "substantiveTurns")]
    pub substantive_turns: usize,
    pub commit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteHostInfo {
    pub host: String,
    #[serde(rename = "generatedAt")]
    pub generated_at: Option<String>,
    pub sessions: usize,
    #[serde(rename = "substantiveTurns")]
    pub substantive_turns: usize,
    pub watermark: Option<i64>,
}

pub struct RemoteDigestsOutput {
    pub sessions: Vec<HarvestedSession>,
    pub hosts: Vec<RemoteHostInfo>,
    pub next_watermarks: BTreeMap<String, i64>,
    pub skipped_tainted: usize,
}

fn git_with_stdin(root: &Path, args: &[&str], stdin_data: Option<&[u8]>) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(root)
        .args(args)
        .env("MEMORY_WIKI_DEFAULT_ONLY", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn()?;
    if let (Some(data), Some(mut stdin)) = (stdin_data, child.stdin.take()) {
        let _ = stdin.write_all(data);
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        return Err(TesseraError::Git(if stderr.is_empty() {
            stdout
        } else {
            stderr
        }));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn sanitize_sessions(
    host: &str,
    sessions: &[HarvestedSession],
    max_chars: usize,
) -> Vec<HarvestedSession> {
    let mut ordered: Vec<HarvestedSession> = sessions
        .iter()
        .map(|s| HarvestedSession {
            host: Some(host.to_owned()),
            source: s.source.clone(),
            session_id: s.session_id.clone(),
            cwd: s.cwd.clone(),
            title: s.title.clone(),
            max_ts: s.max_ts,
            turns: s
                .turns
                .iter()
                .filter(|t| {
                    matches!(t.role.as_str(), "user" | "assistant") && !t.text.trim().is_empty()
                })
                .map(|t| Turn {
                    role: t.role.clone(),
                    text: scrub_secrets(&t.text),
                    ts: t.ts,
                })
                .collect(),
        })
        .filter(|s| s.turns.iter().any(|t| t.role == "user"))
        .collect();
    ordered.sort_by(|a, b| {
        b.max_ts
            .cmp(&a.max_ts)
            .then(a.source.cmp(&b.source))
            .then(a.session_id.cmp(&b.session_id))
    });

    let mut bounded = Vec::new();
    let mut used = 0usize;
    for s in ordered {
        let mut kept = Vec::new();
        for t in s.turns.iter().rev() {
            let cost = t.text.len() + 48;
            if used + cost > max_chars && (!bounded.is_empty() || !kept.is_empty()) {
                break;
            }
            kept.push(t.clone());
            used += cost;
        }
        kept.reverse();
        if kept.iter().any(|t| t.role == "user") {
            bounded.push(HarvestedSession { turns: kept, ..s });
        }
        if used >= max_chars {
            break;
        }
    }
    bounded
}

pub fn digest_content_hash(host: &str, sessions: &[HarvestedSession]) -> String {
    let val = serde_json::json!({ "version": 1, "host": host, "sessions": sessions });
    let mut h = Sha256::new();
    h.update(val.to_string().as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn push_orphan_json<T: Serialize>(
    root: &Path,
    remote: &str,
    ref_name: &str,
    filename: &str,
    payload: &T,
    message: &str,
) -> Result<String> {
    let _ = git_with_stdin(root, &["remote", "get-url", remote], None)?;
    let body = format!("{}\n", serde_json::to_string_pretty(payload)?);
    let blob_sha = git_with_stdin(
        root,
        &["hash-object", "-w", "--stdin"],
        Some(body.as_bytes()),
    )?
    .trim()
    .to_owned();
    let tree_entry = format!("100644 blob {blob_sha}\t{filename}\n");
    let tree_sha = git_with_stdin(root, &["mktree"], Some(tree_entry.as_bytes()))?
        .trim()
        .to_owned();
    let commit_out = git_cmd_unsigned(root)
        .args(["commit-tree", &tree_sha, "-m", message])
        .env("MEMORY_WIKI_DEFAULT_ONLY", "1")
        .output()?;
    if !commit_out.status.success() {
        return Err(TesseraError::Git(
            String::from_utf8_lossy(&commit_out.stderr)
                .trim()
                .to_owned(),
        ));
    }
    let commit_sha = String::from_utf8_lossy(&commit_out.stdout)
        .trim()
        .to_owned();
    let refspec = format!("{commit_sha}:{ref_name}");
    git_with_stdin(
        root,
        &["push", "--quiet", "--force", remote, &refspec],
        None,
    )?;
    Ok(commit_sha)
}

#[allow(clippy::too_many_arguments)]
pub fn publish_leaf_digest(
    root: &Path,
    remote: &str,
    host: &str,
    sessions: &[HarvestedSession],
    previous_hash: Option<&str>,
    force: bool,
    dry_run: bool,
    max_chars: usize,
) -> Result<PublishLeafReceipt> {
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(validation(format!("invalid dream host \"{host}\"")));
    }
    let ref_name = format!("{DREAM_REF_PREFIX}{host}");
    let bounded = sanitize_sessions(host, sessions, max_chars);
    let content_hash = digest_content_hash(host, &bounded);
    let (_, substantive_turns) = count_substantive_turns(&bounded);

    if !force && previous_hash == Some(content_hash.as_str()) {
        return Ok(PublishLeafReceipt {
            status: "noop".into(),
            reason: Some("digest unchanged".into()),
            pushed: false,
            host: host.to_owned(),
            remote: remote.to_owned(),
            ref_name,
            content_hash,
            sessions: bounded.len(),
            substantive_turns,
            commit: None,
        });
    }
    if !force && previous_hash.is_none() && bounded.is_empty() {
        return Ok(PublishLeafReceipt {
            status: "noop".into(),
            reason: Some("no recent transcripts to publish".into()),
            pushed: false,
            host: host.to_owned(),
            remote: remote.to_owned(),
            ref_name,
            content_hash,
            sessions: 0,
            substantive_turns: 0,
            commit: None,
        });
    }
    if dry_run {
        return Ok(PublishLeafReceipt {
            status: "dry-run".into(),
            reason: None,
            pushed: false,
            host: host.to_owned(),
            remote: remote.to_owned(),
            ref_name,
            content_hash,
            sessions: bounded.len(),
            substantive_turns,
            commit: None,
        });
    }

    let payload = LeafDigestPayload {
        version: 1,
        host: host.to_owned(),
        generated_at: Timestamp::now().to_string(),
        sessions: bounded,
    };
    let commit_sha = push_orphan_json(
        root,
        remote,
        &ref_name,
        DREAM_DIGEST_FILE,
        &payload,
        &format!("Publish dream digest from {host}"),
    )?;
    Ok(PublishLeafReceipt {
        status: "published".into(),
        reason: None,
        pushed: true,
        host: host.to_owned(),
        remote: remote.to_owned(),
        ref_name,
        content_hash,
        sessions: payload.sessions.len(),
        substantive_turns,
        commit: Some(commit_sha),
    })
}

pub fn publish_primary_digest(
    root: &Path,
    remote: &str,
    payload: &PrimaryDigestPayload,
) -> Result<String> {
    push_orphan_json(
        root,
        remote,
        DREAM_PRIMARY_REF,
        DREAM_PRIMARY_FILE,
        payload,
        &format!("Publish dream summary from {}", payload.host),
    )
}

fn primary_local_ref(remote: &str) -> String {
    format!("refs/dream-remote/{remote}/primary")
}

pub fn read_primary_digest(root: &Path, remote: &str) -> Option<PrimaryDigestPayload> {
    let spec = format!("{}:{DREAM_PRIMARY_FILE}", primary_local_ref(remote));
    let out = git_with_stdin(root, &["show", &spec], None).ok()?;
    serde_json::from_str::<PrimaryDigestPayload>(&out).ok()
}

pub fn fetch_primary_digest(root: &Path, remote: &str) -> Option<PrimaryDigestPayload> {
    git_with_stdin(root, &["remote", "get-url", remote], None).ok()?;
    let refspec = format!("+{DREAM_PRIMARY_REF}:{}", primary_local_ref(remote));
    git_with_stdin(root, &["fetch", "--quiet", remote, &refspec], None).ok()?;
    read_primary_digest(root, remote)
}

pub fn fetch_remote_digests(
    cfg: &AppConfig,
    remote: &str,
    self_host: &str,
    watermarks: &BTreeMap<String, i64>,
    now_ms: i64,
    days: Option<f64>,
    home: &Path,
) -> Result<RemoteDigestsOutput> {
    let root = &cfg.wiki_root;
    let _ = git_with_stdin(root, &["remote", "get-url", remote], None)?;
    let local_prefix = format!("refs/dream-remote/{remote}/");
    let refspec = format!("+{DREAM_REF_PREFIX}*:{local_prefix}*");
    let _ = git_with_stdin(
        root,
        &["fetch", "--quiet", "--prune", remote, &refspec],
        None,
    );

    let refs_out = git_with_stdin(
        root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            &local_prefix,
        ],
        None,
    )?;

    let mut sessions = Vec::new();
    let mut hosts = Vec::new();
    let mut next_watermarks = watermarks.clone();
    let mut skipped_tainted = 0;

    for line in refs_out.lines().filter(|l| !l.trim().is_empty()) {
        let mut parts = line.split_whitespace();
        let (Some(ref_name), Some(sha)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some(host) = ref_name.strip_prefix(&local_prefix) else {
            continue;
        };
        if host.is_empty() || host == self_host || host == "primary" {
            continue;
        }
        let Ok(raw_json) =
            git_with_stdin(root, &["show", &format!("{sha}:{DREAM_DIGEST_FILE}")], None)
        else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<LeafDigestPayload>(&raw_json) else {
            continue;
        };

        let wm = watermarks.get(host).copied().filter(|&t| t > 0);
        let since_ms = if let Some(d) = days {
            now_ms - (d * 86_400_000.0) as i64
        } else if let Some(w) = wm {
            w
        } else {
            now_ms - (DEFAULT_LOOKBACK_DAYS * 86_400_000.0) as i64
        };

        let mut max_seen = wm.unwrap_or(0);
        let mut host_sessions = Vec::new();

        for s in parsed.sessions {
            let mut kept_turns = Vec::new();
            let mut tainted = false;
            for t in s.turns {
                if t.ts > max_seen {
                    max_seen = t.ts;
                }
                if !cfg.private_areas.is_empty() {
                    let ctx = PrivateGuardCtx {
                        root,
                        areas: &cfg.private_areas,
                        mounted: &[],
                        cwd: &s.cwd,
                        home,
                        check_commands: true,
                    };
                    if private_reference(&t.text, &ctx).is_some() {
                        tainted = true;
                        break;
                    }
                }
                if t.ts > since_ms || (t.ts == 0 && wm.is_none()) {
                    kept_turns.push(Turn {
                        role: t.role,
                        text: scrub_secrets(&t.text),
                        ts: t.ts,
                    });
                }
            }
            if tainted {
                skipped_tainted += 1;
                continue;
            }
            if !kept_turns.iter().any(|t| t.role == "user") {
                continue;
            }
            let max_ts = kept_turns.iter().map(|t| t.ts).max().unwrap_or(s.max_ts);
            host_sessions.push(HarvestedSession {
                host: Some(host.to_owned()),
                source: s.source,
                session_id: s.session_id,
                cwd: s.cwd,
                title: s.title,
                max_ts,
                turns: kept_turns,
            });
        }

        if max_seen > 0 {
            next_watermarks.insert(host.to_owned(), max_seen);
        }
        let (_, subst) = count_substantive_turns(&host_sessions);
        hosts.push(RemoteHostInfo {
            host: host.to_owned(),
            generated_at: Some(parsed.generated_at),
            sessions: host_sessions.len(),
            substantive_turns: subst,
            watermark: (max_seen > 0).then_some(max_seen),
        });
        sessions.extend(host_sessions);
    }

    Ok(RemoteDigestsOutput {
        sessions,
        hosts,
        next_watermarks,
        skipped_tainted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiki_ops::init_wiki;
    use tempfile::TempDir;

    fn git(dir: &Path, args: &[&str]) {
        let out = git_cmd_unsigned(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn leaf_publish_primary_fetch_and_primary_summary_round_trip() {
        let tmp = TempDir::new().unwrap();
        let bare = tmp.path().join("remote.git");
        let leaf_root = tmp.path().join("leaf");
        let primary_root = tmp.path().join("primary");
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "--bare"]);

        init_wiki(&leaf_root, "human:test", true).unwrap();
        git(
            &leaf_root,
            &["remote", "add", "origin", bare.to_str().unwrap()],
        );
        init_wiki(&primary_root, "human:test", true).unwrap();
        git(
            &primary_root,
            &["remote", "add", "origin", bare.to_str().unwrap()],
        );

        let now_ms = Timestamp::now().as_millisecond();
        let sessions = vec![
            HarvestedSession {
                host: None,
                source: "omp".into(),
                session_id: "s-clean".into(),
                cwd: "/tmp/project".into(),
                title: "Clean session".into(),
                max_ts: now_ms,
                turns: vec![Turn {
                    role: "user".into(),
                    text: "Implemented FSRS-6 scheduling and token ghp_1234567890abcdefghij123456."
                        .into(),
                    ts: now_ms,
                }],
            },
            HarvestedSession {
                host: None,
                source: "omp".into(),
                session_id: "s-tainted".into(),
                cwd: "/tmp/project".into(),
                title: "Private ref".into(),
                max_ts: now_ms,
                turns: vec![Turn {
                    role: "user".into(),
                    text: "Check wiki lookup --area personal secrets".into(),
                    ts: now_ms,
                }],
            },
        ];

        let published = publish_leaf_digest(
            &leaf_root, "origin", "leaf-box", &sessions, None, false, false, 48_000,
        )
        .unwrap();
        assert!(published.pushed);
        assert_eq!(published.status, "published");

        // Second publish with identical content hash is a noop.
        let noop = publish_leaf_digest(
            &leaf_root,
            "origin",
            "leaf-box",
            &sessions,
            Some(&published.content_hash),
            false,
            false,
            48_000,
        )
        .unwrap();
        assert_eq!(noop.status, "noop");
        assert!(!noop.pushed);

        // Primary fetches remote digest; private-area reference is dropped and secret is scrubbed.
        let mut primary_cfg =
            AppConfig::from_paths(primary_root.clone(), tmp.path().join("cache")).unwrap();
        primary_cfg.private_areas.insert("personal".into());
        let fetched = fetch_remote_digests(
            &primary_cfg,
            "origin",
            "primary-box",
            &BTreeMap::new(),
            now_ms + 1_000,
            Some(2.0),
            tmp.path(),
        )
        .unwrap();
        assert_eq!(fetched.hosts.len(), 1);
        assert_eq!(fetched.hosts[0].host, "leaf-box");
        assert_eq!(fetched.skipped_tainted, 1);
        assert_eq!(fetched.sessions.len(), 1);
        assert!(fetched.sessions[0].turns[0].text.contains("[redacted]"));
        assert!(!fetched.sessions[0].turns[0].text.contains("ghp_1234567890"));

        // Primary publishes its run summary; leaf fetches it back.
        let summary = PrimaryDigestPayload {
            version: 1,
            host: "primary-box".into(),
            id: Some("2026-12-12-abc123".into()),
            at: Some("2026-12-12T03:15:00Z".into()),
            status: "completed".into(),
            model: Some("claude-sonnet".into()),
            summary: "Queued 1 wiki draft, 1 task, 1 card.".into(),
            commits: vec!["deadbeef".into()],
            digest: "# Tessera dream\n".into(),
        };
        publish_primary_digest(&primary_root, "origin", &summary).unwrap();
        let read_back = fetch_primary_digest(&leaf_root, "origin").unwrap();
        assert_eq!(read_back.host, "primary-box");
        assert_eq!(read_back.summary, summary.summary);
    }
}
