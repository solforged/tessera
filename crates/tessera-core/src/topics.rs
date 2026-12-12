//! Which workshop-wide data a commit changed, so a window refetches a list
//! only when that list can differ. A session records the commit's net row
//! changes natively; on `wasm32`, where SQLite sessions are unavailable,
//! `fallback` derives the same net topic set from snapshots of touched rows
//! and the batch's operations, so plain typing names no topic anywhere.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::Result;
use Topic::*;

#[cfg(any(all(target_arch = "wasm32", target_os = "unknown"), test))]
mod fallback;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod watch;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) use fallback::watch;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) use watch::watch;

/// Workshop-wide data that a change can alter. A client keys each list it
/// fetches on the topics that list reads.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ts_rs::TS,
)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Field definitions, their entry counts and the types that use them.
    Fields,
    /// Types: members, field templates, card templates and presentation.
    Types,
    /// Pages and journals: titles, aliases, kinds, archiving and deletion.
    Pages,
    /// Positions, questions, criteria, assessments and relations.
    Inquiry,
    /// Tasks, their occurrences, work sessions and projects.
    Tasks,
    /// Cards, decks, card templates and reviews.
    Cards,
    /// Sources, snapshots, citations, metadata and library views.
    Library,
    /// Note states and revisits.
    Revisits,
    /// Saved views.
    Views,
    /// Sync state: a hub or replica has a change to send or serve.
    Sync,
}

/// The data topics: all but `Sync`, which follows the workshop's role.
pub(super) const DATA: &[Topic] = &[
    Fields, Types, Pages, Inquiry, Tasks, Cards, Library, Revisits, Views,
];

/// Tables whose net row changes alter a topic, beside `blocks`, which is
/// classified per row.
pub(super) const TABLES: &[(&str, &[Topic])] = &[
    ("links", &[Fields, Tasks]),
    ("memberships", &[Types, Pages, Library, Tasks]),
    ("deletion_events", &[Pages]),
    ("provisional_pages", &[Pages]),
    ("fields", &[Fields, Types]),
    ("field_targets", &[Fields, Types]),
    ("type_fields", &[Fields, Types]),
    ("type_presentation", &[Types, Pages]),
    ("subject_criteria", &[Inquiry]),
    ("field_values", &[Pages, Library]),
    ("views", &[Views]),
    ("tasks", &[Tasks, Fields]),
    ("projects", &[Tasks, Fields, Pages]),
    ("task_occurrences", &[Tasks]),
    ("work_sessions", &[Tasks]),
    ("task_views", &[Tasks]),
    ("positions", &[Inquiry]),
    ("relations", &[Inquiry]),
    ("questions", &[Inquiry, Pages]),
    ("assessments", &[Inquiry]),
    ("card_units", &[Cards]),
    ("card_templates", &[Cards, Types]),
    ("decks", &[Cards]),
    ("review_sessions", &[Cards]),
    ("review_events", &[Cards]),
    ("review_undos", &[Cards]),
    ("note_states", &[Revisits, Pages]),
    ("revisit_events", &[Revisits]),
    ("sources", &[Library, Pages]),
    ("source_snapshots", &[Library]),
    ("citations", &[Library]),
    ("library_views", &[Library]),
    ("id_aliases", &[Pages]),
    ("spreads", &[Pages]),
    ("sync_conflicts", &[Sync]),
];

/// What a page's title, kind, move or deletion can alter: every list that
/// names pages.
pub(super) const ROOT: &[Topic] = &[Fields, Types, Pages, Inquiry, Tasks, Library, Revisits];

/// One changed `blocks` row.
pub(super) struct BlockChange {
    /// The parent a changed or deleted row had before the commit, when it
    /// differs from its parent now.
    pub(super) previous_parent: Option<String>,
    /// Whether the row's text held words before and after the commit; `None`
    /// where the commit left the text alone.
    pub(super) words: Option<(bool, bool)>,
    pub(super) id: String,
    pub(super) root: Option<bool>,
    pub(super) page_id: Option<String>,
    pub(super) whole: bool,
    pub(super) text: bool,
    pub(super) archived: bool,
    pub(super) deleted: bool,
    pub(super) moved: bool,
}

