mod common;
#[path = "common/tag_identity.rs"]
mod tag_identity;

use tessera_core::{Actor, Batch, BlockKind, Committed, Operation, Revision, Workshop};

fn id(value: u128) -> String {
    ulid::Ulid::from(value).to_string()
}
fn apply(nb: &mut Workshop, operations: Vec<Operation>) -> Committed {
    nb.apply(&Batch {
        actor: Actor::Person,
        reason: Some("type regression".into()),
        idempotency_key: None,
        operations,
    })
    .unwrap()
}
fn page(value: u128, title: &str) -> Operation {
    Operation::CreatePage {
        id: id(value),
        title: title.into(),
    }
}
fn insert(value: u128, parent: u128, text: &str) -> Operation {
    Operation::Insert {
        id: id(value),
        parent_id: id(parent),
        after: None,
        text: text.into(),
        heading: None,
    }
}
fn edit(value: u128, revision: i64, text: &str) -> Operation {
    Operation::EditText {
        id: id(value),
        base_revision: revision,
        text: text.into(),
    }
}
fn delete(value: u128, revision: i64) -> Operation {
    Operation::Delete {
        id: id(value),
        base_revision: revision,
    }
}
fn restore(value: u128, revision: i64, deletion: &str) -> Operation {
    Operation::Restore {
        id: id(value),
        revision,
        deletion_id: deletion.into(),
    }
}

fn tag(value: u128, alias: &str) -> String {
    format!("#[[{}|{alias}]]", id(value))
}

#[test]
fn tags_resolve_case_insensitively_create_pages_and_preserve_token_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    let committed = apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "BÖÖK"),
            insert(
                10,
                1,
                "# heading word#inside _#inside café#inside #böök #BÖÖK #[[a b]] #中文_2/x-y # #[] #[[]]",
            ),
        ],
    );
    assert!(nb.page_by_title("heading").unwrap().is_none());
    assert!(nb.page_by_title("inside").unwrap().is_none());
    assert_eq!(nb.page_by_title("böök").unwrap().unwrap().id, id(2));
    let multi = nb.page_by_title("A B").unwrap().unwrap();
    let unicode = nb.page_by_title("中文_2/X-Y").unwrap().unwrap();
    for target in [&multi, &unicode] {
        assert_eq!(target.kind, BlockKind::Page);
        assert_eq!(target.parent_id, None);
        assert_eq!(target.page_id, target.id);
        assert!(committed.revisions.contains(&Revision {
            id: target.id.clone(),
            revision: 1
        }));
    }
    assert_eq!(nb.roots().unwrap().len(), 5);
    let members = nb.members(&id(2), 10).unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].block.id, id(10));
    assert_eq!(members[0].page.id, id(1));
    assert!(nb.members(&id(2), 0).unwrap().is_empty());
    assert_eq!(nb.members(&multi.id, 1).unwrap()[0].block.id, id(10));
    let targets = nb.page(&id(1)).unwrap().targets;
    assert_eq!(targets.len(), 3);
    assert!(targets.iter().any(|target| target.id == multi.id));
}

#[test]
fn unicode_bare_tags_keep_marks_and_identity_through_rename() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            insert(10, 1, "#हिन्दी #cafe\u{301} #中文_2/x-y e\u{301}#inside"),
        ],
    );
    let hindi = nb.page_by_title("हिन्दी").unwrap().unwrap();
    assert_eq!(nb.members(&hindi.id, 10).unwrap()[0].block.id, id(10));
    let targets = nb.page(&id(1)).unwrap().targets;
    assert_eq!(targets.len(), 3);
    assert!(nb.page_by_title("inside").unwrap().is_none());
    let before = nb.block(&id(10)).unwrap();
    apply(
        &mut nb,
        vec![Operation::EditText {
            id: hindi.id,
            base_revision: 1,
            text: "हिन्दी_2".into(),
        }],
    );
    assert_eq!(nb.block(&id(10)).unwrap().text, before.text);
}

#[test]
fn inline_code_never_creates_type_pages_and_removes_a_previously_active_tag() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            insert(10, 1, "`#CodeOnly`"),
            insert(11, 1, "#Active"),
        ],
    );
    assert!(nb.page_by_title("CodeOnly").unwrap().is_none());
    assert!(
        nb.page(&id(1))
            .unwrap()
            .targets
            .iter()
            .all(|target| target.text != "CodeOnly")
    );
    let active = nb.page_by_title("Active").unwrap().unwrap();
    assert_eq!(nb.members(&active.id, 10).unwrap().len(), 1);
    apply(&mut nb, vec![edit(11, 1, "`#Active`")]);
    assert!(nb.members(&active.id, 10).unwrap().is_empty());
}

#[test]
fn explicit_type_page_later_in_batch_wins_and_failed_batches_leave_no_generated_pages() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    let committed = apply(
        &mut nb,
        vec![page(1, "Notes"), insert(10, 1, "#book"), page(2, "Book")],
    );
    assert_eq!(committed.revisions.len(), 3);
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.id, id(10));
    let failed = nb.apply(&Batch {
        actor: Actor::Person,
        reason: None,
        idempotency_key: None,
        operations: vec![edit(10, 1, "#new-type"), edit(10, 1, "stale")],
    });
    assert!(failed.is_err());
    assert!(nb.page_by_title("new-type").unwrap().is_none());
    assert_eq!(
        nb.members(&id(2), 10).unwrap()[0].block.text,
        tag(2, "book")
    );
}

#[test]
fn memberships_follow_edits_subtree_deletion_and_same_id_restore() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Codex"),
            page(3, "Film"),
            insert(10, 1, "#codex"),
            insert(11, 10, "#codex"),
        ],
    );
    apply(&mut nb, vec![edit(10, 1, "#film")]);
    assert_eq!(
        nb.members(&id(2), 10)
            .unwrap()
            .iter()
            .map(|hit| hit.block.id.clone())
            .collect::<Vec<_>>(),
        vec![id(11)]
    );
    assert_eq!(nb.members(&id(3), 10).unwrap()[0].block.id, id(10));
    let deleted = apply(&mut nb, vec![delete(10, 2)]);
    assert!(nb.members(&id(2), 10).unwrap().is_empty());
    assert!(nb.members(&id(3), 10).unwrap().is_empty());
    apply(&mut nb, vec![restore(10, 3, &deleted.deletions[0])]);
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.id, id(11));
    assert_eq!(nb.members(&id(3), 10).unwrap()[0].block.id, id(10));
    let deleted = apply(&mut nb, vec![delete(2, 1)]);
    assert!(nb.page_by_title("codex").unwrap().is_none());
    assert!(nb.members(&id(2), 10).unwrap().is_empty());
    apply(&mut nb, vec![restore(2, 2, &deleted.deletions[0])]);
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.id, id(11));
}

