import { describe, expect, test } from 'bun:test';
import type { Block, BlockInPage } from '../api/types';
import {
  createSharedReads,
  findMatchSegments,
  openingPage,
  paletteRows,
  previewKey,
  previewRows,
  type PreviewEntry,
} from './palette-rows';

function page(id: string, text: string): Block {
  return {
    id,
    text,
    kind: 'page',
    parent_id: null,
    page_id: id,
    heading: null,
    archived: false,
    revision: 1,
    created_at: 0,
    updated_at: 0,
  };
}
function hit(id: string, text: string, page: Block): BlockInPage {
  return { block: { ...page, id, text, kind: 'block', parent_id: page.id }, page };
}
const research = page('research', 'Research');
const links = page('links', 'Links');
const title = page('title', 'nanoGPT');

describe('palette ranking', () => {
  test('page titles precede prose and URL-only blocks', () => {
    const prose = hit('prose', 'Training nanoGPT in prose', research);
    const url = hit('url', 'https://example.test/nanoGPT', links);
    expect(paletteRows([url, prose, { block: title, page: title }], 'nanoGPT')).toEqual([
      { kind: 'hit', hit: { block: title, page: title } },
      { kind: 'hit', hit: prose },
      { kind: 'hit', hit: url },
    ]);
  });

  test('groups interleaved pages with two hits and an exact more count', () => {
    const one = hit('one', 'nanoGPT one', research);
    const two = hit('two', 'nanoGPT two', research);
    const three = hit('three', 'nanoGPT three', research);
    const four = hit('four', 'nanoGPT four', research);
    const other = hit('other', 'nanoGPT other', links);
    expect(paletteRows([one, other, two, three, four], 'nanoGPT')).toEqual([
      { kind: 'hit', hit: one },
      { kind: 'hit', hit: two },
      { kind: 'more', page: research, count: 2 },
      { kind: 'hit', hit: other },
    ]);
  });

  test('prose occurrences outrank HTTP and HTTPS runs case insensitively', () => {
    const https = hit('https', 'Source: HTTPS://example.test/NANOGPT', research);
    const http = hit('http', 'http://example.test/nanogpt', research);
    const prose = hit('prose', 'nanoGPT discussion https://example.test/nanogpt', research);
    const label = hit('label', '[nanoGPT](https://example.test/nanogpt)', research);
    const input = [https, http, prose, label];
    expect(paletteRows(input, '  NaNoGPT  ')).toEqual([
      { kind: 'hit', hit: prose },
      { kind: 'hit', hit: label },
      { kind: 'more', page: research, count: 2 },
    ]);
    expect(input).toEqual([https, http, prose, label]);
  });

  test('more scope shows all matching blocks on that page without another cap', () => {
    const rows = [
      hit('url', 'https://example.test/nanoGPT', research),
      hit('one', 'nanoGPT one', research),
      hit('other', 'nanoGPT other', links),
      hit('two', 'nanoGPT two', research),
    ];
    expect(paletteRows([{ block: research, page: research }, ...rows], 'nanoGPT', research.id)).toEqual([
      { kind: 'hit', hit: rows[1]! },
      { kind: 'hit', hit: rows[3]! },
      { kind: 'hit', hit: rows[0]! },
    ]);
  });

  test('empty queries preserve root order and two hits do not add a more row', () => {
    expect(
      paletteRows(
        [
          { block: research, page: research },
          { block: links, page: links },
        ],
        '',
      ),
    ).toEqual([
      { kind: 'hit', hit: { block: research, page: research } },
      { kind: 'hit', hit: { block: links, page: links } },
    ]);
    const rows = [hit('one', 'nanoGPT', research), hit('two', 'nanoGPT', research)];
    expect(paletteRows(rows, 'nanoGPT')).toEqual(rows.map(hit => ({ kind: 'hit', hit })));
    expect(paletteRows([], 'nanoGPT')).toEqual([]);
  });

  test('definition pages follow content, including prose, without changing order within either group', () => {
    const definition = page('book-type', 'Book');
    const otherDefinition = page('concept-type', 'Concept');
    const prose = hit('prose', 'A note about books', research);
    const definitions = new Set([definition.id, otherDefinition.id]);
    expect(
      paletteRows(
        [
          { block: definition, page: definition },
          { block: research, page: research },
          { block: otherDefinition, page: otherDefinition },
          { block: links, page: links },
          prose,
        ],
        '',
        undefined,
        definitions,
      ),
    ).toEqual([
      { kind: 'hit', hit: { block: research, page: research } },
      { kind: 'hit', hit: { block: links, page: links } },
      { kind: 'hit', hit: prose },
      { kind: 'hit', hit: { block: definition, page: definition } },
      { kind: 'hit', hit: { block: otherDefinition, page: otherDefinition } },
    ]);
  });
});

