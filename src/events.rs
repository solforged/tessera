//! Per-host append-only JSONL operational event logs (`.tessera/events/<host>.jsonl`)
//! and deterministic replay into FSRS schedules, work sessions, and task occurrences.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{Result, TesseraError};
use crate::fsrs::{self, SchedulingState};
use crate::model::{EventEnvelope, EventKind, TaskOccurrence, WorkSession};

pub fn events_dir(area_root: &Path) -> PathBuf {
    area_root.join(".tessera").join("events")
}

pub fn host_log_path(area_root: &Path, host: &str) -> PathBuf {
    events_dir(area_root).join(format!("{host}.jsonl"))
}

/// Appends one serialized event line atomically to `.tessera/events/<host>.jsonl`.
pub fn append_event(area_root: &Path, event: &EventEnvelope) -> Result<PathBuf> {
    let dir = events_dir(area_root);
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.jsonl", event.host));
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(line.as_bytes())?;
    file.flush()?;
    Ok(path)
}

/// Loads all `.tessera/events/*.jsonl` files in an area, sorted deterministically by
/// `(at_ms, host, id)`.
pub fn load_all_events(area_root: &Path) -> Result<Vec<EventEnvelope>> {
    let dir = events_dir(area_root);
    let entries = match fs::read_dir(&dir) {
        Ok(iter) => iter.collect::<std::io::Result<Vec<_>>>()?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(TesseraError::Io(err)),
    };

    let mut files = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        if let Some(s) = name.to_str()
            && s.ends_with(".jsonl")
            && entry.file_type()?.is_file()
        {
            files.push(entry.path());
        }
    }
    files.sort();

    let mut events = Vec::new();
    for path in files {
        let raw = fs::read_to_string(&path)?;
        for (line_no, line) in raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let ev: EventEnvelope = serde_json::from_str(trimmed).map_err(|err| {
                TesseraError::Validation(format!(
                    "{}:{}: invalid event JSON: {err}",
                    path.display(),
                    line_no + 1
                ))
            })?;
            events.push(ev);
        }
    }

    events.sort_by(|a, b| {
        a.at_ms
            .cmp(&b.at_ms)
            .then_with(|| a.host.cmp(&b.host))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(events)
}

#[derive(Debug, Clone)]
pub struct ReplayedUnit {
    pub schedule: SchedulingState,
    pub last_shown_hash: Option<String>,
    pub effective_review_count: usize,
}

/// Deterministically replays FSRS state for every `(card_id, unit_key)` from ordered events.
/// Undone grades/resets are excluded before replay.
pub fn replay_fsrs(
    initial_created_ms: &HashMap<(String, String), i64>,
    events: &[EventEnvelope],
) -> HashMap<(String, String), ReplayedUnit> {
    let undone: HashSet<&str> = events
        .iter()
        .filter_map(|ev| match &ev.kind {
            EventKind::ReviewUndo { target_event_id } => Some(target_event_id.as_str()),
            _ => None,
        })
        .collect();

    let mut states: HashMap<(String, String), ReplayedUnit> = initial_created_ms
        .iter()
        .map(|(key, &created_ms)| {
            (
                key.clone(),
                ReplayedUnit {
                    schedule: fsrs::new_card(created_ms),
                    last_shown_hash: None,
                    effective_review_count: 0,
                },
            )
        })
        .collect();

    for ev in events {
        if undone.contains(ev.id.as_str()) {
            continue;
        }
        match &ev.kind {
            EventKind::ReviewGrade {
                card_id,
                unit_key,
                grade,
                shown_hash,
                ..
            } => {
                let key = (card_id.clone(), unit_key.clone());
                let entry = states.entry(key).or_insert_with(|| ReplayedUnit {
                    schedule: fsrs::new_card(ev.at_ms),
                    last_shown_hash: None,
                    effective_review_count: 0,
                });
                entry.schedule = fsrs::schedule(&entry.schedule, *grade, ev.at_ms);
                entry.last_shown_hash = Some(shown_hash.clone());
                entry.effective_review_count += 1;
            }
            EventKind::ReviewReset { card_id, unit_key } => {
                let key = (card_id.clone(), unit_key.clone());
                let entry = states.entry(key).or_insert_with(|| ReplayedUnit {
                    schedule: fsrs::new_card(ev.at_ms),
                    last_shown_hash: None,
                    effective_review_count: 0,
                });
                entry.schedule = fsrs::new_card(ev.at_ms);
                entry.last_shown_hash = None;
            }
            _ => {}
        }
    }

    states
}

/// Deterministically replays clocked work sessions from ordered events.
/// If multiple hosts synced concurrent unclosed sessions, the newest `work_start`
/// stays active and earlier open sessions are flagged `conflict_unclosed = true`.
pub fn replay_work_sessions(events: &[EventEnvelope]) -> Vec<WorkSession> {
    let mut sessions: BTreeMap<String, WorkSession> = BTreeMap::new();

    for ev in events {
        match &ev.kind {
            EventKind::WorkStart {
                session_id,
                task_id,
                note,
            } => {
                sessions
                    .entry(session_id.clone())
                    .or_insert_with(|| WorkSession {
                        session_id: session_id.clone(),
                        task_id: task_id.clone(),
                        started_at_ms: ev.at_ms,
                        ended_at_ms: None,
                        note: note.clone(),
                        reversed: false,
                        host: ev.host.clone(),
                        conflict_unclosed: false,
                    });
            }
            EventKind::WorkStop { session_id, note } => {
                if let Some(s) = sessions.get_mut(session_id)
                    && ev.at_ms >= s.started_at_ms
                {
                    s.ended_at_ms = Some(ev.at_ms);
                    if note.is_some() {
                        s.note = note.clone();
                    }
                }
            }
            EventKind::WorkNote { session_id, note } => {
                if let Some(s) = sessions.get_mut(session_id) {
                    s.note = Some(note.clone());
                }
            }
            EventKind::WorkReverse { session_id } => {
                if let Some(s) = sessions.get_mut(session_id) {
                    s.reversed = true;
                }
            }
            _ => {}
        }
    }

    let mut list: Vec<WorkSession> = sessions.into_values().collect();
    list.sort_by(|a, b| {
        a.started_at_ms
            .cmp(&b.started_at_ms)
            .then_with(|| a.session_id.cmp(&b.session_id))
    });

    // At most one open, non-reversed clock may be active; flag earlier synced conflicts.
    let open_indices: Vec<usize> = list
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.reversed && s.ended_at_ms.is_none())
        .map(|(i, _)| i)
        .collect();
    if open_indices.len() > 1 {
        for &idx in &open_indices[..open_indices.len() - 1] {
            list[idx].conflict_unclosed = true;
        }
    }

    list
}

