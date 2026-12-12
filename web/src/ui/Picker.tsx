import {
  createComputed,
  createEffect,
  createMemo,
  createSignal,
  createUniqueId,
  For,
  onCleanup,
  onMount,
  Show,
} from 'solid-js';
import type { JSX } from 'solid-js';
import { Popup } from './Popup';
import type { PopupAnchor, PopupPlacement } from './Popup';

export interface PickerProps<T> {
  anchor: PopupAnchor;
  placement?: PopupPlacement;
  /** Measure the natural height before placing a flex picker with an internally scrolling list. */
  fitContent?: boolean;
  /** False leaves the query field unfocused, so a touch screen opens the list without the keyboard. */
  autofocus?: boolean;
  label: string;
  /** The phone sheet's name in its head, centred between the grabber and the close circle (see Popup). */
  title?: string;
  width?: number;
  maxHeight?: number;
  scrim?: boolean;
  class?: string;
  style?: JSX.CSSProperties;
  onDismiss(): void;
  query: string;
  onQuery(value: string): void;
  placeholder: string;
  inputRef?(input: HTMLInputElement): void;
  /** Shown before the input, such as a mode chip. */
  prefix?: JSX.Element;
  /** Controls after the input; omitted by ordinary pickers. */
  queryActions?: JSX.Element;
  /** Optional second column, driven by onSelect. */
  preview?: JSX.Element;
  onSelect?(item: T | undefined): void;
  /** Shown between the input and the rows, such as a scope bar. */
  status?: JSX.Element;
  items: T[];
  initial?: number;
  key(item: T): string;
  /** Persisted selection, distinct from the keyboard cursor. */
  isCurrent?(item: T): boolean;
  row(item: T, selected: boolean): JSX.Element;
  /** The height in px that every row shares, which turns on windowing: only the rows in and near view are mounted, so a long
   * list opens, scrolls and filters in constant work. The cursor, arrows, Home and End, paging, `aria-setsize` and search still
   * span every item. Rows must be equally tall and unwrapped; this is the estimate they open with, and the real height is
   * measured once they mount. Not with `section`. */
  rowHeight?: number;
  /** Headings for contiguous item groups; item order and keyboard indices stay unchanged. */
  section?(item: T): string | undefined;
  disabledReason?(item: T): string | undefined;
  onPick(item: T, event: KeyboardEvent | MouseEvent): void;
  /** Preserve an explicit Enter while the current query has no ready selection. */
  onPendingPick?(event: KeyboardEvent): void;
  /** Extra keys on the highlighted item; return true when handled. */
  onKey?(event: KeyboardEvent, item: T | undefined): boolean;
  /** What Home and End do in the query: move its caret, with Ctrl or ⌘ jumping to the first or last row (`caret`, the default), or
   * jump there themselves while every chord stays the query's (`rows`, for a finder whose queries are short and lists long). */
  homeEnd?: 'caret' | 'rows';
  /** Results are loading. Rows already shown stay, dimmed, until fresh ones arrive, and Enter waits through onPendingPick. */
  busy?: boolean;
  /** Holds the popup unplaced. By default it waits for the first moment the picker is not loading, so a list that arrives late is placed once, at its size. */
  ready?: boolean;
  /** Where focus goes when the picker closes, for an opener that is replaced or re-rendered while it is open. */
  returnFocus?: HTMLElement | (() => HTMLElement | null);
  error?: string;
  empty: string;
}

interface Group<T> {
  section: string | undefined;
  start: number;
  items: T[];
}
/** Elements that take the keys and presses they are given; the picker's list keys and focus rescue leave them alone. */
const OWN_INPUT = 'button, a[href], input, textarea, select, summary, [contenteditable]:not([contenteditable="false"])';

/** A windowed list of this many rows or fewer mounts whole: a window saves nothing there. */
const WHOLE_LIST = 40;
/** A window moves a chunk of rows at a time and keeps at least one chunk mounted beyond each edge of the view. */
const ROW_CHUNK = 6;
/** The view's height until the list is placed and has one to measure. */
const OPENING_VIEW = 600;