describe('find match text', () => {
  test('marks every term case-insensitively and preserves surrounding prose', () => {
    const text = 'The RITZ hotel, Ritz’s hotel.';
    const segments = findMatchSegments(text, 'ritz hotel');
    expect(segments.map(segment => segment.text).join('')).toBe(text);
    expect(segments.filter(segment => segment.match).map(segment => segment.text)).toEqual([
      'RITZ',
      'hotel',
      'Ritz',
      'hotel',
    ]);
  });
  test('keeps literal punctuation safe and matches Unicode terms', () => {
    expect(
      findMatchSegments('École (Ritz)', 'école (ritz)')
        .filter(segment => segment.match)
        .map(segment => segment.text),
    ).toEqual(['École', 'Ritz']);
    expect(findMatchSegments('A [note] stays.', '')).toEqual([{ text: 'A [note] stays.', match: false }]);
    expect(findMatchSegments('A line', '[]()')).toEqual([{ text: 'A line', match: false }]);
  });
});

describe('block preview rows', () => {
  const rows = (depths: number[]) => depths.map((depth, index) => ({ block: { id: `b${index}` }, depth }));

  test('a hit deep in a huge note keeps its ancestors and neighbors, in note order, and marks what is left out', () => {
    // Ten top-level rows, a section holding 9,000 children, then 500 more top-level rows; the hit is the 4,990th child.
    const note = rows([...Array(10).fill(0), 0, ...Array(9000).fill(1), ...Array(500).fill(0)]);
    const result = previewRows(note, 'b5000')!;
    const shown = result.rows.filter(row => row.role !== 'gap');
    const order = shown.map(row => Number(row.id.slice(1)));
    expect(result.rows.length).toBeLessThan(60);
    expect(result.rows.filter(row => row.role === 'focus')).toEqual([{ id: 'b5000', depth: 1, role: 'focus' }]);
    expect(shown.filter(row => row.role === 'context').map(row => row.id)).toEqual(['b10']);
    expect(order).toEqual([...order].sort((a, b) => a - b));
    expect(order).toContain(4999);
    expect(order).toContain(5001);
    expect(order).not.toContain(11);
    expect(order).not.toContain(9500);
    // Above the section, between it and the neighbors, and below them.
    expect(result.rows.filter(row => row.role === 'gap')).toHaveLength(3);
    expect(result.rows[0]!.role).toBe('gap');
    expect(result.rows.at(-1)!.role).toBe('gap');
    expect([...result.blocks.keys()].sort()).toEqual(shown.map(row => row.id).sort());
  });

  test('a note that fits the window shows whole, with ancestors dimmed and nothing marked as left out', () => {
    expect(previewRows(rows([0, 1, 2, 1, 0, 1]), 'b3')!.rows).toEqual([
      { id: 'b0', depth: 0, role: 'context' },
      { id: 'b1', depth: 1, role: 'body' },
      { id: 'b2', depth: 2, role: 'body' },
      { id: 'b3', depth: 1, role: 'focus' },
      { id: 'b4', depth: 0, role: 'body' },
      { id: 'b5', depth: 1, role: 'body' },
    ]);
  });

  test('a hit at either end of a note is not padded with a gap on that side', () => {
    const note = rows(Array(5000).fill(0));
    const first = previewRows(note, 'b3')!.rows;
    expect(first[0]).toEqual({ id: 'b0', depth: 0, role: 'body' });
    expect(first.at(-1)!.role).toBe('gap');
    const last = previewRows(note, 'b4999')!.rows;
    expect(last[0]!.role).toBe('gap');
    expect(last.at(-1)).toEqual({ id: 'b4999', depth: 0, role: 'focus' });
  });

  test('absurdly deep nesting keeps the nearest ancestors and stays bounded', () => {
    const result = previewRows(rows(Array.from({ length: 400 }, (_, depth) => depth)), 'b399')!;
    const context = result.rows.filter(row => row.role === 'context').map(row => row.id);
    expect(result.rows.length).toBeLessThan(40);
    expect(result.rows[0]!.role).toBe('gap');
    expect(context.at(-1)).toBe('b398');
    expect(context).not.toContain('b0');
  });

  test('a block the note no longer holds has no rows to show', () => {
    expect(previewRows(rows([0, 1]), 'elsewhere')).toBeUndefined();
  });
});