/// Replays task completion occurrences and undo markers from ordered events.
pub fn replay_task_occurrences(events: &[EventEnvelope]) -> Vec<TaskOccurrence> {
    let undone: HashSet<&str> = events
        .iter()
        .filter_map(|ev| match &ev.kind {
            EventKind::TaskCompleteUndo { target_event_id } => Some(target_event_id.as_str()),
            _ => None,
        })
        .collect();

    let mut out = Vec::new();
    for ev in events {
        if let EventKind::TaskComplete {
            task_id,
            completed_on,
            prev_scheduled,
            prev_deadline,
            next_scheduled,
            next_deadline,
        } = &ev.kind
        {
            out.push(TaskOccurrence {
                event_id: ev.id.clone(),
                task_id: task_id.clone(),
                at_ms: ev.at_ms,
                completed_on: completed_on.clone(),
                prev_scheduled: prev_scheduled.clone(),
                prev_deadline: prev_deadline.clone(),
                next_scheduled: next_scheduled.clone(),
                next_deadline: next_deadline.clone(),
                undone: undone.contains(ev.id.as_str()),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsrs::{Grade, MS_PER_DAY};
    use tempfile::TempDir;

    fn make_ev(id: u128, at_ms: i64, host: &str, kind: EventKind) -> EventEnvelope {
        EventEnvelope {
            id: ulid::Ulid::from(id).to_string(),
            at_ms,
            host: host.into(),
            actor: "human:admin".into(),
            kind,
        }
    }

    #[test]
    fn multi_host_events_sort_and_replay_fsrs_with_undo() {
        let tmp = TempDir::new().unwrap();
        let card_id = ulid::Ulid::from(100_u128).to_string();
        let e1 = make_ev(
            1,
            1_000,
            "amarna",
            EventKind::ReviewGrade {
                card_id: card_id.clone(),
                unit_key: "fwd".into(),
                grade: Grade::Good,
                shown_hash: "aaaa".into(),
                scheduler: "fsrs-6".into(),
            },
        );
        let e2 = make_ev(
            2,
            1_000 + 2 * MS_PER_DAY,
            "hyperion",
            EventKind::ReviewGrade {
                card_id: card_id.clone(),
                unit_key: "fwd".into(),
                grade: Grade::Again,
                shown_hash: "aaaa".into(),
                scheduler: "fsrs-6".into(),
            },
        );
        let e3 = make_ev(
            3,
            1_000 + 2 * MS_PER_DAY + 500,
            "hyperion",
            EventKind::ReviewUndo {
                target_event_id: e2.id.clone(),
            },
        );

        append_event(tmp.path(), &e2).unwrap();
        append_event(tmp.path(), &e1).unwrap();
        append_event(tmp.path(), &e3).unwrap();

        let loaded = load_all_events(tmp.path()).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].host, "amarna");

        let mut init = HashMap::new();
        init.insert((card_id.clone(), "fwd".into()), 0);
        let replayed = replay_fsrs(&init, &loaded);
        let unit = &replayed[&(card_id, "fwd".into())];
        assert_eq!(unit.schedule.repetitions, 1);
        assert_eq!(unit.schedule.lapses, 0);
        assert_eq!(unit.schedule.interval_days, 2);
        assert_eq!(unit.last_shown_hash.as_deref(), Some("aaaa"));
    }

    #[test]
    fn replays_work_sessions_and_flags_concurrent_synced_clocks() {
        let task_a = ulid::Ulid::from(10_u128).to_string();
        let task_b = ulid::Ulid::from(11_u128).to_string();
        let s1 = ulid::Ulid::from(20_u128).to_string();
        let s2 = ulid::Ulid::from(21_u128).to_string();

        let events = vec![
            make_ev(
                1,
                1000,
                "amarna",
                EventKind::WorkStart {
                    session_id: s1.clone(),
                    task_id: task_a,
                    note: Some("first".into()),
                },
            ),
            make_ev(
                2,
                2000,
                "hyperion",
                EventKind::WorkStart {
                    session_id: s2.clone(),
                    task_id: task_b,
                    note: None,
                },
            ),
        ];

        let sessions = replay_work_sessions(&events);
        assert_eq!(sessions.len(), 2);
        assert!(sessions[0].conflict_unclosed);
        assert!(!sessions[1].conflict_unclosed);
    }
}
