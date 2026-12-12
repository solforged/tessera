import { insideProtectedSyntax } from '../core/syntax';
import type { PageDocument, WorkshopClient } from '../document/contract';
import { foldName } from '../model/names';
import { isStableReference, isViewReference, textTokens } from '../model/text-tokens';
import { isJournalReference } from './completion';
import { resolveName } from './names';

export type TitleTargets = Map<string, string>;

/** Hand-typed `[[Title]]` names in `text`, trimmed and deduplicated. */
export function typedTitles(text: string): string[] {
  if (!text.includes('[[')) return [];
  return [
    ...new Set(
      textTokens(text).flatMap(token =>
        token.kind === 'reference' &&
        !isStableReference(token) &&
        !isViewReference(token) &&
        !/[\r\n]/.test(token.value) &&
        !insideProtectedSyntax(text, token.start, 'stored') &&
        token.id!.trim()
          ? [token.id!.trim()]
          : [],
      ),
    ),
  ];
}

/**
 * A hand-typed name links only when one page owns it; ambiguous names wait for a choice. An unknown name creates
 * its page, except a date, which names a journal and stays as typed when that day has none.
 */
export async function titleTargets(
  workshop: WorkshopClient,
  titles: readonly string[],
  createPage: (title: string) => Promise<string | undefined> = title => workshop.createPage(title),
): Promise<TitleTargets> {
  const targets: TitleTargets = new Map();
  for (const title of titles) {
    const key = foldName(title);
    if (isJournalReference(title)) {
      const target = (await workshop.api.complete(title, 20)).find(
        block => block.kind === 'journal' && block.text === title,
      )?.id;
      if (target) targets.set(key, target);
      continue;
    }
    const matches = await resolveName(workshop, title);
    if (matches.length > 1) continue;
    if (matches.length === 1) {
      targets.set(key, matches[0]!.page.id);
      continue;
    }
    const target = await createPage(title);
    if (target) targets.set(key, target);
  }
  return targets;
}

/** A lookup can outlive a split, a return to the editor, or a change of page. Check before creating as well as writing. */
export async function linkBlockTitles(workshop: WorkshopClient, doc: PageDocument, id: string, left: () => boolean) {
  const original = doc.block(id)?.text;
  if (!original) return;
  const titles = typedTitles(original);
  if (!titles.length) return;
  const held = workshop.open(doc.pageId);
  try {
    // Enter queues its editor handoff after committing the row. Even a cached lookup must see that handoff.
    await Promise.resolve();
    const targets = await titleTargets(workshop, titles, async title => {
      if (!left()) return undefined;
      const text = held.block(id)?.text;
      return text && (text === original || typedTitles(text).includes(title)) ? workshop.createPage(title) : undefined;
    });
    if (!targets.size || !left()) return;
    const text = held.block(id)?.text;
    if (text) held.rewriteText(id, text, withLinkedTitles(text, targets));
  } finally {
    held.release();
  }
}

/** Rewrites resolved names as stable references, retaining the wording of every hand-typed occurrence. */
export function withLinkedTitles(text: string, targets: TitleTargets): string {
  return textTokens(text)
    .map(token => {
      const target =
        token.kind === 'reference' &&
        !isStableReference(token) &&
        !isViewReference(token) &&
        !/[\r\n]/.test(token.value) &&
        !insideProtectedSyntax(text, token.start, 'stored')
          ? targets.get(foldName(token.id!))
          : undefined;
      const label = token.alias ?? token.id?.trim();
      return target
        ? `[[${target}|${label}${token.locator === undefined ? '' : `|${token.locator}`}]]`
        : text.slice(token.start, token.end);
    })
    .join('');
}
