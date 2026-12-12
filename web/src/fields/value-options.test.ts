import { describe, expect, test } from 'bun:test';
import type { FieldDefinition } from '../api/types';
import { choiceRows, hasValueEditor, optionNameProblem, partialFieldDate } from './value-options';

const options = [
  { id: 'seed', text: 'Seedling' },
  { id: 'evergreen', text: 'Evergreen' },
];
const field = (kind: FieldDefinition['kind']): FieldDefinition => ({
  id: 'field',
  name: 'Field',
  kind,
  revision: 1,
  options,
  targets: [],
});

describe('choice rows', () => {
  test('filters case-insensitively and always retains Clear', () => {
    expect(choiceRows(options, ' EVER ')).toEqual([
      { kind: 'option', option: options[1]! },
      { kind: 'create', text: 'EVER' },
      { kind: 'clear' },
    ]);
  });
  test('does not offer a duplicate or blank option', () => {
    expect(choiceRows(options, 'EVERGREEN')).toEqual([{ kind: 'option', option: options[1]! }, { kind: 'clear' }]);
    expect(choiceRows(options, '  ').filter(row => row.kind === 'create')).toEqual([]);
    expect(
      choiceRows([{ id: 'padded', text: '  Evergreen  ' }], ' evergreen ').some(row => row.kind === 'create'),
    ).toBe(false);
  });
  test('creates an unmatched option without changing its spelling', () => {
    expect(choiceRows(options, ' Dormant ')).toEqual([{ kind: 'create', text: 'Dormant' }, { kind: 'clear' }]);
  });
  test('tells apart options that share a name by their place among them', () => {
    const twins = [
      { id: 'first', text: 'Budding' },
      { id: 'seed', text: 'Seedling' },
      { id: 'second', text: ' budding ' },
    ];
    expect(choiceRows(twins, '')).toEqual([
      { kind: 'option', option: twins[0]!, duplicate: { place: 1, count: 2 } },
      { kind: 'option', option: twins[1]! },
      { kind: 'option', option: twins[2]!, duplicate: { place: 2, count: 2 } },
      { kind: 'clear' },
    ]);
  });
  test('leads a typed name with the written option, so Enter keeps it instead of its twin', () => {
    const named = [
      { id: 'seedling', text: 'Seedling' },
      { id: 'first', text: 'Budding' },
      { id: 'seed', text: 'Seed' },
      { id: 'second', text: 'budding' },
    ];
    const order = (query: string, current?: string) =>
      choiceRows(named, query, current).map(row => (row.kind === 'option' ? row.option.id : row.kind));
    expect(order('Budding', 'second')).toEqual(['second', 'first', 'clear']);
    expect(order(' budding ', 'first')).toEqual(['first', 'second', 'clear']);
    expect(order('seed', 'seedling')).toEqual(['seed', 'seedling', 'clear']);
    expect(order('bud', 'second')).toEqual(['first', 'second', 'create', 'clear']);
    expect(order('', 'second')).toEqual(['seedling', 'first', 'seed', 'second', 'clear']);
  });
});

describe('option names', () => {
  const siblings = [
    { id: 'seed', text: 'Seedling' },
    { id: 'evergreen', text: ' Evergreen ' },
  ];
  test('refuses a name a sibling has, whatever its case or spacing', () => {
    for (const name of ['Evergreen', '  evergreen', 'EVERGREEN '])
      expect(optionNameProblem(name, siblings)).toBe('An option named Evergreen already exists.');
    expect(optionNameProblem('evergreen', siblings, 'seed')).toBe('An option named Evergreen already exists.');
  });
  test('lets an option keep its own name however its case or spacing changes', () => {
    for (const name of ['Evergreen', 'evergreen', ' EVERGREEN  '])
      expect(optionNameProblem(name, siblings, 'evergreen')).toBeNull();
  });
  test('lets an option that already has a twin keep its name but not take a third', () => {
    const twins = [...siblings, { id: 'twin', text: 'evergreen' }];
    expect(optionNameProblem('Evergreen', twins, 'twin')).toBeNull();
    expect(optionNameProblem('Seedling', twins, 'twin')).toBe('An option named Seedling already exists.');
  });
  test('refuses a blank name and accepts a new one', () => {
    expect(optionNameProblem('   ', siblings)).toBe('An option needs a name.');
    expect(optionNameProblem(' Dormant ', siblings)).toBeNull();
  });
});

describe('field dates', () => {
  test('retains valid year and month precision', () => {
    for (const input of ['1', '99', '0001', '2026', '9999', '2026-10']) expect(partialFieldDate(input)).toBe(input);
  });
  test('rejects invalid partial dates', () => {
    for (const input of ['', '0', '0000', '10000', '2026-00', '2026-13', '0000-10', '2026-1', '2026-10-09'])
      expect(partialFieldDate(input)).toBeNull();
  });
  test('opens a calendar only for readable or empty dates', () => {
    for (const input of ['', '2026', '2026-10', '2026-10-09', 'today'])
      expect(hasValueEditor(field('date'), input, '2026-10-12')).toBe(true);
    for (const input of ['sometime', '2026-02-30', '2026-10-09 12:30'])
      expect(hasValueEditor(field('date'), input, '2026-10-12')).toBe(false);
  });
  test('always controls references and leaves plain values inline', () => {
    for (const kind of ['choice', 'instance'] as const)
      expect(hasValueEditor(field(kind), '[[id]]', '2026-10-12')).toBe(true);
    for (const kind of ['text', 'number', 'url', 'identifier', 'checkbox'] as const)
      expect(hasValueEditor(field(kind), '', '2026-10-12')).toBe(false);
  });
});
