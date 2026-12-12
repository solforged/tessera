import { createEffect, createMemo, createResource, createSignal, For, onCleanup, Show, untrack } from 'solid-js';
import { Portal } from 'solid-js/web';
import { highlightMatches, sourceFacts } from '../library/query';
import type {
  Block,
  BlockInPage,
  Citation,
  FieldDefinition,
  HighlightRow,
  LibraryRow,
  NoteKind,
  PassageHit,
  PassagePage,
  SourceView,
} from '../api/types';
import type { WorkshopClient } from '../document/contract';
import { BlockText } from '../outline/BlockText';
import { BlockTree } from '../outline/BlockTree';
import { cachedExactPage } from '../outline/completion';
import { createPageIcon, valueLabel } from '../outline/source';
import { Icon } from '../ui/Icon';
import { ResourceImage } from '../library/ResourceImage';
import { Picker } from '../ui/Picker';
import { Button } from '../ui/Button';
import { Seg } from '../ui/Seg';
import { hasSplitPreview, isPhone } from '../ui/viewport';
import './find.css';
import { createVisualViewport } from '../ui/visual-viewport';
import type { Command, CommandRegistry, OpenTarget, PaneId } from '../core/contract';
import { besideKey, besideNeedsWidth, keysLabel, opensBeside } from '../core/beside';
import {
  createSharedReads,
  findMatchSegments,
  OPENING_ROWS,
  openingPage,
  paletteRows,
  previewKey,
  previewRows,
  type PreviewPage,
  type SearchEntry,
  type SearchHit,
} from './palette-rows';
import { citationRange, passageSegments } from '../reader/passages';
import { contentsTitle } from '../reader/openings';
import { titleKey } from '../document/title-key';
import { pendingCaretInput } from '../ui/pending-caret';
import { inferKind, type CreateRequest } from '../create/request';
import { createPageDraft } from '../create/draft';
import type { PopupAnchor } from '../ui/Popup';
import type { CreateNotice } from '../create/CreateSlip';
import { typeSpelling } from '../outline/type-completion';
import { textTokens } from '../document/text-tokens';
import { displayTitle } from '../outline/names';
import { noteKindIcon } from '../notes/kinds';
import { fieldEntryId } from '../core/field-entry';
import { matchFieldEntry, typeQuery } from '../table/query';

type CreateEntry = {
  kind: 'create';
  action: 'source' | 'question' | 'page' | 'choose' | 'tag';
  title: string;
  text?: string;
};
type Entry =
  | SearchEntry
  | { kind: 'command'; command: Command }
  | CreateEntry
  | { kind: 'highlight'; row: HighlightRow }
  | { kind: 'passage'; hit: PassageHit };
type FindScope = 'Everything' | 'Highlights' | 'Books' | 'Pages';

/** Whether activating `entry` can open anything beside; tag, source and choose rows open a slip instead. */
function usesBeside(entry: Entry): boolean {
  if (entry.kind === 'more') return false;
  return entry.kind !== 'create' || entry.action === 'page' || entry.action === 'question';
}

function createLabel(entry: CreateEntry, phone = false): string {
  if (entry.action === 'source') return `Add “${entry.title}” to library`;
  if (entry.action === 'tag') return `Create a note with ${entry.title}`;
  if (entry.action === 'choose') return `Create “${entry.title}” as…`;
  if (entry.action === 'page' && phone) return `Create “${entry.title}”`;
  return `Create ${entry.action === 'page' ? 'note' : entry.action} “${entry.title}”`;
}

/** A query that opens with `>` is a command search. Text that lands ahead of that marker (the caret went to the start of the field,
 * or the marker was selected and typed or pasted over) belongs after it, so a search never turns into a note title ending in `>`.
 * Only deleting the marker leaves command mode. Gives the query to keep and where its caret goes, or nothing when the edit stands. */
function keepCommandMarker(previous: string, next: string): { query: string; caret: number } | undefined {
  if (!previous.startsWith('>') || next.startsWith('>')) return undefined;
  // What the edit put in is the front of `next` that does not share its ending with `previous`.
  let shared = 0;
  while (
    shared < previous.length &&
    shared < next.length &&
    previous[previous.length - 1 - shared] === next[next.length - 1 - shared]
  )
    shared++;
  const typed = next.slice(0, next.length - shared);
  if (!typed) return undefined;
  return { query: `>${typed}${previous.slice(Math.max(previous.length - shared, 1))}`, caret: 1 + typed.length };
}

