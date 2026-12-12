import { opensBeside } from '../core/beside';
import { cursorCharLeft, cursorCharRight, selectCharLeft, selectCharRight, standardKeymap } from '@codemirror/commands';
import { Compartment, EditorSelection, EditorState, Facet, Prec, StateEffect, StateField } from '@codemirror/state';
import type { ChangeDesc, Extension } from '@codemirror/state';
import { Decoration, drawSelection, EditorView, keymap, ViewPlugin, WidgetType } from '@codemirror/view';
import type { DecorationSet, ViewUpdate } from '@codemirror/view';
import type * as VimModule from '@replit/codemirror-vim';
import type { Caret } from '../core/contract';
import { isStableReference, textTokens } from '../document/text-tokens';
import type { FieldKind, NameMatch } from '../api/types';
import { kindLabels, kindNoun } from '../fields/kinds';
import { guessFieldKind } from '../fields/value-reading';
import { fieldEntryId } from '../core/field-entry';
import { matchFieldEntry } from '../table/query';
import { glyphElement, type IconName } from '../ui/glyphs';
import type { Token } from '../document/text-tokens';

const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

/** Probe the last unit of a code point so a break lookup never ends between its surrogates. */
export function graphemeAt(text: string, offset: number) {
  const index = (text.codePointAt(offset) ?? 0) > 0xffff ? offset + 1 : offset;
  return graphemes.segment(text).containing(index);
}

/** Keep UTF-16 editor positions on extended-grapheme boundaries, including Indic conjuncts. */
export function graphemeBoundary(text: string, offset: number, forward: boolean): number {
  if (offset === 0 || offset === text.length) return offset;
  const segment = graphemeAt(text, offset);
  return !segment || segment.index === offset
    ? offset
    : forward
      ? segment.index + segment.segment.length
      : segment.index;
}

export const graphemeSelection = EditorState.transactionFilter.of(transaction => {
  // Composition and ordinary input own their in-progress text; normalize navigation, not writes.
  if (!transaction.selection || transaction.docChanged) return transaction;
  const text = transaction.state.doc.toString();
  const ranges = transaction.selection.ranges.map((range, index) => {
    const previous = transaction.startState.selection.ranges[index] ?? transaction.startState.selection.main;
    // Reversing Shift through a cluster should shrink the selection, not snap it open again.
    const stepping = transaction.isUserEvent('select.keyboard') && range.anchor === previous.anchor;
    const head = graphemeBoundary(
      text,
      range.head,
      range.empty || stepping ? range.head >= previous.head : range.head > range.anchor,
    );
    const anchor = range.empty ? head : graphemeBoundary(text, range.anchor, range.anchor > range.head);
    return EditorSelection.range(anchor, head, range.goalColumn, range.bidiLevel ?? undefined, range.assoc);
  });
  const selection = EditorSelection.create(ranges, transaction.selection.mainIndex);
  return selection.eq(transaction.selection, true) ? transaction : [transaction, { selection, sequential: true }];
});

type FieldResolver = (id: string) => string | undefined;
type FieldKindResolver = (name: string) => FieldKind | undefined;
const fieldName = Facet.define<FieldResolver, FieldResolver>({ combine: values => values.at(-1) ?? (() => undefined) });
const fieldKind = Facet.define<FieldKindResolver, FieldKindResolver>({
  combine: values => values.at(-1) ?? (() => undefined),
});

class FieldNameWidget extends WidgetType {
  constructor(private readonly name: string) {
    super();
  }
  eq(other: FieldNameWidget): boolean {
    return this.name === other.name;
  }
  toDOM(): HTMLElement {
    const label = document.createElement('span');
    label.className = 'field-entry-widget';
    label.append(glyphElement('field'), document.createTextNode(this.name));
    return label;
  }
}

function fieldDecoration(state: EditorState): DecorationSet {
  const id = fieldEntryId(state.doc.toString());
  const name = id ? state.facet(fieldName)(id) : undefined;
  return name === undefined
    ? Decoration.none
    : Decoration.set([Decoration.replace({ widget: new FieldNameWidget(name) }).range(0, state.doc.length)]);
}
const fieldDecorations = StateField.define<DecorationSet>({
  create: fieldDecoration,
  update: (value, transaction) =>
    transaction.docChanged || transaction.startState.facet(fieldName) !== transaction.state.facet(fieldName)
      ? fieldDecoration(transaction.state)
      : value,
  provide: field => [EditorView.decorations.from(field), EditorView.atomicRanges.of(view => view.state.field(field))],
});

