//! 3-pillar overnight dream orchestrator (standalone, primary, and leaf fleet roles):
//! harvests non-private transcripts, invokes headless tool-free `omp --print`, validates
//! and applies guarded draft wiki entries, draft tasks (`proposal: draft`), and draft
//! flashcards (`proposal: draft`), syncs fleet refs, and supports full `dream undo`.

pub mod context;
pub mod fleet;
pub mod harvest;
pub mod schedule;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::calendar;
use crate::cloze;
use crate::config::{AppConfig, DreamRole, home_dir};
use crate::dream::context::{DreamContext, build_dream_context, build_dream_prompts};
use crate::dream::fleet::{
    PrimaryDigestPayload, RemoteHostInfo, fetch_primary_digest, fetch_remote_digests,
    publish_leaf_digest, publish_primary_digest, read_primary_digest,
};
use crate::dream::harvest::{
    DreamAppliedSummary, DreamRejectedSummary, DreamRunRecord, DreamState, HarvestOutput,
    count_substantive_turns, dream_cache_dir, harvest_transcripts, load_dream_state, pack_digest,
    save_dream_state,
};
use crate::dream::schedule::{check_ac_power, dream_schedule_status, in_off_hours_window};
use crate::error::{Result, TesseraError, validation};
use crate::git_sync::{ScheduleStatus, sync_default};
use crate::index::IndexDb;
use crate::lock::{WriteLock, git_cmd_unsigned};
use crate::model::{CardBody, Priority, ProposalState};
use crate::ops::{self, CardAddRequest, OpContext, TaskAddRequest};
use crate::policy::{PrivateGuardCtx, contains_secret, private_reference, scrub_secrets};
use crate::wiki_ops::{
    self, CaptureRequest, DeprecateRequest, LintLevel, find_entry, lint, normalize_key,
    reindex_indexes, type_dir, write_now,
};
use crate::yaml_store;

const COOLDOWN_HOURS: f64 = 18.0;