/** Find or create pages, search blocks, or prefix commands with `>`. Tab drills into a result's children. */
export function Palette(props: {
  anchor: HTMLElement;
  pane: PaneId;
  mode: 'search' | 'commands';
  commands: CommandRegistry;
  workshop: WorkshopClient;
  noteKinds?: readonly NoteKind[];
  /** The window has no room for a second pane: Find drops its beside hints and refuses beside chords before acting. */
  besideUnavailable?: boolean;
  onDismiss(): void;
  onRestoreFocus(): void;
  onOpen(target: OpenTarget, beside: boolean): void;
  onCreate(request: CreateRequest, anchor?: PopupAnchor): void;
  onNotice?(notice: CreateNotice): void;
}) {
  const capturedCommands = props.commands.list().map(command => command.capture?.() ?? command);
  const sections = new Map<Command['section'], Command[]>();
  for (const command of capturedCommands) {
    if (
      command.id === 'shell.commands' ||
      (command.id.startsWith('outline.') && !command.id.startsWith(`outline.${props.pane}.`))
    )
      continue;
    const section = sections.get(command.section);
    if (section) section.push(command);
    else sections.set(command.section, [command]);
  }
  const sectionOrder: Command['section'][] = ['Page', 'Create', 'Navigation', 'Editing', 'View'];
  const orderedCommands = [
    ...sectionOrder.flatMap(section => sections.get(section) ?? []),
    ...[...sections]
      .filter(([section]) => !sectionOrder.includes(section) && section !== 'Go to')
      .flatMap(([, commands]) => commands),
    ...(sections.get('Go to') ?? []),
  ];
  const [query, setQuery] = createSignal(props.mode === 'commands' ? '>' : '');
  const [debounced, setDebounced] = createSignal('');
  const [scopes, setScopes] = createSignal<(BlockInPage & { matching?: boolean })[]>([]);
  const [creating, setCreating] = createSignal(false);
  const [createError, setCreateError] = createSignal('');
  let disposed = false;
  let queryInput: HTMLInputElement | undefined;
  // The query a composition (an IME's pending text) began on; it is settled once, when the composition ends.
  let composedFrom: string | undefined;
  const settleQuery = (previous: string, value: string) => {
    const kept = keepCommandMarker(previous, value);
    if (kept && queryInput) {
      queryInput.value = kept.query;
      queryInput.setSelectionRange(kept.caret, kept.caret);
    }
    setQuery(kept?.query ?? value);
  };
  // A phone's Find has no highlighted row at rest, since nothing there is a keyboard cursor; one arrow key from a hardware keyboard brings it.
  const phone = isPhone();
  const [keyed, setKeyed] = createSignal(false);
  onCleanup(() => {
    disposed = true;
  });
  const mode = () => (query().startsWith('>') ? 'commands' : 'search');
  // The frame keeps the size it opened with, so typing or deleting `>` swaps the list without moving or resizing the panel.
  const frame: 'search' | 'commands' = props.mode;
  const text = () => (mode() === 'commands' ? query().slice(1).trim() : query().trim());
  const [findScope, setFindScope] = createSignal<FindScope>('Everything');
  const [selectedEntry, setSelectedEntry] = createSignal<Entry>();
  const [pendingPick, setPendingPick] = createSignal<{
    query: string;
    scope: BlockInPage | undefined;
    filter: FindScope;
    beside: boolean;
    shift: boolean;
  }>();
  const initialRequests = new AbortController();
  onCleanup(() => initialRequests.abort());
  const live = createMemo(() => props.workshop.connection() === 'live');
  const [library] = createResource(
    () => mode() === 'search' && live(),
    () => props.workshop.api.library({ limit: 500 }, initialRequests.signal),
  );
  const [highlights] = createResource(
    () => mode() === 'search' && live(),
    () => props.workshop.api.highlights({ limit: 500 }, initialRequests.signal),
  );
  const books = createMemo(
    () => new Map((library.error ? [] : (library()?.rows ?? [])).map(row => [row.page.id, row])),
  );
  const [fields] = createResource(
    () => (mode() === 'search' && live() ? props.workshop.changeSequence() : false),
    () => props.workshop.api.fields(initialRequests.signal),
  );
  // One registry projection supplies every result's identity, rather than a kinds request per row.
  const [identities] = createResource(
    () => (mode() === 'search' && live() ? props.workshop.changeSequence() : false),
    () =>
      props.workshop.api.query(
        { ...typeQuery(null), source: 'notes', columns: [{ key: '@kind' }] },
        initialRequests.signal,
      ),
  );
  const pageKinds = createMemo(
    () =>
      new Map(
        (identities.error ? [] : (identities()?.rows ?? [])).map(row => [
          row.block.page.id,
          row.attributes?.['@kind']?.map(value => value.text) ?? [],
        ]),
      ),
  );
  const kindsByKey = createMemo(() => new Map((props.noteKinds ?? []).map(kind => [kind.key, kind])));
  const definitions = createMemo(
    () =>
      new Set([
        ...(props.noteKinds ?? []).flatMap(kind => (kind.type_id ? [kind.type_id] : [])),
        ...(!fields.error && fields() ? [fields()!.page_id, ...fields()!.fields.map(field => field.id)] : []),
      ]),
  );
  const isDefinition = (entry: Entry) =>
    (entry.kind === 'hit' && definitions().has(entry.hit.page.id)) ||
    (entry.kind === 'more' && definitions().has(entry.page.id));
  const resultKind = (pageId: string) => {
    const definition = props.noteKinds?.find(kind => kind.type_id === pageId);
    if (definition) return definition;
    for (const key of pageKinds().get(pageId) ?? []) {
      const kind = kindsByKey().get(key);
      if (kind && kind.key !== 'unfiled') return kind;
    }
  };
  const wide = hasSplitPreview;
  const viewportSize = createVisualViewport();
  const [passageHits, setPassageHits] = createSignal<PassageHit[]>([]);
  const [passagesLoading, setPassagesLoading] = createSignal(false);
  const [passagesError, setPassagesError] = createSignal('');
  createEffect(() => {
    const q = text(),
      ready =
        mode() === 'search' &&
        live() &&
        q === debounced() &&
        q.length >= 3 &&
        (findScope() === 'Everything' || findScope() === 'Books') &&
        !scopes().length;
    setPassageHits([]);
    setPassagesError('');
    setPassagesLoading(ready);
    if (!ready) return;
    const controller = new AbortController();
    void props.workshop.api.searchPassages(q, undefined, 40, 0, controller.signal).then(
      rows => {
        if (!controller.signal.aborted) {
          setPassageHits(rows);
          setPassagesLoading(false);
        }
      },
      reason => {
        if (!controller.signal.aborted) {
          setPassagesError(String(reason?.message ?? reason));
          setPassagesLoading(false);
        }
      },
    );
    onCleanup(() => controller.abort());
  });
  const [sources, setSources] = createSignal<Map<string, SourceView>>(new Map());
  const sourceCache = new Map<string, SourceView>();
  createEffect(() => {
    const ids = [
      ...new Set([
        ...passageHits().map(hit => hit.source_id),
        ...(highlights.error ? [] : (highlights()?.rows ?? []))
          .filter(row => !!text() && highlightMatches(row, text()))
          .map(row => row.citation.source_id),
      ]),
    ].filter(id => !sourceCache.has(id));
    if (!ids.length) return;
    const controller = new AbortController();
    void Promise.all(
      ids.map(async id => {
        try {
          const source = await props.workshop.api.source(id, controller.signal);
          if (!controller.signal.aborted) {
            sourceCache.set(id, source);
            setSources(new Map(sourceCache));
          }
        } catch {
          /* The result still opens; omit unavailable chapter apparatus. */
        }
      }),
    );
    onCleanup(() => controller.abort());
  });
  const location = (sourceId: string, ordinal: number, chapter?: string | null) => {
    const source = sources().get(sourceId);
    const section =
      chapter ?? source?.toc.filter(entry => entry.ordinal !== null && entry.ordinal <= ordinal).at(-1)?.title;
    return [
      books().get(sourceId)?.source.siglum ?? source?.source.siglum,
      section ? contentsTitle(section) : null,
      `¶${ordinal + 1}`,
    ]
      .filter(Boolean)
      .join(' · ');
  };
  createEffect(() => {
    const value = text();
    const timer = setTimeout(() => {
      setDebounced(value);
      setScopes([]);
    }, 100);
    onCleanup(() => clearTimeout(timer));
  });
  const [hits] = createResource(
    () => (mode() === 'search' ? ([debounced(), props.workshop.changeSequence(), live()] as const) : false),
    async ([q]): Promise<SearchHit[]> => {
      if (!q) return props.workshop.roots().map(root => ({ block: root, page: root }));
      const [pages, blocks] = await Promise.all([props.workshop.api.complete(q, 40), props.workshop.api.search(q)]);
      const roots = pages.filter(page => page.kind !== 'block').map(page => ({ block: page, page, alias: page.alias }));
      const ids = new Set(roots.map(hit => hit.block.id));
      // A field entry whose whole text is the field's name matches the label, not anything written: its page is not a result.
      return [
        ...roots,
        ...blocks.filter(
          hit => !ids.has(hit.block.id) && !(hit.block.id !== hit.page.id && fieldEntryId(hit.block.text)),
        ),
      ];
    },
  );
  const scope = () => scopes().at(-1);
  // The preview, Tab and the drilled list share each read of a note until the workshop's next change.
  const reads = createSharedReads<PreviewPage>(() => untrack(() => props.workshop.changeSequence()));
  const readPage = (id: string, signal?: AbortSignal) =>
    reads(`page:${id}`, inner => props.workshop.api.page(id, inner), signal);
  // A note's own preview shows only the rows it opens with, so its whole body is not read for it.
  const readOpening = (id: string, signal?: AbortSignal) =>
    reads(
      `opening:${id}`,
      async inner => openingPage(await props.workshop.api.subtree(id, OPENING_ROWS, inner)),
      signal,
    );
  const [scopedPage] = createResource(
    () => {
      const id = scope()?.matching ? undefined : scope()?.page.id;
      return live() && id && props.workshop.lookup(id)()?.revision !== 0 ? id : undefined;
    },
    id => readPage(id),
  );
  const commands = createMemo(() => {
    if (mode() !== 'commands') return [];
    const search = text().toLocaleLowerCase();
    return orderedCommands.filter(
      command =>
        (search || command.section !== 'Page' || !command.disabledReason?.()) &&
        [command.title, command.section === 'Page' ? 'This note' : command.section, ...(command.keywords ?? [])].some(
          value => value.toLocaleLowerCase().includes(search),
        ),
    );
  });
  const entries = createMemo((): Entry[] => {
    if (mode() === 'commands') return commands().map(command => ({ kind: 'command', command }));
    if (text() !== debounced() || hits.loading) return [];
    const parent = scope();
    if (parent?.matching) return paletteRows(hits.error ? [] : (hits() ?? []), text(), parent.page.id);
    const rows = !parent
      ? hits.error
        ? []
        : (hits() ?? [])
      : scopedPage.error
        ? []
        : (scopedPage()?.rows ?? [])
            .filter(row => row.block.parent_id === parent.block.id)
            .map(row => ({ block: row.block, page: parent.page }));
    const title = text();
    const exact =
      !parent && title
        ? (cachedExactPage(props.workshop, title) ??
          rows.find(hit => hit.block.kind === 'page' && titleKey(hit.block.text) === titleKey(title))?.block)
        : null;
    const isExact = (entry: Entry) => entry.kind === 'hit' && entry.hit.block.id === exact?.id;
    const result: Entry[] = [];
    const highlightRows: Entry[] =
      !parent && (findScope() === 'Everything' || findScope() === 'Highlights') && title
        ? (highlights.error ? [] : (highlights()?.rows ?? []))
            .filter(row => highlightMatches(row, title))
            .map((row): Entry => ({ kind: 'highlight', row }))
        : [];
    // On a phone the best match leads: atoms first, then the highlights that mention the words.
    if (!phone) result.push(...highlightRows);
    const shownHighlightBlocks = new Set(
      highlightRows
        .filter((entry): entry is Extract<Entry, { kind: 'highlight' }> => entry.kind === 'highlight')
        .map(entry => entry.row.block.block.id),
    );
    const allowed = (hit: BlockInPage) =>
      parent ||
      findScope() === 'Everything' ||
      (findScope() === 'Books' && books().has(hit.page.id)) ||
      (findScope() === 'Pages' && !books().has(hit.page.id));
    if (exact && allowed({ block: exact, page: exact }))
      result.push({ kind: 'hit', hit: { block: exact, page: exact } });
    const remaining = rows.filter(
      hit => hit.block.id !== exact?.id && !shownHighlightBlocks.has(hit.block.id) && allowed(hit),
    );
    result.push(
      ...(parent
        ? remaining.map((hit): Entry => ({ kind: 'hit', hit }))
        : paletteRows(remaining, title, undefined, definitions())),
    );
    if (!parent && (findScope() === 'Everything' || findScope() === 'Books')) {
      const shown = new Set(
        result
          .filter(
            (entry): entry is Extract<Entry, { kind: 'hit' }> =>
              entry.kind === 'hit' && entry.hit.block.id === entry.hit.page.id,
          )
          .map(entry => entry.hit.page.id),
      );
      for (const hit of passageHits()) {
        const book = books().get(hit.source_id);
        if (book && !shown.has(hit.source_id)) {
          result.push({ kind: 'hit', hit: { block: book.page, page: book.page } });
          shown.add(hit.source_id);
        }
      }
    }
    // The exact identity name keeps its lead even when it names a definition; the other definitions follow all content.
    if (!parent) result.sort((a, b) => Number(isDefinition(a) && !isExact(a)) - Number(isDefinition(b) && !isExact(b)));
    if (phone) result.push(...highlightRows);
    if (!parent && title && !exact && (findScope() === 'Everything' || findScope() === 'Pages')) {
      const tag = textTokens(title);
      if (tag.length === 1 && tag[0]?.kind === 'tag') {
        const token = tag[0];
        const page = token.id ? props.workshop.lookup(token.id)() : cachedExactPage(props.workshop, token.value);
        result.push({
          kind: 'create',
          action: 'tag',
          title: `#${page?.text || token.value || token.id}`,
          text: typeSpelling(page?.text || token.value, page?.id || token.id),
        });
      }
      const inferred = inferKind(title);
      if (inferred === 'source' || inferred === 'question') result.push({ kind: 'create', action: inferred, title });
      result.push({ kind: 'create', action: 'page', title });
      if (!phone) result.push({ kind: 'create', action: 'choose', title });
    }
    if (!parent) result.push(...passageHits().map((hit): Entry => ({ kind: 'passage', hit })));
    return result;
  });
  const drill = async (hit: BlockInPage): Promise<boolean> => {
    if (props.workshop.lookup(hit.page.id)()?.revision === 0) return false;
    const page = await readPage(hit.page.id);
    if (!page.rows.some(row => row.block.parent_id === hit.block.id)) return false;
    setScopes(previous => [...previous, hit]);
    return true;
  };
  const up = () => setScopes(previous => previous.slice(0, -1));
  const more = (page: Block) => setScopes(previous => [...previous, { block: page, page, matching: true }]);
  const open = (hit: BlockInPage, beside: boolean) => {
    props.onDismiss();
    props.onOpen(
      { kind: 'page', pageId: hit.page.id, ...(hit.block.id !== hit.page.id ? { blockId: hit.block.id } : {}) },
      beside,
    );
  };
  const openBook = (entry: Extract<Entry, { kind: 'passage' | 'highlight' }>, beside: boolean) => {
    const target: OpenTarget =
      entry.kind === 'passage'
        ? { kind: 'reader', sourceId: entry.hit.source_id, snapshotId: entry.hit.snapshot_id, at: entry.hit.passage.id }
        : {
            kind: 'reader',
            sourceId: entry.row.citation.source_id,
            snapshotId: entry.row.citation.snapshot_id,
            at: entry.row.citation.start.passage_id,
            citationId: entry.row.citation.id,
          };
    props.onDismiss();
    props.onOpen(target, beside);
  };
  const run = (command: Command, beside: boolean) => {
    if (command.disabledReason?.()) return;
    props.onDismiss();
    command.run(beside);
    requestAnimationFrame(() => {
      if (document.activeElement === document.body) props.onRestoreFocus();
    });
  };
  const create = async (title: string, kind: 'note' | 'question', beside: boolean) => {
    if (creating()) return;
    setCreating(true);
    setCreateError('');
    queryInput?.blur();
    const pending = pendingCaretInput.prepare();
    try {
      const { pageId, caretId, caretOffset } = await createPageDraft(props.workshop, { kind, text: title });
      if (disposed) {
        // Dismissed while the service was working: the atom exists, so say so and offer it rather than leave it orphaned.
        pending();
        props.onNotice?.({
          message: `Created ${kind === 'question' ? 'question' : 'note'} “${title}”`,
          actions: [{ label: 'Open', run: () => props.onOpen({ kind: 'page', pageId }, false) }],
        });
        return;
      }
      if (!caretId) pending();
      props.onDismiss();
      props.onOpen({ kind: 'page', pageId, ...(caretId ? { caretId, caretOffset } : {}) }, beside);
    } catch (reason) {
      pending();
      const message = reason instanceof Error ? reason.message : String(reason);
      if (disposed) props.onNotice?.({ message: `Couldn’t create “${title}” · ${message}` });
      else setCreateError(message);
    } finally {
      setCreating(false);
    }
  };
  const busy = () =>
    mode() === 'search' &&
    (text() !== debounced() ||
      hits.loading ||
      scopedPage.loading ||
      passagesLoading() ||
      highlights.loading ||
      library.loading);
  const error = () => {
    if (createError()) return createError();
    const reason =
      mode() === 'search'
        ? (hits.error ?? scopedPage.error ?? highlights.error ?? library.error ?? fields.error ?? identities.error)
        : undefined;
    return reason
      ? `Couldn't search · ${String(reason?.message ?? reason)}`
      : passagesError()
        ? `Couldn't search book text · ${passagesError()}`
        : undefined;
  };
  const pick = (entry: Entry, beside: boolean) => {
    setPendingPick(undefined);
    // Refuse before opening or creating anything, so the page stays, the query is kept and the note is never made.
    if (beside && props.besideUnavailable && usesBeside(entry)) {
      props.onNotice?.({ message: besideNeedsWidth });
      return;
    }
    if (entry.kind === 'hit') open(entry.hit, beside);
    else if (entry.kind === 'highlight' || entry.kind === 'passage') openBook(entry, beside);
    else if (entry.kind === 'more') more(entry.page);
    else if (entry.kind === 'command') run(entry.command, beside);
    else if (entry.action === 'tag') {
      props.onCreate(
        { kind: 'note', text: entry.text!, into: { kind: 'journal' }, lockKind: true },
        queryInput?.getBoundingClientRect() ?? props.anchor.getBoundingClientRect(),
      );
    } else if (entry.action === 'source' || entry.action === 'choose') {
      const anchor = queryInput?.getBoundingClientRect() ?? props.anchor.getBoundingClientRect();
      props.onCreate(
        entry.action === 'source'
          ? { kind: 'source', text: entry.title }
          : { kind: inferKind(entry.title) ?? 'note', text: entry.title, into: { kind: 'page' }, focus: 'kind' },
        anchor,
      );
    } else void create(entry.title, entry.action === 'question' ? 'question' : 'note', beside);
  };
  createEffect(() => {
    const pending = pendingPick();
    if (!pending) return;
    if (pending.query !== query() || pending.scope !== scope() || pending.filter !== findScope()) {
      setPendingPick(undefined);
      return;
    }
    if (busy()) return;
    setPendingPick(undefined);
    const entry = entries()[0];
    if (!error() && entry) pick(entry, pending.beside || (entry.kind === 'create' && pending.shift));
  });
  const pageGroupLabel = createMemo(() => {
    const pageResults = entries().filter(
      entry => (entry.kind === 'hit' || entry.kind === 'more') && !isDefinition(entry),
    );
    return pageResults.length &&
      pageResults.every(
        entry => entry.kind === 'hit' && entry.hit.block.id === entry.hit.page.id && books().has(entry.hit.page.id),
      )
      ? 'Books'
      : 'Notes';
  });
  const noMatches = createMemo(() => !entries().some(entry => entry.kind !== 'create'));
  const group = (entry: Entry) => {
    if (entry.kind === 'highlight') return 'Highlights';
    if (entry.kind === 'passage') return 'In your books';
    if (entry.kind === 'create') return !busy() && !error() && noMatches() ? 'No matching notes' : undefined;
    return isDefinition(entry) ? 'Definitions' : pageGroupLabel();
  };
  const groupCounts = createMemo(() => {
    const counts: Record<string, number> = {};
    for (const entry of entries()) {
      const label = group(entry);
      if (label) counts[label] = (counts[label] ?? 0) + 1;
    }
    return counts;
  });
  // The phone names only the best match, the first atom, once words are typed; the other atoms follow it unlabeled.
  const bestMatch = createMemo(() => {
    const first = entries()[0];
    return phone && mode() === 'search' && text() && first?.kind === 'hit' && !isDefinition(first) ? first : undefined;
  });
  const sectionsWithCounts = (entry: Entry) => {
    if (entry.kind === 'command') return entry.command.section === 'Page' ? 'This note' : entry.command.section;
    const label = group(entry);
    if (phone && mode() === 'search' && label && label === pageGroupLabel() && entry.kind !== 'create')
      return entry === bestMatch() ? 'Best match' : undefined;
    return label === 'No matching notes'
      ? label
      : label
        ? `${label} · ${groupCounts()[label]}${entry.kind === 'passage' ? ' passages' : ''}`
        : undefined;
  };
  return (
    <>
      <Portal>
        <div class="find-backdrop" aria-hidden="true" />
      </Portal>
      <Picker<Entry>
        anchor={props.anchor}
        placement="top"
        width={frame === 'search' ? (wide() ? 980 : 620) : 560}
        maxHeight={frame === 'search' ? 720 : 560}
        scrim={!phone}
        label={mode() === 'search' ? 'Find or create' : 'Find command'}
        class={`palette ${frame === 'search' ? 'palette-search' : ''} ${keyed() ? 'palette-keyed' : ''}`}
        onDismiss={props.onDismiss}
        style={{
          '--visual-viewport-height': `${viewportSize().height}px`,
          '--visual-viewport-top': `${viewportSize().top}px`,
        }}
        query={query()}
        onQuery={value => {
          setCreateError('');
          setKeyed(false);
          if (composedFrom === undefined) settleQuery(query(), value);
          else setQuery(value);
        }}
        homeEnd="rows"
        placeholder={mode() === 'search' ? 'Find or create a note' : 'Find a command'}
        inputRef={input => {
          queryInput = input;
          input.enterKeyHint = 'search';
          input.autocomplete = 'off';
          input.autocapitalize = 'off';
          input.spellcheck = false;
          input.addEventListener('keydown', event => {
            if (
              event.key === 'ArrowDown' ||
              event.key === 'ArrowUp' ||
              event.key === 'PageDown' ||
              event.key === 'PageUp' ||
              ((event.key === 'Home' || event.key === 'End') &&
                !(event.ctrlKey || event.metaKey || event.altKey || event.shiftKey))
            )
              setKeyed(true);
          });
          input.addEventListener('compositionstart', () => {
            composedFrom = query();
          });
          input.addEventListener('compositionend', () => {
            const from = composedFrom;
            composedFrom = undefined;
            if (from !== undefined) settleQuery(from, input.value);
          });
        }}
        prefix={<Icon name={mode() === 'search' ? 'search' : 'command'} class="picker-prefix" />}
        queryActions={
          <>
            <Show when={phone && mode() === 'search' && query()}>
              <Button
                class="find-clear"
                icon="close"
                label="Clear"
                onMouseDown={event => event.preventDefault()}
                onClick={() => {
                  setCreateError('');
                  setKeyed(false);
                  setQuery('');
                  queryInput?.focus({ preventScroll: true });
                }}
              />
            </Show>
            <Button class="find-cancel nav-button" icon="close" label="Cancel" onClick={props.onDismiss} />
          </>
        }
        preview={
          <Show when={frame === 'search' && wide()}>
            <FindPreview
              entry={selectedEntry()}
              query={text()}
              workshop={props.workshop}
              readPage={readPage}
              readOpening={readOpening}
              beside={!props.besideUnavailable}
              fields={fields.error ? [] : (fields()?.fields ?? [])}
              book={
                selectedEntry()?.kind === 'hit'
                  ? books().get((selectedEntry() as Extract<Entry, { kind: 'hit' }>).hit.page.id)
                  : undefined
              }
            />
          </Show>
        }
        onSelect={setSelectedEntry}
        status={
          <>
            <h2 class="find-title">{mode() === 'search' ? 'Find' : 'Commands'}</h2>
            <Show when={mode() === 'search'}>
              <Show
                when={phone}
                fallback={
                  <div class="find-scopes mode-tabs tab-strip" role="group" aria-label="Search scope">
                    <For each={['Everything', 'Highlights', 'Books', 'Pages'] as FindScope[]}>
                      {value => (
                        <Button
                          aria-pressed={findScope() === value}
                          onClick={() => {
                            setFindScope(value);
                            setScopes([]);
                            queryInput?.focus({ preventScroll: true });
                          }}
                        >
                          {value === 'Pages' ? 'Notes' : value}
                        </Button>
                      )}
                    </For>
                  </div>
                }
              >
                <Seg<FindScope>
                  class="find-seg"
                  label="Search scope"
                  value={findScope()}
                  options={[
                    { value: 'Everything', label: 'Everything' },
                    { value: 'Highlights', label: 'Highlights' },
                    { value: 'Books', label: 'Books' },
                    { value: 'Pages', label: 'Notes' },
                  ]}
                  onChange={value => {
                    setFindScope(value);
                    setScopes([]);
                    queryInput?.focus({ preventScroll: true });
                  }}
                />
              </Show>
            </Show>
            <Show when={scope()}>
              {parent => (
                <div class="scope-bar">
                  <Icon name="up" />
                  <BlockText text={parent().block.text} workshop={props.workshop} interactive={false} />
                  <kbd>⇧Tab</kbd>
                </div>
              )}
            </Show>
          </>
        }
        items={entries()}
        key={entry =>
          entry.kind === 'hit'
            ? entry.hit.block.id
            : entry.kind === 'more'
              ? `more:${entry.page.id}`
              : entry.kind === 'command'
                ? entry.command.id
                : entry.kind === 'highlight'
                  ? entry.row.citation.id
                  : entry.kind === 'passage'
                    ? entry.hit.passage.id
                    : `create:${entry.action}`
        }
        section={sectionsWithCounts}
        disabledReason={entry =>
          creating() ? 'Creating note…' : entry.kind === 'command' ? entry.command.disabledReason?.() : undefined
        }
        onPick={(entry, event) => pick(entry, opensBeside(event) || (entry.kind === 'create' && event.shiftKey))}
        onPendingPick={event => {
          if (mode() === 'search' && busy())
            setPendingPick({
              query: query(),
              scope: scope(),
              filter: findScope(),
              beside: opensBeside(event),
              shift: event.shiftKey,
            });
        }}
        onKey={(event, entry) => {
          if (event.key !== 'Tab' || mode() !== 'search' || event.ctrlKey || event.metaKey || event.altKey)
            return false;
          if (event.shiftKey) {
            if (!scopes().length) return false;
            up();
            return true;
          }
          if (entry?.kind === 'hit') void drill(entry.hit);
          else if (entry?.kind === 'more') more(entry.page);
          return true;
        }}
        busy={busy()}
        error={error()}
        empty={mode() === 'search' ? 'No matching notes' : 'No matching commands.'}
        row={(entry, selected) =>
          entry.kind === 'hit' ? (
            <HitRow
              hit={entry.hit}
              query={text()}
              workshop={props.workshop}
              selected={selected}
              book={books().get(entry.hit.page.id)}
              noteKind={resultKind(entry.hit.page.id)}
              beside={!props.besideUnavailable}
            />
          ) : entry.kind === 'more' ? (
            phone ? (
              <>
                <Icon name="right" />
                <span class="picker-text find-more">
                  <span class="fig">{entry.count}</span> more in{' '}
                  {displayTitle(entry.page.text, id => props.workshop.lookup(id))}
                </span>
              </>
            ) : (
              <>
                <Icon name="page" />
                <span class="picker-text">
                  +{entry.count} more in {displayTitle(entry.page.text, id => props.workshop.lookup(id))}
                </span>
              </>
            )
          ) : entry.kind === 'highlight' ? (
            <>
              <span
                class={`find-color highlight-color-${entry.row.color ?? 'none'}`}
                style={{
                  background: entry.row.color ? `var(--highlight-${entry.row.color})` : 'transparent',
                  'box-shadow': entry.row.color ? undefined : 'inset 0 0 0 1px var(--faint)',
                }}
              />
              <span class="find-result">
                <span class="find-quote">
                  <MatchText text={entry.row.citation.quote} query={text()} />
                </span>
                <small>
                  Highlight ·{' '}
                  {location(entry.row.citation.source_id, entry.row.citation.ordinal, entry.row.citation.chapter_title)}
                </small>
              </span>
            </>
          ) : entry.kind === 'passage' ? (
            <>
              <span class="find-paragraph" aria-hidden="true">
                ¶
              </span>
              <span class="find-result">
                <span class="find-quote">
                  <For each={entry.hit.snippet_parts}>
                    {part => (
                      <Show when={part.match} fallback={part.text}>
                        <mark>{part.text}</mark>
                      </Show>
                    )}
                  </For>
                </span>
                <small>{location(entry.hit.source_id, entry.hit.passage.ordinal)}</small>
              </span>
            </>
          ) : entry.kind === 'command' ? (
            <CommandRow command={entry.command} selected={selected} />
          ) : (
            <>
              <Icon name="plus" />
              <span class="picker-text" classList={{ 'find-make': phone && entry.action === 'page' }}>
                {createLabel(entry, phone)}
              </span>
              <Show
                when={selected && !props.besideUnavailable && (entry.action === 'page' || entry.action === 'question')}
              >
                <kbd class="picker-hint picker-create-hint">⇧↵ beside</kbd>
              </Show>
            </>
          )
        }
      />
    </>
  );
}