class FieldIconWidget extends WidgetType {
  eq(): boolean {
    return true;
  }
  toDOM(): HTMLElement {
    const icon = document.createElement('span');
    icon.className = 'field-draft-icon';
    icon.append(glyphElement('field'));
    return icon;
  }
}
class FieldHintWidget extends WidgetType {
  constructor(private readonly hint: string) {
    super();
  }
  eq(other: FieldHintWidget): boolean {
    return this.hint === other.hint;
  }
  toDOM(): HTMLElement {
    const hint = document.createElement('span');
    hint.className = 'field-draft-hint';
    hint.textContent = this.hint;
    return hint;
  }
}
const fieldIcon = Decoration.widget({ widget: new FieldIconWidget(), side: -1 });
const draftName = Decoration.mark({ class: 'field-draft-name' });
/**
 * While `name:: value` is typed, the name already reads as a field label. A trailing hint says the field is
 * new and which kind its value suggests, or names a known field's kind until a value is typed.
 */
export function fieldDraftDecorations(text: string, kindOf: FieldKindResolver): DecorationSet {
  if (fieldEntryId(text) !== null) return Decoration.none;
  const match = matchFieldEntry(text);
  if (!match) return Decoration.none;
  const kind = kindOf(match.name);
  const guess = match.value.trim() ? (guessFieldKind(match.value) ?? 'text') : null;
  const hint = kind
    ? match.value.trim()
      ? null
      : kindLabels[kind]
    : guess
      ? `New ${kindNoun(guess)} field`
      : 'New field';
  const ranges = [fieldIcon.range(0), draftName.range(0, text.indexOf('::') + 2)];
  if (hint) ranges.push(Decoration.widget({ widget: new FieldHintWidget(hint), side: 1 }).range(text.length));
  return Decoration.set(ranges, true);
}
const fieldDrafts = StateField.define<DecorationSet>({
  create: state => fieldDraftDecorations(state.doc.toString(), state.facet(fieldKind)),
  update: (value, transaction) =>
    transaction.docChanged || transaction.startState.facet(fieldKind) !== transaction.state.facet(fieldKind)
      ? fieldDraftDecorations(transaction.state.doc.toString(), transaction.state.facet(fieldKind))
      : value.map(transaction.changes),
  provide: field => EditorView.decorations.from(field),
});

/** Whole field entries retain their raw text but expose only atomic name widgets; shorthand being typed shows as a draft label. */
export function fieldEntryExtension(resolve: FieldResolver, kindOf: FieldKindResolver = () => undefined): Extension {
  return [
    fieldName.of(resolve),
    fieldKind.of(kindOf),
    fieldDecorations,
    fieldDrafts,
    EditorView.domEventHandlers({
      keydown: (event, view) => {
        if (event.altKey || event.ctrlKey || event.metaKey || !view.state.field(fieldDecorations).size) return false;
        if (event.key === 'ArrowLeft') return (event.shiftKey ? selectCharLeft : cursorCharLeft)(view);
        if (event.key === 'ArrowRight') return (event.shiftKey ? selectCharRight : cursorCharRight)(view);
        return false;
      },
    }),
    EditorState.transactionFilter.of(transaction => {
      const state = transaction.state;
      const id = fieldEntryId(state.doc.toString());
      if (!id || state.facet(fieldName)(id) === undefined) return transaction;
      const end = state.doc.length;
      const boundary = (offset: number) => (offset > 0 && offset < end ? (offset < end / 2 ? 0 : end) : offset);
      const ranges = state.selection.ranges.map(range =>
        EditorSelection.range(boundary(range.anchor), boundary(range.head)),
      );
      const selection = EditorSelection.create(ranges, state.selection.mainIndex);
      return selection.eq(state.selection) ? transaction : [transaction, { selection, sequential: true }];
    }),
  ];
}
const refreshLabels = StateEffect.define<null>();

