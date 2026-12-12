import type { Citation, Mark, Passage, PassagePoint, ReadingPosition, SnippetPart } from '../api/types';
import type { ReaderViewState } from '../core/contract';

export type PlaceStorage = Pick<Storage, 'getItem' | 'setItem'>;
/** One record per snapshot: the acknowledged write (`updatedAt`), or a write sent and not yet acknowledged (`pending`). */
type PlaceRecord = { ordinal: number; character?: number } & (
  | { pending: true; updatedAt?: never }
  | { pending?: false; updatedAt: number }
);
const placeKey = (snapshotId: string) => `tessera.reader.place.${snapshotId}`;
const validCharacter = (value: unknown): number | undefined =>
  typeof value === 'number' && Number.isInteger(value) && value > 0 ? value : undefined;

function storedPlace(snapshotId: string, storage?: PlaceStorage): PlaceRecord | null {
  try {
    const value: unknown = JSON.parse((storage ?? localStorage).getItem(placeKey(snapshotId)) ?? 'null');
    const record = value as { ordinal?: unknown; updatedAt?: unknown; pending?: unknown; character?: unknown } | null;
    if (typeof record?.ordinal !== 'number' || !Number.isInteger(record.ordinal)) return null;
    const character = validCharacter(record.character);
    if (record.pending === true) return { ordinal: record.ordinal, pending: true, character };
    return typeof record.updatedAt === 'number'
      ? { ordinal: record.ordinal, updatedAt: record.updatedAt, character }
      : null;
  } catch {
    return null;
  }
}

function writePlace(snapshotId: string, record: PlaceRecord, storage?: PlaceStorage) {
  try {
    (storage ?? localStorage).setItem(placeKey(snapshotId), JSON.stringify(record));
  } catch {
    /* The refinement is then lost; the passage still opens. */
  }
}

/** Mark a write as sent, before its acknowledgement: a reload can cut the reply off. */
export function sendingPlace(
  snapshotId: string,
  written: { ordinal: number; character?: number },
  storage?: PlaceStorage,
): void {
  writePlace(
    snapshotId,
    { ordinal: written.ordinal, pending: true, character: validCharacter(written.character) },
    storage,
  );
}

/**
 * The service's reading position names a passage only. This device keeps the character the reader was at, tied to the
 * write the service acknowledged: an acknowledgement older than the one kept is a stale reply and is ignored, as is
 * one for another passage while a later write is still unacknowledged.
 */
export function rememberPlace(
  snapshotId: string,
  written: { ordinal: number; character?: number },
  acknowledged: ReadingPosition,
  storage?: PlaceStorage,
): void {
  if (acknowledged.snapshot_id !== snapshotId || acknowledged.passage_ordinal !== written.ordinal) return;
  const kept = storedPlace(snapshotId, storage);
  const character = validCharacter(written.character);
  // A reply to an earlier write must not stand over a later one still in flight, nor over a newer acknowledgement.
  if (kept?.pending) {
    if (kept.ordinal !== written.ordinal || kept.character !== character) return;
  } else if (kept && kept.updatedAt > acknowledged.updated_at) return;
  writePlace(snapshotId, { ordinal: written.ordinal, updatedAt: acknowledged.updated_at, character }, storage);
}

/** The character kept for exactly this acknowledged position; any other position, newer or not, has none. */
export function recallPlace(
  snapshotId: string,
  position: ReadingPosition | null,
  storage?: PlaceStorage,
): number | undefined {
  if (position?.snapshot_id !== snapshotId) return undefined;
  const kept = storedPlace(snapshotId, storage);
  return kept && kept.ordinal === position.passage_ordinal && kept.updatedAt === position.updated_at
    ? kept.character
    : undefined;
}

/**
 * A write cut off before its acknowledgement (a reload) is still pending here. When the pane restored exactly that
 * passage and character and the service holds that passage, bind it to the service's position. Nothing else is
 * inferred: an acknowledged record is never revived and no record is made from a pane alone.
 */
