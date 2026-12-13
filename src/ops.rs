//! Validated transactional mutations over `tasks/*.yaml`, `cards/*.yaml`,
//! `sources/*.md`, and `.tessera/events/<host>.jsonl`, with `.wiki-write.lock`
//! serialization, atomic Git commits, and a local undo journal.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use ulid::Ulid;

use crate::calendar::{self, RepeatMode, RepeatUnit, Repeater};
use crate::config::AppConfig;
use crate::date_parse::{PlanKind, parse_plan_date, parse_task_date};
use crate::error::{Result, TesseraError, validation};
use crate::events;
use crate::fsrs::{self, Grade, SchedulingState};
use crate::index::IndexDb;
use crate::lock;
use crate::model::{
    Card, CardBody, EventEnvelope, EventKind, Priority, ProposalState, Task, TaskStatus,
};
use crate::okf::split_frontmatter;
use crate::wiki_ops;
use crate::yaml_store::{
    self, CardFile, TaskFile, YAML_SCHEMA_VERSION, read_card_file, read_task_file, write_card_file,
    write_task_file,
};

const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_UNDO_ENTRIES: usize = 64;

#[derive(Debug, Clone, Copy)]
pub struct OpContext<'a> {
    pub cfg: &'a AppConfig,
    pub area: &'a str,
    pub today: &'a str,
    pub now_ms: i64,
    pub commit_git: bool,
    /// True only when the originating caller (CLI or interactive TSP hub) runs outside an
    /// agent / default-only environment, authorizing human-only OKF draft verify/deprecate.
    pub caller_is_human: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskAddRequest {
    pub title: String,
    pub scheduled: Option<String>,
    pub deadline: Option<String>,
    pub warning_days: Option<u32>,
    pub repeat: Option<String>,
    pub priority: Option<Priority>,
    pub project: Option<String>,
    pub refs: Vec<String>,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    pub proposed: bool,
    pub actor: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskSetRequest {
    pub id: String,
    pub title: Option<String>,
    pub status: Option<TaskStatus>,
    /// `Some("")` or `Some("none")` clears scheduled date.
    pub scheduled: Option<String>,
    /// `Some("")` or `Some("none")` clears deadline date.
    pub deadline: Option<String>,
    pub warning_days: Option<Option<u32>>,
    /// `Some("")` or `Some("none")` clears repeat.
    pub repeat: Option<String>,
    pub priority: Option<Option<Priority>>,
    pub project: Option<Option<String>>,
    pub notes: Option<Option<String>>,
    pub stop_clock: bool,
    pub actor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskDoneReceipt {
    pub task: Task,
    pub event_id: String,
    pub repeated: bool,
    pub stopped_session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardAddRequest {
    pub body: CardBody,
    pub deck: Option<String>,
    pub hint: Option<String>,
    pub notes: Option<String>,
    pub source: Option<String>,
    pub locator: Option<String>,
    pub tags: Vec<String>,
    pub proposed: bool,
    pub actor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewGradeReceipt {
    pub event_id: String,
    pub card_id: String,
    pub unit_key: String,
    pub grade: Grade,
    pub schedule: SchedulingState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceAddRequest {
    pub title: String,
    pub description: Option<String>,
    pub kind: Option<String>,
    pub authors: Vec<String>,
    pub year: Option<String>,
    pub citation_key: Option<String>,
    pub file: Option<String>,
    pub url: Option<String>,
    pub tags: Vec<String>,
    pub stale_after: Option<String>,
    pub proposed: bool,
    pub actor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoReceipt {
    pub summary: String,
    pub restored_files: Vec<String>,
    pub compensating_events: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileSnapshot {
    rel_path: String,
    before: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum UndoEventRef {
    ReviewEvent { event_id: String },
    TaskComplete { event_id: String },
    WorkStart { session_id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UndoEntry {
    summary: String,
    files: Vec<FileSnapshot>,
    events: Vec<UndoEventRef>,
}

/// Parses shorthand repeat specs:
/// - `+1d`, `+2w`, `+1m`, `+1y` (fixed)
/// - `++1d`, `++2w`, `++1m`, `++1y` (catch-up)
/// - `.+1d`, `.+2w`, `.+1m`, `.+1y` (after completion)
/// - `1w` (defaults to catch-up) or `2w:fixed|catch_up|after_completion`
pub fn parse_repeater_spec(raw: &str) -> Result<Repeater> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err(validation("repeat spec cannot be empty"));
    }

    let (body, explicit_mode) = if let Some((left, right)) = trimmed.split_once(':') {
        let mode = match right.trim() {
            "fixed" => RepeatMode::Fixed,
            "catch_up" | "catch-up" | "catchup" => RepeatMode::CatchUp,
            "after_completion" | "after-completion" | "after" => RepeatMode::AfterCompletion,
            other => {
                return Err(validation(format!(
                    "unknown repeat mode \"{other}\" (expected fixed, catch_up, or after_completion)"
                )));
            }
        };
        (left.trim(), Some(mode))
    } else {
        (trimmed.as_str(), None)
    };

    let (prefix_mode, rest) = if let Some(r) = body.strip_prefix("++") {
        (Some(RepeatMode::CatchUp), r)
    } else if let Some(r) = body.strip_prefix(".+") {
        (Some(RepeatMode::AfterCompletion), r)
    } else if let Some(r) = body.strip_prefix('+') {
        (Some(RepeatMode::Fixed), r)
    } else {
        (None, body)
    };

    let mode = explicit_mode.or(prefix_mode).unwrap_or(RepeatMode::CatchUp);
    if rest.len() < 2 {
        return Err(validation(format!(
            "invalid repeat spec \"{raw}\" (try +1w, ++1m, or .+3d)"
        )));
    }
    let unit_char = rest.as_bytes()[rest.len() - 1];
    let digits = &rest[..rest.len() - 1];
    let every: u32 = digits
        .parse()
        .map_err(|_| validation(format!("invalid repeat count in \"{raw}\"")))?;
    if every == 0 {
        return Err(validation("repeat interval must be greater than zero"));
    }
    let unit = match unit_char {
        b'd' => RepeatUnit::Day,
        b'w' => RepeatUnit::Week,
        b'm' => RepeatUnit::Month,
        b'y' => RepeatUnit::Year,
        _ => {
            return Err(validation(format!(
                "invalid repeat unit in \"{raw}\" (use d, w, m, or y)"
            )));
        }
    };
    Ok(Repeater { every, unit, mode })
}

pub fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let clean = out.trim_matches('-');
    if clean.is_empty() {
        "item".into()
    } else {
        clean.to_owned()
    }
}

/// Optional trailing `@date` / `@by date` / `@due date` extractor for quick task entry.
pub fn extract_inline_date(
    raw_title: &str,
    today: &str,
) -> (String, Option<(PlanKind, String, Option<String>)>) {
    let Some(idx) = raw_title.rfind(" @") else {
        return (raw_title.trim().to_owned(), None);
    };
    let candidate = &raw_title[idx + 1..];
    match parse_plan_date(candidate, today) {
        Ok(parsed) if parsed.date.is_some() => (
            raw_title[..idx].trim().to_owned(),
            Some((parsed.kind, parsed.date.unwrap(), parsed.time)),
        ),
        _ => (raw_title.trim().to_owned(), None),
    }
}

pub fn task_add(ctx: &OpContext<'_>, db: &mut IndexDb, req: TaskAddRequest) -> Result<Task> {
    let (cfg, area, today, now_ms, commit_git) =
        (ctx.cfg, ctx.area, ctx.today, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let (clean_title, inline_plan) = extract_inline_date(&req.title, today);
    if clean_title.is_empty() {
        return Err(validation("task title cannot be empty"));
    }

    let mut scheduled = None;
    let mut scheduled_time = None;
    let mut deadline = None;
    let mut deadline_time = None;

    if let Some((kind, d, t)) = inline_plan {
        match kind {
            PlanKind::Scheduled => {
                scheduled = Some(d);
                scheduled_time = t;
            }
            PlanKind::Deadline => {
                deadline = Some(d);
                deadline_time = t;
            }
        }
    }

    if let Some(raw_sched) = req.scheduled.as_deref() {
        let parsed = parse_task_date(raw_sched, today)?;
        scheduled = parsed.date;
        scheduled_time = parsed.time;
    }
    if let Some(raw_due) = req.deadline.as_deref() {
        let parsed = parse_task_date(raw_due, today)?;
        deadline = parsed.date;
        deadline_time = parsed.time;
    }

    let repeat = req.repeat.as_deref().map(parse_repeater_spec).transpose()?;
    if repeat.is_some() && scheduled.is_none() && deadline.is_none() {
        // Tessera v1 invariant: repeating an undated task anchors it on the context day.
        scheduled = Some(today.to_owned());
    }

    let project = req
        .project
        .as_deref()
        .map(normalize_entry_ref)
        .filter(|s| !s.is_empty());

    let bucket = match project.as_deref() {
        Some(p) => slugify(p.rsplit('/').next().unwrap_or(p)),
        None => "inbox".into(),
    };
    let rel_path = format!("tasks/{bucket}.yaml");
    let abs_path = area_root.join(&rel_path);

    let actor = cfg.infer_actor(req.actor.as_deref());
    let created_at = format_utc_now(now_ms);
    let task = Task {
        id: Ulid::generate().to_string(),
        file: rel_path.clone(),
        title: clean_title,
        status: TaskStatus::Todo,
        proposal: if req.proposed {
            ProposalState::Draft
        } else {
            ProposalState::Active
        },
        scheduled,
        scheduled_time,
        deadline,
        deadline_time,
        warning_days: req.warning_days,
        repeat,
        priority: req.priority,
        project,
        refs: req
            .refs
            .into_iter()
            .map(|r| normalize_entry_ref(&r))
            .filter(|s| !s.is_empty())
            .collect(),
        tags: dedup_strings(req.tags),
        notes: req.notes.filter(|s| !s.trim().is_empty()),
        completed_on: None,
        created_by: Some(actor),
        created_at: Some(created_at),
    };
    task.validate()?;

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut tf = if abs_path.exists() {
        read_task_file(&abs_path)?
    } else {
        TaskFile {
            schema: YAML_SCHEMA_VERSION,
            tasks: Vec::new(),
        }
    };
    tf.tasks.push(task.clone());
    write_task_file(&abs_path, &tf)?;

    let commit_msg = format!("tessera: add task {}", task.title);
    if commit_git
        && let Err(err) = lock::git_commit_paths(&area_root, &[Path::new(&rel_path)], &commit_msg)
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Add task: {}", task.title),
            files: vec![FileSnapshot { rel_path, before }],
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(task)
}

pub fn task_set(ctx: &OpContext<'_>, db: &mut IndexDb, req: TaskSetRequest) -> Result<Task> {
    let (cfg, area, today, now_ms, commit_git) =
        (ctx.cfg, ctx.area, ctx.today, ctx.now_ms, ctx.commit_git);
    if req.status == Some(TaskStatus::Done) {
        return Err(validation(
            "use `tessera task done` to complete a task so repeaters and history stay accurate",
        ));
    }

    let area_root = cfg.area_root(area)?;
    let existing = db
        .task_by_id(&req.id)?
        .ok_or_else(|| TesseraError::NotFound(format!("task {}", req.id)))?;

    let active_work = db.active_work_session()?;
    let running_on_this = active_work.as_ref().filter(|w| w.task_id == existing.id);

    let mut stopped_ev = None;
    if req.status == Some(TaskStatus::Canceled)
        && let Some(session) = running_on_this
    {
        if !req.stop_clock {
            return Err(validation(
                "stop the running work session first (or pass --stop-clock)",
            ));
        }
        let ev = EventEnvelope {
            id: Ulid::generate().to_string(),
            at_ms: now_ms,
            host: cfg.host.clone(),
            actor: cfg.infer_actor(req.actor.as_deref()),
            kind: EventKind::WorkStop {
                session_id: session.session_id.clone(),
                note: session.note.clone(),
            },
        };
        stopped_ev = Some(ev);
    }

    let mut updated = existing.clone();
    if let Some(title) = req.title {
        updated.title = title.trim().to_owned();
    }
    if let Some(status) = req.status {
        updated.status = status;
        if status != TaskStatus::Done {
            updated.completed_on = None;
        }
    }
    if let Some(raw_sched) = req.scheduled {
        if is_clear_token(&raw_sched) {
            updated.scheduled = None;
            updated.scheduled_time = None;
        } else {
            let parsed = parse_task_date(&raw_sched, today)?;
            updated.scheduled = parsed.date;
            if parsed.time.is_some() {
                updated.scheduled_time = parsed.time;
            }
        }
    }
    if let Some(raw_due) = req.deadline {
        if is_clear_token(&raw_due) {
            updated.deadline = None;
            updated.deadline_time = None;
            updated.warning_days = None;
        } else {
            let parsed = parse_task_date(&raw_due, today)?;
            updated.deadline = parsed.date;
            if parsed.time.is_some() {
                updated.deadline_time = parsed.time;
            }
        }
    }
    if let Some(warn) = req.warning_days {
        updated.warning_days = warn;
    }
    if let Some(raw_rep) = req.repeat {
        if is_clear_token(&raw_rep) {
            updated.repeat = None;
        } else {
            updated.repeat = Some(parse_repeater_spec(&raw_rep)?);
            if updated.scheduled.is_none() && updated.deadline.is_none() {
                updated.scheduled = Some(today.to_owned());
            }
        }
    }
    // Clearing the last planning date clears any attached repeater (Tessera v1 invariant).
    if updated.scheduled.is_none() && updated.deadline.is_none() {
        updated.repeat = None;
    }
    if let Some(prio) = req.priority {
        updated.priority = prio;
    }
    if let Some(proj) = req.project {
        updated.project = proj
            .as_deref()
            .map(normalize_entry_ref)
            .filter(|s| !s.is_empty());
    }
    if let Some(notes) = req.notes {
        updated.notes = notes.filter(|s| !s.trim().is_empty());
    }

    updated.validate()?;

    let rel_path = existing.file.clone();
    let abs_path = area_root.join(&rel_path);
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut tf = read_task_file(&abs_path)?;
    let slot = tf
        .tasks
        .iter_mut()
        .find(|t| t.id == updated.id)
        .ok_or_else(|| TesseraError::NotFound(format!("task {} in {}", updated.id, rel_path)))?;
    *slot = updated.clone();
    write_task_file(&abs_path, &tf)?;

    let mut commit_paths = vec![rel_path.clone()];
    if let Some(ev) = stopped_ev {
        let log_abs = events::append_event(&area_root, &ev)?;
        commit_paths.push(rel_from(&area_root, &log_abs));
    }
    let path_refs: Vec<&Path> = commit_paths.iter().map(Path::new).collect();
    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &path_refs,
            &format!("tessera: update task {}", updated.title),
        )
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Edit task: {}", updated.title),
            files: vec![FileSnapshot { rel_path, before }],
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(updated)
}

pub fn task_done(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    task_id: &str,
    completed_on: &str,
    stop_clock: bool,
    actor_override: Option<&str>,
) -> Result<TaskDoneReceipt> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    calendar::validate_civil_date(completed_on)?;
    let area_root = cfg.area_root(area)?;
    let existing = db
        .task_by_id(task_id)?
        .ok_or_else(|| TesseraError::NotFound(format!("task {task_id}")))?;
    if existing.status == TaskStatus::Canceled {
        return Err(validation("cannot complete a canceled task"));
    }
    if existing.status == TaskStatus::Done && existing.repeat.is_none() {
        return Err(validation("task is already done"));
    }

    let actor = cfg.infer_actor(actor_override);
    let active_work = db.active_work_session()?;
    let mut stopped_session_id = None;
    let mut stop_ev = None;
    if let Some(work) = active_work
        && work.task_id == existing.id
    {
        if !stop_clock {
            return Err(validation(
                "stop the running work session first (or pass --stop-clock)",
            ));
        }
        stopped_session_id = Some(work.session_id.clone());
        stop_ev = Some(EventEnvelope {
            id: Ulid::generate().to_string(),
            at_ms: now_ms,
            host: cfg.host.clone(),
            actor: actor.clone(),
            kind: EventKind::WorkStop {
                session_id: work.session_id,
                note: work.note,
            },
        });
    }

    let mut next_task = existing.clone();
    let prev_scheduled = existing.scheduled.clone();
    let prev_deadline = existing.deadline.clone();
    let repeated;

    if let Some(repeat) = &existing.repeat {
        let (next_sched, next_dead) = calendar::advance_window(
            existing.scheduled.as_deref(),
            existing.deadline.as_deref(),
            completed_on,
            repeat,
        )?;
        next_task.scheduled = next_sched;
        next_task.deadline = next_dead;
        next_task.status = TaskStatus::Todo;
        next_task.completed_on = None;
        repeated = true;
    } else {
        next_task.status = TaskStatus::Done;
        next_task.completed_on = Some(completed_on.to_owned());
        repeated = false;
    }
    next_task.validate()?;

    let event_id = Ulid::generate().to_string();
    let complete_ev = EventEnvelope {
        id: event_id.clone(),
        at_ms: now_ms,
        host: cfg.host.clone(),
        actor,
        kind: EventKind::TaskComplete {
            task_id: existing.id.clone(),
            completed_on: completed_on.to_owned(),
            prev_scheduled,
            prev_deadline,
            next_scheduled: if repeated {
                next_task.scheduled.clone()
            } else {
                None
            },
            next_deadline: if repeated {
                next_task.deadline.clone()
            } else {
                None
            },
        },
    };

    let rel_path = existing.file.clone();
    let abs_path = area_root.join(&rel_path);
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut tf = read_task_file(&abs_path)?;
    let slot = tf
        .tasks
        .iter_mut()
        .find(|t| t.id == existing.id)
        .ok_or_else(|| TesseraError::NotFound(format!("task {} in {}", existing.id, rel_path)))?;
    *slot = next_task.clone();
    write_task_file(&abs_path, &tf)?;

    if let Some(ev) = stop_ev {
        events::append_event(&area_root, &ev)?;
    }
    let log_abs = events::append_event(&area_root, &complete_ev)?;
    let log_rel = rel_from(&area_root, &log_abs);

    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path), Path::new(&log_rel)],
            &format!("tessera: complete task {}", next_task.title),
        )
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Complete task: {}", next_task.title),
            files: vec![FileSnapshot { rel_path, before }],
            events: vec![UndoEventRef::TaskComplete {
                event_id: event_id.clone(),
            }],
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(TaskDoneReceipt {
        task: next_task,
        event_id,
        repeated,
        stopped_session_id,
    })
}

pub fn task_reopen(ctx: &OpContext<'_>, db: &mut IndexDb, task_id: &str) -> Result<Task> {
    task_set(
        ctx,
        db,
        TaskSetRequest {
            id: task_id.to_owned(),
            status: Some(TaskStatus::Todo),
            ..Default::default()
        },
    )
}

pub fn task_rm(ctx: &OpContext<'_>, db: &mut IndexDb, task_id: &str) -> Result<Task> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let existing = db
        .task_by_id(task_id)?
        .ok_or_else(|| TesseraError::NotFound(format!("task {task_id}")))?;
    if db
        .active_work_session()?
        .is_some_and(|w| w.task_id == existing.id)
    {
        return Err(validation(
            "stop the running work session before deleting this task",
        ));
    }

    let rel_path = existing.file.clone();
    let abs_path = area_root.join(&rel_path);
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut tf = read_task_file(&abs_path)?;
    tf.tasks.retain(|t| t.id != existing.id);
    write_task_file(&abs_path, &tf)?;

    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path)],
            &format!("tessera: remove task {}", existing.title),
        )
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Remove task: {}", existing.title),
            files: vec![FileSnapshot { rel_path, before }],
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(existing)
}