class ReferenceWidget extends WidgetType {
  constructor(
    readonly label: string,
    readonly length: number,
    readonly token: Token,
    readonly ambiguous: boolean,
    readonly choose?: EditorHooks['referenceMenu'],
    readonly citation = false,
    readonly open?: EditorHooks['openReference'],
    readonly icon?: IconName,
    readonly unresolved = false,
  ) {
    super();
  }
  eq(other: ReferenceWidget): boolean {
    return (
      this.label === other.label &&
      this.length === other.length &&
      this.token.start === other.token.start &&
      this.token.id === other.token.id &&
      this.token.locator === other.token.locator &&
      this.ambiguous === other.ambiguous &&
      this.citation === other.citation &&
      this.icon === other.icon &&
      this.unresolved === other.unresolved
    );
  }
  toDOM(view: EditorView): HTMLElement {
    const dom = document.createElement('span');
    dom.className =
      this.token.kind === 'tag'
        ? 'outline-tag'
        : `outline-reference${this.ambiguous ? ' outline-reference-ambiguous' : ''}${this.citation ? ' outline-citation' : ''}`;
    if (this.unresolved) dom.classList.add('outline-reference-unresolved');
    if (this.icon) dom.append(glyphElement(this.icon));
    dom.append(document.createTextNode(this.label));
    if (this.citation) dom.dataset.citation = '';
    if (this.token.locator !== undefined) dom.dataset.locator = this.token.locator;
    if (this.token.locator) {
      const locator = document.createElement('span');
      locator.className = 'reference-locator';
      locator.textContent = `\u2009${this.token.locator}`;
      dom.append(locator);
    }
    if (this.ambiguous) {
      const mark = document.createElement('sup');
      mark.textContent = '?';
      dom.append(mark);
      dom.setAttribute('aria-haspopup', 'menu');
      dom.setAttribute('role', 'button');
      dom.tabIndex = 0;
      dom.addEventListener('keydown', event => {
        if ((event.key === 'Enter' || event.key === ' ') && this.choose) {
          event.preventDefault();
          event.stopPropagation();
          this.choose(this.token, dom);
        }
      });
    }
    dom.addEventListener('mousedown', event => {
      event.preventDefault();
      event.stopPropagation();
    });
    // A click or tap puts the caret at the nearer end, measured along the label's lines, so the row keeps its shape.
    dom.addEventListener('click', event => {
      event.preventDefault();
      event.stopPropagation();
      if (this.ambiguous && this.choose) {
        this.choose(this.token, dom);
        return;
      }
      if (opensBeside(event) && this.open) {
        this.open(this.token, true);
        return;
      }
      const lines = [...dom.getClientRects()];
      const line = Math.max(
        0,
        lines.findIndex(rect => event.clientY <= rect.bottom),
      );
      const box = lines[line] ?? dom.getBoundingClientRect();
      const along = (line + (event.clientX - box.left) / Math.max(1, box.width)) / Math.max(1, lines.length);
      view.dispatch({ selection: { anchor: view.posAtDOM(dom) + (along > 0.5 ? this.length : 0) } });
      view.focus();
    });
    return dom;
  }
}

/** Where the alias of a stable reference begins, past its hidden `[[id|`, when the caret is in the alias or closer. */
function aliasStart(token: Token, head: number): number | null {
  if (!isStableReference(token) || token.alias === undefined) return null;
  const start = token.start + 2 + token.id!.length + 1;
  return head >= start && head < token.end ? start : null;
}

/** The hidden `[[id|` of a reference whose alias is being typed: its title stands in, so the ID never shows. */
class AliasTargetWidget extends ReferenceWidget {
  constructor(title: string, length: number, token: Token, open?: EditorHooks['openReference']) {
    super(
      `[[${title}|`,
      length,
      { start: token.start, end: token.end, kind: 'reference', value: token.value, id: token.id },
      false,
      undefined,
      false,
      open,
    );
  }
}

/**
 * Endpoints remain atomic; placing the caret inside a token exposes its source, except that a stable target's ID
 * never shows: while the alias after it is typed, the target reads as its title and only the alias and closer are
 * text. A whole field entry is the field widget's job; a whole-text reference to anything else, such as a choice
 * value, still gets a label.
 */
export function referenceDecorations(
  text: string,
  head: number,
  label: EditorHooks['label'],
  isField: (id: string) => boolean = () => true,
  names?: EditorHooks['nameMatches'],
  choose?: EditorHooks['referenceMenu'],
  isSource?: EditorHooks['isSource'],
  open?: EditorHooks['openReference'],
  tag?: EditorHooks['tag'],
): DecorationSet {
  const whole = fieldEntryId(text);
  if (whole !== null && isField(whole)) return Decoration.none;
  return Decoration.set(
    textTokens(text).flatMap(token => {
      if (token.kind === 'tag') {
        if (head > token.start && head < token.end) return [];
        const presentation = tag?.(token.value, token.id);
        return [
          Decoration.replace({
            inclusive: false,
            widget: new ReferenceWidget(
              `#${presentation?.name || token.alias || token.value || token.id}`,
              token.end - token.start,
              token,
              false,
              undefined,
              false,
              open,
              presentation?.icon,
              presentation?.unresolved,
            ),
          }).range(token.start, token.end),
        ];
      }
      if (token.kind !== 'reference' || /[\r\n]/.test(token.value)) return [];
      if (head > token.start && head < token.end) {
        const alias = aliasStart(token, head);
        return alias === null
          ? []
          : [
              Decoration.replace({
                inclusive: false,
                widget: new AliasTargetWidget(label(token.id!) || '…', alias - token.start, token, open),
              }).range(token.start, alias),
            ];
      }
      const stable = /^[0-9A-HJKMNP-TV-Z]{26}$/i.test(token.id!);
      const ambiguous = !stable && (names?.(token.id!)?.length ?? 0) > 1;
      return [
        Decoration.replace({
          inclusive: false,
          widget: new ReferenceWidget(
            token.alias || label(token.id!) || token.id!,
            token.end - token.start,
            token,
            ambiguous,
            choose,
            !!(token.alias || token.locator) && !!isSource?.(token.id!),
            open,
          ),
        }).range(token.start, token.end),
      ];
    }),
  );
}

