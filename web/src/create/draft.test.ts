import { describe, expect, test } from 'bun:test';
import type { Block, FieldDefinition } from '../api/types';
import type { WorkshopClient } from '../document/contract';
import { defaultTodayTemplate } from '../tasks/today-template';
import { blankDraftFields, draftFieldOperations, draftFieldRows, draftInto, draftKind, hasDraftFields } from './draft';
import { blankCapture, type CreateInto } from './request';

const block = (id: string, parent_id: string, text: string, archived = false): Block => ({
  id,
  parent_id,
  text,
  archived,
  page_id: 'page',
  kind: 'block',
  heading: null,
  revision: 3,
  created_at: 0,
  updated_at: 0,
});
const role: FieldDefinition = { id: 'role', name: 'Role', kind: 'text', revision: 1, options: [], targets: [] };
const workshop = {} as WorkshopClient;

describe('creation intent', () => {
  test('a stripped task prefix keeps a plain date suffix in Task without changing the chosen section', () => {
    const kind = draftKind(blankCapture(), 'Buy wall anchors tomorrow', 'link', true);
    expect(kind).toBe('task');
    expect(draftInto(kind, { kind: 'journal', section: 'notes' }, defaultTodayTemplate)).toEqual({
      kind: 'journal',
      section: 'notes',
    });
    expect(draftKind(blankCapture(), 'Buy wall anchors tomorrow', 'link')).toBe('note');
  });

  test('New card keeps a question in Front while neutral capture still infers questions and cards', () => {
    const prompt = 'Who wrote Meditations?';
    expect(draftKind({ kind: 'card', text: '' }, prompt, 'link')).toBe('card');
    expect(draftKind(blankCapture(), prompt, 'link')).toBe('question');
    expect(draftKind(blankCapture(), 'Current scheduler <> FSRS', 'link')).toBe('card');
  });

  test('a link from New note uses the configured capture section without losing a page preference', () => {
    const template = { ...defaultTodayTemplate, capture: 'reading' };
    const into: CreateInto = { kind: 'page' };
    const kind = draftKind({ kind: 'note', text: '', into }, 'https://example.org/', template.links);
    expect(draftInto(kind, into, template)).toEqual({ kind: 'journal', section: 'reading' });
    expect(draftInto('note', into, template)).toEqual({ kind: 'page' });
    expect(draftInto('card', { kind: 'under', pageId: 'topic' }, template)).toEqual({ kind: 'under', pageId: 'topic' });
  });

  test('field-only drafts count as writing until the values are cleared', () => {
    const empty = blankDraftFields();
    expect(hasDraftFields({ ...empty, values: { where: { text: 'Library' } } })).toBe(true);
    expect(hasDraftFields({ ...empty, values: { where: { text: ' ' } } })).toBe(false);
    expect(hasDraftFields({ ...empty, question: { ...empty.question, parent: 'other' } })).toBe(true);
    expect(hasDraftFields({ ...empty, deadline: '2026-12-13' })).toBe(true);
  });
});

describe('creation field writes', () => {
  test('keeps existing values even when an earlier duplicate entry is empty', async () => {
    const rows = [
      block('empty-entry', 'page', '[[role]]'),
      block('blank', 'empty-entry', ''),
      block('entry', 'page', '[[role]]'),
      block('value', 'entry', 'Researcher'),
    ];
    expect(draftFieldRows(rows, 'page', 'role').filled).toBe(true);
    expect(await draftFieldOperations(workshop, 'page', rows, [role], { role: { text: 'Writer' } }, null)).toEqual([]);
  });

  test('fills an empty value in place with its revision guard', async () => {
    const rows = [block('entry', 'page', '[[role]]'), block('blank', 'entry', '  ')];
    expect(await draftFieldOperations(workshop, 'page', rows, [role], { role: { text: 'Writer' } }, 'entry')).toEqual([
      { op: 'edit_text', id: 'blank', base_revision: 3, text: 'Writer' },
    ]);
  });

  test('does not revive or overwrite archived entries', async () => {
    const rows = [block('entry', 'page', '[[role]]', true), block('value', 'entry', 'Researcher')];
    const operations = await draftFieldOperations(
      workshop,
      'page',
      rows,
      [role],
      { role: { text: 'Writer' } },
      'entry',
    );
    expect(operations).toHaveLength(2);
    expect(operations[0]).toMatchObject({ op: 'insert', parent_id: 'page', text: '[[role]]' });
    expect(operations[1]).toMatchObject({ op: 'insert', text: 'Writer' });
  });

  test('creates a relation page and its type in the same batch as its value', async () => {
    const field = { ...role, kind: 'instance' as const };
    const operations = await draftFieldOperations(
      workshop,
      'page',
      [],
      [field],
      {
        role: {
          text: '[[New organisation]]',
          relationPick: { query: 'New organisation', targets: [], createId: 'new-org', create: { typeTitle: 'Group' } },
        },
      },
      null,
    );
    expect(operations.slice(0, 2)).toEqual([
      { op: 'create_page', id: 'new-org', title: 'New organisation' },
      { op: 'add_type', id: 'new-org', base_revision: 1, title: 'Group' },
    ]);
    expect(operations.at(-1)).toMatchObject({ op: 'insert', text: '[[new-org]]' });
  });

  test('reuses a choice option created after the draft was opened', async () => {
    const field = { ...role, kind: 'choice' as const, options: [{ id: 'option', text: 'Writer' }] };
    const operations = await draftFieldOperations(
      workshop,
      'page',
      [],
      [field],
      { role: { text: 'writer', option: 'writer' } },
      null,
    );
    expect(operations).toHaveLength(2);
    expect(operations.at(-1)).toMatchObject({ op: 'insert', text: '[[option]]' });
  });
});
