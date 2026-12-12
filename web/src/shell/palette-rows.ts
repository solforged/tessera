import type { Block, BlockInPage, PageView, Subtree } from '../api/types';
import type { TreeRow } from '../outline/BlockTree';

export type SearchHit = BlockInPage & { alias?: string | null };
export type SearchEntry = { kind: 'hit'; hit: SearchHit } | { kind: 'more'; page: Block; count: number };

/** Title hits lead, then prose matches; definition pages follow all content. */
export function paletteRows(
  hits: readonly SearchHit[],
  query: string,
  pageId?: string,
  definitionPages?: ReadonlySet<string>,
): SearchEntry[] {
  const needle = query.trim().toLocaleLowerCase();
  const ranked = hits
    .map(hit => {
      const text = hit.block.text.toLocaleLowerCase();
      const urlOnly =
        !!needle && text.includes(needle) && !text.replace(/https?:\/\/[^\s<>"'`]+/g, ' ').includes(needle);
      return { hit, urlOnly };
    })
    .sort((a, b) => Number(a.urlOnly) - Number(b.urlOnly));
  if (pageId)
    return ranked
      .filter(({ hit }) => hit.page.id === pageId && hit.block.id !== pageId)
      .map(({ hit }) => ({ kind: 'hit', hit }));
  const result: SearchEntry[] = [];
  const groups = new Map<string, SearchHit[]>();
  for (const { hit } of ranked) {
    if (hit.block.id === hit.page.id) {
      result.push({ kind: 'hit', hit });
      continue;
    }
    const group = groups.get(hit.page.id);
    if (group) group.push(hit);
    else groups.set(hit.page.id, [hit]);
  }
  for (const group of groups.values()) {
    for (const hit of group.slice(0, 2)) result.push({ kind: 'hit', hit });
    if (group.length > 2) result.push({ kind: 'more', page: group[0]!.page, count: group.length - 2 });
  }
  return definitionPages
    ? result.sort(
        (a, b) =>
          Number(definitionPages.has(a.kind === 'hit' ? a.hit.page.id : a.page.id)) -
          Number(definitionPages.has(b.kind === 'hit' ? b.hit.page.id : b.page.id)),
      )
    : result;
}

/** Preview matches use the same Unicode search terms; source snippets already carry structured matches. */
export function findMatchSegments(text: string, query: string) {
  const terms = query.match(/[\p{L}\p{N}_]+/gu) ?? [];
  if (!terms.length) return [{ text, match: false }];
  const pattern = new RegExp(`(${terms.sort((a, b) => b.length - a.length).join('|')})`, 'giu');
  return text
    .split(pattern)
    .filter(Boolean)
    .map(part => ({ text: part, match: terms.some(term => part.toLocaleLowerCase() === term.toLocaleLowerCase()) }));
}

/** What a preview reads of a note: its title block and the rows below it, depth 0 for the root's children. */
export type PreviewPage = Pick<PageView, 'root' | 'rows'>;

/** A note's own preview shows only the lines it opens with, so this many leading rows stand in for the whole note. */
export const OPENING_ROWS = 200;

/** Rows a block preview keeps before the hit and after it (its own children first), and the nearest ancestors above. */
const CONTEXT_BEFORE = 16;
const CONTEXT_AFTER = 24;
const CONTEXT_ANCESTORS = 12;

/**
 * A hit with its ancestors dimmed and the rows that surround it in note order, never the whole note, so a note of any
 * size previews in a fixed number of rows. A `gap` row marks each run of rows left out. Undefined when the note no
 * longer holds the block.
 */
export function previewRows<B extends { id: string }>(
  rows: readonly { block: B; depth: number }[],
  targetId: string,
): { rows: TreeRow[]; blocks: Map<string, B> } | undefined {
  const at = rows.findIndex(row => row.block.id === targetId);
  if (at < 0) return undefined;
  // Rows are in preorder, so an ancestor is the nearest earlier row that is shallower than the one below it.
  const ancestors = new Set<number>();
  for (let index = at - 1, depth = rows[at]!.depth; index >= 0 && depth > 0; index--) {
    const row = rows[index]!;
    if (row.depth < depth) {
      ancestors.add(index);
      depth = row.depth;
    }
  }
  const start = Math.max(0, at - CONTEXT_BEFORE);
  // Ancestors above the window stay as the path down to the hit, the nearest ones when the nesting is absurdly deep.
  const shown = [...ancestors]
    .filter(index => index < start)
    .slice(0, CONTEXT_ANCESTORS)
    .reverse();
  for (let index = start, end = Math.min(rows.length, at + CONTEXT_AFTER + 1); index < end; index++) shown.push(index);
  const result: TreeRow[] = [];
  const blocks = new Map<string, B>();
  let previous = -1;
  for (const index of shown) {
    const row = rows[index]!;
    if (index > previous + 1) result.push({ id: `gap:${index}`, depth: row.depth, role: 'gap' });
    result.push({
      id: row.block.id,
      depth: row.depth,
      role: index === at ? 'focus' : ancestors.has(index) ? 'context' : 'body',
    });
    blocks.set(row.block.id, row.block);
    previous = index;
  }
  if (previous + 1 < rows.length) result.push({ id: `gap:${rows.length}`, depth: rows[previous]!.depth, role: 'gap' });
  return { rows: result, blocks };
}

/** A block's subtree read as a note: the first row is the note's title block, the rest sit below it at depth 0. */
export function openingPage(tree: Pick<Subtree, 'rows'>): PreviewPage {
  return {
    root: tree.rows[0]!.block,
    rows: tree.rows.slice(1).map(row => ({ ...row, depth: row.depth - 1 })),
  };
}

/** The part of a result entry that decides what its preview shows. */
export type PreviewEntry =
  | { kind: 'hit'; hit: { block: { id: string }; page: { id: string } } }
  | { kind: 'more'; page: { id: string } }
  | { kind: 'passage'; hit: { snapshot_id: string; passage: { id: string } } }
  | { kind: 'highlight'; row: { citation: { id: string } } }
  | { kind: 'command' | 'create' };

/**
 * What an entry previews, stable while the list is rebuilt around the same result: a new entry object for the same
 * block, note, passage or highlight is not a new preview. Entries with nothing to preview have no key.
 */
export function previewKey(entry: PreviewEntry | undefined): string | undefined {
  if (!entry) return undefined;
  if (entry.kind === 'hit')
    return entry.hit.block.id === entry.hit.page.id
      ? `page:${entry.hit.page.id}`
      : `block:${entry.hit.page.id}:${entry.hit.block.id}`;
  if (entry.kind === 'more') return `page:${entry.page.id}`;
  if (entry.kind === 'passage') return `passage:${entry.hit.snapshot_id}:${entry.hit.passage.id}`;
  if (entry.kind === 'highlight') return `highlight:${entry.row.citation.id}`;
  return undefined;
}

/**
 * Reads shared by their callers: one read for each key at the current revision, from the first request until the
 * revision moves on or another read settles. A caller that aborts leaves the read to the others, and the last one out
 * cancels it unless a caller joins in the same turn, as a selection moving to another result of the same note does,
 * so a read nobody waits for stops. A failed or cancelled read is not kept, and a read begun at an older revision is
 * never served to a newer one.
 */
export function createSharedReads<T>(revision: () => number) {
  type Flight = { promise: Promise<T>; controller: AbortController; holds: number };
  const flights = new Map<string, Flight>();
  let settled: { revision: number; key: string; value: T } | undefined;
  return (key: string, start: (signal: AbortSignal) => Promise<T>, signal?: AbortSignal): Promise<T> => {
    if (signal?.aborted) return Promise.reject(signal.reason);
    const now = revision();
    if (settled && settled.revision !== now) settled = undefined;
    if (settled?.key === key) return Promise.resolve(settled.value);
    const id = `${now}\u0000${key}`;
    let flight = flights.get(id);
    if (!flight) {
      const controller = new AbortController();
      const promise = start(controller.signal).then(
        value => {
          if (flights.get(id) === created) {
            flights.delete(id);
            if (revision() === now) settled = { revision: now, key, value };
          }
          return value;
        },
        reason => {
          if (flights.get(id) === created) flights.delete(id);
          throw reason;
        },
      );
      const created: Flight = { promise, controller, holds: 0 };
      flights.set(id, created);
      flight = created;
    }
    const shared = flight;
    shared.holds++;
    return new Promise<T>((resolve, reject) => {
      let held = true;
      const release = () => {
        if (!held) return;
        held = false;
        signal?.removeEventListener('abort', leave);
        // The caller replacing this one arrives in the same turn, so cancel only if nobody has joined by the next.
        if (--shared.holds === 0)
          queueMicrotask(() => {
            if (shared.holds === 0 && flights.get(id) === shared) {
              flights.delete(id);
              shared.controller.abort();
            }
          });
      };
      const leave = () => {
        release();
        reject(signal!.reason);
      };
      signal?.addEventListener('abort', leave, { once: true });
      shared.promise.then(
        value => {
          release();
          resolve(value);
        },
        reason => {
          release();
          reject(reason);
        },
      );
    });
  };
}
