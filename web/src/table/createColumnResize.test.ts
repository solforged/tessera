import { describe, expect, mock, test } from 'bun:test';
import type * as Solid from 'solid-js';
import type { Query, QueryResult } from '../api/types';

// Dynamic imports are intentional here: mock Solid's SSR boundary before loading its consumers.
const browserEntry = 'solid-js/dist/solid.js';
const solid = (await import(browserEntry)) as typeof Solid;
mock.module('solid-js', () => solid);
const { createRoot, createSignal } = await import('solid-js');
const { createColumnResize } = await import('./createColumnResize');
const { typeQuery } = await import('./query');

const read = (columns: string[]): QueryResult => ({ fields: [], columns, rows: [], total: 0 });

function sizing(first: { query?: Query; result?: QueryResult }) {
  return createRoot(dispose => {
    const [result, setResult] = createSignal(first.result);
    const sizes = createColumnResize({
      initialTitleWidth: undefined,
      initialHiddenFields: undefined,
      query: () => first.query ?? typeQuery(null),
      result,
      initialColumns: () => undefined,
      fieldById: () => undefined,
      sourceField: () => undefined,
      scroll: () => undefined,
      grid: () => undefined,
      onReportView: () => {},
      onUpdateQuery: () => {},
    });
    return { sizes, setResult, dispose };
  });
}

describe('a table whose only column is Title', () => {
  test('keeps its compact width until the columns are read, then fills the measure until another column joins', () => {
    const { sizes, setResult, dispose } = sizing({});
    expect(sizes.titleOnly()).toBe(false);
    setResult(read([]));
    expect(sizes.titleOnly()).toBe(true);
    setResult(read(['area']));
    expect(sizes.titleOnly()).toBe(false);
    sizes.setHiddenFields(['area']);
    expect(sizes.titleOnly()).toBe(true);
    dispose();
  });

  test('fills the measure from a recipe that lists only Title, however wide it was sized', () => {
    const recipe = (columns: { key: string; width?: number }[]): Query => ({ ...typeQuery(null), columns });
    const alone = sizing({ query: recipe([{ key: '@title', width: 340 }]) });
    expect(alone.sizes.titleOnly()).toBe(true);
    alone.dispose();
    const shared = sizing({ query: recipe([{ key: '@title' }, { key: 'area', width: 120 }]) });
    expect(shared.sizes.titleOnly()).toBe(false);
    shared.dispose();
  });
});