/// Bulk-moves all overdue active tasks to `target_date` (keeping times, deadlines, and repeaters).
pub fn task_move_overdue(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    target_date_raw: &str,
) -> Result<usize> {
    let (cfg, area, today, now_ms, commit_git) =
        (ctx.cfg, ctx.area, ctx.today, ctx.now_ms, ctx.commit_git);
    let target = parse_task_date(target_date_raw, today)?
        .date
        .ok_or_else(|| validation("target date is required"))?;
    let agenda = db.agenda(today)?;
    let to_move: Vec<Task> = agenda
        .overdue
        .into_iter()
        .filter(|t| t.scheduled.as_deref() != Some(target.as_str()))
        .collect();
    if to_move.is_empty() {
        return Ok(0);
    }

    let area_root = cfg.area_root(area)?;
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;

    let mut by_file: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for task in &to_move {
        by_file
            .entry(task.file.clone())
            .or_default()
            .push(task.id.clone());
    }

    let mut snapshots = Vec::new();
    let mut rel_paths = Vec::new();
    for (rel, ids) in &by_file {
        let abs = area_root.join(rel);
        let before = read_optional_string(&abs)?;
        snapshots.push(FileSnapshot {
            rel_path: rel.clone(),
            before,
        });
        let id_set: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        let mut tf = read_task_file(&abs)?;
        for task in &mut tf.tasks {
            if id_set.contains(task.id.as_str()) {
                task.scheduled = Some(target.clone());
            }
        }
        write_task_file(&abs, &tf)?;
        rel_paths.push(rel.clone());
    }

    let path_refs: Vec<&Path> = rel_paths.iter().map(Path::new).collect();
    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &path_refs,
            &format!(
                "tessera: reschedule {} overdue tasks to {target}",
                to_move.len()
            ),
        )
    {
        for snap in &snapshots {
            restore_file(&area_root.join(&snap.rel_path), snap.before.as_deref())?;
        }
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Move {} overdue tasks to {target}", to_move.len()),
            files: snapshots,
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(to_move.len())
}

