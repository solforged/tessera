import { describe, expect, test } from 'bun:test';
import { fieldEntryId } from '../core/field-entry';
import {
  addFilter,
  chooseSort,
  copyQuery,
  fieldEntryText,
  filterLabel,
  filterOperatorLabel,
  filterOperators,
  matchFieldEntry,
  missingQueryFields,
  newRowPlacement,
  noteIndexQuery,
  noteTableQuery,
  queriesEqual,
  queryFieldIds,
  refreshedQuery,
  refreshLimit,
  remapQueryField,
  removeFilter,
  removeQueryField,
  pageTableTarget,
  removeSort,
  sameListing,
  sameRequest,
  sortLabel,
  typeQuery,
  untouchedQuery,
} from './query';
import { attributeDefinitions } from './attributes';
import type { FieldDefinition } from '../api/types';
import type { WorkshopClient } from '../document/contract';

describe('query edits', () => {
  test('switching a saved field-grouped index to table retains grouping without mutating the recipe', () => {
    const initial = {
      ...typeQuery(null),
      note_kind: 'concept',
      note_view: { layout: 'index' as const, grouping: 'field:strand' },
    };
    const table = noteTableQuery(initial);
    expect(table.note_view).toEqual({ layout: 'table', grouping: 'field:strand' });
    expect(table.group).toEqual({ key: 'strand', collapsed: [] });
    expect(initial.note_view.layout).toBe('index');
    const collapsed = { ...table, group: { key: 'strand', collapsed: ['city'] } };
    expect(noteTableQuery(collapsed).group).toEqual(collapsed.group);
    expect(noteTableQuery({ ...table, note_view: { layout: 'table', grouping: 'field:other' } }).group?.key).toBe(
      'other',
    );
    expect(noteTableQuery({ ...collapsed, note_view: { layout: 'index', grouping: 'letter' } }).group).toBeUndefined();
    expect(noteTableQuery(typeQuery('books')).note_view).toBeUndefined();
  });
  test('switching modes keeps a filtered and grouped type table separate from its saved recipe', () => {
    const saved = chooseSort(typeQuery('concepts'), { by: 'field', field: 'stage' });
    const draft = {
      ...addFilter(saved, { field: 'stage', op: 'is', value: 'Budding' }),
      group: { key: 'stage', collapsed: ['Mature'] },
    };
    const list = noteIndexQuery(draft, 'concept');
    const baseline = noteIndexQuery(saved, 'concept');
    expect(list.note_view).toEqual({ layout: 'index', grouping: 'field:stage' });
    expect(refreshedQuery(list, baseline, baseline)).toBeUndefined();
    const table = noteTableQuery(list, saved);
    expect(table).toEqual(draft);
    expect(refreshedQuery(table, saved, saved)).toBeUndefined();
    expect(queriesEqual(noteTableQuery(baseline, saved), saved)).toBe(true);
    expect(saved.filters).toEqual([]);
  });
  test('removing a saved filter survives mode changes; fresh views still follow saved updates', () => {
    const plain = {
      ...typeQuery('people'),
      note_kind: 'person',
      note_view: { layout: 'table' as const, grouping: 'letter' },
    };
    const saved = addFilter(plain, { field: 'role', op: 'set', value: null });
    const list = noteIndexQuery(removeFilter(saved, 0), 'person');
    const table = noteTableQuery(list, saved);
    expect(queriesEqual(table, plain)).toBe(true);
    expect(refreshedQuery(table, saved, saved)).toBeUndefined();
    expect(refreshedQuery(saved, saved, plain)).toEqual(plain);
    expect(noteTableQuery(noteIndexQuery(saved, 'person')).filters).toEqual(saved.filters);
  });
  test('sort choice keeps the first key primary and flips in place without duplicates', () => {
    const initial = typeQuery('books');
    const title = chooseSort(initial, { by: 'title', field: null });
    const author = chooseSort(title, { by: 'field', field: 'author' });
    expect(author.sort).toEqual([
      { by: 'title', field: null, direction: 'asc' },
      { by: 'field', field: 'author', direction: 'asc' },
    ]);
    expect(chooseSort(author, { by: 'title', field: null }).sort).toEqual([
      { by: 'title', field: null, direction: 'desc' },
      { by: 'field', field: 'author', direction: 'asc' },
    ]);
    expect(chooseSort(author, { by: 'field', field: 'author' }, 'asc').sort).toEqual(author.sort);
    expect(removeSort(author, 1).sort).toEqual(title.sort);
    expect(initial.sort).toEqual([]);
  });
  test('the title column and the @title field are one sort key in either order', () => {
    const menu = { by: 'field' as const, field: '@title' };
    const header = { by: 'title' as const, field: null };
    const author = chooseSort(typeQuery('books'), { by: 'field', field: 'author' }, 'desc');
    const viaMenu = chooseSort(author, menu);
    expect(chooseSort(viaMenu, header, 'desc').sort).toEqual([
      { by: 'field', field: 'author', direction: 'desc' },
      { by: 'field', field: '@title', direction: 'desc' },
    ]);
    const viaHeader = chooseSort(author, header, 'asc');
    expect(chooseSort(viaHeader, menu, 'desc').sort).toEqual([
      { by: 'field', field: 'author', direction: 'desc' },
      { by: 'title', field: null, direction: 'desc' },
    ]);
    expect(removeSort(chooseSort(viaMenu, header, 'desc'), 1).sort).toEqual(author.sort);
    const contradictory = { ...author, sort: [...viaMenu.sort, { ...header, direction: 'desc' as const }] };
    expect(chooseSort(contradictory, header, 'desc').sort).toEqual([
      { by: 'field', field: 'author', direction: 'desc' },
      { by: 'field', field: '@title', direction: 'desc' },
    ]);
    expect(removeSort(contradictory, 2).sort).toEqual(author.sort);
  });
  test('filter edits preserve exact order and do not mutate inputs', () => {
    const filter = { field: 'author', op: 'contains' as const, value: 'Herbert' };
    const one = addFilter(typeQuery('books'), filter);
    const two = addFilter(one, { field: 'read', op: 'set', value: 'ignored' });
    expect(two.filters).toEqual([filter, { field: 'read', op: 'set', value: null }]);
    expect(removeFilter(two, 0).filters).toEqual([{ field: 'read', op: 'set', value: null }]);
    expect(one.filters).toEqual([filter]);
  });
  test('instance filter chips resolve the current entity title, not the stored ID', () => {
    const fields: FieldDefinition[] = [
      { id: 'author', name: 'Author', kind: 'instance', revision: 1, options: [], targets: [] },
    ];
    let title = 'Aristotle';
    const workshop = { lookup: () => () => ({ text: title }) } as unknown as WorkshopClient;
    const filter = { field: 'author', op: 'is' as const, value: 'person-id' };
    expect(filterLabel(filter, fields, workshop)).toBe('Author is Aristotle');
    title = 'Aristotle QA';
    expect(filterLabel(filter, fields, workshop)).toBe('Author is Aristotle QA');
    expect(filter.value).toBe('person-id');
    expect(filterLabel({ ...filter, op: 'contains', value: 'Aristotle' }, fields, workshop)).toBe(
      'Author contains Aristotle',
    );
  });
  test('attribute choices show names while preserving their query identities', () => {
    const fields: FieldDefinition[] = [
      {
        id: '@kind',
        name: 'Tag',
        kind: 'choice',
        revision: 0,
        options: [{ id: 'type:books', text: 'Book' }],
        targets: [],
      },
    ];
    expect(filterLabel({ field: '@kind', op: 'is', value: 'type:books' }, fields, {} as WorkshopClient)).toBe(
      'Tag is Book',
    );
    expect(
      attributeDefinitions('tasks')
        .find(field => field.id === '@status')
        ?.options.map(option => option.id),
    ).toEqual(['todo', 'doing', 'waiting', 'done', 'cancelled']);
  });
  test('note predicates use semantic attributes and civil-date comparisons', () => {
    const fields = attributeDefinitions('notes');
    const workshop = {} as WorkshopClient;
    expect(filterLabel({ field: '@resolved', op: 'is', value: 'true' }, fields, workshop)).toBe('Resolved');
    expect(filterLabel({ field: '@resolved', op: 'is_not', value: 'true' }, fields, workshop)).toBe('Not resolved');
    expect(filterLabel({ field: '@revisit', op: 'lte', value: 'today' }, fields, workshop)).toBe(
      'Revisit on or before today',
    );
    expect(filterLabel({ field: '@revisit', op: 'gte', value: '+7d' }, fields, workshop)).toBe(
      'Revisit on or after a week from now',
    );
  });
  test('filter operators follow field kinds and distinguish presence from values', () => {
    for (const kind of ['choice', 'instance'] as const) {
      expect(filterOperators(kind)).toEqual(['is', 'is_not', 'set', 'empty']);
    }
    for (const kind of ['text', 'url', 'identifier'] as const) {
      expect(filterOperators(kind)).toEqual(['is', 'is_not', 'contains', 'present', 'set', 'empty']);
    }
    for (const kind of ['number', 'date'] as const) {
      expect(filterOperators(kind)).toEqual([
        'is',
        'is_not',
        'contains',
        'gt',
        'gte',
        'lt',
        'lte',
        'present',
        'set',
        'empty',
      ]);
    }
    expect(filterOperators('checkbox')).toEqual(['is', 'is_not']);
    expect(filterOperatorLabel('present')).toBe('has the field');
    expect(filterOperatorLabel('set')).toBe('has a value');
    expect(filterOperatorLabel('is', 'checkbox')).toBe('is checked');
    expect(filterOperatorLabel('is_not', 'checkbox')).toBe('is not checked');
    const fields: FieldDefinition[] = [
      { id: 'owned', name: 'Owned', kind: 'checkbox', revision: 1, options: [], targets: [] },
    ];
    const workshop = {} as WorkshopClient;
    expect(filterLabel({ field: 'owned', op: 'is', value: 'true' }, fields, workshop)).toBe('Owned is checked');
    expect(filterLabel({ field: 'owned', op: 'is_not', value: 'true' }, fields, workshop)).toBe('Owned is not checked');
    expect(filterLabel({ field: 'owned', op: 'present', value: null }, fields, workshop)).toBe('Owned has the field');
    expect(filterLabel({ field: 'owned', op: 'set', value: null }, fields, workshop)).toBe('Owned has a value');
  });
  test('saved equality compares all fields and preserves ordered filters and sort precedence', () => {
    const query = chooseSort(
      addFilter(addFilter(typeQuery('books'), { field: 'year', op: 'gte', value: '2000' }), {
        field: 'author',
        op: 'contains',
        value: 'Herbert',
      }),
      { by: 'title', field: null },
    );
    const copied = copyQuery(query);
    expect(queriesEqual(query, copied)).toBe(true);
    expect(queriesEqual(query, { ...copied, offset: 0 })).toBe(true);
    expect(queriesEqual({ ...query, offset: 0 }, copied)).toBe(true);
    expect(queriesEqual(query, { ...copied, filters: [...copied.filters].reverse() })).toBe(false);
    for (const difference of [
      { type: null },
      { text: 'Dune' },
      { limit: 20 },
      { offset: 500 },
      { filters: [] },
      { sort: [] },
    ])
      expect(queriesEqual(query, { ...copied, ...difference })).toBe(false);
    copied.filters[0]!.value = '1999';
    expect(queriesEqual(query, copied)).toBe(false);
    expect(query.filters[0]!.value).toBe('2000');
    const secondary = chooseSort(query, { by: 'updated', field: null });
    expect(queriesEqual(secondary, { ...secondary, sort: [...secondary.sort].reverse() })).toBe(false);
    expect(queriesEqual(query, chooseSort(query, { by: 'title', field: null }))).toBe(false);
  });
  test('layout changes mark a saved recipe modified while old views default to table', () => {
    const query = { ...typeQuery(null), source: 'positions' as const };
    expect(queriesEqual(query, { ...query, layout: 'table' })).toBe(true);
    for (const layout of ['register', 'matrix', 'desk'] as const) {
      const recipe = { ...query, layout };
      expect(copyQuery(recipe).layout).toBe(layout);
      expect(queriesEqual(query, recipe)).toBe(false);
      expect(queriesEqual(recipe, copyQuery(recipe))).toBe(true);
    }
  });
  test('recipes copy independently and equality includes every saved presentation setting', () => {
    const query = {
      ...typeQuery(null),
      source: 'positions' as const,
      columns: [
        { key: '@title', width: 240 },
        { key: 'gist', width: 320 },
      ],
      group: { key: '@subject', collapsed: ['anacyclosis'] },
      card: ['gist'],
      purpose: 'Read Aristotle by concept.',
      filters: [{ field: '@last_assessed', op: 'lt' as const, value: '-30d', or_empty: true }],
    };
    const copied = copyQuery(query);
    expect(queriesEqual(query, copied)).toBe(true);
    for (const difference of [
      { source: 'notes' as const },
      { purpose: '' },
      { columns: [...query.columns].reverse() },
      { group: { key: '@subject', collapsed: [] } },
      { card: [] },
      { filters: [{ ...query.filters[0]!, or_empty: false }] },
    ])
      expect(queriesEqual(query, { ...copied, ...difference })).toBe(false);
    copied.columns![1]!.width = 400;
    copied.group!.collapsed!.push('other');
    copied.card!.push('work');
    expect(query.columns[1]!.width).toBe(320);
    expect(query.group.collapsed).toEqual(['anacyclosis']);
    expect(query.card).toEqual(['gist']);
  });
  test('field remapping keeps recipe detail and missing-field removal clears every reference', () => {
    const query = {
      ...typeQuery(null),
      filters: [{ field: 'old', op: 'present' as const, value: null }],
      sort: [{ by: 'field' as const, field: 'old', direction: 'desc' as const }],
      columns: [
        { key: '@title', width: 240 },
        { key: 'old', width: 317 },
      ],
      group: { key: 'old', collapsed: ['old', 'Other heading'] },
      card: ['old'],
      note_view: { layout: 'table' as const, grouping: 'field:old' },
      purpose: 'Keep me.',
    };
    const remapped = remapQueryField(query, 'old', 'survivor');
    expect(queryFieldIds(remapped)).toEqual(['survivor']);
    expect(remapped.columns).toEqual([
      { key: '@title', width: 240 },
      { key: 'survivor', width: 317 },
    ]);
    expect(remapped.group).toEqual({ key: 'survivor', collapsed: ['survivor', 'Other heading'] });
    expect(remapped.note_view?.grouping).toBe('field:survivor');
    expect(query.filters[0]!.field).toBe('old');
    const missing = { ...query, field_names: { old: 'Publisher' } };
    expect(missingQueryFields(missing, [])).toEqual([{ id: 'old', name: 'Publisher' }]);
    expect(filterLabel(missing.filters[0]!, [], {} as WorkshopClient, missing.field_names)).toBe(
      'Publisher has the field',
    );
    expect(sortLabel(missing.sort[0]!, [], missing.field_names)).toBe('Publisher ↓');
    const copy = copyQuery(missing);
    copy.field_names!.old = 'Other';
    expect(missing.field_names.old).toBe('Publisher');
    expect(queriesEqual(missing, copy)).toBe(false);
    const removed = removeQueryField(missing, 'old');
    expect(queryFieldIds(removed)).toEqual([]);
    expect(removed.field_names).toBeUndefined();
    expect(removed.columns).toEqual([{ key: '@title', width: 240 }]);
    expect(removed.group).toBeUndefined();
    expect(removed.note_view?.grouping).toBe('letter');
    expect(removed.source).toBe('notes');
    expect(removed.purpose).toBe('Keep me.');
  });
});
describe('table query lifecycle', () => {
  const tasks = { ...typeQuery(null), source: 'tasks' as const };
  test('presentation never asks the service again; anything that changes the rows does', () => {
    const base = {
      ...tasks,
      columns: [{ key: '@title', width: 240 }, { key: '@status' }, { key: '@project' }],
      group: { key: '@status', collapsed: [] as string[] },
    };
    for (const drawn of [
      { columns: [{ key: '@project', width: 90 }, { key: '@title' }, { key: '@status' }] },
      { group: { key: '@status', collapsed: ['open'] } },
      { purpose: 'Triage.' },
      { layout: 'register' as const },
      { field_names: { gone: 'Gone' } },
    ])
      expect(sameRequest(base, { ...base, ...drawn })).toBe(true);
    for (const asked of [
      { source: 'questions' as const },
      { type: 'tag' },
      { note_kind: 'person' },
      { text: 'draft' },
      { limit: 20 },
      { offset: 500 },
      { filters: [{ field: '@status', op: 'is' as const, value: 'open' }] },
      { sort: [{ by: 'title' as const, field: null, direction: 'asc' as const }] },
      { columns: [{ key: '@title' }, { key: '@status' }] },
      { group: { key: '@project', collapsed: [] } },
      { links: ['page'] },
      { note_view: { layout: 'table' as const, grouping: 'letter' } },
    ])
      expect(sameRequest(base, { ...base, ...asked })).toBe(false);
    expect(sameRequest({ ...base, source: undefined }, { ...base, source: 'notes' as const })).toBe(true);
  });
  test('rows stand only under the listing they answer, however a query narrows it', () => {
    expect(sameListing(tasks, { ...tasks, source: 'questions' })).toBe(false);
    expect(sameListing(tasks, { ...tasks, source: undefined })).toBe(false);
    expect(sameListing({ ...tasks, source: undefined }, typeQuery(null))).toBe(true);
    expect(
      sameListing(tasks, {
        ...tasks,
        text: 'draft',
        filters: [{ field: '@status', op: 'is', value: 'open' }],
        sort: [{ by: 'title', field: null, direction: 'asc' }],
        group: { key: '@status', collapsed: [] },
      }),
    ).toBe(true);
    expect(sameListing(typeQuery('people'), typeQuery('places'))).toBe(false);
    expect(sameListing(typeQuery('people'), { ...typeQuery('people'), note_kind: 'person' })).toBe(false);
    const table = {
      ...typeQuery(null),
      note_kind: 'person',
      note_view: { layout: 'table' as const, grouping: 'letter' },
    };
    expect(sameListing(table, { ...table, note_view: { layout: 'table', grouping: 'field:role' } })).toBe(true);
    expect(sameListing(table, { ...table, note_view: undefined })).toBe(false);
  });
  test('a refresh keeps the pages already loaded; a new request starts at the first', () => {
    expect(refreshLimit(tasks, 0)).toBeNull();
    expect(refreshLimit(tasks, 500)).toBeNull();
    expect(refreshLimit(tasks, 1000)).toBe(1000);
    expect(refreshLimit({ ...tasks, limit: 20 }, 20)).toBe(20);
    expect(refreshLimit({ ...tasks, limit: 20 }, 40)).toBe(40);
  });
});
describe('field entry input rule', () => {
  test('matches names case-preservingly and retains the value after one optional space', () => {
    expect(matchFieldEntry('Author:: Frank Herbert')).toEqual({ name: 'Author', value: 'Frank Herbert' });
    expect(matchFieldEntry(' Read on ::2026-03-02')).toEqual({ name: 'Read on', value: '2026-03-02' });
    expect(matchFieldEntry('Author::')).toEqual({ name: 'Author', value: '' });
    expect(matchFieldEntry('Author::  Frank Herbert')).toEqual({ name: 'Author', value: ' Frank Herbert' });
    expect(matchFieldEntry(`${'A'.repeat(60)}::yes`)).toEqual({ name: 'A'.repeat(60), value: 'yes' });
  });
  test('rejects tags, references, extra colons, blank names, and overlong names', () => {
    for (const text of [
      '#Author:: value',
      '[[Author]]:: value',
      'A:B:: value',
      ' :: value',
      `${'A'.repeat(61)}::value`,
      'Author: value',
      'Author::value\nnext',
      'Expose phrasebook::render',
      'Expose phrasebook::render as interactive composer',
      'phrasebook::render as interactive composer',
    ])
      expect(matchFieldEntry(text)).toBeNull();
  });
  test('keeps cards, cloze drafts and shielded literals out of field conversion', () => {
    for (const text of [
      '{{c1::answer}}',
      'The {{c01::term::hint}} is important',
      '{{c0::answer}}',
      '{{c1::',
      'front >> back::suffix',
      'front << back::suffix',
      'front <> back::suffix',
      String.raw`\{{c1::literal}}`,
      '`{{c1::literal}}`',
      '`Author:: literal`',
      String.raw`Author\:: literal`,
    ])
      expect(matchFieldEntry(text)).toBeNull();
  });
  test('retains card and code syntax inside an explicit field value', () => {
    for (const value of [
      '{{c1::Plato}}',
      'question >> answer',
      'word <> meaning',
      '`literal::text`',
      String.raw`\{{c1::literal}}`,
    ]) {
      expect(matchFieldEntry(`Prompt:: ${value}`)).toEqual({ name: 'Prompt', value });
    }
    expect(matchFieldEntry('front :: back')).toEqual({ name: 'front', value: 'back' });
  });
  test('rewrites stable references and identifies only whole-entry references', () => {
    expect(fieldEntryText('field-id')).toBe('[[field-id]]');
    expect(fieldEntryId(' [[field-id|Author]] ')).toBe('field-id');
    expect(fieldEntryId('[[field-id]]')).toBe('field-id');
    expect(fieldEntryId('[[field-id]] more')).toBeNull();
    expect(fieldEntryId('[[field-id]] [[other]]')).toBeNull();
  });
});

