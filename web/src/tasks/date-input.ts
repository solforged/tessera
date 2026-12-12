import { parseTaskDate } from '../model/tasks';

export { parseTaskDate };

const filterDateHint = 'Use today, a signed number of days such as -30d, or a date such as 2026-10-31.';

/**
 * Why a typed date-filter value would be refused, or null when it is acceptable: today, a signed day count,
 * a bare year, a year and month, or a real calendar date. Mirrors the core grammar so a bad value is
 * corrected in the picker instead of failing when the view is saved.
 */
export function filterDateError(input: string): string | null {
  const text = input.trim();
  if (!text) return null;
  if (text === 'today') return null;
  const days = /^[+-](\d+)d$/.exec(text);
  if (days) {
    // The farthest reachable day from either end of the calendar bounds the count.
    return parseTaskDate(`+${days[1]}d`, '0001-01-01').ok ? null : 'Choose a date from 0001-01-01 to 9999-12-31.';
  }
  if (/^\d{1,4}$/.test(text)) return Number(text) > 0 ? null : 'Years run from 1 to 9999.';
  const month = /^(\d{4})-(\d{2})$/.exec(text);
  if (month) {
    if (Number(month[1]) < 1) return 'Years run from 1 to 9999.';
    return Number(month[2]) >= 1 && Number(month[2]) <= 12 ? null : 'Months run from 01 to 12.';
  }
  if (/^\d{4}-\d{2}-\d{2}$/.test(text)) {
    return parseTaskDate(text, '2000-01-01').ok ? null : `“${text}” is not a calendar date.`;
  }
  return filterDateHint;
}
