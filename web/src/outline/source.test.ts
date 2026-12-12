import { describe, expect, test } from 'bun:test';
import type { Block, BlockCapabilities, ChangeEvent, FieldDefinition, SourceFormat, SourceRecord } from '../api/types';
import {
  changeTouchesSources,
  extractedResets,
  formatSourceValue,
  shortSourceTitle,
  sourceFieldName,
  valueLabel,
} from './source';
import { isoLanguageNames } from '../library/languages';
import { inSourceOrder, sourceReadingOrder } from '../library/source-order';
import { OutlineIndex } from '../document/outline-index';
import type { PageDocument } from '../document/contract';

/** A source page of `[id, parent, depth, ordinal?, offset?]` rows in outline order; a row with an ordinal cites the page. */
function sourcePage(...rows: [string, string, number, number?, number?][]) {
  const outline = new OutlineIndex('src');
  outline.replace(rows.map(([id, parentId, depth]) => ({ id, parentId, depth })));
  const blocks = new Map(
    rows.map(([id, , , ordinal, offset]) => [
      id,
      {
        text: id,
        citations: ordinal === undefined ? [] : [{ source_id: 'src', ordinal, start: { offset: offset ?? 0 } }],
      },
    ]),
  );
  return { pageId: 'src', outline, block: (id: string) => blocks.get(id) } as unknown as PageDocument;
}
const noFields = new Map<string, FieldDefinition>();

describe('source reading order', () => {
  test('a mark added later takes its passage and offset, keeping its notes beneath it', () => {
    const doc = sourcePage(
      ['h247', 'src', 0, 246, 0],
      ['h247note', 'h247', 1],
      ['h83', 'src', 0, 82, 40],
      ['h83a', 'src', 0, 82, 5],
      ['h66', 'src', 0, 65, 0],
      ['h66note', 'h66', 1],
    );
    const outline = ['h247', 'h247note', 'h83', 'h83a', 'h66', 'h66note'];
    const order = sourceReadingOrder(doc, outline, noFields);
    expect(order).toEqual(['h66', 'h66note', 'h83a', 'h83', 'h247', 'h247note']);
  });

  test('rows rearranged outside source order return to it group by group', () => {
    const doc = sourcePage(['b', 'src', 0, 5], ['b1', 'b', 1], ['a', 'src', 0, 2], ['a1', 'a', 1]);
    const order = sourceReadingOrder(doc, ['b', 'b1', 'a', 'a1'], noFields);
    expect(order).toEqual(['a', 'a1', 'b', 'b1']);
    // Outline order with a nested row moved first still leaves each group's rows together, in source order.
    expect(inSourceOrder(doc, ['b', 'b1', 'a', 'a1'], order)).toEqual(order);
  });
});