function references(hooks: EditorHooks) {
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = referenceDecorations(
          view.state.doc.toString(),
          view.state.selection.main.head,
          hooks.label,
          id => view.state.facet(fieldName)(id) !== undefined,
          hooks.nameMatches,
          hooks.referenceMenu,
          hooks.isSource,
          hooks.openReference,
          hooks.tag,
        );
      }
      update(update: ViewUpdate) {
        if (
          update.docChanged ||
          update.selectionSet ||
          update.startState.facet(fieldName) !== update.state.facet(fieldName) ||
          update.transactions.some(transaction => transaction.effects.some(effect => effect.is(refreshLabels)))
        ) {
          this.decorations = referenceDecorations(
            update.state.doc.toString(),
            update.state.selection.main.head,
            hooks.label,
            id => update.state.facet(fieldName)(id) !== undefined,
            hooks.nameMatches,
            hooks.referenceMenu,
            hooks.isSource,
            hooks.openReference,
            hooks.tag,
          );
        }
      }
    },
    {
      decorations: plugin => plugin.decorations,
      provide: plugin => EditorView.atomicRanges.of(view => view.plugin(plugin)?.decorations ?? Decoration.none),
    },
  );
}

const pairs: Record<string, { open: string; close: string }> = {
  '[': { open: '[[', close: ']]' },
  '(': { open: '((', close: '))' },
};
const closers: Record<string, { open: string; close: string }> = { ']': pairs['[']!, ')': pairs['(']! };
/**
 * As in Roam and Logseq, a second `[` or `(` closes its pair, and typing a closer inside an open pair steps
 * over the one already there. Returns the text to insert at `at` and the caret after it, or null for plain input.
 */
export function pairInput(doc: string, at: number, text: string): { insert: string; caret: number } | null {
  const pair = pairs[text];
  if (pair) {
    const before = doc.slice(Math.max(0, at - 2), at);
    if (before.at(-1) !== text || before === pair.open || doc[at] === pair.close[0]) return null;
    return { insert: text + pair.close, caret: at + 1 };
  }
  const closer = closers[text];
  if (!closer || doc[at] !== text) return null;
  const prefix = doc.slice(0, at);
  return prefix.lastIndexOf(closer.open) > prefix.lastIndexOf(closer.close) ? { insert: '', caret: at + 1 } : null;
}
/**
 * An opener typed over a selection. The first `[` or `(` stays in front of the selection; the second surrounds
 * it and leaves the caret before the closer. A whole `[[` or `((` in one input surrounds at once. Null means
 * the key should replace the selection, including a third opener.
 */
