import { ulid } from 'ulid';
import { DEMO, EMBEDDED } from '../core/mode';
import type {
  HistoryEntry,
  HistoryResponse,
  ImageRef,
  IncomingFieldValue,
  AgentProviders,
  ProviderTestResult,
  SaveAgentProviders,
  StartAgentTurn,
  AgentTurnStarted,
  AgentTurnEvents,
  ExtractedMetadata,
  LinkPreview,
  LookupPreview,
  IngestPlan,
  Agenda,
  Backlink,
  PageReferences,
  ReferenceCount,
  UnlinkedMentions,
  Backups,
  CreatedBackup,
  RestoringBackup,
  PairingCode,
  PairingStatus,
  SyncConflicts,
  SyncDevices,
  SyncSharing,
  SyncState,
  Batch,
  Block,
  DeletedPage,
  BlockCapabilities,
  BlockInPage,
  QuoteState,
  QuoteStatus,
  Subtree,
  BatchSubtrees,
  StreamArrival,
  CardPreviews,
  CardQuery,
  CardQueryResult,
  CardUnit,
  CardTemplateInfo,
  CardTemplateForecast,
  ChangeEvent,
  Committed,
  Completion,
  NameMatch,
  KindIndex,
  Deck,
  TagDeck,
  Fields,
  FieldDetail,
  FieldKind,
  HighlightQuery,
  HighlightResult,
  IngestJob,
  LibraryQuery,
  LibraryResult,
  LibraryView,
  PassageHit,
  PassagePage,
  ReadingProgress,
  SourceView,
  Type,
  NoteIndex,
  Spread,
  NoteKind,
  Query,
  QueryResult,
  View,
  WorkshopInfo,
  WorkshopSize,
  KnownWorkshops,
  OpeningWorkshop,
  PageView,
  ProjectRecord,
  PositionQuery,
  PositionQueryResult,
  QuestionQuery,
  QuestionRow,
  RelationQuery,
  RelationRow,
  ReviewEvent,
  RevisitRow,
  RevisitEvent,
  ReviewSession,
  ReviewStats,
  ServiceInfo,
  SettingsView,
  TaskOccurrence,
  Surfacing,
  SurfacingAction,
  TaskQuery,
  TaskQueryResult,
  TaskView,
  UndoReceipt,
  WorkSession,
} from './types';

export type { UndoReceipt } from './types';
export type ExportFormat = 'bibtex' | 'csl' | 'markdown';

export type Transport = (url: string, init: RequestInit) => Promise<Response>;
let transport: Transport = (url, init) => fetch(url, init);
export function setTransport(value: Transport): void {
  transport = value;
}

export const CHANGE_CONNECTING = 0;
export const CHANGE_OPEN = 1;
export const CHANGE_CLOSING = 2;
export const CHANGE_CLOSED = 3;
export interface ChangeSocket {
  readonly readyState: number;
  onopen: ((event: Event) => void) | null;
  onmessage: ((event: MessageEvent<string>) => void) | null;
  onerror: ((event: Event) => void) | null;
  onclose: ((event: CloseEvent) => void) | null;
  close(): void;
}
type StreamFactory = (after: number) => ChangeSocket;
let streamFactory: StreamFactory | undefined;
/** Replaces how change streams open; `undefined` restores the WebSocket. */
export function setStreamFactory(value: StreamFactory | undefined): void {
  streamFactory = value;
}
export const exportExtensions: Record<ExportFormat, string> = { bibtex: 'bib', csl: 'json', markdown: 'md' };

/** A failed request. `status` is 0 when the service could not be reached. */
export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
    readonly code: string,
    readonly details: unknown = null,
  ) {
    super(message);
    this.name = 'ApiError';
  }

  /** True when the request may have reached the service and committed. */
  get uncertain(): boolean {
    return this.status === 0 || this.status >= 500;
  }

  /** The sentence the person reads, without the class name `String(error)` would put in front of it. */
  override toString(): string {
    return this.message;
  }
}

/** What a failed response with no error envelope says, in a sentence rather than a status code. */
function statusMessage(status: number): string {
  if (status === 401 || status === 403) return 'The workshop service did not accept this request.';
  if (status === 404) return 'The workshop service does not have that.';
  if (status >= 500) return 'The workshop service ran into a problem.';
  return 'The workshop service could not complete that request.';
}

interface ErrorEnvelope {
  error?: { code?: string; message?: string; details?: unknown };
}

/**
 * The workshop each service base was opened on. Requests name it, so a service that has since
 * switched workshops refuses them instead of mixing this window's edits into another workshop.
 */
const boundWorkshops = new Map<string, string>();
export function bindWorkshop(base: string, workshopId: string): void {
  boundWorkshops.set(base, workshopId);
}
let reloading = false;
/** The service now has another workshop open: start over on it. Unsent edits stay in this workshop's outbox. */
function workshopChanged() {
  if (reloading || typeof location === 'undefined') return;
  reloading = true;
  location.reload();
}

/** `headers` plus the workshop this window opened on `base`, once known. */
function workshopHeaders(base: string, headers: Record<string, string> = {}): Record<string, string> {
  const workshop = boundWorkshops.get(base);
  return workshop ? { ...headers, 'X-Tessera-Notebook': workshop } : headers;
}

