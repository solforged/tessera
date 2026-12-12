import { afterAll, beforeAll, describe, expect, mock, test } from 'bun:test';
import type * as Solid from 'solid-js';
import type { Query, QueryResult } from '../api/types';
import type { WorkshopClient } from '../document/contract';

// Dynamic imports are intentional here: mock Solid's SSR boundary before loading its consumers.
const browserEntry = 'solid-js/dist/solid.js';
const solid = (await import(browserEntry)) as typeof Solid;
mock.module('solid-js', () => solid);
const { createRoot, createSignal } = await import('solid-js');
const { createTableQueryState } = await import('./createTableQueryState');
const { typeQuery } = await import('./query');

interface Asked {
  query: Query;
  signal: AbortSignal;
  resolve(result: QueryResult): void;
  reject(reason: unknown): void;
}

const tasks = { ...typeQuery(null), source: 'tasks' as const };
const questions = { ...typeQuery(null), source: 'questions' as const };
const answer = (total: number): QueryResult => ({ fields: [], columns: [], rows: [], total });
/** Runs every continuation waiting on a settled promise. No clock runs, so a keystroke's pause can never elapse. */
async function settle() {
  for (let turn = 0; turn < 50; turn++) await Promise.resolve();
}

/** A table whose service holds each query until the test answers it. */
function open(initial: Query) {
  const asked: Asked[] = [];
  const messages: string[] = [];
  const [sequence, setSequence] = createSignal(0);
  const [, setError] = createSignal('');
  const workshop = {
    api: {
      fields: async () => ({ page_id: 'fields', fields: [] }),
      noteIndex: async () => ({ kinds: [], notes: 0, fields: 0, spreads: [] }),
      type: async () => {
        throw new Error('These tables ask for no tag.');
      },
      query: (query: Query, signal?: AbortSignal) =>
        new Promise<QueryResult>((resolve, reject) => {
          asked.push({ query, signal: signal!, resolve, reject });
        }),
    },
    changeSequence: sequence,
    lookup: () => () => undefined,
  } as unknown as WorkshopClient;
  let dispose!: () => void;
  const state = createRoot(done => {
    dispose = done;
    return createTableQueryState({
      workshop,
      initialQuery: initial,
      targetQuery: initial,
      targetViewId: () => null,
      saved: () => undefined,
      viewScroll: () => ({ scroll: 0 }),
      scroll: () => undefined,
      scrollHost: () => undefined,
      showResult: apply => apply(),
      setError,
      message: reason => {
        messages.push(String(reason));
      },
      onUpdateQuery: () => {},
      onReportView: () => {},
      onMeasureEdge: () => {},
    });
  });
  return { state, asked, messages, dispose, commit: () => setSequence(value => value + 1) };
}

/** Opens the table and answers its first query. */
async function land(initial: Query, total: number) {
  const table = open(initial);
  await settle();
  const rows = answer(total);
  table.asked[0]!.resolve(rows);
  await settle();
  return { ...table, rows };
}