describe('source outline metadata', () => {
  test('recognizes reference and inline field entries without treating prose as metadata', () => {
    const fields = new Map<string, FieldDefinition>([
      ['publisher', { id: 'publisher', name: 'Publisher', kind: 'text', revision: 1, options: [], targets: [] }],
    ]);
    expect(sourceFieldName('[[publisher|Imprint]]', fields)).toBe('Publisher');
    expect(sourceFieldName('Publisher:: Authored press', fields)).toBe('Publisher');
    expect(sourceFieldName('A paragraph about [[publisher]]', fields)).toBeUndefined();
  });

  test('formats source language and identifiers without changing other values', () => {
    expect(formatSourceValue('Language', 'en-US')).toBe('American English');
    expect(formatSourceValue('Language', 'en')).toBe('English');
    expect(formatSourceValue('Language', 'not a tag')).toBe('not a tag');
    expect(formatSourceValue('Identifier', 'isbn:9780385340762')).toBe('ISBN 9780385340762');
    expect(formatSourceValue('Identifier', 'doi:10.1000/example')).toBe('DOI 10.1000/example');
    expect(formatSourceValue('Identifier', 'urn:example')).toBe('urn:example');
    expect(formatSourceValue('Title', 'en')).toBe('en');
  });

  test('names every ISO 639-1 picker language even with incomplete browser ICU data', () => {
    for (const code of Object.keys(isoLanguageNames)) expect(formatSourceValue('language', code)).not.toBe(code);
    expect(formatSourceValue('language', 'cr')).toBe('Cree');
    expect(formatSourceValue('language', 'CR')).toBe('Cree');
    expect(formatSourceValue('language', 'oj')).toBe('Ojibwa');
  });

  test('uses author reference labels and short source titles', () => {
    expect(valueLabel('[[person|Ada Reader]], [[other|Bea Writer]]', () => () => undefined)).toBe(
      'Ada Reader, Bea Writer',
    );
    expect(shortSourceTitle('Evidence: A longer subtitle')).toBe('Evidence');
    expect(shortSourceTitle('a'.repeat(50))).toBe(`${'a'.repeat(40)}…`);
    expect(shortSourceTitle('The Unreasonable Effectiveness of Recurrent Neural Networks')).toBe(
      'The Unreasonable Effectiveness of…',
    );
  });

  test('resets only differing values in matching extracted lists', () => {
    const values = [
      { id: 'one', text: 'Authored' },
      { id: 'two', text: 'Second' },
    ];
    expect(extractedResets(values.slice(0, 1), ['Original'])).toEqual({
      set: [{ id: 'one', text: 'Original' }],
      insert: [],
    });
    expect(extractedResets(values, ['First', 'Second'])).toEqual({ set: [{ id: 'one', text: 'First' }], insert: [] });
  });

  test('shorter extracted lists leave authored extras alone', () => {
    expect(
      extractedResets(
        [
          { id: 'one', text: 'Authored' },
          { id: 'two', text: 'Extra' },
        ],
        ['First'],
      ),
    ).toEqual({ set: [{ id: 'one', text: 'First' }], insert: [] });
  });

  test('longer extracted lists insert missing positions after existing values', () => {
    expect(extractedResets([{ id: 'one', text: 'First' }], ['First', 'Second', 'Third'])).toEqual({
      set: [],
      insert: ['Second', 'Third'],
    });
    expect(extractedResets([], ['First'])).toEqual({ set: [], insert: ['First'] });
  });

  test('empty or unavailable extracted lists leave authored values alone', () => {
    const values = [{ id: 'one', text: 'Authored' }];
    expect(extractedResets(values, [])).toEqual({ set: [], insert: [] });
    expect(extractedResets(values, undefined)).toEqual({ set: [], insert: [] });
    expect(extractedResets([], [])).toEqual({ set: [], insert: [] });
  });

  test('reloads page icons only for changes that can add, drop or reformat a source', () => {
    const formats = new Map<string, SourceFormat>([['book', 'epub']]);
    const block = (id: string, kind: Block['kind']) => ({ id, kind }) as Block;
    const source = (block_id: string, format: SourceFormat) =>
      ({ block_id, source: { format } as SourceRecord }) as BlockCapabilities;
    const change = (value: Partial<ChangeEvent>) =>
      ({ blocks: [], removed: [], restructured_pages: [], ...value }) as unknown as ChangeEvent;
    expect(changeTouchesSources(change({ blocks: [block('line', 'block'), block('book', 'page')] }), formats)).toBe(
      false,
    );
    expect(
      changeTouchesSources(
        change({ capabilities: [source('book', 'epub'), { block_id: 'task' } as BlockCapabilities] }),
        formats,
      ),
    ).toBe(false);
    expect(changeTouchesSources(change({ blocks: [block('new', 'page')] }), formats)).toBe(true);
    expect(changeTouchesSources(change({ removed: ['book'] }), formats)).toBe(true);
    expect(changeTouchesSources(change({ capabilities: [source('book', 'article')] }), formats)).toBe(true);
    expect(
      changeTouchesSources(
        change({ capabilities: [{ block_id: 'book', source: null } as BlockCapabilities] }),
        formats,
      ),
    ).toBe(true);
  });
});
