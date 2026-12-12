import type { FieldDefinition, FieldRole } from '../api/types';
import { fieldEntryId } from '../core/field-entry';
import type { PageDocument } from '../document/contract';
import { fieldRole, fieldRoles, roleDescriptions, roleLabels } from '../model/fields';

export { fieldRole, fieldRoles, roleDescriptions, roleLabels, type FieldRole };

/**
 * Every row whose whole text references a defined field, in outline order. The document lists the rows shaped like an
 * entry, so only they are read, never the rest of the page; every projection asks the result.
 */
export function definedFieldEntries(
  doc: Pick<PageDocument, 'block' | 'outline' | 'capabilityIds'>,
  definitions: Pick<ReadonlyMap<string, FieldDefinition>, 'get'>,
): Map<string, FieldDefinition> {
  const found: { id: string; at: number; field: FieldDefinition }[] = [];
  for (const id of doc.capabilityIds('entry')) {
    const field = definitions.get(fieldEntryId(doc.block(id)?.text ?? '') ?? ''),
      at = doc.outline.indexOf(id);
    if (field && at >= 0) found.push({ id, at, field });
  }
  found.sort((a, b) => a.at - b.at);
  return new Map(found.map(({ id, field }) => [id, field]));
}

const rank: Record<FieldRole, number> = { standfirst: 0, attribute: 1, citation: 1, prose: 2 };

/**
 * Project each owner's standfirst, compact bed and prose before its ordinary children. `visible` is a subset of the
 * outline in outline order when `preorder` holds; then a page whose owners already lead with their entries in bed order
 * keeps its list as is. Otherwise the rows come back in outline order, beds first.
 */
export function fieldBedRows(
  doc: Pick<PageDocument, 'outline'>,
  visible: string[],
  entries: ReadonlyMap<string, FieldDefinition>,
  root: string,
  preorder = false,
): string[] {
  if (preorder) {
    if (!entries.size) return visible;
    const owners = new Set<string>();
    for (const id of entries.keys()) owners.add(doc.outline.parentOf(id));
    let ordered = true;
    for (const owner of owners) {
      let last = 0,
        plain = false;
      for (const child of doc.outline.children(owner)) {
        const field = entries.get(child);
        if (!field) {
          plain = true;
          continue;
        }
        const at = rank[fieldRole(field)];
        if (plain || at < last) {
          ordered = false;
          break;
        }
        last = at;
      }
      if (!ordered) break;
    }
    if (ordered) return visible;
  }
  const shown = new Set(visible),
    result: string[] = [];
  const visit = (parent: string) => {
    const children = doc.outline.children(parent);
    let fields: string[] | undefined;
    for (const id of children) if (entries.has(id)) (fields ??= []).push(id);
    let sequence: readonly string[] = children;
    if (fields) {
      fields.sort((a, b) => rank[fieldRole(entries.get(a))] - rank[fieldRole(entries.get(b))]);
      sequence = [...fields, ...children.filter(id => !entries.has(id))];
    }
    for (const id of sequence) {
      if (shown.has(id)) result.push(id);
      visit(id);
    }
  };
  if (shown.has(root)) result.push(root);
  visit(root);
  return result;
}
