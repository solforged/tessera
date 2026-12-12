import 'fake-indexeddb/auto';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { ulid } from 'ulid';
import { createApi } from '../api/client';
import { freePort, startService, type WorkshopService } from '../testing/service';
import type { Operation } from '../api/types';
import type { DocumentChange, Edit, PageDocument, RowRange } from './contract';
import { createWorkshopClient } from '../workflows/workshop';
import type { Workshop } from '../workflows/workshop';
import { outlineDrop } from '../outline/drag';
import { rowRangeIds } from '../outline/selection';
import { selectionRoots, visibleIds } from '../outline/visibility';

const port = freePort();
const baseUrl = `http://127.0.0.1:${port}`;
const api = createApi(baseUrl);
const clients: Workshop[] = [];
let service: WorkshopService | undefined;
let workshopId: string;
// Real service startup and document loading cannot be driven by fake timers.
const eventually = async (predicate: () => boolean, message: string) => {
  const deadline = Date.now() + 5000;
  while (!predicate()) {
    if (Date.now() > deadline) throw new Error(message);
    await Bun.sleep(10);
  }
};

beforeAll(async () => {
  service = await startService({ name: 'outline-structure-tests', port });
  workshopId = service.workshopId;
}, 60000);
afterAll(async () => {
  for (const instance of clients) await instance.dispose();
  await service?.stop();
});

async function fixture(extra: [string, string][] = []) {
  const instance = createWorkshopClient({
    baseUrl,
    sessionId: ulid(),
    workshopId,
    databaseName: 'tessera-outline-structure-tests',
  });
  clients.push(instance);
  await instance.ready;
  const blocks = [
    ['A', 'page'],
    ['A1', 'A'],
    ['A2', 'A'],
    ['A2a', 'A2'],
    ['A3', 'A'],
    ['B', 'page'],
    ['B1', 'B'],
    ['C', 'page'],
    ['D', 'page'],
    ...extra,
  ];
  const ids: Record<string, string> = { page: ulid() };
  for (const [name] of blocks) ids[name!] = ulid();
  const operations: Operation[] = [{ op: 'create_page', id: ids.page!, title: `Structure ${ids.page}` }];
  const previous: Record<string, string> = {};
  for (const [name, parent] of blocks) {
    const id = ids[name!]!;
    operations.push({
      op: 'insert',
      id,
      parent_id: ids[parent!]!,
      after: previous[parent!] ?? null,
      text: name!,
      heading: null,
    });
    previous[parent!] = id;
  }
  await api.submit({ actor: { kind: 'person' }, operations });
  const doc = instance.open(ids.page!);
  await eventually(() => doc.status() === 'ready', 'Structure page did not open.');
  return { doc, instance, ids };
}
const tree = (doc: PageDocument) =>
  Array.from({ length: doc.outline.size() }, (_, index) => {
    const id = doc.outline.idAt(index);
    return { id, parentId: doc.outline.parentOf(id), depth: doc.outline.depth(id) };
  });