pub fn clock_start(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    task_id: &str,
    note: Option<String>,
    actor_override: Option<&str>,
) -> Result<String> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let task = db
        .task_by_id(task_id)?
        .ok_or_else(|| TesseraError::NotFound(format!("task {task_id}")))?;
    if task.proposal != ProposalState::Active || !task.status.is_open() {
        return Err(validation(
            "clock requires an active, unfinished task (todo, doing, or waiting)",
        ));
    }
    if let Some(running) = db.active_work_session()? {
        return Err(validation(format!(
            "stop the running work session on \"{}\" first",
            running.task_title.as_deref().unwrap_or(&running.task_id)
        )));
    }

    let session_id = Ulid::generate().to_string();
    let ev = EventEnvelope {
        id: session_id.clone(),
        at_ms: now_ms,
        host: cfg.host.clone(),
        actor: cfg.infer_actor(actor_override),
        kind: EventKind::WorkStart {
            session_id: session_id.clone(),
            task_id: task.id.clone(),
            note: note.filter(|s| !s.trim().is_empty()),
        },
    };

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let log_abs = events::append_event(&area_root, &ev)?;
    if commit_git {
        let log_rel = rel_from(&area_root, &log_abs);
        let _ = lock::git_commit_paths(
            &area_root,
            &[Path::new(&log_rel)],
            &format!("tessera: start clock on {}", task.title),
        )?;
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Start clock: {}", task.title),
            files: Vec::new(),
            events: vec![UndoEventRef::WorkStart {
                session_id: session_id.clone(),
            }],
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(session_id)
}

