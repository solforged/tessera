import type { BlockState, PageDocument } from '../document/contract';

/** A question's assessments on this page, newest first. */
export function questionAssessments(doc: PageDocument, questionId: string): BlockState[] {
  doc.outline.version();
  const result = [];
  for (let index = 0; index < doc.outline.size(); index++) {
    const block = doc.block(doc.outline.idAt(index));
    if (block?.assessment?.question_id === questionId) result.push(block);
  }
  return result.sort(
    (a, b) =>
      b.assessment!.state.assessed_on.localeCompare(a.assessment!.state.assessed_on) || b.id.localeCompare(a.id),
  );
}

/** Current answer, or the latest decision that ended or skipped an assessment. */
export function assessmentStatus(doc: PageDocument, questionId: string, id: string, accepted: boolean): string {
  if (accepted) return 'Current answer';
  const history = doc.block(questionId)?.question?.state.reading_history ?? [];
  let decision;
  for (let index = history.length - 1; index >= 0; index--)
    if (history[index]!.assessment_id === id) {
      decision = history[index];
      break;
    }
  return decision?.status === 'superseded'
    ? `Superseded on ${decision.on}`
    : decision?.status === 'withdrawn'
      ? `Withdrawn on ${decision.on}`
      : 'Not accepted';
}

/** Read shows the current answer, or else the newest assessment as a draft; the rest fold under Earlier. */
export function verdictAssessments(
  doc: PageDocument,
  questionId: string,
): { shown: BlockState | undefined; earlier: BlockState[] } {
  const assessments = questionAssessments(doc, questionId);
  const shown = assessments.find(block => block.assessment!.accepted) ?? assessments[0];
  return { shown, earlier: assessments.filter(block => block !== shown) };
}

/** An assessment and the arguments authored beneath it; a nested question, assessment or perspective is its own. */
export function answerRows(doc: PageDocument, id: string): string[] {
  const rows = [id];
  const visit = (parent: string) => {
    for (const child of doc.outline.children(parent)) {
      const block = doc.block(child);
      if (doc.isArchived(child) || block?.question || block?.assessment || block?.position) continue;
      rows.push(child);
      visit(child);
    }
  };
  visit(id);
  return rows;
}

/** The fold hiding this row, when it is (or lies under) an earlier answer of the page's own question. */
export function hiddenAnswerKey(doc: PageDocument, id: string): string | undefined {
  if (!doc.root()?.question) return undefined;
  const { earlier } = verdictAssessments(doc, doc.pageId);
  return earlier.some(block => answerRows(doc, block.id).includes(id)) ? earlierKey(doc.pageId) : undefined;
}

export const earlierKey = (questionId: string) => `${questionId}:earlier`;