export function pairSelection(
  doc: string,
  from: number,
  to: number,
  text: string,
): { before: string; after: string; anchor: number; head: number } | null {
  if (from >= to) return null;
  const pair = text === '[[' || text === '((' ? pairs[text[0]!] : pairs[text];
  if (!pair || (text !== pair.open[0] && text !== pair.open)) return null;
  const preceding = doc.slice(Math.max(0, from - pair.open.length), from);
  if (preceding.endsWith(pair.open)) return null;
  const open = text === pair.open ? pair.open : pair.open[0]!;
  if (open.length === 1 && !preceding.endsWith(open))
    return { before: open, after: '', anchor: from + 1, head: to + 1 };
  const have = doc.startsWith(pair.close, to) ? pair.close.length : doc.startsWith(pair.close[0]!, to) ? 1 : 0;
  const caret = to + open.length;
  return { before: open, after: pair.close.slice(have), anchor: caret, head: caret };
}
export function applyBracketInput(view: EditorView, from: number, to: number, text: string): boolean {
  const range = view.state.selection.main;
  if (view.state.selection.ranges.length > 1 || range.from !== from || range.to !== to) return false;
  if (from !== to) {
    const wrapped = pairSelection(view.state.doc.toString(), from, to, text);
    if (!wrapped) return false;
    view.dispatch({
      changes: wrapped.after
        ? [
            { from, insert: wrapped.before },
            { from: to, insert: wrapped.after },
          ]
        : { from, insert: wrapped.before },
      selection: { anchor: wrapped.anchor, head: wrapped.head },
      userEvent: 'input.type',
    });
    return true;
  }
  const result = pairInput(view.state.doc.toString(), from, text);
  if (!result) return false;
  view.dispatch(
    result.insert
      ? { changes: { from, insert: result.insert }, selection: { anchor: result.caret }, userEvent: 'input.type' }
      : { selection: { anchor: result.caret }, userEvent: 'select' },
  );
  return true;
}
const bracketPairs = EditorView.inputHandler.of((view, from, to, text) => applyBracketInput(view, from, to, text));

/**
 * Backspace at the start of an alias would delete the hidden `|` and join the alias onto the ID. An empty alias
 * gives up its `|` and the caret leaves the reference, which reads as its title again; any other alias keeps its
 * text and the caret steps in front of the reference, as Left does. Other deletions and rewrites are untouched.
 */
export const aliasBackspace = EditorState.transactionFilter.of(transaction => {
  const { startState } = transaction;
  const caret = startState.selection.main;
  if (
    !transaction.docChanged ||
    !transaction.isUserEvent('delete') ||
    !caret.empty ||
    startState.selection.ranges.length > 1
  )
    return transaction;
  const token = textTokens(startState.doc.toString()).find(token => aliasStart(token, caret.head) === caret.head);
  if (!token) return transaction;
  const changes: { from: number; to: number; inserted: number }[] = [];
  transaction.changes.iterChangedRanges((from, to, fromB, toB) => changes.push({ from, to, inserted: toB - fromB }));
  const [change] = changes;
  if (changes.length !== 1 || !change || change.from < token.start || change.to !== caret.head || change.inserted)
    return transaction;
  return token.alias === '' && token.locator === undefined
    ? {
        changes: { from: caret.head - 1, to: caret.head },
        selection: { anchor: token.end - 1 },
        userEvent: 'delete.backward',
        scrollIntoView: true,
      }
    : { selection: { anchor: token.start }, userEvent: 'select', scrollIntoView: true };
});

const setDraft = StateEffect.define<{ from: number; to: number } | null>();
const draftMark = Decoration.mark({ class: 'outline-reference-draft' });
/** The `[[query]]` a picker is completing, tinted until a choice replaces it. */
const draftReference = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update: (value, transaction) => {
    for (const effect of transaction.effects)
      if (effect.is(setDraft)) {
        const range = effect.value;
        const to = range ? Math.min(range.to, transaction.state.doc.length) : 0;
        return range && to > range.from ? Decoration.set([draftMark.range(range.from, to)]) : Decoration.none;
      }
    return value.map(transaction.changes);
  },
  provide: field => EditorView.decorations.from(field),
});

export interface EditorHooks {
  text(text: string, caret: Caret, group?: number): void;
  /** Saved-text rewrites move completion-owned boundaries without reporting new authored input. */
  rewrite?(id: string, before: string, after: string): void;
  /** Typed or composed text before the editor inserts it; true when the hook applied it itself. */
  input(view: EditorView, from: number, to: number, text: string): boolean;
  label(id: string): string | undefined;
  isSource?(id: string): boolean;
  tag?(title: string, id?: string): { name: string; icon?: IconName; unresolved?: boolean } | undefined;
  nameMatches?(name: string): NameMatch[] | undefined;
  referenceMenu?(token: Token, anchor: HTMLElement): void;
  openReference?(token: Token, beside: boolean): void;
  selection(caret: Caret): void;
  /** While true, a selection restore must not scroll this editor or its ancestors. */
  suppressScroll?(): boolean;
  key(event: KeyboardEvent, view: EditorView): boolean;
  blur(): void;
  composition(active: boolean, committed?: string): void;
  mode(mode: 'insert' | 'normal' | 'visual'): void;
}

