//! Deterministic YAML collection reader/writer for `tasks/*.yaml` and `cards/*.yaml`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, TesseraError, validation};
use crate::model::{Card, Task};

pub const YAML_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskFile {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardFile {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub cards: Vec<Card>,
}

fn default_schema() -> u32 {
    YAML_SCHEMA_VERSION
}

/// Scans `tasks/*.yaml` (and `*.yml`) inside an area root, validating all tasks
/// and checking for duplicate ULIDs across files.
pub fn load_all_tasks(area_root: &Path) -> Result<Vec<Task>> {
    let dir = area_root.join("tasks");
    let files = sorted_yaml_files(&dir)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for abs in files {
        let rel = rel_path_from(area_root, &abs);
        let parsed = read_task_file(&abs)?;
        for mut task in parsed.tasks {
            task.file = rel.clone();
            task.validate()?;
            if !seen.insert(task.id.clone()) {
                return Err(validation(format!(
                    "duplicate task id \"{}\" in {}",
                    task.id, rel
                )));
            }
            out.push(task);
        }
    }
    Ok(out)
}

/// Scans `cards/*.yaml` (and `*.yml`) inside an area root, validating all cards,
/// merging file-level deck names and inherited tags, and checking for duplicate IDs.
pub fn load_all_cards(area_root: &Path) -> Result<Vec<Card>> {
    let dir = area_root.join("cards");
    let files = sorted_yaml_files(&dir)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for abs in files {
        let rel = rel_path_from(area_root, &abs);
        let stem = abs
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("cards")
            .to_owned();
        let parsed = read_card_file(&abs)?;
        let deck = parsed
            .deck
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&stem)
            .to_owned();

        for mut card in parsed.cards {
            card.file = rel.clone();
            card.deck = deck.clone();
            merge_tags(&mut card.tags, &parsed.tags);
            card.validate_and_derive()?;
            if !seen.insert(card.id.clone()) {
                return Err(validation(format!(
                    "duplicate card id \"{}\" in {}",
                    card.id, rel
                )));
            }
            out.push(card);
        }
    }
    Ok(out)
}

pub fn read_task_file(path: &Path) -> Result<TaskFile> {
    let raw = fs::read_to_string(path)?;
    if raw.trim().is_empty() {
        return Ok(TaskFile {
            schema: YAML_SCHEMA_VERSION,
            tasks: Vec::new(),
        });
    }
    serde_yaml_ng::from_str(&raw).map_err(|err| TesseraError::Yaml {
        path: path.to_path_buf(),
        message: err.to_string(),
    })
}

pub fn write_task_file(path: &Path, file: &TaskFile) -> Result<()> {
    for task in &file.tasks {
        task.validate()?;
    }
    let yaml = serde_yaml_ng::to_string(file).map_err(|err| TesseraError::Yaml {
        path: path.to_path_buf(),
        message: err.to_string(),
    })?;
    atomic_write(path, yaml.as_bytes())
}

pub fn read_card_file(path: &Path) -> Result<CardFile> {
    let raw = fs::read_to_string(path)?;
    if raw.trim().is_empty() {
        return Ok(CardFile {
            schema: YAML_SCHEMA_VERSION,
            deck: None,
            tags: Vec::new(),
            cards: Vec::new(),
        });
    }
    serde_yaml_ng::from_str(&raw).map_err(|err| TesseraError::Yaml {
        path: path.to_path_buf(),
        message: err.to_string(),
    })
}

pub fn write_card_file(path: &Path, file: &CardFile) -> Result<()> {
    for card in &file.cards {
        card.validate_and_derive()?;
    }
    let yaml = serde_yaml_ng::to_string(file).map_err(|err| TesseraError::Yaml {
        path: path.to_path_buf(),
        message: err.to_string(),
    })?;
    atomic_write(path, yaml.as_bytes())
}

fn sorted_yaml_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Ok(iter) => iter.collect::<std::io::Result<Vec<_>>>()?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(TesseraError::Io(err)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if s.starts_with('.') {
            continue;
        }
        if entry.file_type()?.is_file() && (s.ends_with(".yaml") || s.ends_with(".yml")) {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

fn rel_path_from(root: &Path, abs: &Path) -> String {
    abs.strip_prefix(root)
        .unwrap_or(abs)
        .to_string_lossy()
        .replace('\\', "/")
}

fn merge_tags(card_tags: &mut Vec<String>, inherited: &[String]) {
    let mut existing: HashSet<String> = card_tags.iter().cloned().collect();
    for tag in inherited {
        if existing.insert(tag.clone()) {
            card_tags.push(tag.clone());
        }
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("yaml.tmp.{}", std::process::id()));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::{RepeatMode, RepeatUnit, Repeater};
    use crate::model::{CardBody, Priority, ProposalState, TaskStatus};
    use tempfile::TempDir;

    #[test]
    fn round_trips_tasks_and_cards_and_inherits_deck_tags() {
        let tmp = TempDir::new().unwrap();
        let task_id = ulid::Ulid::from(10_u128).to_string();
        let card_id = ulid::Ulid::from(20_u128).to_string();

        let tf = TaskFile {
            schema: 1,
            tasks: vec![Task {
                id: task_id.clone(),
                file: String::new(),
                title: "Port date parser".into(),
                status: TaskStatus::Todo,
                proposal: ProposalState::Active,
                scheduled: Some("2026-12-14".into()),
                scheduled_time: Some("09:30".into()),
                deadline: Some("2026-12-18".into()),
                deadline_time: None,
                warning_days: Some(2),
                repeat: Some(Repeater {
                    every: 1,
                    unit: RepeatUnit::Week,
                    mode: RepeatMode::CatchUp,
                }),
                priority: Some(Priority::High),
                project: Some("projects/tessera".into()),
                refs: vec![],
                tags: vec!["rust".into()],
                notes: None,
                completed_on: None,
                created_by: Some("human:admin".into()),
                created_at: Some("2026-12-12T23:50:00Z".into()),
            }],
        };
        write_task_file(&tmp.path().join("tasks/tessera.yaml"), &tf).unwrap();

        let cf = CardFile {
            schema: 1,
            deck: Some("Greek — Plato".into()),
            tags: vec!["greek".into(), "plato".into()],
            cards: vec![Card {
                id: card_id.clone(),
                file: String::new(),
                deck: String::new(),
                body: CardBody::Basic {
                    front: "ἀρετή".into(),
                    back: "excellence, virtue".into(),
                    bidirectional: true,
                },
                hint: Some("1st declension".into()),
                notes: None,
                source: Some("sources/plato-meno".into()),
                locator: Some("71e".into()),
                tags: vec!["vocab".into()],
                proposal: ProposalState::Active,
                suspended: false,
                created_by: Some("human:admin".into()),
                created_at: Some("2026-12-12T23:55:00Z".into()),
            }],
        };
        write_card_file(&tmp.path().join("cards/greek-plato.yaml"), &cf).unwrap();

        let tasks = load_all_tasks(tmp.path()).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, task_id);
        assert_eq!(tasks[0].file, "tasks/tessera.yaml");

        let cards = load_all_cards(tmp.path()).unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].deck, "Greek — Plato");
        assert!(cards[0].tags.contains(&"greek".into()));
        assert!(cards[0].tags.contains(&"vocab".into()));
        let units = cards[0].validate_and_derive().unwrap();
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].unit_key, "fwd");
        assert_eq!(units[1].unit_key, "rev");
    }
}