pub fn clock_stop(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    note: Option<String>,
    actor_override: Option<&str>,
) -> Result<String> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let running = db
        .active_work_session()?
        .ok_or_else(|| validation("no work session is currently running"))?;

    let ev = EventEnvelope {
        id: Ulid::generate().to_string(),
        at_ms: now_ms,
        host: cfg.host.clone(),
        actor: cfg.infer_actor(actor_override),
        kind: EventKind::WorkStop {
            session_id: running.session_id.clone(),
            note: note.filter(|s| !s.trim().is_empty()).or(running.note),
        },
    };

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let log_abs = events::append_event(&area_root, &ev)?;
    if commit_git {
        let log_rel = rel_from(&area_root, &log_abs);
        let _ = lock::git_commit_paths(
            &area_root,
            &[Path::new(&log_rel)],
            &format!(
                "tessera: stop clock on {}",
                running.task_title.as_deref().unwrap_or(&running.task_id)
            ),
        )?;
    }

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(running.session_id)
}

pub fn clock_note(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    note: String,
    actor_override: Option<&str>,
) -> Result<String> {
    let (cfg, area, now_ms) = (ctx.cfg, ctx.area, ctx.now_ms);
    let area_root = cfg.area_root(area)?;
    let running = db
        .active_work_session()?
        .ok_or_else(|| validation("no work session is currently running"))?;
    let ev = EventEnvelope {
        id: Ulid::generate().to_string(),
        at_ms: now_ms,
        host: cfg.host.clone(),
        actor: cfg.infer_actor(actor_override),
        kind: EventKind::WorkNote {
            session_id: running.session_id.clone(),
            note,
        },
    };
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    events::append_event(&area_root, &ev)?;
    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(running.session_id)
}

pub fn card_add(ctx: &OpContext<'_>, db: &mut IndexDb, req: CardAddRequest) -> Result<Card> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let deck_title = req
        .deck
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Inbox")
        .to_owned();
    let slug = slugify(&deck_title);
    let rel_path = format!("cards/{slug}.yaml");
    let abs_path = area_root.join(&rel_path);

    let actor = cfg.infer_actor(req.actor.as_deref());
    let card = Card {
        id: Ulid::generate().to_string(),
        file: rel_path.clone(),
        deck: deck_title.clone(),
        body: req.body,
        hint: req.hint.filter(|s| !s.trim().is_empty()),
        notes: req.notes.filter(|s| !s.trim().is_empty()),
        source: req
            .source
            .as_deref()
            .map(normalize_entry_ref)
            .filter(|s| !s.is_empty()),
        locator: req.locator.filter(|s| !s.trim().is_empty()),
        tags: dedup_strings(req.tags),
        proposal: if req.proposed {
            ProposalState::Draft
        } else {
            ProposalState::Active
        },
        suspended: false,
        created_by: Some(actor),
        created_at: Some(format_utc_now(now_ms)),
    };
    card.validate_and_derive()?;

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut cf = if abs_path.exists() {
        read_card_file(&abs_path)?
    } else {
        CardFile {
            schema: YAML_SCHEMA_VERSION,
            deck: Some(deck_title),
            tags: Vec::new(),
            cards: Vec::new(),
        }
    };
    cf.cards.push(card.clone());
    write_card_file(&abs_path, &cf)?;

    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path)],
            &format!("tessera: add card in {}", card.deck),
        )
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Add card in {}", card.deck),
            files: vec![FileSnapshot { rel_path, before }],
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(card)
}

pub fn card_set_suspended(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    card_id: &str,
    suspended: bool,
) -> Result<()> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let cards = yaml_store::load_all_cards(&area_root)?;
    let target = cards
        .into_iter()
        .find(|c| c.id == card_id)
        .ok_or_else(|| TesseraError::NotFound(format!("card {card_id}")))?;
    let rel_path = target.file;
    let abs_path = area_root.join(&rel_path);

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut cf = read_card_file(&abs_path)?;
    let slot = cf
        .cards
        .iter_mut()
        .find(|c| c.id == card_id)
        .ok_or_else(|| TesseraError::NotFound(format!("card {card_id}")))?;
    slot.suspended = suspended;
    write_card_file(&abs_path, &cf)?;

    let verb = if suspended { "suspend" } else { "resume" };
    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path)],
            &format!("tessera: {verb} card {card_id}"),
        )
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("{verb} card {card_id}"),
            files: vec![FileSnapshot { rel_path, before }],
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(())
}

