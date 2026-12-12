import { matchesWideTouch } from './viewport';

/**
 * Opening beside has one modifier everywhere: ⌘ on Apple keyboards, Ctrl elsewhere (on a Mac, Ctrl-click is the
 * context menu). Shift stays free for selecting text and ranges.
 */
export const mac = /Mac|iPhone|iPad/.test(navigator.platform);

export const besideKey = mac ? '⌘' : 'Ctrl';
/** Tooltip suffix for controls that open something. */
export const besideHint = `${besideKey}-click opens beside`;

export const besideNeedsWidth = 'Needs a wider window to open beside.';

const modifierNames: Record<string, string> = { '⌃': 'Ctrl', '⌘': 'Ctrl', '⌥': 'Alt', '⇧': 'Shift' };
const modifierOrder = ['Ctrl', 'Alt', 'Shift'];

/**
 * One key chord in the spec's notation (`⌘E`, `⌃⇧F`, `⌥⌘N`) as this keyboard names it: unchanged on Apple, `Ctrl+E`,
 * `Ctrl+Shift+F`, `Ctrl+Alt+N` elsewhere, where ⌘ is the Ctrl the shortcut is dispatched on. Keys without a leading
 * modifier (`Space z`, `<<`) are literal.
 */
export function keyLabel(chord: string): string {
  if (mac) return chord;
  const lead = /^[⌃⌘⌥⇧]+/.exec(chord)?.[0];
  if (!lead) return chord;
  const names = new Set([...lead].map(glyph => modifierNames[glyph]!));
  return [...modifierOrder.filter(name => names.has(name)), chord.slice(lead.length)].join('+');
}

/** A command's bindings for display, alternatives separated by a slash. */
export function keysLabel(keys: readonly string[]): string {
  return keys.map(keyLabel).join(' / ');
}

/** Whether a click or key press asks to open beside. */
export function opensBeside(event: Pick<MouseEvent, 'metaKey' | 'ctrlKey'> | null | undefined): boolean {
  return !!event && (mac ? event.metaKey : event.ctrlKey);
}

/**
 * A list (Library, an Index, a table or the research desk) fills the pane at its right when there is one, so it stays
 * the list. Without one, the modifier opens a pane there; a wide touch screen always does.
 */
export function listOpensBeside(
  event: Pick<MouseEvent, 'metaKey' | 'ctrlKey'> | null | undefined,
  neighbour: boolean,
): boolean {
  return neighbour || opensBeside(event) || matchesWideTouch();
}
