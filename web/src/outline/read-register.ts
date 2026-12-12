import type { FieldDefinition, PositionQuestion } from '../api/types';
import type { PageDocument } from '../document/contract';
import { matchFieldEntry } from '../table/query';
import { positionFields, positionRelations, readingPassages } from './perspectives';
import { answerRows, earlierKey, verdictAssessments } from './assessments';
import { isCatalogueField } from '../library/details';
import { definedFieldEntries, fieldBedRows, fieldRole } from '../fields/roles';
import { fieldLabel } from '../fields/kinds';
import { aliasesInHeader } from '../notes/aliases';
export interface ReadingField {
  name: string;
  entryId: string;
}
export interface ReadingQuestion {
  id: string;
  holders: string[];
}
/** One reading's value for a criterion; `entryId` is null when the reading leaves it unstated. */
export interface ReadingAnswer {
  slipId: string;
  entryId: string | null;
}
export interface ReadingDisagreement {
  criterion: string;
  questions: ReadingQuestion[];
  answers: ReadingAnswer[];
}

export interface ReadingSlip {
  id: string;
  holderId: string | null;
  gist: ReadingField[];
  work: ReadingField[];
  account: ReadingField[];
  facts: ReadingField[];
  prose: ReadingField[];
  passages: string[];
  relations: string[];
}
export interface ReadingRegister {
  opening: string[];
  remaining: string[];
  sectionId: string | null;
  slips: ReadingSlip[];
  disagreements: ReadingDisagreement[];
}

/** Both lists compared by element, without serializing them. */
function sameList<T>(a: readonly T[], b: readonly T[], same: (a: T, b: T) => boolean = (a, b) => a === b): boolean {
  return a === b || (a.length === b.length && a.every((value, index) => same(value, b[index]!)));
}
const sameFields = (a: ReadingField[], b: ReadingField[]) =>
  sameList(a, b, (a, b) => a.name === b.name && a.entryId === b.entryId);
const sameSlip = (a: ReadingSlip, b: ReadingSlip) =>
  a.id === b.id &&
  a.holderId === b.holderId &&
  sameFields(a.gist, b.gist) &&
  sameFields(a.work, b.work) &&
  sameFields(a.account, b.account) &&
  sameFields(a.facts, b.facts) &&
  sameFields(a.prose, b.prose) &&
  sameList(a.passages, b.passages) &&
  sameList(a.relations, b.relations);
const sameDisagreement = (a: ReadingDisagreement, b: ReadingDisagreement) =>
  a.criterion === b.criterion &&
  sameList(a.questions, b.questions, (a, b) => a.id === b.id && sameList(a.holders, b.holders)) &&
  sameList(a.answers, b.answers, (a, b) => a.slipId === b.slipId && a.entryId === b.entryId);

/** Whether two registers project the same rows, so a recomputation that changed nothing disturbs nothing. */
export function sameRegister(a: ReadingRegister, b: ReadingRegister): boolean {
  return (
    a === b ||
    (a.sectionId === b.sectionId &&
      sameList(a.opening, b.opening) &&
      sameList(a.remaining, b.remaining) &&
      sameList(a.slips, b.slips, sameSlip) &&
      sameList(a.disagreements, b.disagreements, sameDisagreement))
  );
}

const noReading: ReadingRegister = { opening: [], remaining: [], sectionId: null, slips: [], disagreements: [] };

/** Outline shows a register only as its perspective counts, so a note without perspectives projects nothing. */
export function outlineRegister(
  doc: PageDocument,
  definition: (id: string) => FieldDefinition | undefined,
  questions: readonly PositionQuestion[],
  revealAliases: boolean,
  entries?: ReadonlyMap<string, FieldDefinition>,
): ReadingRegister {
  return isReadingSubject(doc) ? readingRegister(doc, definition, questions, revealAliases, false, entries) : noReading;
}

/**
 * Project identities only; authored text and capabilities remain in the shared document. A note's ALSO line presents
 * its aliases, so their entries stay out of the projection unless `revealAliases` asks for them, as Outline does.
 * Read projects every row; with `rows` off only the perspectives and their disagreements are found. `entries` are the
 * note's defined field entries when the caller already has them.
 */
