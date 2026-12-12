import { describe, expect, test } from 'bun:test';
import type { FieldDefinition } from '../api/types';
import { CapabilityRows } from '../document/capability-rows';
import type { CapabilityKind, PageDocument } from '../document/contract';
import { OutlineIndex } from '../document/outline-index';
import { definedFieldEntries, fieldBedRows } from './roles';

const definition = (id: string, role: string) => ({ id, name: id, role }) as unknown as FieldDefinition;
const known = new Map([
  ['gist', definition('gist', 'standfirst')],
  ['year', definition('year', 'attribute')],
  ['notes', definition('notes', 'prose')],
]);

/** A page of `[id, parent, depth, text]` rows in outline order. */
function page(...entries: [id: string, parentId: string, depth: number, text: string][]) {
  const outline = new OutlineIndex('page');
  outline.replace(entries.map(([id, parentId, depth]) => ({ id, parentId, depth })));
  const texts = new Map(entries.map(([id, , , text]) => [id, text]));
  // The document lists entry-shaped rows as each is written; the real index does it here.
  const capabilities = new CapabilityRows('page');
  for (const [id, , , text] of entries)
    capabilities.sync(id, { text, question: null, quote: null, task: null, project: null, manual_types: [] });
  return {
    outline,
    block: (id: string) => ({ text: texts.get(id) ?? '' }),
    capabilityIds: (kind: CapabilityKind) => capabilities.ids(kind),
  } as unknown as PageDocument;
}

describe('defined field entries', () => {
  test('only a row that is wholly a reference to a defined field is an entry', () => {
    const doc = page(
      ['a', 'page', 0, '[[gist]]'],
      ['a1', 'a', 1, 'A line'],
      ['b', 'page', 0, '  [[year|Year]]  '],
      ['c', 'page', 0, '[[unknown]]'],
      ['d', 'page', 0, 'see [[gist]]'],
      ['e', 'page', 0, ''],
    );
    expect([...definedFieldEntries(doc, known).keys()]).toEqual(['a', 'b']);
  });
});

describe('field bed order', () => {
  test('standfirst, compact bed and prose come before ordinary children, each with its subtree', () => {
    const doc = page(
      ['p', 'page', 0, 'plain'],
      ['p1', 'p', 1, 'nested'],
      ['n', 'page', 0, '[[notes]]'],
      ['g', 'page', 0, '[[gist]]'],
      ['y', 'page', 0, '[[year]]'],
      ['q', 'page', 0, 'tail'],
    );
    const entries = definedFieldEntries(doc, known);
    const visible = ['p', 'p1', 'n', 'g', 'y', 'q'];
    for (const preorder of [true, false])
      expect(fieldBedRows(doc, visible, entries, 'page', preorder)).toEqual(['g', 'y', 'n', 'p', 'p1', 'q']);
  });
  test('a page that already leads with its entries in bed order keeps its rows as they are', () => {
    const doc = page(
      ['g', 'page', 0, '[[gist]]'],
      ['y', 'page', 0, '[[year]]'],
      ['p', 'page', 0, 'plain'],
      ['p1', 'p', 1, 'nested'],
    );
    const entries = definedFieldEntries(doc, known);
    const visible = ['g', 'y', 'p', 'p1'];
    for (const preorder of [true, false])
      expect(fieldBedRows(doc, visible, entries, 'page', preorder)).toEqual(visible);
    expect(fieldBedRows(doc, ['p', 'p1'], entries, 'page', true)).toEqual(['p', 'p1']);
  });
  test('rows grouped outside outline order return to it', () => {
    const doc = page(['a', 'page', 0, 'one'], ['b', 'page', 0, 'two'], ['g', 'page', 0, '[[gist]]']);
    expect(fieldBedRows(doc, ['b', 'a', 'g'], definedFieldEntries(doc, known), 'page')).toEqual(['g', 'a', 'b']);
  });
  test('an entry that left the list leaves its values where its bed puts them', () => {
    const doc = page(['p', 'page', 0, 'plain'], ['g', 'page', 0, '[[gist]]'], ['v', 'g', 1, 'value']);
    expect(fieldBedRows(doc, ['p', 'v'], definedFieldEntries(doc, known), 'page', true)).toEqual(['v', 'p']);
  });
  test('a zoomed note orders its own children and starts with itself', () => {
    const doc = page(['a', 'page', 0, 'zoom'], ['x', 'a', 1, 'plain'], ['g', 'a', 1, '[[gist]]']);
    expect(fieldBedRows(doc, ['a', 'x', 'g'], definedFieldEntries(doc, known), 'a', true)).toEqual(['a', 'g', 'x']);
  });
});