#[test]
fn change_events_expose_current_blocks_removals_and_apply_time_topology() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "One"),
            page(2, "Two"),
            insert(10, 1, "parent"),
            insert(11, 10, "child"),
        ],
    );
    let edited = apply(&mut nb, vec![edit(10, 1, "edited")]);
    let moved = apply(
        &mut nb,
        vec![Operation::Move {
            id: id(10),
            base_revision: 2,
            parent_id: id(2),
            after: None,
        }],
    );
    let deleted = apply(&mut nb, vec![delete(10, 3)]);
    let changes = nb.changes_since(edited.seq - 1, 10).unwrap();
    assert_eq!(
        changes.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![edited.seq, moved.seq, deleted.seq]
    );
    assert_eq!(changes[0].actor, Actor::Person);
    assert_eq!(changes[0].reason.as_deref(), Some("type regression"));
    assert!(changes[0].created_at > 0);
    assert!(changes[0].blocks.is_empty());
    assert_eq!(changes[0].removed, vec![id(10)]);
    assert!(changes[0].restructured_pages.is_empty());
    assert_eq!(changes[1].restructured_pages, vec![id(1), id(2)]);
    assert_eq!(changes[1].removed, vec![id(10), id(11)]);
    assert_eq!(changes[2].restructured_pages, vec![id(2)]);
    // Receipts name every touched page at apply time, even after the block moved or was deleted.
    assert_eq!(edited.pages, Some(vec![id(1)]));
    assert_eq!(moved.pages, Some(vec![id(1), id(2)]));
    assert_eq!(deleted.pages, Some(vec![id(2)]));
    assert_eq!(
        changes
            .iter()
            .map(|event| event.pages.clone())
            .collect::<Vec<_>>(),
        vec![edited.pages, moved.pages, deleted.pages.clone()]
    );
    apply(&mut nb, vec![restore(10, 4, &deleted.deletions[0])]);
    let changes = nb.changes_since(edited.seq - 1, 2).unwrap();
    assert_eq!(changes[0].blocks, vec![nb.block(&id(10)).unwrap()]);
    assert!(changes[0].removed.is_empty());
    assert_eq!(
        changes[1].blocks,
        vec![nb.block(&id(10)).unwrap(), nb.block(&id(11)).unwrap()]
    );
    assert_eq!(changes[1].restructured_pages, vec![id(1), id(2)]);
    assert_eq!(changes[0].blocks[0].page_id, id(2));
    assert!(nb.changes_since(0, 0).unwrap().is_empty());
}

#[test]
fn migration_three_backfills_tags_without_rewriting_earlier_schema_or_identity() {
    let dir = tempfile::tempdir().unwrap();
    let conn = rusqlite::Connection::open(dir.path().join(tessera_core::DATABASE_FILE)).unwrap();
    conn.execute_batch(include_str!("../migrations/001_notebook.sql"))
        .unwrap();
    conn.execute_batch(include_str!("../migrations/002_outline.sql"))
        .unwrap();
    conn.execute("INSERT INTO notebook VALUES (1, ?1, 123)", [id(100)])
        .unwrap();
    conn.execute("INSERT INTO blocks(id,kind,page_id,ordinal,text,title_key,revision,created_at,updated_at) VALUES (?1,'page',?1,1024,'Notes','notes',1,123,123)", [id(1)]).unwrap();
    conn.execute("INSERT INTO blocks(id,kind,parent_id,page_id,ordinal,text,revision,created_at,updated_at) VALUES (?1,'block',?2,?2,1024,'#book',1,123,123)", rusqlite::params![id(10),id(1)]).unwrap();
    conn.pragma_update(None, "user_version", 2).unwrap();
    drop(conn);
    let nb = Workshop::open(dir.path()).unwrap();
    assert_eq!(nb.info().unwrap().id, id(100));
    let book = nb.page_by_title("BOOK").unwrap().unwrap();
    assert_eq!(nb.members(&book.id, 10).unwrap()[0].block.id, id(10));
    assert_eq!(nb.block(&id(10)).unwrap().revision, 1);
}

#[test]
fn bracketed_tags_with_ulid_titles_do_not_become_block_references() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Referenced page"),
            insert(10, 1, &format!("#[[{}]]", id(2))),
        ],
    );
    let type_page = nb.page_by_title(&id(2)).unwrap().unwrap();
    assert_ne!(type_page.id, id(2));
    assert_eq!(nb.members(&type_page.id, 10).unwrap()[0].block.id, id(10));
    assert!(nb.backlinks(&id(2), 10).unwrap().is_empty());
    assert_eq!(nb.page(&id(1)).unwrap().targets, vec![type_page]);
    apply(&mut nb, vec![edit(10, 1, &format!("[[{}]]", id(2)))]);
    assert_eq!(nb.backlinks(&id(2), 10).unwrap()[0].source.id, id(10));
}

#[test]
fn renaming_tag_page_keeps_identity_after_a_harmless_source_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "auditfocus"),
            insert(10, 1, "Focus tag #auditfocus"),
        ],
    );
    apply(&mut nb, vec![edit(2, 1, "auditwork")]);
    let source = nb.block(&id(10)).unwrap();
    apply(
        &mut nb,
        vec![edit(10, source.revision, &format!("{}.", source.text))],
    );
    assert_eq!(nb.page_by_title("auditwork").unwrap().unwrap().id, id(2));
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.id, id(10));
    assert!(nb.page_by_title("auditfocus").unwrap().is_none());
    assert_eq!(
        nb.block(&id(10)).unwrap().text,
        format!("Focus tag {}.", tag(2, "auditwork"))
    );
}

#[test]
fn normalization_receipts_preserve_spelling_and_rename_touches_only_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    let original = "#codex #CODEX #[[ Codex ]] word#codex `#codex`";
    let receipt = apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Codex"),
            insert(10, 1, original),
            insert(11, 1, "#Codex"),
        ],
    );
    let expected = format!(
        "{} {} {} word#codex `#codex`",
        tag(2, "codex"),
        tag(2, "CODEX"),
        tag(2, "Codex")
    );
    assert_eq!(nb.block(&id(10)).unwrap().text, expected);
    let rewrite = receipt
        .text_rewrites
        .iter()
        .find(|r| r.id == id(10))
        .unwrap();
    assert_eq!(rewrite.before, original);
    assert_eq!(rewrite.after, expected);
    assert_eq!(rewrite.revision, 1);
    apply(
        &mut nb,
        vec![Operation::SetArchived {
            id: id(11),
            base_revision: 1,
            archived: true,
        }],
    );
    let before = nb.block(&id(10)).unwrap();
    let archived = nb.block(&id(11)).unwrap();
    let renamed = apply(&mut nb, vec![edit(2, 1, "Work notes")]);
    assert_eq!(
        renamed.revisions,
        [Revision {
            id: id(2),
            revision: 2
        }]
    );
    assert!(renamed.text_rewrites.is_empty());
    assert_eq!(nb.block(&id(10)).unwrap(), before);
    assert_eq!(nb.block(&id(11)).unwrap(), archived);
    assert_eq!(nb.members(&id(2), 10).unwrap().len(), 1);
    let changes = nb.changes_since(renamed.seq - 1, 1).unwrap();
    assert_eq!(
        changes[0]
            .blocks
            .iter()
            .map(|block| block.id.clone())
            .collect::<Vec<_>>(),
        [id(2)]
    );
    assert!(
        nb.search("codex", 10)
            .unwrap()
            .iter()
            .any(|hit| hit.block.id == id(10))
    );
    assert_eq!(
        nb.render_tag_text(&before.text).unwrap(),
        "#Work notes #Work notes #Work notes word#codex `#codex`"
    );
    assert!(nb.check(false).unwrap().ok);
}

#[test]
fn rename_undo_does_not_conflict_with_independent_member_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![page(1, "Notes"), page(2, "Codex"), insert(10, 1, "#codex")],
    );
    apply(&mut nb, vec![edit(2, 1, "Film")]);
    apply(
        &mut nb,
        vec![edit(10, 1, &format!("Later {}", tag(2, "Codex")))],
    );
    let source = nb.block(&id(10)).unwrap();
    apply(&mut nb, vec![edit(2, 2, "Codex")]);
    assert_eq!(nb.block(&id(10)).unwrap(), source);
    assert_eq!(nb.members(&id(2), 10).unwrap().len(), 1);
}