export function adoptPlace(
  snapshotId: string,
  view: Pick<ReaderViewState, 'ordinal' | 'character'>,
  position: ReadingPosition | null,
  storage?: PlaceStorage,
): void {
  const character = validCharacter(view.character);
  if (!character || position?.snapshot_id !== snapshotId || position.passage_ordinal !== view.ordinal) return;
  const kept = storedPlace(snapshotId, storage);
  if (kept?.pending && kept.ordinal === view.ordinal && kept.character === character)
    writePlace(snapshotId, { ordinal: view.ordinal, updatedAt: position.updated_at, character }, storage);
}

/** Where the reader opens: the pane's own last view, else the service's position with this device's refinement, else the start. */
export function openingPoint(
  view: Pick<ReaderViewState, 'ordinal' | 'offset' | 'character'>,
  snapshotId: string,
  position: ReadingPosition | null,
  storage?: PlaceStorage,
): { ordinal: number; offset: number; character?: number } {
  if (view.ordinal >= 0) {
    const character = validCharacter(view.character);
    return { ordinal: view.ordinal, offset: view.offset, ...(character ? { character } : {}) };
  }
  if (position?.snapshot_id !== snapshotId) return { ordinal: 0, offset: 0 };
  const character = recallPlace(snapshotId, position, storage);
  return { ordinal: position.passage_ordinal, offset: 0, ...(character ? { character } : {}) };
}

export interface PassageSelection {
  start: PassagePoint;
  end: PassagePoint;
  first: number;
  last: number;
  quote: string;
  locator: string;
  blockedReason?: string;
}
export interface CitationRange {
  citation: Citation;
  start: number;
  end: number;
}
/** A stretch of a passage's text. */
export interface MatchRange {
  start: number;
  end: number;
}
/** The search match Find landed on, flashed in the text for a moment: a range, not a highlight. */
export interface FoundRange extends MatchRange {
  passageId: string;
}
export interface TextSegment {
  start: number;
  end: number;
  text: string;
  marks: Mark[];
  citations: Citation[];
  flash: boolean;
  /** Inside the search match being flashed. */
  found: boolean;
}

