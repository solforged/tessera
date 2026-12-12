import { describe, expect, test } from 'bun:test';
import type { Citation, Passage } from '../api/types';
import {
  adoptPlace,
  citationRange,
  matchRanges,
  openingPoint,
  passageSegments,
  recallPlace,
  rememberPlace,
  selectedPassages,
  sendingPlace,
} from './passages';

function fakeStorage(fail = false) {
  const values = new Map<string, string>();
  return {
    values,
    getItem: (key: string) => {
      if (fail) throw new Error('denied');
      return values.get(key) ?? null;
    },
    setItem: (key: string, value: string) => {
      if (fail) throw new Error('denied');
      values.set(key, value);
    },
  };
}
const position = (ordinal: number, updated_at: number, snapshot_id = 's1') => ({
  snapshot_id,
  passage_ordinal: ordinal,
  updated_at,
});

describe('reading place refinement', () => {
  test('recalls the character only for the exact acknowledged position', () => {
    const storage = fakeStorage();
    rememberPlace('s1', { ordinal: 76, character: 985 }, position(76, 100), storage);
    expect(recallPlace('s1', position(76, 100), storage)).toBe(985);
    expect(recallPlace('s1', position(76, 101), storage)).toBeUndefined();
    expect(recallPlace('s1', position(77, 100), storage)).toBeUndefined();
    expect(recallPlace('s2', position(76, 100, 's2'), storage)).toBeUndefined();
    expect(recallPlace('s1', null, storage)).toBeUndefined();
  });
  test('ignores a stale acknowledgement and an unmatched one', () => {
    const storage = fakeStorage();
    rememberPlace('s1', { ordinal: 80, character: 5 }, position(80, 200), storage);
    rememberPlace('s1', { ordinal: 76, character: 985 }, position(76, 100), storage);
    rememberPlace('s1', { ordinal: 76, character: 985 }, position(75, 300), storage);
    expect(recallPlace('s1', position(80, 200), storage)).toBe(5);
    rememberPlace('s1', { ordinal: 81 }, position(81, 300), storage);
    expect(recallPlace('s1', position(80, 200), storage)).toBeUndefined();
    expect(recallPlace('s1', position(81, 300), storage)).toBeUndefined();
  });
  test('survives unavailable or corrupt storage', () => {
    expect(() => rememberPlace('s1', { ordinal: 1, character: 2 }, position(1, 1), fakeStorage(true))).not.toThrow();
    expect(recallPlace('s1', position(1, 1), fakeStorage(true))).toBeUndefined();
    const storage = fakeStorage();
    storage.values.set('tessera.reader.place.s1', '{nope');
    expect(recallPlace('s1', position(1, 1), storage)).toBeUndefined();
    storage.values.set('tessera.reader.place.s1', JSON.stringify({ ordinal: 1, updatedAt: 1, character: -4 }));
    expect(recallPlace('s1', position(1, 1), storage)).toBeUndefined();
  });
  test('adopts only the exact write that was cut off before its acknowledgement', () => {
    const storage = fakeStorage();
    // An ordinary stale acknowledged record is never revived by a pane.
    rememberPlace('s1', { ordinal: 67, character: 1042 }, position(67, 50), storage);
    adoptPlace('s1', { ordinal: 76, character: 985 }, position(76, 100), storage);
    expect(recallPlace('s1', position(76, 100), storage)).toBeUndefined();
    adoptPlace('s1', { ordinal: 67, character: 1042 }, position(67, 50), storage);
    expect(recallPlace('s1', position(67, 50), storage)).toBe(1042);
    // A reload cuts off the reply to a later write.
    sendingPlace('s1', { ordinal: 76, character: 985 }, storage);
    adoptPlace('s1', { ordinal: 76, character: 40 }, position(76, 100), storage);
    adoptPlace('s1', { ordinal: 75, character: 985 }, position(75, 100), storage);
    expect(recallPlace('s1', position(76, 100), storage)).toBeUndefined();
    adoptPlace('s1', { ordinal: 76, character: 985 }, position(76, 100), storage);
    expect(recallPlace('s1', position(76, 100), storage)).toBe(985);
    expect(recallPlace('s1', position(76, 900), storage)).toBeUndefined();
  });
  test('a pending write is not shadowed by a late reply for another passage', () => {
    const storage = fakeStorage();
    sendingPlace('s1', { ordinal: 80, character: 7 }, storage);
    rememberPlace('s1', { ordinal: 76, character: 985 }, position(76, 100), storage);
    rememberPlace('s1', { ordinal: 80, character: 7 }, position(80, 120), storage);
    expect(recallPlace('s1', position(80, 120), storage)).toBe(7);
    expect(recallPlace('s1', position(76, 100), storage)).toBeUndefined();
  });
  test('a late reply for the same passage but another character cannot replace a newer pending write', () => {
    const storage = fakeStorage();
    sendingPlace('s1', { ordinal: 76, character: 985 }, storage);
    rememberPlace('s1', { ordinal: 76, character: 40 }, position(76, 100), storage);
    expect(recallPlace('s1', position(76, 100), storage)).toBeUndefined();
    rememberPlace('s1', { ordinal: 76, character: 985 }, position(76, 120), storage);
    expect(recallPlace('s1', position(76, 120), storage)).toBe(985);
  });
  test('opens on the pane view, else the matching refinement, never over a newer remote position', () => {
    const storage = fakeStorage();
    rememberPlace('s1', { ordinal: 76, character: 985 }, position(76, 100), storage);
    expect(openingPoint({ ordinal: -1, offset: 0 }, 's1', position(76, 100), storage)).toEqual({
      ordinal: 76,
      offset: 0,
      character: 985,
    });
    expect(openingPoint({ ordinal: -1, offset: 0 }, 's1', position(76, 900), storage)).toEqual({
      ordinal: 76,
      offset: 0,
    });
    expect(openingPoint({ ordinal: -1, offset: 0 }, 's1', position(3, 100, 's2'), storage)).toEqual({
      ordinal: 0,
      offset: 0,
    });
    expect(openingPoint({ ordinal: 12, offset: -4 }, 's1', position(76, 100), storage)).toEqual({
      ordinal: 12,
      offset: -4,
    });
    expect(openingPoint({ ordinal: 12, offset: 0, character: 3.5 }, 's1', null, storage).character).toBeUndefined();
    expect(openingPoint({ ordinal: 12, offset: 0, character: 40 }, 's1', null, storage).character).toBe(40);
  });
});

