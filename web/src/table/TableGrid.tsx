import { listOpensBeside } from '../core/beside';
import { isPhone, matchesWideTouch } from '../ui/viewport';
import { For, Show, createEffect, createMemo, onCleanup } from 'solid-js';
import type { JSX } from 'solid-js';
import type { FieldDefinition, QueryRow, TaskState, TaskStatus } from '../api/types';
import { createGridRows } from './register';
import type { GroupedRow } from './register';
import type { WorkshopClient } from '../document/contract';
import { BlockText } from '../outline/BlockText';
import { displayTitle, plainText } from '../outline/names';
import { statusIcons, statusLabels, statuses } from '../tasks/TaskControls';
import { isFinished, taskFacts } from '../tasks/task-labels';
import { taskFieldLabel, taskFieldName } from '../tasks/task-fields';
import { newTask } from '../tasks/quick-date';
import { Button } from '../ui/Button';
import { Icon } from '../ui/Icon';
import { longPress } from '../ui/context-menu';
import '../ui/chips.css';
import './table.css';

export interface TableGridProps {
  rows: GroupedRow[];
  columns: string[];
  workshop: WorkshopClient;
  neighbour?: boolean;
  field(id: string): FieldDefinition | undefined;
  fieldName(id: string): string;
  columnWidth(id: string): string;
  gridRef?(element: HTMLTableElement): void;
  selected?: string | null;
  focused?: { rowId: string | null; fieldId: string | null };
  tagged?: { rowId: string; count: number } | null;
  grouped?: boolean;
  onFocus?(row: QueryRow, field: string | null): void;
  onOpen(row: QueryRow, beside: boolean): void;
  onRowMenu?(row: QueryRow, anchor: HTMLElement): void;
  editingTitle?: string;
  onGroup?(key: string): void;
  onHeader?(anchor: HTMLElement, field?: FieldDefinition): void;
  onResize?(event: PointerEvent, id: string): void;
  onMove?(from: string, to: string): void;
  onClickCell?(row: QueryRow, field: FieldDefinition, anchor: HTMLElement): void;
  onEdit?(row: QueryRow, field: FieldDefinition, anchor: HTMLElement): void;
  title(row: QueryRow): JSX.Element;
  cell(row: QueryRow, field: string): JSX.Element;
  cardFields(row: QueryRow): FieldDefinition[];
  cardCell(row: QueryRow, field: FieldDefinition): JSX.Element;
  refs?: boolean;
  refsHeading?: string;
  reference?(row: QueryRow, phone: boolean): JSX.Element;
  /** Draws each row as a card instead of a grid row. Only that layout is built; without it the phone breakpoint decides. */
  cards?: boolean;
  /** A phone draws each row as a leaf: the name, then a property row for each field the row has, then its references. */
  phone?: boolean;
  /** A long press on a phone card; the pane opens the row's menu on it. */
  onRowPress?(row: QueryRow, card: HTMLElement): void;
}

/** Query attributes carry the same task values as built-in field columns, even when those columns are hidden. */
function rowTask(row: QueryRow, field: TableGridProps['field']): TaskState | null {
  const carried = row as QueryRow & { task?: TaskState | null };
  if (carried.task !== undefined) return carried.task;
  const values = new Map<string, string>();
  for (const id of new Set([...Object.keys(row.values), ...Object.keys(row.attributes ?? {})])) {
    const definition = field(id);
    const name = definition ? taskFieldName(definition) : id.startsWith('@') ? id.slice(1) : undefined;
    if (name) values.set(name, (row.attributes?.[id]?.[0]?.text ?? row.values[id]?.[0]?.text ?? '').trim());
  }
  const status = values.get('status')?.toLowerCase();
  if (!status || !statuses.includes(status as TaskStatus)) return null;
  const task = newTask(status as TaskStatus);
  for (const name of ['scheduled', 'deadline'] as const) {
    const match = /^(\d{4}-\d{2}-\d{2})(?:[ T](\d{2}:\d{2}))?$/.exec(values.get(name) ?? '');
    if (match) {
      task[name] = match[1]!;
      task[`${name}_time`] = match[2] ?? null;
    }
  }
  const priority = values.get('priority')?.toLowerCase();
  if (priority === 'high' || priority === 'medium' || priority === 'low') task.priority = priority;
  return task;
}

