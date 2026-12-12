import type {
  CrossReference,
  Filter,
  KindIndex,
  NoteEntry,
  NoteSummary,
  Operation,
  Query,
  QueryResult,
} from '../api/types';
import type { IndexViewState } from '../core/contract';
import { foldName } from '../outline/names';

export type FindingAidEntry = { kind: 'note'; note: NoteEntry } | { kind: 'see'; reference: CrossReference };

export interface FindingAidGroup {
  letter: string;
  entries: FindingAidEntry[];
  noteCount: number;
}

export interface FindingAidSnapshot {
  index: KindIndex;
  grouping: string;
  groups: (FindingAidGroup & { target?: string | null; siglum?: string | null })[];
  count: number;
}

/** Keep rows, headings and counts together until a result for the requested query arrives. */
export function settleFindingAid(
  previous: FindingAidSnapshot | undefined,
  index: KindIndex | undefined,
  query: Query,
  wholeKind: boolean,
  read?: { query: Query; result: QueryResult },
): FindingAidSnapshot | undefined {
  if (!index || (!wholeKind && read?.query !== query)) return previous;
  const result = wholeKind ? undefined : read!.result;
  const grouping = wholeKind ? 'letter' : (query.note_view?.grouping ?? 'letter');
  const ids = result && new Set(result.rows.map(row => row.block.block.id));
  const shown = ids
    ? {
        ...index,
        notes: index.notes.filter(note => ids.has(note.id)),
        see: index.see
          .map(reference => ({ ...reference, targets: reference.targets.filter(target => ids.has(target.id)) }))
          .filter(reference => reference.targets.length),
      }
    : index;
  const groups =
    grouping === 'letter'
      ? groupKindIndex(shown)
      : (result?.note_groups ?? []).map(group => {
          const members = new Set(group.note_ids);
          return {
            letter: group.title,
            target: group.target,
            siglum: group.siglum,
            noteCount: group.note_ids.length,
            entries: shown.notes.filter(note => members.has(note.id)).map(note => ({ kind: 'note' as const, note })),
          };
        });
  return { index: shown, grouping, groups, count: result?.total ?? index.notes.length };
}

/** The alphabetical whole-kind read already contains every row this query would select. */
export function wholeKindIndex(query: Query, kind: string, type: string | null): boolean {
  return (
    (!query.source || query.source === 'notes') &&
    query.note_kind === kind &&
    query.type === type &&
    (query.note_view?.grouping ?? 'letter') === 'letter' &&
    !query.text?.trim() &&
    !query.filters.length &&
    !query.sort.length &&
    !query.links?.length &&
    !query.from?.length &&
    !query.cites?.length
  );
}

/** File notes and cross-references together; apparatus counts only actual notes. */
export function groupKindIndex(index: Pick<KindIndex, 'notes' | 'see'> | undefined): FindingAidGroup[] {
  if (!index) return [];
  const entries: { key: string; tie: string; entry: FindingAidEntry }[] = [];
  for (const note of index.notes) {
    entries.push({ key: foldName(note.sort_as ?? note.title), tie: note.id, entry: { kind: 'note', note } });
  }
  for (const reference of index.see) {
    entries.push({ key: foldName(reference.alias), tie: reference.alias, entry: { kind: 'see', reference } });
  }
  entries.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : a.tie < b.tie ? -1 : a.tie > b.tie ? 1 : 0));
  const groups = new Map<string, FindingAidGroup>();
  for (const { key, entry } of entries) {
    const initial = key.charAt(0).toUpperCase();
    const letter = /^[A-Z]$/.test(initial) ? initial : '#';
    let group = groups.get(letter);
    if (!group) {
      group = { letter, entries: [], noteCount: 0 };
      groups.set(letter, group);
    }
    group.entries.push(entry);
    if (entry.kind === 'note') group.noteCount++;
  }
  return [...groups.values()].sort((a, b) =>
    a.letter === '#' ? 1 : b.letter === '#' ? -1 : a.letter.localeCompare(b.letter),
  );
}

export type FilingState = NonNullable<IndexViewState['filing']>;
export type FiledNotes = NonNullable<FilingState['undo']>;

// The sections keep their identity across reads, even when one empties.
export const filingSections = [
  { key: 'text', label: 'With text' },
  { key: 'blank', label: 'Blank' },
] as const;

export function filingGroups(notes: readonly NoteEntry[], summaries: Readonly<Record<string, NoteSummary>>) {
  const text: NoteEntry[] = [];
  const blank: NoteEntry[] = [];
  for (const note of notes) ((summaries[note.id]?.text_blocks ?? 0) > 0 ? text : blank).push(note);
  return { text, blank };
}

export function inspectedNote(rows: readonly NoteEntry[], id: string | undefined) {
  return (id && rows.find(note => note.id === id)) || rows[0];
}

/** Never undo just part of a filing or rebase it onto a later edit. */
export function undoFilingOperations(change: FiledNotes, revision: (id: string) => number | undefined) {
  if (!change.pages.every(page => revision(page.id) === page.revision)) return;
  return change.pages.map(
    ({ id, revision }): Operation => ({
      op: 'remove_type',
      id,
      base_revision: revision,
      title: change.title,
    }),
  );
}

/** Creating the explicitly named type and filing must acknowledge as one atomic batch. */
export function filingOperations(pageId: string, revision: number, title: string, newTypeId?: string): Operation[] {
  return [
    ...(newTypeId ? [{ op: 'create_page' as const, id: newTypeId, title }] : []),
    { op: 'add_type', id: pageId, base_revision: revision, title },
  ];
}
export const notePredicates = ['links', 'from', 'cites'] as const;
export type NotePredicate = (typeof notePredicates)[number];
export function parseNoteFind(text: string) {
  const terms: { key: NotePredicate; value: string; raw: string }[] = [];
  const plain = text
    .replace(
      /\b(links|from|cites):(?:"([^"]*)"|([^\s"]+))/g,
      (raw, key: NotePredicate, quoted: string | undefined, bare: string | undefined) => {
        terms.push({ key, value: quoted ?? bare ?? '', raw });
        return '';
      },
    )
    .trim();
  const filters: { filter: Filter; raw: string }[] = [];
  const words = plain
    .replace(/\b(is:resolved|revisit:(?:due|set|none))\b/g, raw => {
      const filter: Filter =
        raw === 'is:resolved'
          ? { field: '@resolved', op: 'is', value: 'true' }
          : {
              field: '@revisit',
              op: raw === 'revisit:due' ? 'lte' : raw === 'revisit:set' ? 'set' : 'empty',
              value: raw === 'revisit:due' ? 'today' : null,
            };
      filters.push({ filter, raw });
      return '';
    })
    .trim();
  return { terms, filters, text: words };
}
