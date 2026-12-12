import { describe, expect, test } from 'bun:test';
import type { Block, PageView } from '../api/types';
import { defaultTodayTemplate } from '../tasks/today-template';
import { readingSources, recentCaptures, titledLink } from './today-journal';

const source = '01JB0000000000000000000000';
const block = (
  id: string,
  parent: string | null,
  text: string,
  created = 1,
  heading: 1 | 2 | 3 | null = null,
): Block => ({
  id,
  page_id: 'day',
  parent_id: parent,
  kind: parent ? 'block' : 'journal',
  text,
  heading,
  archived: false,
  revision: 1,
  created_at: created,
  updated_at: created,
});
const page = (rows: Block[]) =>
  ({ root: block('day', null, '2026-10-25'), rows: rows.map(value => ({ block: value })) }) as unknown as PageView;
const day = page([
  block('i', 'day', 'Inbox', 1, 2),
  block('a', 'i', 'First thought', 10),
  block('l', 'i', `[[${source}|Meditations]]`, 35),
  block('b', 'i', '', 50),
  block('c', 'i', 'Second thought', 30),
  block('r', 'day', 'Reading', 1, 2),
  block('s', 'r', `[[${source}|Meditations|Book IV]]`, 20),
  block('n', 's', 'On the inner citadel', 40),
  block('x', 'day', 'A loose note', 60),
  block('h', 'day', 'Inbox', 1, 2),
  block('y', 'h', 'Under a second Inbox heading', 70),
]);

describe('today journal', () => {
  test('captured today lists the newest lines in sections and Notes, never headings, Reading source rows or empty rows', () => {
    expect(recentCaptures(day, defaultTodayTemplate).map(value => value.id)).toEqual(['x', 'n', 'l']);
  });
  test('Notes lines are the journal’s own rows: not headings, tasks, sources or nested material', () => {
    const loose = page([
      block('o', 'day', 'Old note', 5),
      block('nt', 'day', 'Loose note', 10),
      block('tk', 'day', 'A task', 30),
      block('hd', 'day', 'Other heading', 40, 2),
      block('ch', 'hd', 'Under another heading', 50),
      block('nn', 'nt', 'Nested in a note', 60),
      block('sr', 'day', `[[${source}|Meditations]]`, 70),
      block('bl', 'day', '', 80),
    ]);
    const withTask = { ...loose, capabilities: [{ block_id: 'tk', task: {} }] } as unknown as PageView;
    expect(recentCaptures(withTask, defaultTodayTemplate).map(value => value.id)).toEqual(['nt', 'o']);
    const off = {
      ...defaultTodayTemplate,
      sections: defaultTodayTemplate.sections.map(value => (value.id === 'notes' ? { ...value, on: false } : value)),
    };
    expect(recentCaptures(withTask, off)).toEqual([]);
  });
  test('a Notes row reused from an old blank ranks by when it was written', () => {
    const reused = page([
      block('a', 'day', 'One', 20),
      block('b', 'day', 'Two', 30),
      block('c', 'day', 'Three', 40),
      { ...block('r', 'day', 'Just added', 5), updated_at: 90 },
    ]);
    expect(recentCaptures(reused, defaultTodayTemplate).map(value => value.id)).toEqual(['r', 'c', 'b']);
  });
  test('captured today excludes internal field entries and their value children', () => {
    const fieldId = '01JB0000000000000000000001';
    const withField = page([
      block('i', 'day', 'Inbox', 1, 2),
      block('t', 'i', 'Review paradigm tables', 10),
      block('fe', 't', `[[${fieldId}]]`, 20),
      block('fv', 'fe', `[[${source}]]`, 21),
    ]);
    expect(recentCaptures(withField, defaultTodayTemplate, 3, new Set([fieldId])).map(value => value.id)).toEqual([
      't',
    ]);
  });
  test('reading sources come from today’s Reading rows', () => {
    expect(readingSources(day, defaultTodayTemplate)).toEqual([source]);
  });
  test('a link is titled only when its title is known, without brackets breaking it', () => {
    expect(titledLink('https://example.org/a', null)).toBe('https://example.org/a');
    expect(titledLink('https://example.org/a', 'On [brackets]\n')).toBe('[On brackets](https://example.org/a)');
  });
});
