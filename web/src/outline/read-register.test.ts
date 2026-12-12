import { describe, expect, test } from 'bun:test';
import { OutlineIndex } from '../document/outline-index';
import type { BlockState, PageDocument } from '../document/contract';
import { answerRows, hiddenAnswerKey } from './assessments';
import { readingAnswerRows, sameRegister } from './read-register';
import type { ReadingRegister } from './read-register';

const register = (): ReadingRegister => ({
  opening: ['a', 'b'],
  remaining: ['z'],
  sectionId: null,
  slips: [
    {
      id: 's',
      holderId: 'h',
      gist: [{ name: 'gist', entryId: 'e' }],
      work: [],
      account: [],
      facts: [{ name: 'year', entryId: 'y' }],
      prose: [],
      passages: ['p'],
      relations: ['r'],
    },
  ],
  disagreements: [
    {
      criterion: 'c',
      questions: [{ id: 'q', holders: ['h'] }],
      answers: [{ slipId: 's', entryId: null }],
    },
  ],
});

/** A question page: assessments a (older, current) and b (newer draft) with an argument under a and a nested question. */
function questionPage() {
  const outline = new OutlineIndex('page');
  outline.replace([
    { id: 'a', parentId: 'page', depth: 0 },
    { id: 'a1', parentId: 'a', depth: 1 },
    { id: 'a2', parentId: 'a', depth: 1 },
    { id: 'b', parentId: 'page', depth: 0 },
  ]);
  const blocks: Record<string, unknown> = {
    page: { question: {} },
    a: { assessment: { accepted: true, question_id: 'page', state: { assessed_on: '2026-01-01' } } },
    a1: {},
    a2: { question: {} },
    b: { assessment: { accepted: false, question_id: 'page', state: { assessed_on: '2026-02-01' } } },
  };
  for (const [id, block] of Object.entries(blocks)) Object.assign(block as object, { id });
  return {
    pageId: 'page',
    outline,
    root: () => blocks.page as BlockState,
    block: (id: string) => blocks[id] as BlockState | undefined,
    isArchived: () => false,
  } as unknown as PageDocument;
}

describe('root answer rows', () => {
  test('an answer carries its arguments but not a nested question', () => {
    expect(answerRows(questionPage(), 'a')).toEqual(['a', 'a1']);
  });
  test('the current answer leads and earlier ones join only once unfolded', () => {
    const doc = questionPage();
    expect(readingAnswerRows(doc, new Set())).toEqual(['a', 'a1']);
    expect(readingAnswerRows(doc, new Set(['page:earlier']))).toEqual(['a', 'a1', 'b']);
  });
  test('a folded earlier answer names the fold that reveals it', () => {
    const doc = questionPage();
    expect(hiddenAnswerKey(doc, 'b')).toBe('page:earlier');
    expect(hiddenAnswerKey(doc, 'a1')).toBeUndefined();
  });
});

describe('comparing registers', () => {
  test('registers projecting the same rows are the same, however they were built', () => {
    expect(sameRegister(register(), register())).toBe(true);
  });
  test('any row, entry or answer that differs is a different register', () => {
    const changes: ((next: ReadingRegister) => void)[] = [
      next => next.opening.push('c'),
      next => next.remaining.pop(),
      next => (next.sectionId = 's'),
      next => (next.slips[0]!.holderId = null),
      next => (next.slips[0]!.gist[0]!.entryId = 'other'),
      next => (next.slips[0]!.facts[0]!.name = 'month'),
      next => (next.slips[0]!.passages = []),
      next => next.slips[0]!.relations.push('r2'),
      next => (next.disagreements[0]!.questions[0]!.holders = []),
      next => (next.disagreements[0]!.answers[0]!.entryId = 'e'),
      next => (next.disagreements[0]!.criterion = 'd'),
      next => next.slips.pop(),
    ];
    for (const change of changes) {
      const next = register();
      change(next);
      expect(sameRegister(register(), next)).toBe(false);
    }
  });
});