#[test]
fn case_only_rename_and_undo_preserve_authored_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Book"),
            insert(10, 1, "#BOOK #book #[[BoOk]]"),
        ],
    );
    let source = nb.block(&id(10)).unwrap();
    let rev = nb.block(&id(2)).unwrap().revision;
    let renamed = apply(&mut nb, vec![edit(2, rev, "BOOK")]);
    assert!(renamed.text_rewrites.is_empty());
    assert_eq!(nb.block(&id(10)).unwrap(), source);
    apply(&mut nb, vec![edit(2, rev + 1, "Book")]);
    assert_eq!(nb.block(&id(10)).unwrap(), source);
}

#[test]
fn rename_collision_and_unrepresentable_tag_titles_leave_sources_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Codex"),
            page(3, "Already exists"),
            insert(10, 1, "#codex"),
        ],
    );
    for title in [
        "ALREADY EXISTS",
        "Bad[title",
        "Bad]title",
        "Bad\ntitle",
        "Bad\rtitle",
        " spaces ",
    ] {
        let result = nb.apply(&Batch {
            actor: Actor::Person,
            reason: None,
            idempotency_key: None,
            operations: vec![edit(2, 1, title)],
        });
        assert!(
            matches!(
                result,
                Err(tessera_core::Error::Validation {
                    op_index: Some(0),
                    ..
                })
            ),
            "{title:?}"
        );
        assert_eq!(nb.block(&id(2)).unwrap().text, "Codex");
        assert_eq!(nb.block(&id(10)).unwrap().text, tag(2, "codex"));
        assert_eq!(nb.block(&id(10)).unwrap().revision, 1);
    }
    apply(&mut nb, vec![edit(3, 1, "Ordinary [title]\nwith lines")]);
}

#[test]
fn legacy_tokens_resolve_final_titles_and_canonical_tokens_keep_identity() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(&mut nb, vec![page(1, "Notes"), page(2, "BÖÖK")]);
    let receipt = apply(
        &mut nb,
        vec![
            insert(10, 1, &tag(2, "BÖÖK")),
            edit(2, 1, "中文_2/x-y"),
            insert(11, 1, "#中文_2/x-y"),
        ],
    );
    assert_eq!(nb.block(&id(10)).unwrap().text, tag(2, "中文_2/x-y"));
    assert_eq!(nb.block(&id(11)).unwrap().text, tag(2, "中文_2/x-y"));
    assert_eq!(receipt.text_rewrites.len(), 2);
    assert_eq!(nb.members(&id(2), 10).unwrap().len(), 2);
    assert!(nb.page_by_title("böök").unwrap().is_none());
}

#[test]
fn retrying_normalization_and_rename_replays_receipts_without_rewrites() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(&mut nb, vec![page(1, "Notes"), page(2, "Codex")]);
    let request = Batch {
        actor: Actor::Person,
        reason: None,
        idempotency_key: Some("normalize".into()),
        operations: vec![insert(10, 1, "#codex")],
    };
    let first = nb.apply(&request).unwrap();
    assert!(!first.text_rewrites.is_empty());
    let replay = nb.apply(&request).unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.text_rewrites, first.text_rewrites);
    let request = Batch {
        actor: Actor::Person,
        reason: None,
        idempotency_key: Some("rename".into()),
        operations: vec![edit(2, 1, "Film")],
    };
    let first = nb.apply(&request).unwrap();
    apply(&mut nb, vec![edit(10, 1, "#Film later")]);
    let replay = nb.apply(&request).unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.seq, first.seq);
    assert_eq!(replay.revisions, first.revisions);
    assert!(replay.text_rewrites.is_empty());
    assert_eq!(
        nb.block(&id(10)).unwrap().text,
        format!("{} later", tag(2, "Film"))
    );
    assert_eq!(nb.block(&id(10)).unwrap().revision, 2);
}

#[test]
fn swapping_and_repeatedly_renaming_tags_preserves_each_original_target() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "SwapAlpha"),
            page(3, "SwapBeta"),
            insert(10, 1, "#SwapAlpha #SwapBeta"),
        ],
    );
    let source = nb.block(&id(10)).unwrap();
    let swapped = apply(
        &mut nb,
        vec![
            edit(2, 1, "SwapTemp"),
            edit(3, 1, "SwapAlpha"),
            edit(2, 2, "SwapBeta"),
        ],
    );
    assert_eq!(nb.block(&id(10)).unwrap(), source);
    assert_eq!(nb.members(&id(2), 10).unwrap().len(), 1);
    assert_eq!(nb.members(&id(3), 10).unwrap().len(), 1);
    assert!(swapped.text_rewrites.is_empty());
    assert!(nb.page_by_title("SwapTemp").unwrap().is_none());
    let lazy = apply(&mut nb, vec![edit(10, 1, &format!("{}.", source.text))]);
    assert_eq!(lazy.text_rewrites.len(), 1);
    assert_eq!(
        lazy.text_rewrites[0].after,
        format!("{} {}.", tag(2, "SwapBeta"), tag(3, "SwapAlpha"))
    );
}

#[test]
fn restored_tombstone_keeps_its_place_after_live_sibling_rebalancing() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(&mut nb, vec![page(1, "Notes")]);
    for (value, predecessor, text) in [
        (10, None, "L"),
        (11, Some(10), "A"),
        (12, Some(11), "B"),
        (13, Some(12), "C"),
    ] {
        apply(
            &mut nb,
            vec![Operation::Insert {
                id: id(value),
                parent_id: id(1),
                after: predecessor.map(id),
                text: text.into(),
                heading: None,
            }],
        );
    }
    let deleted = apply(&mut nb, vec![delete(12, 1)]);
    for value in 20..33 {
        apply(
            &mut nb,
            vec![Operation::Insert {
                id: id(value),
                parent_id: id(1),
                after: Some(id(10)),
                text: format!("Inserted {value}"),
                heading: None,
            }],
        );
    }
    apply(&mut nb, vec![restore(12, 2, &deleted.deletions[0])]);
    let projected: Vec<_> = nb
        .page(&id(1))
        .unwrap()
        .rows
        .into_iter()
        .filter(|row| [id(10), id(11), id(12), id(13)].contains(&row.block.id))
        .map(|row| row.block.text)
        .collect();
    assert_eq!(projected, vec!["L", "A", "B", "C"]);
    assert_eq!(nb.block(&id(11)).unwrap().revision, 1);
}

#[test]
fn recreated_titles_never_rebind_canonical_sources_and_same_id_restore_resolves() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "LifecycleType"),
            insert(10, 1, "#LifecycleType"),
            insert(11, 1, "#LIFECYCLETYPE"),
        ],
    );
    let old = apply(&mut nb, vec![delete(2, 1)]);
    apply(&mut nb, vec![page(3, "LifecycleType")]);
    assert!(nb.members(&id(3), 10).unwrap().is_empty());
    assert!(nb.members(&id(2), 10).unwrap().is_empty());
    apply(&mut nb, vec![delete(3, 1), page(4, "Other")]);
    apply(&mut nb, vec![edit(4, 1, "LifecycleType")]);
    assert!(nb.members(&id(4), 10).unwrap().is_empty());
    apply(
        &mut nb,
        vec![delete(4, 2), restore(2, 2, &old.deletions[0])],
    );
    assert_eq!(
        nb.members(&id(2), 10)
            .unwrap()
            .iter()
            .map(|hit| hit.block.id.clone())
            .collect::<Vec<_>>(),
        vec![id(10), id(11)]
    );
    assert_eq!(nb.block(&id(10)).unwrap().revision, 1);
    assert_eq!(nb.block(&id(11)).unwrap().revision, 1);
    apply(&mut nb, vec![delete(2, 3)]);
    apply(&mut nb, vec![edit(10, 1, "#LifecycleType updated")]);
    let generated = nb.page_by_title("LifecycleType").unwrap().unwrap();
    assert_eq!(
        nb.members(&generated.id, 10)
            .unwrap()
            .iter()
            .map(|hit| hit.block.id.clone())
            .collect::<Vec<_>>(),
        vec![id(10)]
    );
    assert_eq!(nb.block(&id(11)).unwrap().revision, 1);
}