async function request<T>(
  base: string,
  method: 'GET' | 'PUT' | 'POST' | 'DELETE',
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  frozen?: string,
): Promise<T> {
  const json = frozen ?? (body === undefined ? undefined : JSON.stringify(body));
  const headers = workshopHeaders(base, json === undefined ? {} : { 'Content-Type': 'application/json' });
  return send<T>(`${base}/api${path}`, { method, signal, headers, body: json });
}

async function send<T>(
  url: string,
  init: RequestInit & { signal?: AbortSignal },
  decode?: (response: Response) => Promise<T>,
): Promise<T> {
  let response: Response;
  try {
    response = await transport(url, init);
  } catch (error) {
    if (init.signal?.aborted) throw error;
    throw new ApiError('The workshop service is not reachable.', 0, 'unreachable');
  }
  if (response.ok && decode) return decode(response);
  let failed = false;
  const parsed: unknown = await response.json().catch(() => {
    failed = true;
    return null;
  });
  // An abort during the body read must not look like an empty successful response.
  if (failed && init.signal?.aborted)
    throw init.signal.reason ?? new DOMException('The operation was aborted.', 'AbortError');
  if (!response.ok) {
    const envelope = (parsed as ErrorEnvelope | null)?.error;
    if (envelope?.code === 'notebook_changed') workshopChanged();
    throw new ApiError(
      envelope?.message ?? statusMessage(response.status),
      response.status,
      envelope?.code ?? 'http',
      envelope?.details ?? null,
    );
  }
  return parsed as T;
}

const query = (params: Record<string, string | number | undefined>) => {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) if (value !== undefined) search.set(key, String(value));
  const text = search.toString();
  return text ? `?${text}` : '';
};
const segment = encodeURIComponent;