const passages: Passage[] = ['First 😀 passage', 'Middle marked text', 'Final passage'].map((text, ordinal) => ({
  id: `p${ordinal}`,
  ordinal,
  text,
  kind: 'paragraph',
  level: null,
  locator: `chapter#${ordinal}`,
  anchor: null,
  resource: null,
  marks: [],
  start: 0,
}));
const citation: Citation = {
  id: 'c1',
  block_id: 'block',
  source_id: 'source',
  snapshot_id: 'snapshot',
  start: { passage_id: 'p0', offset: 6 },
  end: { passage_id: 'p2', offset: 5 },
  quote: '😀 passage\n\nMiddle marked text\n\nFinal',
  locator: 'chapter#0',
  ordinal: 0,
  triage: null,
  color: null,
};

describe('reader selection', () => {
  test('normalizes backwards cross-passage selections and UTF-16 offsets', () => {
    expect(selectedPassages(citation.end, citation.start, [...passages].reverse())).toEqual({
      start: citation.start,
      end: citation.end,
      first: 0,
      last: 2,
      quote: citation.quote,
      locator: citation.locator,
    });
  });
  test('slices both offsets in a single passage', () => {
    expect(selectedPassages({ passage_id: 'p0', offset: 8 }, { passage_id: 'p0', offset: 6 }, passages)?.quote).toBe(
      '😀',
    );
  });
  test('rejects whitespace between passage boundaries', () => {
    expect(
      selectedPassages(
        { passage_id: 'p0', offset: passages[0]!.text.length },
        { passage_id: 'p1', offset: 0 },
        passages,
      ),
    ).toBeNull();
  });
  test('rejects collapsed, missing, invalid and incomplete selections', () => {
    expect(selectedPassages(citation.start, citation.start, passages)).toBeNull();
    expect(selectedPassages(citation.start, { passage_id: 'missing', offset: 0 }, passages)).toBeNull();
    expect(selectedPassages(citation.start, { passage_id: 'p0', offset: 500 }, passages)).toBeNull();
    expect(selectedPassages(citation.start, citation.end, [passages[0]!, passages[2]!])).toBeNull();
  });
  test('snaps a mid-word start to the word start', () => {
    const result = selectedPassages({ passage_id: 'p1', offset: 3 }, { passage_id: 'p1', offset: 13 }, passages)!;
    expect([result.quote, result.start.offset, result.end.offset]).toEqual(['Middle marked', 0, 13]);
  });
  test('snaps a mid-word end to the word end', () => {
    const result = selectedPassages({ passage_id: 'p1', offset: 7 }, { passage_id: 'p1', offset: 10 }, passages)!;
    expect([result.quote, result.start.offset, result.end.offset]).toEqual(['marked', 7, 13]);
  });
  test('trims leading comma and trailing edge punctuation after snapping', () => {
    const values = [{ ...passages[0]!, text: ', whose life;:  ' }];
    const result = selectedPassages({ passage_id: 'p0', offset: 0 }, { passage_id: 'p0', offset: 15 }, values)!;
    expect([result.quote, result.start.offset, result.end.offset]).toEqual(['whose life', 2, 12]);
  });
  test('rejects selections containing only punctuation', () => {
    const values = [{ ...passages[0]!, text: ',;: …!?' }];
    expect(selectedPassages({ passage_id: 'p0', offset: 0 }, { passage_id: 'p0', offset: 7 }, values)).toBeNull();
  });
  test('snaps Unicode letters, digits and apostrophes in either direction', () => {
    const text = '東京42 l’homme d’Ávila 𐐀𐐁';
    const values = [{ ...passages[0]!, text }];
    expect(selectedPassages({ passage_id: 'p0', offset: 10 }, { passage_id: 'p0', offset: 2 }, values)?.quote).toBe(
      '東京42 l’homme',
    );
    const result = selectedPassages(
      { passage_id: 'p0', offset: text.length - 3 },
      { passage_id: 'p0', offset: text.length - 1 },
      values,
    )!;
    expect([result.quote, result.start.offset, result.end.offset]).toEqual(['𐐀𐐁', text.length - 4, text.length]);
  });
  test('trims empty edge passages and updates the locator and ordinals', () => {
    const values = passages.map((passage, index) => ({ ...passage, text: index === 1 ? '  Middle:  ' : ',; ' }));
    const result = selectedPassages({ passage_id: 'p0', offset: 0 }, { passage_id: 'p2', offset: 3 }, values)!;
    expect(result).toEqual({
      start: { passage_id: 'p1', offset: 2 },
      end: { passage_id: 'p1', offset: 8 },
      first: 1,
      last: 1,
      quote: 'Middle',
      locator: 'chapter#1',
    });
  });
  test('omits absorbed headings from a visible cross-chapter quotation', () => {
    const result = selectedPassages(citation.start, citation.end, passages, new Set([1]))!;
    expect(result.quote).toBe('😀 passage\n\nFinal');
    expect(result.blockedReason).toBeTruthy();
    expect([result.start, result.end, result.first, result.last]).toEqual([citation.start, citation.end, 0, 2]);
  });
  test('does not treat an unloaded passage as an absorbed heading', () => {
    expect(selectedPassages(citation.start, citation.end, [passages[0]!, passages[2]!], new Set([1]))).toBeNull();
    expect(selectedPassages(citation.start, citation.end, passages, new Set([0]))).toBeNull();
  });
});

