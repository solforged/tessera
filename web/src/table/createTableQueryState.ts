import { createEffect, createMemo, createResource, createSignal, onCleanup, untrack } from 'solid-js';
import type { Accessor, Setter } from 'solid-js';
import type { FieldDefinition, Fields, Filter, NoteIndex, Query, QueryResult, SortKey, Type, View } from '../api/types';
import type { TableViewState } from '../core/contract';
import type { WorkshopClient } from '../document/contract';
import { fieldLabel } from '../fields/kinds';
import { autoPlural } from '../fields/presentation';
import { missingFilter, requiredIds } from '../fields/required';
import { censusNoun, kindLabel, kindPlural, kindTally } from '../notes/kinds';
import { plainText } from '../outline/names';
import { taskFieldName } from '../tasks/task-fields';
import type { MenuItem } from '../ui/Menu';
import { attributeDefinitions, sourceName } from './attributes';
import {
  copyQuery,
  defaultPageSize,
  filterLabel,
  missingQueryFields,
  noteTableQuery,
  queriesEqual,
  queryPause,
  refreshedQuery,
  refreshLimit,
  sameListing,
  sameRequest,
  sortLabel,
  untouchedQuery,
} from './query';
import { defaultEntityColumns, registerMembers, rowSources, sourceDefinition } from './register';

const membersLabel = (count: number) => `${count.toLocaleString()} ${count === 1 ? 'member' : 'members'}`;

/** One fetch of the rows: what it asks, the workshop sequence it asks at, and whether it has been sent. */
interface Flight {
  query: Query;
  sequence: number;
  controller: AbortController;
  /** False while live typing waits out its pause. */
  started: boolean;
  failed: boolean;
  /** Sends the request now, ending a live pause. */
  begin(): void;
  /** Settles when the fetch lands, fails or is overtaken. */
  done: Promise<void>;
}

export interface TableQueryStateOptions {
  workshop: WorkshopClient;
  initialQuery: Query;
  targetQuery: Query;
  targetViewId: Accessor<string | null | undefined>;
  saved: Accessor<View | undefined>;
  viewScroll: Accessor<Pick<TableViewState, 'scroll' | 'horizontalScroll'>>;
  scroll: () => HTMLDivElement | undefined;
  scrollHost: () => HTMLDivElement | undefined;
  /** Swaps landed rows into the state; the pane wraps it to animate and keep focus. */
  showResult: (apply: () => void) => void;
  setError: Setter<string>;
  message: (reason: unknown) => void;
  onUpdateQuery: (next: Query) => void;
  onReportView: (value?: Query) => void;
  onMeasureEdge: () => void;
}