#[test]
fn membership_title_upgrade_preserves_unresolved_mentions_without_resurrecting_pages() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "UpgradeType"),
            insert(10, 1, "#UPGRADETYPE"),
        ],
    );
    apply(&mut nb, vec![delete(2, 1)]);
    drop(nb);
    let conn = rusqlite::Connection::open(dir.path().join(tessera_core::DATABASE_FILE)).unwrap();
    common::restore_authored_search(&conn);
    common::restore_pre_spreads(&conn);
    common::restore_pre_relations(&conn);
    conn.execute_batch(
        "DROP TABLE type_presentation;
         DROP TABLE subject_criteria;
         DROP TABLE editor_events;
         ALTER TABLE sync_conflicts DROP COLUMN settled_at;
         ALTER TABLE sync_hub DROP COLUMN key; ALTER TABLE sync_hub DROP COLUMN hub_name;
         ALTER TABLE sync_hub DROP COLUMN device_name; ALTER TABLE sync_hub DROP COLUMN synced_at;
         ALTER TABLE sync_replicas DROP COLUMN paired_device; DROP TABLE sync_devices;
         ALTER TABLE sync_replicas DROP COLUMN retired_at;
         DROP INDEX field_values_entry; DROP INDEX field_values_value; DROP INDEX type_fields_field;
         DROP INDEX questions_accepted; DROP INDEX ingest_jobs_target;
         DROP TABLE sync_pins;
         DROP INDEX reading_positions_sync; DROP INDEX highlight_surfacings_sync;
         ALTER TABLE reading_positions DROP COLUMN hlc; ALTER TABLE reading_positions DROP COLUMN device;
         ALTER TABLE reading_positions DROP COLUMN sync_seq; ALTER TABLE highlight_surfacings DROP COLUMN hlc;
         ALTER TABLE highlight_surfacings DROP COLUMN device; ALTER TABLE highlight_surfacings DROP COLUMN sync_seq;
         DROP TRIGGER blocks_search_delete;
         DROP TABLE sync_replicas; DROP TABLE change_patches; DROP TABLE sync_hub;
         DROP TABLE sync_pending; DROP TABLE id_aliases; DROP TABLE sync_conflicts;
         DROP TABLE replica;
         DROP INDEX changes_change_id;
         ALTER TABLE changes DROP COLUMN change_id;
         ALTER TABLE changes DROP COLUMN origin;
         DROP TABLE provisional_pages;
         DROP TABLE change_history;
         DROP TABLE memberships;
         CREATE TABLE memberships (
             block_id TEXT NOT NULL REFERENCES blocks(id),
             type_id TEXT NOT NULL REFERENCES blocks(id),
             PRIMARY KEY(block_id, type_id)
         ) STRICT;
         CREATE INDEX memberships_type ON memberships(type_id, block_id);
         DROP TABLE field_values;
         DROP TABLE type_fields;
         DROP TABLE fields;
         DROP TABLE views;
         DROP TABLE settings;
         DROP VIEW effective_review_events;
         DROP TABLE review_undos;
         DROP TABLE quotes;
         DROP TABLE review_events;
         DROP TABLE review_sessions;
         DROP TABLE field_targets;
         DROP TABLE card_templates;
         DROP TABLE card_units;
         DROP TABLE decks;
         DROP TABLE task_views;
         DROP TABLE work_sessions;
         DROP TABLE task_occurrences;
         DROP TABLE tasks;
         DROP TABLE projects;
         DROP TABLE questions;
         DROP TABLE assessments;
         DROP TABLE positions;
         ALTER TABLE citations DROP COLUMN triage;
         ALTER TABLE citations DROP COLUMN color;
         DROP TABLE highlight_surfacings;
         ALTER TABLE citations DROP COLUMN resurface_muted_at;
         DROP TABLE citations;
         DROP TABLE reading_positions;
         DROP TABLE source_snapshots;
         DROP TABLE sources;
         DROP TABLE snapshot_resources;
         DROP TABLE passages_fts;
         DROP TABLE passages;
         DROP TABLE snapshots;
         DROP TABLE ingest_jobs;
         DROP TABLE library_views;
         ALTER TABLE changes DROP COLUMN views;
         PRAGMA user_version = 4;",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO memberships(block_id, type_id) VALUES (?1, ?2)",
        rusqlite::params![id(10), id(2)],
    )
    .unwrap();
    drop(conn);
    let mut nb = Workshop::open(dir.path()).unwrap();
    assert!(nb.page_by_title("UpgradeType").unwrap().is_none());
    assert!(nb.page(&id(1)).unwrap().targets.is_empty());
    apply(&mut nb, vec![page(3, "UpgradeType")]);
    assert!(nb.members(&id(3), 10).unwrap().is_empty());
    assert!(nb.page(&id(1)).unwrap().targets.is_empty());
    assert_eq!(nb.block(&id(10)).unwrap().revision, 1);
}

#[test]
fn deterministic_lifecycle_sequences_match_an_independent_membership_rebuild() {
    struct DeletedType {
        id: String,
        title_key: String,
        revision: i64,
        event: String,
    }
    fn mentions(text: &str, type_id: &str) -> bool {
        // Independent parser for these generated whitespace-delimited tokens.
        text.split_whitespace().any(|word| {
            word.strip_prefix("#[[")
                .and_then(|value| value.split_once('|'))
                .is_some_and(|(id, _)| id == type_id)
        })
    }
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Alpha"),
            page(3, "Beta"),
            page(4, "Gamma"),
            insert(10, 1, "#Alpha #Beta"),
            insert(11, 1, "#ALPHA"),
            insert(12, 1, "#Gamma"),
        ],
    );
    let names = ["Alpha", "Beta", "Gamma"];
    // The Fields register can be neither deleted nor renamed.
    let fields = nb.fields().unwrap().page_id;
    let mut deleted: Vec<DeletedType> = Vec::new();
    let mut random = 0x4a5b_713c_8dd1_9e03u64;
    for step in 0..128u128 {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let choice = random as usize;
        let roots: Vec<_> = nb
            .roots()
            .unwrap()
            .into_iter()
            .filter(|root| root.id != id(1) && root.id != fields)
            .collect();
        let vacant: Vec<_> = names
            .iter()
            .filter(|name| {
                !roots
                    .iter()
                    .any(|root| root.text.to_lowercase() == name.to_lowercase())
            })
            .copied()
            .collect();
        match step % 8 {
            1 | 2 if !roots.is_empty() => {
                let target = &roots[choice % roots.len()];
                let result = apply(
                    &mut nb,
                    vec![Operation::Delete {
                        id: target.id.clone(),
                        base_revision: target.revision,
                    }],
                );
                deleted.push(DeletedType {
                    id: target.id.clone(),
                    title_key: target.text.to_lowercase(),
                    revision: target.revision + 1,
                    event: result.deletions[0].clone(),
                });
            }
            3 => {
                let eligible: Vec<_> = deleted
                    .iter()
                    .enumerate()
                    .filter(|(_, ticket)| {
                        roots
                            .iter()
                            .all(|root| root.text.to_lowercase() != ticket.title_key)
                    })
                    .map(|(index, _)| index)
                    .collect();
                if !eligible.is_empty() {
                    let ticket = deleted.swap_remove(eligible[choice % eligible.len()]);
                    apply(
                        &mut nb,
                        vec![Operation::Restore {
                            id: ticket.id,
                            revision: ticket.revision,
                            deletion_id: ticket.event,
                        }],
                    );
                }
            }
            4 if !roots.is_empty() => {
                let target = &roots[choice % roots.len()];
                let title = if vacant.is_empty() {
                    if target.text == target.text.to_uppercase() {
                        target.text.to_lowercase()
                    } else {
                        target.text.to_uppercase()
                    }
                } else {
                    vacant[choice % vacant.len()].to_string()
                };
                apply(
                    &mut nb,
                    vec![Operation::EditText {
                        id: target.id.clone(),
                        base_revision: target.revision,
                        text: title,
                    }],
                );
            }
            5 if !vacant.is_empty() => {
                apply(
                    &mut nb,
                    vec![page(2000 + step, vacant[choice % vacant.len()])],
                );
            }
            _ => {
                let source = 10 + (choice % 3) as u128;
                let text = ["#ALPHA #Beta", "#Gamma #alpha", "#Beta #GAMMA"][choice % 3];
                let revision = nb.block(&id(source)).unwrap().revision;
                apply(
                    &mut nb,
                    vec![edit(source, revision, &format!("{text} sequence{step}"))],
                );
            }
        }
        let roots: Vec<_> = nb
            .roots()
            .unwrap()
            .into_iter()
            .filter(|root| root.id != id(1))
            .collect();
        let sources: Vec<_> = (10..=12)
            .map(|value| nb.block(&id(value)).unwrap())
            .collect();
        for root in &roots {
            let type_id = &root.id;
            let expected: Vec<_> = sources
                .iter()
                .filter(|source| mentions(&source.text, type_id))
                .map(|source| source.id.clone())
                .collect();
            let actual: Vec<_> = nb
                .members(&root.id, 100)
                .unwrap()
                .into_iter()
                .map(|hit| hit.block.id)
                .collect();
            assert_eq!(
                actual, expected,
                "membership mismatch at step {step}, title {}",
                root.text
            );
        }
        let mut expected_targets: Vec<_> = roots
            .iter()
            .filter(|root| {
                sources
                    .iter()
                    .any(|source| mentions(&source.text, &root.id))
            })
            .map(|root| root.id.clone())
            .collect();
        expected_targets.sort_unstable();
        let mut actual_targets: Vec<_> = nb
            .page(&id(1))
            .unwrap()
            .targets
            .into_iter()
            .map(|target| target.id)
            .collect();
        actual_targets.sort_unstable();
        assert_eq!(
            actual_targets, expected_targets,
            "page target mismatch at step {step}"
        );
    }
}

