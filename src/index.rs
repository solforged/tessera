//! Rebuildable local SQLite WAL + FTS5 index (`$XDG_CACHE_HOME/tessera/index.db`).
//!
//! Materializes OKF entries, backlinks, tasks, occurrences, clocked work sessions,
//! and FSRS-6 card schedules deterministically from Git files.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::calendar;
use crate::config::AppConfig;
use crate::error::{Result, TesseraError};
use crate::events;
use crate::fsrs::MS_PER_DAY;
use crate::model::{
    EventKind, InvestigationState, Priority, ProposalState, SourceMeta, Staleness, Task,
    TaskStatus, TrustTier, WikiEntry, WorkSession,
};
use crate::okf::{self, parse_okf_timestamp_ms};
use crate::yaml_store;

const SCHEMA_VERSION: i32 = 1;

const SCHEMA_SQL: &str = r#"
CREATE TABLE entries (
    id TEXT PRIMARY KEY,
    area TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    entry_type TEXT NOT NULL,
    title TEXT NOT NULL,
    description TEXT NOT NULL,
    aliases_json TEXT NOT NULL,
    tags_json TEXT NOT NULL,
    status TEXT NOT NULL,
    tier TEXT NOT NULL,
    stale_after TEXT,
    staleness TEXT NOT NULL,
    superseded_by TEXT,
    generated_by TEXT,
    generated_at TEXT,
    investigation_state TEXT,
    source_meta_json TEXT,
    body TEXT NOT NULL
);

CREATE TABLE entry_links (
    source_id TEXT NOT NULL,
    target_id TEXT NOT NULL,
    PRIMARY KEY (source_id, target_id)
);
CREATE INDEX idx_entry_links_target ON entry_links(target_id);