/** One grid or phone-card projection for managed tables and embedded query results; the other is never built. */
export function TableGrid(props: TableGridProps) {
  const reconcileRows = createGridRows();
  const rows = createMemo(() => reconcileRows(props.rows));
  const fieldName = (id: string) => {
    const field = props.field(id);
    const taskField = field && taskFieldName(field);
    return (taskField && taskFieldLabel(taskField)) || props.fieldName(id);
  };
  const lookup = (id: string) => props.workshop.lookup(id);
  /** A row's name as a reader sees it: links resolved, a page's identity tag dropped. */
  const rowLabel = (row: QueryRow) =>
    row.block.block.kind === 'block'
      ? plainText(row.block.block.text, lookup)
      : displayTitle(row.block.block.text, lookup);
  // A run of blocks from one page names it once, on the first; a group heading or the Tagged blocks rule starts a new run.
  const pageNamed = (index: number) => {
    const entry = rows()[index],
      previous = rows()[index - 1];
    return (
      !entry ||
      !previous ||
      !!entry.group ||
      (!props.grouped && props.tagged?.rowId === entry.row.block.block.id) ||
      previous.row.block.block.kind !== 'block' ||
      previous.row.block.page.id !== entry.row.block.page.id
    );
  };
  const gridLayout = () => {
    let dragged: string | undefined;
    return (
      <table ref={props.gridRef} class="type-table table-grid" role="grid">
        <colgroup>
          <col style={{ width: 'var(--table-title-width)' }} />
          <For each={props.columns}>{id => <col style={{ width: props.columnWidth(id) }} />}</For>
          <Show when={props.refs}>
            <col style={{ width: 'var(--table-refs-width)' }} />
          </Show>
        </colgroup>
        <thead>
          <tr>
            <th scope="col" class="table-title-column">
              <Button
                aria-haspopup={props.onHeader ? 'menu' : undefined}
                onClick={event => props.onHeader?.(event.currentTarget)}
              >
                Title
              </Button>
              <Show when={props.onResize}>
                <span
                  class="table-resize"
                  role="separator"
                  aria-label="Resize Title"
                  aria-orientation="vertical"
                  onPointerDown={event => props.onResize?.(event, '@title')}
                />
              </Show>
            </th>
            <For each={props.columns}>
              {id => (
                <th
                  scope="col"
                  draggable={!!props.onMove}
                  onDragStart={event => {
                    dragged = id;
                    event.dataTransfer?.setData('text/plain', id);
                  }}
                  onDragOver={event => event.preventDefault()}
                  onDrop={event => {
                    event.preventDefault();
                    if (dragged) props.onMove?.(dragged, id);
                    dragged = undefined;
                  }}
                >
                  <Button
                    aria-haspopup={props.onHeader ? 'menu' : undefined}
                    onClick={event => props.onHeader?.(event.currentTarget, props.field(id))}
                  >
                    {fieldName(id)}
                  </Button>
                  <Show when={props.onResize}>
                    <span
                      class="table-resize"
                      role="separator"
                      aria-label={`Resize ${fieldName(id)}`}
                      aria-orientation="vertical"
                      onPointerDown={event => props.onResize?.(event, id)}
                    />
                  </Show>
                </th>
              )}
            </For>
            <Show when={props.refs}>
              <th scope="col" class="table-refs" title={props.refsHeading}>
                Refs
              </th>
            </Show>
          </tr>
        </thead>
        <tbody>
          <For each={rows()}>
            {(entry, index) => {
              const row = entry.row;
              return (
                <>
                  <Show when={entry.group}>
                    {group => (
                      <tr class="table-member-group">
                        <th colSpan={1 + props.columns.length + (props.refs ? 1 : 0)}>
                          <Button aria-expanded={!entry.hidden} onClick={() => props.onGroup?.(group().key)}>
                            <Icon name={entry.hidden ? 'right' : 'down'} />
                            {group().title}
                            <span class="table-popup-count">{group().count}</span>
                          </Button>
                        </th>
                      </tr>
                    )}
                  </Show>
                  <Show when={!props.grouped && props.tagged?.rowId === row.block.block.id}>
                    <tr class="table-member-group">
                      <th colSpan={1 + props.columns.length + (props.refs ? 1 : 0)}>
                        <span class="table-member-group-label">
                          Tagged notes <span>{props.tagged?.count}</span>
                        </span>
                      </th>
                    </tr>
                  </Show>
                  <tr
                    hidden={entry.hidden}
                    data-block-id={row.block.block.id}
                    classList={{ selected: props.selected === row.block.block.id }}
                    onClick={event => {
                      if (
                        matchesWideTouch() &&
                        !(event.target as HTMLElement).closest('button, input, textarea, a, .cm-editor')
                      )
                        props.onOpen(row, true);
                    }}
                  >
                    {/* biome-ignore lint/a11y/useKeyWithClickEvents: TablePane owns Enter, Space, F2 and arrow-key navigation across grid cells. */}
                    <td
                      class="table-title-column table-cell"
                      classList={{ 'table-title-actions': !!props.onRowMenu }}
                      tabIndex={props.focused?.rowId === row.block.block.id && props.focused.fieldId === null ? 0 : -1}
                      onFocus={() => props.onFocus?.(row, null)}
                      onClick={event => {
                        event.stopPropagation();
                        if (!(event.target as HTMLElement).closest('input, textarea, button'))
                          props.onOpen(row, listOpensBeside(event, !!props.neighbour));
                      }}
                    >
                      {props.title(row)}
                      <Show when={row.block.block.kind === 'block' && pageNamed(index())}>
                        <div class="table-page-title">in {displayTitle(row.block.page.text, lookup)}</div>
                      </Show>
                      <Button
                        class="table-row-beside"
                        label={row.block.block.kind === 'block' ? 'Open note beside' : 'Open note beside'}
                        onClick={event => {
                          event.stopPropagation();
                          props.onOpen(row, true);
                        }}
                      >
                        ↗
                      </Button>
                      <Show when={props.onRowMenu}>
                        <Button
                          class="table-row-menu"
                          icon="more"
                          label={`Actions for ${rowLabel(row)}`}
                          aria-haspopup="menu"
                          onClick={event => {
                            event.stopPropagation();
                            props.onRowMenu?.(row, event.currentTarget);
                          }}
                        />
                      </Show>
                    </td>
                    <For each={props.columns}>
                      {id => (
                        // biome-ignore lint/a11y/useKeyWithClickEvents: TablePane owns Enter, Space, F2 and arrow-key navigation across grid cells.
                        <td
                          class={`table-cell table-kind-${props.field(id)?.kind ?? 'text'}`}
                          data-field-id={id}
                          tabIndex={
                            props.focused?.rowId === row.block.block.id && props.focused.fieldId === id ? 0 : -1
                          }
                          onFocus={() => props.onFocus?.(row, id)}
                          onClick={event => {
                            event.stopPropagation();
                            if ((event.target as HTMLElement).closest('input, textarea, button, a, .cm-editor')) return;
                            event.currentTarget.focus({ preventScroll: true });
                            const field = props.field(id);
                            if (field) props.onClickCell?.(row, field, event.currentTarget);
                          }}
                          onDblClick={event => {
                            event.stopPropagation();
                            const field = props.field(id);
                            if (!(event.target as HTMLElement).closest('input, textarea, .cm-editor') && field)
                              props.onEdit?.(row, field, event.currentTarget);
                          }}
                        >
                          {props.cell(row, id)}
                        </td>
                      )}
                    </For>
                    <Show when={props.refs}>
                      <td class="table-refs">{props.reference?.(row, false)}</td>
                    </Show>
                  </tr>
                </>
              );
            }}
          </For>
        </tbody>
      </table>
    );
  };
  const cardsLayout = () => {
    let cards!: HTMLDivElement;
    createEffect(() => {
      const press = props.onRowPress;
      if (!press) return;
      onCleanup(
        longPress(
          cards,
          ({ x, y }) => {
            const card = document.elementFromPoint(x, y)?.closest<HTMLElement>('.table-card');
            const row = card && rows().find(entry => entry.row.block.block.id === card.dataset.blockId)?.row;
            if (card && row) press(row, card);
          },
          { ignore: 'input, textarea' },
        ),
      );
    });
    return (
      <div ref={cards} class="table-cards" role="list" aria-label="Members">
        <For each={rows()}>
          {(entry, index) => {
            const row = entry.row;
            const task = createMemo(() => rowTask(row, props.field));
            const facts = createMemo(() => {
              const value = task();
              const today = props.workshop.todayDate();
              return value ? taskFacts(value, { date: today, today }) : [];
            });
            // A phone card lists every field in property rows, so the first two columns need no summary line above them.
            const summary = createMemo(() =>
              task() || props.phone
                ? []
                : props.columns.slice(0, 2).flatMap(id => {
                    const values = row.attributes?.[id] ?? row.values[id] ?? [];
                    const text = values
                      .map(value => plainText(value.text, target => props.workshop.lookup(target)))
                      .filter(Boolean)
                      .join(', ');
                    return text ? [{ id, text }] : [];
                  }),
            );
            const hidden = (field: FieldDefinition) =>
              task()
                ? ['status', 'scheduled', 'deadline', 'priority'].includes(taskFieldName(field) ?? '')
                : !props.phone && props.columns.slice(0, 2).includes(field.id);
            const filled = (field: FieldDefinition) =>
              [...(row.values[field.id] ?? []), ...(row.attributes?.[field.id] ?? [])].some(value => value.text.trim());
            const listed = createMemo(() =>
              props.cardFields(row).filter(field => !hidden(field) && (!props.phone || filled(field))),
            );
            return (
              <>
                <Show when={entry.group}>
                  {group => (
                    <div class="table-card-group">
                      <Button aria-expanded={!entry.hidden} onClick={() => props.onGroup?.(group().key)}>
                        <Icon name={entry.hidden ? 'right' : 'down'} />
                        {group().title}
                        <span class="table-popup-count">{group().count}</span>
                      </Button>
                    </div>
                  )}
                </Show>
                <Show when={!props.grouped && props.tagged?.rowId === row.block.block.id}>
                  <div class="table-card-group" role="presentation">
                    <span class="table-member-group-label">
                      Tagged notes <span>{props.tagged?.count}</span>
                    </span>
                  </div>
                </Show>
                {/* biome-ignore lint/a11y/useKeyWithClickEvents: Keyboard focus lands on the card title button and field controls inside each listitem. */}
                <article
                  hidden={entry.hidden}
                  class="table-card"
                  data-block-id={row.block.block.id}
                  classList={{
                    leaf: props.phone,
                    selected: !props.phone && props.selected === row.block.block.id,
                    'table-card-finished': !!task() && isFinished(task()!),
                  }}
                  role="listitem"
                  onClick={event => {
                    if (
                      !(event.target as HTMLElement).closest('button, [role="button"], input, textarea, a, .cm-editor')
                    )
                      props.onOpen(row, listOpensBeside(event, !!props.neighbour));
                  }}
                >
                  <Show
                    when={props.editingTitle === row.block.block.id}
                    fallback={
                      <Button
                        class="table-card-title"
                        onClick={event => props.onOpen(row, listOpensBeside(event, !!props.neighbour))}
                      >
                        <Show when={task()?.status}>
                          {status => (
                            <span
                              class="table-card-status"
                              role="img"
                              aria-label={statusLabels[status()]}
                              title={statusLabels[status()]}
                            >
                              <Icon name={statusIcons[status()]} />
                            </span>
                          )}
                        </Show>
                        <span class="table-card-text">
                          <BlockText
                            text={props.workshop.lookup(row.block.block.id)()?.text ?? row.block.block.text}
                            workshop={props.workshop}
                            interactive={false}
                            cards
                          />
                        </span>
                        <span class="table-card-arrow" aria-hidden="true">
                          <Icon name="right" />
                        </span>
                      </Button>
                    }
                  >
                    {props.title(row)}
                  </Show>
                  <Show when={row.block.block.kind === 'block' && pageNamed(index())}>
                    <div class="table-page-title">in {displayTitle(row.block.page.text, lookup)}</div>
                  </Show>
                  <Show when={facts().length || summary().length}>
                    <div class="table-card-facts">
                      <For each={facts()}>
                        {fact => (
                          <span
                            title={fact.label}
                            classList={{
                              'table-card-late': !!fact.late,
                              'table-card-warning': !!fact.warning && !fact.late,
                              'table-card-priority-high': fact.priority === 'high',
                            }}
                          >
                            {fact.text}
                          </span>
                        )}
                      </For>
                      <For each={summary()}>{value => <span title={fieldName(value.id)}>{value.text}</span>}</For>
                    </div>
                  </Show>
                  <Show when={props.onRowMenu && !props.phone}>
                    <Button
                      class="table-row-menu"
                      icon="more"
                      label={`Actions for ${rowLabel(row)}`}
                      aria-haspopup="menu"
                      onClick={event => {
                        event.stopPropagation();
                        props.onRowMenu?.(row, event.currentTarget);
                      }}
                    />
                  </Show>
                  <Show when={!props.phone || listed().length}>
                    <div class="table-card-fields">
                      <For each={listed()}>{field => props.cardCell(row, field)}</For>
                      <Show when={props.refs && !props.phone}>{props.reference?.(row, true)}</Show>
                    </div>
                  </Show>
                  <Show when={props.refs && props.phone}>{props.reference?.(row, true)}</Show>
                </article>
              </>
            );
          }}
        </For>
      </div>
    );
  };
  return (
    <Show when={props.cards ?? isPhone()} fallback={gridLayout()}>
      {cardsLayout()}
    </Show>
  );
}
