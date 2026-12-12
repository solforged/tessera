import 'fake-indexeddb/auto';
import { afterAll, beforeAll, expect, mock, test } from 'bun:test';
import type * as Solid from 'solid-js';
import { freePort, startService, type WorkshopService } from '../testing/service';
import { ulid } from 'ulid';
import type { ChangeSocket } from '../api/client';
import type { Document } from '../document/page-document';
import { emptyCapabilities } from '../document/types';
import type { Workshop } from '../workflows/workshop';

// Dynamic imports are intentional here: mock Solid's SSR boundary before loading its consumers.
const browserEntry = 'solid-js/dist/solid.js';
const solid = (await import(browserEntry)) as typeof Solid;
mock.module('solid-js', () => solid);
const { createMemo, createRoot } = await import('solid-js');
const { createApi } = await import('../api/client');
const { emptyMetadata } = await import('../library/details');
const { citedSigla } = await import('../library/sigla');
const { createWorkshopClient } = await import('../workflows/workshop');
const { createCitedSources, createPageCitations } = await import('./source-reads');
const { textTokens } = await import('../document/text-tokens');

const port = freePort();
const baseUrl = `http://127.0.0.1:${port}`;
const api = createApi(baseUrl);
const actualFetch = globalThis.fetch;
let service: WorkshopService | undefined;
let workshop: Workshop;
let workshopId: string;
let held: (() => void)[] | undefined;

// These cross real service and WebSocket boundaries; bounded condition polling is not a debounce assertion.
async function eventually(predicate: () => boolean, message: string) {
  const deadline = Date.now() + 5000;
  while (!predicate()) {
    if (Date.now() > deadline) throw new Error(message);
    await Bun.sleep(10);
  }
}

beforeAll(async () => {
  service = await startService({ name: 'source-reads-tests', port });
  workshopId = service.workshopId;
  workshop = createWorkshopClient({ baseUrl, sessionId: ulid(), workshopId, databaseName: `source-reads-${ulid()}` });
  // Holding stream events back keeps this window's own saves from being announced twice.
  const stream = workshop.api.stream;
  workshop.api.stream = after => {
    const socket = stream(after);
    return {
      get readyState() {
        return socket.readyState;
      },
      get onopen() {
        return socket.onopen;
      },
      set onopen(value) {
        socket.onopen = value;
      },
      get onerror() {
        return socket.onerror;
      },
      set onerror(value) {
        socket.onerror = value;
      },
      get onclose() {
        return socket.onclose;
      },
      set onclose(value) {
        socket.onclose = value;
      },
      get onmessage() {
        return socket.onmessage;
      },
      set onmessage(value) {
        socket.onmessage = value && (message => (held ? held.push(() => value(message)) : value(message)));
      },
      close: () => socket.close(),
    } as ChangeSocket;
  };
  await workshop.ready;
}, 60000);
afterAll(async () => {
  globalThis.fetch = actualFetch;
  await workshop?.dispose();
  await service?.stop();
});

