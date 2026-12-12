import { afterAll, afterEach, expect, spyOn, test } from 'bun:test';
import { ApiError, createApi, setTransport } from '../api/client';
import type { HistoryEntry } from '../api/types';
import { appendOlder, joinNewest, readNewest } from './history';
import type { HistoryRead } from './history';

const fetchMock = spyOn(globalThis, 'fetch');
afterEach(() => {
  fetchMock.mockReset();
  setTransport((url, init) => fetch(url, init));
});
afterAll(() => {
  fetchMock.mockRestore();
});

const entry: HistoryEntry = {
  seq: 91,
  change_id: 'change-91',
  origin: 'phone-device',
  actor: { kind: 'client', name: 'tessera-web:phone-window' },
  reason: 'Revised a note',
  created_at: Date.UTC(2026, 9, 22, 12, 30),
  summary: 'Changed a block',
  page: {
    id: 'page',
    kind: 'page',
    parent_id: null,
    page_id: 'page',
    text: 'A note',
    heading: null,
    archived: false,
    revision: 1,
    created_at: 1,
    updated_at: 1,
  },
  undoable: true,
  undone_by: null,
  undoes: null,
};

test('history reads the entries envelope and defaults to the newest 50', async () => {
  fetchMock.mockResolvedValueOnce(Response.json({ entries: [entry] }));
  const client = createApi('http://history.test');
  expect(await client.history()).toEqual([entry]);
  const [url, init] = fetchMock.mock.calls[0]!;
  expect(String(url)).toBe('http://history.test/api/history?limit=50');
  expect(init?.method).toBe('GET');
});

test('history passes the last sequence as an exclusive before cursor', async () => {
  const earlier: HistoryEntry = {
    ...entry,
    seq: 90,
    change_id: null,
    origin: null,
    actor: { kind: 'person' },
    page: null,
    undoable: false,
    undone_by: 91,
    undoes: 75,
  };
  fetchMock.mockResolvedValueOnce(Response.json({ entries: [earlier] }));
  const client = createApi('http://history.test');
  expect(await client.history(50, 91)).toEqual([earlier]);
  expect(String(fetchMock.mock.calls[0]![0])).toBe('http://history.test/api/history?limit=50&before=91');
});

test('undoChange attributes the undo to the workshop client window', async () => {
  const receipt = {
    seq: 92,
    undone: 91,
    kept_pages: [],
    committed: { seq: 92, revisions: [], settings: [], deletions: [], replayed: false, text_rewrites: [] },
  };
  fetchMock.mockResolvedValueOnce(Response.json(receipt));
  const client = createApi('http://history.test', 'tessera-web:window-identity');
  expect(await client.undoChange(91)).toEqual(receipt);
  const [url, init] = fetchMock.mock.calls[0]!;
  expect(String(url)).toBe('http://history.test/api/history/91/undo');
  expect(init?.method).toBe('POST');
  expect(JSON.parse(String(init?.body))).toEqual({ actor: { kind: 'client', name: 'tessera-web:window-identity' } });
});

test('a refused undo preserves the service message for inline display', async () => {
  const message = 'change 91 was already undone by change 92';
  fetchMock.mockResolvedValueOnce(Response.json({ error: { code: 'conflict', message } }, { status: 409 }));
  const client = createApi('http://history.test', 'tessera-web:window-identity');
  try {
    await client.undoChange(91);
    throw new Error('The undo should have been refused.');
  } catch (error) {
    if (!(error instanceof ApiError)) throw error;
    expect(error.message).toBe(message);
    expect(error.status).toBe(409);
  }
});

test('history names who made each change without showing raw device ids', async () => {
  const { historyActor } = await import('./history');
  const names = (id: string) => (({ 'phone-device': 'Pixel', 'unnamed-device': '' }) as Record<string, string>)[id];
  expect(historyActor(entry, 'mac-device', names)).toBe('Pixel');
  expect(historyActor({ ...entry, origin: 'unnamed-device' }, 'mac-device', names)).toBe('Phone');
  expect(historyActor({ ...entry, origin: '01JUNKNOWN' }, 'mac-device', names)).toBe('Another device');
  expect(historyActor({ ...entry, origin: 'mac-device' }, 'mac-device', names)).toBe('You');
  expect(historyActor({ ...entry, origin: null, actor: { kind: 'agent' } as HistoryEntry['actor'] }, null, names)).toBe(
    'Agent',
  );
  expect(historyActor({ ...entry, origin: null, actor: { kind: 'client', name: 'tessera-cli' } }, null, names)).toBe(
    'tessera-cli',
  );
});

