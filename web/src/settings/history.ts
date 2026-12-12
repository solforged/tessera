import type { HistoryEntry } from '../api/types';

/** Who made a change: You for this person's windows, Agent, a synced device's name, or the client's name. */
export function historyActor(
  entry: HistoryEntry,
  replicaDevice: string | null,
  deviceName: (id: string) => string | undefined,
): string {
  const remote = entry.origin ? deviceName(entry.origin) : undefined;
  if (remote !== undefined) return remote || 'Phone';
  if (entry.origin && replicaDevice && entry.origin !== replicaDevice) return 'Another device';
  if (entry.actor.kind === 'agent') return 'Agent';
  return entry.actor.kind === 'person' || entry.actor.name.startsWith('tessera-web') ? 'You' : entry.actor.name;
}

/** Changes read at a time. */
export const HISTORY_PAGE = 50;
/** Pages a refresh reads past the newest to reach what is loaded, before it starts over from the newest. */
const CATCH_UP_PAGES = 10;

/** The changes loaded so far, newest first with each sequence once, and whether older ones remain. */
export interface HistoryList {
  entries: readonly HistoryEntry[];
  more: boolean;
}

/** A read of the newest changes, and whether the log ended within it. */
export interface HistoryRun {
  entries: HistoryEntry[];
  end: boolean;
}

export type HistoryRead = (limit: number, before?: number) => Promise<HistoryEntry[]>;

/**
 * The newest changes, read on until they meet `newest`, the newest sequence already loaded: when more than a page
 * was committed since the last read, the pages between are read too instead of leaving a hole in the list.
 */
export async function readNewest(read: HistoryRead, newest?: number): Promise<HistoryRun> {
  let page = await read(HISTORY_PAGE);
  let entries = page;
  for (
    let extra = 0;
    newest !== undefined && page.length === HISTORY_PAGE && entries.at(-1)!.seq > newest + 1 && extra < CATCH_UP_PAGES;
    extra++
  ) {
    page = await read(HISTORY_PAGE, entries.at(-1)!.seq);
    entries = entries.concat(page);
  }
  return { entries, end: page.length < HISTORY_PAGE };
}

/** Marks the entries from `start` as undone when an undo among `by` reversed them after they were read. */
function markUndone(entries: HistoryEntry[], start: number, by: readonly HistoryEntry[]) {
  const links = new Map<number, number>();
  for (const entry of by) if (entry.undoes !== null) links.set(entry.undoes, entry.seq);
  if (links.size === 0) return;
  for (let index = start; index < entries.length; index++) {
    const entry = entries[index]!;
    const undoneBy = links.get(entry.seq);
    if (undoneBy !== undefined && entry.undone_by === null)
      entries[index] = { ...entry, undoable: false, undone_by: undoneBy };
  }
}

/**
 * The newest read in place of the loaded entries it covers, so pages loaded further back stay, entries keep their
 * identity unless they changed, and older entries an undo in the run reversed read as undone. The run replaces the
 * list when it cannot be joined to it: it stopped short of the loaded entries, or a sync renumbered changes under
 * them, which would leave rows whose Undo acts on other changes.
 */
export function joinNewest(list: HistoryList | undefined, run: HistoryRun): HistoryList {
  const loaded = list?.entries ?? [];
  const entries: HistoryEntry[] = [];
  // The first loaded entry the run has not accounted for.
  let next = 0;
  let intact = true;
  for (const entry of run.entries) {
    const old = loaded[next];
    if (old?.seq === entry.seq) {
      next++;
      // A sync renumbers a replica's unconfirmed changes, so a sequence can name another change than it did.
      if (old.change_id !== entry.change_id || old.created_at !== entry.created_at) intact = false;
      // An entry that read the same keeps its object, so its row keeps its element, focus and hover.
      entries.push(JSON.stringify(old) === JSON.stringify(entry) ? old : entry);
    } else {
      // The run holds every change down to its oldest, so a loaded entry it skips no longer exists.
      if (old && old.seq > entry.seq) intact = false;
      entries.push(entry);
    }
  }
  if (run.end) return { entries, more: false };
  const missed = next === 0 && loaded.length > 0 && loaded[0]!.seq + 1 < run.entries.at(-1)!.seq;
  if (!intact || missed) return { entries, more: true };
  for (let index = next; index < loaded.length; index++) entries.push(loaded[index]!);
  markUndone(entries, run.entries.length, run.entries);
  const more = list && next < loaded.length ? list.more : true;
  const unchanged = entries.length === loaded.length && entries.every((entry, i) => entry === loaded[i]);
  return list && unchanged && more === list.more ? list : { entries, more };
}

/**
 * `page`, read before the sequence `before`, after the loaded entries. The list stays as it is when a refresh has
 * since moved where it ends, since the page would no longer follow it.
 */
export function appendOlder(list: HistoryList, before: number, page: readonly HistoryEntry[]): HistoryList {
  if (list.entries.at(-1)?.seq !== before) return list;
  const entries = list.entries.concat(page);
  markUndone(entries, list.entries.length, list.entries);
  return { entries, more: page.length === HISTORY_PAGE };
}