pub fn card_rm(ctx: &OpContext<'_>, db: &mut IndexDb, card_id: &str) -> Result<()> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let cards = yaml_store::load_all_cards(&area_root)?;
    let target = cards
        .into_iter()
        .find(|c| c.id == card_id)
        .ok_or_else(|| TesseraError::NotFound(format!("card {card_id}")))?;
    let rel_path = target.file;
    let abs_path = area_root.join(&rel_path);

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut cf = read_card_file(&abs_path)?;
    cf.cards.retain(|c| c.id != card_id);
    write_card_file(&abs_path, &cf)?;

    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path)],
            &format!("tessera: remove card {card_id}"),
        )
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Remove card {card_id}"),
            files: vec![FileSnapshot { rel_path, before }],
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(())
}

pub fn review_grade(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    card_id: &str,
    unit_key: &str,
    grade: Grade,
    actor_override: Option<&str>,
) -> Result<ReviewGradeReceipt> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let detail = db
        .card_unit_detail(card_id, unit_key)?
        .ok_or_else(|| TesseraError::NotFound(format!("card unit {card_id}:{unit_key}")))?;
    let next_sched = fsrs::schedule(&detail.schedule, grade, now_ms);

    let event_id = Ulid::generate().to_string();
    let ev = EventEnvelope {
        id: event_id.clone(),
        at_ms: now_ms,
        host: cfg.host.clone(),
        actor: cfg.infer_actor(actor_override),
        kind: EventKind::ReviewGrade {
            card_id: card_id.to_owned(),
            unit_key: unit_key.to_owned(),
            grade,
            shown_hash: detail.content_hash,
            scheduler: fsrs::SCHEDULER_VERSION.to_owned(),
        },
    };

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let log_abs = events::append_event(&area_root, &ev)?;
    if commit_git {
        let log_rel = rel_from(&area_root, &log_abs);
        let _ = lock::git_commit_paths(
            &area_root,
            &[Path::new(&log_rel)],
            &format!("tessera: review {card_id}:{unit_key} ({})", grade.as_str()),
        )?;
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Grade {} ({})", detail.front, grade.as_str()),
            files: Vec::new(),
            events: vec![UndoEventRef::ReviewEvent {
                event_id: event_id.clone(),
            }],
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(ReviewGradeReceipt {
        event_id,
        card_id: card_id.to_owned(),
        unit_key: unit_key.to_owned(),
        grade,
        schedule: next_sched,
    })
}

pub fn review_undo(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    target_event_id: Option<&str>,
    actor_override: Option<&str>,
) -> Result<String> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let target = match target_event_id {
        Some(id) => id.to_owned(),
        None => db
            .latest_effective_review_event_id()?
            .ok_or_else(|| validation("no review event available to undo"))?,
    };

    let ev = EventEnvelope {
        id: Ulid::generate().to_string(),
        at_ms: now_ms,
        host: cfg.host.clone(),
        actor: cfg.infer_actor(actor_override),
        kind: EventKind::ReviewUndo {
            target_event_id: target.clone(),
        },
    };

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let log_abs = events::append_event(&area_root, &ev)?;
    if commit_git {
        let log_rel = rel_from(&area_root, &log_abs);
        let _ = lock::git_commit_paths(
            &area_root,
            &[Path::new(&log_rel)],
            &format!("tessera: undo review {target}"),
        )?;
    }

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(target)
}

pub fn review_reset(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    card_id: &str,
    unit_key: &str,
    actor_override: Option<&str>,
) -> Result<String> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let _ = db
        .card_unit_detail(card_id, unit_key)?
        .ok_or_else(|| TesseraError::NotFound(format!("card unit {card_id}:{unit_key}")))?;

    let event_id = Ulid::generate().to_string();
    let ev = EventEnvelope {
        id: event_id.clone(),
        at_ms: now_ms,
        host: cfg.host.clone(),
        actor: cfg.infer_actor(actor_override),
        kind: EventKind::ReviewReset {
            card_id: card_id.to_owned(),
            unit_key: unit_key.to_owned(),
        },
    };

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let log_abs = events::append_event(&area_root, &ev)?;
    if commit_git {
        let log_rel = rel_from(&area_root, &log_abs);
        let _ = lock::git_commit_paths(
            &area_root,
            &[Path::new(&log_rel)],
            &format!("tessera: reset progress {card_id}:{unit_key}"),
        )?;
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Reset progress {card_id}:{unit_key}"),
            files: Vec::new(),
            events: vec![UndoEventRef::ReviewEvent {
                event_id: event_id.clone(),
            }],
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(event_id)
}

pub fn source_add(ctx: &OpContext<'_>, db: &mut IndexDb, req: SourceAddRequest) -> Result<String> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let title = req.title.trim();
    if title.is_empty() {
        return Err(validation("source title cannot be empty"));
    }
    let area_root = cfg.area_root(area)?;
    let slug = slugify(title);
    let rel_path = format!("sources/{slug}.md");
    let abs_path = area_root.join(&rel_path);
    if abs_path.exists() {
        return Err(validation(format!("source \"{rel_path}\" already exists")));
    }

    let actor = cfg.infer_actor(req.actor.as_deref());
    let now_iso = format_utc_now(now_ms);
    let is_human_direct = actor.starts_with("human:") && !req.proposed;
    let status = if is_human_direct { "stable" } else { "draft" };
    let desc = req
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(title);

    let mut md = String::from("---\n");
    md.push_str("type: Source\n");
    md.push_str(&format!("title: {}\n", yaml_scalar(title)));
    md.push_str(&format!("description: {}\n", yaml_scalar(desc)));
    if !req.tags.is_empty() {
        md.push_str(&format!(
            "tags: [{}]\n",
            dedup_strings(req.tags)
                .into_iter()
                .map(|t| yaml_scalar(&t))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    md.push_str(&format!("status: {status}\n"));
    if let Some(kind) = req.kind.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        md.push_str(&format!("x-tessera-kind: {}\n", yaml_scalar(kind)));
    }
    if !req.authors.is_empty() {
        md.push_str(&format!(
            "x-tessera-authors: [{}]\n",
            req.authors
                .iter()
                .map(|a| yaml_scalar(a.trim()))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(year) = req.year.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        md.push_str(&format!("x-tessera-year: {}\n", yaml_scalar(year)));
    }
    if let Some(key) = req
        .citation_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        md.push_str(&format!("x-tessera-citation-key: {}\n", yaml_scalar(key)));
    }
    if let Some(file) = req.file.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        md.push_str(&format!("x-tessera-file: {}\n", yaml_scalar(file)));
    }
    if let Some(url) = req.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        md.push_str("sources:\n");
        md.push_str(&format!("  - resource: {}\n", yaml_scalar(url)));
    }
    if let Some(stale) = req
        .stale_after
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        calendar::validate_civil_date(stale)?;
        md.push_str(&format!("stale_after: {stale}\n"));
    }
    md.push_str(&format!(
        "generated: {{ by: {}, at: \"{now_iso}\" }}\n",
        yaml_scalar(&actor)
    ));
    if is_human_direct {
        md.push_str(&format!(
            "verified:\n  - {{ by: {}, at: \"{now_iso}\" }}\n",
            yaml_scalar(&actor)
        ));
    }
    md.push_str("---\n\n## Notes & Citations\n");

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    if let Some(parent) = abs_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&abs_path, &md)?;

    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path)],
            &format!("tessera: add source {title}"),
        )
    {
        let _ = fs::remove_file(&abs_path);
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: format!("Add source: {title}"),
            files: vec![FileSnapshot {
                rel_path: rel_path.clone(),
                before: None,
            }],
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(format!("sources/{slug}"))
}

