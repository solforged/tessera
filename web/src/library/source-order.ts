import { untrack } from 'solid-js';
import type { Citation, FieldDefinition } from '../api/types';
import type { BlockState, PageDocument } from '../document/contract';
import { sourceFieldName } from '../outline/source';

/** Passage first, then the offset within it. */
export function byReadingPosition(a: Pick<Citation, 'ordinal' | 'start'>, b: Pick<Citation, 'ordinal' | 'start'>) {
  return a.ordinal - b.ordinal || a.start.offset - b.start.offset;
}

/** The citation of this source that places a row: the earliest passage it quotes. */
export function sourceCitation(block: Pick<BlockState, 'citations'> | undefined, sourceId: string) {
  let found: Citation | undefined;
  for (const citation of block?.citations ?? [])
    if (citation.source_id === sourceId && (!found || byReadingPosition(citation, found) < 0)) found = citation;
  return found;
}

/** Keep each editable subtree intact while showing source fields first and highlights in reading order. */
export function sourceReadingOrder(
  doc: Pick<PageDocument, 'pageId' | 'block' | 'outline'>,
  visible: readonly string[],
  definitions: ReadonlyMap<string, FieldDefinition>,
): string[] {
  const groups: { ids: string[]; field: boolean; citation?: Citation }[] = [];
  for (const id of visible) {
    if (!groups.length || doc.outline.parentOf(id) === doc.pageId) {
      const block = doc.block(id);
      groups.push({
        ids: [id],
        // Typing in a row never reorders the page.
        field: !!block && !!untrack(() => sourceFieldName(block.text, definitions)),
        citation: sourceCitation(block, doc.pageId),
      });
    } else groups.at(-1)!.ids.push(id);
  }
  groups.sort(
    (a, b) =>
      Number(b.field) - Number(a.field) ||
      (a.citation && b.citation
        ? byReadingPosition(a.citation, b.citation)
        : Number(!!a.citation) - Number(!!b.citation)),
  );
  return groups.flatMap(group => group.ids);
}

/**
 * `rows` (the same rows as `order`, arranged some other way, such as outline order with field beds first) regrouped
 * so each top-level row and the rows beneath it follow `order`'s top-level sequence. Rows keep their order inside a group.
 */
export function inSourceOrder(
  doc: Pick<PageDocument, 'pageId' | 'outline'>,
  rows: readonly string[],
  order: readonly string[],
): string[] {
  const groups = new Map<string, string[]>();
  const rootOf = new Map<string, string>();
  let root = '';
  for (const id of order) {
    if (!groups.size || doc.outline.parentOf(id) === doc.pageId) {
      root = id;
      groups.set(id, []);
    }
    rootOf.set(id, root);
  }
  for (const id of rows) {
    const group = groups.get(rootOf.get(id) ?? '');
    if (!group) return [...rows];
    group.push(id);
  }
  return [...groups.values()].flat();
}