/** Workshop undo owns plain u only when Vim has no operator, prefix or count to finish. */
export function vimUndoKey(
  event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>,
  state:
    | (Pick<VimModule.vimState, 'insertMode' | 'visualMode' | 'exMode' | 'expectLiteralNext'> & {
        inputState: Pick<
          VimModule.InputStateInterface,
          'keyBuffer' | 'prefixRepeat' | 'motionRepeat' | 'operator' | 'motion' | 'registerName'
        >;
      })
    | null
    | undefined,
): boolean {
  if (
    event.key !== 'u' ||
    event.metaKey ||
    event.ctrlKey ||
    event.altKey ||
    event.shiftKey ||
    !state ||
    state.insertMode ||
    state.visualMode ||
    state.exMode ||
    state.expectLiteralNext
  )
    return false;
  const input = state.inputState;
  return (
    !input.keyBuffer.length &&
    !input.prefixRepeat.length &&
    !input.motionRepeat.length &&
    !input.operator &&
    !input.motion &&
    !input.registerName
  );
}

/** Toggle authored emphasis without changing the selected words or surrounding source. */
export function emphasisChange(text: string, from: number, to: number, marker: '*' | '**') {
  const width = marker.length;
  const hasMarker = (value: string, end: boolean) => {
    const run = (end ? /\*+$/ : /^\*+/).exec(value)?.[0].length ?? 0;
    return width === 1 ? run % 2 === 1 : run >= 2;
  };
  if (to - from >= width * 2 && hasMarker(text.slice(from, to), false) && hasMarker(text.slice(from, to), true)) {
    const insert = text.slice(from + width, to - width);
    return { from, to, insert, anchor: from, head: from + insert.length };
  }
  if (hasMarker(text.slice(0, from), true) && hasMarker(text.slice(to), false)) {
    return { from: from - width, to: to + width, insert: text.slice(from, to), anchor: from - width, head: to - width };
  }
  return { from, to, insert: marker + text.slice(from, to) + marker, anchor: from + width, head: to + width };
}

function toggleEmphasis(view: EditorView, marker: '*' | '**'): boolean {
  if (view.state.readOnly || view.state.selection.ranges.length !== 1) return false;
  const selection = view.state.selection.main;
  const change = emphasisChange(view.state.doc.toString(), selection.from, selection.to, marker);
  view.dispatch({
    changes: { from: change.from, to: change.to, insert: change.insert },
    selection: { anchor: change.anchor, head: change.head },
    userEvent: 'input.emphasis',
  });
  return true;
}

/** Vim loads on first use; most sessions never turn it on. */
let vimModule: Promise<typeof VimModule> | undefined;
/** Tracks an accepted token while native editing continues outside it. Editing the token revokes only its replacement. */
export class PendingEditorRange {
  constructor(public range: { from: number; to: number } | null) {}
  map(changes: ChangeDesc): void {
    const range = this.range;
    if (!range) return;
    changes.iterChangedRanges((from, to) => {
      if ((from < range.to && to > range.from) || (from === to && from > range.from && from < range.to))
        this.range = null;
    });
    if (this.range) this.range = { from: changes.mapPos(range.from, 1), to: changes.mapPos(range.to, -1) };
  }
}
/** Ancestor scroll positions, so a contenteditable focus can be undone if the browser still scrolls the caret into view. */
function captureScroll(start: Node): { restore(): void } {
  const saved: { el: Element; top: number; left: number }[] = [];
  const seen = new Set<Element>();
  const remember = (el: Element | null) => {
    if (!el || seen.has(el)) return;
    seen.add(el);
    saved.push({ el, top: el.scrollTop, left: el.scrollLeft });
  };
  for (let node: Node | null = start; node; node = node.parentNode) if (node instanceof Element) remember(node);
  remember(document.scrollingElement);
  return {
    restore() {
      for (const item of saved) {
        if (item.el.scrollTop !== item.top) item.el.scrollTop = item.top;
        if (item.el.scrollLeft !== item.left) item.el.scrollLeft = item.left;
      }
    },
  };
}

/** A single retained CM instance moves between row hosts; composition never moves it. */
export class PaneEditor {
  readonly view: EditorView;
  private readonly vimConfig = new Compartment();
  private readonly fieldConfig = new Compartment();
  private replacing = false;
  id = '';
  composing = false;
  private useVim = false;
  private wantVim = false;
  private vimApi: typeof VimModule | null = null;
  private vimGroup = 0;
  private readonly pendingRanges = new Set<{ id: string; tracker: PendingEditorRange }>();