describe('page table target', () => {
  test('opens a project page as a table of its tasks, not as a type', () => {
    expect(pageTableTarget('p', true)).toEqual({
      kind: 'table',
      typeId: null,
      viewId: null,
      query: {
        type: null,
        text: null,
        filters: [{ field: '@project', op: 'is', value: 'p' }],
        sort: [],
        limit: null,
        source: 'tasks',
      },
    });
  });
  test('opens any other page as its type register', () => {
    expect(pageTableTarget('p', false)).toEqual({ kind: 'table', typeId: 'p', viewId: null, query: typeQuery('p') });
  });
});

describe('untouched view', () => {
  test('a kind table opened from its list is its own untouched view until something changes', () => {
    const opened = noteTableQuery({
      ...typeQuery(null),
      note_kind: 'task',
      note_view: { layout: 'index', grouping: 'letter' },
    });
    expect(queriesEqual(opened, noteTableQuery(untouchedQuery(opened)))).toBe(true);
    expect(
      queriesEqual(
        addFilter(opened, { field: '@resolved', op: 'is', value: 'true' }),
        noteTableQuery(untouchedQuery(opened)),
      ),
    ).toBe(false);
  });
  test('a source table keeps its source in the untouched view', () => {
    const opened = { ...typeQuery(null), source: 'sources' as const };
    expect(queriesEqual(opened, untouchedQuery(opened))).toBe(true);
    expect(queriesEqual(chooseSort(opened, { by: 'title', field: null }), untouchedQuery(opened))).toBe(false);
  });
  test('sort labels name built-in attribute keys', () => {
    const fields: FieldDefinition[] = [
      ...attributeDefinitions('sources'),
      { id: 'f', name: 'author', kind: 'instance', revision: 0, options: [], targets: [], built_in: true },
    ];
    expect(sortLabel({ by: 'field', field: '@creator', direction: 'asc' }, fields)).toBe('Creator ↑');
    expect(sortLabel({ by: 'field', field: '@created', direction: 'desc' }, fields)).toBe('Created ↓');
  });
});

describe('a note added from the table', () => {
  test('only a row absent from every returned row is filtered out', () => {
    const rows = [{ block: { block: { id: 'porta' } } }];
    expect(newRowPlacement(rows, 1, 'porta')).toBe('shown');
    expect(newRowPlacement(rows, 1, 'casa')).toBe('filtered');
    expect(newRowPlacement(rows, 2, 'casa')).toBe('beyond');
  });
});
