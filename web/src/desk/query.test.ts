import { expect, test } from 'bun:test';
import type { Block, PageView, QueryRow } from '../api/types';
import type { WorkshopClient } from '../document/contract';
import { attributeDefinitions } from '../table/attributes';
import { copyQuery, queriesEqual, queryFieldIds, remapQueryField, removeQueryField } from '../table/query';
import {
  columnQuery,
  deskConditionLabel,
  deskQuery,
  initialSelection,
  linkedQuery,
  positionLocators,
  restoredSelection,
  updateColumn,
} from './query';

test('desk edits and linking preserve the other columns and copy nested recipes', () => {
  const query = deskQuery('question');
  const next = updateColumn(query, 1, {
    ...columnQuery(query, 1),
    text: 'Aristotle',
    filters: [...columnQuery(query, 1).filters, { field: 'gist', op: 'set', value: null }],
  });
  expect(next.filters).toEqual(query.filters);
  expect(next.desk!.sources).toEqual(query.desk!.sources);
  expect(initialSelection(next).question).toBe('question');
  const moved = linkedQuery(next.desk!.positions, '@question', 'branch');
  expect(moved.filters).toEqual([
    { field: '@question', op: 'is', value: 'branch' },
    { field: 'gist', op: 'set', value: null },
  ]);
  const copied = copyQuery(next);
  expect(queriesEqual(copied, next)).toBe(true);
  copied.desk!.positions.filters[0]!.value = 'other';
  expect(next.desk!.positions.filters[0]!.value).toBe('question');
  expect(queriesEqual(copied, next)).toBe(false);
  expect(queriesEqual(next, { ...next, layout: 'table' })).toBe(false);
  expect(queryFieldIds(next)).toEqual(['gist']);
  expect(remapQueryField(next, 'gist', 'summary').desk!.positions.filters[1]!.field).toBe('summary');
  expect(removeQueryField(next, 'gist').desk!.positions.filters).toEqual(query.desk!.positions.filters);
});

test('a desk opened on one question lists it in any state, unlike the generic desk', () => {
  const states = ['active', 'recurrent', 'parked', 'answered'];
  const targeted = deskQuery('question');
  const listed = [deskQuery(), targeted].map(query =>
    states.filter(state => !query.filters.some(f => f.field === '@state' && f.op === 'is_not' && f.value === state)),
  );
  expect(listed).toEqual([['active', 'recurrent'], states]);
  // Whatever its state, the question is the selection and its perspectives are what the next column loads.
  expect(initialSelection(targeted)).toEqual({ question: 'question', position: null, source: null, column: 0 });
  expect(columnQuery(targeted, 1).filters).toEqual([{ field: '@question', op: 'is', value: 'question' }]);
  expect(initialSelection(deskQuery()).question).toBeNull();
});

test('editing one desk query never changes the defaults later desks start from', () => {
  const generic = deskQuery();
  generic.filters.pop();
  generic.filters[0]!.value = 'active';
  const targeted = deskQuery('question');
  targeted.filters.push({ field: '@state', op: 'is_not', value: 'parked' });
  targeted.desk!.positions.filters[0]!.value = 'other';
  expect(deskQuery().filters).toEqual([
    { field: '@state', op: 'is_not', value: 'parked' },
    { field: '@state', op: 'is_not', value: 'answered' },
  ]);
  expect(deskQuery().desk!.positions.filters).toEqual([]);
  expect(deskQuery('another').filters).toEqual([]);
  expect(deskQuery('another').desk!.positions.filters).toEqual([{ field: '@question', op: 'is', value: 'another' }]);
});

test('replaying desk links follows the saved holder and returns to a reachable step', () => {
  const desk = deskQuery('question');
  const holder = (id: string) => updateColumn(desk, 2, linkedQuery(columnQuery(desk, 2), '@cited_in', id));
  const seneca = holder('Seneca');
  const aurelius = holder('Aurelius');
  const selected = { ...initialSelection(aurelius), source: 'Meditations', column: 2 as const };
  const undo = restoredSelection(aurelius, seneca, selected);
  expect(undo).toEqual({ question: 'question', position: 'Seneca', source: null, column: 2 });
  expect(initialSelection(seneca, undo)).toEqual(undo);
  expect(restoredSelection(seneca, aurelius, undo).position).toBe('Aurelius');
  const branch = deskQuery('branch');
  const back = restoredSelection(seneca, branch, undo);
  expect(back).toEqual({ question: 'branch', position: null, source: null, column: 1 });
  expect(restoredSelection(branch, deskQuery(), back).column).toBe(0);
});

test('replaying unrelated edits keeps a deliberately independent Question condition and parent selection', () => {
  const selected = initialSelection(deskQuery('parent'));
  const manual = deskQuery('branch');
  const next = updateColumn(manual, 2, { ...columnQuery(manual, 2), text: 'Read' });
  expect(restoredSelection(manual, next, selected)).toEqual(selected);
  expect(initialSelection(next, selected).question).toBe('parent');
  expect(columnQuery(next, 1).filters).toEqual([{ field: '@question', op: 'is', value: 'branch' }]);
});

test('restored cited-in labels resolve reference titles before and after position rows load', () => {
  const positionId = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
  const holderId = '01ARZ3NDEKTSV4RRFFQ69G5FAW';
  const position = { id: positionId, text: `[[${holderId}]]` } as Block;
  const holder = { id: holderId, text: 'Sylvia Scribner' } as Block;
  const cached = {
    cache: new Map([
      [positionId, position],
      [holderId, holder],
    ]),
    lookup(id: string) {
      const block = this.cache.get(id);
      return () => block;
    },
  };
  const workshop = cached as unknown as WorkshopClient;
  const condition = { field: '@cited_in', op: 'is' as const, value: positionId };
  const fields = attributeDefinitions('sources');
  expect(deskConditionLabel(condition, fields, workshop, [])).toBe('Cited in is Sylvia Scribner');
  const row = { block: { block: position }, attributes: {} } as QueryRow;
  expect(deskConditionLabel(condition, fields, workshop, [row])).toBe('Cited in is Sylvia Scribner');
  holder.text = 'Scribner';
  expect(deskConditionLabel(condition, fields, workshop, [])).toBe('Cited in is Scribner');
});

test('a linked question reads as its title without the trailing type tag', () => {
  const id = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
  const workshop = {
    lookup: (value: string) => () =>
      value === id ? ({ id, kind: 'page', text: 'Are abilities real? #Question' } as Block) : undefined,
  } as unknown as WorkshopClient;
  expect(
    deskConditionLabel({ field: '@question', op: 'is', value: id }, attributeDefinitions('positions'), workshop, []),
  ).toBe('Question is Are abilities real?');
});

test('locators include only the selected position subtree and exclude archived branches', () => {
  const block = (id: string, parent_id: string | null, text: string, archived = false) =>
    ({ id, parent_id, text, archived }) as Block;
  const source = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
  const blocks = [
    block('position', 'page', ''),
    block('work', 'position', `[[${source}||p. 12]] [[${source}||p. 12]]`),
    block('hidden', 'position', '', true),
    block('hidden-value', 'hidden', `[[${source}||p. 99]]`),
    block('sibling', 'page', `[[${source}||p. 88]]`),
  ];
  const page = {
    root: block('page', null, ''),
    rows: blocks.map(block => ({ block, depth: 1, manual_types: [] })),
    targets: [],
    capabilities: [],
  } satisfies PageView;
  expect(positionLocators(page, 'position').get(source)).toEqual(['p. 12']);
});