pub(super) fn classify(
    conn: &Connection,
    blocks: &[BlockChange],
    topics: &mut BTreeSet<Topic>,
) -> Result<()> {
    let fields_page: Option<String> = conn
        .query_row(
            "SELECT id FROM blocks
             WHERE parent_id IS NULL AND kind = 'page' AND title_key = 'fields'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let mut place =
        conn.prepare_cached("SELECT parent_id IS NULL, page_id FROM blocks WHERE id = ?1")?;
    let mut roles = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE block_id = ?1)
                    OR EXISTS(SELECT 1 FROM projects WHERE block_id = ?1),
                EXISTS(SELECT 1 FROM positions WHERE block_id = ?1)
                    OR EXISTS(SELECT 1 FROM questions WHERE block_id = ?1),
                EXISTS(SELECT 1 FROM citations WHERE block_id = ?1),
                EXISTS(SELECT 1 FROM links l JOIN blocks d ON d.id = l.target_id
                       WHERE l.source_id = ?1 AND d.page_id = ?2),
                EXISTS(SELECT 1 FROM field_values WHERE value_id = ?1)",
    )?;
    for block in blocks {
        // Archiving hides a whole subtree without touching its other rows.
        if block.archived {
            topics.extend(DATA.iter().copied());
            continue;
        }
        if counts_toward_highlight(conn, block)? {
            topics.insert(Library);
        }
        let (root, page_id) = match (block.root, &block.page_id) {
            (Some(root), Some(page)) => (root, Some(page.clone())),
            _ => place
                .query_row([&block.id], |row| Ok((row.get::<_, bool>(0)?, row.get(1)?)))
                .optional()?
                .unwrap_or((block.root.unwrap_or(true), block.page_id.clone())),
        };
        let structural = block.whole || block.deleted || block.moved;
        if !(structural || block.text) {
            continue;
        }
        if root {
            topics.extend(ROOT.iter().copied());
            continue;
        }
        // The note index counts the field definitions.
        if fields_page.is_some() && page_id == fields_page {
            topics.extend([Fields, Types, Pages]);
            continue;
        }
        let (task, inquiry, citation, entry, value): (bool, bool, bool, bool, bool) = roles
            .query_row(params![block.id, fields_page], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })?;
        if task {
            topics.insert(Tasks);
        }
        if inquiry {
            topics.insert(Inquiry);
        }
        if citation {
            topics.insert(Library);
        }
        // A value's text is metadata, an alias or a required field's content;
        // its `field_values` row names only the block, so it does not change.
        if value {
            topics.extend([Library, Types, Pages]);
        }
        // An entry counts toward its field while it and its owner are live.
        if (task || entry) && structural {
            topics.insert(Fields);
        }
    }
    Ok(())
}

/// Whether text holds words: not blank by the library's own trim.
pub(super) fn has_words(text: &str) -> bool {
    !text.chars().all(|c| c == ' ' || ('\t'..='\r').contains(&c))
}

