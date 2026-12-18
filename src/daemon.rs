//! Auto-started local Unix-socket daemon (Clio pattern):
//! single-writer coordination, `notify` file watching, live work-session clock,
//! 5-second debounced Git flushes for event-log appends, and `events --jsonl` broadcasting.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use notify::{Event as NotifyEvent, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, broadcast};

use crate::calendar;
use crate::config::AppConfig;
use crate::error::{Result, TesseraError};
use crate::fsrs::Grade;
use crate::git_sync::{has_local_changes, schedule_debounced_sync, trigger_sync_now};
use crate::index::{IndexDb, SummaryCounts, TaskFilter};
use crate::ops::{
    self, CardAddRequest, OpContext, SourceAddRequest, TaskAddRequest, TaskSetRequest,
};

const FS_DEBOUNCE: Duration = Duration::from_millis(250);
const STARTUP_POLL_LIMIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DaemonRequest {
    Ping,
    Shutdown,
    Status,
    Reindex,
    FlushGit,
    Subscribe,
    Agenda {
        date: Option<String>,
    },
    TaskList {
        #[serde(default)]
        filter: TaskFilter,
    },
    TaskAdd {
        req: TaskAddRequest,
    },
    TaskSet {
        req: TaskSetRequest,
    },
    TaskDone {
        id: String,
        on: Option<String>,
        #[serde(default)]
        stop_clock: bool,
        actor: Option<String>,
    },
    TaskReopen {
        id: String,
    },
    TaskRm {
        id: String,
    },
    TaskMoveOverdue {
        target_date: String,
    },
    ClockStart {
        task_id: String,
        note: Option<String>,
        actor: Option<String>,
    },
    ClockStop {
        note: Option<String>,
        actor: Option<String>,
    },
    ClockNote {
        note: String,
        actor: Option<String>,
    },
    CardList {
        deck: Option<String>,
        #[serde(default)]
        due: bool,
        #[serde(default)]
        new: bool,
        #[serde(default)]
        proposed: bool,
    },
    CardStats {
        deck: Option<String>,
    },
    CardUnitDetail {
        card_id: String,
        unit_key: String,
    },
    CardAdd {
        req: CardAddRequest,
    },
    CardSuspend {
        id: String,
        suspended: bool,
    },
    CardRm {
        id: String,
    },
    ReviewGrade {
        card_id: String,
        unit_key: String,
        grade: Grade,
        actor: Option<String>,
    },
    ReviewUndo {
        target_event_id: Option<String>,
        actor: Option<String>,
    },
    ReviewReset {
        card_id: String,
        unit_key: String,
        actor: Option<String>,
    },
    WikiLookup {
        name: String,
    },
    WikiSearch {
        query: String,
        entry_type: Option<String>,
        limit: usize,
    },
    WikiList {
        entry_type: Option<String>,
    },
    WikiShow {
        id: String,
    },
    SourceAdd {
        req: SourceAddRequest,
    },
    TriageList,
    TriageAccept {
        id: String,
        schedule: Option<String>,
        #[serde(default)]
        human_confirmed: bool,
    },
    TriageDismiss {
        id: String,
        #[serde(default)]
        human_confirmed: bool,
    },
    TriageRevisit {
        id: String,
        date: String,
    },
    Undo,
}

