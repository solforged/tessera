import { opensBeside, listOpensBeside } from '../core/beside';
import { isPhone, matchesCoarsePointer, matchesWideTouch } from '../ui/viewport';
import {
  batch,
  createEffect,
  createMemo,
  createResource,
  createSignal,
  For,
  onCleanup,
  onMount,
  Show,
  Switch,
  Match,
  untrack,
} from 'solid-js';
import { ulid } from 'ulid';
import type { IndexKind, KindIndex, NoteEntry, NoteIndex, NoteKind, NoteSummary, Query, View } from '../api/types';
import { missingFilter } from '../fields/required';
import { RequiredGaps } from '../fields/RequiredGaps';
import type { WorkshopClient } from '../document/contract';
import type { IndexViewState, OpenTarget, TableViewState } from '../core/contract';
import { displayTitle, plainText, readableText } from '../outline/names';
import { titleKey } from '../document/title-key';
import { builtInTagReason, PageMergePicker } from '../outline/PageMerge';
import {
  addFilter,
  copyQuery,
  filterLabel,
  missingQueryFields,
  noteIndexQuery,
  noteTableQuery,
  refreshedQuery,
  removeFilter,
  removeQueryField,
  retainFieldNames,
  typeQuery,
} from '../table/query';
import { MissingFields } from '../table/MissingFields';
import { FilterPopup } from '../table/FilterPopup';
import { attributeDefinitions } from '../table/attributes';
import { NoteFind } from './NoteFind';
import { Button } from '../ui/Button';
import { Icon } from '../ui/Icon';
import { Menu } from '../ui/Menu';
import { Picker } from '../ui/Picker';
import { InlinePopups, Popup, type PopupAnchor } from '../ui/Popup';
import { createSettledChanges, createSlowFlag } from '../ui/loading';
import { TypeModeTabs } from '../ui/TypeModeTabs';
import {
  censusNoun,
  indexKindList,
  indexKindTarget,
  kindLabel,
  kindPlural,
  kindTally,
  noteKindIcon,
  noteIndexTopics,
  startableKinds,
  tagOnly,
} from './kinds';
import {
  filingGroups,
  filingOperations,
  filingSections,
  inspectedNote,
  settleFindingAid,
  undoFilingOperations,
  wholeKindIndex,
} from './finding-aid';
import type { FiledNotes, FilingState, FindingAidSnapshot } from './finding-aid';
import { kindNoun } from '../create/kinds';
import type { CreateOptions, CreateRequest } from '../create/request';
import { createTopicQuery } from '../ui/loading';
import { SavedViewNamePopup } from '../workflows/saved-views';
import '../ui/chips.css';
import './notes.css';
import '../fields/fields.css';

import { QuestionLedger } from './QuestionLedger';
import { sourceKindLabel } from '../library/query';

interface IndexPaneProps {
  kindKey: string;
  kind: NoteKind | IndexKind | undefined;
  targetQuery?: Query;
  view: IndexViewState;
  workshop: WorkshopClient;
  neighbour?: boolean;
  onActivate(): void;
  onCreate(request: CreateRequest, anchor?: PopupAnchor, options?: CreateOptions): void;
  onOpen(target: OpenTarget, beside: boolean, restore?: TableViewState): void;
  onViewChange(view: IndexViewState): void;
  onDeletePages?(pages: { id: string; title: string }[]): Promise<void>;
  onSpread?: (noteIds: string[], beside: boolean) => void;
  onNewAction?(action: { label: string; run(anchor: HTMLElement): void } | undefined): void;
}

type NotePopup = {
  kind: 'menu' | 'file' | 'rename' | 'merge' | 'delete';
  note: NoteEntry;
  notes?: NoteEntry[];
  anchor: HTMLElement;
  afterFiling?: HTMLElement;
};
const cover = isPhone;

const tally = (count: number, noun: string) => `${count} ${noun}${count === 1 ? '' : 's'}`;
const apparatus = (summary: NoteSummary | undefined) =>
  summary
    ? [
        summary.block_count ? tally(summary.block_count, 'note') : '',
        summary.backlinks ? tally(summary.backlinks, 'backlink') : '',
      ]
        .filter(Boolean)
        .join(' · ')
    : '';
/** A count with its figure marked, so a phone sets the number in mono. */
const figured = (count: number, noun: string) => (
  <>
    <span class="fig">{count}</span> {noun}
    {count === 1 ? '' : 's'}
  </>
);
/** Past this many rows a list takes letter heads and the jump rail. */
const phoneLetterRows = 30;
const desktopLetterRows = 12;
// The last read of each index shows at once when the pane opens again, while a fresh read replaces it.
const directoryReads = new WeakMap<WorkshopClient, NoteIndex>();
const kindReads = new WeakMap<WorkshopClient, Map<string, KindIndex>>();
const noteAttributes = attributeDefinitions('notes');

export function IndexPane(props: IndexPaneProps) {
  return (
    <Switch>
      <Match when={props.kindKey === 'all'}>
        <IndexDirectory {...props} />
      </Match>
      <Match when={props.kindKey === 'question'}>
        <QuestionLedger
          workshop={props.workshop}
          onActivate={props.onActivate}
          onOpen={props.onOpen}
          newQuestion={members => <NewKindAction {...props} members={members} />}
        />
      </Match>
      <Match when={true}>
        <KindIndexPane {...props} />
      </Match>
    </Switch>
  );
}

/** A single register lists note kinds and tag-only types in the sidebar's order. */
export function IndexDirectory(props: IndexPaneProps) {
  const changes = createSettledChanges(props.workshop, noteIndexTopics);
  const cached = directoryReads.get(props.workshop);
  const [index] = createResource(
    changes,
    () =>
      props.workshop.api.noteIndex().then(result => {
        directoryReads.set(props.workshop, result);
        return result;
      }),
    cached ? { initialValue: cached } : {},
  );
  const slow = createSlowFlag(() => !index.latest && !index.error);
  let scroll!: HTMLDivElement;
  const onFields = (event: MouseEvent) => props.onOpen({ kind: 'fields' }, opensBeside(event));
  onMount(() => {
    scroll.scrollTop = props.view.scroll;
  });
  return (
    <div
      ref={scroll}
      class="index-pane index-directory"
      role="region"
      tabIndex={0}
      aria-label="Index"
      aria-busy={index.loading}
      data-pane-pending={!index.latest && !index.error ? '' : undefined}
      onFocusIn={props.onActivate}
      onScroll={() => props.onViewChange({ scroll: scroll.scrollTop })}
    >
      <div class="index-sheet">
        <p class="index-eyebrow">Index</p>
        <div class="index-head">
          <h1>Index</h1>
          <Show when={index.latest}>
            {list => (
              <span class="index-tally">
                {tally(list().notes, 'note')} · {tally(list().kinds.length, 'type')}
              </span>
            )}
          </Show>
        </div>
        <Show when={index.error}>
          <p class="error" role="alert">
            Couldn’t load the index · {String(index.error)}
          </p>
        </Show>
        <Show
          when={index.latest}
          fallback={
            <Show when={slow()}>
              <p class="empty-state" role="status">
                Loading types…
              </p>
            </Show>
          }
        >
          {list => (
            <Show when={list().kinds.length} fallback={<p class="empty-state">No types yet.</p>}>
              <div class="index-directory-list">
                <For each={['notes', 'sources', 'work', 'tags', 'loose'] as const}>
                  {shelf => (
                    <>
                      <For each={list().kinds.filter(kind => kind.shelf === shelf)}>
                        {kind => (
                          <div class="index-directory-row">
                            <Icon name={noteKindIcon(kind)} />
                            <Button
                              class="index-directory-name"
                              onClick={event => props.onOpen(indexKindTarget(kind), opensBeside(event))}
                            >
                              {kindLabel(kind)}
                            </Button>
                            <span class="index-directory-count">
                              {tagOnly(kind)
                                ? `${kind.tagged_block_count.toLocaleString()} tagged`
                                : kindTally(kind.count, kind.key)}
                            </span>
                            <Button
                              class="index-directory-open"
                              label={`Open ${kindLabel(kind)} ${tagOnly(kind) ? 'table' : 'list'}`}
                              onClick={event => props.onOpen(indexKindList(kind), opensBeside(event))}
                            >
                              Open {tagOnly(kind) ? 'table' : 'list'}
                              <Icon name="right" />
                            </Button>
                          </div>
                        )}
                      </For>
                      <Show when={shelf === 'notes'}>
                        <div class="index-directory-row">
                          <Icon name="field" />
                          <Button class="index-directory-name" onClick={onFields}>
                            Fields
                          </Button>
                          <span class="index-directory-count">{tally(list().fields, 'field')}</span>
                          <Button class="index-directory-open" label="Open Fields register" onClick={onFields}>
                            Open register
                            <Icon name="right" />
                          </Button>
                        </div>
                      </Show>
                    </>
                  )}
                </For>
                <For each={list().spreads}>
                  {spread => (
                    <div class="index-directory-row">
                      <Icon name="panes" />
                      <Button
                        class="index-directory-name"
                        onClick={event => props.onOpen({ kind: 'page', pageId: spread.id }, opensBeside(event))}
                      >
                        {spread.title}
                      </Button>
                      <span class="index-directory-count">Spread</span>
                      <Button
                        class="index-directory-open"
                        onClick={event => props.onOpen({ kind: 'page', pageId: spread.id }, opensBeside(event))}
                      >
                        Open spread
                        <Icon name="right" />
                      </Button>
                    </div>
                  )}
                </For>
              </div>
            </Show>
          )}
        </Show>
      </div>
    </div>
  );
}