pub fn triage_accept(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    id: &str,
    schedule_override: Option<&str>,
) -> Result<String> {
    let (cfg, area, now_ms) = (ctx.cfg, ctx.area, ctx.now_ms);
    if let Some(task) = db.task_by_id(id)? {
        return set_task_proposal(ctx, db, &task, ProposalState::Active, schedule_override);
    }
    let area_root = cfg.area_root(area)?;
    if let Some(card) = yaml_store::load_all_cards(&area_root)?
        .into_iter()
        .find(|c| c.id == id)
    {
        return set_card_proposal(ctx, db, &card, ProposalState::Active);
    }
    // Otherwise check OKF wiki draft -> native verify (human-only).
    if db.show_entry(id)?.is_some() {
        if !ctx.caller_is_human {
            return Err(TesseraError::Policy(
                "only the human user may verify wiki entries".into(),
            ));
        }
        wiki_ops::verify(cfg, area, id, &cfg.human, ctx.commit_git)?;
        db.rebuild_from_disk(cfg, area, now_ms)?;
        return Ok(format!("Verified wiki entry {id}"));
    }
    Err(TesseraError::NotFound(format!("triage item {id}")))
}

pub fn triage_dismiss(ctx: &OpContext<'_>, db: &mut IndexDb, id: &str) -> Result<String> {
    let (cfg, area, now_ms) = (ctx.cfg, ctx.area, ctx.now_ms);
    if let Some(task) = db.task_by_id(id)? {
        return set_task_proposal(ctx, db, &task, ProposalState::Dismissed, None);
    }
    let area_root = cfg.area_root(area)?;
    if let Some(card) = yaml_store::load_all_cards(&area_root)?
        .into_iter()
        .find(|c| c.id == id)
    {
        return set_card_proposal(ctx, db, &card, ProposalState::Dismissed);
    }
    if db.show_entry(id)?.is_some() {
        if !ctx.caller_is_human {
            return Err(TesseraError::Policy(
                "only the human user may deprecate wiki entries from triage".into(),
            ));
        }
        wiki_ops::deprecate(
            cfg,
            wiki_ops::DeprecateRequest {
                id: id.to_owned(),
                by: cfg.human.clone(),
                superseded_by: None,
                area: Some(area.to_owned()),
                preview: false,
                if_match: None,
            },
            ctx.commit_git,
        )?;
        db.rebuild_from_disk(cfg, area, now_ms)?;
        return Ok(format!("Deprecated wiki entry {id}"));
    }
    Err(TesseraError::NotFound(format!("triage item {id}")))
}

/// Sets or clears `stale_after:` in an OKF entry's frontmatter without reformatting other keys.
pub fn triage_revisit(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    entry_id: &str,
    next_date_raw: &str,
) -> Result<String> {
    let (cfg, area, today, now_ms, commit_git) =
        (ctx.cfg, ctx.area, ctx.today, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let detail = db
        .show_entry(entry_id)?
        .ok_or_else(|| TesseraError::NotFound(format!("wiki entry {entry_id}")))?;
    let next_date = if is_clear_token(next_date_raw) {
        None
    } else {
        let parsed = parse_task_date(next_date_raw, today)?;
        Some(
            parsed
                .date
                .ok_or_else(|| validation("revisit date cannot be empty"))?,
        )
    };

    let rel_path = detail.entry.rel_path;
    let abs_path = area_root.join(&rel_path);
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = fs::read_to_string(&abs_path)?;
    let updated = patch_stale_after(&before, next_date.as_deref())?;
    fs::write(&abs_path, &updated)?;

    let summary = match &next_date {
        Some(d) => format!("Set revisit on {} to {d}", detail.entry.id),
        None => format!("Clear revisit on {}", detail.entry.id),
    };
    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path)],
            &format!("tessera: {summary}"),
        )
    {
        fs::write(&abs_path, &before)?;
        return Err(err);
    }

    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: summary.clone(),
            files: vec![FileSnapshot {
                rel_path,
                before: Some(before),
            }],
            events: Vec::new(),
        },
    )?;

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(summary)
}

/// Flushes any uncommitted `.tessera/events/<host>.jsonl` lines to Git cleanly.
pub fn flush_host_events_git(cfg: &AppConfig, area: &str) -> Result<bool> {
    let area_root = cfg.area_root(area)?;
    let log_abs = events::host_log_path(&area_root, &cfg.host);
    if !log_abs.exists() {
        return Ok(false);
    }
    let log_rel = rel_from(&area_root, &log_abs);
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    lock::git_commit_paths(
        &area_root,
        &[Path::new(&log_rel)],
        &format!("tessera: sync {} events", cfg.host),
    )
}

/// Undoes the most recent local Tessera mutation recorded in the local undo stack.
pub fn undo_last(ctx: &OpContext<'_>, db: &mut IndexDb) -> Result<UndoReceipt> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let undo_path = cfg.undo_log_path(area);
    let entry = pop_undo(&undo_path)?.ok_or_else(|| validation("nothing to undo"))?;

    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let mut restored_files = Vec::new();
    let mut commit_paths = Vec::new();
    for snap in &entry.files {
        let abs = area_root.join(&snap.rel_path);
        restore_file(&abs, snap.before.as_deref())?;
        restored_files.push(snap.rel_path.clone());
        commit_paths.push(snap.rel_path.clone());
    }

    let mut compensating_events = Vec::new();
    let actor = cfg.infer_actor(None);
    for ev_ref in &entry.events {
        let kind = match ev_ref {
            UndoEventRef::ReviewEvent { event_id } => EventKind::ReviewUndo {
                target_event_id: event_id.clone(),
            },
            UndoEventRef::TaskComplete { event_id } => EventKind::TaskCompleteUndo {
                target_event_id: event_id.clone(),
            },
            UndoEventRef::WorkStart { session_id } => EventKind::WorkReverse {
                session_id: session_id.clone(),
            },
        };
        let comp = EventEnvelope {
            id: Ulid::generate().to_string(),
            at_ms: now_ms,
            host: cfg.host.clone(),
            actor: actor.clone(),
            kind,
        };
        let log_abs = events::append_event(&area_root, &comp)?;
        let log_rel = rel_from(&area_root, &log_abs);
        if !commit_paths.contains(&log_rel) {
            commit_paths.push(log_rel);
        }
        compensating_events.push(comp.id);
    }

    if commit_git && !commit_paths.is_empty() {
        let refs: Vec<&Path> = commit_paths.iter().map(Path::new).collect();
        let _ = lock::git_commit_paths(
            &area_root,
            &refs,
            &format!("tessera: undo {}", entry.summary),
        )?;
    }

    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(UndoReceipt {
        summary: entry.summary,
        restored_files,
        compensating_events,
    })
}