describe('table query lifecycle', () => {
  // The first rows restore their scroll position on the next frame; this suite has no frames, and leaves none behind.
  let frame: PropertyDescriptor | undefined;
  beforeAll(() => {
    frame = Object.getOwnPropertyDescriptor(globalThis, 'requestAnimationFrame');
    Object.defineProperty(globalThis, 'requestAnimationFrame', { configurable: true, writable: true, value: () => 0 });
  });
  afterAll(() => {
    if (frame) Object.defineProperty(globalThis, 'requestAnimationFrame', frame);
    else Reflect.deleteProperty(globalThis, 'requestAnimationFrame');
  });

  test('a new source asks at once and leaves no rows from the old one under its headings', async () => {
    const { state, asked, rows, dispose } = await land(tasks, 16);
    try {
      expect(state.result()).toBe(rows);
      expect(state.loading()).toBe(false);
      state.setQuery(questions);
      expect(state.result()).toBeUndefined();
      expect(state.loading()).toBe(true);
      await settle();
      expect(asked).toHaveLength(2);
      expect(asked[1]!.query.source).toBe('questions');
      const none = answer(0);
      asked[1]!.resolve(none);
      await settle();
      expect(state.result()).toBe(none);
      expect(state.loading()).toBe(false);
    } finally {
      dispose();
    }
  });

  test('an answer for the old source that lands late is never shown', async () => {
    const { state, asked, dispose } = open(tasks);
    try {
      await settle();
      state.setQuery(questions);
      await settle();
      expect(asked).toHaveLength(2);
      expect(asked[0]!.signal.aborted).toBe(true);
      asked[0]!.resolve(answer(16));
      await settle();
      expect(state.result()).toBeUndefined();
      const none = answer(0);
      asked[1]!.resolve(none);
      await settle();
      expect(state.result()).toBe(none);
    } finally {
      dispose();
    }
  });

  test('a failed answer for a new source leaves no rows from the old one', async () => {
    const { state, asked, messages, dispose } = await land(tasks, 16);
    try {
      state.setQuery(questions);
      await settle();
      asked[1]!.reject(new Error('The workshop service ran into a problem.'));
      await settle();
      expect(state.result()).toBeUndefined();
      expect(state.loading()).toBe(false);
      expect(messages).toHaveLength(1);
    } finally {
      dispose();
    }
  });

  test('narrowing the same source keeps the latest rows on screen until the new answer lands', async () => {
    const { state, asked, rows, dispose } = await land(tasks, 16);
    try {
      state.setQuery({ ...tasks, filters: [{ field: '@status', op: 'is', value: 'open' }] });
      expect(state.result()).toBe(rows);
      expect(state.loading()).toBe(true);
      await settle();
      expect(asked).toHaveLength(2);
      const narrowed = answer(3);
      asked[1]!.resolve(narrowed);
      await settle();
      expect(state.result()).toBe(narrowed);
    } finally {
      dispose();
    }
  });

  test('presentation alone neither asks again nor shows loading', async () => {
    const { state, asked, dispose } = await land(
      { ...tasks, columns: [{ key: '@title', width: 240 }, { key: '@status' }] },
      16,
    );
    try {
      state.setQuery({
        ...state.query(),
        columns: [{ key: '@status', width: 120 }, { key: '@title' }],
        group: undefined,
        purpose: 'Triage.',
      });
      await settle();
      expect(asked).toHaveLength(1);
      expect(state.loading()).toBe(false);
    } finally {
      dispose();
    }
  });

  test('typing waits for its pause and Enter on the same words ends it', async () => {
    const { state, asked, rows, dispose } = await land(tasks, 16);
    try {
      state.setQuery({ ...tasks, text: 'dr' }, true);
      await settle();
      expect(asked).toHaveLength(1);
      expect(state.result()).toBe(rows);
      state.setQuery({ ...tasks, text: 'dr' });
      await settle();
      expect(asked).toHaveLength(2);
      expect(asked[1]!.query.text).toBe('dr');
    } finally {
      dispose();
    }
  });

  test('a refresh after a write joins the fetch its commit already started', async () => {
    const { state, asked, commit, dispose } = await land(tasks, 16);
    try {
      commit();
      const refreshed = state.refreshCells();
      await settle();
      expect(asked).toHaveLength(2);
      const fresh = answer(17);
      asked[1]!.resolve(fresh);
      await refreshed;
      expect(state.result()).toBe(fresh);
    } finally {
      dispose();
    }
  });

  test('a refresh overtaken by a new source paints nothing and still returns', async () => {
    const { state, asked, commit, dispose } = await land(tasks, 16);
    try {
      commit();
      const refreshed = state.refreshCells();
      await settle();
      expect(asked).toHaveLength(2);
      state.setQuery(questions);
      await settle();
      expect(asked).toHaveLength(3);
      expect(asked[1]!.signal.aborted).toBe(true);
      asked[1]!.resolve(answer(17));
      await refreshed;
      expect(state.result()).toBeUndefined();
      const none = answer(0);
      asked[2]!.resolve(none);
      await settle();
      expect(state.result()).toBe(none);
    } finally {
      dispose();
    }
  });
});