describe('reader highlight ranges', () => {
  const ordinals = new Map(passages.map(passage => [passage.id, passage.ordinal]));
  test('clips multi-passage endpoints and covers the middle', () => {
    expect(
      passages.map(passage => {
        const range = citationRange(passage, citation, ordinals)!;
        return [range.start, range.end];
      }),
    ).toEqual([
      [6, 16],
      [0, 18],
      [0, 5],
    ]);
    expect(citationRange(passages[0]!, citation, new Map())).toBeNull();
    expect(citationRange({ ...passages[0]!, ordinal: 3 }, citation, ordinals)).toBeNull();
  });
  test('does not duplicate text when mark and tint ranges cross', () => {
    const passage: Passage = {
      ...passages[0]!,
      marks: [
        { start: 0, end: 8, kind: { kind: 'strong' } },
        { start: 7, end: 12, kind: { kind: 'emphasis' } },
      ],
    };
    const segments = passageSegments(passage, [citationRange(passage, citation, ordinals)!], citation.id);
    expect(segments.map(segment => segment.text).join('')).toBe(passage.text);
    expect(segments.map(segment => [segment.start, segment.end])).toEqual([
      [0, 6],
      [6, 7],
      [7, 8],
      [8, 12],
      [12, 16],
    ]);
    expect(segments[2]!.marks.map(mark => mark.kind.kind)).toEqual(['strong', 'emphasis']);
    expect(
      segments
        .filter(segment => segment.flash)
        .map(segment => segment.text)
        .join(''),
    ).toBe('😀 passage');
  });
  test('keeps overlapping citation identities and ignores empty ranges', () => {
    const other = {
      ...citation,
      id: 'c2',
      start: { passage_id: 'p0', offset: 8 },
      end: { passage_id: 'p0', offset: 12 },
    };
    const ranges = [citationRange(passages[0]!, citation, ordinals)!, citationRange(passages[0]!, other, ordinals)!];
    expect(
      passageSegments(passages[0]!, ranges, null)
        .find(segment => segment.start === 8)
        ?.citations.map(value => value.id),
    ).toEqual(['c1', 'c2']);
    expect(citationRange(passages[0]!, { ...citation, end: citation.start }, ordinals)).toBeNull();
  });
});