fn set_task_proposal(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    task: &Task,
    next: ProposalState,
    schedule_override: Option<&str>,
) -> Result<String> {
    let (cfg, area, today, now_ms, commit_git) =
        (ctx.cfg, ctx.area, ctx.today, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let rel_path = task.file.clone();
    let abs_path = area_root.join(&rel_path);
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut tf = read_task_file(&abs_path)?;
    let slot = tf
        .tasks
        .iter_mut()
        .find(|t| t.id == task.id)
        .ok_or_else(|| TesseraError::NotFound(format!("task {}", task.id)))?;
    slot.proposal = next;
    if let Some(raw_sched) = schedule_override {
        let parsed = parse_task_date(raw_sched, today)?;
        slot.scheduled = parsed.date;
        if parsed.time.is_some() {
            slot.scheduled_time = parsed.time;
        }
    }
    slot.validate()?;
    write_task_file(&abs_path, &tf)?;

    let action = if next == ProposalState::Active {
        "Accept"
    } else {
        "Dismiss"
    };
    let summary = format!("{action} task: {}", task.title);
    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path)],
            &format!("tessera: {summary}"),
        )
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }
    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: summary.clone(),
            files: vec![FileSnapshot { rel_path, before }],
            events: Vec::new(),
        },
    )?;
    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(summary)
}

fn set_card_proposal(
    ctx: &OpContext<'_>,
    db: &mut IndexDb,
    card: &Card,
    next: ProposalState,
) -> Result<String> {
    let (cfg, area, now_ms, commit_git) = (ctx.cfg, ctx.area, ctx.now_ms, ctx.commit_git);
    let area_root = cfg.area_root(area)?;
    let rel_path = card.file.clone();
    let abs_path = area_root.join(&rel_path);
    let _lock = lock::acquire_write_lock(&area_root, LOCK_TIMEOUT)?;
    let before = read_optional_string(&abs_path)?;
    let mut cf = read_card_file(&abs_path)?;
    let slot = cf
        .cards
        .iter_mut()
        .find(|c| c.id == card.id)
        .ok_or_else(|| TesseraError::NotFound(format!("card {}", card.id)))?;
    slot.proposal = next;
    write_card_file(&abs_path, &cf)?;

    let action = if next == ProposalState::Active {
        "Accept"
    } else {
        "Dismiss"
    };
    let summary = format!("{action} card {} in {}", card.id, card.deck);
    if commit_git
        && let Err(err) = lock::git_commit_paths(
            &area_root,
            &[Path::new(&rel_path)],
            &format!("tessera: {summary}"),
        )
    {
        restore_file(&abs_path, before.as_deref())?;
        return Err(err);
    }
    push_undo(
        &cfg.undo_log_path(area),
        UndoEntry {
            summary: summary.clone(),
            files: vec![FileSnapshot { rel_path, before }],
            events: Vec::new(),
        },
    )?;
    db.rebuild_from_disk(cfg, area, now_ms)?;
    Ok(summary)
}

fn patch_stale_after(raw: &str, next_date: Option<&str>) -> Result<String> {
    let (Some(fm), body) = split_frontmatter(raw) else {
        return Err(validation("wiki entry has no YAML frontmatter"));
    };
    let mut lines: Vec<String> = fm.lines().map(str::to_owned).collect();
    let mut replaced = false;
    lines.retain_mut(|line| {
        if line.starts_with("stale_after:") {
            replaced = true;
            if let Some(d) = next_date {
                *line = format!("stale_after: {d}");
                true
            } else {
                false
            }
        } else {
            true
        }
    });
    if !replaced && let Some(d) = next_date {
        lines.push(format!("stale_after: {d}"));
    }
    let mut out = String::from("---\n");
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str("---\n");
    out.push_str(body);
    Ok(out)
}

fn push_undo(path: &Path, entry: UndoEntry) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut entries = load_undo_entries(path)?;
    entries.push(entry);
    if entries.len() > MAX_UNDO_ENTRIES {
        let drop_n = entries.len() - MAX_UNDO_ENTRIES;
        entries.drain(..drop_n);
    }
    save_undo_entries(path, &entries)
}

fn pop_undo(path: &Path) -> Result<Option<UndoEntry>> {
    let mut entries = load_undo_entries(path)?;
    let last = entries.pop();
    if last.is_some() {
        save_undo_entries(path, &entries)?;
    }
    Ok(last)
}

fn load_undo_entries(path: &Path) -> Result<Vec<UndoEntry>> {
    let raw = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(TesseraError::Io(err)),
    };
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<UndoEntry>(trimmed) {
            out.push(entry);
        }
    }
    Ok(out)
}

fn save_undo_entries(path: &Path, entries: &[UndoEntry]) -> Result<()> {
    let tmp = path.with_extension(format!("jsonl.tmp.{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)?;
    for entry in entries {
        let line = serde_json::to_string(entry)?;
        writeln!(file, "{line}")?;
    }
    file.flush()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn read_optional_string(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(TesseraError::Io(err)),
    }
}

fn restore_file(path: &Path, before: Option<&str>) -> Result<()> {
    match before {
        Some(text) => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, text)?;
        }
        None => {
            if path.exists() {
                let _ = fs::remove_file(path);
            }
        }
    }
    Ok(())
}

fn rel_from(root: &Path, abs: &Path) -> String {
    abs.strip_prefix(root)
        .unwrap_or(abs)
        .to_string_lossy()
        .replace('\\', "/")
}

fn normalize_entry_ref(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        return trimmed.to_owned();
    }
    trimmed
        .trim_start_matches('/')
        .trim_end_matches(".md")
        .to_owned()
}

fn is_clear_token(raw: &str) -> bool {
    let t = raw.trim().to_ascii_lowercase();
    t.is_empty() || t == "none" || t == "clear"
}

fn dedup_strings(items: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for item in items {
        let clean = item.trim().to_owned();
        if !clean.is_empty() && seen.insert(clean.clone()) {
            out.push(clean);
        }
    }
    out
}

fn yaml_scalar(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
}