#[test]
fn simultaneous_unicode_renames_resolve_context_sensitive_lowercase_titles() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "ΟΣ"),
            page(3, "ΚΥΚΛΟΣ"),
            insert(10, 1, "#ΟΣ #ΚΥΚΛΟΣ"),
        ],
    );
    apply(&mut nb, vec![edit(2, 1, "ΣΤΟΧΟΣ"), edit(3, 1, "ΑΛΛΟΣ")]);
    assert_eq!(
        nb.block(&id(10)).unwrap().text,
        format!("{} {}", tag(2, "ΟΣ"), tag(3, "ΚΥΚΛΟΣ"))
    );
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.id, id(10));
    assert_eq!(nb.members(&id(3), 10).unwrap()[0].block.id, id(10));
    assert!(nb.page_by_title("ΟΣ").unwrap().is_none());
    assert!(nb.page_by_title("ΚΥΚΛΟΣ").unwrap().is_none());
}

fn add_type(value: u128, revision: i64, title: &str) -> Operation {
    Operation::AddType {
        id: id(value),
        base_revision: revision,
        title: title.into(),
    }
}

fn remove_type(value: u128, revision: i64, title: &str) -> Operation {
    Operation::RemoveType {
        id: id(value),
        base_revision: revision,
        title: title.into(),
    }
}

#[test]
fn manual_membership_add_remove_is_revisioned_and_preserves_authored_title() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(&mut nb, vec![page(1, "Notes"), insert(10, 1, "Reading")]);
    let receipt = apply(&mut nb, vec![add_type(10, 1, "BÖÖK shelf")]);
    let target = nb.page_by_title("böök shelf").unwrap().unwrap();
    assert!(receipt.revisions.contains(&Revision {
        id: id(10),
        revision: 2
    }));
    assert!(receipt.revisions.contains(&Revision {
        id: target.id.clone(),
        revision: 1
    }));
    let view = nb.page(&id(1)).unwrap();
    assert_eq!(view.rows[0].manual_types, vec!["BÖÖK shelf"]);
    assert_eq!(view.targets[0].id, target.id);
    assert_eq!(nb.members(&target.id, 10).unwrap()[0].block.id, id(10));
    apply(&mut nb, vec![add_type(10, 2, "böök SHELF")]);
    assert_eq!(
        nb.page(&id(1)).unwrap().rows[0].manual_types,
        vec!["BÖÖK shelf"]
    );
    let receipt = apply(&mut nb, vec![remove_type(10, 3, "böök shelf")]);
    assert_eq!(
        receipt.revisions,
        vec![
            Revision {
                id: id(10),
                revision: 4
            },
            Revision {
                id: target.id.clone(),
                revision: 2
            }
        ]
    );
    assert!(nb.page(&id(1)).unwrap().rows[0].manual_types.is_empty());
    assert!(nb.members(&target.id, 10).unwrap().is_empty());
    assert!(nb.block(&target.id).is_err());
    assert_eq!(nb.block(&id(10)).unwrap().text, "Reading");
}

#[test]
fn manual_and_text_memberships_count_once_and_either_keeps_the_block() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Book"),
            insert(10, 1, "#book"),
            add_type(10, 1, "Book"),
        ],
    );
    assert_eq!(
        nb.members(&id(2), 10)
            .unwrap()
            .iter()
            .map(|hit| hit.block.id.clone())
            .collect::<Vec<_>>(),
        vec![id(10)]
    );
    assert_eq!(nb.type_info(&id(2)).unwrap().members, 1);
    let query = tessera_core::Query {
        r#type: Some(id(2)),
        text: None,
        filters: vec![],
        sort: vec![],
        limit: None,
        offset: 0,
        ..Default::default()
    };
    assert_eq!(nb.query(&query).unwrap().total, 1);
    apply(&mut nb, vec![edit(10, 2, "No tag")]);
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.text, "No tag");
    apply(
        &mut nb,
        vec![edit(10, 3, "#book"), remove_type(10, 4, "Book")],
    );
    assert_eq!(
        nb.members(&id(2), 10).unwrap()[0].block.text,
        tag(2, "book")
    );
    assert!(nb.page(&id(1)).unwrap().rows[0].manual_types.is_empty());
}

#[test]
fn removing_text_only_membership_and_stale_manual_writes_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(&mut nb, vec![page(1, "Notes"), insert(10, 1, "#Book")]);
    for (operation, conflict) in [
        (remove_type(10, 1, "Book"), false),
        (add_type(10, 0, "Book"), true),
    ] {
        let error = nb
            .apply(&Batch {
                actor: Actor::Person,
                reason: None,
                idempotency_key: None,
                operations: vec![operation],
            })
            .unwrap_err();
        assert_eq!(
            matches!(error, tessera_core::Error::Conflict { .. }),
            conflict
        );
        if !conflict {
            assert!(matches!(error, tessera_core::Error::Validation { .. }));
        }
    }
    assert_eq!(nb.block(&id(10)).unwrap().revision, 1);
    assert!(nb.page(&id(1)).unwrap().rows[0].manual_types.is_empty());
    apply(&mut nb, vec![add_type(10, 1, "Book")]);
    assert!(matches!(
        nb.apply(&Batch {
            actor: Actor::Person,
            reason: None,
            idempotency_key: None,
            operations: vec![remove_type(10, 1, "Book")]
        }),
        Err(tessera_core::Error::Conflict { .. })
    ));
    assert_eq!(nb.page(&id(1)).unwrap().rows[0].manual_types, vec!["Book"]);
}