  constructor(private readonly hooks: EditorHooks) {
    this.view = new EditorView({
      state: EditorState.create({
        extensions: [
          EditorView.lineWrapping,
          graphemeSelection,
          drawSelection(),
          references(hooks),
          EditorView.inputHandler.of((view, from, to, text) => hooks.input(view, from, to, text)),
          bracketPairs,
          aliasBackspace,
          draftReference,
          keymap.of([
            { key: 'Mod-b', run: view => toggleEmphasis(view, '**'), preventDefault: true },
            { key: 'Mod-i', run: view => toggleEmphasis(view, '*'), preventDefault: true },
          ]),
          keymap.of(standardKeymap),
          EditorView.theme({
            '&': { background: 'transparent', color: 'inherit', font: 'inherit' },
            '.cm-content': {
              padding: '0',
              minHeight: 'var(--cm-min-height, 24px)',
              fontFamily: 'inherit',
              caretColor: 'var(--accent)',
            },
            '.cm-content:focus-visible': { outline: 'none' },
            '.cm-line': { padding: '0' },
            '&.cm-focused': { outline: 'none' },
            '.cm-scroller': { font: 'inherit', overflow: 'visible', lineHeight: 'inherit' },
            '.cm-selectionBackground, &.cm-focused .cm-selectionBackground': { background: 'var(--text-selection)' },
            '.cm-cursor, .cm-dropCursor': {
              borderLeftColor: 'var(--cm-cursor-color, currentColor)',
              borderLeftWidth: '2px',
            },
            '&.cm-focused .cm-fat-cursor': { background: 'currentColor', color: 'var(--canvas)', outline: 'none' },
            '&:not(.cm-focused) .cm-fat-cursor': { outline: '1px solid currentColor' },
          }),
          this.vimConfig.of([]),
          this.fieldConfig.of(fieldEntryExtension(() => undefined)),
          Prec.highest(
            EditorView.domEventHandlers({
              keydown: (event, view) => {
                if (event.isComposing || this.composing || view.composing || event.keyCode === 229) return false;
                return this.hooks.key(event, view);
              },
              blur: () => {
                if (!this.replacing && !this.composing) this.hooks.blur();
                return false;
              },
              compositionstart: () => {
                this.composing = true;
                this.hooks.composition(true);
                return false;
              },
              compositionend: event => {
                this.composing = false;
                this.hooks.composition(false, event.data);
                return false;
              },
            }),
          ),
          // A page that opens at its top restores the caret without EditorView.scrollIntoView moving the pane.
          EditorView.scrollHandler.of(() => hooks.suppressScroll?.() ?? false),
          EditorView.updateListener.of(update => {
            for (const pending of this.pendingRanges)
              if (pending.id === this.id && update.docChanged) pending.tracker.map(update.changes);
            const caret = { id: this.id, offset: update.state.selection.main.head };
            if (!this.replacing && this.id && update.docChanged)
              this.hooks.text(update.state.doc.toString(), caret, this.useVim ? this.vimGroup : undefined);
            if (!this.replacing && this.id && (update.selectionSet || update.docChanged)) this.hooks.selection(caret);
            this.reportMode();
          }),
        ],
      }),
    });
    this.view.contentDOM.setAttribute('aria-label', 'Note text');
    // CM skips extension key handlers during composition. The native commit
    // key belongs to the IME, not contenteditable's default newline insertion.
    this.view.contentDOM.addEventListener(
      'keydown',
      event => {
        if (
          event.key === 'Enter' &&
          (this.composing || this.view.composing || event.isComposing || event.keyCode === 229)
        ) {
          event.preventDefault();
          event.stopImmediatePropagation();
        }
      },
      true,
    );
  }

  configure(enabled: boolean): void {
    this.wantVim = enabled;
    if (!enabled) {
      if (!this.useVim) return;
      this.useVim = false;
      this.view.dispatch({ effects: this.vimConfig.reconfigure([]) });
      this.reportMode();
      return;
    }
    if (this.useVim) return;
    void (vimModule ??= import('@replit/codemirror-vim')).then(api => {
      if (!this.wantVim || this.useVim) return;
      this.vimApi = api;
      this.useVim = true;
      this.view.dispatch({ effects: this.vimConfig.reconfigure(api.vim()) });
      // Vim's completed commands and insert sessions are semantic undo boundaries.
      api.getCM(this.view)?.on('vim-command-done', () => {
        this.vimGroup++;
      });
      this.reportMode();
    });
  }

  configureFields(resolve: FieldResolver, kindOf: FieldKindResolver): void {
    this.view.dispatch({ effects: this.fieldConfig.reconfigure(fieldEntryExtension(resolve, kindOf)) });
  }