export function readingRegister(
  doc: PageDocument,
  definition: (id: string) => FieldDefinition | undefined,
  questions: readonly PositionQuestion[],
  revealAliases = false,
  rows = true,
  entries?: ReadonlyMap<string, FieldDefinition>,
): ReadingRegister {
  const fieldName = (id: string) => definition(id)?.name;
  doc.outline.version();
  doc.archivedVersion();
  const slips: ReadingSlip[] = [];
  const omitted = new Set<string>();
  const disagreements = new Map<string, ReadingQuestion[]>();
  const criterionEntries = new Map<string, Map<string, string>>();
  const omitSubtree = (id: string) => {
    const start = doc.outline.indexOf(id);
    if (start < 0) return;
    for (let at = start, end = doc.outline.subtreeEnd(start); at < end; at++) omitted.add(doc.outline.idAt(at));
  };
  for (const question of questions)
    if (question.criterion && question.block.page.id === doc.pageId) {
      const group = disagreements.get(question.criterion) ?? [];
      group.push({ id: question.block.block.id, holders: question.holders });
      disagreements.set(question.criterion, group);
      if (rows) omitSubtree(question.block.block.id);
    }
  for (const id of positionRows(doc)) {
    const block = doc.block(id);
    if (!block?.position) continue;
    const fields = positionFields(doc, id, fieldName);
    const named = (name: string) =>
      fields.filter(field => field.name.trim().toLowerCase() === name).map(({ name, entryId }) => ({ name, entryId }));
    const gist = fields.filter(field => fieldRole(definition(field.fieldId)) === 'standfirst');
    const prose = fields.filter(field => fieldRole(definition(field.fieldId)) === 'prose');
    // A criterion asked about under Where they disagree shows there, beside the other readings' answers, not under Facts.
    const facts = fields.filter(
      field =>
        !['standfirst', 'prose'].includes(fieldRole(definition(field.fieldId))) &&
        !['work', 'account'].includes(field.name.trim().toLowerCase()) &&
        !disagreements.has(field.fieldId),
    );
    criterionEntries.set(
      id,
      new Map(
        fields
          .filter(field => disagreements.has(field.fieldId))
          .reverse()
          .map(field => [field.fieldId, field.entryId]),
      ),
    );
    slips.push({
      id,
      holderId: block.position.holder_id,
      gist: gist.map(({ name, entryId }) => ({ name, entryId })),
      work: named('work').filter(
        field =>
          !gist.some(gist => gist.entryId === field.entryId) && !prose.some(prose => prose.entryId === field.entryId),
      ),
      account: named('account').filter(
        field =>
          !gist.some(gist => gist.entryId === field.entryId) && !prose.some(prose => prose.entryId === field.entryId),
      ),
      prose: prose.map(({ name, entryId }) => ({ name, entryId })),
      facts: facts.map(field => ({ name: fieldLabel(definition(field.fieldId) ?? field), entryId: field.entryId })),
      passages: readingPassages(doc, id, gist[0]?.value, fieldName).map(row => row.id),
      relations: positionRelations(doc, id).map(row => row.id),
    });
    if (rows) omitSubtree(id);
  }
  let sectionId: string | null = null;
  if (slips.length) {
    let parent = doc.outline.parentOf(slips[0]!.id);
    while (parent !== doc.pageId) {
      if (doc.block(parent)?.heading) sectionId = parent;
      parent = doc.outline.parentOf(parent);
    }
  }
  const groups = [...disagreements].map(([criterion, questions]): ReadingDisagreement => {
    // Questions naming holders scope the answers to them; any unscoped question asks every holder.
    const scope = questions.every(question => question.holders.length)
      ? new Set(questions.flatMap(question => question.holders))
      : null;
    const answers = slips
      .filter(slip => !scope || (slip.holderId !== null && scope.has(slip.holderId)))
      .map(slip => ({ slipId: slip.id, entryId: criterionEntries.get(slip.id)?.get(criterion) ?? null }));
    return { criterion, questions, answers };
  });
  if (!rows) return { opening: [], remaining: [], sectionId, slips, disagreements: groups };
  // The page's own question answers once, after the perspectives; its assessments leave the ordinary rows.
  const answers = doc.root()?.question ? verdictAssessments(doc, doc.pageId) : null;
  if (answers?.shown)
    for (const block of [answers.shown, ...answers.earlier])
      for (const id of answerRows(doc, block.id)) omitted.add(id);
  const fieldEntries = entries ?? definedFieldEntries(doc, { get: definition });
  const source = !!doc.root()?.source;
  const ordinary: string[] = [];
  for (let at = 0; at < doc.outline.size(); at++) {
    const id = doc.outline.idAt(at),
      block = doc.block(id);
    if (omitted.has(id) || doc.isArchived(id)) continue;
    const field = fieldEntries.get(id),
      name = field?.name;
    if (
      source &&
      doc.outline.parentOf(id) === doc.pageId &&
      isCatalogueField(name ?? matchFieldEntry(block?.text ?? '')?.name ?? '')
    ) {
      omitSubtree(id);
      continue;
    }
    if (!revealAliases && name !== undefined && aliasesInHeader(doc, id, name)) {
      omitSubtree(id);
      continue;
    }
    if (fieldRole(field) === 'standfirst') continue;
    if (block?.heading && doc.outline.children(id).length) {
      const end = doc.outline.subtreeEnd(at);
      let content = false;
      for (let child = at + 1; child < end; child++)
        if (!omitted.has(doc.outline.idAt(child)) && !doc.isArchived(doc.outline.idAt(child))) {
          content = true;
          break;
        }
      if (!content && id !== sectionId) continue;
    }
    ordinary.push(id);
  }
  const ordered = fieldBedRows(doc, ordinary, fieldEntries, doc.pageId, true);
  const boundary = sectionId
    ? ordered.indexOf(sectionId)
    : slips.length
      ? ordered.findIndex(id => doc.outline.indexOf(id) > doc.outline.indexOf(slips[0]!.id))
      : -1;
  return {
    opening: boundary < 0 ? ordered : ordered.slice(0, boundary),
    remaining: boundary < 0 ? [] : ordered.slice(boundary).filter(id => id !== sectionId),
    sectionId,
    slips,
    disagreements: groups,
  };
}