#[test]
fn manual_membership_follows_type_rename_without_changing_block_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Codex"),
            page(3, "Film"),
            insert(10, 1, "Reading"),
            add_type(10, 1, "CODEX"),
            add_type(10, 2, "film"),
        ],
    );
    let receipt = apply(&mut nb, vec![edit(2, 1, "Novel"), edit(3, 1, "Codex")]);
    assert_eq!(
        nb.page(&id(1)).unwrap().rows[0].manual_types,
        vec!["Codex", "Novel"]
    );
    assert_eq!(nb.block(&id(10)).unwrap().text, "Reading");
    assert!(receipt.text_rewrites.is_empty());
    assert!(
        !receipt
            .revisions
            .iter()
            .any(|revision| revision.id == id(10))
    );
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.id, id(10));
    assert_eq!(nb.members(&id(3), 10).unwrap()[0].block.id, id(10));
    apply(&mut nb, vec![remove_type(10, 3, "Novel")]);
    assert!(nb.members(&id(2), 10).unwrap().is_empty());
}

#[test]
fn manual_membership_survives_subtree_tombstone_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Book"),
            insert(10, 1, "Parent"),
            insert(11, 10, "Reading"),
            add_type(11, 1, "Book"),
        ],
    );
    let receipt = apply(&mut nb, vec![delete(10, 1)]);
    assert!(nb.members(&id(2), 10).unwrap().is_empty());
    apply(&mut nb, vec![restore(10, 2, &receipt.deletions[0])]);
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.id, id(11));
    assert_eq!(nb.page(&id(1)).unwrap().rows[1].manual_types, vec!["Book"]);
}

#[test]
fn restoring_a_note_recovers_its_pruned_types_but_not_an_explicitly_deleted_tag() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "A thesis"),
            add_type(1, 1, "Thesis"),
            add_type(1, 2, "Stacklet"),
            add_type(1, 3, "Retired"),
            insert(10, 1, "Evidence"),
            add_type(10, 1, "Excerpt"),
        ],
    );
    let stacklet = nb.page_by_title("Stacklet").unwrap().unwrap();
    let excerpt = nb.page_by_title("Excerpt").unwrap().unwrap();
    let retired = nb.page_by_title("Retired").unwrap().unwrap();
    apply(
        &mut nb,
        vec![Operation::Delete {
            id: retired.id.clone(),
            base_revision: retired.revision,
        }],
    );
    let kinds = nb.note_kinds(&id(1)).unwrap();
    apply(&mut nb, vec![delete(1, 4)]);
    drop(nb);

    let mut nb = Workshop::open(dir.path()).unwrap();
    assert!(nb.page_by_title("Stacklet").unwrap().is_none());
    assert!(nb.page_by_title("Excerpt").unwrap().is_none());
    assert!(nb.members(&stacklet.id, 10).unwrap().is_empty());
    let deleted = nb.deleted_pages().unwrap();
    assert_eq!(deleted.len(), 2);
    let ticket = deleted.iter().find(|p| p.block.id == id(1)).unwrap();
    let receipt = apply(
        &mut nb,
        vec![restore(1, ticket.block.revision, &ticket.deletion_id)],
    );
    assert!(receipt.pages.unwrap().contains(&stacklet.id));
    drop(nb);

    let mut nb = Workshop::open(dir.path()).unwrap();
    let view = nb.page(&id(1)).unwrap();
    assert_eq!(view.root_manual_types, ["Stacklet", "Thesis"]);
    assert_eq!(view.rows[0].block.text, "Evidence");
    assert_eq!(view.rows[0].manual_types, ["Excerpt"]);
    assert_eq!(nb.note_kinds(&id(1)).unwrap(), kinds);
    assert_eq!(nb.members(&excerpt.id, 10).unwrap()[0].block.id, id(10));
    assert!(nb.block(&retired.id).is_err());
    assert!(nb.check(false).unwrap().ok);
    apply(&mut nb, vec![page(2, "Second"), add_type(2, 1, "Stacklet")]);
    assert_eq!(nb.type_info(&stacklet.id).unwrap().members, 2);
}

#[test]
fn undo_recovers_unique_and_shared_kinds_in_either_deletion_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "One"),
            page(2, "Two"),
            add_type(1, 1, "Stream"),
            add_type(2, 1, "Stream"),
            add_type(1, 2, "Vellum"),
        ],
    );
    let kinds = nb.note_kinds(&id(1)).unwrap();
    let stream = nb.page_by_title("Stream").unwrap().unwrap();
    let first = apply(&mut nb, vec![delete(1, 3)]);
    assert_eq!(nb.members(&stream.id, 10).unwrap()[0].block.id, id(2));
    assert!(nb.page_by_title("Vellum").unwrap().is_none());
    nb.undo_change(first.seq, &Actor::Person).unwrap();
    assert_eq!(nb.note_kinds(&id(1)).unwrap(), kinds);
    assert_eq!(nb.type_info(&stream.id).unwrap().members, 2);

    let second = apply(&mut nb, vec![delete(2, 2)]);
    let revision = nb.block(&id(1)).unwrap().revision;
    let again = apply(&mut nb, vec![delete(1, revision)]);
    assert!(nb.page_by_title("Stream").unwrap().is_none());
    nb.undo_change(second.seq, &Actor::Person).unwrap();
    assert_eq!(nb.type_info(&stream.id).unwrap().members, 1);
    assert_eq!(nb.members(&stream.id, 10).unwrap()[0].block.id, id(2));
    assert!(nb.block(&id(1)).is_err());

    apply(&mut nb, vec![restore(1, revision + 1, &again.deletions[0])]);
    assert_eq!(nb.note_kinds(&id(1)).unwrap(), kinds);
    assert_eq!(nb.type_info(&stream.id).unwrap().members, 2);
    assert!(nb.check(false).unwrap().ok);
}

#[test]
fn a_restore_batch_can_also_name_a_pruned_tag_after_its_member() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            add_type(1, 1, "Stacklet"),
            insert(10, 1, "Read #Stacklet #Excerpt"),
            insert(11, 1, "Retire #Draft"),
        ],
    );
    let stacklet = nb.page_by_title("Stacklet").unwrap().unwrap();
    let excerpt = nb.page_by_title("Excerpt").unwrap().unwrap();
    let deleted = apply(&mut nb, vec![edit(11, 1, "Retired"), delete(1, 2)]);
    let ticket = deleted
        .pruned_pages
        .iter()
        .find(|p| p.id == stacklet.id)
        .unwrap();
    apply(
        &mut nb,
        vec![
            restore(1, 3, &deleted.deletions[0]),
            Operation::Restore {
                id: ticket.id.clone(),
                revision: ticket.revision,
                deletion_id: ticket.deletion_id.clone(),
            },
        ],
    );
    assert_eq!(nb.type_info(&stacklet.id).unwrap().members, 2);
    assert_eq!(nb.members(&excerpt.id, 10).unwrap()[0].block.id, id(10));
    assert!(nb.page_by_title("Draft").unwrap().is_none());
    assert!(nb.check(false).unwrap().ok);
}

#[test]
fn manual_membership_uses_explicit_later_page_and_validates_tag_titles() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            insert(10, 1, "Reading"),
            add_type(10, 1, "Book"),
            page(2, "BOOK"),
        ],
    );
    assert_eq!(nb.members(&id(2), 10).unwrap()[0].block.id, id(10));
    for title in ["", " Book", "Book ", "[Book]", "Book\nshelf"] {
        assert!(matches!(
            nb.apply(&Batch {
                actor: Actor::Person,
                reason: None,
                idempotency_key: None,
                operations: vec![add_type(10, 2, title)]
            }),
            Err(tessera_core::Error::Validation { .. })
        ));
    }
    assert_eq!(nb.block(&id(10)).unwrap().revision, 2);
}