test('an open concept page rereads a cited source only when that source changes', async () => {
  const plan = await api.planRecord({
    ...emptyMetadata(),
    title: 'The Open Society',
    creators: [{ name: 'Karl Popper', role: 'author' }],
  });
  await workshop.commit(plan.operations, 'Add source');
  const source = plan.source_id;
  const concept = ulid(),
    unrelated = ulid(),
    arendt = ulid();
  await api.submit({
    actor: { kind: 'person' },
    operations: [
      { op: 'create_page', id: arendt, title: 'Hannah Arendt' },
      { op: 'add_type', id: arendt, base_revision: 1, title: 'Person' },
      { op: 'create_page', id: concept, title: 'Openness' },
      { op: 'insert', id: unrelated, parent_id: concept, after: null, text: 'An unrelated thought', heading: null },
      {
        op: 'insert',
        id: ulid(),
        parent_id: concept,
        after: unrelated,
        text: `As argued in [[${source}|Popper]].`,
        heading: null,
      },
    ],
  });

  const reads: string[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input));
    const read = /^\/api\/blocks\/([^/]+)\/capabilities$/.exec(url.pathname);
    if (read) reads.push(decodeURIComponent(read[1]!));
    return actualFetch(input, init);
  }) as typeof fetch;

  const conceptDoc = workshop.open(concept);
  const sourceDoc = workshop.open(source);
  await eventually(
    () => conceptDoc.status() === 'ready' && sourceDoc.status() === 'ready' && workshop.connection() === 'live',
    'pages did not load',
  );
  // The page's sigla, wired as the outline pane wires them.
  const { sigla, dispose } = createRoot(dispose => {
    const { citedSources } = createPageCitations(workshop, conceptDoc, () => null);
    const records = createCitedSources(workshop, citedSources);
    return { sigla: createMemo(() => citedSigla(records())), dispose };
  });
  try {
    await eventually(() => sigla().get(source) === 'POP', 'the cited source had no siglum');
    const before = reads.length;
    expect(reads).toContain(source);

    // An edit in this window, then one from elsewhere, each saved and announced.
    const own = conceptDoc.edit({ kind: 'text', id: unrelated, text: 'An unrelated thought, revised' });
    expect(own.ok).toBe(true);
    await conceptDoc.flush();
    const remote = await api.submit({
      actor: { kind: 'agent', name: 'source reads test' },
      operations: [
        {
          op: 'edit_text',
          id: unrelated,
          base_revision: (await api.block(unrelated)).revision,
          text: 'Edited elsewhere',
        },
      ],
    });
    await eventually(
      () => conceptDoc.block(unrelated)?.text === 'Edited elsewhere' && workshop.changeSequence() >= remote.seq,
      'the remote edit did not arrive',
    );
    await Bun.sleep(100);
    expect(reads.slice(before)).toEqual([]);

    // Changing the Author on the open source page reaches the concept page's siglum from the save's receipt alone.
    held = [];
    const [author] = sourceDoc.outline.children(source).flatMap(id => sourceDoc.outline.children(id));
    expect(workshop.lookup(textTokens(sourceDoc.block(author!)!.text)[0]!.id!)()?.text).toBe('Karl Popper');
    expect(sourceDoc.edit({ kind: 'text', id: author!, text: `[[${arendt}]]` }).ok).toBe(true);
    await sourceDoc.flush();
    await eventually(() => sigla().get(source) === 'ARE', 'the edited author did not change the siglum');
    expect(reads.slice(before)).toEqual([source]);
    for (const release of held.splice(0)) release();
    held = undefined;

    // So does renaming the linked author, elsewhere.
    await api.submit({
      actor: { kind: 'agent', name: 'source reads test' },
      operations: [
        { op: 'edit_text', id: arendt, base_revision: (await api.block(arendt)).revision, text: 'Simone Weil' },
      ],
    });
    await eventually(() => sigla().get(source) === 'WEI', 'the renamed author did not change the siglum');
  } finally {
    dispose();
  }
}, 20000);

async function addSource(title: string, author: string) {
  const plan = await api.planRecord({ ...emptyMetadata(), title, creators: [{ name: author, role: 'author' }] });
  await workshop.commit(plan.operations, 'Add source');
  return plan.source_id;
}

// A page with one plain row, two rows citing a source with wording or a locator, and a bare mention of one.
async function citingPage() {
  const popper = await addSource(`Conjectures and Refutations ${ulid()}`, 'Karl Popper');
  const arendt = await addSource(`The Human Condition ${ulid()}`, 'Hannah Arendt');
  const page = ulid(),
    plain = ulid(),
    arendtRow = ulid(),
    popperRow = ulid(),
    mention = ulid();
  await api.submit({
    actor: { kind: 'person' },
    operations: [
      { op: 'create_page', id: page, title: `Citing rows ${page}` },
      { op: 'insert', id: plain, parent_id: page, after: null, text: 'A plain thought', heading: null },
      {
        op: 'insert',
        id: arendtRow,
        parent_id: page,
        after: plain,
        text: `As [[${arendt}|Arendt]] argues`,
        heading: null,
      },
      {
        op: 'insert',
        id: popperRow,
        parent_id: page,
        after: arendtRow,
        text: `See [[${popper}|Popper|ch. 2]]`,
        heading: null,
      },
      {
        op: 'insert',
        id: mention,
        parent_id: page,
        after: popperRow,
        text: `Only mentions [[${popper}]]`,
        heading: null,
      },
    ],
  });
  const doc = workshop.open(page);
  await eventually(() => doc.status() === 'ready' && workshop.connection() === 'live', 'the page did not load');
  return { doc, page, popper, arendt, plain, arendtRow, popperRow, mention };
}