/** Endpoints and string slices are UTF-16 throughout, just like the service. */
export function selectedPassages(
  anchor: PassagePoint,
  focus: PassagePoint,
  passages: readonly Passage[],
  hidden?: ReadonlySet<number>,
): PassageSelection | null {
  const byId = new Map(passages.map(passage => [passage.id, passage]));
  const a = byId.get(anchor.passage_id),
    b = byId.get(focus.passage_id);
  if (!a || !b) return null;
  const backwards = a.ordinal > b.ordinal || (a.ordinal === b.ordinal && anchor.offset > focus.offset);
  const start = { ...(backwards ? focus : anchor) },
    end = { ...(backwards ? anchor : focus) };
  let first = backwards ? b : a,
    last = backwards ? a : b;
  if (
    start.offset < 0 ||
    start.offset > first.text.length ||
    end.offset < 0 ||
    end.offset > last.text.length ||
    (first === last && start.offset === end.offset)
  )
    return null;
  const between = passages
    .filter(p => p.ordinal >= first.ordinal && p.ordinal <= last.ordinal)
    .sort((x, y) => x.ordinal - y.ordinal);
  if (between.length !== last.ordinal - first.ordinal + 1 || hidden?.has(first.ordinal) || hidden?.has(last.ordinal))
    return null;
  const selected = hidden ? between.filter(passage => !hidden.has(passage.ordinal)) : between;
  const wordBefore = (text: string, offset: number) =>
    text.slice(0, offset).match(/[\p{L}\p{N}'’]+$/u)?.[0].length ?? 0;
  const wordAfter = (text: string, offset: number) => text.slice(offset).match(/^[\p{L}\p{N}'’]+/u)?.[0].length ?? 0;
  // DOM offsets are UTF-16 and may even bisect a supplementary letter.
  if (
    /[\uDC00-\uDFFF]/u.test(first.text[start.offset] ?? '') &&
    /[\uD800-\uDBFF]/u.test(first.text[start.offset - 1] ?? '')
  )
    start.offset--;
  if (/[\uDC00-\uDFFF]/u.test(last.text[end.offset] ?? '') && /[\uD800-\uDBFF]/u.test(last.text[end.offset - 1] ?? ''))
    end.offset++;
  if (wordAfter(first.text, start.offset)) start.offset -= wordBefore(first.text, start.offset);
  if (wordBefore(last.text, end.offset)) end.offset += wordAfter(last.text, end.offset);
  let left = 0,
    right = selected.length - 1;
  while (left <= right) {
    first = selected[left]!;
    const stop = left === right ? end.offset : first.text.length;
    start.offset += first.text.slice(start.offset, stop).match(/^[\s,;:]+/u)?.[0].length ?? 0;
    if (start.offset < stop || left === right) break;
    first = selected[++left]!;
    start.passage_id = first.id;
    start.offset = 0;
  }
  while (right >= left) {
    last = selected[right]!;
    const from = left === right ? start.offset : 0;
    end.offset -= last.text.slice(from, end.offset).match(/[\s,;:]+$/u)?.[0].length ?? 0;
    if (end.offset > from || left === right) break;
    last = selected[--right]!;
    end.passage_id = last.id;
    end.offset = last.text.length;
  }
  const quote = selected
    .slice(left, right + 1)
    .map(p =>
      p.text.slice(p.id === start.passage_id ? start.offset : 0, p.id === end.passage_id ? end.offset : p.text.length),
    )
    .join('\n\n');
  return /[^\p{P}\s]/u.test(quote)
    ? {
        start,
        end,
        first: first.ordinal,
        last: last.ordinal,
        quote,
        locator: first.locator,
        ...(between.some(passage => hidden?.has(passage.ordinal))
          ? { blockedReason: 'Selection crosses a hidden heading. Highlight each side separately.' }
          : {}),
      }
    : null;
}

export function citationRange(
  passage: Passage,
  citation: Citation,
  ordinals: ReadonlyMap<string, number>,
): CitationRange | null {
  const first = ordinals.get(citation.start.passage_id),
    last = ordinals.get(citation.end.passage_id);
  if (first === undefined || last === undefined || passage.ordinal < first || passage.ordinal > last) return null;
  const start = passage.ordinal === first ? citation.start.offset : 0;
  const end = passage.ordinal === last ? citation.end.offset : passage.text.length;
  return end > start ? { citation, start, end } : null;
}

/** What `snippet()` puts where its window stops short of the passage's start or end (`search_passages`). */
const SNIPPET_ELLIPSIS = ' … ';

/**
 * Where a hit's matched words lie in its passage. The service sends a snippet, not offsets: a window of the passage's
 * own text, with an ellipsis where it stops short of either end. Find the window in the text and place each match by
 * its distance into it, so the same word elsewhere in a long passage is not mistaken for the match. Offsets are
 * UTF-16, like the text's own, and nothing is case-folded or normalised on the way, so they cannot drift.
 */
export function matchRanges(text: string, parts: readonly SnippetPart[]): MatchRange[] {
  const snippet = parts.map(part => part.text).join('');
  const lead = snippet.startsWith(SNIPPET_ELLIPSIS) ? SNIPPET_ELLIPSIS.length : 0,
    trail = snippet.endsWith(SNIPPET_ELLIPSIS) ? SNIPPET_ELLIPSIS.length : 0;
  // The passage may itself begin or end with an ellipsis: an end the window is not found without is text.
  for (const from of new Set([lead, 0]))
    for (const to of new Set([snippet.length - trail, snippet.length])) {
      const at = to > from ? text.indexOf(snippet.slice(from, to)) : -1;
      if (at < 0) continue;
      const ranges: MatchRange[] = [];
      let offset = 0;
      for (const part of parts) {
        const start = offset;
        offset += part.text.length;
        if (part.match && start >= from && offset <= to)
          ranges.push({ start: at + start - from, end: at + offset - from });
      }
      return ranges;
    }
  return [];
}

/** Split at every boundary so crossing marks and citations preserve the text once. */
export function passageSegments(
  passage: Passage,
  ranges: readonly CitationRange[],
  flashId: string | null,
  found: FoundRange | null = null,
): TextSegment[] {
  const match = found?.passageId === passage.id ? found : null;
  const boundaries = new Set([0, passage.text.length]);
  for (const range of [...passage.marks, ...ranges, ...(match ? [match] : [])]) {
    boundaries.add(Math.max(0, Math.min(passage.text.length, range.start)));
    boundaries.add(Math.max(0, Math.min(passage.text.length, range.end)));
  }
  const edges = [...boundaries].sort((a, b) => a - b);
  return edges.slice(0, -1).map((start, index) => {
    const end = edges[index + 1]!;
    const citations = ranges.filter(range => range.start <= start && range.end >= end).map(range => range.citation);
    return {
      start,
      end,
      text: passage.text.slice(start, end),
      marks: passage.marks.filter(mark => mark.start <= start && mark.end >= end),
      citations,
      flash: citations.some(citation => citation.id === flashId),
      found: !!match && match.start <= start && match.end >= end,
    };
  });
}

/** Count only text nodes; wrappers for marks, links and tints add no offsets. */
export function passagePoint(root: HTMLElement, node: Node, offset: number): PassagePoint | null {
  if (!root.contains(node)) return null;
  let total = 0,
    found = false;
  const walk = (current: Node) => {
    if (found) return;
    if (current === node) {
      if (current.nodeType === Node.TEXT_NODE) total += Math.min(offset, current.textContent?.length ?? 0);
      else for (const child of Array.from(current.childNodes).slice(0, offset)) total += child.textContent?.length ?? 0;
      found = true;
    } else if (current.nodeType === Node.TEXT_NODE) total += current.textContent?.length ?? 0;
    else for (const child of current.childNodes) walk(child);
  };
  walk(root);
  return found && root.dataset.passageId ? { passage_id: root.dataset.passageId, offset: total } : null;
}

/** Invert passagePoint without counting element wrappers as text. */
export function passageNode(root: HTMLElement, offset: number): { node: Text; offset: number } | null {
  if (offset < 0) return null;
  const walker = root.ownerDocument.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  let node: Node | null;
  while ((node = walker.nextNode())) {
    const length = node.textContent?.length ?? 0;
    if (offset <= length) return { node: node as Text, offset };
    offset -= length;
  }
  return null;
}

export function selectionInPassages(
  container: HTMLElement,
  selection: Selection,
  passages: readonly Passage[],
): PassageSelection | null {
  if (selection.isCollapsed || !selection.anchorNode || !selection.focusNode) return null;
  const element = (node: Node) =>
    (node.nodeType === Node.ELEMENT_NODE ? (node as Element) : node.parentElement)?.closest<HTMLElement>(
      '[data-passage-id]',
    );
  const anchor = element(selection.anchorNode),
    focus = element(selection.focusNode);
  if (!anchor || !focus || !container.contains(anchor) || !container.contains(focus)) return null;
  const a = passagePoint(anchor, selection.anchorNode, selection.anchorOffset),
    b = passagePoint(focus, selection.focusNode, selection.focusOffset);
  const hidden = new Set(
    Array.from(container.querySelectorAll<HTMLElement>('[data-passage-id]'))
      .filter(passage => getComputedStyle(passage).display === 'none')
      .map(passage => Number(passage.dataset.ordinal)),
  );
  return a && b ? selectedPassages(a, b, passages, hidden) : null;
}