/// A highlight is processed once a child holds words, so a child that gains
/// or loses them, appears, goes or moves is a library change although the
/// child is an ordinary row. A blank row, or typing that leaves a row with or
/// without words, reads nothing.
fn counts_toward_highlight(conn: &Connection, block: &BlockChange) -> Result<bool> {
    let structural = block.whole || block.deleted || block.moved;
    let candidate = match block.words {
        Some((before, after)) if structural => before || after,
        Some((before, after)) => before != after,
        None => structural,
    };
    if !candidate {
        return Ok(false);
    }
    let (cited, words): (bool, bool) = conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM citations WHERE active = 1 AND block_id IN
                        (?2, (SELECT parent_id FROM blocks WHERE id = ?1))),
                    COALESCE((SELECT TRIM(text, char(9) || char(10) || char(11) || char(12) || char(13) || ' ') <> ''
                              FROM blocks WHERE id = ?1), 0)",
        )?
        .query_row(params![block.id, block.previous_parent], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    Ok(cited && (block.words.is_some() || words))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Actor, Batch, Operation, Workshop};

    /// Applied tables that never invalidate a workshop-wide topic list because
    /// every commit touches them (`changes`, `change_revisions`) or their state
    /// travels inline on `Committed` (`settings`, `quotes`, `images`, `occlusions`).
    const NEUTRAL_APPLIED: &[&str] = &[
        "changes",
        "change_revisions",
        "settings",
        "quotes",
        "images",
        "occlusions",
    ];

    #[test]
    fn every_applied_table_declares_its_topic_or_neutrality() {
        for table in crate::replication::applied_tables() {
            let covered = table == "blocks"
                || TABLES.iter().any(|(name, _)| *name == table)
                || NEUTRAL_APPLIED.contains(&table);
            assert!(
                covered,
                "Applied table `{table}` must be classified in topics::TABLES or NEUTRAL_APPLIED"
            );
        }
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    #[test]
    fn fallback_watch_matches_session_watch_for_typing_and_derived_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut workshop = Workshop::open(dir.path()).unwrap();
        let page = ulid::Ulid::from(1_u128).to_string();
        let line = ulid::Ulid::from(2_u128).to_string();
        let split_right = ulid::Ulid::from(3_u128).to_string();
        let other = ulid::Ulid::from(4_u128).to_string();
        workshop
            .apply(&Batch {
                actor: Actor::Person,
                reason: None,
                idempotency_key: None,
                operations: vec![
                    Operation::CreatePage {
                        id: page.clone(),
                        title: "Notes".into(),
                    },
                    Operation::CreatePage {
                        id: other.clone(),
                        title: "Target".into(),
                    },
                    Operation::Insert {
                        id: line.clone(),
                        parent_id: page.clone(),
                        after: None,
                        text: "initial words".into(),
                        heading: None,
                    },
                ],
            })
            .unwrap();

        let cases = vec![
            // Plain typing on an ordinary block emits zero topics.
            vec![Operation::EditText {
                id: line.clone(),
                base_revision: 1,
                text: "updated plain words".into(),
            }],
            // Splitting plain words emits zero topics.
            vec![Operation::Split {
                id: line.clone(),
                base_revision: 2,
                new_id: split_right.clone(),
                left: "updated ".into(),
                right: "plain words".into(),
            }],
            // Adding a reference link alters `links` -> `[Fields, Tasks]`.
            vec![Operation::EditText {
                id: line.clone(),
                base_revision: 3,
                text: format!("see [[{other}]]"),
            }],
            // Adding card syntax alters `card_units` -> `[Cards]`.
            vec![Operation::EditText {
                id: split_right,
                base_revision: 1,
                text: "front >> back".into(),
            }],
            // Adding a tag creates a provisional type page and membership.
            vec![Operation::EditText {
                id: line,
                base_revision: 4,
                text: format!("see [[{other}]] #Topic"),
            }],
            // Renaming a page root touches `ROOT`.
            vec![Operation::EditText {
                id: page,
                base_revision: 1,
                text: "Renamed Notes".into(),
            }],
        ];

        for (index, operations) in cases.into_iter().enumerate() {
            let batch = Batch {
                actor: Actor::Person,
                reason: None,
                idempotency_key: None,
                operations,
            };
            let fallback = fallback::watch(&workshop.conn, &batch).unwrap();
            let committed = workshop.apply(&batch).unwrap();
            let fallback_topics = fallback.finish(&workshop.conn, false).unwrap();
            assert_eq!(
                Some(&fallback_topics),
                committed.topics.as_ref(),
                "case {index} mismatch"
            );
            if index < 2 {
                assert!(
                    fallback_topics.is_empty(),
                    "plain typing/split case {index} must emit empty topics"
                );
            }
        }
    }

    /// A highlight over a one-passage source, with its page.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    fn highlight(workshop: &mut Workshop, quote: &str, page: &str) {
        use crate::library::*;
        let document = ExtractedDocument {
            format: SourceFormat::Epub,
            media_type: "application/epub+zip".into(),
            metadata: ExtractedMetadata {
                title: Some("Evidence".into()),
                ..Default::default()
            },
            toc: vec![],
            passages: vec![ExtractedPassage {
                kind: PassageKind::Paragraph,
                level: None,
                text: "First evidence".into(),
                locator: "chapter#first".into(),
                anchor: Some("first".into()),
                resource: None,
                marks: vec![],
            }],
            resources: vec![],
        };
        let hash = workshop.put_object(b"topics").unwrap();
        let snapshot = workshop.stage_snapshot(&document, &hash, &[]).unwrap().id;
        let plan = workshop
            .plan_ingest(&snapshot, None, Some("evidence.epub"))
            .unwrap();
        let source = plan.source_id.clone();
        workshop
            .apply(&Batch {
                actor: Actor::Person,
                reason: None,
                idempotency_key: None,
                operations: plan.operations,
            })
            .unwrap();
        let passage = workshop.passages(&snapshot, 0, 10).unwrap().passages[0]
            .id
            .clone();
        let point = |offset| PassagePoint {
            passage_id: passage.clone(),
            offset,
        };
        workshop
            .apply(&Batch {
                actor: Actor::Person,
                reason: None,
                idempotency_key: None,
                operations: vec![
                    Operation::CreatePage {
                        id: page.into(),
                        title: "Elsewhere".into(),
                    },
                    Operation::Insert {
                        id: quote.into(),
                        parent_id: source,
                        after: None,
                        text: "quote".into(),
                        heading: None,
                    },
                ],
            })
            .unwrap();
        workshop
            .apply(&Batch {
                actor: Actor::Person,
                reason: None,
                idempotency_key: None,
                operations: vec![Operation::Cite {
                    id: quote.into(),
                    base_revision: workshop.block(quote).unwrap().revision,
                    citation_id: ulid::Ulid::from(99_u128).to_string(),
                    snapshot_id: snapshot,
                    color: None,
                    start: point(0),
                    end: point(5),
                }],
            })
            .unwrap();
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    #[test]
    fn fallback_watch_matches_session_watch_for_notes_under_a_highlight() {
        let dir = tempfile::tempdir().unwrap();
        let mut workshop = Workshop::open(dir.path()).unwrap();
        let quote = ulid::Ulid::from(1_u128).to_string();
        let page = ulid::Ulid::from(2_u128).to_string();
        let note = ulid::Ulid::from(3_u128).to_string();
        let plain = ulid::Ulid::from(4_u128).to_string();
        highlight(&mut workshop, &quote, &page);
        let revision = |workshop: &Workshop, id: &str| workshop.block(id).unwrap().revision;
        let check =
            |workshop: &mut Workshop, label: &str, operations: Vec<Operation>, library: bool| {
                let batch = Batch {
                    actor: Actor::Person,
                    reason: None,
                    idempotency_key: None,
                    operations,
                };
                let fallback = fallback::watch(&workshop.conn, &batch).unwrap();
                let committed = workshop.apply(&batch).unwrap();
                let fallback_topics = fallback.finish(&workshop.conn, false).unwrap();
                assert_eq!(
                    Some(&fallback_topics),
                    committed.topics.as_ref(),
                    "{label}: fallback and session topics differ"
                );
                assert_eq!(
                    fallback_topics.contains(&Topic::Library),
                    library,
                    "{label}: {fallback_topics:?}"
                );
                committed
            };
        let insert = |id: &str, parent: &str, text: &str| Operation::Insert {
            id: id.into(),
            parent_id: parent.into(),
            after: None,
            text: text.into(),
            heading: None,
        };
        let text = |workshop: &Workshop, id: &str, text: &str| Operation::EditText {
            id: id.into(),
            base_revision: revision(workshop, id),
            text: text.into(),
        };
        check(
            &mut workshop,
            "blank note",
            vec![insert(&note, &quote, "")],
            false,
        );
        check(
            &mut workshop,
            "blank row elsewhere",
            vec![insert(&plain, &page, "")],
            false,
        );
        let edit = text(&workshop, &plain, "plain words");
        check(&mut workshop, "words elsewhere", vec![edit], false);
        let edit = text(&workshop, &note, "first words");
        check(&mut workshop, "first words", vec![edit], true);
        let edit = text(&workshop, &note, "first words and more");
        check(&mut workshop, "more words", vec![edit], false);
        let edit = text(&workshop, &note, " ");
        check(&mut workshop, "words cleared", vec![edit], true);
        let edit = text(&workshop, &note, "again");
        check(&mut workshop, "words again", vec![edit], true);
        let away = Operation::Move {
            id: note.clone(),
            base_revision: revision(&workshop, &note),
            parent_id: page.clone(),
            after: None,
        };
        check(&mut workshop, "moved away", vec![away], true);
        let back = Operation::Move {
            id: note.clone(),
            base_revision: revision(&workshop, &note),
            parent_id: quote.clone(),
            after: None,
        };
        check(&mut workshop, "moved back", vec![back], true);
        let delete = Operation::Delete {
            id: note.clone(),
            base_revision: revision(&workshop, &note),
        };
        let deleted = check(&mut workshop, "deleted", vec![delete], true);
        let restore = Operation::Restore {
            id: note.clone(),
            deletion_id: deleted.deletions[0].clone(),
            revision: deleted
                .revisions
                .iter()
                .find(|r| r.id == note)
                .unwrap()
                .revision,
        };
        check(&mut workshop, "restored", vec![restore], true);
    }
}
