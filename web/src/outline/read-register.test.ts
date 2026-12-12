import { describe, expect, test } from 'bun:test';
import { sameRegister } from './read-register';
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