/** Changes 1 to `newest`, newest first, each with its own sequence, id and time. */
const log = (newest: number): HistoryEntry[] =>
  Array.from({ length: newest }, (_, index) => {
    const seq = newest - index;
    return { ...entry, seq, change_id: `change-${seq}`, created_at: seq, page: null };
  });
const readLog =
  (changes: HistoryEntry[]): HistoryRead =>
  async (limit, before) =>
    changes.filter(change => before === undefined || change.seq < before).slice(0, limit);
const seqs = (changes: readonly HistoryEntry[]) => changes.map(change => change.seq);
/** The newest 50 of changes 1 to 100, then the next 50 after Show more. */
const twoPages = async () => appendOlder(joinNewest(undefined, await readNewest(readLog(log(100)))), 51, log(50));

test('newer changes join every loaded page and leave unchanged rows as they were', async () => {
  const shown = await twoPages();
  expect(seqs(shown.entries)).toEqual(seqs(log(100)));
  const next = joinNewest(shown, await readNewest(readLog(log(120)), 100));
  expect(seqs(next.entries)).toEqual(seqs(log(120)));
  expect(next.entries[20]).toBe(shown.entries[0]);
  expect(next.entries.at(-1)).toBe(shown.entries.at(-1));
  expect(next.more).toBe(shown.more);
  // Nothing new: the same list comes back, so no row is rebuilt or moved.
  expect(joinNewest(next, await readNewest(readLog(log(120)), 120))).toBe(next);
});

test('a refresh that missed more than a page reads the pages between instead of leaving a hole', async () => {
  const shown = joinNewest(undefined, await readNewest(readLog(log(100))));
  const before: Array<number | undefined> = [];
  const read: HistoryRead = (limit, cursor) => {
    before.push(cursor);
    return readLog(log(300))(limit, cursor);
  };
  const next = joinNewest(shown, await readNewest(read, 100));
  expect(before).toEqual([undefined, 251, 201, 151]);
  expect(seqs(next.entries)).toEqual(seqs(log(300)).slice(0, 250));
});

test('a refresh too far behind starts over from the newest changes', async () => {
  const shown = joinNewest(undefined, await readNewest(readLog(log(100))));
  const next = joinNewest(shown, await readNewest(readLog(log(5000)), 100));
  expect(next.entries[0]?.seq).toBe(5000);
  expect(next.entries.every(change => change.seq > 100)).toBe(true);
  expect(next.more).toBe(true);
});

test('a sync that renumbers changes drops the loaded rows its sequences no longer describe', async () => {
  const shown = await twoPages();
  const renumbered = log(101).map(change =>
    change.seq === 100 ? { ...change, change_id: 'rebased', created_at: 1_000 } : change,
  );
  const next = joinNewest(shown, await readNewest(readLog(renumbered), 100));
  expect(seqs(next.entries)).toEqual(seqs(renumbered).slice(0, 50));
  expect(next.more).toBe(true);
});

test('an undo among the newest changes marks the older loaded change it reversed as undone', async () => {
  const shown = await twoPages();
  const undo = { ...log(101)[0]!, undoable: false, undoes: 20 };
  const next = joinNewest(shown, await readNewest(readLog([undo, ...log(100)]), 100));
  expect(next.entries.find(change => change.seq === 20)).toMatchObject({ undoable: false, undone_by: 101 });
  expect(next.entries.find(change => change.seq === 21)).toBe(shown.entries.find(change => change.seq === 21));
});

test('an older page keeps loaded undos and is dropped when the list no longer ends where it was read', async () => {
  const undo = { ...log(101)[0]!, undoable: false, undoes: 40 };
  const head = joinNewest(undefined, await readNewest(readLog([undo, ...log(100)])));
  // Read before the undo committed, so it still lists change 40 as undoable.
  const page = await readLog(log(100))(50, 52);
  expect(appendOlder(head, 52, page).entries.find(change => change.seq === 40)).toMatchObject({
    undoable: false,
    undone_by: 101,
  });
  const started = joinNewest(undefined, await readNewest(readLog(log(5000))));
  expect(appendOlder(started, 52, page)).toBe(started);
});
