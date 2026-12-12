import { createSignal } from 'solid-js';
import type { Signal } from 'solid-js';
import { fieldEntryId } from '../core/field-entry';
import type { BlockState, CapabilityKind } from './contract';

/** What a row's membership depends on; a cell's raw state satisfies it. */
type RowFacts = Pick<BlockState, 'question' | 'quote' | 'task' | 'project' | 'manual_types' | 'text'>;

const kinds: readonly CapabilityKind[] = ['question', 'quote', 'task', 'project', 'manual', 'entry'];
const byKind = <T>(make: () => T) => Object.fromEntries(kinds.map(kind => [kind, make()])) as Record<CapabilityKind, T>;

/**
 * The rows of one page that hold a question, quote, task or project, carry manual types, or are wholly one reference
 * (the shape of a field entry), for readers that only need to know which and whether any. They are not citing rows. The
 * document reports every write to a row and every row that goes away, so the sets stay current without anyone walking
 * the page, and a keystroke that changes none of these changes nothing here.
 */
export class CapabilityRows {
  private readonly rows = byKind(() => new Set<string>());
  private readonly lists = byKind<readonly string[] | null>(() => null);
  private readonly changes: Record<CapabilityKind, Signal<number>> = byKind(() => createSignal(0));

  constructor(private readonly pageId: string) {}

  /** The listed rows, archived ones included. The list is replaced only when a row gains or loses the capability. */
  ids(kind: CapabilityKind): readonly string[] {
    this.changes[kind][0]();
    return (this.lists[kind] ??= [...this.rows[kind]]);
  }

  /** Re-reads one row after a write to its cell; `undefined` once the cell is gone. The page's own block is no row. */
  sync(id: string, state: RowFacts | undefined) {
    if (id === this.pageId) return;
    this.track('question', id, !!state?.question);
    this.track('quote', id, !!state?.quote);
    this.track('task', id, !!state?.task);
    this.track('project', id, !!state?.project);
    this.track('manual', id, !!state?.manual_types.length);
    this.track('entry', id, !!state && state.text.includes('[[') && fieldEntryId(state.text) !== null);
  }

  private track(kind: CapabilityKind, id: string, present: boolean) {
    const rows = this.rows[kind];
    if (rows.has(id) === present) return;
    if (present) rows.add(id);
    else rows.delete(id);
    this.lists[kind] = null;
    this.changes[kind][1](value => value + 1);
  }
}