CREATE VIRTUAL TABLE entries_fts USING fts5(
    id UNINDEXED,
    title,
    aliases,
    description,
    tags,
    body,
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TABLE tasks (
    id TEXT PRIMARY KEY,
    file TEXT NOT NULL,
    title TEXT NOT NULL,
    status TEXT NOT NULL,
    proposal TEXT NOT NULL,
    scheduled TEXT,
    scheduled_time TEXT,
    deadline TEXT,
    deadline_time TEXT,
    warning_days INTEGER,
    repeat_json TEXT,
    priority TEXT,
    priority_rank INTEGER NOT NULL,
    project TEXT,
    refs_json TEXT NOT NULL,
    tags_json TEXT NOT NULL,
    notes TEXT,
    completed_on TEXT,
    created_by TEXT,
    created_at TEXT
);
CREATE INDEX idx_tasks_project ON tasks(project);
CREATE INDEX idx_tasks_status_proposal ON tasks(status, proposal);

CREATE TABLE task_occurrences (
    event_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    completed_on TEXT NOT NULL,
    prev_scheduled TEXT,
    prev_deadline TEXT,
    next_scheduled TEXT,
    next_deadline TEXT,
    undone INTEGER NOT NULL
);
CREATE INDEX idx_task_occ_task ON task_occurrences(task_id);
CREATE INDEX idx_task_occ_date ON task_occurrences(completed_on);

CREATE TABLE work_sessions (
    session_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    started_at_ms INTEGER NOT NULL,
    ended_at_ms INTEGER,
    note TEXT,
    reversed INTEGER NOT NULL,
    host TEXT NOT NULL,
    conflict_unclosed INTEGER NOT NULL
);
CREATE INDEX idx_work_sessions_task ON work_sessions(task_id);

CREATE TABLE cards (
    id TEXT PRIMARY KEY,
    file TEXT NOT NULL,
    deck TEXT NOT NULL,
    kind TEXT NOT NULL,
    body_json TEXT NOT NULL,
    hint TEXT,
    notes TEXT,
    source TEXT,
    locator TEXT,
    tags_json TEXT NOT NULL,
    proposal TEXT NOT NULL,
    suspended INTEGER NOT NULL,
    created_by TEXT,
    created_at TEXT
);
CREATE INDEX idx_cards_source ON cards(source);
CREATE INDEX idx_cards_deck ON cards(deck);

CREATE TABLE card_units (
    card_id TEXT NOT NULL,
    unit_key TEXT NOT NULL,
    deck TEXT NOT NULL,
    file TEXT NOT NULL,
    front TEXT NOT NULL,
    back TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    proposal TEXT NOT NULL,
    suspended INTEGER NOT NULL,
    stability REAL,
    difficulty REAL,
    interval_days INTEGER NOT NULL,
    repetitions INTEGER NOT NULL,
    lapses INTEGER NOT NULL,
    due_at INTEGER NOT NULL,
    last_reviewed_at INTEGER,
    last_shown_hash TEXT,
    wording_changed INTEGER NOT NULL,
    effective_reviews INTEGER NOT NULL,
    PRIMARY KEY (card_id, unit_key)
);
CREATE INDEX idx_card_units_due ON card_units(proposal, suspended, due_at);

CREATE TABLE review_events (
    event_id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL,
    unit_key TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    host TEXT NOT NULL,
    actor TEXT NOT NULL,
    kind TEXT NOT NULL,
    grade TEXT,
    shown_hash TEXT,
    undone INTEGER NOT NULL
);
CREATE INDEX idx_review_events_time ON review_events(undone, at_ms);

CREATE TABLE index_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

pub struct IndexDb {
    conn: Connection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RebuildStats {
    pub entries: usize,
    pub sources: usize,
    pub tasks: usize,
    pub cards: usize,
    pub card_units: usize,
    pub events: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveWorkSummary {
    pub session_id: String,
    pub task_id: String,
    pub task_title: Option<String>,
    pub started_at_ms: i64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryCounts {
    pub entries: usize,
    pub sources: usize,
    pub wiki_drafts: usize,
    pub stale_entries: usize,
    pub tasks_open: usize,
    pub tasks_overdue: usize,
    pub tasks_today: usize,
    pub tasks_proposed: usize,
    pub cards_units_active: usize,
    pub cards_due_review: usize,
    pub cards_due_new: usize,
    pub cards_proposed: usize,
    pub triage_total: usize,
    pub active_work: Option<ActiveWorkSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgendaView {
    pub date: String,
    pub overdue: Vec<Task>,
    pub today: Vec<Task>,
    pub upcoming: Vec<Task>,
    pub unplanned: Vec<Task>,
    pub done_today: Vec<Task>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeckRow {
    pub deck: String,
    pub due_review: usize,
    pub due_new: usize,
    pub total_units: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForecastDay {
    pub date: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewStats {
    pub date: String,
    pub due_review: usize,
    pub due_new: usize,
    pub total_units: usize,
    pub suspended_units: usize,
    pub retention_30d: Option<f64>,
    pub reviews_last_7d: usize,
    pub streak_days: usize,
    pub forecast: Vec<ForecastDay>,
    pub decks: Vec<DeckRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardUnitRow {
    pub card_id: String,
    pub unit_key: String,
    pub deck: String,
    pub front: String,
    pub back: String,
    pub source: Option<String>,
    pub locator: Option<String>,
    pub proposal: ProposalState,
    pub suspended: bool,
    pub is_new: bool,
    pub due_at: i64,
    pub interval_days: u32,
    pub wording_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardUnitDetail {
    pub card_id: String,
    pub unit_key: String,
    pub deck: String,
    pub file: String,
    pub front: String,
    pub back: String,
    pub content_hash: String,
    pub hint: Option<String>,
    pub notes: Option<String>,
    pub source: Option<String>,
    pub locator: Option<String>,
    pub tags: Vec<String>,
    pub proposal: ProposalState,
    pub suspended: bool,
    pub schedule: crate::fsrs::SchedulingState,
    pub last_shown_hash: Option<String>,
    pub wording_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TriageItem {
    WikiDraft {
        id: String,
        entry_type: String,
        title: String,
        description: String,
        generated_by: Option<String>,
        generated_at: Option<String>,
    },
    WikiStale {
        id: String,
        entry_type: String,
        title: String,
        description: String,
        stale_after: Option<String>,
        staleness: Staleness,
    },
    ProposedTask {
        task: Box<Task>,
    },
    ProposedCard {
        card_id: String,
        deck: String,
        front: String,
        back: String,
        source: Option<String>,
        created_by: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskFilter {
    pub query: Option<String>,
    pub project: Option<String>,
    pub status: Option<TaskStatus>,
    pub tag: Option<String>,
    pub proposed_only: bool,
    pub include_done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryDetail {
    pub entry: WikiEntry,
    pub backlinks: Vec<EntrySummary>,
    pub open_tasks: Vec<Task>,
    pub linked_cards: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntrySummary {
    pub id: String,
    pub entry_type: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub tier: TrustTier,
    pub staleness: Staleness,
}

impl IndexDb {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;

        let version: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != SCHEMA_VERSION {
            recreate_schema(&conn)?;
        }
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        recreate_schema(&conn)?;
        Ok(Self { conn })
    }

    /// Rebuilds the entire SQLite index deterministically from the area's Git files.
    pub fn rebuild_from_disk(
        &mut self,
        cfg: &AppConfig,
        area: &str,
        now_ms: i64,
    ) -> Result<RebuildStats> {
        let area_root = cfg.area_root(area)?;
        let scan = okf::scan_okf_area(&area_root, area, &cfg.private_areas, now_ms)?;
        let tasks = yaml_store::load_all_tasks(&area_root)?;
        let cards = yaml_store::load_all_cards(&area_root)?;
        let all_events = events::load_all_events(&area_root)?;

        // Derive card units and compute initial created_at timestamps for FSRS replay.
        let mut derived = Vec::new();
        let mut init_created = HashMap::new();
        for card in &cards {
            let created_ms = card
                .created_at
                .as_deref()
                .and_then(parse_okf_timestamp_ms)
                .or_else(|| {
                    ulid::Ulid::from_string(&card.id)
                        .ok()
                        .map(|u| u.timestamp_ms() as i64)
                })
                .unwrap_or(now_ms);
            for unit in card.validate_and_derive()? {
                init_created.insert((unit.card_id.clone(), unit.unit_key.clone()), created_ms);
                derived.push((card, unit));
            }
        }

        let replayed_fsrs = events::replay_fsrs(&init_created, &all_events);
        let work_sessions = events::replay_work_sessions(&all_events);
        let occurrences = events::replay_task_occurrences(&all_events);

        let undone_review_ids: HashSet<&str> = all_events
            .iter()
            .filter_map(|ev| match &ev.kind {
                EventKind::ReviewUndo { target_event_id } => Some(target_event_id.as_str()),
                _ => None,
            })
            .collect();

        let tx = self.conn.transaction()?;
        clear_tables(&tx)?;

        let mut sources = 0;
        {
            let mut ins_entry = tx.prepare(
                "INSERT INTO entries (
                    id, area, rel_path, entry_type, title, description, aliases_json, tags_json,
                    status, tier, stale_after, staleness, superseded_by, generated_by, generated_at,
                    investigation_state, source_meta_json, body
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            )?;
            let mut ins_fts = tx.prepare(
                "INSERT INTO entries_fts (id, title, aliases, description, tags, body)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut ins_link = tx.prepare(
                "INSERT OR IGNORE INTO entry_links (source_id, target_id) VALUES (?1, ?2)",
            )?;

            for e in &scan.entries {
                if e.entry_type.eq_ignore_ascii_case("Source") {
                    sources += 1;
                }
                ins_entry.execute(params![
                    e.id,
                    e.area,
                    e.rel_path,
                    e.entry_type,
                    e.title,
                    e.description,
                    serde_json::to_string(&e.aliases)?,
                    serde_json::to_string(&e.tags)?,
                    e.status,
                    e.tier.as_str(),
                    e.stale_after,
                    e.staleness.as_str(),
                    e.superseded_by,
                    e.generated_by,
                    e.generated_at,
                    e.investigation_state.map(InvestigationState::as_str),
                    e.source_meta
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()?,
                    e.body,
                ])?;
                ins_fts.execute(params![
                    e.id,
                    e.title,
                    e.aliases.join(" "),
                    e.description,
                    e.tags.join(" "),
                    e.body,
                ])?;
                for target in &e.links {
                    ins_link.execute(params![e.id, target])?;
                }
            }
        }

        {
            let mut ins_task = tx.prepare(
                "INSERT INTO tasks (
                    id, file, title, status, proposal, scheduled, scheduled_time,
                    deadline, deadline_time, warning_days, repeat_json, priority, priority_rank,
                    project, refs_json, tags_json, notes, completed_on, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            )?;
            for t in &tasks {
                ins_task.execute(params![
                    t.id,
                    t.file,
                    t.title,
                    t.status.as_str(),
                    t.proposal.as_str(),
                    t.scheduled,
                    t.scheduled_time,
                    t.deadline,
                    t.deadline_time,
                    t.warning_days.map(i64::from),
                    t.repeat.as_ref().map(serde_json::to_string).transpose()?,
                    t.priority.map(Priority::as_str),
                    t.priority.map(Priority::rank).unwrap_or(99),
                    t.project,
                    serde_json::to_string(&t.refs)?,
                    serde_json::to_string(&t.tags)?,
                    t.notes,
                    t.completed_on,
                    t.created_by,
                    t.created_at,
                ])?;
            }
        }

        {
            let mut ins_occ = tx.prepare(
                "INSERT INTO task_occurrences (
                    event_id, task_id, at_ms, completed_on, prev_scheduled, prev_deadline,
                    next_scheduled, next_deadline, undone
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for occ in &occurrences {
                ins_occ.execute(params![
                    occ.event_id,
                    occ.task_id,
                    occ.at_ms,
                    occ.completed_on,
                    occ.prev_scheduled,
                    occ.prev_deadline,
                    occ.next_scheduled,
                    occ.next_deadline,
                    i32::from(occ.undone),
                ])?;
            }
        }

        {
            let mut ins_work = tx.prepare(
                "INSERT INTO work_sessions (
                    session_id, task_id, started_at_ms, ended_at_ms, note, reversed, host, conflict_unclosed
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for ws in &work_sessions {
                ins_work.execute(params![
                    ws.session_id,
                    ws.task_id,
                    ws.started_at_ms,
                    ws.ended_at_ms,
                    ws.note,
                    i32::from(ws.reversed),
                    ws.host,
                    i32::from(ws.conflict_unclosed),
                ])?;
            }
        }

        {
            let mut ins_card = tx.prepare(
                "INSERT INTO cards (
                    id, file, deck, kind, body_json, hint, notes, source, locator,
                    tags_json, proposal, suspended, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            )?;
            for c in &cards {
                let kind = match c.body {
                    crate::model::CardBody::Basic { .. } => "basic",
                    crate::model::CardBody::Cloze { .. } => "cloze",
                };
                ins_card.execute(params![
                    c.id,
                    c.file,
                    c.deck,
                    kind,
                    serde_json::to_string(&c.body)?,
                    c.hint,
                    c.notes,
                    c.source,
                    c.locator,
                    serde_json::to_string(&c.tags)?,
                    c.proposal.as_str(),
                    i32::from(c.suspended),
                    c.created_by,
                    c.created_at,
                ])?;
            }
        }

        {
            let mut ins_unit = tx.prepare(
                "INSERT INTO card_units (
                    card_id, unit_key, deck, file, front, back, content_hash, proposal, suspended,
                    stability, difficulty, interval_days, repetitions, lapses, due_at,
                    last_reviewed_at, last_shown_hash, wording_changed, effective_reviews
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            )?;
            for (card, unit) in &derived {
                let key = (unit.card_id.clone(), unit.unit_key.clone());
                let rep = &replayed_fsrs[&key];
                let wording_changed = rep
                    .last_shown_hash
                    .as_deref()
                    .is_some_and(|h| h != unit.content_hash);
                ins_unit.execute(params![
                    unit.card_id,
                    unit.unit_key,
                    card.deck,
                    card.file,
                    unit.front,
                    unit.back,
                    unit.content_hash,
                    card.proposal.as_str(),
                    i32::from(card.suspended),
                    rep.schedule.stability,
                    rep.schedule.difficulty,
                    i64::from(rep.schedule.interval_days),
                    i64::from(rep.schedule.repetitions),
                    i64::from(rep.schedule.lapses),
                    rep.schedule.due_at,
                    rep.schedule.last_reviewed_at,
                    rep.last_shown_hash,
                    i32::from(wording_changed),
                    rep.effective_review_count as i64,
                ])?;
            }
        }

        {
            let mut ins_rev = tx.prepare(
                "INSERT INTO review_events (
                    event_id, card_id, unit_key, at_ms, host, actor, kind, grade, shown_hash, undone
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for ev in &all_events {
                let undone = i32::from(undone_review_ids.contains(ev.id.as_str()));
                match &ev.kind {
                    EventKind::ReviewGrade {
                        card_id,
                        unit_key,
                        grade,
                        shown_hash,
                        ..
                    } => {
                        ins_rev.execute(params![
                            ev.id,
                            card_id,
                            unit_key,
                            ev.at_ms,
                            ev.host,
                            ev.actor,
                            "grade",
                            grade.as_str(),
                            shown_hash,
                            undone,
                        ])?;
                    }
                    EventKind::ReviewReset { card_id, unit_key } => {
                        ins_rev.execute(params![
                            ev.id,
                            card_id,
                            unit_key,
                            ev.at_ms,
                            ev.host,
                            ev.actor,
                            "reset",
                            Option::<String>::None,
                            Option::<String>::None,
                            undone,
                        ])?;
                    }
                    _ => {}
                }
            }
        }

        tx.execute(
            "INSERT OR REPLACE INTO index_meta (key, value) VALUES ('rebuilt_at_ms', ?1)",
            params![now_ms.to_string()],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO index_meta (key, value) VALUES ('warnings_json', ?1)",
            params![serde_json::to_string(&scan.warnings)?],
        )?;

        tx.commit()?;

        Ok(RebuildStats {
            entries: scan.entries.len(),
            sources,
            tasks: tasks.len(),
            cards: cards.len(),
            card_units: derived.len(),
            events: all_events.len(),
            warnings: scan.warnings,
        })
    }

    pub fn summary_counts(&self, today: &str, now_ms: i64) -> Result<SummaryCounts> {
        let entries = self.count_query("SELECT COUNT(*) FROM entries", [])?;
        let sources = self.count_query(
            "SELECT COUNT(*) FROM entries WHERE LOWER(entry_type) = 'source'",
            [],
        )?;
        let wiki_drafts =
            self.count_query("SELECT COUNT(*) FROM entries WHERE status = 'draft'", [])?;
        let stale_entries = self.count_query(
            "SELECT COUNT(*) FROM entries WHERE staleness IN ('stale', 'malformed') AND status != 'deprecated'",
            [],
        )?;

        let agenda = self.agenda(today)?;
        let tasks_open = self.count_query(
            "SELECT COUNT(*) FROM tasks WHERE proposal = 'active' AND status IN ('todo', 'doing', 'waiting')",
            [],
        )?;
        let tasks_proposed =
            self.count_query("SELECT COUNT(*) FROM tasks WHERE proposal = 'draft'", [])?;

        let cards_units_active = self.count_query(
            "SELECT COUNT(*) FROM card_units WHERE proposal = 'active' AND suspended = 0",
            [],
        )?;
        let cards_due_review = self.count_query(
            "SELECT COUNT(*) FROM card_units WHERE proposal = 'active' AND suspended = 0 AND last_reviewed_at IS NOT NULL AND due_at <= ?1",
            params![now_ms],
        )?;
        let cards_due_new = self.count_query(
            "SELECT COUNT(*) FROM card_units WHERE proposal = 'active' AND suspended = 0 AND last_reviewed_at IS NULL",
            [],
        )?;
        let cards_proposed =
            self.count_query("SELECT COUNT(*) FROM cards WHERE proposal = 'draft'", [])?;

        let active_work = self.active_work_session()?;
        let triage_total = wiki_drafts + stale_entries + tasks_proposed + cards_proposed;

        Ok(SummaryCounts {
            entries,
            sources,
            wiki_drafts,
            stale_entries,
            tasks_open,
            tasks_overdue: agenda.overdue.len(),
            tasks_today: agenda.today.len(),
            tasks_proposed,
            cards_units_active,
            cards_due_review,
            cards_due_new,
            cards_proposed,
            triage_total,
            active_work,
        })
    }

    pub fn active_work_session(&self) -> Result<Option<ActiveWorkSummary>> {
        self.conn
            .query_row(
                "SELECT w.session_id, w.task_id, t.title, w.started_at_ms, w.note
                 FROM work_sessions w
                 LEFT JOIN tasks t ON t.id = w.task_id
                 WHERE w.ended_at_ms IS NULL AND w.reversed = 0 AND w.conflict_unclosed = 0
                 ORDER BY w.started_at_ms DESC LIMIT 1",
                [],
                |row| {
                    Ok(ActiveWorkSummary {
                        session_id: row.get(0)?,
                        task_id: row.get(1)?,
                        task_title: row.get(2)?,
                        started_at_ms: row.get(3)?,
                        note: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(TesseraError::Sql)
    }

    pub fn work_sessions_for_task(&self, task_id: &str) -> Result<Vec<WorkSession>> {
        let mut stmt = self.conn.prepare(
            "SELECT session_id, task_id, started_at_ms, ended_at_ms, note, reversed, host, conflict_unclosed
             FROM work_sessions WHERE task_id = ?1 ORDER BY started_at_ms DESC",
        )?;
        let rows = stmt.query_map([task_id], |row| {
            Ok(WorkSession {
                session_id: row.get(0)?,
                task_id: row.get(1)?,
                started_at_ms: row.get(2)?,
                ended_at_ms: row.get(3)?,
                note: row.get(4)?,
                reversed: row.get::<_, i32>(5)? != 0,
                host: row.get(6)?,
                conflict_unclosed: row.get::<_, i32>(7)? != 0,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(TesseraError::Sql)
    }

    /// Computes Tessera's deduplicated Day Agenda (Overdue, Today, Upcoming 7d, Unplanned, Done today).
    pub fn agenda(&self, today: &str) -> Result<AgendaView> {
        calendar::validate_civil_date(today)?;
        let upcoming_end = calendar::add_days(today, 7)?;

        let all_active = self.load_tasks_where("proposal = 'active'")?;
        let mut overdue = Vec::new();
        let mut today_rows = Vec::new();
        let mut upcoming = Vec::new();
        let mut unplanned = Vec::new();
        let mut done_today = Vec::new();
        let mut done_ids = HashSet::new();

        for task in all_active {
            if task.status == TaskStatus::Canceled {
                continue;
            }
            if task.status == TaskStatus::Done {
                if task.completed_on.as_deref() == Some(today) {
                    done_ids.insert(task.id.clone());
                    done_today.push(task);
                }
                continue;
            }

            let sched = task.scheduled.as_deref();
            let dead = task.deadline.as_deref();

            let is_overdue = sched.is_some_and(|d| d < today) || dead.is_some_and(|d| d < today);
            if is_overdue {
                overdue.push(task);
                continue;
            }

            let warning_hit = match (dead, task.warning_days) {
                (Some(d), Some(days)) => calendar::add_days(d, -i64::from(days))
                    .ok()
                    .is_some_and(|warn_start| today >= warn_start.as_str() && today <= d),
                _ => false,
            };

            let is_today = sched == Some(today)
                || dead == Some(today)
                || task.status == TaskStatus::Doing
                || warning_hit;
            if is_today {
                today_rows.push(task);
                continue;
            }

            let earliest_future = match (sched, dead) {
                (Some(s), Some(d)) => Some(s.min(d)),
                (Some(s), None) => Some(s),
                (None, Some(d)) => Some(d),
                (None, None) => None,
            };

            match earliest_future {
                Some(d) if d > today && d <= upcoming_end.as_str() => upcoming.push(task),
                Some(_) => {}
                None => unplanned.push(task),
            }
        }

        // Also include repeating tasks completed on `today` (their live row advanced to `todo`).
        let mut occ_stmt = self.conn.prepare(
            "SELECT DISTINCT task_id FROM task_occurrences WHERE completed_on = ?1 AND undone = 0",
        )?;
        let occ_ids: Vec<String> = occ_stmt
            .query_map([today], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for id in occ_ids {
            if !done_ids.contains(&id)
                && let Some(task) = self.task_by_id(&id)?
            {
                done_today.push(task);
            }
        }

        sort_agenda_rows(&mut overdue);
        sort_agenda_rows(&mut today_rows);
        sort_agenda_rows(&mut upcoming);
        sort_agenda_rows(&mut unplanned);

        Ok(AgendaView {
            date: today.to_owned(),
            overdue,
            today: today_rows,
            upcoming,
            unplanned,
            done_today,
        })
    }

    pub fn review_stats(
        &self,
        today: &str,
        now_ms: i64,
        deck_filter: Option<&str>,
    ) -> Result<ReviewStats> {
        calendar::validate_civil_date(today)?;
        let mut stmt = self.conn.prepare(
            "SELECT deck, suspended, due_at, last_reviewed_at
             FROM card_units WHERE proposal = 'active'",
        )?;
        let mut decks_map: BTreeMap<String, DeckRow> = BTreeMap::new();
        let mut due_review = 0_usize;
        let mut due_new = 0_usize;
        let mut total_units = 0_usize;
        let mut suspended_units = 0_usize;
        let mut forecast_counts = [0_usize; 14];

        let today_start_ms = parse_okf_timestamp_ms(today).unwrap_or(now_ms);

        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i32>(1)? != 0,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<i64>>(3)?,
            ))
        })?;

        for row in rows {
            let (deck, suspended, due_at, last_reviewed_at) = row?;
            let is_new = last_reviewed_at.is_none();

            if !suspended {
                let d = decks_map.entry(deck.clone()).or_insert_with(|| DeckRow {
                    deck: deck.clone(),
                    due_review: 0,
                    due_new: 0,
                    total_units: 0,
                });
                d.total_units += 1;
                if is_new {
                    d.due_new += 1;
                } else if due_at <= now_ms {
                    d.due_review += 1;
                }
            }

            if deck_filter.is_some_and(|want| !deck.eq_ignore_ascii_case(want)) {
                continue;
            }
            if suspended {
                suspended_units += 1;
                continue;
            }
            total_units += 1;
            if is_new {
                due_new += 1;
            } else if due_at <= now_ms {
                due_review += 1;
                forecast_counts[0] += 1;
            } else {
                let day_idx = ((due_at - today_start_ms) / MS_PER_DAY).max(0) as usize;
                if day_idx < forecast_counts.len() {
                    forecast_counts[day_idx] += 1;
                }
            }
        }

        let mut forecast = Vec::with_capacity(14);
        for (i, &count) in forecast_counts.iter().enumerate() {
            forecast.push(ForecastDay {
                date: calendar::add_days(today, i as i64)?,
                count,
            });
        }

        // 30-day retention, last-7-day count, and streak across effective grades.
        let cutoff_30d = now_ms.saturating_sub(30 * MS_PER_DAY);
        let cutoff_7d = now_ms.saturating_sub(7 * MS_PER_DAY);

        let mut ev_stmt = self.conn.prepare(
            "SELECT at_ms, grade FROM review_events WHERE undone = 0 AND kind = 'grade' ORDER BY at_ms DESC",
        )?;
        let mut total_30d = 0_usize;
        let mut passed_30d = 0_usize;
        let mut reviews_last_7d = 0_usize;
        let mut active_days = BTreeSet::new();

        let ev_rows = ev_stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        for ev in ev_rows {
            let (at_ms, grade) = ev?;
            if let Ok(ts) = jiff::Timestamp::from_millisecond(at_ms) {
                let day = ts.to_zoned(jiff::tz::TimeZone::system()).date().to_string();
                active_days.insert(day);
            }
            if at_ms >= cutoff_7d {
                reviews_last_7d += 1;
            }
            if at_ms >= cutoff_30d {
                total_30d += 1;
                if grade.as_deref() != Some("again") {
                    passed_30d += 1;
                }
            }
        }

        let retention_30d = if total_30d > 0 {
            Some(passed_30d as f64 / total_30d as f64)
        } else {
            None
        };

        let mut streak_days = 0_usize;
        let mut cursor_day = today.to_owned();
        if !active_days.contains(&cursor_day) {
            // If nothing reviewed yet today, count consecutive days ending yesterday.
            if let Ok(prev) = calendar::add_days(&cursor_day, -1) {
                cursor_day = prev;
            }
        }
        while active_days.contains(&cursor_day) {
            streak_days += 1;
            match calendar::add_days(&cursor_day, -1) {
                Ok(prev) => cursor_day = prev,
                Err(_) => break,
            }
        }

        Ok(ReviewStats {
            date: today.to_owned(),
            due_review,
            due_new,
            total_units,
            suspended_units,
            retention_30d,
            reviews_last_7d,
            streak_days,
            forecast,
            decks: decks_map.into_values().collect(),
        })
    }

    pub fn list_card_units(
        &self,
        now_ms: i64,
        deck: Option<&str>,
        only_due: bool,
        only_new: bool,
        only_proposed: bool,
    ) -> Result<Vec<CardUnitRow>> {
        let mut sql = String::from(
            "SELECT u.card_id, u.unit_key, u.deck, u.front, u.back, c.source, c.locator,
                    u.proposal, u.suspended, u.due_at, u.last_reviewed_at, u.interval_days, u.wording_changed
             FROM card_units u JOIN cards c ON c.id = u.card_id WHERE 1=1",
        );
        if only_proposed {
            sql.push_str(" AND u.proposal = 'draft'");
        } else {
            sql.push_str(" AND u.proposal = 'active' AND u.suspended = 0");
        }
        if only_due {
            sql.push_str(" AND u.last_reviewed_at IS NOT NULL AND u.due_at <= ?1");
        }
        if only_new {
            sql.push_str(" AND u.last_reviewed_at IS NULL");
        }
        sql.push_str(" ORDER BY u.due_at ASC, u.card_id ASC, u.unit_key ASC");

        let mut stmt = self.conn.prepare(&sql)?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<CardUnitRow> {
            let prop = parse_proposal(r.get_ref(7)?.as_str().unwrap_or("active"));
            let last_rev: Option<i64> = r.get(10)?;
            Ok(CardUnitRow {
                card_id: r.get(0)?,
                unit_key: r.get(1)?,
                deck: r.get(2)?,
                front: r.get(3)?,
                back: r.get(4)?,
                source: r.get(5)?,
                locator: r.get(6)?,
                proposal: prop,
                suspended: r.get::<_, i32>(8)? != 0,
                is_new: last_rev.is_none(),
                due_at: r.get(9)?,
                interval_days: r.get::<_, i64>(11)? as u32,
                wording_changed: r.get::<_, i32>(12)? != 0,
            })
        };

        let mut out = if only_due {
            stmt.query_map(params![now_ms], map_row)?
                .collect::<std::result::Result<Vec<_>, _>>()?
        } else {
            stmt.query_map([], map_row)?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };

        if let Some(d) = deck {
            out.retain(|row| row.deck.eq_ignore_ascii_case(d));
        }
        Ok(out)
    }

    pub fn lookup_entry(&self, name: &str) -> Result<Vec<EntrySummary>> {
        let needle = name.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT id, entry_type, title, description, aliases_json, status, tier, staleness
             FROM entries ORDER BY id",
        )?;
        let mut exact = Vec::new();
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?;
        for row in rows {
            let (id, entry_type, title, description, aliases_json, status, tier, staleness) = row?;
            let aliases: Vec<String> = serde_json::from_str(&aliases_json).unwrap_or_default();
            let matches = id.eq_ignore_ascii_case(&needle)
                || title.to_ascii_lowercase() == needle
                || aliases.iter().any(|a| a.to_ascii_lowercase() == needle);
            if matches {
                exact.push(EntrySummary {
                    id,
                    entry_type,
                    title,
                    description,
                    status,
                    tier: parse_tier(&tier),
                    staleness: parse_staleness(&staleness),
                });
            }
        }
        Ok(exact)
    }

    pub fn search_entries(
        &self,
        query: &str,
        entry_type: Option<&str>,
        limit: usize,
    ) -> Result<Vec<EntrySummary>> {
        let fts_query = build_fts_query(query);
        if fts_query.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT e.id, e.entry_type, e.title, e.description, e.status, e.tier, e.staleness
             FROM entries_fts f
             JOIN entries e ON e.id = f.id
             WHERE entries_fts MATCH ?1
               AND (?2 IS NULL OR LOWER(e.entry_type) = LOWER(?2))
             ORDER BY bm25(entries_fts, 10.0, 8.0, 5.0, 3.0, 1.0)
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![fts_query, entry_type, limit as i64], |r| {
            Ok(EntrySummary {
                id: r.get(0)?,
                entry_type: r.get(1)?,
                title: r.get(2)?,
                description: r.get(3)?,
                status: r.get(4)?,
                tier: parse_tier(&r.get::<_, String>(5)?),
                staleness: parse_staleness(&r.get::<_, String>(6)?),
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(TesseraError::Sql)
    }

    /// Loads one OKF entry together with backlinks, linked open tasks, and linked card count.
    pub fn show_entry(&self, id: &str) -> Result<Option<EntryDetail>> {
        let normalized = id.trim().trim_start_matches('/').trim_end_matches(".md");
        let entry: Option<WikiEntry> = self
            .conn
            .query_row(
                "SELECT id, area, rel_path, entry_type, title, description, aliases_json, tags_json,
                        status, tier, stale_after, staleness, superseded_by, generated_by, generated_at,
                        investigation_state, source_meta_json, body
                 FROM entries WHERE id = ?1",
                [normalized],
                |r| {
                    let aliases_json: String = r.get(6)?;
                    let tags_json: String = r.get(7)?;
                    let inv_str: Option<String> = r.get(15)?;
                    let src_json: Option<String> = r.get(16)?;
                    Ok(WikiEntry {
                        id: r.get(0)?,
                        area: r.get(1)?,
                        rel_path: r.get(2)?,
                        entry_type: r.get(3)?,
                        title: r.get(4)?,
                        description: r.get(5)?,
                        aliases: serde_json::from_str(&aliases_json).unwrap_or_default(),
                        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                        status: r.get(8)?,
                        tier: parse_tier(&r.get::<_, String>(9)?),
                        stale_after: r.get(10)?,
                        staleness: parse_staleness(&r.get::<_, String>(11)?),
                        superseded_by: r.get(12)?,
                        generated_by: r.get(13)?,
                        generated_at: r.get(14)?,
                        investigation_state: inv_str.as_deref().and_then(InvestigationState::parse),
                        source_meta: src_json
                            .as_deref()
                            .and_then(|s| serde_json::from_str::<SourceMeta>(s).ok()),
                        links: Vec::new(),
                        body: r.get(17)?,
                    })
                },
            )
            .optional()?;

        let Some(mut entry) = entry else {
            return Ok(None);
        };

        let mut fwd_stmt = self
            .conn
            .prepare("SELECT target_id FROM entry_links WHERE source_id = ?1 ORDER BY target_id")?;
        entry.links = fwd_stmt
            .query_map([&entry.id], |r| r.get(0))?
            .collect::<std::result::Result<Vec<String>, _>>()?;

        let mut back_stmt = self.conn.prepare(
            "SELECT e.id, e.entry_type, e.title, e.description, e.status, e.tier, e.staleness
             FROM entry_links l JOIN entries e ON e.id = l.source_id
             WHERE l.target_id = ?1 ORDER BY e.title",
        )?;
        let backlinks = back_stmt
            .query_map([&entry.id], |r| {
                Ok(EntrySummary {
                    id: r.get(0)?,
                    entry_type: r.get(1)?,
                    title: r.get(2)?,
                    description: r.get(3)?,
                    status: r.get(4)?,
                    tier: parse_tier(&r.get::<_, String>(5)?),
                    staleness: parse_staleness(&r.get::<_, String>(6)?),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let open_tasks = self
            .load_tasks_where("proposal = 'active' AND status IN ('todo', 'doing', 'waiting')")?
            .into_iter()
            .filter(|t| {
                t.project.as_deref() == Some(entry.id.as_str())
                    || t.refs.iter().any(|r| r == &entry.id)
            })
            .collect();

        let linked_cards = self.count_query(
            "SELECT COUNT(*) FROM cards WHERE source = ?1 AND proposal != 'dismissed'",
            [&entry.id],
        )?;

        Ok(Some(EntryDetail {
            entry,
            backlinks,
            open_tasks,
            linked_cards,
        }))
    }

    pub fn list_tasks(&self, filter: &TaskFilter) -> Result<Vec<Task>> {
        let where_clause = if filter.proposed_only {
            "proposal = 'draft'"
        } else if filter.include_done {
            "proposal = 'active'"
        } else {
            "proposal = 'active' AND status IN ('todo', 'doing', 'waiting')"
        };
        let mut rows = self.load_tasks_where(where_clause)?;
        if let Some(proj) = filter
            .project
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let norm = proj.trim_start_matches('/').trim_end_matches(".md");
            rows.retain(|t| {
                t.project.as_deref().is_some_and(|p| {
                    p.eq_ignore_ascii_case(norm)
                        || p.rsplit('/')
                            .next()
                            .is_some_and(|slug| slug.eq_ignore_ascii_case(norm))
                })
            });
        }
        if let Some(status) = filter.status {
            rows.retain(|t| t.status == status);
        }
        if let Some(tag) = filter
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            rows.retain(|t| t.tags.iter().any(|x| x.eq_ignore_ascii_case(tag)));
        }
        if let Some(q) = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let needle = q.to_ascii_lowercase();
            rows.retain(|t| {
                t.title.to_ascii_lowercase().contains(&needle)
                    || t.notes
                        .as_deref()
                        .is_some_and(|n| n.to_ascii_lowercase().contains(&needle))
                    || t.project
                        .as_deref()
                        .is_some_and(|p| p.to_ascii_lowercase().contains(&needle))
            });
        }
        sort_agenda_rows(&mut rows);
        Ok(rows)
    }

    pub fn list_entries(&self, entry_type: Option<&str>) -> Result<Vec<EntrySummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, entry_type, title, description, status, tier, staleness
             FROM entries
             WHERE (?1 IS NULL OR LOWER(entry_type) = LOWER(?1))
             ORDER BY entry_type, title",
        )?;
        let rows = stmt.query_map(params![entry_type], |r| {
            Ok(EntrySummary {
                id: r.get(0)?,
                entry_type: r.get(1)?,
                title: r.get(2)?,
                description: r.get(3)?,
                status: r.get(4)?,
                tier: parse_tier(&r.get::<_, String>(5)?),
                staleness: parse_staleness(&r.get::<_, String>(6)?),
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(TesseraError::Sql)
    }

    pub fn card_unit_detail(
        &self,
        card_id: &str,
        unit_key: &str,
    ) -> Result<Option<CardUnitDetail>> {
        self.conn
            .query_row(
                "SELECT u.card_id, u.unit_key, u.deck, u.file, u.front, u.back, u.content_hash,
                        c.hint, c.notes, c.source, c.locator, c.tags_json, u.proposal, u.suspended,
                        u.stability, u.difficulty, u.interval_days, u.repetitions, u.lapses,
                        u.due_at, u.last_reviewed_at, u.last_shown_hash, u.wording_changed
                 FROM card_units u JOIN cards c ON c.id = u.card_id
                 WHERE u.card_id = ?1 AND u.unit_key = ?2",
                params![card_id, unit_key],
                |r| {
                    let tags_json: String = r.get(11)?;
                    let prop_s: String = r.get(12)?;
                    Ok(CardUnitDetail {
                        card_id: r.get(0)?,
                        unit_key: r.get(1)?,
                        deck: r.get(2)?,
                        file: r.get(3)?,
                        front: r.get(4)?,
                        back: r.get(5)?,
                        content_hash: r.get(6)?,
                        hint: r.get(7)?,
                        notes: r.get(8)?,
                        source: r.get(9)?,
                        locator: r.get(10)?,
                        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                        proposal: parse_proposal(&prop_s),
                        suspended: r.get::<_, i32>(13)? != 0,
                        schedule: crate::fsrs::SchedulingState {
                            stability: r.get(14)?,
                            difficulty: r.get(15)?,
                            interval_days: r.get::<_, i64>(16)? as u32,
                            repetitions: r.get::<_, i64>(17)? as u32,
                            lapses: r.get::<_, i64>(18)? as u32,
                            due_at: r.get(19)?,
                            last_reviewed_at: r.get(20)?,
                        },
                        last_shown_hash: r.get(21)?,
                        wording_changed: r.get::<_, i32>(22)? != 0,
                    })
                },
            )
            .optional()
            .map_err(TesseraError::Sql)
    }

    pub fn latest_effective_review_event_id(&self) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT event_id FROM review_events WHERE undone = 0 ORDER BY at_ms DESC, event_id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(TesseraError::Sql)
    }

    /// Unified Triage queue: proposed tasks, proposed cards, wiki drafts, and stale/revisit entries.
    pub fn triage_items(&self) -> Result<Vec<TriageItem>> {
        let mut items = Vec::new();

        for task in self.load_tasks_where("proposal = 'draft'")? {
            items.push(TriageItem::ProposedTask {
                task: Box::new(task),
            });
        }

        {
            let mut stmt = self.conn.prepare(
                "SELECT c.id, c.deck, COALESCE(u.front, ''), COALESCE(u.back, ''), c.source, c.created_by
                 FROM cards c
                 LEFT JOIN card_units u ON u.card_id = c.id
                 WHERE c.proposal = 'draft'
                 GROUP BY c.id
                 ORDER BY c.id DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(TriageItem::ProposedCard {
                    card_id: r.get(0)?,
                    deck: r.get(1)?,
                    front: r.get(2)?,
                    back: r.get(3)?,
                    source: r.get(4)?,
                    created_by: r.get(5)?,
                })
            })?;
            for row in rows {
                items.push(row?);
            }
        }

        {
            let mut stmt = self.conn.prepare(
                "SELECT id, entry_type, title, description, generated_by, generated_at
                 FROM entries WHERE status = 'draft' ORDER BY COALESCE(generated_at, '') DESC, id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(TriageItem::WikiDraft {
                    id: r.get(0)?,
                    entry_type: r.get(1)?,
                    title: r.get(2)?,
                    description: r.get(3)?,
                    generated_by: r.get(4)?,
                    generated_at: r.get(5)?,
                })
            })?;
            for row in rows {
                items.push(row?);
            }
        }

        {
            let mut stmt = self.conn.prepare(
                "SELECT id, entry_type, title, description, stale_after, staleness
                 FROM entries
                 WHERE staleness IN ('stale', 'malformed') AND status != 'deprecated' AND status != 'draft'
                 ORDER BY COALESCE(stale_after, ''), id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(TriageItem::WikiStale {
                    id: r.get(0)?,
                    entry_type: r.get(1)?,
                    title: r.get(2)?,
                    description: r.get(3)?,
                    stale_after: r.get(4)?,
                    staleness: parse_staleness(&r.get::<_, String>(5)?),
                })
            })?;
            for row in rows {
                items.push(row?);
            }
        }

        Ok(items)
    }

    pub fn task_by_id(&self, id: &str) -> Result<Option<Task>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, file, title, status, proposal, scheduled, scheduled_time,
                    deadline, deadline_time, warning_days, repeat_json, priority,
                    project, refs_json, tags_json, notes, completed_on, created_by, created_at
             FROM tasks WHERE id = ?1",
        )?;
        stmt.query_row([id], task_from_row)
            .optional()
            .map_err(TesseraError::Sql)
    }

    fn count_query<P: rusqlite::Params>(&self, sql: &str, params: P) -> Result<usize> {
        let count: i64 = self.conn.query_row(sql, params, |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    fn load_tasks_where(&self, where_clause: &str) -> Result<Vec<Task>> {
        let sql = format!(
            "SELECT id, file, title, status, proposal, scheduled, scheduled_time,
                    deadline, deadline_time, warning_days, repeat_json, priority,
                    project, refs_json, tags_json, notes, completed_on, created_by, created_at
             FROM tasks WHERE {where_clause}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], task_from_row)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(TesseraError::Sql)
    }
}

fn recreate_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA writable_schema = ON;
         DELETE FROM sqlite_master WHERE type IN ('table', 'index', 'trigger', 'view');
         PRAGMA writable_schema = OFF;
         VACUUM;",
    )?;
    conn.execute_batch(SCHEMA_SQL)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

fn clear_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "DELETE FROM entries;
         DELETE FROM entry_links;
         DELETE FROM entries_fts;
         DELETE FROM tasks;
         DELETE FROM task_occurrences;
         DELETE FROM work_sessions;
         DELETE FROM cards;
         DELETE FROM card_units;
         DELETE FROM review_events;",
    )?;
    Ok(())
}

fn task_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    let status_s: String = r.get(3)?;
    let prop_s: String = r.get(4)?;
    let repeat_json: Option<String> = r.get(10)?;
    let prio_s: Option<String> = r.get(11)?;
    let refs_json: String = r.get(13)?;
    let tags_json: String = r.get(14)?;

    Ok(Task {
        id: r.get(0)?,
        file: r.get(1)?,
        title: r.get(2)?,
        status: parse_task_status(&status_s),
        proposal: parse_proposal(&prop_s),
        scheduled: r.get(5)?,
        scheduled_time: r.get(6)?,
        deadline: r.get(7)?,
        deadline_time: r.get(8)?,
        warning_days: r.get::<_, Option<i64>>(9)?.map(|v| v as u32),
        repeat: repeat_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok()),
        priority: prio_s.as_deref().and_then(parse_priority),
        project: r.get(12)?,
        refs: serde_json::from_str(&refs_json).unwrap_or_default(),
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
        notes: r.get(15)?,
        completed_on: r.get(16)?,
        created_by: r.get(17)?,
        created_at: r.get(18)?,
    })
}

fn sort_agenda_rows(rows: &mut [Task]) {
    rows.sort_by(|a, b| {
        let date_a = a
            .scheduled
            .as_deref()
            .or(a.deadline.as_deref())
            .unwrap_or("9999-99-99");
        let date_b = b
            .scheduled
            .as_deref()
            .or(b.deadline.as_deref())
            .unwrap_or("9999-99-99");
        let time_a = a.scheduled_time.as_deref().or(a.deadline_time.as_deref());
        let time_b = b.scheduled_time.as_deref().or(b.deadline_time.as_deref());
        let prio_a = a.priority.map(Priority::rank).unwrap_or(99);
        let prio_b = b.priority.map(Priority::rank).unwrap_or(99);
        date_a
            .cmp(date_b)
            .then_with(|| time_a.is_some().cmp(&time_b.is_some()))
            .then_with(|| time_a.cmp(&time_b))
            .then_with(|| prio_a.cmp(&prio_b))
            .then_with(|| a.title.cmp(&b.title))
    });
}

fn build_fts_query(raw: &str) -> String {
    raw.split_whitespace()
        .filter_map(|tok| {
            let clean: String = tok
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if clean.is_empty() {
                None
            } else {
                Some(format!("\"{clean}\"*"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_tier(s: &str) -> TrustTier {
    match s {
        "human-reviewed" => TrustTier::HumanReviewed,
        "machine-confirmed" => TrustTier::MachineConfirmed,
        _ => TrustTier::Unverified,
    }
}

fn parse_staleness(s: &str) -> Staleness {
    match s {
        "stale" => Staleness::Stale,
        "malformed" => Staleness::Malformed,
        _ => Staleness::Fresh,
    }
}

fn parse_proposal(s: &str) -> ProposalState {
    match s {
        "draft" => ProposalState::Draft,
        "dismissed" => ProposalState::Dismissed,
        _ => ProposalState::Active,
    }
}

fn parse_task_status(s: &str) -> TaskStatus {
    match s {
        "doing" => TaskStatus::Doing,
        "waiting" => TaskStatus::Waiting,
        "done" => TaskStatus::Done,
        "canceled" => TaskStatus::Canceled,
        _ => TaskStatus::Todo,
    }
}

fn parse_priority(s: &str) -> Option<Priority> {
    match s {
        "high" => Some(Priority::High),
        "medium" => Some(Priority::Medium),
        "low" => Some(Priority::Low),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsrs::Grade;
    use crate::model::{Card, CardBody, EventEnvelope};
    use crate::yaml_store::{CardFile, TaskFile, write_card_file, write_task_file};
    use tempfile::TempDir;

    #[test]
    fn rebuilds_okf_sources_tasks_cards_events_and_joins_them() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("projects")).unwrap();
        fs::create_dir_all(root.join("sources")).unwrap();
        fs::write(
            root.join("projects/tessera.md"),
            "---\ntype: Project\ntitle: Tessera\ndescription: Tern-native PKM.\nstatus: stable\n---\nBuilt on [Histories](../sources/histories.md).\n",
        )
        .unwrap();
        fs::write(
            root.join("sources/histories.md"),
            "---\ntype: Source\ntitle: Histories\ndescription: Polybius.\nstatus: draft\nx-tessera-kind: book\nstale_after: 2026-12-01\n---\nAnacyclosis.\n",
        )
        .unwrap();

        let task_overdue = ulid::Ulid::from(1_u128).to_string();
        let task_today = ulid::Ulid::from(2_u128).to_string();
        let task_proposed = ulid::Ulid::from(3_u128).to_string();
        write_task_file(
            &root.join("tasks/tessera.yaml"),
            &TaskFile {
                schema: 1,
                tasks: vec![
                    Task {
                        id: task_overdue.clone(),
                        file: String::new(),
                        title: "Overdue task".into(),
                        status: TaskStatus::Todo,
                        proposal: ProposalState::Active,
                        scheduled: Some("2026-12-10".into()),
                        scheduled_time: None,
                        deadline: None,
                        deadline_time: None,
                        warning_days: None,
                        repeat: None,
                        priority: Some(Priority::High),
                        project: Some("projects/tessera".into()),
                        refs: vec![],
                        tags: vec![],
                        notes: None,
                        completed_on: None,
                        created_by: None,
                        created_at: None,
                    },
                    Task {
                        id: task_today.clone(),
                        file: String::new(),
                        title: "Today task".into(),
                        status: TaskStatus::Doing,
                        proposal: ProposalState::Active,
                        scheduled: Some("2026-12-12".into()),
                        scheduled_time: Some("14:00".into()),
                        deadline: None,
                        deadline_time: None,
                        warning_days: None,
                        repeat: None,
                        priority: None,
                        project: Some("projects/tessera".into()),
                        refs: vec![],
                        tags: vec![],
                        notes: None,
                        completed_on: None,
                        created_by: None,
                        created_at: None,
                    },
                    Task {
                        id: task_proposed.clone(),
                        file: String::new(),
                        title: "Dream proposal".into(),
                        status: TaskStatus::Todo,
                        proposal: ProposalState::Draft,
                        scheduled: Some("2026-12-12".into()),
                        scheduled_time: None,
                        deadline: None,
                        deadline_time: None,
                        warning_days: None,
                        repeat: None,
                        priority: None,
                        project: Some("projects/tessera".into()),
                        refs: vec![],
                        tags: vec![],
                        notes: None,
                        completed_on: None,
                        created_by: Some("dream/gpt".into()),
                        created_at: None,
                    },
                ],
            },
        )
        .unwrap();

        let card_id = ulid::Ulid::from(50_u128).to_string();
        write_card_file(
            &root.join("cards/classics.yaml"),
            &CardFile {
                schema: 1,
                deck: Some("Classics".into()),
                tags: vec!["history".into()],
                cards: vec![Card {
                    id: card_id.clone(),
                    file: String::new(),
                    deck: String::new(),
                    body: CardBody::Basic {
                        front: "anacyclosis".into(),
                        back: "cycle of constitutions".into(),
                        bidirectional: true,
                    },
                    hint: None,
                    notes: None,
                    source: Some("sources/histories".into()),
                    locator: Some("6.9".into()),
                    tags: vec![],
                    proposal: ProposalState::Active,
                    suspended: false,
                    created_by: None,
                    created_at: Some("2026-12-10T00:00:00Z".into()),
                }],
            },
        )
        .unwrap();

        let now_ms = parse_okf_timestamp_ms("2026-12-12T12:00:00Z").unwrap();
        let grade_ms = parse_okf_timestamp_ms("2026-12-10T09:00:00Z").unwrap();
        events::append_event(
            root,
            &EventEnvelope {
                id: ulid::Ulid::from(90_u128).to_string(),
                at_ms: grade_ms,
                host: "amarna".into(),
                actor: "human:admin".into(),
                kind: EventKind::ReviewGrade {
                    card_id: card_id.clone(),
                    unit_key: "fwd".into(),
                    grade: Grade::Good,
                    shown_hash: "old-hash".into(),
                    scheduler: "fsrs-6".into(),
                },
            },
        )
        .unwrap();
        events::append_event(
            root,
            &EventEnvelope {
                id: ulid::Ulid::from(91_u128).to_string(),
                at_ms: now_ms - 60_000,
                host: "amarna".into(),
                actor: "human:admin".into(),
                kind: EventKind::WorkStart {
                    session_id: ulid::Ulid::from(91_u128).to_string(),
                    task_id: task_today.clone(),
                    note: Some("Working on Slice 1".into()),
                },
            },
        )
        .unwrap();

        let cfg = AppConfig::from_paths(root.to_path_buf(), root.join("cache")).unwrap();
        let mut db = IndexDb::open_in_memory().unwrap();
        let stats = db.rebuild_from_disk(&cfg, "default", now_ms).unwrap();
        assert_eq!(stats.entries, 2);
        assert_eq!(stats.sources, 1);
        assert_eq!(stats.tasks, 3);
        assert_eq!(stats.card_units, 2);

        let counts = db.summary_counts("2026-12-12", now_ms).unwrap();
        assert_eq!(counts.tasks_overdue, 1);
        assert_eq!(counts.tasks_today, 1);
        assert_eq!(counts.tasks_proposed, 1);
        assert_eq!(counts.cards_due_review, 1); // fwd graded Good 2 days ago (+2d) -> due now
        assert_eq!(counts.cards_due_new, 1); // rev never reviewed
        assert_eq!(counts.wiki_drafts, 1);
        assert_eq!(counts.stale_entries, 1);
        assert!(counts.active_work.is_some());
        assert_eq!(
            counts.active_work.as_ref().unwrap().task_title.as_deref(),
            Some("Today task")
        );

        let detail = db.show_entry("sources/histories").unwrap().unwrap();
        assert_eq!(detail.backlinks.len(), 1);
        assert_eq!(detail.backlinks[0].id, "projects/tessera");
        assert_eq!(detail.linked_cards, 1);

        let proj = db.show_entry("projects/tessera").unwrap().unwrap();
        assert_eq!(proj.open_tasks.len(), 2); // proposed task excluded!

        let units = db
            .list_card_units(now_ms, None, true, false, false)
            .unwrap();
        assert_eq!(units.len(), 1);
        assert!(units[0].wording_changed); // old-hash != current content_hash
    }
}