describe('preview identity', () => {
  test('a rebuilt entry for the same result is the same preview', () => {
    const hit = (): PreviewEntry => ({ kind: 'hit', hit: { block: { id: 'block' }, page: { id: 'note' } } });
    expect(previewKey(hit())).toBe(previewKey(hit()));
    expect(previewKey(hit())).toBeDefined();
  });

  test('another block, note, passage or highlight is another preview, and a note is one whichever row names it', () => {
    const entries: PreviewEntry[] = [
      { kind: 'hit', hit: { block: { id: 'one' }, page: { id: 'note' } } },
      { kind: 'hit', hit: { block: { id: 'two' }, page: { id: 'note' } } },
      { kind: 'hit', hit: { block: { id: 'other' }, page: { id: 'other-note' } } },
      { kind: 'passage', hit: { snapshot_id: 'snapshot', passage: { id: 'one' } } },
      { kind: 'passage', hit: { snapshot_id: 'snapshot', passage: { id: 'two' } } },
      { kind: 'highlight', row: { citation: { id: 'one' } } },
      { kind: 'highlight', row: { citation: { id: 'two' } } },
    ];
    expect(new Set(entries.map(previewKey)).size).toBe(entries.length);
    expect(previewKey({ kind: 'hit', hit: { block: { id: 'note' }, page: { id: 'note' } } })).toBe(
      previewKey({ kind: 'more', page: { id: 'note' } }),
    );
  });

  test('commands, create rows and no selection have nothing to preview', () => {
    expect(previewKey({ kind: 'command' })).toBeUndefined();
    expect(previewKey({ kind: 'create' })).toBeUndefined();
    expect(previewKey(undefined)).toBeUndefined();
  });

  test('a note opened by its first rows leaves out its title row and counts depth from its children', () => {
    const root = page('note', 'Title');
    const row = (id: string, depth: number) => ({
      block: { ...root, id, kind: 'block' as const, parent_id: 'note', text: id },
      depth,
      manual_types: [],
    });
    const opening = openingPage({
      rows: [{ block: root, depth: 0, manual_types: [] }, row('a', 1), row('b', 2), row('c', 1)],
    });
    expect(opening.root).toBe(root);
    expect(opening.rows.map(({ block, depth }) => [block.id, depth])).toEqual([
      ['a', 0],
      ['b', 1],
      ['c', 0],
    ]);
  });
});