#[test]
fn manual_membership_migration_retains_authored_text_tags_and_unresolved_titles() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Codex"),
            insert(10, 1, "#CODEX #[[Long Title]]"),
        ],
    );
    apply(&mut nb, vec![delete(2, 1)]);
    drop(nb);
    let conn = rusqlite::Connection::open(dir.path().join(tessera_core::DATABASE_FILE)).unwrap();
    common::restore_authored_search(&conn);
    common::restore_pre_spreads(&conn);
    common::restore_pre_relations(&conn);
    conn.execute_batch(
        "DROP TABLE type_presentation;
         DROP TABLE subject_criteria;
         DROP TABLE editor_events;
         ALTER TABLE sync_conflicts DROP COLUMN settled_at;
         ALTER TABLE sync_hub DROP COLUMN key; ALTER TABLE sync_hub DROP COLUMN hub_name;
         ALTER TABLE sync_hub DROP COLUMN device_name; ALTER TABLE sync_hub DROP COLUMN synced_at;
         ALTER TABLE sync_replicas DROP COLUMN paired_device; DROP TABLE sync_devices;
         ALTER TABLE sync_replicas DROP COLUMN retired_at;
         DROP INDEX field_values_entry; DROP INDEX field_values_value; DROP INDEX type_fields_field;
         DROP INDEX questions_accepted; DROP INDEX ingest_jobs_target;
         DROP TABLE sync_pins;
         DROP INDEX reading_positions_sync; DROP INDEX highlight_surfacings_sync;
         ALTER TABLE reading_positions DROP COLUMN hlc; ALTER TABLE reading_positions DROP COLUMN device;
         ALTER TABLE reading_positions DROP COLUMN sync_seq; ALTER TABLE highlight_surfacings DROP COLUMN hlc;
         ALTER TABLE highlight_surfacings DROP COLUMN device; ALTER TABLE highlight_surfacings DROP COLUMN sync_seq;
         DROP TRIGGER blocks_search_delete;
         DROP TABLE sync_replicas; DROP TABLE change_patches; DROP TABLE sync_hub;
         DROP TABLE sync_pending; DROP TABLE id_aliases; DROP TABLE sync_conflicts;
         DROP TABLE replica;
         DROP INDEX changes_change_id;
         ALTER TABLE changes DROP COLUMN change_id;
         ALTER TABLE changes DROP COLUMN origin;
         DROP TABLE provisional_pages;
         DROP TABLE change_history;
         ALTER TABLE memberships RENAME TO modern_memberships;
         DROP INDEX memberships_type;
         DROP INDEX memberships_title;
         CREATE TABLE memberships (block_id TEXT NOT NULL REFERENCES blocks(id), title_key TEXT NOT NULL, type_id TEXT REFERENCES blocks(id), PRIMARY KEY(block_id, title_key)) STRICT;
         INSERT INTO memberships SELECT block_id, title_key, type_id FROM modern_memberships;
         DROP TABLE modern_memberships;
         CREATE INDEX memberships_type ON memberships(type_id, block_id);
         CREATE INDEX memberships_title ON memberships(title_key, block_id);
         DROP TABLE settings;
         DROP VIEW effective_review_events;
         DROP TABLE review_undos;
         DROP TABLE quotes;
         DROP TABLE review_events;
         DROP TABLE review_sessions;
         DROP TABLE field_targets;
         DROP TABLE card_templates;
         DROP TABLE card_units;
         DROP TABLE decks;
         DROP TABLE task_views;
         DROP TABLE work_sessions;
         DROP TABLE task_occurrences;
         DROP TABLE tasks;
         DROP TABLE projects;
         DROP TABLE questions;
         DROP TABLE assessments;
         DROP TABLE positions;
         ALTER TABLE citations DROP COLUMN triage;
         ALTER TABLE citations DROP COLUMN color;
         DROP TABLE highlight_surfacings;
         ALTER TABLE citations DROP COLUMN resurface_muted_at;
         DROP TABLE citations;
         DROP TABLE reading_positions;
         DROP TABLE source_snapshots;
         DROP TABLE sources;
         DROP TABLE snapshot_resources;
         DROP TABLE passages_fts;
         DROP TABLE passages;
         DROP TABLE snapshots;
         DROP TABLE ingest_jobs;
         DROP TABLE library_views;
         PRAGMA user_version = 6;",
    ).unwrap();
    drop(conn);
    let nb = Workshop::open(dir.path()).unwrap();
    assert!(nb.page_by_title("Codex").unwrap().is_none());
    assert!(nb.page(&id(1)).unwrap().rows[0].manual_types.is_empty());
    let conn = rusqlite::Connection::open(dir.path().join(tessera_core::DATABASE_FILE)).unwrap();
    let titles = conn
        .prepare("SELECT title, manual FROM memberships WHERE block_id = ?1 ORDER BY title")
        .unwrap()
        .query_map([id(10)], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(titles, vec![("Long Title".into(), 0)]);
}

#[test]
fn provisional_tag_pages_follow_saved_prefixes_and_emit_normal_deletions() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(&mut nb, vec![page(1, "Notes"), insert(10, 1, "#p")]);
    for (revision, title) in [(1, "ph"), (2, "phi"), (3, "phil"), (4, "")] {
        let previous: Vec<_> = nb
            .complete("p", 100)
            .unwrap()
            .into_iter()
            .map(|completion| completion.block)
            .filter(|b| b.kind == BlockKind::Page)
            .collect();
        assert_eq!(previous.len(), 1);
        let previous = &previous[0];
        let text = if title.is_empty() {
            String::new()
        } else {
            format!("#{title}")
        };
        let committed = apply(&mut nb, vec![edit(10, revision, &text)]);
        assert!(nb.block(&previous.id).is_err());
        assert_eq!(committed.deletions.len(), 1);
        assert_eq!(committed.removed, vec![previous.id.clone()]);
        assert!(committed.revisions.contains(&Revision {
            id: previous.id.clone(),
            revision: 2
        }));
        let event = nb.changes_since(committed.seq - 1, 1).unwrap().remove(0);
        assert_eq!(event.removed, vec![previous.id.clone()]);
        assert!(event.restructured_pages.contains(&previous.id));
        assert_eq!(
            nb.complete("p", 100)
                .unwrap()
                .iter()
                .filter(|b| b.block.kind == BlockKind::Page)
                .map(|b| b.block.text.as_str())
                .collect::<Vec<_>>(),
            if title.is_empty() {
                vec![]
            } else {
                vec![title]
            }
        );
    }
}

#[test]
fn provisional_pages_count_shared_manual_and_live_link_uses() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            insert(10, 1, "#shared"),
            insert(11, 1, "#shared"),
        ],
    );
    let shared = nb.page_by_title("shared").unwrap().unwrap();
    apply(&mut nb, vec![edit(10, 1, "")]);
    assert!(nb.block(&shared.id).is_ok());
    apply(
        &mut nb,
        vec![
            Operation::AddType {
                id: id(10),
                base_revision: 2,
                title: "shared".into(),
            },
            delete(11, 1),
        ],
    );
    assert!(nb.block(&shared.id).is_ok());
    apply(
        &mut nb,
        vec![
            insert(12, 1, &format!("[[{}]]", shared.id)),
            Operation::RemoveType {
                id: id(10),
                base_revision: 3,
                title: "shared".into(),
            },
        ],
    );
    assert!(nb.block(&shared.id).is_ok());
    apply(&mut nb, vec![delete(12, 1)]);
    assert!(nb.block(&shared.id).is_err());
    apply(
        &mut nb,
        vec![Operation::AddType {
            id: id(10),
            base_revision: 4,
            title: "manual".into(),
        }],
    );
    let manual = nb.page_by_title("manual").unwrap().unwrap();
    apply(
        &mut nb,
        vec![Operation::RemoveType {
            id: id(10),
            base_revision: 5,
            title: "manual".into(),
        }],
    );
    assert!(nb.block(&manual.id).is_err());
}