export interface ApiClient {
  workshop(signal?: AbortSignal): Promise<WorkshopInfo>;
  /** Bytes the workshop's folder holds on disk. The browser build keeps it in the page and cannot say. */
  workshopSize(signal?: AbortSignal): Promise<WorkshopSize>;
  service(signal?: AbortSignal): Promise<ServiceInfo>;
  backups(signal?: AbortSignal): Promise<Backups>;
  createBackup(signal?: AbortSignal): Promise<CreatedBackup>;
  deleteBackup(name: string, signal?: AbortSignal): Promise<Backups>;
  restoreBackup(name: string, signal?: AbortSignal): Promise<RestoringBackup>;
  deleteOtherBackups(workshopId: string, signal?: AbortSignal): Promise<Backups>;
  /** The Mac service only: known workshops, and switching the service to one. */
  workshops(signal?: AbortSignal): Promise<KnownWorkshops>;
  /** Resolves once the service has accepted; it then restarts on `path`, and this window reloads. */
  openWorkshop(path: string, create: boolean, signal?: AbortSignal): Promise<OpeningWorkshop>;
  forgetWorkshop(path: string, signal?: AbortSignal): Promise<KnownWorkshops>;
  /** Hub side, the Mac only: paired devices and tailnet sharing. */
  syncDevices(signal?: AbortSignal): Promise<SyncDevices>;
  setSharing(on: boolean, signal?: AbortSignal): Promise<SyncSharing>;
  forgetDevice(id: string, signal?: AbortSignal): Promise<void>;
  startPairing(signal?: AbortSignal): Promise<PairingCode>;
  pairingStatus(signal?: AbortSignal): Promise<PairingStatus>;
  cancelPairing(signal?: AbortSignal): Promise<void>;
  /** This device's sync health; the browser demo has no sync, so callers check `DEMO`. */
  syncState(signal?: AbortSignal): Promise<SyncState>;
  runSync(signal?: AbortSignal): Promise<SyncState>;
  joinHub(url: string, code: string, name: string, signal?: AbortSignal): Promise<SyncState>;
  reclone(signal?: AbortSignal): Promise<SyncState>;
  syncConflicts(signal?: AbortSignal): Promise<SyncConflicts>;
  history(limit?: number, before?: number, signal?: AbortSignal): Promise<HistoryEntry[]>;
  undoChange(seq: number, signal?: AbortSignal): Promise<UndoReceipt>;
  agentProviders(signal?: AbortSignal): Promise<AgentProviders>;
  saveAgentProviders(body: SaveAgentProviders, signal?: AbortSignal): Promise<AgentProviders>;
  testAgentProvider(id: string, signal?: AbortSignal): Promise<ProviderTestResult>;
  startAgentTurn(body: StartAgentTurn, signal?: AbortSignal): Promise<AgentTurnStarted>;
  agentTurnEvents(turn: string, after: number, signal?: AbortSignal): Promise<AgentTurnEvents>;
  cancelAgentTurn(turn: string, signal?: AbortSignal): Promise<void>;
  settings(signal?: AbortSignal): Promise<SettingsView>;
  roots(signal?: AbortSignal): Promise<Block[]>;
  deletedPages(signal?: AbortSignal): Promise<DeletedPage[]>;
  writtenJournalDates(from: string, to: string, signal?: AbortSignal): Promise<string[]>;
  page(id: string, signal?: AbortSignal): Promise<PageView>;
  pageByTitle(title: string, signal?: AbortSignal): Promise<Block>;
  resolveName(name: string, signal?: AbortSignal): Promise<NameMatch[]>;
  addAlias(pageId: string, name: string, signal?: AbortSignal): Promise<Committed | null>;
  startingTemplate(typeId: string, signal?: AbortSignal): Promise<Committed | null>;
  cardTemplates(typeId: string, signal?: AbortSignal): Promise<CardTemplateInfo[]>;
  cardTemplateForecast(id: string, days?: number, signal?: AbortSignal): Promise<CardTemplateForecast>;
  journal(date: string, signal?: AbortSignal): Promise<Block>;
  block(id: string, signal?: AbortSignal): Promise<Block>;
  subtree(id: string, limit?: number, signal?: AbortSignal): Promise<Subtree>;
  subtrees(ids: readonly string[], signal?: AbortSignal): Promise<BatchSubtrees>;
  streamArrivals(id: string, signal?: AbortSignal): Promise<StreamArrival[]>;
  quoteSnapshot(id: string, signal?: AbortSignal): Promise<QuoteState>;
  quoteStatus(pageId: string, signal?: AbortSignal): Promise<QuoteStatus[]>;
  capabilities(id: string, signal?: AbortSignal): Promise<BlockCapabilities>;
  taskOccurrences(id: string, signal?: AbortSignal): Promise<TaskOccurrence[]>;
  workSessions(id: string, signal?: AbortSignal): Promise<WorkSession[]>;
  activeWorkSession(signal?: AbortSignal): Promise<WorkSession | null>;
  projects(signal?: AbortSignal): Promise<ProjectRecord[]>;
  positions(query: PositionQuery, signal?: AbortSignal): Promise<PositionQueryResult>;
  relations(query: RelationQuery, signal?: AbortSignal): Promise<RelationRow[]>;
  questions(query: QuestionQuery, signal?: AbortSignal): Promise<QuestionRow[]>;
  revisits(due?: string, signal?: AbortSignal): Promise<RevisitRow[]>;
  revisitEvents(id: string, signal?: AbortSignal): Promise<RevisitEvent[]>;
  taskQuery(value: TaskQuery, signal?: AbortSignal): Promise<TaskQueryResult>;
  agenda(date: string, signal?: AbortSignal): Promise<Agenda>;
  taskViews(signal?: AbortSignal): Promise<TaskView[]>;
  taskView(id: string, signal?: AbortSignal): Promise<TaskView>;
  sourceCards(id: string, signal?: AbortSignal): Promise<CardUnit[]>;
  card(id: string, signal?: AbortSignal): Promise<CardUnit>;
  cardQuery(value: CardQuery, signal?: AbortSignal): Promise<CardQueryResult>;
  cardPreviews(id: string, signal?: AbortSignal): Promise<CardPreviews>;
  cardReviews(id: string, signal?: AbortSignal): Promise<ReviewEvent[]>;
  decks(signal?: AbortSignal): Promise<Deck[]>;
  tagDecks(signal?: AbortSignal): Promise<TagDeck[]>;
  deck(id: string, signal?: AbortSignal): Promise<Deck>;
  reviewSessions(signal?: AbortSignal): Promise<ReviewSession[]>;
  reviewSession(id: string, signal?: AbortSignal): Promise<ReviewSession>;
  reviewStats(deckId?: string | null, date?: string, signal?: AbortSignal): Promise<ReviewStats>;
  reviewSessionEvents(id: string, signal?: AbortSignal): Promise<ReviewEvent[]>;
  backlinks(id: string, limit?: number, signal?: AbortSignal): Promise<Backlink[]>;
  /** Relation field values whose whole text references `id`. */
  incomingFields(id: string, signal?: AbortSignal): Promise<IncomingFieldValue[]>;
  pageReferences(id: string, limit?: number, signal?: AbortSignal): Promise<PageReferences>;
  referenceCounts(id: string, signal?: AbortSignal): Promise<ReferenceCount[]>;
  unlinkedMentions(id: string, limit?: number, signal?: AbortSignal): Promise<UnlinkedMentions>;
  members(id: string, limit?: number, signal?: AbortSignal): Promise<BlockInPage[]>;
  fields(signal?: AbortSignal): Promise<Fields>;
  fieldDetail(id: string, kind?: FieldKind, limit?: number, signal?: AbortSignal): Promise<FieldDetail>;
  types(signal?: AbortSignal): Promise<Type[]>;
  /** People and groups, including refined types' members: the pages that can hold perspectives. */
  entities(signal?: AbortSignal): Promise<string[]>;
  type(id: string, signal?: AbortSignal): Promise<Type>;
  noteIndex(signal?: AbortSignal): Promise<NoteIndex>;
  spread(ids: string[], signal?: AbortSignal): Promise<Spread>;
  savedSpread(pageId: string, signal?: AbortSignal): Promise<Spread>;
  kindNotes(key: string, signal?: AbortSignal): Promise<KindIndex>;
  noteKinds(pageId: string, signal?: AbortSignal): Promise<NoteKind[]>;
  query(value: Query, signal?: AbortSignal): Promise<QueryResult>;
  views(signal?: AbortSignal): Promise<View[]>;
  view(id: string, signal?: AbortSignal): Promise<View>;
  complete(q: string, limit?: number, signal?: AbortSignal): Promise<Completion[]>;
  search(q: string, limit?: number, signal?: AbortSignal): Promise<BlockInPage[]>;
  changes(after: number, limit?: number, signal?: AbortSignal): Promise<ChangeEvent[]>;
  changeHead(signal?: AbortSignal): Promise<number>;
  submit(batch: Batch, signal?: AbortSignal): Promise<Committed>;
  submitFrozen(json: string, signal?: AbortSignal): Promise<Committed>;
  stream(after: number): ChangeSocket;
  library(value: LibraryQuery, signal?: AbortSignal): Promise<LibraryResult>;
  collectionValues(id: string, signal?: AbortSignal): Promise<Block[]>;
  lookup(query: string, signal?: AbortSignal): Promise<LookupPreview>;
  /** A pasted web page's title and site, for a titled link; the desktop service reads the page. */
  linkPreview(url: string, signal?: AbortSignal): Promise<LinkPreview>;
  normalizeMetadata(metadata: ExtractedMetadata): Promise<ExtractedMetadata>;
  planRecord(metadata: ExtractedMetadata, coverUrl?: string | null): Promise<IngestPlan>;
  uploadCover(file: Blob): Promise<string>;
  uploadImage(file: Blob, signal?: AbortSignal): Promise<ImageRef>;
  imageUrl(sha: string): string;
  image(sha: string, signal?: AbortSignal): Promise<Blob>;
  libraryViews(signal?: AbortSignal): Promise<LibraryView[]>;
  ingestJobs(limit?: number, signal?: AbortSignal): Promise<IngestJob[]>;
  ingestJob(id: string, signal?: AbortSignal): Promise<IngestJob>;
  queueUrl(url: string, targetSource?: string, signal?: AbortSignal): Promise<IngestJob>;
  upload(file: Blob, name: string, targetSource?: string, signal?: AbortSignal): Promise<IngestJob>;
  retryJob(id: string, signal?: AbortSignal): Promise<IngestJob>;
  source(id: string, signal?: AbortSignal): Promise<SourceView>;
  /** What the current snapshot's metadata renders to, per field name. */
  extracted(id: string, signal?: AbortSignal): Promise<[string, string[]][]>;
  passages(snapshotId: string, from: number, limit?: number, signal?: AbortSignal): Promise<PassagePage>;
  /** The ordinal of a passage locator or anchor, or null. */
  locate(snapshotId: string, at: string, signal?: AbortSignal): Promise<number | null>;
  resourceUrl(snapshotId: string, href: string): string;
  resource(snapshotId: string, href: string, signal?: AbortSignal): Promise<Blob>;
  /** Record the reading position: the first passage on screen. */
  readingPosition(snapshotId: string, ordinal: number, signal?: AbortSignal): Promise<ReadingProgress>;
  searchPassages(
    q: string,
    sourceId?: string,
    limit?: number,
    offset?: number,
    signal?: AbortSignal,
  ): Promise<PassageHit[]>;
  highlights(value: HighlightQuery, signal?: AbortSignal): Promise<HighlightResult>;
  resurfacing(date: string, limit?: number, signal?: AbortSignal): Promise<Surfacing[]>;
  recordSurfacing(citationId: string, date: string, action: SurfacingAction, signal?: AbortSignal): Promise<void>;
  /** Export all active sources when `ids` is empty. */
  exportSources(format: ExportFormat, ids: readonly string[], signal?: AbortSignal): Promise<Blob>;
  exportQuery(format: ExportFormat, query: LibraryQuery, signal?: AbortSignal): Promise<Blob>;
}