/** A byline never breaks inside `et al.`: the stored name keeps its plain space, the display joins it. */
const joinEtAl = (name: string) => name.replace(/\bet al\./g, 'et\u00A0al.');

/** Finding aids share one batched read; Unfiled is a queue, Sources a bibliography. */
function KindIndexPane(props: IndexPaneProps) {
  const changes = createSettledChanges(props.workshop);
  // Finding-aid rows quote each note's own prose, so ordinary text changes them.
  const typeChanges = createSettledChanges(props.workshop, ['types']);
  const libraryChanges = createSettledChanges(props.workshop, ['library']);
  const fieldChanges = createSettledChanges(props.workshop, ['fields']);
  // Filing and merging refresh at once rather than after the settle delay.
  const [version, setVersion] = createSignal(0);
  const [letter, setLetter] = createSignal('');
  // Reporting a new inspector or filter replaces the history entry, not the kind being read.
  const kindKey = createMemo(() => props.kindKey);
  const filing = createMemo(() => (kindKey() === 'unfiled' ? props.view.filing : undefined));
  const filter = createMemo(() => filing()?.filter ?? 'all');
  const [filingSelection, setFilingSelection] = createSignal<ReadonlySet<string>>(new Set());
  let selectionAnchor: string | undefined;
  const lastFiling = createMemo(() => filing()?.undo);
  const filed = createMemo(() => {
    const change = lastFiling();
    return change && undoFilingOperations(change, id => props.workshop.lookup(id)()?.revision);
  });
  const [popup, setPopup] = createSignal<NotePopup>();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal('');
  createEffect(() => {
    kindKey();
    setLetter('');
    setPopup(undefined);
    setFilingSelection(new Set<string>());
    selectionAnchor = undefined;
  });
  const reads = kindReads.get(props.workshop) ?? new Map<string, KindIndex>();
  kindReads.set(props.workshop, reads);
  const cached = reads.get(props.kindKey);
  const [index] = createResource(
    () => [kindKey(), changes(), version()] as const,
    ([key]) =>
      props.workshop.api.kindNotes(key).then(result => {
        reads.set(key, result);
        return result;
      }),
    cached ? { initialValue: cached } : {},
  );
  const typeId = () => props.kind?.type_id ?? (props.kindKey.startsWith('type:') ? props.kindKey.slice(5) : undefined);
  const [type] = createResource(
    () => (typeId() ? ([typeId()!, typeChanges(), version()] as const) : false),
    ([id]) => props.workshop.api.type(id),
  );
  const isCollection = createMemo(() => titleKey(props.kind?.name ?? type()?.page.text ?? '') === 'collection');
  // The bibliography uses the same current-snapshot predicate as Library source menus.
  const [readableSources] = createResource(
    () => (props.kindKey === 'source' ? ([libraryChanges(), version()] as const) : false),
    async () => {
      const result = await props.workshop.api.library({ limit: null });
      return new Set(result.rows.filter(row => row.source.current_snapshot_id).map(row => row.page.id));
    },
  );
  const [collectionCounts] = createResource(
    () => (isCollection() && index.latest ? ([index.latest.notes, libraryChanges(), version()] as const) : false),
    async ([notes]) =>
      new Map(
        await Promise.all(
          notes.map(async note => {
            const result = await props.workshop.api.library({ collection_id: note.id, limit: 0 });
            return [note.id, result.total] as const;
          }),
        ),
      ),
  );
  const [query, setQuery] = createSignal<Query>(
    copyQuery(
      props.view.noteQuery ?? {
        ...typeQuery(typeId() ?? null),
        note_kind: props.kindKey,
        note_view: { layout: 'index', grouping: 'letter' },
      },
    ),
  );
  const [groupMenu, setGroupMenu] = createSignal<HTMLElement>();
  const [filterMenu, setFilterMenu] = createSignal<HTMLElement>();
  const [saveAnchor, setSaveAnchor] = createSignal<HTMLElement>();
  const [optionsAnchor, setOptionsAnchor] = createSignal<HTMLElement>();
  const [selecting, setSelecting] = createSignal(false);
  const [picked, setPicked] = createSignal<string[]>([]);
  let pickAnchor: string | undefined;
  const noteMode = () => props.kindKey !== 'unfiled';
  const grouping = () => query().note_view?.grouping ?? 'letter';
  const wholeKind = createMemo(() => wholeKindIndex(query(), props.kindKey, typeId() ?? null));
  const report = (next = query(), state = filing()) =>
    props.onViewChange({
      scroll: scroll?.scrollTop ?? 0,
      noteQuery: copyQuery(next),
      viewId: props.view.viewId,
      filing: state,
    });
  const updateFiling = (patch: Partial<FilingState>) => report(query(), { filter: filter(), ...filing(), ...patch });
  const inspect = (id: string) => {
    if (!noteMode() && filing()?.inspected !== id) updateFiling({ inspected: id });
  };
  const updateQuery = (next: Query) => {
    const value = copyQuery(retainFieldNames(next));
    setQuery(value);
    setPicked([]);
    report(value);
  };
  const [definitions] = createResource(
    () => (noteMode() ? [fieldChanges()] : false),
    () => props.workshop.api.fields(),
  );
  // Notes lacking a required field: the type counts tagged blocks too, which this index does not list.
  const [incomplete] = createResource(
    () =>
      type.latest?.required?.some(field => field.missing > 0) && index.latest
        ? ([type.latest, index.latest] as const)
        : false,
    async ([value, kind]) => {
      const notes = new Set(kind.notes.map(note => note.id));
      return Promise.all(
        value.required
          .filter(field => field.missing > 0)
          .map(async required => {
            const result = await props.workshop.api.query({
              type: value.page.id,
              text: null,
              filters: [missingFilter(required.field_id)],
              sort: [],
              limit: null,
            });
            return {
              field_id: required.field_id,
              owners: new Set(result.rows.map(row => row.block.block.id).filter(id => notes.has(id))),
            };
          }),
      );
    },
  );
  const fieldName = (id: string) => definitions.latest?.fields.find(field => field.id === id)?.name;
  const needs = (note: string) =>
    incomplete.latest
      ?.filter(field => field.owners.has(note))
      .map(field => fieldName(field.field_id))
      .filter(Boolean)
      .join(', ');
  const showMissing = (field: string) =>
    updateQuery({
      ...query(),
      filters: [
        ...query().filters.filter(filter => !(filter.field === field && filter.op === 'empty')),
        missingFilter(field),
      ],
    });
  const missingFields = createMemo(() => (definitions() ? missingQueryFields(query(), definitions()!.fields) : []));
  const [matches] = createResource(
    () =>
      noteMode() && !wholeKind() && definitions() && !definitions.loading && !missingFields().length
        ? ([query(), changes(), version()] as const)
        : false,
    async ([value]) => {
      const result = await props.workshop.api.query({ ...value, offset: 0, limit: 2000 });
      return { query: value, result };
    },
  );
  const [kindFields] = createResource(
    () => (noteMode() && (groupMenu() || filterMenu()) ? ([props.kindKey, changes()] as const) : false),
    async ([key]) =>
      (await props.workshop.api.query({ ...typeQuery(typeId() ?? null), note_kind: key, limit: 0 })).fields,
  );
  const savedViewId = createMemo(() => props.view.viewId);
  const targetQuery = props.targetQuery;
  let observedSaved: View | undefined;
  const savedQuery = createTopicQuery<string, View>({
    workshop: props.workshop,
    topics: ['views'],
    key: () => savedViewId() ?? false,
    fetcher: (id, signal) => props.workshop.api.view(id, signal),
    onSuccess: next => {
      untrack(() => {
        const previous = observedSaved?.query ?? targetQuery;
        const refresh = refreshedQuery(
          query(),
          previous && noteIndexQuery(previous, props.kindKey),
          noteIndexQuery(next.query, props.kindKey),
        );
        if (refresh) updateQuery(refresh);
        observedSaved = next;
      });
    },
  });
  const saved = savedQuery.data;
  const setSaved = savedQuery.mutate;
  const removeMissingField = async (id: string) => {
    if (busy()) return;
    setBusy(true);
    setError('');
    try {
      const next = removeQueryField(query(), id);
      const current = saved();
      if (current) {
        await props.workshop.commit(
          [{ op: 'save_view', id: current.id, base_revision: current.revision, name: current.name, query: next }],
          'Remove missing field from view',
        );
        setSaved({ ...current, query: next, revision: current.revision + 1 });
      }
      updateQuery(next);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };
  const display = createMemo<FindingAidSnapshot | undefined>(previous =>
    settleFindingAid(
      previous,
      index.error ? undefined : index.latest,
      query(),
      !noteMode() || wholeKind(),
      matches.error ? undefined : matches.latest,
    ),
  );
  const shown = () => display()?.index;
  const groups = () => display()?.groups ?? [];
  const displayedGrouping = () => display()?.grouping;
  // A phone sets letter heads only when letters share a row or the list is long, and the jump rail only for a long one:
  // nine people under nine different letters need neither.
  const entryCount = () => groups().reduce((total, group) => total + group.entries.length, 0);
  const letterThreshold = () => (cover() ? phoneLetterRows : desktopLetterRows);
  const headed = () =>
    displayedGrouping() !== 'letter' ||
    entryCount() > letterThreshold() ||
    (cover() && groups().some(group => group.entries.length > 1));
  const railed = () => displayedGrouping() === 'letter' && entryCount() > letterThreshold();
  const pending = () => !display() && !index.error && !definitions.error && !matches.error && !missingFields().length;
  const slow = createSlowFlag(pending);
  const toggleSelection = (id: string, extend: boolean) => {
    const order = [
      ...new Set(
        groups().flatMap(group => group.entries.flatMap(entry => (entry.kind === 'note' ? [entry.note.id] : []))),
      ),
    ];
    if (extend && pickAnchor && order.includes(pickAnchor)) {
      const from = order.indexOf(pickAnchor);
      const to = order.indexOf(id);
      setPicked(values => [...new Set([...values, ...order.slice(Math.min(from, to), Math.max(from, to) + 1)])]);
    } else {
      setPicked(values => (values.includes(id) ? values.filter(value => value !== id) : [...values, id]));
      pickAnchor = id;
    }
  };
  const selectOrOpen = (note: NoteEntry, event: MouseEvent) => {
    if ((cover() && selecting()) || event.shiftKey) toggleSelection(note.id, event.shiftKey);
    else openNote(note, event);
  };
  const tableOriginal = () => (props.view.viewId ? (saved()?.query ?? targetQuery) : undefined);
  const tableDraft = createMemo(() => noteTableQuery(query(), tableOriginal()));
  // A tag's Table also lists blocks it merely tags, which the note List never counts, so it is counted on its own.
  const countsTable = () =>
    !!(
      noteMode() &&
      typeId() &&
      !missingFields().length &&
      index.latest &&
      (!props.kind || !('tagged_block_count' in props.kind) || props.kind.tagged_block_count > 0)
    );
  const [tableTotal] = createResource(
    () => (countsTable() ? ([tableDraft(), changes(), version()] as const) : false),
    async ([value]) => (await props.workshop.api.query({ ...value, offset: 0, limit: 0 })).total,
  );
  // Until the Table's own count arrives it shows none rather than the List's, which may be zero.
  const tableCount = () => (missingFields().length ? undefined : countsTable() ? tableTotal.latest : count());
  const openTable = (event: MouseEvent) => {
    const viewId = props.view.viewId ?? null;
    const original = tableOriginal();
    const draft = tableDraft();
    props.onOpen(
      { kind: 'table', typeId: draft.type, viewId, query: original ?? draft },
      opensBeside(event),
      original ? { scroll: 0, query: draft } : undefined,
    );
  };
  const saveView = async (name: string) => {
    if (!name.trim() || busy()) return;
    setBusy(true);
    setError('');
    try {
      const id = ulid();
      await props.workshop.commit([
        { op: 'save_view', id, base_revision: null, name: name.trim(), query: copyQuery(query()) },
      ]);
      setSaveAnchor(undefined);
      props.onOpen({ kind: 'index', key: props.kindKey, viewId: id, query: copyQuery(query()) }, false);
    } catch (reason) {
      setError(String(reason));
      throw reason;
    } finally {
      setBusy(false);
    }
  };
  const title = createMemo(() => {
    const kind = props.kind;
    return kind
      ? 'tagged_block_count' in kind
        ? kindLabel(kind)
        : kind.plural
      : (type()?.page.text ??
          (props.kindKey === 'unfiled' ? 'Unfiled' : props.kindKey === 'source' ? 'Sources' : 'Index'));
  });
  const count = () => display()?.count;
  const summary = (note: NoteEntry) => shown()?.summaries[note.id];
  const lookup = (id: string) => props.workshop.lookup(id);
  const preview = (note: NoteEntry) => readableText(summary(note)?.preview ?? '', lookup);
  // A page entry is titled as its page is; a tagged block entry keeps its tags as words.
  const entryTitle = (note: NoteEntry) =>
    note.id === note.page_id ? displayTitle(note.title, lookup) : readableText(note.title, lookup);
  const entryApparatus = (value: NoteSummary) => {
    const field = value.field ? plainText(value.field.value, lookup) : '';
    const counted = value.block_count
      ? figured(value.block_count, 'note')
      : value.backlinks
        ? figured(value.backlinks, 'backlink')
        : undefined;
    return field && counted ? (
      <>
        {field} · {counted}
      </>
    ) : (
      field || counted
    );
  };
  // The inspector's opening prose continues from the preview rather than repeating it.
  const excerpt = (note: NoteEntry) =>
    (summary(note)?.prose_excerpt ?? [])
      .map(text => readableText(text, lookup))
      .filter(text => text.trim() && text.trim() !== preview(note).trim());
  const queue = createMemo(() => filingGroups(index.latest?.notes ?? [], index.latest?.summaries ?? {}));
  const visibleQueue = createMemo(() => {
    const key = filter();
    return key === 'all' ? queue().text.concat(queue().blank) : queue()[key];
  });
  const selectedForFiling = createMemo(() => visibleQueue().filter(note => filingSelection().has(note.id)));
  const clearFilingSelection = () => {
    setFilingSelection(new Set<string>());
    selectionAnchor = undefined;
  };
  const changeFilter = (value: FilingState['filter']) => {
    updateFiling({ filter: value, inspected: undefined });
    clearFilingSelection();
  };
  const selectForFiling = (note: NoteEntry, range: boolean) => {
    const notes = visibleQueue();
    const start = notes.findIndex(row => row.id === selectionAnchor);
    const end = notes.findIndex(row => row.id === note.id);
    setFilingSelection(previous => {
      const next = new Set(previous);
      if (range && start >= 0)
        for (const row of notes.slice(Math.min(start, end), Math.max(start, end) + 1)) next.add(row.id);
      else if (next.has(note.id)) next.delete(note.id);
      else next.add(note.id);
      return next;
    });
    if (!range || start < 0) selectionAnchor = note.id;
  };
  const selectedNote = createMemo(() => inspectedNote(visibleQueue(), filing()?.inspected));
  const [actionCapabilities] = createResource(
    () => {
      const ids = [...new Set([selectedNote()?.id, popup()?.note.id].filter((id): id is string => !!id))];
      return [ids, changes()] as const;
    },
    async ([ids]) =>
      new Map(await Promise.all(ids.map(async id => [id, await props.workshop.api.capabilities(id)] as const))),
  );
  const actionReason = (note: NoteEntry, action: 'delete' | 'merge') => {
    const capabilities = actionCapabilities()?.get(note.id);
    return actionCapabilities.error
      ? String(actionCapabilities.error)
      : !capabilities
        ? 'Note is still loading.'
        : builtInTagReason(note.title, capabilities, action);
  };
  const openNote = (note: NoteEntry, event: MouseEvent) => {
    inspect(note.id);
    props.onOpen(
      { kind: 'page', pageId: note.page_id, blockId: note.id !== note.page_id ? note.id : undefined },
      listOpensBeside(event, !!props.neighbour),
    );
  };
  const showPopup = (kind: NotePopup['kind'], note: NoteEntry, anchor: HTMLElement) => {
    inspect(note.id);
    setError('');
    setPopup({ kind, note, anchor });
  };
  let scroll!: HTMLDivElement;
  const didFile = (state: NotePopup, change: FiledNotes) => {
    const ids = new Set(change.pages.map(page => page.id));
    const rows = visibleQueue();
    const at = rows.findIndex(note => ids.has(note.id));
    const next =
      rows.slice(at + 1).find(note => !ids.has(note.id)) ??
      rows
        .slice(0, at)
        .reverse()
        .find(note => !ids.has(note.id));
    // Let the picker hand off focus at dismissal, only if the user hasn't already moved it.
    if (popup() === state) {
      state.afterFiling =
        (next && scroll.querySelector<HTMLElement>(`[data-note-id="${CSS.escape(next.id)}"] .index-file`)) ?? scroll;
      setPopup(undefined);
      clearFilingSelection();
      updateFiling({ inspected: next?.id, undo: change });
    } else updateFiling({ undo: change });
    setVersion(value => value + 1);
  };
  const undoFiling = async () => {
    const inverse = filed();
    if (!inverse || busy()) return;
    const change = lastFiling();
    setBusy(true);
    setError('');
    try {
      await props.workshop.commit(inverse, 'Undo filing notes');
      if (lastFiling() === change) updateFiling({ undo: undefined });
      setVersion(value => value + 1);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };
  onMount(() => {
    if (props.view.scroll) scroll.scrollTop = props.view.scroll;
  });
  const jump = (value: string) => {
    setLetter(value);
    scroll.querySelector(`[data-letter="${value}"]`)?.scrollIntoView({ block: 'start' });
  };
  const scrollChanged = () => {
    report();
    const top =
      scroll.getBoundingClientRect().top + parseFloat(getComputedStyle(scroll).getPropertyValue('--page-top-space'));
    const visible = Array.from(scroll.querySelectorAll<HTMLElement>('[data-letter]')).find(
      group => group.getBoundingClientRect().bottom > top,
    );
    if (visible) setLetter(visible.dataset.letter ?? '');
  };
  const deleteNote = async (note: NoteEntry) => {
    if (!props.onDeletePages || busy()) return;
    setBusy(true);
    setError('');
    try {
      await props.onDeletePages([{ id: note.id, title: note.title }]);
      setPopup(undefined);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  /** A row is rebuilt by background writes, so the opener is found again by note id, not kept as an element. */
  const noteOpener = (state: NotePopup): HTMLElement | null =>
    state.anchor.isConnected
      ? state.anchor
      : scroll.querySelector<HTMLElement>(`[data-note-actions="${CSS.escape(state.note.id)}"]`);
  const editorOpen = () => !!(groupMenu() || filterMenu() || saveAnchor());
  /** Leaving the options sheet takes its editors with it, so none reappears as a sheet of its own. */
  const closeOptions = () =>
    batch(() => {
      setGroupMenu(undefined);
      setFilterMenu(undefined);
      setSaveAnchor(undefined);
      setOptionsAnchor(undefined);
    });
  // Dismissing the sheet (Escape, scrim) first backs out of an open editor to the options list.
  const dismissOptions = () => {
    if (!editorOpen()) {
      closeOptions();
      return;
    }
    // The options item that opened the editor takes focus back, so the keyboard stays inside the sheet.
    const opener = groupMenu() ?? filterMenu() ?? saveAnchor();
    batch(() => {
      setGroupMenu(undefined);
      setFilterMenu(undefined);
      setSaveAnchor(undefined);
    });
    requestAnimationFrame(() => {
      if (opener?.isConnected && optionsAnchor()) opener.focus({ preventScroll: true });
    });
  };
  // On a phone the options sheet is the one popup surface: Group, Filters and Save as view open inside it, not as sheets on sheets.
  const optionEditors = () => (
    <>
      <Show when={groupMenu()}>
        {anchor => (
          <Menu
            anchor={anchor()}
            label="Group"
            onDismiss={() => setGroupMenu(undefined)}
            items={[
              ...Object.entries({
                letter: 'Letter',
                source: 'Source cited',
                link: 'Note linked',
                created: 'Created month',
              }).map(([key, label]) => ({
                label,
                checked: grouping() === key,
                action: () => updateQuery({ ...query(), note_view: { layout: 'index', grouping: key } }),
              })),
              ...(kindFields() ?? []).map(field => ({
                label: field.name,
                checked: grouping() === `field:${field.id}`,
                action: () =>
                  updateQuery({ ...query(), note_view: { layout: 'index', grouping: `field:${field.id}` } }),
              })),
            ]}
          />
        )}
      </Show>
      <Show when={filterMenu()}>
        {anchor => (
          <FilterPopup
            anchor={anchor()}
            initialField=""
            fields={kindFields() ?? []}
            workshop={props.workshop}
            sheet={cover()}
            onDismiss={() => setFilterMenu(undefined)}
            onAdd={filter => {
              updateQuery(addFilter(query(), filter));
              setFilterMenu(undefined);
            }}
          />
        )}
      </Show>
      <Show when={saveAnchor()}>
        {anchor => (
          <SavedViewNamePopup
            anchor={anchor()}
            placement={cover() ? 'sheet' : 'anchor'}
            label="Save as view…"
            busy={busy()}
            onDismiss={() => setSaveAnchor(undefined)}
            onSave={saveView}
          />
        )}
      </Show>
    </>
  );
  // The Fields eyebrow. A plain click on this tab is already the index, so it scrolls to the top; beside, and a saved view, open that index.
  const openTypeIndex = (event: MouseEvent) => {
    const beside = opensBeside(event);
    if (!beside && !props.view.viewId) {
      scroll.scrollTop = 0;
      return;
    }
    props.onOpen({ kind: 'index', key: props.kind?.key ?? props.kindKey }, beside);
  };
  return (
    <div
      ref={scroll}
      class={`index-pane ${props.kindKey === 'unfiled' ? 'index-unfiled' : props.kindKey === 'source' ? 'index-sources' : ''}`}
      classList={{ 'index-selecting': selecting() }}
      role="region"
      tabIndex={0}
      aria-label={`${title()} list`}
      aria-busy={index.loading || definitions.loading || matches.loading}
      data-pane-pending={pending() ? '' : undefined}
      onFocusIn={props.onActivate}
      onScroll={scrollChanged}
    >
      <div class="index-sheet">
        <Show when={!cover() && (props.kindKey === 'unfiled' || props.kindKey === 'source')}>
          <p class="index-eyebrow index-kind-eyebrow">
            {props.kindKey === 'unfiled' ? 'Filing queue' : 'Bibliography'}
          </p>
        </Show>
        {/* Show the parent type eyebrow only for saved views or phone layout; a root kind index already carries its name in H1. */}
        <Show
          when={
            !!typeId() &&
            (cover() || (!!props.view.viewId && props.kindKey !== 'source' && props.kindKey !== 'unfiled'))
          }
        >
          <div class="fields-register">
            <Button class="type-fields-crumb" onClick={openTypeIndex}>
              {title()}
            </Button>
          </div>
        </Show>
        <div class="index-head">
          <h1>
            <Icon name={noteKindIcon(props.kind ?? props.kindKey)} />
            {saved()?.name ?? title()}
          </h1>
          <Show when={count() != null && !missingFields().length}>
            <Show when={cover()} fallback={<span class="index-tally">{kindTally(count()!, props.kindKey)}</span>}>
              <span class="index-census">
                <span class="fig">{count()!.toLocaleString()}</span> {censusNoun(count()!, props.kindKey, props.kind)}
                {props.kindKey === 'unfiled' ? ' · filing queue' : props.kindKey === 'source' ? ' · bibliography' : ''}
              </span>
            </Show>
          </Show>
          <Show when={noteMode() && !missingFields().length}>
            <RequiredGaps
              gaps={incomplete.latest?.map(field => ({ field_id: field.field_id, missing: field.owners.size }))}
              name={fieldName}
              onShow={showMissing}
            />
          </Show>
          <NewKindAction
            kindKey={props.kindKey}
            kind={props.kind}
            onCreate={props.onCreate}
            onOpen={props.onOpen}
            onNewAction={props.onNewAction}
            members={index.latest?.notes}
          />
        </div>
        <Show when={typeId()}>
          {id => (
            <TypeModeTabs
              active="index"
              indexCount={missingFields().length ? undefined : count()}
              tableCount={tableCount()}
              fieldsCount={type()?.fields.length}
              cardsCount={type()?.card_templates}
              onCards={event => props.onOpen({ kind: 'cards', typeId: id() }, opensBeside(event))}
              onIndex={() => {
                scroll.scrollTop = 0;
              }}
              onTable={openTable}
              onFields={event => props.onOpen({ kind: 'fields', typeId: id() }, opensBeside(event))}
            />
          )}
        </Show>
        <Show when={noteMode()}>
          <Show when={!typeId()}>
            <div class="type-mode-tabs mode-tabs tab-strip" role="group" aria-label="Note view">
              <Button aria-pressed="true">
                List <span class="faint">{missingFields().length ? undefined : count()}</span>
              </Button>
              <Button onClick={openTable}>
                Table <span class="faint">{missingFields().length ? undefined : count()}</span>
              </Button>
            </div>
          </Show>
          <NoteFind query={query()} plural={title()} workshop={props.workshop} onChange={updateQuery}>
            <Button
              class="bordered index-desktop-control"
              aria-haspopup="menu"
              onClick={event => setGroupMenu(event.currentTarget)}
            >
              Group <Icon name="down" />
            </Button>
            <Button class="bordered index-desktop-control" onClick={event => setFilterMenu(event.currentTarget)}>
              Filters
            </Button>
            <Button class="bordered index-desktop-control" onClick={event => setSaveAnchor(event.currentTarget)}>
              Save as view…
            </Button>
            <Button
              kind="plain"
              class="index-phone-control"
              icon="filter"
              label="List options"
              aria-haspopup="dialog"
              aria-expanded={!!optionsAnchor()}
              onClick={event => setOptionsAnchor(event.currentTarget)}
            />
          </NoteFind>
          <Show when={definitions() && query().filters.length}>
            <div class="table-query-chips">
              <For each={query().filters}>
                {(filter, at) => (
                  <span class="table-chip">
                    {filterLabel(
                      filter,
                      [...noteAttributes, ...(definitions()?.fields ?? [])],
                      props.workshop,
                      query().field_names,
                    )}
                    <Button label="Remove filter" onClick={() => updateQuery(removeFilter(query(), at()))}>
                      ×
                    </Button>
                  </span>
                )}
              </For>
            </div>
          </Show>
          <Show when={missingFields().length}>
            <MissingFields
              fields={missingFields()}
              busy={busy()}
              onRemove={id => {
                void removeMissingField(id);
              }}
            />
            <p class="faint">Results paused; remove the missing field or undo its deletion.</p>
          </Show>
          <Show when={error() || definitions.error}>
            <p class="error" role="alert">
              {error() || String(definitions.error)}
            </p>
          </Show>
          <Show when={picked().length || selecting()}>
            <div class="index-selection" role="status">
              <span>{picked().length} selected</span>
              <Show when={props.onSpread}>
                <Button
                  disabled={picked().length < 2 || picked().length > 5}
                  title={picked().length < 2 || picked().length > 5 ? 'Select two to five notes' : undefined}
                  onClick={event => props.onSpread?.(picked(), opensBeside(event))}
                >
                  Spread
                </Button>
              </Show>
              <Button onClick={() => setPicked([])}>Clear</Button>
              <Show when={selecting()}>
                <Button
                  onClick={() => {
                    setSelecting(false);
                    setPicked([]);
                  }}
                >
                  Done
                </Button>
              </Show>
            </div>
          </Show>
          <Show when={matches.error}>
            <p class="error" role="alert">
              {String(matches.error)}
            </p>
          </Show>
        </Show>
        <Show when={index.error}>
          <p class="error" role="alert">
            Couldn’t load this index · {String(index.error)}
          </p>
        </Show>
        <Show when={readableSources.error || collectionCounts.error}>
          <p class="error" role="alert">
            Couldn’t load source details · {String(readableSources.error || collectionCounts.error)}
          </p>
        </Show>
        <Show when={!missingFields().length}>
          <Show
            when={shown()}
            fallback={
              <Show when={slow()}>
                <p class="empty-state" role="status">
                  Loading notes…
                </p>
              </Show>
            }
          >
            <Switch>
              <Match when={props.kindKey === 'unfiled'}>
                <div
                  class="index-queue-tabs mode-tabs tab-strip"
                  data-mode-panel=".index-queue-layout"
                  role="group"
                  aria-label="Filing queue"
                >
                  <Button aria-pressed={filter() === 'all'} onClick={() => changeFilter('all')}>
                    All <span class="faint">{index.latest!.notes.length}</span>
                  </Button>
                  <For each={filingSections}>
                    {group => (
                      <Button aria-pressed={filter() === group.key} onClick={() => changeFilter(group.key)}>
                        {group.label} <span class="faint">{queue()[group.key].length}</span>
                      </Button>
                    )}
                  </For>
                </div>
                <Show when={filed()}>
                  {change => (
                    <div class="index-filing-status" role="status">
                      <span>Filed {tally(change().length, 'note')}.</span>
                      <Button disabled={busy()} onClick={() => void undoFiling()}>
                        Undo
                      </Button>
                    </div>
                  )}
                </Show>
                <Show when={error()}>
                  <p class="error" role="alert">
                    {error()}
                  </p>
                </Show>
                <Show when={index.latest!.notes.length} fallback={<p class="empty-state">No unfiled notes.</p>}>
                  <div class="index-queue-layout">
                    <div class="index-queue-list">
                      <Show when={selectedForFiling().length}>
                        <div class="index-filing-selection" role="group" aria-label="Selected notes">
                          <span>{selectedForFiling().length} selected</span>
                          <Button
                            class="bordered"
                            onClick={event => {
                              const notes = selectedForFiling();
                              setError('');
                              setPopup({ kind: 'file', note: notes[0]!, notes, anchor: event.currentTarget });
                            }}
                          >
                            File…
                          </Button>
                          <Button onClick={clearFilingSelection}>Clear</Button>
                        </div>
                      </Show>
                      <For
                        each={filingSections.filter(
                          group => queue()[group.key].length && (filter() === 'all' || group.key === filter()),
                        )}
                      >
                        {group => (
                          <section class="index-queue-group" aria-label={group.label}>
                            <h2>
                              {group.label}
                              <span class="section-rule" />
                              <span class="faint">{queue()[group.key].length}</span>
                            </h2>
                            <For each={queue()[group.key].map(note => note.id)}>
                              {(id, at) => {
                                // Keep the controls mounted while a fresh read replaces the note objects.
                                const note = () => queue()[group.key][at()]!;
                                return (
                                  <div
                                    class="index-queue-row"
                                    data-note-id={id}
                                    classList={{
                                      selected: selectedNote()?.id === id,
                                      'filing-selected': filingSelection().has(id),
                                    }}
                                    onKeyDown={event => {
                                      if (
                                        event.key.toLowerCase() === 'x' &&
                                        !event.metaKey &&
                                        !event.ctrlKey &&
                                        !event.altKey &&
                                        !(event.target instanceof HTMLInputElement)
                                      ) {
                                        event.preventDefault();
                                        selectForFiling(note(), event.shiftKey);
                                      }
                                    }}
                                    onClick={event => {
                                      if (
                                        !(event.metaKey || event.ctrlKey || event.shiftKey) ||
                                        (event.target instanceof Element &&
                                          event.target.closest('.index-queue-actions, .index-queue-check'))
                                      )
                                        return;
                                      event.preventDefault();
                                      selectForFiling(note(), event.shiftKey);
                                    }}
                                  >
                                    <input
                                      class="index-queue-check"
                                      type="checkbox"
                                      aria-label={`Select ${note().title}`}
                                      checked={filingSelection().has(id)}
                                      onClick={event => {
                                        event.stopPropagation();
                                        selectForFiling(note(), event.shiftKey);
                                        event.currentTarget.checked = filingSelection().has(id);
                                      }}
                                    />
                                    <button
                                      class="index-queue-note"
                                      type="button"
                                      data-open-page={id}
                                      data-open-label={note().title}
                                      aria-pressed={selectedNote()?.id === id}
                                      onClick={event => {
                                        if (event.metaKey || event.ctrlKey || event.shiftKey) return;
                                        if (cover()) openNote(note(), event);
                                        else inspect(id);
                                      }}
                                    >
                                      <span class="index-entry-title" title={note().title}>
                                        {note().title}
                                      </span>
                                      <Show
                                        when={preview(note())}
                                        fallback={
                                          <span class="index-preview index-blank-preview">
                                            {summary(note())?.referenced_from.length
                                              ? `Referenced by ${summary(note())!
                                                  .referenced_from.map(page => displayTitle(page.title, lookup))
                                                  .join(' · ')}`
                                              : 'No text yet'}
                                          </span>
                                        }
                                      >
                                        <span class="index-preview">{preview(note())}</span>
                                      </Show>
                                      <span class="index-apparatus">{apparatus(summary(note()))}</span>
                                    </button>
                                    <div class="index-queue-actions">
                                      <Button
                                        class="index-file bordered"
                                        onClick={event => showPopup('file', note(), event.currentTarget)}
                                      >
                                        File
                                      </Button>
                                      <Button
                                        class="bordered"
                                        icon="more"
                                        label={`Actions for ${note().title}`}
                                        data-note-actions={id}
                                        onClick={event => showPopup('menu', note(), event.currentTarget)}
                                      />
                                    </div>
                                  </div>
                                );
                              }}
                            </For>
                          </section>
                        )}
                      </For>
                    </div>
                    <Show
                      when={selectedNote()}
                      fallback={
                        <aside class="index-inspector index-inspector-empty" aria-label="Selected note">
                          <p class="index-eyebrow">Selected note</p>
                          <p class="index-apparatus">Select a note to read its opening and file it.</p>
                        </aside>
                      }
                    >
                      {note => (
                        <aside class="index-inspector" aria-label="Selected note">
                          <p class="index-eyebrow">Selected note</p>
                          <h2>{note().title}</h2>
                          <p class="index-apparatus">{apparatus(summary(note()))}</p>
                          <Show when={preview(note())}>
                            <p class="index-inspector-preview">{preview(note())}</p>
                          </Show>
                          <Show when={excerpt(note()).length}>
                            <div class="index-inspector-excerpt" aria-label="Opening prose">
                              <For each={excerpt(note())}>{text => <p>{text}</p>}</For>
                            </div>
                          </Show>
                          <div class="index-inspector-actions">
                            <Button class="bordered" onClick={event => showPopup('file', note(), event.currentTarget)}>
                              File under a tag…
                            </Button>
                            <Button onClick={event => openNote(note(), event)}>Open note</Button>
                            <Button
                              disabled={!!actionReason(note(), 'merge')}
                              title={actionReason(note(), 'merge')}
                              onClick={event => showPopup('merge', note(), event.currentTarget)}
                            >
                              Merge into…
                            </Button>
                            <Button
                              class="danger"
                              disabled={!!actionReason(note(), 'delete')}
                              title={actionReason(note(), 'delete')}
                              onClick={event => showPopup('delete', note(), event.currentTarget)}
                            >
                              Delete…
                            </Button>
                          </div>
                          <Show when={summary(note())?.referenced_from.length}>
                            <div class="index-incoming">
                              <p class="index-apparatus">Referenced from</p>
                              <For each={summary(note())?.referenced_from}>
                                {page => (
                                  <Button
                                    onClick={event =>
                                      props.onOpen(
                                        { kind: 'page', pageId: page.id },
                                        listOpensBeside(event, !!props.neighbour),
                                      )
                                    }
                                  >
                                    {displayTitle(page.title, lookup)}
                                  </Button>
                                )}
                              </For>
                            </div>
                          </Show>
                        </aside>
                      )}
                    </Show>
                  </div>
                </Show>
              </Match>
              <Match when={props.kindKey === 'source' && displayedGrouping() === 'letter'}>
                <div class="index-source-tabs mode-tabs tab-strip" role="group" aria-label="Sources view">
                  <Button aria-pressed="true">
                    Bibliography <span class="faint">{index.latest!.notes.length}</span>
                  </Button>
                  <Button onClick={event => props.onOpen({ kind: 'library', tab: 'all' }, opensBeside(event))}>
                    Open Library <Icon name="right" />
                  </Button>
                </div>
                <Show
                  when={shown()?.notes.length}
                  fallback={
                    <div class="index-empty">
                      <p class="index-empty-title">No sources yet.</p>
                      <p class="index-empty-hint">
                        Books and articles you add in the Library are listed here with their sigla and citation keys.
                      </p>
                    </div>
                  }
                >
                  <For each={shown()?.notes}>
                    {note => (
                      <article
                        class="index-source-row index-selectable"
                        classList={{ selected: picked().includes(note.id) }}
                      >
                        <label class="index-select-target">
                          <input
                            type="checkbox"
                            class="index-select"
                            aria-label={`Select ${entryTitle(note)}`}
                            checked={picked().includes(note.id)}
                            onClick={event => toggleSelection(note.id, event.shiftKey)}
                          />
                        </label>
                        <span class="index-source-siglum">{summary(note)?.source?.siglum}</span>
                        <div class="index-source-main">
                          <button type="button" class="index-source-title" onClick={event => selectOrOpen(note, event)}>
                            {entryTitle(note)}
                          </button>
                          <Show when={summary(note)?.source}>
                            {source => (
                              <>
                                <Show when={source().authors.length}>
                                  <p class="index-source-byline">
                                    <For each={source().authors}>
                                      {(author, at) => (
                                        <>
                                          {at() ? ' · ' : ''}
                                          <Show when={author.id} fallback={joinEtAl(author.name)}>
                                            {id => (
                                              <Button
                                                onClick={event =>
                                                  props.onOpen(
                                                    { kind: 'page', pageId: id() },
                                                    listOpensBeside(event, !!props.neighbour),
                                                  )
                                                }
                                              >
                                                {joinEtAl(author.name)}
                                              </Button>
                                            )}
                                          </Show>
                                        </>
                                      )}
                                    </For>
                                  </p>
                                </Show>
                                <div class="index-source-footer">
                                  <p class="index-apparatus">
                                    {[
                                      sourceKindLabel(source().form, source().format),
                                      source().publisher,
                                      source().published?.match(/^\d{4}/)?.[0],
                                      source().citation_key,
                                      source().highlights ? tally(source().highlights, 'highlight') : '',
                                      summary(note)!.backlinks ? tally(summary(note)!.backlinks, 'note backlink') : '',
                                    ]
                                      .filter(Boolean)
                                      .join(' · ')}
                                  </p>
                                  <div class="index-source-actions">
                                    <Button onClick={event => openNote(note, event)}>Open source notes</Button>
                                    <Show when={readableSources.latest?.has(note.id)}>
                                      <Button
                                        onClick={event =>
                                          props.onOpen(
                                            { kind: 'reader', sourceId: note.id },
                                            listOpensBeside(event, !!props.neighbour),
                                          )
                                        }
                                      >
                                        Read <Icon name="right" />
                                      </Button>
                                    </Show>
                                  </div>
                                </div>
                              </>
                            )}
                          </Show>
                        </div>
                      </article>
                    )}
                  </For>
                </Show>
              </Match>
              <Match when={true}>
                <Show
                  when={groups().length}
                  fallback={
                    <Show
                      when={index.latest?.notes.length}
                      fallback={<EmptyKind kindKey={props.kindKey} kind={props.kind} onOpen={props.onOpen} />}
                    >
                      <div class="index-empty">
                        <p class="empty-state">No notes found.</p>
                        <Show
                          when={
                            query().filters.length ||
                            query().text ||
                            query().links?.length ||
                            query().from?.length ||
                            query().cites?.length
                          }
                        >
                          <Button
                            class="bordered"
                            onClick={() =>
                              updateQuery({ ...query(), filters: [], text: null, links: [], from: [], cites: [] })
                            }
                          >
                            Clear filters
                          </Button>
                        </Show>
                      </div>
                    </Show>
                  }
                >
                  <Show when={railed()}>
                    <nav class="index-letters mode-tabs tab-strip" aria-label="Jump to letter">
                      <span class="index-jump-label">Jump</span>
                      <For each={groups()}>
                        {group => (
                          <Button
                            aria-pressed={(letter() || groups()[0]?.letter) === group.letter}
                            onClick={() => jump(group.letter)}
                          >
                            {group.letter}
                          </Button>
                        )}
                      </For>
                    </nav>
                  </Show>
                  <div class="index-columns" classList={{ 'index-by-heading': displayedGrouping() !== 'letter' }}>
                    <For each={groups()}>
                      {group => (
                        <section
                          class="index-group"
                          classList={{ 'index-headless': !headed() }}
                          data-letter={displayedGrouping() === 'letter' ? group.letter : undefined}
                          aria-label={group.letter}
                        >
                          <Show when={headed()}>
                            <h2>
                              <Show when={group.siglum}>
                                <span>{group.siglum}</span>
                              </Show>
                              <Show when={group.target} fallback={<span>{group.letter}</span>}>
                                {target => (
                                  <Button
                                    onClick={event =>
                                      props.onOpen(
                                        { kind: 'page', pageId: target() },
                                        listOpensBeside(event, !!props.neighbour),
                                      )
                                    }
                                  >
                                    {group.letter}
                                  </Button>
                                )}
                              </Show>
                              <span class="section-rule" />
                              <span class="index-group-count">{group.noteCount || ''}</span>
                            </h2>
                          </Show>
                          <For each={group.entries}>
                            {entry =>
                              entry.kind === 'note' ? (
                                <div
                                  class="index-selectable"
                                  classList={{ selected: picked().includes(entry.note.id) }}
                                >
                                  <label class="index-select-target">
                                    <input
                                      type="checkbox"
                                      class="index-select"
                                      aria-label={`Select ${entryTitle(entry.note)}`}
                                      checked={picked().includes(entry.note.id)}
                                      onClick={event => toggleSelection(entry.note.id, event.shiftKey)}
                                    />
                                  </label>
                                  <button
                                    type="button"
                                    class="index-entry"
                                    data-open-page={entry.note.page_id}
                                    data-open-block={entry.note.id !== entry.note.page_id ? entry.note.id : undefined}
                                    data-open-label={entryTitle(entry.note)}
                                    onClick={event => selectOrOpen(entry.note, event)}
                                  >
                                    <span class="index-entry-title" title={entryTitle(entry.note)}>
                                      {entryTitle(entry.note)}
                                    </span>
                                    <Show when={needs(entry.note.id)}>
                                      {names => <span class="index-needs">needs {names()}</span>}
                                    </Show>
                                    <Show when={preview(entry.note)}>
                                      <span class="index-preview">{preview(entry.note)}</span>
                                    </Show>
                                    <Show
                                      when={isCollection()}
                                      fallback={
                                        <Show when={summary(entry.note)}>
                                          {value => (
                                            <Show when={value().field || value().block_count || value().backlinks}>
                                              <span class="index-apparatus">{entryApparatus(value())}</span>
                                            </Show>
                                          )}
                                        </Show>
                                      }
                                    >
                                      <Show when={collectionCounts.latest?.get(entry.note.id) != null}>
                                        <span class="index-apparatus">
                                          {tally(collectionCounts.latest!.get(entry.note.id)!, 'source')}
                                        </span>
                                      </Show>
                                    </Show>
                                    <Show when={cover()}>
                                      <span class="index-chevron" aria-hidden="true">
                                        <Icon name="right" />
                                      </span>
                                    </Show>
                                  </button>
                                </div>
                              ) : (
                                <div class="index-entry index-cross-reference">
                                  <span class="index-alias">{entry.reference.alias}</span>
                                  {', '}
                                  <span class="index-see">see</span>{' '}
                                  <For each={entry.reference.targets}>
                                    {(target, at) => (
                                      <>
                                        {at() ? '; ' : ''}
                                        <button
                                          type="button"
                                          class="index-see-target"
                                          onClick={event =>
                                            props.onOpen(
                                              { kind: 'page', pageId: target.id },
                                              listOpensBeside(event, !!props.neighbour),
                                            )
                                          }
                                        >
                                          {displayTitle(target.title, lookup)}
                                        </button>
                                      </>
                                    )}
                                  </For>
                                </div>
                              )
                            }
                          </For>
                        </section>
                      )}
                    </For>
                  </div>
                </Show>
              </Match>
            </Switch>
          </Show>
        </Show>
      </div>
      <Show when={optionsAnchor()}>
        {anchor => (
          <Popup
            anchor={anchor()}
            placement="sheet"
            class="index-options-sheet"
            label="List options"
            onDismiss={dismissOptions}
          >
            <h2 class="table-popup-heading">List options</h2>
            <Button aria-haspopup="menu" onClick={event => setGroupMenu(event.currentTarget)}>
              Group <Icon name="down" />
            </Button>
            <Button aria-haspopup="dialog" onClick={event => setFilterMenu(event.currentTarget)}>
              Filters <span class="faint">{query().filters.length || ''}</span>
            </Button>
            <Button onClick={event => setSaveAnchor(event.currentTarget)}>Save as view…</Button>
            <Button
              onClick={() => {
                setSelecting(true);
                closeOptions();
              }}
            >
              Select notes
            </Button>
            <InlinePopups>{optionEditors()}</InlinePopups>
            <div class="popup-actions">
              <Button class="bordered" onClick={closeOptions}>
                Done
              </Button>
            </div>
          </Popup>
        )}
      </Show>
      <Show when={!optionsAnchor()}>{optionEditors()}</Show>
      <Show keyed when={popup()}>
        {state => (
          <Switch>
            <Match when={state.kind === 'menu'}>
              <Menu
                anchor={state.anchor}
                returnFocus={() => noteOpener(state)}
                label={`Actions for ${state.note.title}`}
                title="Note actions"
                onDismiss={() => setPopup(undefined)}
                header={
                  cover() ? undefined : (
                    <div class="index-action-header">
                      <p class="index-eyebrow">Note actions</p>
                      <h2>{state.note.title}</h2>
                      <p class="index-apparatus">{apparatus(summary(state.note))}</p>
                      <Show when={!summary(state.note)?.text_blocks}>
                        <p class="muted">
                          {summary(state.note)?.referenced_from.length
                            ? `Referenced by ${summary(state.note)!
                                .referenced_from.map(page => displayTitle(page.title, lookup))
                                .join(' · ')}`
                            : 'No text yet'}
                        </p>
                      </Show>
                    </div>
                  )
                }
                items={[
                  {
                    label: 'Open',
                    action: () => props.onOpen({ kind: 'page', pageId: state.note.id }, matchesWideTouch()),
                  },
                  { label: 'File under…', action: () => showPopup('file', state.note, state.anchor) },
                  { label: 'Rename…', action: () => showPopup('rename', state.note, state.anchor) },
                  {
                    label: 'Delete…',
                    danger: true,
                    disabledReason: actionReason(state.note, 'delete'),
                    action: () => showPopup('delete', state.note, state.anchor),
                  },
                  {
                    label: 'More…',
                    divider: true,
                    submenu: () => ({
                      title: 'More',
                      items: [
                        {
                          label: 'Merge into…',
                          icon: 'merge',
                          disabledReason: actionReason(state.note, 'merge'),
                          action: () => showPopup('merge', state.note, state.anchor),
                        },
                        {
                          label: 'Copy reference',
                          icon: 'link',
                          action: () => {
                            void navigator.clipboard
                              .writeText(`[[${state.note.id}]]`)
                              .catch(reason => setError(`Couldn't copy: ${String(reason)}`));
                          },
                        },
                      ],
                    }),
                  },
                ]}
              />
            </Match>
            <Match when={state.kind === 'file'}>
              <FilingPicker
                workshop={props.workshop}
                notes={state.notes ?? [state.note]}
                anchor={state.anchor}
                returnFocus={() => state.afterFiling ?? noteOpener(state)}
                onDismiss={() => setPopup(undefined)}
                onFiled={change => didFile(state, change)}
              />
            </Match>
            <Match when={state.kind === 'rename'}>
              <RenameNote
                workshop={props.workshop}
                note={state.note}
                anchor={state.anchor}
                returnFocus={() => noteOpener(state)}
                onDismiss={() => setPopup(undefined)}
              />
            </Match>
            <Match when={state.kind === 'merge'}>
              <PageMergePicker
                workshop={props.workshop}
                from={{ id: state.note.id, text: state.note.title }}
                anchor={state.anchor}
                returnFocus={() => noteOpener(state)}
                onDismiss={() => setPopup(undefined)}
                onMerged={() => {
                  setPopup(undefined);
                  setVersion(value => value + 1);
                }}
              />
            </Match>
            <Match when={state.kind === 'delete'}>
              <Popup
                anchor={state.anchor}
                placement={cover() ? 'sheet' : 'anchor'}
                class="index-note-popup"
                label="Delete note"
                returnFocus={() => noteOpener(state)}
                onDismiss={() => {
                  if (!busy()) setPopup(undefined);
                }}
              >
                <p>Delete “{state.note.title}” and all its notes?</p>
                <p class="muted">You can undo this deletion.</p>
                <Show when={error()}>
                  <p class="error" role="alert">
                    {error()}
                  </p>
                </Show>
                <div class="popup-actions">
                  <Button disabled={busy()} onClick={() => setPopup(undefined)}>
                    Cancel
                  </Button>
                  <Button
                    class="danger bordered"
                    disabled={busy() || !props.onDeletePages || !!actionReason(state.note, 'delete')}
                    title={actionReason(state.note, 'delete')}
                    onClick={() => void deleteNote(state.note)}
                  >
                    Delete note
                  </Button>
                </div>
              </Popup>
            </Match>
          </Switch>
        )}
      </Show>
      <Show when={error() && !popup()}>
        <p class="error" role="alert">
          {error()}
        </p>
      </Show>
    </div>
  );
}

/** An empty kind says how pages arrive in it and, for built-in kinds, starts one. */
function EmptyKind(props: Pick<IndexPaneProps, 'kindKey' | 'kind' | 'onOpen'>) {
  const mode = () => (props.kind ? startableKinds[props.kindKey] : undefined);
  // A type that only tags blocks has members, just none of them notes; its table lists them.
  const tagged = () =>
    props.kind && 'tagged_block_count' in props.kind && tagOnly(props.kind) ? props.kind : undefined;
  const plural = () => (props.kind ? kindPlural(props.kind) : '');
  const hint = () => {
    const name = props.kind?.name ?? '';
    switch (mode()) {
      case 'type':
        return `File a note under ${name} from Unfiled, or start one with New.`;
      case 'task':
        return 'Add task behavior to any note with #task, or start one with New.';
      case 'question':
        return 'Make a note a question from its note menu, or start one with New.';
      case 'project':
        return 'Make a note a project from its note menu, or start one with New.';
      default:
        return undefined;
    }
  };
  return (
    <div class="index-empty">
      <Show
        when={tagged()}
        fallback={
          <>
            <p class="index-empty-title">{props.kind ? `No ${plural()} yet.` : 'No notes of this tag yet.'}</p>
            <Show when={hint()}>{text => <p class="index-empty-hint">{text()}</p>}</Show>
          </>
        }
      >
        {kind => (
          <>
            <p class="index-empty-title">No notes filed as {kind().name}.</p>
            <p class="index-empty-hint">
              {kindLabel(kind())} tags{' '}
              {kind().tagged_block_count === 1 ? 'one note' : `${kind().tagged_block_count.toLocaleString()} notes`},
              listed in its table.
            </p>
            <Button
              class="bordered"
              icon="table"
              onClick={event => props.onOpen(indexKindTarget(kind()), opensBeside(event))}
            >
              Open table
            </Button>
          </>
        )}
      </Show>
    </div>
  );
}

function NewKindAction(
  props: Pick<IndexPaneProps, 'kindKey' | 'kind' | 'onCreate' | 'onOpen' | 'onNewAction'> & {
    members?: { id: string }[];
  },
) {
  const mode = () =>
    props.kind ? (startableKinds[props.kindKey] ?? (props.kind.type_id ? 'type' : undefined)) : undefined;
  const openSlip = (anchor: HTMLElement) => {
    const kind = mode();
    if (!kind) return;
    props.onCreate(
      {
        kind:
          kind === 'task'
            ? 'task'
            : kind === 'question'
              ? 'question'
              : kind === 'project'
                ? 'project'
                : `type:${props.kindKey}`,
        text: '',
        lockKind: true,
      },
      anchor,
      {
        defaultBeside: matchesCoarsePointer() && document.querySelectorAll('.panes > .pane:not(.folded)').length > 1,
        onOpen: props.onOpen,
      },
    );
  };
  createEffect(() =>
    props.onNewAction?.(mode() ? { label: `New ${kindNoun(props.kind!)}`, run: openSlip } : undefined),
  );
  onCleanup(() => props.onNewAction?.(undefined));
  return (
    <Show when={mode()}>
      <Button
        class="bordered index-new-kind"
        icon="plus"
        aria-haspopup="dialog"
        onClick={event => openSlip(event.currentTarget)}
      >
        New {kindNoun(props.kind!)}…
      </Button>
    </Show>
  );
}

interface FilingChoice {
  id: string;
  title: string;
  create: boolean;
}
function FilingPicker(props: {
  workshop: WorkshopClient;
  notes: NoteEntry[];
  anchor: HTMLElement;
  returnFocus(): HTMLElement | null;
  onDismiss(): void;
  onFiled(change: FiledNotes): void;
}) {
  const [query, setQuery] = createSignal('');
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal('');
  const [types] = createResource(() => props.workshop.api.types());
  const noteIds = new Set(props.notes.map(note => note.id));
  const heading = () =>
    `${props.notes
      .slice(0, 3)
      .map(note => note.title)
      .join(', ')}${props.notes.length > 3 ? ` and ${props.notes.length - 3} more` : ''}`;
  const choices = createMemo(() => {
    const text = query().trim();
    const key = titleKey(text);
    const result: FilingChoice[] = (types() ?? [])
      .filter(type => !noteIds.has(type.page.id) && titleKey(type.page.text).includes(key))
      .map(type => ({ id: type.page.id, title: type.page.text, create: false }));
    if (text && !result.some(type => titleKey(type.title) === key)) {
      const existing = props.workshop.roots().find(page => page.kind === 'page' && titleKey(page.text) === key);
      if ((!existing || !noteIds.has(existing.id)) && key !== 'fields')
        result.push({ id: existing?.id ?? 'create', title: existing?.text ?? text, create: !existing });
    }
    return result;
  });
  const file = async (choice: FilingChoice) => {
    if (busy() || types.error) return;
    setBusy(true);
    setError('');
    const docs = props.notes.map(note => props.workshop.open(note.id));
    try {
      await Promise.all(
        docs.map(async doc => {
          await doc.ready();
          await doc.flush();
        }),
      );
      const pages = await Promise.all(props.notes.map(note => props.workshop.api.page(note.id)));
      const key = titleKey(choice.title);
      const targets = pages.filter(page => !page.root_manual_types?.some(title => titleKey(title) === key));
      const operations = targets.flatMap((page, index) =>
        filingOperations(
          page.root.id,
          page.root.revision,
          choice.title,
          choice.create && index === 0 ? ulid() : undefined,
        ),
      );
      if (!operations.length) {
        props.onDismiss();
        return;
      }
      const receipt = await props.workshop.commit(
        operations,
        targets.length === 1 ? 'File note under a tag' : 'File notes under a tag',
      );
      const revisions = new Map(receipt.revisions.map(block => [block.id, block.revision]));
      props.onFiled({
        title: choice.title,
        pages: targets.map(({ root }) => ({ id: root.id, revision: revisions.get(root.id)! })),
      });
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      for (const doc of docs) doc.release();
      setBusy(false);
    }
  };
  return (
    <Picker<FilingChoice>
      anchor={props.anchor}
      returnFocus={props.returnFocus}
      placement={cover() ? 'sheet' : 'anchor'}
      fitContent
      autofocus={!cover()}
      class="index-note-popup index-filing-popup"
      style={{ '--filing-visible-rows': Math.min(3, choices().length) }}
      label={`File ${heading()}`}
      onDismiss={() => {
        if (!busy()) props.onDismiss();
      }}
      query={query()}
      onQuery={setQuery}
      placeholder="Find or create a tag"
      items={choices()}
      key={choice => choice.id}
      onPick={choice => void file(choice)}
      disabledReason={() => (busy() ? 'Filing…' : undefined)}
      busy={types.loading}
      error={error() || (types.error ? String(types.error) : undefined)}
      empty="No matching tags."
      status={
        <div class="index-filing-head">
          <p class="index-eyebrow">{props.notes.length === 1 ? 'File a note' : `File ${props.notes.length} notes`}</p>
          <h2>{heading()}</h2>
        </div>
      }
      row={choice => (
        <>
          <Icon name={choice.create ? 'plus' : 'tag'} />
          <span class="picker-text">{choice.create ? `Create tag “${choice.title}” and file` : choice.title}</span>
        </>
      )}
    />
  );
}

function RenameNote(props: {
  workshop: WorkshopClient;
  note: NoteEntry;
  anchor: HTMLElement;
  returnFocus(): HTMLElement | null;
  onDismiss(): void;
}) {
  const [title, setTitle] = createSignal(props.note.title);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal('');
  const collision = () =>
    props.workshop
      .roots()
      .find(
        page => page.kind === 'page' && page.id !== props.note.id && titleKey(page.text) === titleKey(title().trim()),
      );
  const [merge, setMerge] = createSignal(false);
  const rename = async () => {
    if (!title().trim() || busy()) return;
    setBusy(true);
    setError('');
    const doc = props.workshop.open(props.note.id);
    try {
      await doc.ready();
      const result = doc.edit({ kind: 'text', id: props.note.id, text: title().trim() });
      if (!result.ok) throw new Error(result.reason);
      await doc.flush();
      props.onDismiss();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      doc.release();
      setBusy(false);
    }
  };
  return (
    <Show
      when={!merge()}
      fallback={
        <PageMergePicker
          workshop={props.workshop}
          from={{ id: props.note.id, text: props.note.title }}
          anchor={props.anchor}
          returnFocus={props.returnFocus}
          onDismiss={props.onDismiss}
          onMerged={props.onDismiss}
        />
      }
    >
      <Popup
        anchor={props.anchor}
        placement={cover() ? 'sheet' : 'anchor'}
        class="index-note-popup"
        label="Rename note"
        returnFocus={props.returnFocus}
        dirty={() => title() !== props.note.title}
        onDismiss={() => {
          if (!busy()) props.onDismiss();
        }}
      >
        <label>
          Title
          <input
            class="input"
            value={title()}
            disabled={busy()}
            onInput={event => setTitle(event.currentTarget.value)}
            onKeyDown={event => {
              if (event.key === 'Enter' && !event.isComposing && !collision()) void rename();
            }}
          />
        </label>
        <Show when={error()}>
          <p class="error" role="alert">
            {error()}
          </p>
        </Show>
        <div class="popup-actions">
          <Button disabled={busy()} onClick={props.onDismiss}>
            Cancel
          </Button>
          <Show
            when={collision()}
            fallback={
              <Button class="bordered" disabled={busy() || !title().trim()} onClick={() => void rename()}>
                Save title
              </Button>
            }
          >
            {page => (
              <Button class="bordered" onClick={() => setMerge(true)}>
                Merge into “{page().text}”…
              </Button>
            )}
          </Show>
        </div>
      </Popup>
    </Show>
  );
}
