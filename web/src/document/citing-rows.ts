import { createSignal } from 'solid-js';
import type { Citation } from '../api/types';
import { hasCitationDetail, textTokens } from '../model/text-tokens';
import type { BlockState, CitingRow, OutlineReader } from './contract';

/** What a row's place in its page's apparatus depends on; a cell's raw state satisfies it. */
type RowFacts = Pick<BlockState, 'text' | 'citations' | 'position'>;

const none: readonly string[] = [];
const noRows: readonly CitingRow[] = [];

/** Sources a text names with authored wording or a locator, in order and once each. */
function detailedReferences(text: string): readonly string[] {
  const ids: string[] = [];
  for (const token of textTokens(text)) if (hasCitationDetail(token) && !ids.includes(token.id!)) ids.push(token.id!);
  return ids.length ? ids : none;
}

/**
 * The rows of one page that can give it a siglum: those whose citations quote another source, whose text names a
 * source with authored wording or a locator, or that hold a perspective. The document reports every write to a row
 * and every row that goes away, so the index stays current without anyone walking the page, and a keystroke in an
 * ordinary row changes nothing here. What a perspective's source is stays with its reader, which knows the fields.
 */
export class CitingIndex {
  private readonly entries = new Map<string, CitingRow>();
  private readonly change = createSignal(0);
  private ordered: { change: number; structure: number; rows: readonly CitingRow[] } | undefined;

  constructor(
    private readonly pageId: string,
    private readonly outline: OutlineReader,
  ) {}

  /** The listed rows in outline order. Rows not in the outline yet, or no longer, are left out. */
  rows(): readonly CitingRow[] {
    const change = this.change[0]();
    if (!this.entries.size) return noRows;
    // Only a page that lists rows follows its structure; the rest never wake on an Enter or a Tab.
    const structure = this.outline.version();
    const cached = this.ordered;
    if (cached && cached.change === change && cached.structure === structure) return cached.rows;
    const placed: { at: number; row: CitingRow }[] = [];
    for (const row of this.entries.values()) {
      const at = this.outline.indexOf(row.id);
      if (at >= 0) placed.push({ at, row });
    }
    placed.sort((a, b) => a.at - b.at);
    const rows = placed.map(item => item.row);
    this.ordered = { change, structure, rows };
    return rows;
  }

  /** Re-reads one row after a write to its cell; `undefined` once the cell is gone. The page's own block is no row. */
  sync(id: string, state: RowFacts | undefined) {
    if (id === this.pageId) return;
    const previous = this.entries.get(id);
    const cited = state?.citations.length ? this.citedBy(state.citations) : none;
    const references = state?.text.includes('[[') ? detailedReferences(state.text) : none;
    const subject = state?.position ? state.position.subject_id : null;
    if (!cited.length && !references.length && subject === null) {
      if (previous) {
        this.entries.delete(id);
        this.change[1](value => value + 1);
      }
      return;
    }
    if (
      previous &&
      previous.subject === subject &&
      previous.cited.length === cited.length &&
      previous.cited.every((id, index) => id === cited[index]) &&
      previous.references.length === references.length &&
      previous.references.every((id, index) => id === references[index])
    )
      return;
    this.entries.set(id, { id, subject, cited, references });
    this.change[1](value => value + 1);
  }

  private citedBy(citations: readonly Citation[]): readonly string[] {
    const ids: string[] = [];
    for (const citation of citations)
      if (citation.source_id !== this.pageId && !ids.includes(citation.source_id)) ids.push(citation.source_id);
    return ids.length ? ids : none;
  }
}