fn format_utc_now(now_ms: i64) -> String {
    let secs = now_ms / 1000;
    Timestamp::from_second(secs)
        .map(|ts| ts.to_string())
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsrs::MS_PER_DAY;
    use tempfile::TempDir;

    fn test_env() -> (TempDir, AppConfig, IndexDb) {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("wiki");
        let cache = tmp.path().join("cache");
        fs::create_dir_all(&root).unwrap();
        let cfg = AppConfig::from_paths(root, cache).unwrap();
        let db = IndexDb::open_in_memory().unwrap();
        (tmp, cfg, db)
    }

    #[test]
    fn repeater_spec_and_inline_date_parsing() {
        assert_eq!(
            parse_repeater_spec("+2w").unwrap(),
            Repeater {
                every: 2,
                unit: RepeatUnit::Week,
                mode: RepeatMode::Fixed
            }
        );
        assert_eq!(
            parse_repeater_spec("++1m").unwrap(),
            Repeater {
                every: 1,
                unit: RepeatUnit::Month,
                mode: RepeatMode::CatchUp
            }
        );
        assert_eq!(
            parse_repeater_spec(".+3d").unwrap(),
            Repeater {
                every: 3,
                unit: RepeatUnit::Day,
                mode: RepeatMode::AfterCompletion
            }
        );
        assert!(parse_repeater_spec("+0d").is_err());

        let (title, plan) = extract_inline_date("File taxes @by 2026-12-20 5pm", "2026-12-12");
        assert_eq!(title, "File taxes");
        assert_eq!(
            plan,
            Some((
                PlanKind::Deadline,
                "2026-12-20".into(),
                Some("17:00".into())
            ))
        );
    }

    #[test]
    fn task_lifecycle_repeaters_clocking_and_undo() {
        let (_tmp, cfg, mut db) = test_env();
        let today = "2026-12-12";
        let now_ms = 1_797_100_000_000_i64;
        let ctx = |t: i64| OpContext {
            cfg: &cfg,
            area: "default",
            today,
            now_ms: t,
            commit_git: false,
            caller_is_human: true,
        };

        let task = task_add(
            &ctx(now_ms),
            &mut db,
            TaskAddRequest {
                title: "Weekly review".into(),
                scheduled: Some("today".into()),
                deadline: Some("+2d".into()),
                warning_days: Some(1),
                repeat: Some("++1w".into()),
                priority: Some(Priority::High),
                project: Some("projects/tessera".into()),
                refs: vec![],
                tags: vec!["routine".into()],
                notes: None,
                proposed: false,
                actor: Some("human:admin".into()),
            },
        )
        .unwrap();
        assert_eq!(task.scheduled.as_deref(), Some("2026-12-12"));
        assert_eq!(task.deadline.as_deref(), Some("2026-12-14"));

        clock_start(
            &ctx(now_ms + 1_000),
            &mut db,
            &task.id,
            Some("focus".into()),
            Some("human:admin"),
        )
        .unwrap();
        assert!(
            task_done(
                &ctx(now_ms + 60_000),
                &mut db,
                &task.id,
                today,
                false,
                Some("human:admin"),
            )
            .is_err()
        );
        let receipt = task_done(
            &ctx(now_ms + 60_000),
            &mut db,
            &task.id,
            today,
            true,
            Some("human:admin"),
        )
        .unwrap();
        assert!(receipt.repeated);
        assert!(receipt.stopped_session_id.is_some());
        assert_eq!(receipt.task.status, TaskStatus::Todo);
        assert_eq!(receipt.task.scheduled.as_deref(), Some("2026-12-19"));
        assert_eq!(receipt.task.deadline.as_deref(), Some("2026-12-21"));
        assert!(db.active_work_session().unwrap().is_none());

        let undone = undo_last(&ctx(now_ms + 65_000), &mut db).unwrap();
        assert!(undone.summary.starts_with("Complete task"));
        let restored = db.task_by_id(&task.id).unwrap().unwrap();
        assert_eq!(restored.scheduled.as_deref(), Some("2026-12-12"));
    }

    #[test]
    fn card_review_triage_source_and_revisit_round_trip() {
        let (_tmp, cfg, mut db) = test_env();
        let today = "2026-12-12";
        let now_ms = 1_797_100_000_000_i64;
        let ctx = |t: i64| OpContext {
            cfg: &cfg,
            area: "default",
            today,
            now_ms: t,
            commit_git: false,
            caller_is_human: true,
        };

        let src_id = source_add(
            &ctx(now_ms),
            &mut db,
            SourceAddRequest {
                title: "Plato's Meno".into(),
                description: Some("Dialogue on virtue and recollection.".into()),
                kind: Some("glossa".into()),
                authors: vec!["Plato".into()],
                year: Some("-385".into()),
                citation_key: Some("plato-meno".into()),
                file: None,
                url: Some("https://reader.solforged.io/greek/plato/meno".into()),
                tags: vec!["greek".into()],
                stale_after: Some("2026-12-01".into()),
                proposed: false,
                actor: Some("human:admin".into()),
            },
        )
        .unwrap();
        assert_eq!(src_id, "sources/plato-s-meno");

        triage_revisit(&ctx(now_ms), &mut db, &src_id, "+30d").unwrap();
        let detail = db.show_entry(&src_id).unwrap().unwrap();
        assert_eq!(detail.entry.stale_after.as_deref(), Some("2027-01-11"));
        assert_eq!(detail.entry.entry_type, "Source");

        let card = card_add(
            &ctx(now_ms),
            &mut db,
            CardAddRequest {
                body: CardBody::Basic {
                    front: "ἀνάμνησις".into(),
                    back: "recollection".into(),
                    bidirectional: false,
                },
                deck: Some("Greek".into()),
                hint: None,
                notes: None,
                source: Some(src_id.clone()),
                locator: Some("81d".into()),
                tags: vec!["plato".into()],
                proposed: true,
                actor: Some("dream/gpt".into()),
            },
        )
        .unwrap();
        assert_eq!(db.summary_counts(today, now_ms).unwrap().cards_due_new, 0);
        assert_eq!(db.summary_counts(today, now_ms).unwrap().cards_proposed, 1);

        triage_accept(&ctx(now_ms), &mut db, &card.id, None).unwrap();
        assert_eq!(db.summary_counts(today, now_ms).unwrap().cards_due_new, 1);

        let grade_rec = review_grade(
            &ctx(now_ms),
            &mut db,
            &card.id,
            "fwd",
            Grade::Good,
            Some("human:admin"),
        )
        .unwrap();
        assert_eq!(grade_rec.schedule.interval_days, 2);
        assert_eq!(
            db.summary_counts(today, now_ms + MS_PER_DAY)
                .unwrap()
                .cards_due_review,
            0
        );

        review_undo(&ctx(now_ms + 500), &mut db, None, Some("human:admin")).unwrap();
        assert_eq!(
            db.summary_counts(today, now_ms + 500)
                .unwrap()
                .cards_due_new,
            1
        );

        // Wiki draft verification requires caller_is_human == true.
        let agent_ctx = OpContext {
            caller_is_human: false,
            ..ctx(now_ms + 1_000)
        };
        assert!(matches!(
            triage_accept(&agent_ctx, &mut db, &src_id, None),
            Err(TesseraError::Policy(_))
        ));
        triage_accept(&ctx(now_ms + 1_000), &mut db, &src_id, None).unwrap();
        let verified = db.show_entry(&src_id).unwrap().unwrap();
        assert_eq!(verified.entry.status, "stable");
    }
}