describe('shared page reads', () => {
  const deferred = <T>() => {
    let resolve!: (value: T) => void;
    const promise = new Promise<T>(done => {
      resolve = done;
    });
    return { promise, resolve };
  };

  test('callers of one key at one revision share a single read', async () => {
    const gate = deferred<string>();
    let started = 0;
    const start = () => {
      started++;
      return gate.promise;
    };
    const read = createSharedReads<string>(() => 1);
    const first = read('page:a', start);
    const second = read('page:a', start);
    gate.resolve('body');
    expect(await Promise.all([first, second])).toEqual(['body', 'body']);
    expect(started).toBe(1);
  });

  test('a settled read is served until the revision moves on, then read again', async () => {
    let revision = 1;
    let started = 0;
    const start = async () => `read ${++started}`;
    const read = createSharedReads<string>(() => revision);
    expect(await read('page:a', start)).toBe('read 1');
    expect(await read('page:a', start)).toBe('read 1');
    revision = 2;
    expect(await read('page:a', start)).toBe('read 2');
    expect(started).toBe(2);
  });

  test('another note, or the same note read another way, is its own read', async () => {
    const read = createSharedReads<string>(() => 1);
    expect(
      await Promise.all([
        read('page:a', async () => 'whole a'),
        read('opening:a', async () => 'opening a'),
        read('page:b', async () => 'whole b'),
      ]),
    ).toEqual(['whole a', 'opening a', 'whole b']);
  });

  test('a read begun at an older revision is never served to, or kept over, a newer one', async () => {
    let revision = 1;
    const older = deferred<string>();
    const newer = deferred<string>();
    const read = createSharedReads<string>(() => revision);
    const first = read('page:a', () => older.promise);
    revision = 2;
    const second = read('page:a', () => newer.promise);
    newer.resolve('new');
    expect(await second).toBe('new');
    older.resolve('old');
    expect(await first).toBe('old');
    let started = 0;
    const again = await read('page:a', async () => {
      started++;
      return 'again';
    });
    expect(again).toBe('new');
    expect(started).toBe(0);
  });

  test('a caller that gives up leaves the read to the others', async () => {
    const gate = deferred<string>();
    let shared!: AbortSignal;
    const start = (signal: AbortSignal) => {
      shared = signal;
      return gate.promise;
    };
    const read = createSharedReads<string>(() => 1);
    const leaving = new AbortController();
    const first = read('page:a', start, leaving.signal);
    const second = read('page:a', start, new AbortController().signal);
    leaving.abort();
    expect(
      await first.then(
        () => 'read',
        reason => reason.name,
      ),
    ).toBe('AbortError');
    expect(shared.aborted).toBe(false);
    gate.resolve('body');
    expect(await second).toBe('body');
  });

  test('a caller that replaces the last one to leave in the same turn keeps the read', async () => {
    const gate = deferred<string>();
    let started = 0;
    let shared!: AbortSignal;
    const start = (signal: AbortSignal) => {
      started++;
      shared = signal;
      return gate.promise;
    };
    const read = createSharedReads<string>(() => 1);
    const leaving = new AbortController();
    const first = read('page:a', start, leaving.signal);
    // A selection moving to another result of the same note: the old preview's cleanup, then the new one's read.
    leaving.abort();
    const second = read('page:a', start, new AbortController().signal);
    await first.catch(() => {});
    expect(shared.aborted).toBe(false);
    gate.resolve('body');
    expect(await second).toBe('body');
    expect(started).toBe(1);
  });

  test('a read nobody waits for stops, and the next caller starts it afresh', async () => {
    let shared!: AbortSignal;
    const read = createSharedReads<string>(() => 1);
    const only = new AbortController();
    const abandoned = read(
      'page:a',
      signal => {
        shared = signal;
        return deferred<string>().promise;
      },
      only.signal,
    );
    only.abort();
    await abandoned.catch(() => {});
    expect(shared.aborted).toBe(true);
    expect(await read('page:a', async () => 'fresh')).toBe('fresh');
  });

  test('a failed read is not kept for the next caller', async () => {
    let attempts = 0;
    const start = async () => {
      if (++attempts === 1) throw new Error('offline');
      return 'body';
    };
    const read = createSharedReads<string>(() => 1);
    expect(
      await read('page:a', start).then(
        () => 'read',
        reason => reason.message,
      ),
    ).toBe('offline');
    expect(await read('page:a', start)).toBe('body');
  });
});