type NativeMethod =
  | 'service'
  | 'backups'
  | 'createBackup'
  | 'deleteBackup'
  | 'restoreBackup'
  | 'deleteOtherBackups'
  | 'workshops'
  | 'openWorkshop'
  | 'forgetWorkshop'
  | 'syncDevices'
  | 'setSharing'
  | 'forgetDevice'
  | 'startPairing'
  | 'pairingStatus'
  | 'cancelPairing';

export function createApi(
  base = '',
  actorName = `tessera-web:${ulid()}`,
  onUndo?: (committed: Committed) => Promise<void>,
): ApiClient {
  const get = <T>(path: string, signal?: AbortSignal) => request<T>(base, 'GET', path, undefined, signal);
  const agentRequest = <T>(
    method: 'GET' | 'PUT' | 'POST',
    path: string,
    body?: unknown,
    signal?: AbortSignal,
  ): Promise<T> =>
    DEMO
      ? Promise.reject(new ApiError('The agent requires the Tessera app or local service.', 400, 'unsupported'))
      : request<T>(base, method, path, body, signal);
  const resourceUrl = (snapshotId: string, href: string) =>
    href.startsWith('/api/library/covers/')
      ? `${base}${href}`
      : `${base}/api/snapshots/${segment(snapshotId)}/resources/${href.split('/').map(segment).join('/')}`;
  return {
    workshop: (signal?: AbortSignal) => get<WorkshopInfo>('/notebook', signal),
    workshopSize: (signal?: AbortSignal) =>
      DEMO
        ? Promise.reject(
            new ApiError('The workshop lives in this page, which has no folder to measure.', 400, 'unsupported'),
          )
        : get<WorkshopSize>('/notebook/size', signal),
    queueUrl: (url: string, targetSource?: string, signal?: AbortSignal) =>
      DEMO
        ? Promise.reject(new ApiError('Web articles require the Tessera app or local service.', 400, 'unsupported'))
        : request<IngestJob>(base, 'POST', '/library/jobs', { url, target_source: targetSource ?? null }, signal),
    ...(!EMBEDDED
      ? {
          service: (signal?: AbortSignal) => get<ServiceInfo>('/service', signal),
          backups: (signal?: AbortSignal) => get<Backups>('/backups', signal),
          createBackup: (signal?: AbortSignal) => request<CreatedBackup>(base, 'POST', '/backups', undefined, signal),
          deleteBackup: (name: string, signal?: AbortSignal) =>
            request<Backups>(base, 'DELETE', `/backups/${segment(name)}`, undefined, signal),
          restoreBackup: (name: string, signal?: AbortSignal) =>
            request<RestoringBackup>(base, 'POST', `/backups/${segment(name)}/restore`, undefined, signal),
          deleteOtherBackups: (workshopId: string, signal?: AbortSignal) =>
            request<Backups>(base, 'DELETE', `/backups/others/${segment(workshopId)}`, undefined, signal),
          workshops: (signal?: AbortSignal) => get<KnownWorkshops>('/notebooks', signal),
          openWorkshop: (path: string, create: boolean, signal?: AbortSignal) =>
            request<OpeningWorkshop>(base, 'POST', '/notebooks/open', { path, create }, signal),
          forgetWorkshop: (path: string, signal?: AbortSignal) =>
            request<KnownWorkshops>(base, 'POST', '/notebooks/forget', { path }, signal),
          syncDevices: (signal?: AbortSignal) => get<SyncDevices>('/sync/devices', signal),
          setSharing: (on: boolean, signal?: AbortSignal) =>
            request<SyncSharing>(base, 'POST', '/sync/sharing', { on }, signal),
          forgetDevice: (id: string, signal?: AbortSignal) =>
            request<void>(base, 'DELETE', `/sync/devices/${segment(id)}`, undefined, signal),
          startPairing: (signal?: AbortSignal) => request<PairingCode>(base, 'POST', '/sync/pairing', {}, signal),
          pairingStatus: (signal?: AbortSignal) => get<PairingStatus>('/sync/pairing', signal),
          cancelPairing: (signal?: AbortSignal) => request<void>(base, 'DELETE', '/sync/pairing', undefined, signal),
        }
      : {}),
    history: async (limit = 50, before?: number, signal?: AbortSignal) =>
      (await get<HistoryResponse>(`/history${query({ limit, before })}`, signal)).entries,
    undoChange: async (seq: number, signal?: AbortSignal) => {
      const receipt = await request<UndoReceipt>(
        base,
        'POST',
        `/history/${seq}/undo`,
        { actor: { kind: 'client', name: actorName } },
        signal,
      );
      if (onUndo) await onUndo(receipt.committed);
      return receipt;
    },
    agentProviders: (signal?: AbortSignal) =>
      agentRequest<AgentProviders>('GET', '/agent/providers', undefined, signal),
    saveAgentProviders: (body: SaveAgentProviders, signal?: AbortSignal) =>
      agentRequest<AgentProviders>('PUT', '/agent/providers', body, signal),
    testAgentProvider: (id: string, signal?: AbortSignal) =>
      agentRequest<ProviderTestResult>('POST', `/agent/providers/${segment(id)}/test`, undefined, signal),
    startAgentTurn: (body: StartAgentTurn, signal?: AbortSignal) =>
      agentRequest<AgentTurnStarted>('POST', '/agent/turns', body, signal),
    agentTurnEvents: (turn: string, after: number, signal?: AbortSignal) =>
      agentRequest<AgentTurnEvents>(
        'GET',
        `/agent/turns/${segment(turn)}/events${query({ after })}`,
        undefined,
        signal,
      ),
    cancelAgentTurn: (turn: string, signal?: AbortSignal) =>
      agentRequest<void>('POST', `/agent/turns/${segment(turn)}/cancel`, undefined, signal),
    settings: (signal?: AbortSignal) => get<SettingsView>('/settings', signal),
    syncState: (signal?: AbortSignal) => get<SyncState>('/sync/state', signal),
    runSync: (signal?: AbortSignal) => request<SyncState>(base, 'POST', '/sync/run', undefined, signal),
    joinHub: (url: string, code: string, name: string, signal?: AbortSignal) =>
      request<SyncState>(base, 'POST', '/sync/join', { url, code, name }, signal),
    reclone: (signal?: AbortSignal) => request<SyncState>(base, 'POST', '/sync/reclone', undefined, signal),
    syncConflicts: (signal?: AbortSignal) => get<SyncConflicts>('/sync/conflicts', signal),
    roots: (signal?: AbortSignal) => get<Block[]>('/roots', signal),
    deletedPages: (signal?: AbortSignal) => get<DeletedPage[]>('/pages/deleted', signal),
    writtenJournalDates: (from: string, to: string, signal?: AbortSignal) =>
      get<string[]>(`/journal/written?${new URLSearchParams({ from, to })}`, signal),
    page: (id: string, signal?: AbortSignal) => get<PageView>(`/pages/${segment(id)}`, signal),
    pageByTitle: (title: string, signal?: AbortSignal) => get<Block>(`/pages/by-title/${segment(title)}`, signal),
    resolveName: (name: string, signal?: AbortSignal) => get<NameMatch[]>(`/names/${segment(name)}`, signal),
    addAlias: (pageId: string, name: string, signal?: AbortSignal) =>
      request<Committed | null>(base, 'POST', `/pages/${segment(pageId)}/aliases`, { name }, signal),
    startingTemplate: (typeId: string, signal?: AbortSignal) =>
      request<Committed | null>(base, 'POST', `/types/${segment(typeId)}/starting-template`, undefined, signal),
    cardTemplates: (typeId: string, signal?: AbortSignal) =>
      get<CardTemplateInfo[]>(`/types/${segment(typeId)}/card-templates`, signal),
    cardTemplateForecast: (id: string, days = 14, signal?: AbortSignal) =>
      get<CardTemplateForecast>(`/card-templates/${segment(id)}/forecast${query({ days })}`, signal),
    journal: (date: string, signal?: AbortSignal) => get<Block>(`/journal/${segment(date)}`, signal),
    block: (id: string, signal?: AbortSignal) => get<Block>(`/blocks/${segment(id)}`, signal),
    subtree: (id: string, limit = 200, signal?: AbortSignal) =>
      get<Subtree>(`/blocks/${segment(id)}/subtree${query({ limit })}`, signal),
    subtrees: (ids: readonly string[], signal?: AbortSignal) =>
      request<BatchSubtrees>(
        base,
        'POST',
        '/blocks/subtrees',
        { ids, per_id: Math.min(200, Math.floor(4096 / Math.max(1, ids.length))) },
        signal,
      ),
    streamArrivals: (id: string, signal?: AbortSignal) =>
      get<StreamArrival[]>(`/pages/${segment(id)}/arrivals`, signal),
    quoteSnapshot: (id: string, signal?: AbortSignal) =>
      get<QuoteState>(`/blocks/${segment(id)}/quote-snapshot`, signal),
    quoteStatus: (pageId: string, signal?: AbortSignal) =>
      get<QuoteStatus[]>(`/pages/${segment(pageId)}/quote-status`, signal),
    capabilities: (id: string, signal?: AbortSignal) =>
      get<BlockCapabilities>(`/blocks/${segment(id)}/capabilities`, signal),
    taskOccurrences: (id: string, signal?: AbortSignal) =>
      get<TaskOccurrence[]>(`/blocks/${segment(id)}/task-occurrences`, signal),
    workSessions: (id: string, signal?: AbortSignal) =>
      get<WorkSession[]>(`/blocks/${segment(id)}/work-sessions`, signal),
    activeWorkSession: (signal?: AbortSignal) => get<WorkSession | null>('/work-sessions/active', signal),
    projects: (signal?: AbortSignal) => get<ProjectRecord[]>('/projects', signal),
    positions: (query: PositionQuery, signal?: AbortSignal) => {
      const params = new URLSearchParams();
      if (query.holder != null) params.set('holder', query.holder);
      if (query.subject != null) params.set('subject', query.subject);
      if (query.limit != null) params.set('limit', String(query.limit));
      return get<PositionQueryResult>(`/positions?${params}`, signal);
    },
    relations: (value: RelationQuery, signal?: AbortSignal) =>
      get<RelationRow[]>(`/relations${query({ ...value })}`, signal),
    revisits: (due = 'today', signal?: AbortSignal) => get<RevisitRow[]>(`/revisits${query({ due })}`, signal),
    revisitEvents: (id: string, signal?: AbortSignal) => get<RevisitEvent[]>(`/blocks/${segment(id)}/revisits`, signal),
    questions: (query: QuestionQuery, signal?: AbortSignal) => {
      const params = new URLSearchParams();
      if (query.status !== undefined) params.set('status', query.status);
      if (query.review_by !== undefined) params.set('review_by', query.review_by);
      if (query.parent !== undefined) params.set('parent', query.parent);
      if (query.state !== undefined) params.set('state', query.state);
      if (query.include_inline !== undefined) params.set('include_inline', String(query.include_inline));
      if (query.limit !== undefined) params.set('limit', String(query.limit));
      return get<QuestionRow[]>(`/questions?${params}`, signal);
    },
    taskQuery: (value: TaskQuery, signal?: AbortSignal) =>
      request<TaskQueryResult>(base, 'POST', '/tasks/query', value, signal),
    agenda: (date: string, signal?: AbortSignal) => get<Agenda>(`/agenda/${segment(date)}`, signal),
    taskViews: (signal?: AbortSignal) => get<TaskView[]>('/task-views', signal),
    taskView: (id: string, signal?: AbortSignal) => get<TaskView>(`/task-views/${segment(id)}`, signal),
    sourceCards: (id: string, signal?: AbortSignal) => get<CardUnit[]>(`/blocks/${segment(id)}/cards`, signal),
    card: (id: string, signal?: AbortSignal) => get<CardUnit>(`/cards/${segment(id)}`, signal),
    cardQuery: (value: CardQuery, signal?: AbortSignal) =>
      request<CardQueryResult>(base, 'POST', '/cards/query', value, signal),
    cardPreviews: (id: string, signal?: AbortSignal) => get<CardPreviews>(`/cards/${segment(id)}/previews`, signal),
    cardReviews: (id: string, signal?: AbortSignal) => get<ReviewEvent[]>(`/cards/${segment(id)}/reviews`, signal),
    decks: (signal?: AbortSignal) => get<Deck[]>('/decks', signal),
    tagDecks: (signal?: AbortSignal) => get<TagDeck[]>('/tag-decks', signal),
    deck: (id: string, signal?: AbortSignal) => get<Deck>(`/decks/${segment(id)}`, signal),
    reviewSessions: (signal?: AbortSignal) => get<ReviewSession[]>('/review-sessions', signal),
    reviewSession: (id: string, signal?: AbortSignal) => get<ReviewSession>(`/review-sessions/${segment(id)}`, signal),
    reviewStats: (deckId?: string | null, date?: string, signal?: AbortSignal) =>
      get<ReviewStats>(`/review/stats${query({ deck: deckId ?? undefined, date })}`, signal),
    reviewSessionEvents: (id: string, signal?: AbortSignal) =>
      get<ReviewEvent[]>(`/review-sessions/${segment(id)}/reviews`, signal),
    backlinks: (id: string, limit = Number.MAX_SAFE_INTEGER, signal?: AbortSignal) =>
      get<Backlink[]>(`/blocks/${segment(id)}/backlinks${query({ limit })}`, signal),
    incomingFields: (id: string, signal?: AbortSignal) =>
      get<IncomingFieldValue[]>(`/blocks/${segment(id)}/incoming-fields`, signal),
    pageReferences: (id: string, limit = Number.MAX_SAFE_INTEGER, signal?: AbortSignal) =>
      get<PageReferences>(`/pages/${segment(id)}/references${query({ limit })}`, signal),
    referenceCounts: (id: string, signal?: AbortSignal) =>
      get<ReferenceCount[]>(`/pages/${segment(id)}/reference-counts`, signal),
    unlinkedMentions: (id: string, limit = 100, signal?: AbortSignal) =>
      get<UnlinkedMentions>(`/pages/${segment(id)}/unlinked-mentions${query({ limit })}`, signal),
    members: (id: string, limit = 100, signal?: AbortSignal) =>
      get<BlockInPage[]>(`/types/${segment(id)}/members${query({ limit })}`, signal),
    fields: (signal?: AbortSignal) => get<Fields>('/fields', signal),
    fieldDetail: (id: string, kind?: FieldKind, limit = 12, signal?: AbortSignal) =>
      get<FieldDetail>(`/fields/${segment(id)}${query({ kind, limit })}`, signal),
    types: (signal?: AbortSignal) => get<Type[]>('/types', signal),
    entities: (signal?: AbortSignal) => get<string[]>('/entities', signal),
    type: (id: string, signal?: AbortSignal) => get<Type>(`/types/${segment(id)}`, signal),
    noteIndex: (signal?: AbortSignal) => get<NoteIndex>('/index', signal),
    spread: (ids: string[], signal?: AbortSignal) => request<Spread>(base, 'POST', '/spreads', ids, signal),
    savedSpread: (pageId: string, signal?: AbortSignal) => get<Spread>(`/pages/${segment(pageId)}/spread`, signal),
    kindNotes: (key: string, signal?: AbortSignal) => get<KindIndex>(`/index/${segment(key)}`, signal),
    noteKinds: (pageId: string, signal?: AbortSignal) => get<NoteKind[]>(`/pages/${segment(pageId)}/kinds`, signal),
    query: (value: Query, signal?: AbortSignal) => request<QueryResult>(base, 'POST', '/query', value, signal),
    views: (signal?: AbortSignal) => get<View[]>('/views', signal),
    view: (id: string, signal?: AbortSignal) => get<View>(`/views/${segment(id)}`, signal),
    complete: (q: string, limit = 20, signal?: AbortSignal) =>
      get<Completion[]>(`/complete${query({ q, limit })}`, signal),
    search: (q: string, limit = 40, signal?: AbortSignal) =>
      get<BlockInPage[]>(`/search${query({ q, limit })}`, signal),
    changes: (after: number, limit = 500, signal?: AbortSignal) =>
      get<ChangeEvent[]>(`/changes${query({ after, limit })}`, signal),
    changeHead: (signal?: AbortSignal) => get<number>('/changes/head', signal),
    submit: (batch: Batch, signal?: AbortSignal) => request<Committed>(base, 'POST', '/batches', batch, signal),
    submitFrozen: (json: string, signal?: AbortSignal) =>
      request<Committed>(base, 'POST', '/batches', undefined, signal, json),
    stream: (after: number) => {
      if (streamFactory) return streamFactory(after);
      const url = new URL(
        `${base}/api/changes/stream${query({ after, notebook: boundWorkshops.get(base) })}`,
        typeof location === 'undefined' ? 'http://127.0.0.1' : location.href,
      );
      url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
      return new WebSocket(url.href);
    },
    library: (value: LibraryQuery, signal?: AbortSignal) =>
      request<LibraryResult>(base, 'POST', '/library/query', value, signal),
    collectionValues: (id: string, signal?: AbortSignal) =>
      get<Block[]>(`/library/collections/${encodeURIComponent(id)}/values`, signal),
    lookup: (query: string, signal?: AbortSignal) =>
      request<LookupPreview>(base, 'POST', '/library/lookup', { query }, signal),
    linkPreview: (url: string, signal?: AbortSignal) =>
      request<LinkPreview>(base, 'POST', '/library/link', { url }, signal),
    normalizeMetadata: (metadata: ExtractedMetadata) =>
      request<ExtractedMetadata>(base, 'POST', '/library/metadata', metadata),
    planRecord: (metadata: ExtractedMetadata, cover_url?: string | null) =>
      request<IngestPlan>(base, 'POST', '/library/records/plan', { metadata, cover_url }),
    uploadCover: (file: Blob) =>
      send<string>(`${base}/api/library/covers`, {
        method: 'POST',
        body: file,
        headers: workshopHeaders(base, { 'Content-Type': file.type }),
      }),
    uploadImage: (file: Blob, signal?: AbortSignal) =>
      send<ImageRef>(`${base}/api/images`, {
        method: 'POST',
        body: file,
        signal,
        headers: workshopHeaders(base, { 'Content-Type': file.type || 'application/octet-stream' }),
      }),
    imageUrl: (sha: string) => `${base}/api/images/${segment(sha)}`,
    image: (sha: string, signal?: AbortSignal) =>
      send<Blob>(
        `${base}/api/images/${segment(sha)}`,
        { method: 'GET', signal, headers: workshopHeaders(base) },
        response => response.blob(),
      ),
    libraryViews: (signal?: AbortSignal) => get<LibraryView[]>('/library/views', signal),
    ingestJobs: (limit = 50, signal?: AbortSignal) => get<IngestJob[]>(`/library/jobs${query({ limit })}`, signal),
    ingestJob: (id: string, signal?: AbortSignal) => get<IngestJob>(`/library/jobs/${segment(id)}`, signal),
    upload: (file: Blob, name: string, targetSource?: string, signal?: AbortSignal) =>
      send<IngestJob>(`${base}/api/library/uploads${query({ target_source: targetSource })}`, {
        method: 'POST',
        signal,
        body: file,
        headers: workshopHeaders(base, {
          'Content-Type': file.type || 'application/octet-stream',
          'X-Filename': encodeURIComponent(name),
        }),
      }),
    retryJob: (id: string, signal?: AbortSignal) =>
      request<IngestJob>(base, 'POST', `/library/jobs/${segment(id)}/retry`, undefined, signal),
    source: (id: string, signal?: AbortSignal) => get<SourceView>(`/sources/${segment(id)}`, signal),
    extracted: (id: string, signal?: AbortSignal) =>
      get<[string, string[]][]>(`/sources/${segment(id)}/extracted`, signal),
    passages: (snapshotId: string, from: number, limit = 200, signal?: AbortSignal) =>
      get<PassagePage>(`/snapshots/${segment(snapshotId)}/passages${query({ from, limit })}`, signal),
    locate: (snapshotId: string, at: string, signal?: AbortSignal) =>
      get<number | null>(`/snapshots/${segment(snapshotId)}/locate${query({ at })}`, signal),
    resourceUrl,
    resource: (snapshotId: string, href: string, signal?: AbortSignal) =>
      send<Blob>(resourceUrl(snapshotId, href), { method: 'GET', signal, headers: workshopHeaders(base) }, response =>
        response.blob(),
      ),
    readingPosition: (snapshotId: string, ordinal: number, signal?: AbortSignal) =>
      send<ReadingProgress>(`${base}/api/snapshots/${segment(snapshotId)}/position`, {
        method: 'POST',
        signal,
        keepalive: true,
        headers: workshopHeaders(base, { 'Content-Type': 'application/json' }),
        body: JSON.stringify({ ordinal }),
      }),
    searchPassages: (q: string, sourceId?: string, limit = 40, offset = 0, signal?: AbortSignal) =>
      get<PassageHit[]>(`/passages/search${query({ q, source: sourceId, limit, offset })}`, signal),
    highlights: (value: HighlightQuery, signal?: AbortSignal) =>
      request<HighlightResult>(base, 'POST', '/highlights/query', value, signal),
    resurfacing: (date: string, limit = 3, signal?: AbortSignal) =>
      get<Surfacing[]>(`/highlights/resurface${query({ date, limit })}`, signal),
    recordSurfacing: (citationId: string, date: string, action: SurfacingAction, signal?: AbortSignal) =>
      request<void>(base, 'POST', `/highlights/${segment(citationId)}/resurface`, { date, action }, signal),
    exportSources: (format: ExportFormat, ids: readonly string[], signal?: AbortSignal) =>
      send<Blob>(
        `${base}/api/library/export${query({ format, ids: ids.length ? ids.join(',') : undefined })}`,
        { method: 'GET', signal, headers: workshopHeaders(base) },
        response => response.blob(),
      ),
    exportQuery: (format: ExportFormat, query: LibraryQuery, signal?: AbortSignal) =>
      send<Blob>(
        `${base}/api/library/export`,
        {
          method: 'POST',
          signal,
          headers: workshopHeaders(base, { 'Content-Type': 'application/json' }),
          body: JSON.stringify({ format, query }),
        },
        response => response.blob(),
      ),
    // Only service, backups and article URL ingestion are absent in embedded builds; their callers are guarded.
  } satisfies Omit<ApiClient, NativeMethod> as ApiClient;
}