  mode(): 'insert' | 'normal' | 'visual' {
    const state = this.useVim ? this.vimApi?.getCM(this.view)?.state.vim : undefined;
    return !this.useVim || state?.insertMode ? 'insert' : state?.visualMode ? 'visual' : 'normal';
  }

  vimUndoKey(event: KeyboardEvent): boolean {
    return this.useVim && vimUndoKey(event, this.vimApi?.getCM(this.view)?.state.vim);
  }

  reportMode(): void {
    this.hooks.mode(this.mode());
  }
  forwardVim(event: KeyboardEvent): boolean {
    if (!this.useVim || !this.vimApi || this.mode() === 'insert' || event.metaKey || event.altKey) return false;
    const keys: Record<string, string> = {
      Backspace: '<BS>',
      Delete: '<Del>',
      Enter: '<CR>',
      Escape: '<Esc>',
      ArrowLeft: '<Left>',
      ArrowRight: '<Right>',
      ArrowUp: '<Up>',
      ArrowDown: '<Down>',
      Tab: '<Tab>',
    };
    const key = keys[event.key] ?? (event.key.length === 1 ? (event.ctrlKey ? `<C-${event.key}>` : event.key) : null);
    const cm = this.vimApi.getCM(this.view);
    if (!key || !cm) return false;
    this.vimApi.Vim.handleKey(cm, key, 'outline');
    this.reportMode();
    return true;
  }

  /** CodeMirror focuses with preventScroll; setting the DOM selection can still scroll. Put those ancestors back. */
  focusHeld(): void {
    const held = captureScroll(this.view.contentDOM);
    this.view.focus();
    held.restore();
    queueMicrotask(() => {
      if (this.view.dom.isConnected) held.restore();
    });
  }

  mount(host: HTMLElement, id: string, text: string, offset: number, insert: boolean, focus = true): void {
    if (this.composing && id !== this.id) return;
    this.replacing = true;
    const changed = id !== this.id || text !== this.view.state.doc.toString();
    this.id = id;
    if (this.view.dom.parentElement !== host) host.append(this.view.dom);
    if (changed)
      this.view.dispatch({
        changes: { from: 0, to: this.view.state.doc.length, insert: text },
        selection: EditorSelection.cursor(Math.min(offset, text.length)),
        scrollIntoView: false,
      });
    else
      this.view.dispatch({ selection: EditorSelection.cursor(Math.min(offset, text.length)), scrollIntoView: false });
    const selection = this.view.state.selection;
    if (this.useVim && this.vimApi && insert) {
      const cm = this.vimApi.getCM(this.view);
      if (cm && !cm.state.vim?.insertMode) this.vimApi.Vim.handleKey(cm, 'i', 'outline');
    }
    const held = focus && this.hooks.suppressScroll?.() ? captureScroll(host) : null;
    if (focus) this.view.focus();
    // Moving a focused contenteditable can reset WebKit's native caret and CM's observed selection.
    if (!this.view.state.selection.eq(selection)) this.view.dispatch({ selection, scrollIntoView: false });
    held?.restore();
    if (held)
      queueMicrotask(() => {
        if (this.view.dom.isConnected) held.restore();
      });
    this.replacing = false;
    this.view.requestMeasure();
    this.reportMode();
  }

  sync(text: string): void {
    if (this.composing || text === this.view.state.doc.toString()) return;
    this.replacing = true;
    const previous = this.view.state.doc.toString();
    let from = 0,
      beforeEnd = previous.length,
      afterEnd = text.length;
    while (from < beforeEnd && from < afterEnd && previous[from] === text[from]) from++;
    while (beforeEnd > from && afterEnd > from && previous[beforeEnd - 1] === text[afterEnd - 1]) {
      beforeEnd--;
      afterEnd--;
    }
    this.view.dispatch({ changes: { from, to: beforeEnd, insert: text.slice(from, afterEnd) } });
    this.replacing = false;
    this.hooks.rewrite?.(this.id, previous, text);
  }

  trackRange(from: number, to: number) {
    const tracker = new PendingEditorRange({ from, to });
    const pending = { id: this.id, tracker };
    this.pendingRanges.add(pending);
    return { tracker, release: () => this.pendingRanges.delete(pending) };
  }

  refreshLabels(): void {
    this.view.dispatch({ effects: refreshLabels.of(null) });
  }
  /** Completion state changes inside editor updates, so the mark follows in a microtask. */
  markDraft(range: { from: number; to: number } | null): void {
    queueMicrotask(() => {
      if (this.view.dom.isConnected) this.view.dispatch({ effects: setDraft.of(range) });
    });
  }

  destroy(): void {
    this.view.destroy();
  }
}