export function createTableQueryState(options: TableQueryStateOptions) {
  const [query, setQueryValue] = createSignal(noteTableQuery(options.initialQuery));
  const [search, setSearch] = createSignal(query().text ?? '');
  // Rows travel with the query they answer. Headings are drawn from the query, so rows listed for another source, tag
  // or kind stay out of sight until the answer for this one arrives.
  const [loaded, setLoaded] = createSignal<{ query: Query; result: QueryResult }>();
  const [definitions, setDefinitions] = createSignal<Fields>();
  const [loadedType, setLoadedType] = createSignal<Type>();
  const [counted, setCounted] = createSignal<{ type: string; total: number }>();
  const [noteIndex, setNoteIndex] = createSignal<NoteIndex>();
  const [loading, setLoading] = createSignal(true);
  const [appending, setAppending] = createSignal(false);
  const [columnSearch, setColumnSearch] = createSignal('');
  const [initialColumns, setInitialColumns] = createSignal<string[]>();
  const result = createMemo(() => {
    const shown = loaded();
    return shown && sameListing(shown.query, query()) ? shown.result : undefined;
  });
  const type = createMemo(() => {
    const shown = loadedType();
    return shown && shown.page.id === query().type ? shown : undefined;
  });
  // A tag's List count belongs to that tag alone: no other tag inherits it, and a failed replacement never revives it.
  const indexTotal = () => {
    const shown = counted();
    return shown && shown.type === query().type ? shown.total : undefined;
  };

  const pageSize = () => query().limit ?? defaultPageSize;
  const canAppend = createMemo(() => pageSize() > 0 && !!result() && result()!.rows.length < result()!.total);
  let appendController: AbortController | undefined;
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  let restoredScroll = false;
  let flight: Flight | undefined;
  let asked: Query | undefined;
  let typing: Query | undefined;
  const [refresh, setRefresh] = createSignal(0);

  onCleanup(() => {
    clearTimeout(searchTimer);
  });

  /** Live typing is told apart by identity: its query is the one the signal holds until the next change. */
  const setQuery = (next: Query, live = false) => {
    typing = live ? next : undefined;
    setQueryValue(next);
    // Enter or Clear on words already being typed ends their pause.
    if (!live) flight?.begin();
  };
  const clearSearchTimer = () => {
    clearTimeout(searchTimer);
    searchTimer = undefined;
  };
  const draftQuery = () =>
    searchTimer === undefined ? query() : { ...query(), text: search().trim() ? search() : null };
  const commitSearch = () => {
    if (searchTimer === undefined) return;
    clearTimeout(searchTimer);
    const next = draftQuery();
    searchTimer = undefined;
    options.onUpdateQuery(next);
  };
  const scheduleSearch = (text: string) => {
    setSearch(text);
    clearTimeout(searchTimer);
    searchTimer = setTimeout(commitSearch, queryPause);
    // Clearing the words is a commit, not typing.
    if (!text.trim()) commitSearch();
  };

  const fields = createMemo(() => {
    const combined = new Map<string, FieldDefinition>((definitions()?.fields ?? []).map(field => [field.id, field]));
    for (const field of result()?.fields ?? []) if (!combined.has(field.id)) combined.set(field.id, field);
    return [...combined.values()];
  });
  const typeKind = () =>
    query().note_kind || query().type
      ? noteIndex()?.kinds.find(kind =>
          query().note_kind ? kind.key === query().note_kind : kind.type_id === query().type,
        )
      : undefined;
  const isProjectTable = () => query().note_kind === 'project' || typeKind()?.key === 'project';
  const isTaskTable = () => query().source === 'tasks' || query().note_kind === 'task' || typeKind()?.key === 'task';
  const attributes = createMemo(() =>
    attributeDefinitions(query().source).map(field =>
      field.id === '@kind'
        ? { ...field, options: (noteIndex()?.kinds ?? []).map(kind => ({ id: kind.key, text: kind.name })) }
        : field,
    ),
  );
  const showAttributeInPicker = (field: FieldDefinition) =>
    field.id !== '@due' && (isProjectTable() || !field.id.startsWith('@project_'));
  const showFieldInPicker = (field: FieldDefinition) =>
    query().source === 'tasks' ? !taskFieldName(field) : isTaskTable() || !taskFieldName(field);
  const pickerFields = createMemo(() => [
    ...attributes().filter(showAttributeInPicker),
    ...fields().filter(showFieldInPicker),
  ]);
  const fieldGroups = createMemo(() => {
    const template = new Set(query().type ? (type()?.fields ?? []) : []);
    const own = fields()
      .filter(field => template.has(field.id) && showFieldInPicker(field))
      .sort((a, b) => [...template].indexOf(a.id) - [...template].indexOf(b.id));
    return [
      { section: 'Tag template', fields: own },
      { section: 'Built in', fields: attributes().filter(showAttributeInPicker) },
      {
        section: own.length ? 'Other fields' : 'Fields',
        fields: fields().filter(field => !template.has(field.id) && showFieldInPicker(field)),
      },
    ].filter(group => group.fields.length);
  });
  const fieldItems = (item: (field: FieldDefinition) => Omit<MenuItem, 'label' | 'section'>, omit?: string) =>
    fieldGroups().flatMap(group =>
      group.fields
        .filter(field => field.id !== omit)
        .map((field): MenuItem => ({ label: fieldLabel(field), section: group.section, ...item(field) })),
    );
  const columnChoices = createMemo(() =>
    pickerFields().filter(
      field =>
        field.id !== '@title' &&
        (field.id !== '@due' || query().columns?.some(column => column.key === '@due')) &&
        fieldLabel(field).toLocaleLowerCase().includes(columnSearch().toLocaleLowerCase()),
    ),
  );
  const fieldById = (id: string) =>
    pickerFields().find(field => field.id === id) ??
    attributes().find(field => field.id === id) ??
    fields().find(field => field.id === id);
  const definedFieldName = (id: string) => {
    const field = fieldById(id);
    return field ? fieldLabel(field) : undefined;
  };
  const fieldName = (id: string) => definedFieldName(id) ?? query().field_names?.[id] ?? 'Missing field';
  const missingFields = createMemo(() => (definitions() ? missingQueryFields(query(), definitions()!.fields) : []));
  const labelSort = (key: SortKey) => sortLabel(key, pickerFields(), query().field_names);
  const labelFilter = (filter: Filter) =>
    plainText(filterLabel(filter, pickerFields(), options.workshop, query().field_names), id =>
      options.workshop.lookup(id),
    );
  const members = createMemo(() => registerMembers(result()?.rows ?? []));
  // A tag group is keyed and titled by its stored key; it reads as the tag's name, as the filter and the Tag column do.
  const groupTitle = (group: NonNullable<QueryResult['groups']>[number]) => {
    if (query().group?.key !== '@kind') return group;
    const name = attributes()
      .find(field => field.id === '@kind')
      ?.options?.find(option => option.id === group.title)?.text;
    return name ? { ...group, title: name } : group;
  };
  const groupedRows = createMemo(() => {
    const rows = members().rows;
    const groups = query().group ? (result()?.groups ?? []).map(groupTitle) : [];
    if (!groups.length)
      return rows.map(row => ({
        row,
        group: undefined as NonNullable<QueryResult['groups']>[number] | undefined,
        hidden: false,
      }));
    const byId = new Map(rows.map(row => [row.block.block.id, row]));
    return groups.flatMap(group =>
      group.row_ids.flatMap((id, index) => {
        const row = byId.get(id);
        return row
          ? [
              {
                row,
                group: index === 0 ? group : undefined,
                hidden: query().group?.collapsed?.includes(group.key) ?? false,
              },
            ]
          : [];
      }),
    );
  });
  const navigableRows = createMemo(() => [
    ...new Map(
      groupedRows()
        .filter(entry => !entry.hidden)
        .map(entry => [entry.row.block.block.id, entry.row]),
    ).values(),
  ]);
  const sourceField = createMemo(() => sourceDefinition(result()?.columns ?? [], fields()));
  const sourcesByRow = createMemo(
    () => new Map((result()?.rows ?? []).map(row => [row.block.block.id, rowSources(row, sourceField())])),
  );
  const rowKind = () => {
    if (query().source === 'questions' && !query().type)
      return { key: 'question', name: 'Question', plural: 'Questions', icon: null, type_id: null };
    const current = type();
    if (!query().type || !current || (query().source && query().source !== 'notes')) return undefined;
    return (
      typeKind() ?? {
        key: `type:${current.page.id}`,
        name: current.page.text,
        plural: current.plural ?? autoPlural(current.page.text),
        icon: current.icon,
        type_id: current.page.id,
      }
    );
  };
  const atDefault = createMemo(() => {
    const current = query();
    const recipe = initialColumns();
    const recipeOnly =
      !!recipe &&
      !!current.columns &&
      current.columns.every(column => column.key === '@title' || column.width === undefined) &&
      current.columns
        .filter(column => column.key !== '@title')
        .map(column => column.key)
        .join('\n') === recipe.join('\n');
    return queriesEqual(
      recipeOnly ? { ...current, columns: undefined } : current,
      noteTableQuery(untouchedQuery(current)),
    );
  });
  const changed = () => !!options.saved() && !queriesEqual(query(), options.saved()!.query);
  const title = () => {
    const kind = typeKind();
    return kind
      ? kindLabel(kind)
      : (type()?.plural ??
          (query().type
            ? autoPlural(options.workshop.lookup(query().type!)()?.text ?? '')
            : query().source
              ? sourceName(query().source)
              : ''));
  };
  const kindTable = () => !!query().note_kind || (!!query().type && (!query().source || query().source === 'notes'));
  const kindKey = () => query().note_kind ?? typeKind()?.key ?? `type:${query().type}`;
  const purposeShown = () => !kindTable() || !!options.targetViewId() || !!query().purpose;
  const countLabel = (count: number) => (kindTable() ? kindTally(count, kindKey()) : membersLabel(count));
  const rowNoun = () => {
    const kind = kindTable() ? typeKind() : undefined;
    return kind ? kindPlural(kind) : sourceName(query().source).toLocaleLowerCase();
  };
  const queryParts = createMemo(
    () =>
      query().filters.length +
      query().sort.length +
      (query().group ? 1 : 0) +
      (query().text ? 1 : 0) +
      (query().source && query().source !== 'notes' ? 1 : 0) +
      (query().links?.length ?? 0) +
      (query().from?.length ?? 0) +
      (query().cites?.length ?? 0),
  );
  const summary = createMemo(() => {
    const count = result()?.total ?? 0;
    const plural = typeKind()?.plural ?? (title() || 'notes');
    const noun =
      count === 1
        ? (typeKind()?.name ??
          type()?.page.text ??
          (query().type ? (options.workshop.lookup(query().type!)()?.text ?? plural) : plural.slice(0, -1)))
        : plural;
    return [
      `${canAppend() ? `${(result()?.rows.length ?? 0).toLocaleString()} of ` : ''}${count.toLocaleString()} ${noun.toLocaleLowerCase()}`,
      ...(query().text ? [`“${query().text}”`] : []),
      ...(['links', 'from', 'cites'] as const).flatMap(key =>
        (query()[key] ?? []).map(id => `${key} ${options.workshop.lookup(id)()?.text ?? 'Loading…'}`),
      ),
      ...query().filters.map(labelFilter),
      ...(query().sort.length ? [`sorted by ${query().sort.map(labelSort).join(', ')}`] : []),
      ...(query().group ? [`by ${fieldName(query().group!.key)}`] : []),
    ].join(' · ');
  });
  const census = () => {
    const total = result()?.total;
    return total === undefined
      ? undefined
      : { total, noun: kindTable() ? censusNoun(total, kindKey(), typeKind()) : total === 1 ? 'member' : 'members' };
  };

  const required = createMemo(() => requiredIds(type()));
  const [gapCounts] = createResource(
    () => (!loading() && type()?.required?.some(field => field.missing > 0) ? ([query(), type()!] as const) : false),
    ([value, current]) =>
      Promise.all(
        current.required
          .filter(field => field.missing > 0)
          .map(async field => {
            const filters = [
              ...value.filters.filter(filter => !(filter.field === field.field_id && filter.op === 'empty')),
              missingFilter(field.field_id),
            ];
            return {
              field_id: field.field_id,
              missing: (await options.workshop.api.query({ ...value, filters, offset: 0, limit: 0 })).total,
            };
          }),
      ),
  );

  /** Counted for the tag on screen, never left over from the table that was there before. */
  const gaps = () => (type() ? gapCounts.latest : undefined);

  const showMissing = (field: string) => {
    const filters = query().filters.filter(filter => !(filter.field === field && filter.op === 'empty'));
    options.onUpdateQuery({ ...query(), filters: [...filters, missingFilter(field)], offset: 0 });
  };

  // A commit already asked for the rows a write needs: join that fetch rather than asking twice.
  const refreshCells = () => {
    const running = flight;
    if (
      running?.started &&
      !running.failed &&
      !running.controller.signal.aborted &&
      running.sequence === untrack(() => options.workshop.changeSequence()) &&
      sameRequest(running.query, untrack(query))
    )
      return running.done;
    setRefresh(count => count + 1);
    return flight?.done ?? Promise.resolve();
  };

  let observedSaved: View | undefined;
  createEffect(() => {
    const next = options.saved();
    if (!next) return;
    untrack(() => {
      const previous = noteTableQuery(observedSaved?.query ?? options.targetQuery);
      const refresh = refreshedQuery(draftQuery(), previous, noteTableQuery(next.query));
      if (refresh) {
        options.onUpdateQuery(refresh);
        setSearch(refresh.text ?? '');
      }
      observedSaved = next;
    });
  });

  // Presentation (widths, purpose, collapsed groups) never asks again; only a change to the rows asked for does.
  const requested = createMemo(() => query(), undefined, { equals: sameRequest });
  createEffect(() => {
    const request = requested();
    const sequence = options.workshop.changeSequence();
    refresh();
    untrack(() => {
      // Only the run a keystroke caused waits for the next one. A commit elsewhere, Enter, Clear, a saved choice or a
      // new source asks at once.
      const live = request !== asked && query() === typing;
      asked = request;
      const value = copyQuery(query());
      const controller = new AbortController();
      const { signal } = controller;
      let timer: ReturnType<typeof setTimeout> | undefined;
      let finish!: () => void;
      const done = new Promise<void>(resolve => {
        finish = resolve;
      });
      const load = async () => {
        try {
          const allFields = await options.workshop.api.fields(signal);
          if (signal.aborted) return;
          setDefinitions(allFields);
          if (missingQueryFields(value, allFields.fields).length) {
            setLoaded(undefined);
            options.setError('');
            setLoading(false);
            return;
          }
          // Refreshing what is on screen reloads every page already appended; any other request starts at the first.
          const shown = loaded();
          const kept = shown && sameRequest(shown.query, value) ? shown.result.rows.length : 0;
          const [rows, pageType, index] = await Promise.all([
            options.workshop.api.query({ ...value, offset: 0, limit: refreshLimit(value, kept) }, signal),
            value.type ? options.workshop.api.type(value.type, signal) : Promise.resolve(undefined),
            options.workshop.api.noteIndex(signal),
          ]);
          if (signal.aborted) return;
          setLoadedType(pageType);
          setNoteIndex(index);
          if (
            value.source &&
            !value.columns &&
            !value.type &&
            !value.note_kind &&
            !options.targetViewId() &&
            !initialColumns()
          ) {
            setInitialColumns(defaultEntityColumns(value.source, rows));
            options.onReportView(value);
          }
          options.showResult(() => setLoaded({ query: value, result: rows }));
          options.setError('');
          setLoading(false);
          // Only a tag's List tab shows this count, and it is asked for once the rows are on screen.
          const tag = value.type;
          if (counted()?.type !== tag) setCounted(undefined);
          if (tag) {
            const kind = value.note_kind ?? index.kinds.find(entry => entry.type_id === tag)?.key ?? `type:${tag}`;
            void options.workshop.api
              .query(
                { ...value, note_kind: kind, note_view: { layout: 'index', grouping: 'letter' }, offset: 0, limit: 0 },
                signal,
              )
              .then(
                notes => {
                  if (!signal.aborted) setCounted({ type: tag, total: notes.total });
                },
                () => {},
              );
          }
          if (!restoredScroll) {
            restoredScroll = true;
            requestAnimationFrame(() => {
              const scrollEl = options.scroll(),
                hostEl = options.scrollHost(),
                savedScroll = options.viewScroll();
              if (scrollEl && hostEl) {
                hostEl.scrollTop = savedScroll.scroll;
                scrollEl.scrollLeft = savedScroll.horizontalScroll ?? 0;
              }
            });
          }
        } catch (reason) {
          if (!signal.aborted) {
            current.failed = true;
            options.message(reason);
            setLoading(false);
          }
        }
      };
      const begin = () => {
        if (current.started) return;
        current.started = true;
        clearTimeout(timer);
        void load().then(finish);
      };
      const current: Flight = { query: value, sequence, controller, started: false, failed: false, begin, done };
      flight = current;
      appendController?.abort();
      setAppending(false);
      setLoading(true);
      if (live) timer = setTimeout(begin, queryPause);
      else begin();
      onCleanup(() => {
        clearTimeout(timer);
        controller.abort();
        appendController?.abort();
        finish();
      });
    });
  });

  const appendRows = async () => {
    const shown = loaded();
    const current = result();
    if (!shown || !current || loading() || appending() || !canAppend()) return;
    const controller = new AbortController();
    appendController = controller;
    setAppending(true);
    options.setError('');
    try {
      const next = await options.workshop.api.query(
        { ...copyQuery(query()), limit: pageSize(), offset: current.rows.length },
        controller.signal,
      );
      if (controller.signal.aborted || loaded() !== shown) return;
      const host = options.scrollHost(),
        scrollEl = options.scroll();
      if (!host || !scrollEl) return;
      const top = host.scrollTop;
      const left = scrollEl.scrollLeft;
      const viewport = host.getBoundingClientRect();
      const anchor = [...scrollEl.querySelectorAll<HTMLElement>('[data-block-id]')].find(row => {
        const bounds = row.getBoundingClientRect();
        return bounds.width > 0 && bounds.bottom > viewport.top && bounds.top < viewport.bottom;
      });
      const anchorTop = anchor?.getBoundingClientRect().top;
      const groups = new Map(
        (current.groups ?? []).map(group => [group.key, { ...group, row_ids: [...group.row_ids] }]),
      );
      for (const group of next.groups ?? []) {
        const previous = groups.get(group.key);
        groups.set(
          group.key,
          previous
            ? {
                ...group,
                row_ids: [...previous.row_ids, ...group.row_ids.filter(id => !previous.row_ids.includes(id))],
              }
            : group,
        );
      }
      setLoaded({ ...shown, result: { ...next, rows: [...current.rows, ...next.rows], groups: [...groups.values()] } });
      requestAnimationFrame(() => {
        if (controller.signal.aborted) return;
        host.scrollTop = top + (anchor && anchorTop !== undefined ? anchor.getBoundingClientRect().top - anchorTop : 0);
        scrollEl.scrollLeft = left;
        options.onReportView();
        options.onMeasureEdge();
      });
    } catch (reason) {
      if (!controller.signal.aborted) options.message(reason);
    } finally {
      if (!controller.signal.aborted) setAppending(false);
    }
  };

  return {
    query,
    setQuery,
    draftQuery,
    search,
    setSearch,
    scheduleSearch,
    commitSearch,
    clearSearchTimer,
    result,
    definitions,
    setDefinitions,
    type,
    indexTotal,
    loading,
    appending,
    pageSize,
    canAppend,
    columnSearch,
    setColumnSearch,
    initialColumns,
    setInitialColumns,
    fields,
    pickerFields,
    fieldGroups,
    fieldItems,
    columnChoices,
    fieldById,
    definedFieldName,
    fieldName,
    missingFields,
    labelSort,
    labelFilter,
    members,
    groupedRows,
    navigableRows,
    sourceField,
    sourcesByRow,
    typeKind,
    rowKind,
    atDefault,
    changed,
    title,
    kindTable,
    purposeShown,
    countLabel,
    rowNoun,
    queryParts,
    summary,
    census,
    required,
    gaps,
    showMissing,
    refreshCells,
    appendRows,
  };
}