test('typing in rows that cite nothing never touches the list of citing rows', async () => {
  const { doc, popper, arendt, plain, arendtRow, popperRow, mention } = await citingPage();
  expect(doc.citingRows().map(row => [row.id, row.references])).toEqual([
    [arendtRow, [arendt]],
    [popperRow, [popper]],
  ]);
  let runs = 0;
  const dispose = createRoot(dispose => {
    createMemo(() => {
      doc.citingRows();
      runs++;
    });
    return dispose;
  });
  try {
    const listed = doc.citingRows();
    const type = (id: string, text: string) => expect(doc.edit({ kind: 'text', id, text }).ok).toBe(true);
    // Plain text, a bare mention and reworded wording for the same source leave the list as it was.
    type(plain, 'A plain thought, revised');
    type(mention, `Only mentions [[${popper}]] in passing`);
    type(arendtRow, `As [[${arendt}|Hannah Arendt]] argues`);
    expect(doc.citingRows()).toBe(listed);
    expect(runs).toBe(1);
    // A reference gains authored wording while still unsaved, then loses it.
    type(mention, `Only mentions [[${popper}|Popper]] in passing`);
    expect(doc.citingRows().map(row => row.id)).toEqual([arendtRow, popperRow, mention]);
    type(mention, `Only mentions [[${popper}]] in passing`);
    expect(doc.citingRows().map(row => row.id)).toEqual([arendtRow, popperRow]);
  } finally {
    dispose();
  }
}, 20000);

test('citing rows follow moves, removal with undo, and perspectives', async () => {
  const { doc, page, plain, arendtRow, popperRow } = await citingPage();
  const listed = () => doc.citingRows().map(row => row.id);
  expect(doc.edit({ kind: 'move', ids: [popperRow], direction: 'up' }).ok).toBe(true);
  expect(listed()).toEqual([popperRow, arendtRow]);
  expect(doc.edit({ kind: 'delete', ids: [arendtRow] }).ok).toBe(true);
  expect(listed()).toEqual([popperRow]);
  doc.undo();
  expect(listed()).toEqual([popperRow, arendtRow]);
  expect(doc.edit({ kind: 'position', id: plain, value: true }).ok).toBe(true);
  expect(doc.citingRows().map(row => [row.id, row.subject])).toEqual([
    [plain, page],
    [popperRow, null],
    [arendtRow, null],
  ]);
  expect(doc.edit({ kind: 'position', id: plain, value: false }).ok).toBe(true);
  expect(listed()).toEqual([popperRow, arendtRow]);
}, 20000);

test('edits and citations from elsewhere reach the list of citing rows', async () => {
  const { doc, page, popper, arendt, plain, arendtRow, popperRow, mention } = await citingPage();
  const remote = await api.submit({
    actor: { kind: 'agent', name: 'source reads test' },
    operations: [
      {
        op: 'edit_text',
        id: plain,
        base_revision: (await api.block(plain)).revision,
        text: `Remote [[${arendt}|Arendt]]`,
      },
    ],
  });
  await eventually(
    () => doc.block(plain)?.text.startsWith('Remote') === true && workshop.changeSequence() >= remote.seq,
    'the remote edit did not arrive',
  );
  expect(doc.citingRows().map(row => row.id)).toEqual([plain, arendtRow, popperRow]);

  const citation = {
    id: ulid(),
    block_id: mention,
    source_id: popper,
    snapshot_id: ulid(),
    start: { passage_id: ulid(), offset: 0 },
    end: { passage_id: ulid(), offset: 4 },
    quote: 'Only',
    locator: 'p. 1',
    ordinal: 0,
    triage: null,
    color: null,
  };
  (doc as Document).receiveCapabilities([
    { ...emptyCapabilities(mention), citations: [citation] },
    // A highlight quoting this page's own source needs no mark.
    { ...emptyCapabilities(arendtRow), citations: [{ ...citation, id: ulid(), block_id: arendtRow, source_id: page }] },
  ]);
  expect(doc.citingRows().map(row => [row.id, row.cited])).toEqual([
    [plain, []],
    [arendtRow, []],
    [popperRow, []],
    [mention, [popper]],
  ]);
}, 20000);

test('the apparatus lists sources in order of first appearance from the citing rows alone', async () => {
  const { doc, popper, arendt, plain, popperRow } = await citingPage();
  const { citedSources, dispose } = createRoot(dispose => ({
    ...createPageCitations(workshop, doc, id => (id === plain ? popper : null)),
    dispose,
  }));
  try {
    await eventually(() => citedSources().length === 2, 'the references did not resolve to sources');
    expect(citedSources()).toEqual([arendt, popper]);
    expect(doc.edit({ kind: 'move', ids: [popperRow], direction: 'up' }).ok).toBe(true);
    expect(citedSources()).toEqual([popper, arendt]);
    expect(doc.edit({ kind: 'move', ids: [popperRow], direction: 'down' }).ok).toBe(true);
    expect(citedSources()).toEqual([arendt, popper]);
    // A perspective's source stands where its own row does.
    expect(doc.edit({ kind: 'position', id: plain, value: true }).ok).toBe(true);
    expect(citedSources()).toEqual([popper, arendt]);
    expect(doc.edit({ kind: 'delete', ids: [plain] }).ok).toBe(true);
    expect(citedSources()).toEqual([arendt, popper]);
  } finally {
    dispose();
  }
}, 20000);