function HitRow(props: {
  hit: SearchHit;
  query: string;
  workshop: WorkshopClient;
  selected: boolean;
  book?: LibraryRow;
  noteKind?: NoteKind;
  beside: boolean;
}) {
  const isPage = () => props.hit.block.id === props.hit.page.id;
  const phone = isPhone();
  const icon = createPageIcon(props.workshop, () => props.hit.block);
  // A phone's meta line names the kind, so the title does not also carry its tag pill.
  const title = () => {
    const text = props.workshop.lookup(props.hit.block.id)()?.text ?? props.hit.block.text;
    return phone && isPage() && !props.book && props.noteKind
      ? displayTitle(text, id => props.workshop.lookup(id))
      : text;
  };
  return (
    <>
      <Icon name={isPage() && props.noteKind ? noteKindIcon(props.noteKind) : icon()} />
      <span class="picker-text find-result">
        <span classList={{ 'find-snippet': !isPage(), 'find-work': isPage() && !!props.book }}>
          <BlockText text={title()} workshop={props.workshop} interactive={false} highlight={props.query} />
        </span>
        <Show when={!isPage()}>
          <small>
            {displayTitle(props.workshop.lookup(props.hit.page.id)()?.text ?? props.hit.page.text, id =>
              props.workshop.lookup(id),
            )}
          </small>
        </Show>
        <Show when={isPage() && props.book}>
          {book => (
            <Show when={phone} fallback={<small>{sourceFacts(book()).join(' · ')}</small>}>
              <small class="find-meta">
                <For each={sourceFacts(book())}>{(fact, at) => <span classList={{ fig: at() > 0 }}>{fact}</span>}</For>
              </small>
            </Show>
          )}
        </Show>
        <Show when={phone && isPage() && !props.book && props.noteKind}>
          {kind => (
            <small class="find-meta">
              <span>{kind().name}</span>
            </small>
          )}
        </Show>
      </span>
      <Show when={isPage() && props.hit.alias}>{alias => <span class="reference-via">via {alias()}</span>}</Show>
      <Show when={props.selected && props.beside}>
        <kbd class="picker-hint">{besideKey}↵ beside</kbd>
      </Show>
    </>
  );
}