export function readingSlipRows(doc: PageDocument, slip: ReadingSlip, disclosures: ReadonlySet<string>): string[] {
  const values = (fields: ReadingField[]) =>
    fields.flatMap(field => doc.outline.children(field.entryId).filter(id => !doc.isArchived(id)));
  return [
    slip.id,
    ...values(slip.gist),
    ...values(slip.work),
    ...values(slip.account),
    ...values(slip.prose),
    ...slip.relations,
    ...(disclosures.has(`${slip.id}:prose`) ? slip.passages : []),
    ...(disclosures.has(`${slip.id}:facts`) ? values(slip.facts) : []),
  ];
}

/** Rows of a disagreement in reading order: its questions, then each answer's values. */
export function readingDisagreementRows(
  doc: PageDocument,
  group: ReadingDisagreement,
  disclosures: ReadonlySet<string>,
): string[] {
  const verdicts = group.questions.flatMap(question => {
    const { shown, earlier } = verdictAssessments(doc, question.id);
    return [
      ...(shown ? [shown.id] : []),
      ...(disclosures.has(earlierKey(question.id)) ? earlier.map(block => block.id) : []),
    ];
  });
  return [
    ...group.questions.map(question => question.id),
    ...group.answers.flatMap(answer =>
      answer.entryId ? doc.outline.children(answer.entryId).filter(id => !doc.isArchived(id)) : [],
    ),
    ...verdicts,
  ];
}

/** Rows of the page's own question's answer: the current one or newest draft, then earlier ones once unfolded. */
export function readingAnswerRows(doc: PageDocument, disclosures: ReadonlySet<string>): string[] {
  if (!doc.root()?.question) return [];
  const { shown, earlier } = verdictAssessments(doc, doc.pageId);
  if (!shown) return [];
  return [
    ...answerRows(doc, shown.id),
    ...(disclosures.has(earlierKey(doc.pageId)) ? earlier.flatMap(block => answerRows(doc, block.id)) : []),
  ];
}

export function readingCounts(slips: readonly ReadingSlip[]): string {
  const holders = new Set(slips.flatMap(slip => (slip.holderId ? [slip.holderId] : []))).size;
  return `${slips.length} ${slips.length === 1 ? 'perspective' : 'perspectives'} · ${holders} ${holders === 1 ? 'holder' : 'holders'}`;
}

/** Perspectives on this page filed under it, as opposed to under a question or another subject. */
export function localPositionCount(doc: PageDocument): number {
  let count = 0;
  for (const id of positionRows(doc)) if (doc.block(id)?.position?.subject_id === doc.pageId) count++;
  return count;
}

/** The same authored subjects decide the default projection and whether its reading controls apply. */
export function isReadingSubject(doc: PageDocument): boolean {
  if (doc.root()?.kind !== 'page') return false;
  if (doc.root()?.question) return true;
  for (const id of positionRows(doc)) {
    const subject = doc.block(id)?.position?.subject_id;
    if (subject && (subject === doc.pageId || doc.block(subject)?.question)) return true;
  }
  return false;
}

/**
 * The page's perspectives in outline order, read from the few rows the document lists (`citingRows`) rather than by
 * scanning every row; archived ones only when asked for.
 */
export function positionRows(doc: PageDocument, archived = false): string[] {
  if (!archived) doc.archivedVersion();
  const rows: string[] = [];
  for (const row of doc.citingRows())
    if (row.subject !== null && (archived || !doc.isArchived(row.id))) rows.push(row.id);
  return rows;
}