#[derive(Debug, Clone, Default)]
pub struct DreamRunOptions {
    pub role: Option<DreamRole>,
    pub remote: Option<String>,
    pub host: Option<String>,
    pub bypass_guards: bool,
    pub force: bool,
    pub dry_run: bool,
    pub days: Option<f64>,
    pub model: Option<String>,
    pub thinking: Option<Option<String>>,
    pub cache_dir: Option<PathBuf>,
    pub source_dirs: Option<BTreeMap<String, Vec<PathBuf>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamStats {
    pub sessions: usize,
    pub substantive_turns: usize,
    pub skipped_tainted: usize,
    pub skipped_excluded: usize,
    pub drifted_sources: usize,
    pub stale_concepts: usize,
    pub orphan_concepts: usize,
    pub now_needs_refresh: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_hosts: Vec<RemoteHostInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamRunResult {
    pub id: Option<String>,
    pub role: String,
    pub status: String,
    pub reason: Option<String>,
    pub at: String,
    pub model: Option<String>,
    pub summary: Option<String>,
    pub stats: Option<DreamStats>,
    #[serde(default)]
    pub applied: Vec<DreamAppliedSummary>,
    #[serde(default)]
    pub rejected: Vec<DreamRejectedSummary>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub commits: Vec<String>,
    #[serde(default)]
    pub pushed: bool,
    pub post_sync_error: Option<String>,
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamStatusView {
    pub root: PathBuf,
    pub host: String,
    pub role: DreamRole,
    pub remote: String,
    pub model: String,
    pub thinking: Option<String>,
    pub window: String,
    pub slots: Vec<String>,
    pub schedule: ScheduleStatus,
    pub last_run_at: Option<String>,
    pub last_succeeded_at: Option<String>,
    pub last_published_at: Option<String>,
    pub remote_watermarks: BTreeMap<String, i64>,
    pub last_digest: Option<String>,
    pub primary_run: Option<PrimaryDigestPayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamUndoReceipt {
    pub run_id: String,
    pub reverted: Vec<String>,
}

// ---- 3-pillar DreamPlan types & validation ------------------------------------------------------

#[derive(Debug, Clone)]
pub struct PlanCreate {
    pub entry_type: String,
    pub title: String,
    pub description: String,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    pub stale_after: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct PlanUpdate {
    pub id: String,
    pub reason: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub aliases: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
    pub sources: Option<Vec<String>>,
    pub replace_lists: bool,
    pub stale_after: Option<String>,
    pub body: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PlanDeprecate {
    pub id: String,
    pub superseded_by: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct PlanTaskProposal {
    pub title: String,
    pub project: Option<String>,
    pub scheduled: Option<String>,
    pub deadline: Option<String>,
    pub priority: Option<Priority>,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct PlanCardProposal {
    pub kind: String,
    pub front: Option<String>,
    pub back: Option<String>,
    pub bidirectional: bool,
    pub text: Option<String>,
    pub deck: Option<String>,
    pub hint: Option<String>,
    pub notes: Option<String>,
    pub source: Option<String>,
    pub locator: Option<String>,
    pub tags: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct DreamPlan {
    pub summary: String,
    pub creates: Vec<PlanCreate>,
    pub updates: Vec<PlanUpdate>,
    pub deprecations: Vec<PlanDeprecate>,
    pub now: Option<String>,
    pub proposed_tasks: Vec<PlanTaskProposal>,
    pub proposed_cards: Vec<PlanCardProposal>,
    pub notes: Vec<String>,
}

pub fn dream_actor(model: &str) -> String {
    let last = model.rsplit('/').next().unwrap_or("unknown");
    let tag: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let clean = tag.trim_matches('-');
    format!(
        "tessera-dream/{}",
        if clean.is_empty() { "unknown" } else { clean }
    )
}

pub fn extract_json_object(raw: &str) -> Result<Value> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(validation("dream model returned empty output"));
    }
    let mut candidates = vec![text.to_owned()];
    if let Some(stripped) = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        && let Some(end_idx) = stripped.rfind("```")
    {
        candidates.push(stripped[..end_idx].trim().to_owned());
    }
    if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}'))
        && end > start
    {
        candidates.push(text[start..=end].to_owned());
    }
    for cand in candidates {
        if let Ok(val) = serde_json::from_str::<Value>(&cand)
            && val.is_object()
        {
            return Ok(val);
        }
    }
    let preview: String = text.chars().take(200).collect();
    Err(validation(format!(
        "dream model did not return valid JSON: {preview}"
    )))
}

fn opt_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn clean_list(v: Option<&Value>) -> Vec<String> {
    let Some(arr) = v.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty())
            && seen.insert(s.to_owned())
        {
            out.push(s.to_owned());
        }
    }
    out
}

pub fn validate_dream_plan(
    raw: &Value,
    max_writes: usize,
    max_tasks: usize,
    max_cards: usize,
) -> Result<DreamPlan> {
    let Some(obj) = raw.as_object() else {
        return Err(validation("dream plan must be a JSON object"));
    };
    let mut wiki_budget = max_writes;
    let mut creates = Vec::new();
    if let Some(arr) = obj.get("creates").and_then(Value::as_array) {
        for item in arr {
            if wiki_budget == 0 {
                break;
            }
            let Some(m) = item.as_object() else { continue };
            let Some(raw_type) = opt_str(m.get("type")) else {
                continue;
            };
            let Some((canonical_type, _)) = type_dir(&raw_type) else {
                continue;
            };
            let Some(title) = opt_str(m.get("title")) else {
                continue;
            };
            let Some(description) = opt_str(m.get("description")) else {
                continue;
            };
            creates.push(PlanCreate {
                entry_type: canonical_type.to_owned(),
                title,
                description,
                aliases: clean_list(m.get("aliases")),
                tags: clean_list(m.get("tags")),
                sources: clean_list(m.get("sources")),
                stale_after: opt_str(m.get("stale_after").or_else(|| m.get("staleAfter"))),
                body: opt_str(m.get("body")).unwrap_or_default(),
            });
            wiki_budget -= 1;
        }
    }

    let mut updates = Vec::new();
    if let Some(arr) = obj.get("updates").and_then(Value::as_array) {
        for item in arr {
            if wiki_budget == 0 {
                break;
            }
            let Some(m) = item.as_object() else { continue };
            let Some(id) = opt_str(m.get("id")) else {
                continue;
            };
            let title = opt_str(m.get("title"));
            let description = opt_str(m.get("description"));
            let aliases = clean_list(m.get("aliases"));
            let tags = clean_list(m.get("tags"));
            let sources = clean_list(m.get("sources"));
            let stale_after = opt_str(m.get("stale_after").or_else(|| m.get("staleAfter")));
            let body = opt_str(m.get("body"));
            if title.is_none()
                && description.is_none()
                && aliases.is_empty()
                && tags.is_empty()
                && sources.is_empty()
                && stale_after.is_none()
                && body.is_none()
            {
                continue;
            }
            updates.push(PlanUpdate {
                id,
                reason: opt_str(m.get("reason")).unwrap_or_default(),
                title,
                description,
                aliases: (!aliases.is_empty()).then_some(aliases),
                tags: (!tags.is_empty()).then_some(tags),
                sources: (!sources.is_empty()).then_some(sources),
                replace_lists: m
                    .get("replace_lists")
                    .or_else(|| m.get("replaceLists"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                stale_after,
                body,
            });
            wiki_budget -= 1;
        }
    }

    let mut deprecations = Vec::new();
    if let Some(arr) = obj.get("deprecations").and_then(Value::as_array) {
        for item in arr {
            if wiki_budget == 0 {
                break;
            }
            let Some(m) = item.as_object() else { continue };
            let Some(id) = opt_str(m.get("id")) else {
                continue;
            };
            deprecations.push(PlanDeprecate {
                id,
                superseded_by: opt_str(m.get("superseded_by").or_else(|| m.get("supersededBy"))),
                reason: opt_str(m.get("reason")).unwrap_or_default(),
            });
            wiki_budget -= 1;
        }
    }

    let mut proposed_tasks = Vec::new();
    if let Some(arr) = obj.get("proposed_tasks").and_then(Value::as_array) {
        for item in arr.iter().take(max_tasks) {
            let Some(m) = item.as_object() else { continue };
            let Some(title) = opt_str(m.get("title")) else {
                continue;
            };
            let priority =
                opt_str(m.get("priority")).and_then(|p| match p.to_ascii_lowercase().as_str() {
                    "high" => Some(Priority::High),
                    "medium" => Some(Priority::Medium),
                    "low" => Some(Priority::Low),
                    _ => None,
                });
            proposed_tasks.push(PlanTaskProposal {
                title,
                project: opt_str(m.get("project")),
                scheduled: opt_str(m.get("scheduled")),
                deadline: opt_str(m.get("deadline")),
                priority,
                tags: clean_list(m.get("tags")),
                notes: opt_str(m.get("notes")),
                reason: opt_str(m.get("reason")).unwrap_or_default(),
            });
        }
    }

    let mut proposed_cards = Vec::new();
    if let Some(arr) = obj.get("proposed_cards").and_then(Value::as_array) {
        for item in arr.iter().take(max_cards) {
            let Some(m) = item.as_object() else { continue };
            let kind = opt_str(m.get("kind"))
                .unwrap_or_else(|| "basic".into())
                .to_ascii_lowercase();
            let front = opt_str(m.get("front"));
            let back = opt_str(m.get("back"));
            let text = opt_str(m.get("text"));
            if kind == "cloze" {
                if text.is_none() {
                    continue;
                }
            } else if front.is_none() || back.is_none() {
                continue;
            }
            proposed_cards.push(PlanCardProposal {
                kind,
                front,
                back,
                bidirectional: m
                    .get("bidirectional")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                text,
                deck: opt_str(m.get("deck")),
                hint: opt_str(m.get("hint")),
                notes: opt_str(m.get("notes")),
                source: opt_str(m.get("source")),
                locator: opt_str(m.get("locator")),
                tags: clean_list(m.get("tags")),
                reason: opt_str(m.get("reason")).unwrap_or_default(),
            });
        }
    }

    Ok(DreamPlan {
        summary: opt_str(obj.get("summary"))
            .unwrap_or_else(|| "Consolidation pass completed.".into()),
        creates,
        updates,
        deprecations,
        now: opt_str(obj.get("now")),
        proposed_tasks,
        proposed_cards,
        notes: clean_list(obj.get("notes")).into_iter().take(10).collect(),
    })
}

fn check_leak(cfg: &AppConfig, text: &str, home: &Path) -> Option<String> {
    if contains_secret(text) {
        return Some("blocked: contains credential-like secret".into());
    }
    if !cfg.private_areas.is_empty() {
        let ctx = PrivateGuardCtx {
            root: &cfg.wiki_root,
            areas: &cfg.private_areas,
            mounted: &[],
            cwd: "",
            home,
            check_commands: true,
        };
        if let Some(r) = private_reference(text, &ctx) {
            return Some(format!("blocked: references private content ({r})"));
        }
    }
    None
}

fn git_head(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["-C"])
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// Runs an ephemeral, tool-free headless completion via `omp --print`.
pub fn invoke_omp(model: &str, thinking: Option<&str>, system: &str, user: &str) -> Result<String> {
    let mut cmd = Command::new("omp");
    cmd.args([
        "--print",
        "--no-session",
        "--no-tools",
        "--no-extensions",
        "--no-skills",
        "--no-rules",
        "--no-context-files",
        "--no-title",
        "--model",
        model,
        "--system-prompt",
        system,
    ]);
    if let Some(th) = thinking {
        cmd.args(["--thinking", th]);
    }
    cmd.env("MEMORY_WIKI_DEFAULT_ONLY", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| validation(format!("failed to launch omp: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(user.as_bytes());
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let fallback = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        return Err(validation(format!(
            "omp exited with {}: {}",
            out.status,
            if err.is_empty() { fallback } else { err }
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[allow(clippy::too_many_arguments)]
pub fn apply_dream_plan(
    cfg: &AppConfig,
    plan: &DreamPlan,
    ctx: &DreamContext,
    actor: &str,
    dry_run: bool,
    home: &Path,
) -> Result<(
    Vec<DreamAppliedSummary>,
    Vec<DreamRejectedSummary>,
    Vec<String>,
)> {
    let mut applied = Vec::new();
    let mut rejected = Vec::new();
    let base_sha = if dry_run {
        None
    } else {
        git_head(&cfg.wiki_root)
    };

    // ---- Pillar 1: Wiki drafts (creates, updates, deprecations, now.md) ----

    for item in &plan.creates {
        let blob = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            item.title,
            item.description,
            item.body,
            item.aliases.join("\n"),
            item.tags.join("\n"),
            item.sources.join("\n")
        );
        if let Some(why) = check_leak(cfg, &blob, home) {
            rejected.push(DreamRejectedSummary {
                kind: "create".into(),
                target: item.title.clone(),
                reason: why,
            });
            continue;
        }
        match wiki_ops::capture(
            cfg,
            CaptureRequest {
                by: actor.to_owned(),
                entry_type: Some(item.entry_type.clone()),
                title: Some(item.title.clone()),
                description: Some(item.description.clone()),
                body: Some(item.body.clone()),
                aliases: (!item.aliases.is_empty()).then_some(item.aliases.clone()),
                tags: (!item.tags.is_empty()).then_some(item.tags.clone()),
                sources: (!item.sources.is_empty()).then_some(item.sources.clone()),
                stale_after: item.stale_after.clone(),
                area: Some("default".into()),
                preview: dry_run,
                ..Default::default()
            },
            !dry_run,
        ) {
            Ok(rec) => applied.push(DreamAppliedSummary {
                kind: "create".into(),
                id: rec.id,
                was_stable: None,
                superseded_by: None,
                reason: Some(item.title.clone()),
            }),
            Err(e) => rejected.push(DreamRejectedSummary {
                kind: "create".into(),
                target: item.title.clone(),
                reason: e.to_string(),
            }),
        }
    }

    let preloaded_ids: BTreeSet<&str> = ctx.preloaded.iter().map(|p| p.id.as_str()).collect();
    for item in &plan.updates {
        let Some(existing) = find_entry(&ctx.files, &item.id) else {
            rejected.push(DreamRejectedSummary {
                kind: "update".into(),
                target: item.id.clone(),
                reason: "concept not found in default space".into(),
            });
            continue;
        };
        if item.body.is_some()
            && !existing.body.trim().is_empty()
            && !preloaded_ids.contains(existing.id.as_str())
        {
            rejected.push(DreamRejectedSummary {
                kind: "update".into(),
                target: existing.id.clone(),
                reason: "blocked: cannot replace body of non-preloaded concept".into(),
            });
            continue;
        }
        let blob = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            item.title.as_deref().unwrap_or(""),
            item.description.as_deref().unwrap_or(""),
            item.body.as_deref().unwrap_or(""),
            item.aliases
                .as_deref()
                .map(|v| v.join("\n"))
                .unwrap_or_default(),
            item.tags
                .as_deref()
                .map(|v| v.join("\n"))
                .unwrap_or_default(),
            item.sources
                .as_deref()
                .map(|v| v.join("\n"))
                .unwrap_or_default(),
        );
        if let Some(why) = check_leak(cfg, &blob, home) {
            rejected.push(DreamRejectedSummary {
                kind: "update".into(),
                target: existing.id.clone(),
                reason: why,
            });
            continue;
        }
        match wiki_ops::capture(
            cfg,
            CaptureRequest {
                by: actor.to_owned(),
                id: Some(existing.id.clone()),
                title: item.title.clone(),
                description: item.description.clone(),
                body: item.body.clone(),
                aliases: item.aliases.clone(),
                tags: item.tags.clone(),
                sources: item.sources.clone(),
                replace_lists: item.replace_lists,
                stale_after: item.stale_after.clone(),
                area: Some("default".into()),
                preview: dry_run,
                ..Default::default()
            },
            !dry_run,
        ) {
            Ok(rec) => applied.push(DreamAppliedSummary {
                kind: "update".into(),
                id: rec.id,
                was_stable: Some(rec.was_stable),
                superseded_by: None,
                reason: (!item.reason.is_empty()).then_some(item.reason.clone()),
            }),
            Err(e) => rejected.push(DreamRejectedSummary {
                kind: "update".into(),
                target: existing.id.clone(),
                reason: e.to_string(),
            }),
        }
    }

    for item in &plan.deprecations {
        match wiki_ops::deprecate(
            cfg,
            DeprecateRequest {
                id: item.id.clone(),
                by: actor.to_owned(),
                superseded_by: item.superseded_by.clone(),
                area: Some("default".into()),
                preview: dry_run,
                if_match: None,
            },
            !dry_run,
        ) {
            Ok(rec) => applied.push(DreamAppliedSummary {
                kind: "deprecate".into(),
                id: rec.id,
                was_stable: None,
                superseded_by: rec.superseded_by,
                reason: (!item.reason.is_empty()).then_some(item.reason.clone()),
            }),
            Err(e) => rejected.push(DreamRejectedSummary {
                kind: "deprecate".into(),
                target: item.id.clone(),
                reason: e.to_string(),
            }),
        }
    }

    if let Some(now_text) = &plan.now
        && ctx.now_needs_refresh
    {
        if let Some(why) = check_leak(cfg, now_text, home) {
            rejected.push(DreamRejectedSummary {
                kind: "now".into(),
                target: "now.md".into(),
                reason: why,
            });
        } else {
            match write_now(cfg, "default", now_text, None, dry_run, None, !dry_run) {
                Ok(_) => applied.push(DreamAppliedSummary {
                    kind: "now".into(),
                    id: "now.md".into(),
                    was_stable: None,
                    superseded_by: None,
                    reason: None,
                }),
                Err(e) => rejected.push(DreamRejectedSummary {
                    kind: "now".into(),
                    target: "now.md".into(),
                    reason: e.to_string(),
                }),
            }
        }
    }

    // ---- Pillar 2 & 3: Proposed Tasks and Proposed FSRS Cards (always `proposal: draft`) ----

    let now_ms = Timestamp::now().as_millisecond();
    let today = calendar::local_today();
    let mut db = IndexDb::open(&cfg.index_db_path("default"))?;
    let _ = db.rebuild_from_disk(cfg, "default", now_ms);
    let op_ctx = OpContext {
        cfg,
        area: "default",
        today: &today,
        now_ms,
        commit_git: !dry_run,
        caller_is_human: false,
    };

    let mut seen_task_titles: BTreeSet<String> = yaml_store::load_all_tasks(&cfg.wiki_root)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.proposal != ProposalState::Dismissed && t.status.is_open())
        .map(|t| normalize_key(&t.title))
        .collect();

    for item in &plan.proposed_tasks {
        let blob = format!(
            "{}\n{}\n{}",
            item.title,
            item.notes.as_deref().unwrap_or(""),
            item.tags.join("\n")
        );
        if let Some(why) = check_leak(cfg, &blob, home) {
            rejected.push(DreamRejectedSummary {
                kind: "proposed_task".into(),
                target: item.title.clone(),
                reason: why,
            });
            continue;
        }
        let norm_title = normalize_key(&item.title);
        if norm_title.is_empty() || !seen_task_titles.insert(norm_title) {
            rejected.push(DreamRejectedSummary {
                kind: "proposed_task".into(),
                target: item.title.clone(),
                reason: "duplicate of existing open/proposed task".into(),
            });
            continue;
        }
        if dry_run {
            applied.push(DreamAppliedSummary {
                kind: "proposed_task".into(),
                id: format!("(dry-run) {}", item.title),
                was_stable: None,
                superseded_by: None,
                reason: (!item.reason.is_empty()).then_some(item.reason.clone()),
            });
            continue;
        }
        match ops::task_add(
            &op_ctx,
            &mut db,
            TaskAddRequest {
                title: item.title.clone(),
                scheduled: item.scheduled.clone(),
                deadline: item.deadline.clone(),
                warning_days: None,
                repeat: None,
                priority: item.priority,
                project: item.project.clone(),
                refs: Vec::new(),
                tags: item.tags.clone(),
                notes: item.notes.clone(),
                proposed: true,
                actor: Some(actor.to_owned()),
            },
        ) {
            Ok(task) => applied.push(DreamAppliedSummary {
                kind: "proposed_task".into(),
                id: task.id,
                was_stable: None,
                superseded_by: None,
                reason: Some(if item.reason.is_empty() {
                    task.title
                } else {
                    format!("{} ({})", task.title, item.reason)
                }),
            }),
            Err(e) => rejected.push(DreamRejectedSummary {
                kind: "proposed_task".into(),
                target: item.title.clone(),
                reason: e.to_string(),
            }),
        }
    }

    let mut seen_card_fronts: BTreeSet<String> = yaml_store::load_all_cards(&cfg.wiki_root)
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.proposal != ProposalState::Dismissed)
        .map(|c| match c.body {
            CardBody::Basic { front, .. } => normalize_key(&front),
            CardBody::Cloze { text } => normalize_key(&text),
        })
        .collect();

    for item in &plan.proposed_cards {
        let label = item
            .front
            .as_deref()
            .or(item.text.as_deref())
            .unwrap_or("")
            .to_owned();
        let blob = format!(
            "{label}\n{}\n{}\n{}",
            item.back.as_deref().unwrap_or(""),
            item.hint.as_deref().unwrap_or(""),
            item.notes.as_deref().unwrap_or("")
        );
        if let Some(why) = check_leak(cfg, &blob, home) {
            rejected.push(DreamRejectedSummary {
                kind: "proposed_card".into(),
                target: label,
                reason: why,
            });
            continue;
        }
        let body = if item.kind == "cloze" {
            let text = item.text.clone().unwrap_or_default();
            if cloze::parse_cloze_units(&text).is_err() {
                rejected.push(DreamRejectedSummary {
                    kind: "proposed_card".into(),
                    target: label,
                    reason: "invalid cloze syntax".into(),
                });
                continue;
            }
            CardBody::Cloze { text }
        } else {
            CardBody::Basic {
                front: item.front.clone().unwrap_or_default(),
                back: item.back.clone().unwrap_or_default(),
                bidirectional: item.bidirectional,
            }
        };
        let norm_front = normalize_key(&label);
        if norm_front.is_empty() || !seen_card_fronts.insert(norm_front) {
            rejected.push(DreamRejectedSummary {
                kind: "proposed_card".into(),
                target: label,
                reason: "duplicate of existing card".into(),
            });
            continue;
        }
        if dry_run {
            applied.push(DreamAppliedSummary {
                kind: "proposed_card".into(),
                id: format!("(dry-run) {label}"),
                was_stable: None,
                superseded_by: None,
                reason: (!item.reason.is_empty()).then_some(item.reason.clone()),
            });
            continue;
        }
        match ops::card_add(
            &op_ctx,
            &mut db,
            CardAddRequest {
                body,
                deck: item.deck.clone(),
                hint: item.hint.clone(),
                notes: item.notes.clone(),
                source: item.source.clone(),
                locator: item.locator.clone(),
                tags: item.tags.clone(),
                proposed: true,
                actor: Some(actor.to_owned()),
            },
        ) {
            Ok(card) => applied.push(DreamAppliedSummary {
                kind: "proposed_card".into(),
                id: card.id,
                was_stable: None,
                superseded_by: None,
                reason: Some(format!(
                    "[{}] {}",
                    card.deck,
                    if item.reason.is_empty() {
                        label
                    } else {
                        item.reason.clone()
                    }
                )),
            }),
            Err(e) => rejected.push(DreamRejectedSummary {
                kind: "proposed_card".into(),
                target: label,
                reason: e.to_string(),
            }),
        }
    }

    let commits = if let (false, Some(base), Some(head)) =
        (dry_run, base_sha, git_head(&cfg.wiki_root))
        && base != head
    {
        Command::new("git")
            .args(["-C"])
            .arg(&cfg.wiki_root)
            .args(["rev-list", "--reverse", &format!("{base}..{head}")])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    if !dry_run {
        let _ = lint(cfg, &["default".into()], now_ms).map(|f| {
            f.into_iter()
                .filter(|x| x.level == LintLevel::Error)
                .count()
        });
    }

    Ok((applied, rejected, commits))
}

pub fn format_dream_digest(res: &DreamRunResult) -> String {
    let mut lines = vec![
        format!("# Tessera dream — {}", res.at),
        String::new(),
        format!(
            "- **Status**: {}{}",
            res.status,
            res.reason
                .as_deref()
                .map(|r| format!(" ({r})"))
                .unwrap_or_default()
        ),
    ];
    if let Some(m) = &res.model {
        lines.push(format!("- **Model**: {m}"));
    }
    if let Some(st) = &res.stats {
        let peers = if st.remote_hosts.is_empty() {
            String::new()
        } else {
            let list: Vec<String> = st
                .remote_hosts
                .iter()
                .map(|h| format!("{}({})", h.host, h.sessions))
                .collect();
            format!("; remote hosts: {}", list.join(", "))
        };
        lines.push(format!(
            "- **Harvest**: {} sessions ({} substantive turns; {} tainted skipped, {} excluded{peers})",
            st.sessions, st.substantive_turns, st.skipped_tainted, st.skipped_excluded
        ));
    }
    if let Some(s) = &res.summary {
        lines.push(format!("- **Summary**: {s}"));
    }
    if let Some(err) = &res.post_sync_error {
        lines.push(format!("- **Sync warning**: {err}"));
    }
    if !res.applied.is_empty() {
        lines.push(String::new());
        lines.push("## Applied (all held as drafts in Triage)".into());
        lines.push(String::new());
        for a in &res.applied {
            let extra = if a.was_stable == Some(true) {
                " (demoted stable -> draft)".to_owned()
            } else if let Some(s) = &a.superseded_by {
                format!(" (superseded by {s})")
            } else {
                String::new()
            };
            let reason = a
                .reason
                .as_deref()
                .map(|r| format!(" — {r}"))
                .unwrap_or_default();
            lines.push(format!("- **{}** `{}`{extra}{reason}", a.kind, a.id));
        }
    }
    if !res.rejected.is_empty() {
        lines.push(String::new());
        lines.push("## Rejected by guardrails".into());
        lines.push(String::new());
        for r in &res.rejected {
            lines.push(format!("- **{}** `{}`: {}", r.kind, r.target, r.reason));
        }
    }
    if !res.notes.is_empty() {
        lines.push(String::new());
        lines.push("## Notes".into());
        lines.push(String::new());
        for n in &res.notes {
            lines.push(format!("- {n}"));
        }
    }
    if !res.commits.is_empty() {
        let short: Vec<String> = res
            .commits
            .iter()
            .map(|c| format!("`{}`", c.chars().take(8).collect::<String>()))
            .collect();
        lines.push(String::new());
        lines.push(format!(
            "Commits: {} (`tessera dream undo` reverts).",
            short.join(", ")
        ));
    }
    format!("{}\n", lines.join("\n"))
}

pub fn run_dream(cfg: &AppConfig, opts: DreamRunOptions) -> Result<DreamRunResult> {
    run_dream_with_model(cfg, opts, |model, thinking, sys, user| {
        invoke_omp(model, thinking, sys, user)
    })
}

pub fn run_dream_with_model<F>(
    cfg: &AppConfig,
    opts: DreamRunOptions,
    invoke_model: F,
) -> Result<DreamRunResult>
where
    F: FnOnce(&str, Option<&str>, &str, &str) -> Result<String>,
{
    let cache_dir = opts.cache_dir.clone().unwrap_or_else(dream_cache_dir);
    let role = opts.role.unwrap_or(cfg.dream.role);
    let remote = opts.remote.unwrap_or_else(|| cfg.dream.remote.clone());
    let host = opts.host.unwrap_or_else(|| cfg.host.clone());
    let model = opts.model.unwrap_or_else(|| cfg.dream.model.clone());
    let thinking = match opts.thinking {
        Some(opt) => opt,
        None => cfg.dream.thinking.clone(),
    };
    let now = Timestamp::now();
    let now_ms = now.as_millisecond();
    let at = now.to_string();
    let home = home_dir();

    if role != DreamRole::Leaf && !opts.bypass_guards && !opts.dry_run {
        if !in_off_hours_window(&cfg.dream.window) {
            return Ok(skipped_result(
                role,
                &at,
                format!("outside off-hours window {}", cfg.dream.window),
            ));
        }
        let (on_ac, detail) = check_ac_power();
        if !on_ac {
            return Ok(skipped_result(
                role,
                &at,
                format!("on {detail} (AC power required)"),
            ));
        }
    }

    let mut state = load_dream_state(&cache_dir);

    if role == DreamRole::Leaf {
        let harvested = harvest_transcripts(
            cfg,
            &DreamState::default(),
            now_ms,
            Some(opts.days.unwrap_or(harvest::DEFAULT_LOOKBACK_DAYS)),
            &home,
            opts.source_dirs.as_ref(),
            Some(&host),
        );
        let pub_res = publish_leaf_digest(
            &cfg.wiki_root,
            &remote,
            &host,
            &harvested.sessions,
            state.last_published_hash.as_deref(),
            opts.force,
            opts.dry_run,
            cfg.dream.max_input_chars,
        )?;
        if !opts.dry_run {
            state.last_run_at = Some(at.clone());
            if pub_res.pushed {
                state.last_published_at = Some(at.clone());
                state.last_published_hash = Some(pub_res.content_hash.clone());
                let _ = fetch_primary_digest(&cfg.wiki_root, &remote);
            }
            save_dream_state(&cache_dir, &mut state)?;
        }
        let verb = if opts.dry_run {
            "would publish"
        } else {
            "published"
        };
        let digest = format!(
            "dream {verb}: {} sessions ({} substantive turns) to {} {}\n",
            pub_res.sessions, pub_res.substantive_turns, pub_res.remote, pub_res.ref_name
        );
        return Ok(DreamRunResult {
            id: None,
            role: role.as_str().into(),
            status: pub_res.status,
            reason: pub_res.reason,
            at,
            model: None,
            summary: None,
            stats: Some(DreamStats {
                sessions: pub_res.sessions,
                substantive_turns: pub_res.substantive_turns,
                skipped_tainted: harvested.skipped_tainted,
                skipped_excluded: harvested.skipped_excluded,
                drifted_sources: 0,
                stale_concepts: 0,
                orphan_concepts: 0,
                now_needs_refresh: false,
                remote_hosts: Vec::new(),
            }),
            applied: Vec::new(),
            rejected: Vec::new(),
            notes: Vec::new(),
            commits: pub_res.commit.into_iter().collect(),
            pushed: pub_res.pushed,
            post_sync_error: None,
            digest,
        });
    }

    if !opts.bypass_guards
        && !opts.dry_run
        && !opts.force
        && opts.days.is_none()
        && let Some(last_ok) = state
            .last_succeeded_at
            .as_deref()
            .and_then(|s| s.parse::<Timestamp>().ok())
    {
        let hours = (now_ms - last_ok.as_millisecond()) as f64 / 3_600_000.0;
        if hours < COOLDOWN_HOURS {
            return Ok(skipped_result(
                role,
                &at,
                format!("cooldown ({hours:.1}h < {COOLDOWN_HOURS:.0}h)"),
            ));
        }
    }

    let mut remote_hosts = Vec::new();
    let mut next_watermarks = state.remote_watermarks.clone();
    let mut remote_sessions = Vec::new();
    let mut remote_tainted = 0usize;

    if role == DreamRole::Primary {
        if !opts.dry_run {
            let pre = sync_default(cfg, &remote, true, false, None)?;
            if pre.status == "skipped" {
                return Ok(skipped_result(
                    role,
                    &at,
                    format!("pre-dream sync skipped: {}", pre.reason.unwrap_or_default()),
                ));
            }
        }
        let rd = fetch_remote_digests(
            cfg,
            &remote,
            &host,
            &state.remote_watermarks,
            now_ms,
            opts.days,
            &home,
        )?;
        remote_hosts = rd.hosts;
        next_watermarks = rd.next_watermarks;
        remote_sessions = rd.sessions;
        remote_tainted = rd.skipped_tainted;
    }

    let local_harvest = harvest_transcripts(
        cfg,
        &state,
        now_ms,
        opts.days,
        &home,
        opts.source_dirs.as_ref(),
        (role == DreamRole::Primary).then_some(host.as_str()),
    );

    let harvest_combined = if !remote_sessions.is_empty() {
        let mut all = local_harvest.sessions;
        all.extend(remote_sessions);
        let (total_user_turns, substantive_turns) = count_substantive_turns(&all);
        let (digest_text, truncated, included) = pack_digest(all, cfg.dream.max_input_chars);
        HarvestOutput {
            sessions: included,
            digest_text,
            truncated,
            total_user_turns,
            substantive_turns,
            skipped_tainted: local_harvest.skipped_tainted + remote_tainted,
            skipped_excluded: local_harvest.skipped_excluded,
            discovered_files: local_harvest.discovered_files,
            scanned_files: local_harvest.scanned_files,
        }
    } else {
        local_harvest
    };

    let ctx = build_dream_context(
        cfg,
        &harvest_combined,
        &state,
        now_ms,
        opts.force,
        opts.days,
        &home,
    )?;

    let stats = DreamStats {
        sessions: harvest_combined.sessions.len(),
        substantive_turns: harvest_combined.substantive_turns,
        skipped_tainted: harvest_combined.skipped_tainted,
        skipped_excluded: harvest_combined.skipped_excluded,
        drifted_sources: ctx.drifted_sources.len(),
        stale_concepts: ctx.stale_count,
        orphan_concepts: ctx.orphan_count,
        now_needs_refresh: ctx.now_needs_refresh,
        remote_hosts,
    };

    if !ctx.has_actionable_work {
        if !opts.dry_run {
            state.last_run_at = Some(at.clone());
            save_dream_state(&cache_dir, &mut state)?;
        }
        return Ok(DreamRunResult {
            id: None,
            role: role.as_str().into(),
            status: "noop".into(),
            reason: Some("no new transcripts, drift, or due hygiene".into()),
            at,
            model: Some(model),
            summary: None,
            stats: Some(stats),
            applied: Vec::new(),
            rejected: Vec::new(),
            notes: Vec::new(),
            commits: Vec::new(),
            pushed: false,
            post_sync_error: None,
            digest: "dream noop: no new transcripts, drift, or due hygiene\n".into(),
        });
    }

    let date_iso = calendar::local_today();
    let (sys_prompt, user_prompt) = build_dream_prompts(&ctx, &harvest_combined, cfg, &date_iso);
    let raw_out = invoke_model(&model, thinking.as_deref(), &sys_prompt, &user_prompt)?;
    let parsed_json = extract_json_object(&raw_out)?;
    let plan = validate_dream_plan(
        &parsed_json,
        cfg.dream.max_writes,
        cfg.dream.max_task_proposals,
        cfg.dream.max_card_proposals,
    )?;

    let actor = dream_actor(&model);
    let (applied, rejected, commits) =
        apply_dream_plan(cfg, &plan, &ctx, &actor, opts.dry_run, &home)?;

    let mut pushed = false;
    let mut post_sync_error = None;
    if !opts.dry_run {
        state.last_run_at = Some(at.clone());
        state.last_succeeded_at = Some(at.clone());
        if ctx.hygiene_due {
            state.last_hygiene_at = Some(at.clone());
        }
        if role == DreamRole::Primary {
            state.remote_watermarks = next_watermarks;
            if !commits.is_empty() {
                match sync_default(cfg, &remote, false, false, None) {
                    Ok(s) => pushed = s.pushed,
                    Err(e) => post_sync_error = Some(e.to_string()),
                }
            }
        }
    }

    let run_id = format!(
        "{date_iso}-{}",
        ulid::Ulid::generate()
            .to_string()
            .chars()
            .rev()
            .take(6)
            .collect::<String>()
            .to_ascii_lowercase()
    );
    let mut result = DreamRunResult {
        id: Some(run_id.clone()),
        role: role.as_str().into(),
        status: if opts.dry_run {
            "dry-run".into()
        } else {
            "completed".into()
        },
        reason: None,
        at: at.clone(),
        model: Some(model.clone()),
        summary: Some(plan.summary.clone()),
        stats: Some(stats),
        applied: applied.clone(),
        rejected: rejected.clone(),
        notes: plan.notes.clone(),
        commits: commits.clone(),
        pushed,
        post_sync_error,
        digest: String::new(),
    };
    result.digest = format_dream_digest(&result);

    if !opts.dry_run && role == DreamRole::Primary {
        let primary_payload = PrimaryDigestPayload {
            version: 1,
            host,
            id: Some(run_id.clone()),
            at: Some(at.clone()),
            status: result.status.clone(),
            model: Some(model.clone()),
            summary: scrub_secrets(&plan.summary),
            commits: commits.clone(),
            digest: scrub_secrets(&result.digest),
        };
        if let Err(e) = publish_primary_digest(&cfg.wiki_root, &remote, &primary_payload)
            && result.post_sync_error.is_none()
        {
            result.post_sync_error = Some(format!("primary digest ref: {e}"));
            result.digest = format_dream_digest(&result);
        }
    }

    if !opts.dry_run {
        state.runs.insert(
            0,
            DreamRunRecord {
                id: run_id,
                role: role.as_str().into(),
                at,
                status: "completed".into(),
                model: Some(model),
                summary: plan.summary,
                applied,
                rejected,
                notes: plan.notes,
                commits,
                reverted: false,
            },
        );
        save_dream_state(&cache_dir, &mut state)?;
    }

    Ok(result)
}

fn skipped_result(role: DreamRole, at: &str, reason: String) -> DreamRunResult {
    let digest = format!("dream skipped: {reason}\n");
    DreamRunResult {
        id: None,
        role: role.as_str().into(),
        status: "skipped".into(),
        reason: Some(reason),
        at: at.to_owned(),
        model: None,
        summary: None,
        stats: None,
        applied: Vec::new(),
        rejected: Vec::new(),
        notes: Vec::new(),
        commits: Vec::new(),
        pushed: false,
        post_sync_error: None,
        digest,
    }
}

pub fn dream_status(
    cfg: &AppConfig,
    pull: bool,
    remote_override: Option<&str>,
    cache_dir_override: Option<&Path>,
) -> DreamStatusView {
    let cache_dir = cache_dir_override
        .map(Path::to_path_buf)
        .unwrap_or_else(dream_cache_dir);
    let state = load_dream_state(&cache_dir);
    let remote = remote_override.unwrap_or(&cfg.dream.remote).to_owned();
    let primary_run = if cfg.dream.role == DreamRole::Leaf {
        if pull {
            fetch_primary_digest(&cfg.wiki_root, &remote)
        } else {
            read_primary_digest(&cfg.wiki_root, &remote)
        }
    } else {
        None
    };
    let last_digest = state.runs.first().map(|r| {
        format_dream_digest(&DreamRunResult {
            id: Some(r.id.clone()),
            role: r.role.clone(),
            status: r.status.clone(),
            reason: None,
            at: r.at.clone(),
            model: r.model.clone(),
            summary: Some(r.summary.clone()),
            stats: None,
            applied: r.applied.clone(),
            rejected: r.rejected.clone(),
            notes: r.notes.clone(),
            commits: r.commits.clone(),
            pushed: false,
            post_sync_error: None,
            digest: String::new(),
        })
    });
    DreamStatusView {
        root: cfg.wiki_root.clone(),
        host: cfg.host.clone(),
        role: cfg.dream.role,
        remote,
        model: cfg.dream.model.clone(),
        thinking: cfg.dream.thinking.clone(),
        window: cfg.dream.window.clone(),
        slots: cfg.dream.slots.clone(),
        schedule: dream_schedule_status(),
        last_run_at: state.last_run_at,
        last_succeeded_at: state.last_succeeded_at,
        last_published_at: state.last_published_at,
        remote_watermarks: state.remote_watermarks,
        last_digest,
        primary_run,
    }
}

/// Reverts all commits made by the most recent non-reverted dream run (across wiki drafts,
/// proposed tasks, and proposed cards) cleanly inside `.wiki-write.lock`.
pub fn undo_dream(cfg: &AppConfig, cache_dir_override: Option<&Path>) -> Result<DreamUndoReceipt> {
    let cache_dir = cache_dir_override
        .map(Path::to_path_buf)
        .unwrap_or_else(dream_cache_dir);
    let mut state = load_dream_state(&cache_dir);
    let idx = state
        .runs
        .iter()
        .position(|r| !r.reverted && !r.commits.is_empty())
        .ok_or_else(|| validation("no dream run with commits to undo"))?;
    let run_id = state.runs[idx].id.clone();
    let commits = state.runs[idx].commits.clone();

    {
        let _lock = WriteLock::acquire(&cfg.wiki_root)?;
        for sha in commits.iter().rev() {
            let out = git_cmd_unsigned(&cfg.wiki_root)
                .args(["revert", "--no-edit", sha])
                .output()?;
            if !out.status.success() {
                let _ = Command::new("git")
                    .args(["-C"])
                    .arg(&cfg.wiki_root)
                    .args(["revert", "--abort"])
                    .output();
                return Err(TesseraError::Git(format!(
                    "could not cleanly revert dream commit {sha}: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
        }
    }
    let _ = reindex_indexes(cfg, &["default".into()], true);
    state.runs[idx].reverted = true;
    save_dream_state(&cache_dir, &mut state)?;
    Ok(DreamUndoReceipt {
        run_id,
        reverted: commits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiki_ops::init_wiki;
    use tempfile::TempDir;

    #[test]
    fn extracts_json_and_runs_3_pillar_dream_with_undo() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("wiki");
        let cache = tmp.path().join("tessera-cache");
        let dream_cache = tmp.path().join("dream-cache");
        init_wiki(&root, "human:admin", true).unwrap();
        let cfg = AppConfig::from_paths(root.clone(), cache).unwrap();

        // Mock model returns all 3 pillars: a wiki draft, a proposed task, a proposed card,
        // plus a secret-tainted task that must be rejected!
        let mock_response = r###"```json
{
  "summary": "Captured FSRS-6 insight, one follow-up task, and one cloze card.",
  "creates": [
    {
      "type": "Concept",
      "title": "Anacyclosis",
      "description": "Polybius's cyclical theory of political constitutions.",
      "tags": ["classics"],
      "body": "Described in Book VI of the Histories."
    }
  ],
  "updates": [],
  "deprecations": [],
  "now": "## Focus\nStudying Polybius and building Tessera.",
  "proposed_tasks": [
    {
      "title": "Read Polybius Book VI notes",
      "priority": "medium",
      "tags": ["reading"],
      "reason": "Deferred at end of session"
    },
    {
      "title": "Rotate key ghp_1234567890abcdefghij123456",
      "reason": "Must be blocked by secret guard"
    }
  ],
  "proposed_cards": [
    {
      "kind": "cloze",
      "text": "{{c1::Anacyclosis}} is Polybius's cycle of constitutions.",
      "deck": "Classics",
      "reason": "Durable concept"
    }
  ],
  "notes": ["All proposals queued in Triage."]
}
```"###;

        let res = run_dream_with_model(
            &cfg,
            DreamRunOptions {
                bypass_guards: true,
                force: true,
                cache_dir: Some(dream_cache.clone()),
                source_dirs: Some(BTreeMap::new()),
                ..Default::default()
            },
            |_model, _thinking, _sys, _user| Ok(mock_response.to_owned()),
        )
        .unwrap();

        assert_eq!(res.status, "completed");
        assert!(root.join("concepts/anacyclosis.md").exists());
        assert!(root.join("now.md").exists());
        assert_eq!(res.rejected.len(), 1);
        assert!(res.rejected[0].reason.contains("secret"));

        // Verify tasks and cards are held as `proposal: draft` (zero pollution of active queues!).
        let mut db = IndexDb::open(&cfg.index_db_path("default")).unwrap();
        let now_ms = Timestamp::now().as_millisecond();
        let today = calendar::local_today();
        db.rebuild_from_disk(&cfg, "default", now_ms).unwrap();
        let counts = db.summary_counts(&today, now_ms).unwrap();
        assert_eq!(counts.tasks_open, 0);
        assert_eq!(counts.tasks_proposed, 1);
        assert_eq!(counts.cards_units_active, 0);
        assert_eq!(counts.cards_proposed, 1);
        assert_eq!(counts.wiki_drafts, 1);
        assert_eq!(counts.triage_total, 3);

        // Undo reverts all commits of the 3-pillar run cleanly!
        assert!(!res.commits.is_empty());
        let undone = undo_dream(&cfg, Some(&dream_cache)).unwrap();
        assert_eq!(undone.reverted.len(), res.commits.len());
        assert!(!root.join("concepts/anacyclosis.md").exists());
        db.rebuild_from_disk(&cfg, "default", now_ms).unwrap();
        let after = db.summary_counts(&today, now_ms).unwrap();
        assert_eq!(after.tasks_proposed, 0);
        assert_eq!(after.cards_proposed, 0);
    }
}
