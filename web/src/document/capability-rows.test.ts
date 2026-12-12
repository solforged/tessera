import { describe, expect, test } from 'bun:test';
import { CapabilityRows } from './capability-rows';
import type { BlockState } from './contract';

type Facts = NonNullable<Parameters<CapabilityRows['sync']>[1]>;
const row = (changes: Partial<Facts> = {}): Facts => ({
  text: 'plain',
  question: null,
  quote: null,
  task: null,
  project: null,
  manual_types: [],
  ...changes,
});
const task = {} as NonNullable<BlockState['task']>;
const project = {} as NonNullable<BlockState['project']>;

describe('capability rows', () => {
  test('a row is listed while it holds the capability, and unlisted once it loses it or goes', () => {
    const rows = new CapabilityRows('page');
    rows.sync('a', row({ task }));
    rows.sync('b', row({ project, manual_types: ['Person'] }));
    expect(rows.ids('task')).toEqual(['a']);
    expect(rows.ids('project')).toEqual(['b']);
    expect(rows.ids('manual')).toEqual(['b']);
    rows.sync('a', row());
    expect(rows.ids('task')).toEqual([]);
    rows.sync('b', undefined);
    expect([rows.ids('project'), rows.ids('manual')]).toEqual([[], []]);
  });
  test('only a row whose whole text is one reference has the shape of a field entry', () => {
    const rows = new CapabilityRows('page');
    ['[[gist]]', '  [[year|Year]] ', 'see [[gist]]', '[[a]] and more', '', 'plain'].forEach((text, index) =>
      rows.sync(`r${index}`, row({ text })),
    );
    expect(rows.ids('entry')).toEqual(['r0', 'r1']);
    rows.sync('r0', row({ text: 'now prose' }));
    rows.sync('r2', row({ text: '[[gist]]' }));
    expect(rows.ids('entry')).toEqual(['r1', 'r2']);
  });
  test('the page itself is no row', () => {
    const rows = new CapabilityRows('page');
    rows.sync('page', row({ task, project, manual_types: ['Person'], text: '[[gist]]' }));
    for (const kind of ['task', 'project', 'manual', 'entry'] as const) expect(rows.ids(kind)).toEqual([]);
  });
  test('typing in a listed row leaves its list as it was', () => {
    const rows = new CapabilityRows('page');
    rows.sync('a', row({ task, text: 'one' }));
    const before = rows.ids('task');
    rows.sync('a', row({ task, text: 'one more' }));
    expect(rows.ids('task')).toBe(before);
  });
});