function CommandRow(props: { command: Command; selected: boolean }) {
  return (
    <>
      <span class="picker-text">
        {props.command.title}
        <Show when={props.command.disabledReason?.() || props.command.description}>
          {text => <small class="picker-disabled-reason">{text()}</small>}
        </Show>
      </span>
      <Show when={props.command.keys?.length}>
        <kbd>{keysLabel(props.command.keys!)}</kbd>
      </Show>
    </>
  );
}

/** Ordinary passages mark each typed search term. */
function MatchText(props: { text: string; query: string }) {
  const segments = createMemo(() => findMatchSegments(props.text, props.query));
  return (
    <For each={segments()}>
      {segment => (
        <Show when={segment.match} fallback={segment.text}>
          <mark>{segment.text}</mark>
        </Show>
      )}
    </For>
  );
}

function FindPreview(props: {
  entry?: Entry;
  query: string;
  workshop: WorkshopClient;
  fields: readonly FieldDefinition[];
  book?: LibraryRow;
  /** Whether the window has room to open beside, which the footer advertises. */
  beside: boolean;
  /** A block previews among the rows around it, so its note is read whole. */
  readPage(id: string, signal: AbortSignal): Promise<PreviewPage>;
  /** A note's own preview shows only the rows it opens with. */
  readOpening(id: string, signal: AbortSignal): Promise<PreviewPage>;
}) {
  const [content, setContent] = createSignal<{
    title: string;
    location?: string;
    cover?: { snapshotId: string; href: string };
    page?: PreviewPage;
    targetId?: string;
    passages?: PassagePage;
    citation?: Citation;
  }>();
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal('');
  let body: HTMLDivElement | undefined;
  // A note holds thousands of rows; a block preview mounts the hit among a few dozen neighbors.
  const surround = createMemo(() => {
    const value = content();
    return value?.page && value.targetId ? previewRows(value.page.rows, value.targetId) : undefined;
  });
  // A note's cover is its book's, which the library may name after the preview has loaded.
  const coverImage = () => {
    const value = content();
    const book = props.book;
    return (
      value?.cover ??
      (value?.page && book?.cover && book.page.id === value.page.root.id
        ? { snapshotId: book.source.current_snapshot_id ?? '', href: book.cover }
        : undefined)
    );
  };
  const previewLines = createMemo(() => {
    const page = content()?.page;
    if (!page || surround()) return [];
    const definitions = new Map(props.fields.map(field => [field.id, field]));
    const lines: ({ kind: 'field'; name: string; values: string[] } | { kind: 'prose'; text: string })[] = [];
    for (let index = 0; index < page.rows.length && lines.length < 8; index++) {
      const row = page.rows[index]!;
      if (row.block.archived) continue;
      const definition = definitions.get(fieldEntryId(row.block.text) ?? '');
      const inline = definition ? null : matchFieldEntry(row.block.text);
      if (!definition && !inline) {
        lines.push({ kind: 'prose', text: row.block.text });
        continue;
      }
      const values = inline?.value ? [valueLabel(inline.value, id => props.workshop.lookup(id))] : [];
      while (index + 1 < page.rows.length && page.rows[index + 1]!.depth > row.depth) {
        const value = page.rows[++index]!;
        if (!value.block.archived && value.block.text.trim())
          values.push(valueLabel(value.block.text, id => props.workshop.lookup(id)));
      }
      const name = definition ? (definition.built_in ? definition.name.toLowerCase() : definition.name) : inline!.name;
      lines.push({ kind: 'field', name, values });
    }
    return lines;
  });
  createEffect(() => {
    if (!surround()) return;
    const frame = requestAnimationFrame(() => {
      const target = body?.querySelector<HTMLElement>('.block-tree-row.focus');
      if (!body || !target) return;
      const rect = target.getBoundingClientRect();
      body.scrollTop +=
        rect.top - body.getBoundingClientRect().top - Math.max(0, (body.clientHeight - rect.height) / 2);
    });
    onCleanup(() => cancelAnimationFrame(frame));
  });
  // The preview follows the selected result, not its entry object: a list rebuilt around the same result keeps its
  // preview and does not read the note again.
  const subject = createMemo(() => previewKey(props.entry));
  const unacknowledged = createMemo(() => {
    const entry = props.entry;
    const id = entry?.kind === 'hit' ? entry.hit.page.id : entry?.kind === 'more' ? entry.page.id : undefined;
    return id !== undefined && props.workshop.lookup(id)()?.revision === 0;
  });
  createEffect(() => {
    // Rerun for another result, a page's acknowledgement or a change to the workshop, which refreshes the preview in
    // place; never for a new entry object of the same result.
    subject();
    props.workshop.changeSequence();
    const waiting = unacknowledged();
    const entry = untrack(() => props.entry);
    setError('');
    setLoading(false);
    // The last preview stays up while the next loads; only an entry with nothing to preview clears it.
    if (!entry || entry.kind === 'command' || entry.kind === 'create') {
      setContent(undefined);
      return;
    }
    // Optimistic roots can enter the results while the create picker closes.
    // Track their acknowledgement before asking the service for a preview.
    if (waiting) {
      setLoading(true);
      return;
    }
    const controller = new AbortController();
    setLoading(true);
    const load = async () => {
      if (entry.kind === 'hit' || entry.kind === 'more') {
        const pageId = entry.kind === 'hit' ? entry.hit.page.id : entry.page.id;
        const blockId = entry.kind === 'hit' && entry.hit.block.id !== pageId ? entry.hit.block.id : undefined;
        const page = await (blockId ? props.readPage : props.readOpening)(pageId, controller.signal);
        return { title: page.root.text, page, targetId: blockId };
      }
      const sourceId = entry.kind === 'passage' ? entry.hit.source_id : entry.row.citation.source_id;
      const snapshotId = entry.kind === 'passage' ? entry.hit.snapshot_id : entry.row.citation.snapshot_id;
      const ordinal = entry.kind === 'passage' ? entry.hit.passage.ordinal : entry.row.citation.ordinal;
      const citation = entry.kind === 'highlight' ? entry.row.citation : undefined;
      const end = citation
        ? await props.workshop.api.locate(snapshotId, citation.end.passage_id, controller.signal)
        : ordinal;
      const [source, passages] = await Promise.all([
        props.workshop.api.source(sourceId, controller.signal),
        props.workshop.api.passages(
          snapshotId,
          Math.max(0, ordinal - 1),
          Math.max(3, (end ?? ordinal) - ordinal + 3),
          controller.signal,
        ),
      ]);
      const chapter = source.toc.filter(entry => entry.ordinal !== null && entry.ordinal <= ordinal).at(-1)?.title;
      return {
        title: source.page.text,
        location: [source.source.siglum, chapter ? contentsTitle(chapter) : null, `¶${ordinal + 1}`]
          .filter(Boolean)
          .join(' · '),
        cover: (href => (href ? { snapshotId, href } : undefined))(
          source.snapshots.find(snapshot => snapshot.id === snapshotId)?.metadata.cover,
        ),
        passages,
        citation,
      };
    };
    void load().then(
      value => {
        if (!controller.signal.aborted) {
          setContent(value);
          setLoading(false);
        }
      },
      reason => {
        if (!controller.signal.aborted) {
          setContent(undefined);
          setError(String(reason?.message ?? reason));
          setLoading(false);
        }
      },
    );
    onCleanup(() => controller.abort());
  });
  return (
    <aside
      class="find-preview"
      classList={{ 'find-preview-block': !!surround() }}
      aria-label="Selected result preview"
      aria-busy={loading()}
    >
      <Show when={loading() && !content()}>
        <p class="empty-state">Loading preview…</p>
      </Show>
      <Show when={error()}>
        <p class="error" role="alert">
          {error()}
        </p>
      </Show>
      <Show when={content()}>
        {value => (
          <>
            <header class="find-preview-header">
              {/* Covers are paths inside a book, served through its snapshot. */}
              <Show when={coverImage()}>
                {cover => (
                  <ResourceImage api={props.workshop.api} snapshotId={cover().snapshotId} href={cover().href} alt="" />
                )}
              </Show>
              <div>
                <h2>{displayTitle(value().title, id => props.workshop.lookup(id))}</h2>
                <Show when={value().location}>
                  <small>{value().location}</small>
                </Show>
              </div>
            </header>
            <div ref={body} class="find-preview-prose">
              <Show when={surround()}>
                {around => (
                  <BlockTree
                    rows={around().rows}
                    block={id => around().blocks.get(id)}
                    workshop={props.workshop}
                    interactive={false}
                    highlight={props.query}
                  />
                )}
              </Show>
              <For each={previewLines()}>
                {line =>
                  line.kind === 'field' ? (
                    <div class="find-preview-field">
                      <span class="find-preview-field-name">{line.name}</span>
                      <span>
                        <For each={line.values}>
                          {(value, index) => (
                            <>
                              {index() > 0 ? ' · ' : ''}
                              <MatchText text={value} query={props.query} />
                            </>
                          )}
                        </For>
                      </span>
                    </div>
                  ) : (
                    <p>
                      <BlockText
                        text={line.text}
                        workshop={props.workshop}
                        interactive={false}
                        highlight={props.query}
                      />
                    </p>
                  )
                }
              </For>
              <Show when={value().passages}>
                {page => {
                  const ordinals = new Map(page().passages.map(passage => [passage.id, passage.ordinal]));
                  const citations = value().citation ? [value().citation!] : page().citations;
                  return (
                    <For each={page().passages}>
                      {passage => {
                        const ranges = citations
                          .map(citation => citationRange(passage, citation, ordinals))
                          .filter((range): range is NonNullable<typeof range> => range !== null);
                        return (
                          <p class="find-passage">
                            <For each={passageSegments(passage, ranges, null)}>
                              {segment => (
                                <span
                                  classList={{ 'find-highlight': !!segment.citations.length }}
                                  style={
                                    segment.citations.length
                                      ? {
                                          background: segment.citations[0]!.color
                                            ? `color-mix(in srgb, var(--highlight-${segment.citations[0]!.color}) 24%, transparent)`
                                            : 'var(--selection)',
                                        }
                                      : undefined
                                  }
                                >
                                  <MatchText text={segment.text} query={props.query} />
                                </span>
                              )}
                            </For>
                          </p>
                        );
                      }}
                    </For>
                  );
                }}
              </Show>
            </div>
            <footer class="find-preview-keys">
              <kbd>↵ {value().passages ? 'Open in the book' : 'Open note'}</kbd>
              <Show when={props.beside}>
                <kbd>{besideKey}↵ Beside</kbd>
              </Show>
            </footer>
          </>
        )}
      </Show>
      <Show when={!content() && !loading() && !error()}>
        <Show
          when={props.entry?.kind === 'command' ? props.entry.command : undefined}
          fallback={
            <p class="empty-state">
              {props.entry?.kind === 'create'
                ? props.entry.action === 'choose'
                  ? `Choose a tag for “${props.entry.title}”`
                  : createLabel(props.entry)
                : 'Select a result to preview it.'}
            </p>
          }
        >
          {command => (
            <>
              <header class="find-preview-header">
                <div>
                  <h2>{command().title}</h2>
                  <small>{command().section === 'Page' ? 'This note' : command().section}</small>
                </div>
              </header>
              <Show when={command().disabledReason?.() || command().description}>
                {text => (
                  <div class="find-preview-prose">
                    <p>{text()}</p>
                  </div>
                )}
              </Show>
              <footer class="find-preview-keys">
                <Show when={!command().disabledReason?.()}>
                  <kbd>↵ Run</kbd>
                </Show>
                <Show when={command().keys?.length}>
                  <kbd>{keysLabel(command().keys!)}</kbd>
                </Show>
              </footer>
            </>
          )}
        </Show>
      </Show>
    </aside>
  );
}
