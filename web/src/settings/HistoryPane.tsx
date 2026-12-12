import { For, Show, createEffect, createSignal, on, onCleanup, onMount } from 'solid-js';
import type { HistoryEntry } from '../api/types';
import type { WorkshopClient } from '../document/contract';
import type { OpenTarget, PaneId, SettingsViewState } from '../core/contract';
import { besideHint, opensBeside } from '../core/beside';
import { hubDevices, sync } from '../sync/state';
import { Button } from '../ui/Button';
import { Icon } from '../ui/Icon';
import { HISTORY_PAGE, appendOlder, historyActor, joinNewest, readNewest } from './history';
import type { HistoryList } from './history';
import { isoMinute, workshopZone } from './time';
import './settings.css';

/**
 * Every change to the workshop, newest first, with its author and Undo while it can still be undone. Changes that
 * arrive while it is open join the pages already loaded, and the entry being read stays where it is.
 */
export function HistoryPane(props: {
  pane: PaneId;
  view: SettingsViewState;
  workshop: WorkshopClient;
  onOpen(target: OpenTarget, beside: boolean): void;
  onViewChange(view: SettingsViewState): void;
}) {
  const zone = workshopZone(props.workshop);
  const when = (value: number) => isoMinute(value, zone());
  let region!: HTMLDivElement;
  let closed = false;
  onCleanup(() => {
    closed = true;
  });
  const [list, setList] = createSignal<HistoryList>();
  const [error, setError] = createSignal('');
  const [refreshing, setRefreshing] = createSignal(false);
  const [loading, setLoading] = createSignal(false);
  /** The first row the reader can see, below the sticky header, and where it sits in the window. */
  const firstVisible = () => {
    const rows = region.getElementsByClassName('settings-change') as HTMLCollectionOf<HTMLElement>;
    if (rows.length === 0) return undefined;
    const header = region.querySelector<HTMLElement>('.settings-header');
    const covered =
      header && getComputedStyle(header).position === 'sticky' ? header.getBoundingClientRect().bottom : 0;
    const top = Math.max(region.getBoundingClientRect().top, covered);
    let low = 0;
    let high = rows.length - 1;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (rows[middle]!.getBoundingClientRect().bottom > top) high = middle;
      else low = middle + 1;
    }
    return { row: rows[low]!, top: rows[low]!.getBoundingClientRect().top };
  };
  /**
   * Runs `change`, which can add or remove rows above the reader, then puts the first visible entry back where it
   * was; the browser's own anchoring is off for this pane. At the top there is nothing to hold: the newest changes
   * arrive in view.
   */
  const holding = (change: () => void) => {
    const anchor = region.scrollTop > 0 ? firstVisible() : undefined;
    change();
    if (!anchor) return;
    const row = anchor.row.isConnected
      ? anchor.row
      : region.querySelector<HTMLElement>(`[data-seq="${anchor.row.dataset.seq}"]`);
    if (row) region.scrollTop += row.getBoundingClientRect().top - anchor.top;
  };
  let readFailed = false;
  /** Shows `message`, or clears it when empty, without moving the entries below it. A failed read clears itself. */
  const report = (message: string, read = false) => {
    readFailed = read && message !== '';
    if (error() !== message) holding(() => setError(message));
  };
  const load = async () => {
    try {
      const run = await readNewest(
        (limit, before) => props.workshop.api.history(limit, before),
        list()?.entries[0]?.seq,
      );
      if (closed) return;
      const next = joinNewest(list(), run);
      if (next !== list()) holding(() => setList(next));
      if (readFailed) report('');
    } catch (reason) {
      if (!closed) report(reason instanceof Error ? reason.message : String(reason), true);
    }
  };
  let running: Promise<void> | undefined;
  let queued = false;
  /** Reads the newest changes one pass at a time; changes arriving during a pass are read together by one more. */
  const refresh = () => {
    if (running) {
      queued = true;
      return running;
    }
    setRefreshing(true);
    const passes = async () => {
      try {
        do {
          queued = false;
          await load();
        } while (queued && !closed);
      } finally {
        running = undefined;
        setRefreshing(false);
      }
    };
    running = passes();
    return running;
  };
  createEffect(
    on(
      () => props.workshop.changeSequence(),
      () => {
        void refresh();
      },
    ),
  );
  const showMore = async () => {
    const before = list()?.entries.at(-1)?.seq;
    if (before === undefined || loading()) return;
    setLoading(true);
    report('');
    try {
      const page = await props.workshop.api.history(HISTORY_PAGE, before);
      // A refresh that started over from the newest changes moved the list's end while this page was on its way.
      const current = list();
      if (current && !closed) setList(appendOlder(current, before, page));
    } catch (reason) {
      if (!closed) report(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setLoading(false);
    }
  };
  const [undoing, setUndoing] = createSignal<number | null>(null);
  const undo = async (seq: number) => {
    if (undoing() !== null) return;
    setUndoing(seq);
    report('');
    try {
      await props.workshop.api.undoChange(seq);
      await refresh();
    } catch (reason) {
      report(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setUndoing(null);
    }
  };
  const actor = (entry: HistoryEntry) =>
    historyActor(
      entry,
      sync.state()?.replica?.device_id ?? null,
      id => hubDevices.state()?.devices.find(device => device.id === id)?.name,
    );
  const [scrolled, setScrolled] = createSignal(false);
  onMount(() => {
    region.scrollTop = props.view.scroll;
    setScrolled(region.scrollTop > 0);
  });
  return (
    <div
      ref={region}
      class="settings-pane history-pane"
      tabIndex={0}
      aria-label="History"
      aria-busy={refreshing() || loading() || undoing() !== null}
      onScroll={() => {
        props.onViewChange({ scroll: region.scrollTop });
        setScrolled(region.scrollTop > 0);
      }}
    >
      <div class="settings-layout">
        <div class="settings-main">
          <header class="settings-header" data-scrolled={scrolled() ? '' : undefined}>
            <div class="settings-heading">
              <h1>History</h1>
            </div>
          </header>
          <Show when={error()}>
            {message => (
              <p class="error" role="alert">
                {message()}
              </p>
            )}
          </Show>
          <Show when={list()}>
            {loaded => (
              <Show
                when={loaded().entries.length > 0}
                fallback={
                  <p class="settings-empty">
                    No changes yet. Edits to this workshop appear here with their author and Undo when available.
                  </p>
                }
              >
                <ol class="settings-changes">
                  <For each={loaded().entries}>
                    {change => (
                      <li
                        class="settings-change"
                        data-seq={change.seq}
                        data-undone={change.undone_by === null ? undefined : ''}
                      >
                        <div class="settings-label">
                          <span class="settings-name">{change.summary}</span>
                          <p>
                            <span class="settings-mono">
                              {actor(change)} ·{' '}
                              <time dateTime={new Date(change.created_at).toISOString()}>
                                {when(change.created_at)}
                              </time>
                            </span>
                            <Show when={change.page}>
                              {page => (
                                <>
                                  <span class="settings-mono"> · </span>
                                  <button
                                    type="button"
                                    class="settings-page-link"
                                    title={`Open note · ${besideHint}`}
                                    onClick={event =>
                                      props.onOpen({ kind: 'page', pageId: page().id }, opensBeside(event))
                                    }
                                  >
                                    {page().text}
                                  </button>
                                </>
                              )}
                            </Show>
                          </p>
                        </div>
                        <Show
                          when={change.undoable}
                          fallback={
                            <Show when={change.undone_by !== null}>
                              <span class="settings-aside">Undone</span>
                            </Show>
                          }
                        >
                          <Button
                            class="bordered"
                            disabled={undoing() !== null || loading()}
                            onClick={() => {
                              void undo(change.seq);
                            }}
                          >
                            {undoing() === change.seq ? 'Undoing…' : 'Undo'}
                          </Button>
                        </Show>
                      </li>
                    )}
                  </For>
                </ol>
                <Show when={loaded().more}>
                  <Button
                    class="settings-show-more"
                    disabled={loading() || undoing() !== null}
                    onClick={() => {
                      void showMore();
                    }}
                  >
                    <Icon name="right" />
                    {loading() ? 'Loading…' : 'Show more'}
                  </Button>
                </Show>
              </Show>
            )}
          </Show>
        </div>
      </div>
    </div>
  );
}
