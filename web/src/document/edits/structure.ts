import { newTask } from '../../model/tasks';
import { treeMoves } from '../outline-mechanics';
import type { TreeCommand } from '../outline-mechanics';
import { sameState } from '../types';
import type { Edit } from '../contract';
import type { DocumentInternals } from './internals';
import type { EditSession } from './session';

export function editKeptCopy(
  doc: DocumentInternals,
  session: EditSession,
  edit: Extract<Edit, { kind: 'keptCopy' }>,
): void {
  const { actions } = session;
  const block = doc.snapshot(edit.id);
  const copy = block.kept_copy;
  if (!copy) throw new Error('This note is not a kept copy.');
  if (edit.choice === 'both') {
    actions.push({ kind: 'settleSyncCopy', id: edit.id, settled: true, copy });
  } else {
    doc.guardHide(edit.id);
    if (edit.choice === 'use') {
      if (!doc.block(copy.of)) throw new Error('The original is not on this note. Both versions are unchanged.');
      actions.push({ kind: 'text', id: copy.of, text: block.text });
    }
    actions.push({ kind: 'delete', id: edit.id });
  }
}

export function editArchive(
  doc: DocumentInternals,
  session: EditSession,
  edit: Extract<Edit, { kind: 'archive' }>,
): void {
  const { actions } = session;
  const targets = 'ids' in edit ? edit.ids : [edit.id];
  for (const id of new Set(targets)) {
    const block = doc.snapshot(id);
    if (block.archived === edit.archived) continue;
    if (edit.archived) doc.guardHide(id);
    actions.push({ kind: 'archive', id, archived: edit.archived });
  }
}

export function editInsert(
  doc: DocumentInternals,
  session: EditSession,
  edit: Extract<Edit, { kind: 'insert' }>,
): void {
  const { zoomRoot } = edit;
  let { parentId, after } = edit;
  if (zoomRoot) {
    if (after === zoomRoot && parentId === doc.outline.parentOf(zoomRoot)) {
      parentId = zoomRoot;
      after = null;
    }
    const start = doc.outline.indexOf(zoomRoot);
    const parent = doc.outline.indexOf(parentId);
    if (
      start < 0 ||
      parent < start ||
      parent >= doc.outline.subtreeEnd(start) ||
      (after !== null && doc.outline.parentOf(after) !== parentId)
    )
      throw new Error('Zoom out to insert a note here.');
  }
  session.caret = { id: session.insert(parentId, after, edit.text ?? '', null, edit.quote), offset: 0 };
}

export function editDelete(
  doc: DocumentInternals,
  session: EditSession,
  edit: Extract<Edit, { kind: 'delete' }>,
): void {
  const { actions } = session;
  const roots = session.selected(edit.ids);
  let removed = 0;
  for (const id of roots) {
    doc.guardHide(id);
    actions.push({ kind: 'delete', id });
    const at = doc.outline.indexOf(id);
    removed += doc.outline.subtreeEnd(at) - at;
  }
  session.caret =
    removed && removed === doc.outline.size() ? { id: session.insert(doc.pageId, null, ''), offset: 0 } : null;
}

export function editMoveTo(
  _doc: DocumentInternals,
  session: EditSession,
  edit: Extract<Edit, { kind: 'moveTo' }>,
): void {
  session.move(session.selected(edit.ids), edit.parentId, edit.after);
}

/** Runs a tree command on a selection's roots; where `treeMoves` plans nothing, the command is unavailable in menus. */
function rearrange(
  doc: DocumentInternals,
  session: EditSession,
  command: TreeCommand,
  edit: { ids: string[]; zoomRoot?: string | null },
) {
  const ids = session.selected(edit.ids, edit.zoomRoot);
  const { moves } = treeMoves(doc, command, ids, edit.zoomRoot);
  for (const move of moves) session.move(move.ids, move.parentId, move.after);
  return { ids, moves };
}

export function editIndent(
  doc: DocumentInternals,
  session: EditSession,
  edit: Extract<Edit, { kind: 'indent' }>,
): void {
  rearrange(doc, session, 'indent', edit);
}

export function editOutdent(
  doc: DocumentInternals,
  session: EditSession,
  edit: Extract<Edit, { kind: 'outdent' }>,
): void {
  const { actions } = session;
  const { ids, moves } = rearrange(doc, session, 'outdent', edit);
  // An empty todo that Enter continued leaves the task list with its indent: below a plain line it becomes a plain line.
  const only = ids.length === 1 ? doc.snapshot(ids[0]!) : null;
  const task = only && doc.block(only.id)?.task;
  if (
    only &&
    moves.length &&
    task &&
    !only.text &&
    !doc.outline.children(only.id).length &&
    !doc.block(doc.outline.parentOf(only.id))?.task &&
    sameState(task, newTask('todo'))
  )
    actions.push({
      kind: 'task',
      id: only.id,
      value: null,
      previous: doc.capabilities(only.id).task,
      baseRevision: only.revision,
    });
}

export function editMove(doc: DocumentInternals, session: EditSession, edit: Extract<Edit, { kind: 'move' }>): void {
  rearrange(doc, session, edit.direction, edit);
}
