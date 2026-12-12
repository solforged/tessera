import type { BlockState, Edit, PageDocument } from './contract';

/** The edit that drops a block's capability, one per Backspace, so a protected row can then merge as plain text. */
function capabilityRemoval({
  id,
  task,
  project,
  relation,
  position,
  spread,
  question,
  assessment,
}: BlockState): Edit | null {
  if (task) return { kind: 'task', id, value: null };
  if (project) return { kind: 'project', id, value: null };
  if (relation) return { kind: 'relation', id, value: null };
  if (position) return { kind: 'position', id, value: false };
  if (spread) return { kind: 'spread', id, value: false };
  if (question) return { kind: 'question', id, value: null };
  if (assessment) return { kind: 'assessment', id, value: null };
  return null;
}

/** Plan a row-boundary deletion using the pane's visible rows and inline fields. */
export function boundaryDeletion(
  doc: PageDocument,
  id: string,
  direction: 'backward' | 'forward',
  previousVisible: string | null = null,
  inlineFields?: ReadonlySet<string>,
  zoomRoot?: string | null,
): Edit | null {
  const block = doc.block(id);
  if (!block) return null;
  const siblings = doc.outline.children(doc.outline.parentOf(id));
  if (direction === 'forward') {
    if (id === zoomRoot) return null;
    const next = siblings[siblings.indexOf(id) + 1];
    return next ? { kind: 'merge', sourceId: next, destinationId: id } : null;
  }
  // The first inline value sits beside the field label, which Backspace must not delete into; later values merge into the value above.
  if (
    inlineFields?.has(doc.outline.parentOf(id)) &&
    (!previousVisible || doc.outline.parentOf(previousVisible) !== doc.outline.parentOf(id))
  )
    return null;
  // Merging would lose a capability or its history, so Backspace deletes an empty protected leaf and otherwise drops the capability first.
  const removal = capabilityRemoval(block);
  if ((removal || block.mergeProtected) && !block.text && !doc.outline.children(id).length)
    return { kind: 'delete', ids: [id] };
  if (removal) return removal;
  if (block.heading) return { kind: 'heading', id, level: null };
  if (siblings.indexOf(id) > 0)
    return previousVisible ? { kind: 'merge', sourceId: id, destinationId: previousVisible } : null;
  return doc.outline.depth(id) > 0 ? { kind: 'outdent', ids: [id] } : null;
}

/** What Indent, Outdent and Move up or down do to a selection's roots. */
export type TreeCommand = 'indent' | 'outdent' | 'up' | 'down';

/** `ids` become children of `parentId` after `after`, or its first children when `after` is null. */
export interface TreeMove {
  ids: string[];
  parentId: string;
  after: string | null;
}

/**
 * The moves a tree command makes on a selection's roots, in outline order, or why it makes none. Edits run the moves
 * and menus show the reason, so a command is unavailable exactly when running it would change nothing. `ids` lie in
 * the zoom root's subtree; a pane may also offer the zoom root itself, which cannot move inside its own zoom. No roots
 * mean no moves and no reason.
 */
export function treeMoves(
  doc: Pick<PageDocument, 'pageId' | 'outline'>,
  command: TreeCommand,
  ids: string[],
  zoomRoot?: string | null,
): { moves: TreeMove[]; reason?: string } {
  const { outline } = doc;
  const first = ids[0];
  if (!first) return { moves: [] };
  const blocked = (reason: string) => ({ moves: [], reason });
  if (zoomRoot && ids.includes(zoomRoot)) return blocked('Zoom out to move this note.');
  const parent = outline.parentOf(first);
  const siblings = outline.children(parent);
  if (command === 'indent') {
    const above = siblings[siblings.indexOf(first) - 1];
    if (!above) return blocked('No earlier note at this level to indent under.');
    return { moves: [{ ids, parentId: above, after: outline.children(above).at(-1) ?? null }] };
  }
  if (command === 'outdent') {
    const groups = new Map<string, string[]>();
    for (const id of ids) {
      const owner = outline.parentOf(id);
      if (owner === doc.pageId || owner === zoomRoot) continue;
      const group = groups.get(owner) ?? [];
      group.push(id);
      groups.set(owner, group);
    }
    if (!groups.size)
      return blocked(zoomRoot ? 'Already at the top level of the zoomed note.' : 'Already at the top level.');
    return {
      moves: Array.from(groups, ([owner, roots]) => ({ ids: roots, parentId: outline.parentOf(owner), after: owner })),
    };
  }
  if (ids.some(id => outline.parentOf(id) !== parent))
    return blocked('Select notes with the same parent to move them up or down.');
  if (command === 'up') {
    const at = siblings.indexOf(first);
    return at <= 0
      ? blocked('Already first at this level.')
      : { moves: [{ ids, parentId: parent, after: siblings[at - 2] ?? null }] };
  }
  const last = siblings.indexOf(ids.at(-1)!);
  return last + 1 >= siblings.length
    ? blocked('Already last at this level.')
    : { moves: [{ ids, parentId: parent, after: siblings[last + 1]! }] };
}