impl DaemonRequest {
    /// True when the request may mutate durable files on disk.
    pub const fn is_mutation(&self) -> bool {
        !matches!(
            self,
            Self::Ping
                | Self::Shutdown
                | Self::Status
                | Self::Reindex
                | Self::FlushGit
                | Self::Subscribe
                | Self::Agenda { .. }
                | Self::TaskList { .. }
                | Self::CardList { .. }
                | Self::CardStats { .. }
                | Self::CardUnitDetail { .. }
                | Self::WikiLookup { .. }
                | Self::WikiSearch { .. }
                | Self::WikiList { .. }
                | Self::WikiShow { .. }
                | Self::TriageList
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DaemonResponse {
    Ok { data: serde_json::Value },
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum DaemonEvent {
    Snapshot {
        counts: SummaryCounts,
        updated_at_ms: i64,
    },
    DataChanged {
        reason: String,
        updated_at_ms: i64,
    },
    Error {
        message: String,
    },
}

struct DaemonState {
    cfg: AppConfig,
    area: String,
    db: Mutex<IndexDb>,
    events_tx: broadcast::Sender<DaemonEvent>,
    shutdown: Arc<Notify>,
    fs_dirty: Arc<Notify>,
    git_flush_needed: AtomicBool,
    git_flush_notify: Arc<Notify>,
    commit_git: bool,
}

impl DaemonState {
    fn snapshot_event(&self) -> Result<DaemonEvent> {
        let now_ms = Timestamp::now().as_millisecond();
        let today = calendar::local_today();
        let db = self.db.lock().expect("index mutex");
        let counts = db.summary_counts(&today, now_ms)?;
        Ok(DaemonEvent::Snapshot {
            counts,
            updated_at_ms: now_ms,
        })
    }

    fn broadcast_change(&self, reason: &str) {
        let now_ms = Timestamp::now().as_millisecond();
        let _ = self.events_tx.send(DaemonEvent::DataChanged {
            reason: reason.to_owned(),
            updated_at_ms: now_ms,
        });
        if let Ok(snap) = self.snapshot_event() {
            let _ = self.events_tx.send(snap);
        }
    }

    fn schedule_git_flush(&self) {
        if self.commit_git {
            self.git_flush_needed.store(true, Ordering::SeqCst);
            self.git_flush_notify.notify_one();
        }
    }

    fn flush_git_now(&self) -> Result<bool> {
        if !self.commit_git {
            self.git_flush_needed.store(false, Ordering::SeqCst);
            return Ok(false);
        }
        self.git_flush_needed.store(false, Ordering::SeqCst);
        ops::flush_host_events_git(&self.cfg, &self.area)
    }

    fn event_flush_delay(&self) -> Duration {
        Duration::from_secs((self.cfg.sync.debounce_secs / 2).clamp(5, 15))
    }

    fn maybe_schedule_sync(&self, immediate: bool) {
        if !self.commit_git || self.area != "default" {
            return;
        }
        if immediate {
            trigger_sync_now(&self.cfg, "origin");
        } else {
            schedule_debounced_sync(&self.cfg, "origin");
        }
    }
}

/// Runs the local Tessera daemon on `socket_path` until stopped via `Shutdown` or SIGINT/SIGTERM.
pub async fn run_daemon(
    cfg: AppConfig,
    area: String,
    socket_path: PathBuf,
    commit_git: bool,
) -> Result<()> {
    if let Some(parent) = socket_path.parent() {
        fs::create_dir_all(parent)?;
    }

    if socket_path.exists() {
        if UnixStream::connect(&socket_path).await.is_ok() {
            return Err(TesseraError::Lock(format!(
                "daemon already running at {}",
                socket_path.display()
            )));
        }
        let _ = fs::remove_file(&socket_path);
    }

    let db_path = cfg.index_db_path(&area);
    let mut db = IndexDb::open(&db_path)?;
    let now_ms = Timestamp::now().as_millisecond();
    db.rebuild_from_disk(&cfg, &area, now_ms)?;

    let (events_tx, _) = broadcast::channel(128);
    let state = Arc::new(DaemonState {
        cfg,
        area,
        db: Mutex::new(db),
        events_tx,
        shutdown: Arc::new(Notify::new()),
        fs_dirty: Arc::new(Notify::new()),
        git_flush_needed: AtomicBool::new(false),
        git_flush_notify: Arc::new(Notify::new()),
        commit_git,
    });

    let listener = UnixListener::bind(&socket_path)?;

    // Start filesystem watcher over the area root.
    let _watcher = start_fs_watcher(Arc::clone(&state));

    // Debounced filesystem reindex worker.
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = st.shutdown.notified() => break,
                    _ = st.fs_dirty.notified() => {
                        tokio::time::sleep(FS_DEBOUNCE).await;
                        let st_clone = Arc::clone(&st);
                        let res = tokio::task::spawn_blocking(move || {
                            let now = Timestamp::now().as_millisecond();
                            let mut db = st_clone.db.lock().expect("index mutex");
                            db.rebuild_from_disk(&st_clone.cfg, &st_clone.area, now)
                        }).await;
                        match res {
                            Ok(Ok(_)) => {
                                st.broadcast_change("fs_change");
                                if st.commit_git
                                    && st.area == "default"
                                    && !st.git_flush_needed.load(Ordering::SeqCst)
                                {
                                    let cfg_clone = st.cfg.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        if has_local_changes(
                                            &cfg_clone.wiki_root,
                                            "origin",
                                            cfg_clone.sync.autocommit,
                                        ) {
                                            schedule_debounced_sync(&cfg_clone, "origin");
                                        }
                                    })
                                    .await;
                                }
                            }
                            Ok(Err(err)) => {
                                let _ = st.events_tx.send(DaemonEvent::Error {
                                    message: err.to_string(),
                                });
                            }
                            Err(_) => {}
                        }
                    }
                }
            }
        });
    }

    // Debounced Git flush worker for batched JSONL event appends (grades, notes).
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = st.shutdown.notified() => break,
                    _ = st.git_flush_notify.notified() => {
                        tokio::time::sleep(st.event_flush_delay()).await;
                        if st.git_flush_needed.load(Ordering::SeqCst) {
                            let st_clone = Arc::clone(&st);
                            let flushed = tokio::task::spawn_blocking(move || st_clone.flush_git_now()).await;
                            if matches!(flushed, Ok(Ok(true))) {
                                st.maybe_schedule_sync(false);
                            }
                        }
                    }
                }
            }
        });
    }

    // Signal handler (SIGINT / SIGTERM).
    {
        let shutdown = Arc::clone(&state.shutdown);
        tokio::spawn(async move {
            #[cfg(unix)]
            {
                let mut term =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = async {
                        if let Some(ref mut s) = term {
                            s.recv().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {}
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            shutdown.notify_waiters();
        });
    }

    loop {
        tokio::select! {
            _ = state.shutdown.notified() => break,
            accept_res = listener.accept() => {
                match accept_res {
                    Ok((stream, _)) => {
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            handle_connection(st, stream).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        }
    }

    // Flush pending event-log commits cleanly on exit and nudge sync if anything landed.
    let flushed = matches!(state.flush_git_now(), Ok(true));
    if flushed
        || (state.commit_git
            && state.area == "default"
            && has_local_changes(&state.cfg.wiki_root, "origin", state.cfg.sync.autocommit))
    {
        state.maybe_schedule_sync(true);
    }
    let _ = fs::remove_file(&socket_path);
    Ok(())
}

fn start_fs_watcher(state: Arc<DaemonState>) -> Option<RecommendedWatcher> {
    let area_root = state.cfg.area_root(&state.area).ok()?;
    if !area_root.exists() {
        return None;
    }
    let private_areas = state.cfg.private_areas.clone();
    let is_default = state.area == "default";
    let root_for_cb = area_root.clone();
    let dirty = Arc::clone(&state.fs_dirty);

    let mut watcher = notify::recommended_watcher(
        move |res: std::result::Result<NotifyEvent, notify::Error>| {
            let Ok(event) = res else { return };
            let relevant = event.paths.iter().any(|p| {
                let Ok(rel) = p.strip_prefix(&root_for_cb) else {
                    return false;
                };
                let mut comps = rel.components();
                let Some(first) = comps.next().and_then(|c| c.as_os_str().to_str()) else {
                    return false;
                };
                if first == ".git" || first == ".wiki-write.lock" || first == ".obsidian" {
                    return false;
                }
                if is_default && private_areas.contains(first) {
                    return false;
                }
                true
            });
            if relevant {
                dirty.notify_one();
            }
        },
    )
    .ok()?;

    let _ = watcher.watch(&area_root, RecursiveMode::Recursive);
    Some(watcher)
}

async fn handle_connection(state: Arc<DaemonState>, stream: UnixStream) {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();

    let Ok(n) = reader.read_line(&mut line).await else {
        return;
    };
    if n == 0 {
        return;
    }

    let req: DaemonRequest = match serde_json::from_str(line.trim()) {
        Ok(r) => r,
        Err(err) => {
            let resp = DaemonResponse::Error {
                message: format!("invalid request: {err}"),
            };
            let _ = write_json_line(&mut write_half, &resp).await;
            return;
        }
    };

    if matches!(req, DaemonRequest::Subscribe) {
        let mut rx = state.events_tx.subscribe();
        if let Ok(snap) = state.snapshot_event()
            && write_json_line(&mut write_half, &snap).await.is_err()
        {
            return;
        }
        loop {
            tokio::select! {
                _ = state.shutdown.notified() => break,
                ev = rx.recv() => {
                    match ev {
                        Ok(event) => {
                            if write_json_line(&mut write_half, &event).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            if let Ok(snap) = state.snapshot_event()
                                && write_json_line(&mut write_half, &snap).await.is_err()
                            {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
        return;
    }

    let is_shutdown = matches!(req, DaemonRequest::Shutdown);
    let st = Arc::clone(&state);
    let response = tokio::task::spawn_blocking(move || dispatch_request(&st, req))
        .await
        .unwrap_or_else(|err| DaemonResponse::Error {
            message: format!("daemon worker panicked: {err}"),
        });

    let _ = write_json_line(&mut write_half, &response).await;
    if is_shutdown {
        state.shutdown.notify_waiters();
    }
}

fn dispatch_request(state: &DaemonState, req: DaemonRequest) -> DaemonResponse {
    match dispatch_inner(state, req) {
        Ok(data) => DaemonResponse::Ok { data },
        Err(err) => DaemonResponse::Error {
            message: err.to_string(),
        },
    }
}

struct ExecOutcome {
    data: serde_json::Value,
    change_reason: Option<&'static str>,
    schedule_git_flush: bool,
    clear_git_flush: bool,
}

/// Executes a request directly without a daemon (used by `--direct` CLI and non-default areas).
pub fn execute_direct(
    cfg: &AppConfig,
    area: &str,
    req: DaemonRequest,
    commit_git: bool,
) -> Result<serde_json::Value> {
    if matches!(req, DaemonRequest::Subscribe) {
        return Err(TesseraError::Validation(
            "events stream requires the daemon".into(),
        ));
    }
    let now_ms = Timestamp::now().as_millisecond();
    let db_path = cfg.index_db_path(area);
    let mut db = IndexDb::open(&db_path)?;
    db.rebuild_from_disk(cfg, area, now_ms)?;
    let outcome = execute_on_db(cfg, area, &mut db, req, commit_git, false)?;
    Ok(outcome.data)
}

fn dispatch_inner(state: &DaemonState, req: DaemonRequest) -> Result<serde_json::Value> {
    if matches!(req, DaemonRequest::FlushGit) {
        let committed = state.flush_git_now()?;
        return Ok(serde_json::json!({ "committed": committed }));
    }
    let outcome = {
        let mut db = state.db.lock().expect("index mutex");
        execute_on_db(
            &state.cfg,
            &state.area,
            &mut db,
            req,
            state.commit_git,
            true,
        )?
    };
    if outcome.clear_git_flush {
        state.git_flush_needed.store(false, Ordering::SeqCst);
        state.maybe_schedule_sync(true);
    } else if outcome.schedule_git_flush {
        state.schedule_git_flush();
    } else if matches!(outcome.change_reason, Some(r) if r != "reindex" && r != "fs_change") {
        state.maybe_schedule_sync(false);
    }
    if let Some(reason) = outcome.change_reason {
        state.broadcast_change(reason);
    }
    Ok(outcome.data)
}

fn execute_on_db(
    cfg: &AppConfig,
    area: &str,
    db: &mut IndexDb,
    req: DaemonRequest,
    commit_git: bool,
    batch_event_commits: bool,
) -> Result<ExecOutcome> {
    let now_ms = Timestamp::now().as_millisecond();
    let today = calendar::local_today();
    let op_ctx = OpContext {
        cfg,
        area,
        today: &today,
        now_ms,
        commit_git,
        caller_is_human: false,
    };
    let event_ctx = OpContext {
        commit_git: if batch_event_commits {
            false
        } else {
            commit_git
        },
        ..op_ctx
    };

    let read = |data| ExecOutcome {
        data,
        change_reason: None,
        schedule_git_flush: false,
        clear_git_flush: false,
    };
    let mutated = |data, reason| ExecOutcome {
        data,
        change_reason: Some(reason),
        schedule_git_flush: false,
        clear_git_flush: false,
    };
    let batched = |data, reason| ExecOutcome {
        data,
        change_reason: Some(reason),
        schedule_git_flush: batch_event_commits,
        clear_git_flush: false,
    };

    Ok(match req {
        DaemonRequest::Ping => read(serde_json::json!({ "ok": true })),
        DaemonRequest::Shutdown => read(serde_json::json!({ "stopping": true })),
        DaemonRequest::Subscribe => read(serde_json::json!({})),
        DaemonRequest::FlushGit => {
            let committed = if commit_git {
                ops::flush_host_events_git(cfg, area)?
            } else {
                false
            };
            read(serde_json::json!({ "committed": committed }))
        }
        DaemonRequest::Status => read(serde_json::to_value(db.summary_counts(&today, now_ms)?)?),
        DaemonRequest::Reindex => {
            let stats = db.rebuild_from_disk(cfg, area, now_ms)?;
            mutated(serde_json::to_value(stats)?, "reindex")
        }
        DaemonRequest::Agenda { date } => {
            let target = match date {
                Some(raw) => crate::date_parse::parse_task_date(&raw, &today)?
                    .date
                    .unwrap_or_else(|| today.clone()),
                None => today.clone(),
            };
            read(serde_json::to_value(db.agenda(&target)?)?)
        }
        DaemonRequest::TaskList { filter } => read(serde_json::to_value(db.list_tasks(&filter)?)?),
        DaemonRequest::TaskAdd { req } => {
            let task = ops::task_add(&op_ctx, db, req)?;
            mutated(serde_json::to_value(task)?, "task_add")
        }
        DaemonRequest::TaskSet { req } => {
            let task = ops::task_set(&op_ctx, db, req)?;
            mutated(serde_json::to_value(task)?, "task_set")
        }
        DaemonRequest::TaskDone {
            id,
            on,
            stop_clock,
            actor,
        } => {
            let on_date = match on {
                Some(raw) => crate::date_parse::parse_task_date(&raw, &today)?
                    .date
                    .unwrap_or_else(|| today.clone()),
                None => today.clone(),
            };
            let receipt = ops::task_done(&op_ctx, db, &id, &on_date, stop_clock, actor.as_deref())?;
            mutated(serde_json::to_value(receipt)?, "task_done")
        }
        DaemonRequest::TaskReopen { id } => {
            let task = ops::task_reopen(&op_ctx, db, &id)?;
            mutated(serde_json::to_value(task)?, "task_reopen")
        }
        DaemonRequest::TaskRm { id } => {
            let task = ops::task_rm(&op_ctx, db, &id)?;
            mutated(serde_json::to_value(task)?, "task_rm")
        }
        DaemonRequest::TaskMoveOverdue { target_date } => {
            let moved = ops::task_move_overdue(&op_ctx, db, &target_date)?;
            mutated(serde_json::json!({ "moved": moved }), "task_move_overdue")
        }
        DaemonRequest::ClockStart {
            task_id,
            note,
            actor,
        } => {
            let session_id = ops::clock_start(&event_ctx, db, &task_id, note, actor.as_deref())?;
            batched(
                serde_json::json!({ "session_id": session_id }),
                "clock_start",
            )
        }
        DaemonRequest::ClockStop { note, actor } => {
            let session_id = ops::clock_stop(&op_ctx, db, note, actor.as_deref())?;
            ExecOutcome {
                data: serde_json::json!({ "session_id": session_id }),
                change_reason: Some("clock_stop"),
                schedule_git_flush: false,
                clear_git_flush: true,
            }
        }
        DaemonRequest::ClockNote { note, actor } => {
            let session_id = ops::clock_note(&event_ctx, db, note, actor.as_deref())?;
            batched(
                serde_json::json!({ "session_id": session_id }),
                "clock_note",
            )
        }
        DaemonRequest::CardList {
            deck,
            due,
            new,
            proposed,
        } => read(serde_json::to_value(db.list_card_units(
            now_ms,
            deck.as_deref(),
            due,
            new,
            proposed,
        )?)?),
        DaemonRequest::CardStats { deck } => read(serde_json::to_value(db.review_stats(
            &today,
            now_ms,
            deck.as_deref(),
        )?)?),
        DaemonRequest::CardUnitDetail { card_id, unit_key } => read(serde_json::to_value(
            db.card_unit_detail(&card_id, &unit_key)?,
        )?),
        DaemonRequest::CardAdd { req } => {
            let card = ops::card_add(&op_ctx, db, req)?;
            mutated(serde_json::to_value(card)?, "card_add")
        }
        DaemonRequest::CardSuspend { id, suspended } => {
            ops::card_set_suspended(&op_ctx, db, &id, suspended)?;
            mutated(
                serde_json::json!({ "id": id, "suspended": suspended }),
                "card_suspend",
            )
        }
        DaemonRequest::CardRm { id } => {
            ops::card_rm(&op_ctx, db, &id)?;
            mutated(serde_json::json!({ "id": id }), "card_rm")
        }
        DaemonRequest::ReviewGrade {
            card_id,
            unit_key,
            grade,
            actor,
        } => {
            let rec =
                ops::review_grade(&event_ctx, db, &card_id, &unit_key, grade, actor.as_deref())?;
            batched(serde_json::to_value(rec)?, "review_grade")
        }
        DaemonRequest::ReviewUndo {
            target_event_id,
            actor,
        } => {
            let undone_id =
                ops::review_undo(&event_ctx, db, target_event_id.as_deref(), actor.as_deref())?;
            batched(
                serde_json::json!({ "undone_event_id": undone_id }),
                "review_undo",
            )
        }
        DaemonRequest::ReviewReset {
            card_id,
            unit_key,
            actor,
        } => {
            let event_id =
                ops::review_reset(&event_ctx, db, &card_id, &unit_key, actor.as_deref())?;
            batched(serde_json::json!({ "event_id": event_id }), "review_reset")
        }
        DaemonRequest::WikiLookup { name } => read(serde_json::to_value(db.lookup_entry(&name)?)?),
        DaemonRequest::WikiSearch {
            query,
            entry_type,
            limit,
        } => read(serde_json::to_value(db.search_entries(
            &query,
            entry_type.as_deref(),
            limit,
        )?)?),
        DaemonRequest::WikiList { entry_type } => read(serde_json::to_value(
            db.list_entries(entry_type.as_deref())?,
        )?),
        DaemonRequest::WikiShow { id } => read(serde_json::to_value(db.show_entry(&id)?)?),
        DaemonRequest::SourceAdd { req } => {
            let id = ops::source_add(&op_ctx, db, req)?;
            mutated(serde_json::json!({ "id": id }), "source_add")
        }
        DaemonRequest::TriageList => read(serde_json::to_value(db.triage_items()?)?),
        DaemonRequest::TriageAccept {
            id,
            schedule,
            human_confirmed,
        } => {
            let triage_ctx = OpContext {
                caller_is_human: human_confirmed,
                ..op_ctx
            };
            let summary = ops::triage_accept(&triage_ctx, db, &id, schedule.as_deref())?;
            mutated(serde_json::json!({ "summary": summary }), "triage_accept")
        }
        DaemonRequest::TriageDismiss {
            id,
            human_confirmed,
        } => {
            let triage_ctx = OpContext {
                caller_is_human: human_confirmed,
                ..op_ctx
            };
            let summary = ops::triage_dismiss(&triage_ctx, db, &id)?;
            mutated(serde_json::json!({ "summary": summary }), "triage_dismiss")
        }
        DaemonRequest::TriageRevisit { id, date } => {
            let summary = ops::triage_revisit(&op_ctx, db, &id, &date)?;
            mutated(serde_json::json!({ "summary": summary }), "triage_revisit")
        }
        DaemonRequest::Undo => {
            let rec = ops::undo_last(&op_ctx, db)?;
            mutated(serde_json::to_value(rec)?, "undo")
        }
    })
}

async fn write_json_line<T: Serialize>(
    write_half: &mut tokio::net::unix::OwnedWriteHalf,
    value: &T,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).unwrap_or_default();
    line.push('\n');
    write_half.write_all(line.as_bytes()).await?;
    write_half.flush().await
}

/// Client for talking to the running daemon (auto-starting it when needed).
pub struct DaemonClient {
    socket_path: PathBuf,
}

impl DaemonClient {
    pub fn new(socket_path: PathBuf) -> Self {
        Self { socket_path }
    }

    /// Sends one RPC request to an already-running daemon.
    pub async fn send_once(&self, req: &DaemonRequest) -> Result<serde_json::Value> {
        let stream = UnixStream::connect(&self.socket_path).await?;
        let (read_half, mut write_half) = stream.into_split();
        write_json_line(&mut write_half, req).await?;

        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await?;
        if line.trim().is_empty() {
            return Err(TesseraError::Validation(
                "daemon closed connection without replying".into(),
            ));
        }
        let resp: DaemonResponse = serde_json::from_str(line.trim())?;
        match resp {
            DaemonResponse::Ok { data } => Ok(data),
            DaemonResponse::Error { message } => Err(TesseraError::Validation(message)),
        }
    }

    /// Ensures the daemon is running (auto-spawning detached if absent) and sends one request.
    pub async fn request_or_start(
        &self,
        req: &DaemonRequest,
        root_override: Option<&Path>,
        cache_override: Option<&Path>,
        area: &str,
    ) -> Result<serde_json::Value> {
        if let Ok(val) = self.send_once(req).await {
            return Ok(val);
        }
        self.ensure_started(root_override, cache_override, area)
            .await?;
        self.send_once(req).await
    }

    pub async fn ensure_started(
        &self,
        root_override: Option<&Path>,
        cache_override: Option<&Path>,
        area: &str,
    ) -> Result<()> {
        if self.send_once(&DaemonRequest::Ping).await.is_ok() {
            return Ok(());
        }
        let exe = std::env::current_exe()?;
        let mut cmd = Command::new(exe);
        if let Some(root) = root_override {
            cmd.arg("--root").arg(root);
        }
        if let Some(cache) = cache_override {
            cmd.arg("--cache-dir").arg(cache);
        }
        cmd.arg("--area").arg(area);
        cmd.arg("daemon").arg("--socket").arg(&self.socket_path);
        // Strip transient caller agent-session flags so a daemon auto-started from an agent
        // CLI call never poisons subsequent human Tern hub sessions; per-request policy checks
        // run at the caller boundary and via `human_confirmed`.
        for var in [
            "ANTIGRAVITY_AGENT",
            "CLAUDECODE",
            "HERMES_AGENT",
            "PI_CODING_AGENT_DIR",
            "OMP_PROFILE",
            "TESSERA_DEFAULT_ONLY",
        ] {
            cmd.env_remove(var);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _child = cmd.spawn()?;

        let deadline = tokio::time::Instant::now() + STARTUP_POLL_LIMIT;
        while tokio::time::Instant::now() < deadline {
            if self.send_once(&DaemonRequest::Ping).await.is_ok() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Err(TesseraError::Validation(format!(
            "timed out waiting for tessera daemon at {}",
            self.socket_path.display()
        )))
    }

    /// Streams NDJSON `DaemonEvent` lines to stdout until EOF or interrupt.
    pub async fn stream_events_to_stdout(
        &self,
        root_override: Option<&Path>,
        cache_override: Option<&Path>,
        area: &str,
    ) -> Result<()> {
        self.ensure_started(root_override, cache_override, area)
            .await?;
        let stream = UnixStream::connect(&self.socket_path).await?;
        let (read_half, mut write_half) = stream.into_split();
        write_json_line(&mut write_half, &DaemonRequest::Subscribe).await?;

        let mut reader = BufReader::new(read_half);
        let mut stdout = tokio::io::stdout();
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await?;
            if n == 0 {
                break;
            }
            stdout.write_all(line.as_bytes()).await?;
            stdout.flush().await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn daemon_handles_rpc_mutations_and_event_stream() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("wiki");
        let cache = tmp.path().join("cache");
        let sock = tmp.path().join("tessera.sock");
        fs::create_dir_all(&root).unwrap();

        let cfg = AppConfig::from_paths(root, cache).unwrap();
        let sock_srv = sock.clone();
        let srv =
            tokio::spawn(async move { run_daemon(cfg, "default".into(), sock_srv, false).await });

        let client = DaemonClient::new(sock.clone());
        // Wait for listener bind.
        for _ in 0..40 {
            if client.send_once(&DaemonRequest::Ping).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        // Subscribe to events stream before mutating.
        let sub_stream = UnixStream::connect(&sock).await.unwrap();
        let (r, mut w) = sub_stream.into_split();
        write_json_line(&mut w, &DaemonRequest::Subscribe)
            .await
            .unwrap();
        let mut sub_reader = BufReader::new(r);
        let mut initial_line = String::new();
        sub_reader.read_line(&mut initial_line).await.unwrap();
        let initial_ev: DaemonEvent = serde_json::from_str(initial_line.trim()).unwrap();
        assert!(matches!(initial_ev, DaemonEvent::Snapshot { .. }));

        // Add task via RPC and verify event broadcast fires.
        let added = client
            .send_once(&DaemonRequest::TaskAdd {
                req: TaskAddRequest {
                    title: "Ship Slice 2".into(),
                    scheduled: Some("today".into()),
                    deadline: None,
                    warning_days: None,
                    repeat: None,
                    priority: None,
                    project: None,
                    refs: vec![],
                    tags: vec![],
                    notes: None,
                    proposed: false,
                    actor: Some("human:admin".into()),
                },
            })
            .await
            .unwrap();
        let task_id = added["id"].as_str().unwrap().to_owned();

        let mut changed_line = String::new();
        sub_reader.read_line(&mut changed_line).await.unwrap();
        let changed_ev: DaemonEvent = serde_json::from_str(changed_line.trim()).unwrap();
        assert!(matches!(changed_ev, DaemonEvent::DataChanged { .. }));

        // Clock start & stop through RPC.
        client
            .send_once(&DaemonRequest::ClockStart {
                task_id: task_id.clone(),
                note: Some("daemon test".into()),
                actor: Some("human:admin".into()),
            })
            .await
            .unwrap();
        let status = client.send_once(&DaemonRequest::Status).await.unwrap();
        assert_eq!(status["tasks_today"].as_u64(), Some(1));
        assert!(status["active_work"].is_object());

        client
            .send_once(&DaemonRequest::ClockStop {
                note: None,
                actor: Some("human:admin".into()),
            })
            .await
            .unwrap();

        client.send_once(&DaemonRequest::Shutdown).await.unwrap();
        srv.await.unwrap().unwrap();
    }
}