describe('search match ranges', () => {
  const words = Array.from({ length: 40 }, (_, index) => `w${index}`).join(' ');
  const parts = (...values: [string, boolean?][]) => values.map(([text, match]) => ({ text, match: !!match }));
  test('places a match in its window, not at the word elsewhere in the passage', () => {
    const text = `😀 İ fruition. ${words} and fruition more ${words}`;
    const found = matchRanges(text, parts([' … w39 and ' + '', false], ['fruition', true], [' more w0 w1 … ', false]));
    expect(found).toHaveLength(1);
    expect(text.slice(found[0]!.start, found[0]!.end)).toBe('fruition');
    expect(found[0]!.start).toBe(text.lastIndexOf('fruition'));
  });
  test('reads every match of a whole short passage', () => {
    const text = 'the cat and the dog';
    expect(matchRanges(text, parts(['the', true], [' cat and ', false], ['the', true], [' dog', false]))).toEqual([
      { start: 0, end: 3 },
      { start: 12, end: 15 },
    ]);
  });
  test('finds nothing when the window is not in the text', () => {
    expect(matchRanges('abc', parts(['xyz', true]))).toEqual([]);
  });
  test('marks a found match without making it a highlight', () => {
    const passage = passages[1]!;
    const segments = passageSegments(passage, [], null, { passageId: passage.id, start: 7, end: 13 });
    expect(segments.filter(segment => segment.found).map(segment => segment.text)).toEqual(['marked']);
    expect(segments.every(segment => segment.citations.length === 0 && !segment.flash)).toBe(true);
    expect(
      passageSegments(passages[0]!, [], null, { passageId: passage.id, start: 7, end: 13 }).some(s => s.found),
    ).toBe(false);
  });
});