#[test]
fn provisional_pages_with_authored_claims_and_explicit_pages_survive() {
    use tessera_core::{FieldKind, TaskState};
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            page(2, "Explicit"),
            page(3, "Category"),
            insert(10, 1, "#edited #children #typed #template #task #Explicit"),
        ],
    );
    let target = |name: &str| nb.page_by_title(name).unwrap().unwrap().id;
    let edited = target("edited");
    let children = target("children");
    let typed = target("typed");
    let template = target("template");
    let task = target("task");
    // The built-in Task page has already received its six-field template.
    let task_revision = nb.block(&task).unwrap().revision;
    let fields = nb.fields().unwrap().page_id;
    apply(
        &mut nb,
        vec![
            Operation::EditText {
                id: edited.clone(),
                base_revision: 1,
                text: "Renamed".into(),
            },
            Operation::Insert {
                id: id(20),
                parent_id: children.clone(),
                after: None,
                text: "Child".into(),
                heading: None,
            },
            Operation::AddType {
                id: typed.clone(),
                base_revision: 1,
                title: "Category".into(),
            },
            Operation::Insert {
                id: id(21),
                parent_id: fields,
                after: None,
                text: "Field".into(),
                heading: None,
            },
            Operation::SetFieldKind {
                id: id(21),
                base_revision: 1,
                kind: FieldKind::Text,
            },
            Operation::SetTypeFields {
                type_id: template.clone(),
                base_revision: 1,
                fields: vec![id(21)],
            },
            Operation::SetTask {
                id: task.clone(),
                base_revision: task_revision,
                task: Some(TaskState::default()),
            },
        ],
    );
    let revision = nb.block(&id(10)).unwrap().revision;
    apply(&mut nb, vec![edit(10, revision, "")]);
    for id in [edited, children, typed, template, task, id(2)] {
        assert!(nb.block(&id).is_ok(), "{id} was claimed");
    }
}

#[test]
fn provisional_pages_named_by_saved_queries_survive() {
    use tessera_core::{CardQuery, Query, TaskQuery, library::LibraryQuery};
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(
        &mut nb,
        vec![
            page(1, "Notes"),
            insert(10, 1, "#view #deck #tasks #title #library #Éthique"),
        ],
    );
    let query = |name: &str| Query {
        r#type: Some(nb.page_by_title(name).unwrap().unwrap().id),
        text: None,
        filters: vec![],
        sort: vec![],
        limit: None,
        offset: 0,
        ..Default::default()
    };
    let view = query("view");
    let deck = query("deck");
    let tasks = query("tasks");
    apply(
        &mut nb,
        vec![
            Operation::SaveView {
                id: id(20),
                base_revision: None,
                name: "View".into(),
                query: view,
            },
            Operation::SaveDeck {
                id: id(21),
                base_revision: None,
                name: "Deck".into(),
                query: CardQuery {
                    source: Some(deck),
                    ..Default::default()
                },
            },
            Operation::SaveTaskView {
                id: id(22),
                base_revision: None,
                name: "Tasks".into(),
                query: TaskQuery {
                    source: Some(tasks),
                    filter: Default::default(),
                    context_date: "2026-10-10".into(),
                    limit: None,
                },
            },
            Operation::SaveView {
                id: id(23),
                base_revision: None,
                name: "Title".into(),
                query: Query {
                    r#type: None,
                    text: Some("#title ÉTHIQUE".into()),
                    filters: vec![],
                    sort: vec![],
                    limit: None,
                    offset: 0,
                    ..Default::default()
                },
            },
            Operation::SaveLibraryView {
                id: id(24),
                base_revision: None,
                name: "Library".into(),
                query: LibraryQuery {
                    text: Some("library".into()),
                    ..Default::default()
                },
            },
            edit(10, 1, ""),
        ],
    );
    for title in ["view", "deck", "tasks", "title", "library", "Éthique"] {
        assert!(
            nb.page_by_title(title).unwrap().is_some(),
            "{title} is named by a query"
        );
    }
}

#[test]
fn provisional_cleanup_does_not_backfill_existing_pages_on_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(&mut nb, vec![page(1, "Notes"), insert(10, 1, "#legacy")]);
    drop(nb);
    let conn = rusqlite::Connection::open(dir.path().join(tessera_core::DATABASE_FILE)).unwrap();
    common::restore_authored_search(&conn);
    common::restore_pre_spreads(&conn);
    common::restore_pre_relations(&conn);
    conn.execute_batch(
        "DROP TABLE type_presentation;
         DROP TABLE subject_criteria;
         DROP TABLE editor_events;
         ALTER TABLE sync_conflicts DROP COLUMN settled_at;
         ALTER TABLE sync_hub DROP COLUMN key; ALTER TABLE sync_hub DROP COLUMN hub_name;
         ALTER TABLE sync_hub DROP COLUMN device_name; ALTER TABLE sync_hub DROP COLUMN synced_at;
         ALTER TABLE sync_replicas DROP COLUMN paired_device; DROP TABLE sync_devices;
         ALTER TABLE sync_replicas DROP COLUMN retired_at;
         DROP INDEX field_values_entry; DROP INDEX field_values_value; DROP INDEX type_fields_field;
         DROP INDEX questions_accepted; DROP INDEX ingest_jobs_target;
         DROP TABLE sync_pins;
         DROP INDEX reading_positions_sync; DROP INDEX highlight_surfacings_sync;
         ALTER TABLE reading_positions DROP COLUMN hlc; ALTER TABLE reading_positions DROP COLUMN device;
         ALTER TABLE reading_positions DROP COLUMN sync_seq; ALTER TABLE highlight_surfacings DROP COLUMN hlc;
         ALTER TABLE highlight_surfacings DROP COLUMN device; ALTER TABLE highlight_surfacings DROP COLUMN sync_seq;
         DROP TRIGGER blocks_search_delete;
         DROP TABLE sync_replicas; DROP TABLE change_patches; DROP TABLE sync_hub;
         DROP TABLE sync_pending; DROP TABLE id_aliases; DROP TABLE sync_conflicts;
         DROP TABLE replica;
         DROP INDEX changes_change_id;
         ALTER TABLE changes DROP COLUMN change_id;
         ALTER TABLE changes DROP COLUMN origin;
         DROP TABLE IF EXISTS provisional_pages;
         DROP TABLE field_targets;
         DROP TABLE card_templates;
         DROP INDEX card_units_template;
         DROP VIEW effective_review_events;
         DROP TABLE review_undos;
         DROP TABLE quotes;
         DROP INDEX review_events_unordered;
         DROP INDEX review_events_card_order;
         DROP INDEX review_events_session_order;
         ALTER TABLE review_events DROP COLUMN event_order;
         ALTER TABLE card_units DROP COLUMN held;
         ALTER TABLE fields DROP COLUMN hide;
         PRAGMA user_version = 20;",
    )
    .unwrap();
    drop(conn);
    let mut nb = Workshop::open(dir.path()).unwrap();
    apply(&mut nb, vec![edit(10, 1, "")]);
    assert!(nb.page_by_title("legacy").unwrap().is_some());
}