/** The rows to mount among `count` rows `size` px tall, for a view `viewport` tall that starts `top` px below the first row's top edge. */
function rowWindow(count: number, size: number, top: number, viewport: number) {
  if (count <= WHOLE_LIST || !(size > 0)) return { start: 0, end: count };
  const first = Math.min(Math.max(0, Math.floor(top / size)), count - 1);
  const last = Math.min(Math.max(first + 1, Math.ceil((top + viewport) / size)), count);
  return {
    start: Math.max(0, Math.floor(first / ROW_CHUNK) * ROW_CHUNK - ROW_CHUNK),
    end: Math.min(count, Math.ceil(last / ROW_CHUNK) * ROW_CHUNK + ROW_CHUNK),
  };
}

/** Input on top, rows below. Arrows and PageUp/PageDown move, Enter picks, typing filters. */
export function Picker<T>(props: PickerProps<T>) {
  const id = createUniqueId();
  const listId = `${id}-list`;
  // The cursor is the key of the row it rests on, so it stays on that row as the list refreshes around it; none means the top.
  const [cursor, setCursor] = createSignal<string>();
  const [revealRevision, setRevealRevision] = createSignal(0);
  let list!: HTMLDivElement;
  let input!: HTMLInputElement;
  let opening = true,
    firstScroll = true,
    previousQuery = props.query;
  const settledNow = () => !props.busy || props.items.length > 0 || !!props.error;
  const initiallySettled = settledNow();
  const [settled, setSettled] = createSignal(initiallySettled);
  createComputed(() => {
    if (!settled() && settledNow()) setSettled(true);
  });
  const sections = (items: T[]) => {
    const section = props.section;
    const result: Group<T>[] = [];
    if (!section) return result;
    items.forEach((item, index) => {
      const label = section(item);
      const previous = result.at(-1);
      if (previous && previous.section === label) previous.items.push(item);
      else result.push({ section: label, start: index, items: [item] });
    });
    return result;
  };
  // A caller that clears its rows to load the next ones keeps the picker from blanking: the rows shown stay, with the
  // headings they were drawn under, until real rows replace them.
  const shown = createMemo<{ items: T[]; groups: Group<T>[] }>(
    previous => {
      const items = props.items;
      return props.busy && !items.length && previous.items.length ? previous : { items, groups: sections(items) };
    },
    { items: [], groups: [] },
  );
  const stale = createMemo(() => !!props.busy && !props.items.length && shown().items.length > 0);
  const selected = createMemo(() => {
    const key = cursor();
    const at = key === undefined ? 0 : shown().items.findIndex(item => props.key(item) === key);
    return Math.max(0, at);
  });
  const move = (index: number) => {
    const items = shown().items;
    const at = Math.max(0, Math.min(index, items.length - 1));
    const item = items[at];
    if (item === undefined) return;
    const unmoved = at === selected();
    setCursor(props.key(item));
    // A key that leaves the cursor where it is (Home on the first row, a page down on the last) still brings its row into view.
    if (unmoved) setRevealRevision(value => value + 1);
  };
  // Rows of one height (`rowHeight`) mount only in and near view; padding stands in for the rest, so the list still scrolls its
  // full length, and the cursor, keys and search still run over every item. The scroll position says which rows to mount.
  // The list's own height is capped so the popup's measurement of its natural height cannot squeeze it and lose its place.
  const windowed = props.rowHeight !== undefined && !props.section;
  const [rowSize, setRowSize] = createSignal(props.rowHeight ?? 0);
  const [viewport, setViewport] = createSignal(OPENING_VIEW);
  const [scrolled, setScrolled] = createSignal(0);
  const [origin, setOrigin] = createSignal(0);
  const range = createMemo(
    () =>
      windowed ? rowWindow(shown().items.length, rowSize(), scrolled() - origin(), viewport()) : { start: 0, end: 0 },
    { start: 0, end: 0 },
    { equals: (a, b) => a.start === b.start && a.end === b.end },
  );
  let windowBox: HTMLDivElement | undefined;
  const follow = () => setScrolled(list.scrollTop);
  // The row height, the view's height and where the first row sits are known only once rows mount and the popup is placed.
  const measure = () => {
    const height = list.querySelector('.picker-row')?.getBoundingClientRect().height;
    if (height) setRowSize(height);
    if (list.clientHeight) setViewport(list.clientHeight);
    if (windowBox) setOrigin(windowBox.getBoundingClientRect().top - list.getBoundingClientRect().top + list.scrollTop);
  };
  createComputed(() => {
    const items = shown().items,
      query = props.query;
    if (query !== previousQuery) {
      // A new query starts at its first result.
      previousQuery = query;
      opening = false;
      setCursor(undefined);
      setRevealRevision(value => value + 1);
    } else if (opening && items.length) {
      opening = false;
      const at = Math.max(0, Math.min(props.initial ?? 0, items.length - 1));
      setCursor(at > 0 ? props.key(items[at]!) : undefined);
      setRevealRevision(value => value + 1);
    }
  });
  let revealAt = 0,
    revealCenter = false,
    userMoved = false,
    margined: HTMLElement | undefined;
  // A row that is not mounted has no box to find, so a windowed list scrolls to a row by its place in the list.
  const revealRow = () => {
    if (!list?.isConnected) return;
    measure();
    if (!list.clientHeight) return;
    if (revealAt === 0 && !revealCenter) {
      if (!userMoved) list.scrollTop = 0;
    } else {
      const top = origin() + revealAt * rowSize(),
        bottom = top + rowSize();
      if (revealCenter) list.scrollTop = Math.max(0, top + (rowSize() - list.clientHeight) / 2);
      else if (top < list.scrollTop) list.scrollTop = top;
      else if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight;
    }
    setScrolled(list.scrollTop);
  };
  // Scroll only the list. scrollIntoView also scrolls every ancestor, and a popup that is still taking its height
  // turns that into a stale offset: the first row sits at the top and its group heading stays hidden above it.
  const reveal = () => {
    if (windowed) {
      revealRow();
      return;
    }
    const row = list?.isConnected ? list.querySelector<HTMLElement>('.picker-row.selected') : null;
    if (!row || !list.clientHeight) return;
    const previous = row.previousElementSibling;
    const lead = previous instanceof HTMLElement && previous.classList.contains('picker-section') ? previous : row;
    if (margined && margined !== row) margined.style.scrollMarginTop = '';
    margined = row;
    const origin = list.getBoundingClientRect().top - list.scrollTop;
    const leadTop = lead.getBoundingClientRect().top - origin,
      rowTop = row.getBoundingClientRect().top - origin;
    // A browser scroll of the active row (focus, the combobox's active descendant) honours this margin, so a group's
    // first row keeps its heading. The first row's margin is its own offset, which lands at the top of the list.
    row.style.scrollMarginTop =
      revealAt === 0 && !revealCenter ? `${Math.max(0, rowTop)}px` : `${Math.max(0, rowTop - leadTop)}px`;
    if (revealAt === 0 && !revealCenter) {
      if (!userMoved) list.scrollTop = 0;
      return;
    }
    if (revealCenter) {
      list.scrollTop = Math.max(0, rowTop + row.offsetHeight / 2 - list.clientHeight / 2);
      const box = list.getBoundingClientRect(),
        leadBox = lead.getBoundingClientRect();
      if (lead !== row && leadBox.top < box.top && lead.offsetHeight + row.offsetHeight <= list.clientHeight)
        list.scrollTop += leadBox.top - box.top;
      return;
    }
    const box = list.getBoundingClientRect(),
      leadBox = lead.getBoundingClientRect(),
      rowBox = row.getBoundingClientRect();
    if (leadBox.top < box.top) list.scrollTop += leadBox.top - box.top;
    else if (rowBox.bottom > box.bottom) list.scrollTop += rowBox.bottom - box.bottom;
    const again = lead.getBoundingClientRect(),
      next = list.getBoundingClientRect();
    if (again.top < next.top) list.scrollTop += again.top - next.top;
  };
  // Placement, focus and scroll anchoring can scroll the first row to the top after the reveal. Until the person
  // moves the list themselves, put it back so the first group's heading stays in view.
  const pinTop = () => {
    if (userMoved || revealAt !== 0 || revealCenter || !list || list.scrollTop === 0) return;
    list.scrollTop = 0;
  };
  const noteUserScroll = () => {
    userMoved = true;
  };
  createEffect(() => {
    revealAt = selected();
    revealRevision();
    revealCenter = firstScroll && props.initial !== undefined;
    firstScroll = false;
    userMoved = false;
    queueMicrotask(reveal);
    requestAnimationFrame(reveal);
  });
  const current = () => shown().items[selected()];
  createEffect(() => props.onSelect?.(current()));
  const pick = (item: T, event: KeyboardEvent | MouseEvent) => {
    if (props.disabledReason?.(item)) return;
    props.onPick(item, event);
  };
  const row = (item: T, index: () => number) => {
    const reason = () => props.disabledReason?.(item);
    return (
      <div
        id={`${id}-${index()}`}
        role="option"
        aria-selected={props.isCurrent ? props.isCurrent(item) : index() === selected()}
        aria-setsize={windowed ? shown().items.length : undefined}
        aria-posinset={windowed ? index() + 1 : undefined}
        aria-disabled={!!reason()}
        aria-description={reason()}
        title={reason()}
        class={`picker-row ${index() === selected() ? 'selected' : ''}`}
        onPointerMove={() => setCursor(props.key(item))}
        onKeyDown={event => {
          if (event.key === 'Enter') {
            event.preventDefault();
            event.stopPropagation();
            pick(item, event);
          }
        }}
        onClick={event => pick(item, event)}
      >
        {props.row(item, index() === selected())}
      </div>
    );
  };
  // A page of rows from the cursor, keeping one row of overlap; rows taller than the list still move by one.
  const page = (direction: 1 | -1) => {
    if (windowed) {
      move(selected() + direction * Math.max(1, Math.floor(list.clientHeight / rowSize()) - 1));
      return;
    }
    const rows = list.querySelectorAll<HTMLElement>('.picker-row');
    const from = rows[selected()];
    if (!from) return;
    const top = from.getBoundingClientRect().top,
      reach = Math.max(from.offsetHeight, list.clientHeight - from.offsetHeight);
    let at = selected();
    for (
      let next = at + direction;
      next >= 0 && next < rows.length && Math.abs(rows[next]!.getBoundingClientRect().top - top) <= reach;
      next += direction
    )
      at = next;
    move(at === selected() ? at + direction : at);
  };
  // Keys are taken at the popup's root, so a click that lands on a gap, heading or row cannot strand them.
  const keydown = (event: KeyboardEvent) => {
    if (event.isComposing || event.keyCode === 229) return;
    const target = event.target;
    if (target !== input && target instanceof Element && target.closest(OWN_INPUT)) return;
    const count = shown().items.length;
    const modified = event.ctrlKey || event.metaKey || event.altKey || event.shiftKey;
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      move(count ? (selected() + (event.key === 'ArrowDown' ? 1 : -1) + count) % count : 0);
    } else if ((event.key === 'PageDown' || event.key === 'PageUp') && !modified) {
      event.preventDefault();
      page(event.key === 'PageDown' ? 1 : -1);
    } else if (
      (event.key === 'Home' || event.key === 'End') &&
      (target === input && props.homeEnd !== 'rows'
        ? (event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey
        : !modified)
    ) {
      // Home and End edit the query's caret; with Ctrl or Cmd they jump the list. A finder (`homeEnd="rows"`) jumps on the plain
      // keys and leaves every chord to the caret.
      event.preventDefault();
      move(event.key === 'Home' ? 0 : count - 1);
    } else if (event.key === 'Enter') {
      // Rows left over from the previous query are not a selection for this one.
      event.preventDefault();
      const item = stale() ? undefined : current();
      if (item !== undefined) pick(item, event);
      else props.onPendingPick?.(event);
    } else if (props.onKey?.(event, stale() ? undefined : current())) {
      event.preventDefault();
      queueMicrotask(() => {
        if (input.isConnected) input.focus({ preventScroll: true });
      });
    }
  };
  // A press on the list, a gap or a heading must not take focus from the query; a press elsewhere that does leaves it to be
  // given back on the click, unless it is selecting text or the query was not focused to begin with (touch).
  let inputHadFocus = false;
  const mousedown = (event: MouseEvent) => {
    inputHadFocus = document.activeElement === input;
    const target = event.target;
    if (
      event.button !== 0 ||
      !(target instanceof Element) ||
      target.closest(OWN_INPUT) ||
      !(list.contains(target) || target.closest('.picker-query') || target === list.parentElement)
    )
      return;
    event.preventDefault();
  };
  const click = () => {
    // The popup's own box takes focus from a press on any part of it that is not focusable.
    const active = document.activeElement;
    if (!inputHadFocus || !input.isConnected || (active && active !== document.body && active !== list.parentElement))
      return;
    const selection = window.getSelection();
    if (selection && !selection.isCollapsed) return;
    input.focus({ preventScroll: true });
  };
  onMount(() => {
    const panel = list.parentElement;
    list.addEventListener('wheel', noteUserScroll, { passive: true });
    list.addEventListener('pointerdown', noteUserScroll);
    list.addEventListener('scroll', pinTop);
    if (windowed) list.addEventListener('scroll', follow, { passive: true });
    // The list's height arrives with popup placement, after the first reveal. A scroll made against a short list sticks
    // once the popup grows, hiding the group heading above the first row.
    const observer = new ResizeObserver(() => reveal());
    observer.observe(list);
    if (panel) {
      panel.addEventListener('keydown', keydown);
      panel.addEventListener('mousedown', mousedown);
      panel.addEventListener('click', click);
    }
    onCleanup(() => {
      observer.disconnect();
      list.removeEventListener('wheel', noteUserScroll);
      list.removeEventListener('pointerdown', noteUserScroll);
      list.removeEventListener('scroll', pinTop);
      list.removeEventListener('scroll', follow);
      panel?.removeEventListener('keydown', keydown);
      panel?.removeEventListener('mousedown', mousedown);
      panel?.removeEventListener('click', click);
    });
  });
  // A picker placed from its natural height is a column: the room the popup is given bounds the list, which scrolls under the
  // query. The command palette places itself and sizes to its content, so it is not one; its stylesheet (find.css) bounds the list
  // instead. A result list never slides over its trigger.
  const column = props.placement !== 'top';
  return (
    <Popup
      anchor={props.anchor}
      placement={props.placement}
      fitContent={props.fitContent ?? column}
      cover={false}
      scrollingList={column}
      autofocus={props.autofocus}
      ready={props.ready ?? (initiallySettled ? undefined : settled())}
      returnFocus={props.returnFocus}
      onDismiss={props.onDismiss}
      label={props.label}
      title={props.title}
      width={props.width ?? 560}
      maxHeight={props.maxHeight}
      scrim={props.scrim}
      class={`picker ${column ? 'picker-column ' : ''}${props.class ?? ''}`}
      style={props.style}
    >
      <div class="picker-query">
        {props.prefix}
        <input
          ref={element => {
            input = element;
            props.inputRef?.(element);
          }}
          class="picker-input"
          role="combobox"
          aria-expanded="true"
          aria-haspopup="listbox"
          aria-controls={listId}
          aria-autocomplete="list"
          aria-activedescendant={
            shown().items.length && (!windowed || (selected() >= range().start && selected() < range().end))
              ? `${id}-${selected()}`
              : undefined
          }
          aria-label={props.label}
          placeholder={props.placeholder}
          value={props.query}
          onInput={event => props.onQuery(event.currentTarget.value)}
        />
        {props.queryActions}
        <span class="visually-hidden" role="status">
          {props.busy ? 'Loading…' : ''}
        </span>
      </div>
      {props.status}
      <div
        ref={list}
        id={listId}
        class="picker-list"
        style={windowed ? { 'max-height': '100vh' } : undefined}
        role="listbox"
        aria-label={props.label}
        aria-busy={props.busy || undefined}
        data-stale={stale() ? '' : undefined}
      >
        <Show when={props.error}>
          <p class="error" role="alert">
            {props.error}
          </p>
        </Show>
        {/* Rows stay put while loading; the wait is a line along the list's top edge, and only an empty list says it in words. */}
        <Show when={props.busy && !shown().items.length}>
          <p class="empty-state">Loading…</p>
        </Show>
        <Show
          when={props.section}
          fallback={
            windowed ? (
              <div
                ref={windowBox}
                style={{
                  'padding-top': `${range().start * rowSize()}px`,
                  'padding-bottom': `${(shown().items.length - range().end) * rowSize()}px`,
                }}
              >
                <For each={shown().items.slice(range().start, range().end)}>
                  {(item, index) => row(item, () => range().start + index())}
                </For>
              </div>
            ) : (
              <For each={shown().items}>{row}</For>
            )
          }
        >
          <For each={shown().groups}>
            {group => (
              <Show
                when={group.section !== undefined}
                fallback={<For each={group.items}>{(item, index) => row(item, () => group.start + index())}</For>}
              >
                <div class="picker-group" role="group" aria-label={group.section}>
                  <div class="picker-section" aria-hidden="true">
                    {group.section}
                  </div>
                  <For each={group.items}>{(item, index) => row(item, () => group.start + index())}</For>
                </div>
              </Show>
            )}
          </For>
        </Show>
        <Show when={!props.busy && !props.error && !shown().items.length}>
          <p class="empty-state">{props.empty}</p>
        </Show>
      </div>
      {props.preview}
    </Popup>
  );
}
