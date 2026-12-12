import { describe, expect, test } from 'bun:test';
import { OutlineIndex } from './outline-index';
import type { OutlineRow } from './outline-index';

const rows = (...entries: [id: string, parentId: string, depth: number][]): OutlineRow[] =>
  entries.map(([id, parentId, depth]) => ({ id, parentId, depth }));
const order = (index: OutlineIndex) => Array.from({ length: index.size() }, (_, at) => index.idAt(at));
// page: A (A1, A2), B, C
const page = () => {
  const index = new OutlineIndex('page');
  index.replace(rows(['A', 'page', 0], ['A1', 'A', 1], ['A2', 'A', 1], ['B', 'page', 0], ['C', 'page', 0]));
  return index;
};

describe('children follow outline order after an insertion', () => {
  test('a row inserted between siblings takes its place among them', () => {
    const index = page();
    index.splice(index.indexOf('B'), 0, rows(['X', 'page', 0]));
    expect(index.children('page')).toEqual(['A', 'X', 'B', 'C']);
    expect(order(index)).toEqual(['A', 'A1', 'A2', 'X', 'B', 'C']);
  });
  test('a run of new siblings keeps its order and its nested rows', () => {
    const index = page();
    index.splice(index.indexOf('B'), 0, rows(['X', 'page', 0], ['X1', 'X', 1], ['Y', 'page', 0]));
    expect(index.children('page')).toEqual(['A', 'X', 'Y', 'B', 'C']);
    expect(index.children('X')).toEqual(['X1']);
    expect(index.indexOf('Y')).toBe(index.indexOf('X1') + 1);
  });
  test('rows at the start, the end and inside a nested parent', () => {
    const index = page();
    index.splice(0, 0, rows(['F', 'page', 0]));
    index.splice(index.size(), 0, rows(['Z', 'page', 0]));
    index.splice(index.indexOf('A2'), 0, rows(['A15', 'A', 1]));
    expect(index.children('page')).toEqual(['F', 'A', 'B', 'C', 'Z']);
    expect(index.children('A')).toEqual(['A1', 'A15', 'A2']);
  });
  test('a moved row leaves its old parent and lands after the named sibling', () => {
    const index = page();
    index.move('C', 'A', 'A1');
    expect(index.children('A')).toEqual(['A1', 'C', 'A2']);
    expect(index.children('page')).toEqual(['A', 'B']);
    expect(order(index)).toEqual(['A', 'A1', 'C', 'A2', 'B']);
    expect([index.parentOf('C'), index.depth('C')]).toEqual(['A', 1]);
  });
  test('a moved subtree arrives whole', () => {
    const index = page();
    index.move('A', 'page', 'B');
    expect(index.children('page')).toEqual(['B', 'A', 'C']);
    expect(index.children('A')).toEqual(['A1', 'A2']);
    expect(order(index)).toEqual(['B', 'A', 'A1', 'A2', 'C']);
  });
});

describe('replacing the rows', () => {
  test('identical rows change nothing', () => {
    const index = page();
    const before = index.version();
    index.replace(rows(['A', 'page', 0], ['A1', 'A', 1], ['A2', 'A', 1], ['B', 'page', 0], ['C', 'page', 0]));
    expect(index.version()).toBe(before);
  });
  test('a different depth or order is a change', () => {
    const index = page();
    const before = index.version();
    index.replace(rows(['A', 'page', 0], ['A1', 'A', 1], ['A2', 'A', 2], ['B', 'page', 0], ['C', 'page', 0]));
    expect(index.version()).toBe(before + 1);
    index.replace(rows(['C', 'page', 0], ['B', 'page', 0]));
    expect(order(index)).toEqual(['C', 'B']);
    expect(index.children('page')).toEqual(['C', 'B']);
  });
});
