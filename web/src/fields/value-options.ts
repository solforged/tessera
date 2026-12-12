import type { FieldDefinition } from '../api/types';
import { parseTaskDate } from '../tasks/date-input';

/** Options of one field compare by name as the core matches a written value to them: trimmed and caseless. */
export function optionKey(text: string): string {
  return text.trim().toLowerCase();
}

/**
 * Why an option name is refused: blank, or already an option of the same field. An option keeps its own name however
 * its case or spacing changes, so naming `exceptId` again, even among existing twins, is never a collision.
 */
export function optionNameProblem(
  name: string,
  options: readonly { id: string; text: string }[],
  exceptId?: string,
): string | null {
  const key = optionKey(name);
  if (!key) return 'An option needs a name.';
  if (exceptId && options.some(option => option.id === exceptId && optionKey(option.text) === key)) return null;
  const twin = options.find(option => option.id !== exceptId && optionKey(option.text) === key);
  return twin ? `An option named ${twin.text.trim()} already exists.` : null;
}

export type ChoiceRow =
  | {
      kind: 'option';
      option: FieldDefinition['options'][number];
      /** Set when other options share this one's name: its place among them, in the field's own order. */
      duplicate?: { place: number; count: number };
    }
  | { kind: 'create'; text: string }
  | { kind: 'clear' };

/**
 * A typed name leads with the options that have it and, among them, the `current` option, so Enter on a name keeps the
 * written option rather than moving to a twin that reads the same.
 */
export function choiceRows(options: FieldDefinition['options'], query: string, current?: string): ChoiceRow[] {
  const text = query.trim(),
    needle = optionKey(text);
  const sharing = new Map<string, number>();
  for (const option of options) {
    const key = optionKey(option.text);
    sharing.set(key, (sharing.get(key) ?? 0) + 1);
  }
  const seen = new Map<string, number>();
  const rows = options.map(option => {
    const key = optionKey(option.text);
    const place = (seen.get(key) ?? 0) + 1;
    seen.set(key, place);
    const count = sharing.get(key)!;
    return { kind: 'option' as const, option, ...(key && count > 1 ? { duplicate: { place, count } } : {}) };
  });
  const rank = (row: (typeof rows)[number]) =>
    !needle || optionKey(row.option.text) !== needle ? 2 : row.option.id === current ? 0 : 1;
  const matches = rows.filter(row => row.option.text.toLowerCase().includes(needle)).sort((a, b) => rank(a) - rank(b));
  return [
    ...matches,
    ...(text && !rows.some(row => optionKey(row.option.text) === needle) ? [{ kind: 'create' as const, text }] : []),
    { kind: 'clear' },
  ];
}

/** Valid partial field readings, without expanding them into an invented day. */
export function partialFieldDate(input: string): string | null {
  const text = input.trim();
  if (/^\d{1,4}$/.test(text) && Number(text) >= 1) return text;
  if (/^\d{4}-(0[1-9]|1[0-2])$/.test(text) && Number(text.slice(0, 4)) >= 1) return text;
  return null;
}

export function hasValueEditor(field: FieldDefinition | undefined, text: string, contextDate: string): boolean {
  if (field?.kind === 'choice' || field?.kind === 'instance') return true;
  if (field?.kind !== 'date') return false;
  const parsed = parseTaskDate(text, contextDate);
  return partialFieldDate(text) !== null || (parsed.ok && parsed.time === null);
}
