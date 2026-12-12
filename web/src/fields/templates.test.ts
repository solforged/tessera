import { describe, expect, test } from 'bun:test';
import type { ApiClient } from '../api/client';
import type { Fields } from '../api/types';
import { createTemplateCache, entryAnchor, nextValueToFill } from './templates';

const summaries = (...types: [id: string, name: string][]) =>
  ({ fields: [{ id: 'field', types: types.map(([id, name]) => ({ id, name })) }] }) as unknown as Fields;
const cacheOf = (fields: Fields) =>
  createTemplateCache(
    {} as ApiClient,
    () => fields,
    () => null,
  );

describe('template availability', () => {
  test('a type has a template once a field names it, by title or id, and no other does', () => {
    const cache = cacheOf(summaries(['01PERSON', 'Person']));
    expect(cache.anyTemplate()).toBe(true);
    expect(cache.hasTemplate(['person'])).toBe(true);
    expect(cache.hasTemplate(['01person'])).toBe(true);
    expect(cache.hasTemplate(['place', 'person'])).toBe(true);
    expect(cache.hasTemplate(['place'])).toBe(false);
    expect(cache.hasTemplate([])).toBe(false);
  });
  test('without any field naming a type nothing has a template', () => {
    const cache = cacheOf(summaries());
    expect(cache.anyTemplate()).toBe(false);
    expect(cache.hasTemplate(['person'])).toBe(false);
  });
});

const template = ['author', 'published', 'status', 'rating'];

test('Tab and Shift-Tab visit every live attendee before leaving the field', () => {
  const values = ['first', 'archived', 'second'];
  const live = (id: string) => id !== 'archived';
  expect(nextValueToFill(values, live, false)).toBe('first');
  expect(nextValueToFill(values, live, false, 'first')).toBe('second');
  expect(nextValueToFill(values, live, false, 'second')).toBeUndefined();
  expect(nextValueToFill(values, live, true)).toBe('second');
  expect(nextValueToFill(values, live, true, 'second')).toBe('first');
  expect(nextValueToFill(values, live, true, 'first')).toBeUndefined();
});

describe('entryAnchor', () => {
  test('a template field follows the last entry that comes earlier in the template', () => {
    const entries = [
      { id: 'e-author', field: 'author' },
      { id: 'e-status', field: 'status' },
      { id: 'e-shelf', field: 'shelf' },
    ];
    expect(entryAnchor(['e-author', 'e-status', 'e-shelf', 'note'], entries, template, 'published')).toBe('e-author');
    expect(entryAnchor(['e-author', 'e-status', 'e-shelf', 'note'], entries, template, 'rating')).toBe('e-status');
  });

  test('a field earlier than every entry goes just before the first entry, after any note above it', () => {
    const entries = [{ id: 'e-status', field: 'status' }];
    expect(entryAnchor(['intro', 'e-status'], entries, template, 'author')).toBe('intro');
    expect(entryAnchor(['e-status', 'note'], entries, template, 'author')).toBeNull();
  });

  test('a field outside the template follows the last entry, and the first entry of a bare block heads it', () => {
    const entries = [
      { id: 'e-rating', field: 'rating' },
      { id: 'e-shelf', field: 'shelf' },
    ];
    expect(entryAnchor(['e-rating', 'e-shelf', 'note'], entries, template, 'isbn')).toBe('e-shelf');
    expect(entryAnchor(['note'], [], template, 'status')).toBeNull();
  });
});