describe('outline structural boundaries', () => {
  test.each([
    { kind: 'indent', ids: ['A1'] },
    { kind: 'indent', ids: ['A1', 'A2', 'A2a'] },
    { kind: 'outdent', ids: ['B'] },
    { kind: 'move', ids: ['A1'], direction: 'up' },
    { kind: 'move', ids: ['A3'], direction: 'down' },
  ] satisfies Edit[])('boundary $kind is a silent no-op without history', async edit => {
    const { doc, instance, ids } = await fixture();
    const before = tree(doc);
    expect(doc.edit({ ...edit, ids: edit.ids.map(id => ids[id]!) }).ok).toBe(true);
    expect(tree(doc)).toEqual(before);
    expect(instance.queuedChanges()).toBe(0);
    expect(doc.canUndo()).toBe(false);
  });

  test.each([
    { kind: 'indent', ids: ['B'], zoomRoot: 'B' },
    { kind: 'outdent', ids: ['B'], zoomRoot: 'B' },
    { kind: 'move', ids: ['B'], direction: 'up', zoomRoot: 'B' },
    { kind: 'move', ids: ['B'], direction: 'down', zoomRoot: 'B' },
    { kind: 'outdent', ids: ['A1', 'A2', 'A2a'], zoomRoot: 'A' },
    { kind: 'indent', ids: ['C'], zoomRoot: 'A' },
  ] satisfies Edit[])('zoom bounds $kind without changing hidden structure', async edit => {
    const { doc, instance, ids } = await fixture();
    const before = tree(doc);
    expect(doc.edit({ ...edit, ids: edit.ids.map(id => ids[id]!), zoomRoot: ids[edit.zoomRoot]! }).ok).toBe(true);
    expect(tree(doc)).toEqual(before);
    expect(instance.queuedChanges()).toBe(0);
    expect(doc.canUndo()).toBe(false);
  });

  test.each(['A', 'A2'])('insert below zoom root %s edits its first child and round-trips', async name => {
    const { doc, instance, ids } = await fixture();
    const root = ids[name]!;
    const before = tree(doc);
    const result = doc.edit({ kind: 'insert', parentId: doc.outline.parentOf(root), after: root, zoomRoot: root });
    if (!result.ok) throw new Error(result.reason);
    const id = result.created[0]!;
    expect(result.caret).toEqual({ id, offset: 0 });
    expect(visibleIds(doc, root, new Set(), false).slice(0, 2)).toEqual([root, id]);
    doc.undo();
    expect(tree(doc)).toEqual(before);
    expect(doc.redo()).toEqual(result.caret);
    await instance.flush();
    expect((await api.block(id)).parent_id).toBe(root);
  });

  test('zoomed insertion rejects outside parents and sibling anchors without history', async () => {
    const { doc, instance, ids } = await fixture();
    const before = tree(doc);
    for (const [parentId, after] of [
      [ids.page!, null],
      [ids.B!, ids.B1!],
      [ids.A!, ids.B!],
    ] as const)
      expect(doc.edit({ kind: 'insert', parentId, after, zoomRoot: ids.A! }).ok).toBe(false);
    expect(tree(doc)).toEqual(before);
    expect(instance.queuedChanges()).toBe(0);
    expect(doc.canUndo()).toBe(false);
  });

  test('zoomed nested outdent keeps following siblings and round-trips exact structure', async () => {
    const { doc, instance, ids } = await fixture();
    const before = tree(doc);
    expect(doc.edit({ kind: 'outdent', ids: [ids.A2a!], zoomRoot: ids.A! }).ok).toBe(true);
    expect(doc.outline.children(ids.A!)).toEqual([ids.A1!, ids.A2!, ids.A2a!, ids.A3!]);
    const after = tree(doc);
    await instance.flush();
    expect(
      (await api.page(ids.page!)).rows.map(row => ({
        id: row.block.id,
        parentId: row.block.parent_id,
        depth: row.depth,
      })),
    ).toEqual(after);
    doc.undo();
    expect(tree(doc)).toEqual(before);
    await instance.flush();
    expect(
      (await api.page(ids.page!)).rows.map(row => ({
        id: row.block.id,
        parentId: row.block.parent_id,
        depth: row.depth,
      })),
    ).toEqual(before);
    doc.redo();
    expect(tree(doc)).toEqual(after);
    await instance.flush();
    expect(
      (await api.page(ids.page!)).rows.map(row => ({
        id: row.block.id,
        parentId: row.block.parent_id,
        depth: row.depth,
      })),
    ).toEqual(after);
  });

  test.each([
    { anchor: 'A2a', head: 'A3' },
    { anchor: 'A3', head: 'A2a' },
  ])('mixed-depth outdent keeps only the selected subtrees from $anchor to $head', async ({ anchor, head }) => {
    const { doc, instance, ids } = await fixture([
      ['A3a', 'A3'],
      ['A4', 'A'],
      ['A5', 'A'],
    ]);
    const before = tree(doc);
    const rows = (range: RowRange) => {
      const visible = visibleIds(doc, null, new Set(), false);
      return rowRangeIds(visible, new Map(visible.map((id, i) => [id, i])), range);
    };
    const range = { anchor: ids[anchor]!, head: ids[head]! };
    const selection = { ...range, ids: rows(range) };
    const at = { id: range.head, offset: 0, selection };
    expect(doc.edit({ kind: 'outdent', ids: selectionRoots(doc, selection.ids) }, at).ok).toBe(true);
    expect(doc.outline.parentOf(ids.A2a!)).toBe(ids.A!);
    expect(doc.outline.parentOf(ids.A3!)).toBe(ids.page!);
    expect(rows(selection)).toEqual([ids.A2a!, ids.A3!]);
    expect(rows(range)).toEqual([ids.A2a!, ids.A4!, ids.A5!, ids.A3!]);
    const after = tree(doc);
    await instance.flush();
    expect(
      (await api.page(ids.page!)).rows.map(row => ({
        id: row.block.id,
        parentId: row.block.parent_id,
        depth: row.depth,
      })),
    ).toEqual(after);
    expect(doc.undo()?.selection).toMatchObject(range);
    await instance.flush();
    expect(tree(doc)).toEqual(before);
    const redone = doc.redo()!;
    await instance.flush();
    expect(tree(doc)).toEqual(after);
    expect(redone.selection).toMatchObject(range);
    const targets = selectionRoots(doc, rows(redone.selection!));
    expect(doc.edit({ kind: 'delete', ids: targets }, redone).ok).toBe(true);
    await instance.flush();
    const removed = new Set([ids.A2a, ids.A3, ids.A3a]);
    expect((await api.page(ids.page!)).rows.map(row => row.block.id)).toEqual(
      after.filter(row => !removed.has(row.id)).map(row => row.id),
    );
    expect(rows(doc.undo()!.selection!)).toEqual([ids.A2a!, ids.A3!]);
    expect(tree(doc)).toEqual(after);
  });

  test('mixed-parent move is a no-op without a failed command or history', async () => {
    const { doc, instance, ids } = await fixture();
    const before = tree(doc);
    for (const direction of ['up', 'down'] as const)
      expect(doc.edit({ kind: 'move', ids: [ids.A2a!, ids.A3!], direction }).ok).toBe(true);
    expect(tree(doc)).toEqual(before);
    expect(instance.queuedChanges()).toBe(0);
    expect(doc.canUndo()).toBe(false);
  });

  test('move to page appends selected subtrees with one exact cross-page undo and redo', async () => {
    const { doc, instance, ids } = await fixture();
    const before = tree(doc);
    const target = ulid(),
      destination = ulid();
    await api.submit({
      actor: { kind: 'person' },
      operations: [
        { op: 'create_page', id: target, title: `Move target ${target}` },
        { op: 'insert', id: destination, parent_id: target, after: null, text: 'Destination', heading: null },
      ],
    });
    const change = doc.rememberChange(await instance.moveBlocks([ids.A2!, ids.A2a!, ids.B!], target));
    const moved = (await api.page(target)).rows.map(row => ({ id: row.block.id, parent: row.block.parent_id }));
    expect(moved).toEqual([
      { id: destination, parent: target },
      { id: ids.A2!, parent: target },
      { id: ids.A2a!, parent: ids.A2! },
      { id: ids.B!, parent: target },
      { id: ids.B1!, parent: ids.B! },
    ]);
    await change.undo();
    expect(
      (await api.page(ids.page!)).rows.map(row => ({
        id: row.block.id,
        parentId: row.block.parent_id,
        depth: row.depth,
      })),
    ).toEqual(before);
    expect((await api.page(target)).rows.map(row => row.block.id)).toEqual([destination]);
    await change.redo();
    expect((await api.page(target)).rows.map(row => ({ id: row.block.id, parent: row.block.parent_id }))).toEqual(
      moved,
    );
  });

  test.each([{ keys: ['undo'] }, { keys: ['undo', 'redo'] }, { keys: ['undo', 'redo', 'undo'] }] satisfies {
    keys: ('undo' | 'redo')[];
  }[])('pending cross-page history preserves earlier text and replays $keys in order', async ({ keys }) => {
    const { doc, instance, ids } = await fixture();
    expect(doc.edit({ kind: 'text', id: ids.D!, text: 'Earlier survivor typing' }).ok).toBe(true);
    await instance.flush();
    const before = tree(doc);
    const target = ulid(),
      destination = ulid();
    await api.submit({
      actor: { kind: 'person' },
      operations: [
        { op: 'create_page', id: target, title: `Pending move ${target}` },
        { op: 'insert', id: destination, parent_id: target, after: null, text: 'Destination', heading: null },
      ],
    });
    doc.rememberChange(instance.moveBlocks([ids.A2!, ids.B!], target));
    for (const key of keys) doc[key]();
    await doc.flush();
    expect((await api.block(ids.D!)).text).toBe('Earlier survivor typing');
    const moved = keys.at(-1) === 'redo';
    expect((await api.page(target)).rows.map(row => row.block.id)).toEqual(
      moved ? [destination, ids.A2!, ids.A2a!, ids.B!, ids.B1!] : [destination],
    );
    if (!moved) expect(tree(doc)).toEqual(before);
  });

  test('a refused pending move removes only its own history boundary', async () => {
    const { doc, instance, ids } = await fixture();
    expect(doc.edit({ kind: 'text', id: ids.D!, text: 'Earlier survivor typing' }).ok).toBe(true);
    await instance.flush();
    const pending = Promise.withResolvers<DocumentChange>();
    doc.rememberChange(pending.promise);
    doc.undo();
    const drained = doc.flush();
    pending.reject(new Error('Move refused'));
    await expect(drained).rejects.toThrow('Move refused');
    expect(doc.block(ids.D!)?.text).toBe('Earlier survivor typing');
    doc.undo();
    await doc.flush();
    expect((await api.block(ids.D!)).text).toBe('D');
  });

  test('a child drop moves selected roots with their subtrees in one undo step', async () => {
    const { doc, instance, ids } = await fixture();
    const before = tree(doc);
    const moved = selectionRoots(doc, [ids.B!, ids.B1!, ids.C!]);
    const destination = outlineDrop(doc.outline, ids.page!, moved, ids.A!, 1, false);
    expect(destination).toMatchObject({ parentId: ids.A!, after: null, depth: 1, edge: 'child' });
    if (!destination) throw new Error('The child drop was rejected.');
    expect(doc.edit({ kind: 'moveTo', ids: moved, parentId: destination.parentId, after: destination.after }).ok).toBe(
      true,
    );
    expect(doc.outline.children(ids.A!)).toEqual([ids.B!, ids.C!, ids.A1!, ids.A2!, ids.A3!]);
    expect(doc.outline.children(ids.B!)).toEqual([ids.B1!]);
    expect(doc.block(ids.B!)?.text).toBe('B');
    expect(doc.block(ids.B1!)?.text).toBe('B1');
    const after = tree(doc);
    await instance.flush();
    expect(
      (await api.page(ids.page!)).rows.map(row => ({
        id: row.block.id,
        parentId: row.block.parent_id,
        depth: row.depth,
      })),
    ).toEqual(after);
    doc.undo();
    expect(tree(doc)).toEqual(before);
    expect(doc.canUndo()).toBe(false);
    await instance.flush();
    expect(
      (await api.page(ids.page!)).rows.map(row => ({
        id: row.block.id,
        parentId: row.block.parent_id,
        depth: row.depth,
      })),
    ).toEqual(before);
    doc.redo();
    expect(tree(doc)).toEqual(after);
  });

  test('drop targets reject moved descendants and stay within the zoom boundary', async () => {
    const { doc, ids } = await fixture();
    const before = tree(doc);
    expect(outlineDrop(doc.outline, ids.page!, [ids.A!], ids.A!, 0, true)).toBeNull();
    expect(outlineDrop(doc.outline, ids.page!, [ids.A!], ids.A2a!, 2, false)).toBeNull();
    expect(outlineDrop(doc.outline, ids.page!, [ids.A2!], ids.A2a!, 1, true)).toBeNull();
    expect(outlineDrop(doc.outline, ids.page!, [ids.A2a!], ids.B!, 0, false, ids.A!)).toBeNull();
    expect(outlineDrop(doc.outline, ids.page!, [ids.B!], ids.A1!, 1, true, ids.A!)).toBeNull();
    expect(outlineDrop(doc.outline, ids.page!, [ids.A!], ids.A1!, 1, false, ids.A!)).toBeNull();
    expect(outlineDrop(doc.outline, ids.page!, [ids.A2a!], ids.A3!, 0, false, ids.A!)).toMatchObject({
      parentId: ids.A!,
      after: ids.A3!,
      depth: 1,
      edge: 'after',
    });
    expect(outlineDrop(doc.outline, ids.page!, [ids.C!], ids.B!, 0, true)).toMatchObject({
      parentId: ids.page!,
      after: ids.A!,
      depth: 0,
      edge: 'before',
    });
    expect(tree(doc)).toEqual(before);
    expect(doc.canUndo()).toBe(false);
  });
});
