import { describe, expect, test } from 'bun:test';
import { EditorSelection, EditorState, StateEffect } from '@codemirror/state';
import type { Line, SelectionRange, TransactionSpec } from '@codemirror/state';
import { Direction } from '@codemirror/view';
import type { BidiSpan, EditorView } from '@codemirror/view';
import { mac } from '../core/beside';
import type { TextRange } from '../document/contract';
import { fieldEntryExtension, graphemeSelection } from './editor';
import { createOutlineKeyboard } from './keyboard';

function navigationHarness(texts: string[], origins = texts.map(() => 100)) {
  let row = 0;
  let textRange: TextRange | null = null;
  const stateAt = (offset: number) =>
    EditorState.create({ doc: texts[row], selection: EditorSelection.cursor(offset), extensions: graphemeSelection });
  let state = stateAt(Math.min(10, texts[row]!.length));
  const view = {
    get state() {
      return state;
    },
    textDirectionAt: () => Direction.LTR,
    bidiSpans: (line: Line) => [{ from: 0, to: line.length, level: 0, dir: Direction.LTR }],
    moveByChar: (range: SelectionRange, forward: boolean) =>
      EditorSelection.cursor(Math.max(0, Math.min(state.doc.length, range.head + (forward ? 1 : -1)))),
    moveToLineBoundary: (range: SelectionRange, forward: boolean) => {
      const line = state.doc.lineAt(range.head);
      return EditorSelection.cursor(forward ? line.to : line.from);
    },
    contentDOM: { getBoundingClientRect: () => ({ left: origins[row] }) },
    coordsAtPos: (offset: number) => ({
      left: origins[row]! + offset * 10,
      right: origins[row]! + offset * 10,
      top: row * 30,
      bottom: row * 30 + 24,
    }),
    posAtCoords: ({ x }: { x: number }) =>
      Math.max(0, Math.min(state.doc.length, Math.round((x - origins[row]!) / 10))),
    dispatch: (spec: TransactionSpec) => {
      state = state.update(spec).state;
      if (textRange?.head.id === String(row))
        textRange = { anchor: textRange.anchor, head: { id: String(row), offset: state.selection.main.head } };
    },
  } as unknown as EditorView;
  const editor = { id: String(row), view, mode: () => 'insert' };
  const keyboard = createOutlineKeyboard({
    editor,
    props: { vim: false },
    editing: () => editor.id,
    ids: () => texts.map((_, index) => String(index)),
    indices: () => new Map(texts.map((_, index) => [String(index), index])),
    doc: { block: (id: string) => ({ text: texts[Number(id)] }) },
    editAt: (id: string, offset: number) => {
      row = Number(id);
      editor.id = id;
      state = stateAt(offset);
    },
    commitFieldEntry: () => false,
    replaceSelection: () => {},
    textRange: () => textRange,
    rowRange: () => null,
    setTextRange: (range: TextRange | null) => {
      textRange = range;
    },
    setRowRange: () => {},
    forgetReferenceSpace: () => false,
    slashKey: () => false,
    dateKey: () => false,
    popupKey: () => false,
  } as unknown as Parameters<typeof createOutlineKeyboard>[0]);
  return {
    keyboard,
    view,
    position: () => ({ row, offset: state.selection.main.head }),
    text: () => state.doc.toString(),
    remount: (offset = state.selection.main.head) => {
      state = stateAt(offset);
    },
    select: (anchor: number, head: number, assoc = 0) => {
      const range = EditorSelection.range(anchor, head, undefined, undefined, assoc);
      state = state.update({ selection: EditorSelection.create([range]) }).state;
    },
    setRange: (range: TextRange | null) => {
      textRange = range;
    },
    range: () => textRange,
    press: async (key: string, modifiers: Partial<KeyboardEvent> = {}) => {
      const handled = keyboard.editorKey(
        {
          key,
          code: '',
          shiftKey: false,
          metaKey: false,
          ctrlKey: false,
          altKey: false,
          ...modifiers,
        } as KeyboardEvent,
        view,
      );
      await Promise.resolve();
      return handled;
    },
  };
}

describe('pane-owned vertical navigation goal', () => {
  test('survives a short row and selection remounts in both directions', async () => {
    const harness = navigationHarness(['abcdefghijabcdefghij', 'x', 'abcdefghijabcdefghij']);
    expect(await harness.press('ArrowDown')).toBe(true);
    expect(harness.position()).toEqual({ row: 1, offset: 1 });
    harness.remount();
    expect(await harness.press('ArrowDown')).toBe(true);
    expect(harness.position()).toEqual({ row: 2, offset: 10 });
    harness.remount();
    await harness.press('ArrowUp');
    expect(harness.position()).toEqual({ row: 1, offset: 1 });
    harness.remount();
    await harness.press('ArrowUp');
    expect(harness.position()).toEqual({ row: 0, offset: 10 });
  });

  test('a nonvertical key or the pointer/edit reset discards the old preferred x', async () => {
    for (const reset of ['key', 'pointer or edit']) {
      const harness = navigationHarness(['abcdefghijabcdefghij', 'x', 'abcdefghijabcdefghij']);
      await harness.press('ArrowDown');
      harness.remount();
      if (reset === 'key') await harness.press('Home');
      else harness.keyboard.resetVerticalGoal();
      await harness.press('ArrowDown');
      expect(harness.position()).toEqual({ row: 2, offset: 1 });
    }
  });

  test('keeps screen coordinates when the source has an inline-field gutter', async () => {
    const harness = navigationHarness(['abcdefghijabcdefghij', 'abcdefghijabcdefghij'], [220, 100]);
    harness.remount(5);
    await harness.press('ArrowDown');
    expect(harness.position()).toEqual({ row: 1, offset: 17 });
  });
});

describe('field filling after a picker commit', () => {
  test('Tab advances a selected value without changing its field ownership', () => {
    const scroll = {} as HTMLDivElement;
    const edits: string[] = [];
    const advances: string[] = [];
    let filling = true;
    const keyboard = createOutlineKeyboard(
      {
        scroll,
        props: { active: true, vim: false },
        editing: () => null,
        selected: () => 'second-author',
        composition: () => false,
        textRange: () => null,
        rowRange: () => null,
        roots: () => ['second-author'],
        apply: (intent: { kind: string }) => {
          edits.push(intent.kind);
        },
      } as unknown as Parameters<typeof createOutlineKeyboard>[0],
      (event, id) => {
        if (!filling || event.key !== 'Tab') return false;
        advances.push(`${id}:${event.shiftKey ? 'previous' : 'next'}`);
        return true;
      },
    );
    const tab = (shiftKey = false) =>
      keyboard.structuralKey({
        target: scroll,
        key: 'Tab',
        shiftKey,
        preventDefault() {},
      } as unknown as KeyboardEvent);
    tab();
    tab(true);
    expect(advances).toEqual(['second-author:next', 'second-author:previous']);
    expect(edits).toEqual([]);
    filling = false;
    tab();
    tab(true);
    expect(edits).toEqual(['indent', 'outdent']);
  });
});

describe('native and cross-row selection ownership', () => {
  test('non-Shift navigation clears a cross-row range even with modifiers', async () => {
    for (const key of ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown']) {
      for (const modifier of [{}, { metaKey: true }, { ctrlKey: true }, { altKey: true }]) {
        // Alt-Up/Down move the selected roots, rather than navigating the caret.
        if (modifier.altKey && (key === 'ArrowUp' || key === 'ArrowDown')) continue;
        const harness = navigationHarness(['abcdefghijabcdefghij', 'next row']);
        harness.setRange({ anchor: { id: '1', offset: 1 }, head: { id: '0', offset: 10 } });
        await harness.press(key, modifier);
        expect(harness.range()).toBeNull();
      }
    }
  });

  test('a selected row collapses inside its editor instead of crossing to its neighbor', async () => {
    const harness = navigationHarness(['abcdefghijabcdefghij', 'next row']);
    harness.select(0, 20);
    expect(await harness.press('ArrowRight')).toBe(false);
    expect(harness.position()).toEqual({ row: 0, offset: 20 });
    harness.select(20, 0);
    expect(await harness.press('ArrowLeft')).toBe(false);
    expect(harness.position()).toEqual({ row: 0, offset: 0 });
  });

  test('Shift navigation retains the cross-row anchor', async () => {
    const harness = navigationHarness(['abcdefghijabcdefghij', 'next row']);
    const range = { anchor: { id: '1', offset: 1 }, head: { id: '0', offset: 10 } };
    harness.setRange(range);
    await harness.press('Home', { shiftKey: true, metaKey: true });
    expect(harness.range()).toEqual(range);
  });
});

describe('horizontal character movement', () => {
  for (const [prefix, symbol] of [
    ['Smile', '\u{1F600}'],
    ['x', '\u{1D466}'],
    ['שלום x', '\u{1D466}'],
  ] as const) {
    test(`Left splits before ${symbol} and Shift+Left replaces only it after ${prefix}`, async () => {
      const text = prefix + symbol;
      const harness = navigationHarness([text]);
      // A visual step may land on a valid UTF-16 boundary one letter too far.
      harness.view.moveByChar = () => EditorSelection.cursor(prefix.length - 1, 1, 0);
      await harness.press('ArrowLeft');
      await harness.press('Enter');
      expect(harness.position().offset).toBe(prefix.length);
      harness.remount(text.length);
      await harness.press('ArrowLeft', { shiftKey: true });
      harness.view.dispatch(harness.view.state.replaceSelection('!'));
      expect(harness.text()).toBe(`${prefix}!`);
    });
  }

  test('Shift+Right stops after the symbol but still steps over a whole field label', async () => {
    const text = navigationHarness(['x\u{1D466}y']);
    text.remount(1);
    text.view.moveByChar = () => EditorSelection.cursor(4, -1, 0);
    await text.press('ArrowRight', { shiftKey: true });
    text.view.dispatch(text.view.state.replaceSelection('!'));
    expect(text.text()).toBe('x!y');

    const field = navigationHarness(['[[area]]']);
    field.remount(0);
    field.view.dispatch({ effects: StateEffect.appendConfig.of(fieldEntryExtension(() => 'Area')) });
    field.view.moveByChar = () => EditorSelection.cursor(8);
    await field.press('ArrowRight', { shiftKey: true });
    expect(field.view.state.sliceDoc(field.view.state.selection.main.from, field.view.state.selection.main.to)).toBe(
      '[[area]]',
    );
  });
});

describe('horizontal row handoff', () => {
  test('reversing at a mixed visual edge follows the run reached by the previous step', async () => {
    const harness = navigationHarness(['אבcd']);
    harness.remount(1);
    harness.view.moveByChar = (cursor, forward) => {
      if (!forward) return EditorSelection.cursor(0, -1);
      return EditorSelection.cursor(cursor.assoc < 0 ? 1 : 3);
    };
    // The left edge of the RTL text shares offset 2 with the start of the LTR run.
    harness.view.moveToLineBoundary = () => EditorSelection.cursor(2, -1);
    await harness.press('ArrowLeft');
    expect(harness.position().offset).toBe(2);
    await harness.press('ArrowRight');
    expect(harness.position().offset).toBe(1);
  });

  function middleRow(text: string, from: number, to: number) {
    const harness = navigationHarness(['Earlier', text, 'Later']);
    const { view } = harness;
    const { bidiSpans, moveByChar } = view;
    view.bidiSpans = line =>
      line.text !== text
        ? bidiSpans(line)
        : ([
            { from: 0, to: from, level: 0, dir: Direction.LTR },
            { from, to, level: 1, dir: Direction.RTL },
            { from: to, to: text.length, level: 0, dir: Direction.LTR },
          ].filter(span => span.from < span.to) as BidiSpan[]);
    view.moveByChar = (cursor, forward) => {
      const rtl = harness.position().row === 1 && (cursor.bidiLevel === 1 || (from === 0 && to === text.length));
      return moveByChar(cursor, rtl ? !forward : forward);
    };
    return harness;
  }

  for (const [text, from, to] of [
    ['היום ניפגש בשעה שבע', 0, 19],
    ['אבcd', 0, 2],
    ['cdאב', 2, 4],
    ['Middle', 0, 0],
  ] as const) {
    test(`plain arrows enter the visual edges of ${text} in both directions`, async () => {
      const harness = middleRow(text, from, to);
      await harness.press('ArrowRight');
      const left = from === 0 ? to : 0;
      expect(harness.position()).toEqual({ row: 1, offset: left });
      await harness.press('ArrowRight');
      expect(harness.position()).toEqual({ row: 1, offset: left ? left - 1 : 1 });
      await harness.press('ArrowDown');
      harness.remount(0);
      await harness.press('ArrowLeft');
      const right = to === text.length ? from : text.length;
      expect(harness.position()).toEqual({ row: 1, offset: right });
      await harness.press('ArrowLeft');
      expect(harness.position()).toEqual({ row: 1, offset: right === text.length ? right - 1 : right + 1 });
    });

    test(`Shift selects just the row break and then one character of ${text}`, async () => {
      const harness = middleRow(text, from, to);
      const shift = { shiftKey: true };
      await harness.press('ArrowRight', shift);
      expect(harness.range()?.head).toEqual({ id: '1', offset: 0 });
      await harness.press('ArrowRight', shift);
      expect(harness.range()).toEqual({ anchor: { id: '0', offset: 7 }, head: { id: '1', offset: 1 } });
      harness.remount();
      await harness.press('ArrowDown');
      harness.remount(0);
      await harness.press('ArrowLeft', shift);
      expect(harness.range()?.head).toEqual({ id: '1', offset: text.length });
      await harness.press('ArrowLeft', shift);
      expect(harness.range()).toEqual({ anchor: { id: '2', offset: 0 }, head: { id: '1', offset: text.length - 1 } });
    });
  }
});

describe('grapheme deletion', () => {
  for (const cluster of ['क्षि', '👍🏽', 'e\u0301', '👨‍👩‍👧‍👦', '🇮🇳']) {
    test(`Backspace and Delete each remove all of ${cluster}`, async () => {
      for (const key of ['Backspace', 'Delete']) {
        const harness = navigationHarness([`A${cluster}B`]);
        harness.remount(key === 'Backspace' ? 1 + cluster.length : 1);
        expect(await harness.press(key)).toBe(true);
        expect(harness.text()).toBe('AB');
        expect(harness.position()).toEqual({ row: 0, offset: 1 });
      }
    });
  }
});

test('an RTL edge with a line-start association still moves into its visual text', async () => {
  const harness = navigationHarness(['BEFORE', 'العربية', 'AFTER']);
  await harness.press('ArrowDown');
  harness.select(0, 0, -1);
  harness.view.moveByChar = range => (range.assoc < 0 ? range : EditorSelection.cursor(1, -1, 1));
  expect(await harness.press('ArrowLeft')).toBe(true);
  expect(harness.position()).toEqual({ row: 1, offset: 1 });
});

test('Enter normalizes an interior caret left by a text write before splitting', () => {
  const harness = navigationHarness(['Aक्षिB']);
  harness.remount(3);
  harness.keyboard.split(harness.view);
  expect(harness.position()).toEqual({ row: 0, offset: 5 });
});

test('the tree and retained editor own platform undo and redo, not a nested input', () => {
  const scroll = {} as HTMLDivElement;
  const input = {} as HTMLInputElement;
  const { view } = navigationHarness(['row']);
  const history: boolean[] = [];
  let editing = false;
  const keyboard = createOutlineKeyboard({
    scroll,
    props: { active: true, vim: false },
    editing: () => (editing ? 'row' : null),
    selected: () => 'row',
    composition: () => false,
    textRange: () => null,
    rowRange: () => null,
    forgetReferenceSpace: () => false,
    slashKey: () => false,
    dateKey: () => false,
    popupKey: () => false,
    undo: (redo: boolean) => history.push(redo),
  } as unknown as Parameters<typeof createOutlineKeyboard>[0]);
  for (const modifier of mac ? ['metaKey'] : ['ctrlKey', 'metaKey']) {
    history.length = 0;
    for (const shiftKey of [false, true]) {
      let prevented = false;
      const event = {
        target: scroll,
        key: shiftKey ? 'Z' : 'z',
        shiftKey,
        [modifier]: true,
        preventDefault: () => {
          prevented = true;
        },
      } as unknown as KeyboardEvent;
      editing = false;
      keyboard.structuralKey({ ...event, target: input });
      expect(prevented).toBe(false);
      keyboard.structuralKey(event);
      expect(prevented).toBe(true);
      editing = true;
      expect(keyboard.editorKey(event, view)).toBe(true);
      expect(keyboard.editorKey({ ...event, altKey: true }, view)).toBe(false);
    }
    expect(history).toEqual([false, false, true, true]);
  }
});

describe('selected-row syntax sheet shortcut', () => {
  for (const vim of [false, true]) {
    test(`? opens the registered sheet with Vim ${vim ? 'on' : 'off'}`, () => {
      const scroll = {} as HTMLDivElement;
      let opened = 0,
        prevented = false;
      const keyboard = createOutlineKeyboard({
        scroll,
        props: {
          active: true,
          vim,
          commands: {
            list: () => [
              {
                id: 'shell.shortcuts',
                run: () => {
                  opened++;
                },
              },
            ],
          },
        },
        editing: () => null,
        selected: () => 'row',
        composition: () => false,
        textRange: () => null,
        rowRange: () => null,
        forgetReferenceSpace: () => false,
      } as unknown as Parameters<typeof createOutlineKeyboard>[0]);
      keyboard.structuralKey({
        target: scroll,
        key: '?',
        shiftKey: true,
        preventDefault: () => {
          prevented = true;
        },
      } as unknown as KeyboardEvent);
      expect(opened).toBe(1);
      expect(prevented).toBe(true);
    });
  }
  test('? in an editing block remains owned by CodeMirror', async () => {
    const harness = navigationHarness(['a question']);
    expect(await harness.press('?', { shiftKey: true })).toBe(false);
  });
});

describe('multibullet keyboard shortcuts', () => {
  test('Cmd+Enter, Cmd+Shift+Enter, and Space work while rowRange is active', () => {
    const scroll = {} as HTMLDivElement;
    const bulkToggled: string[][] = [];
    const statusOpened: string[] = [];
    const leaderOpened: string[] = [];
    const keyboard = createOutlineKeyboard({
      scroll,
      props: { active: true, vim: false, commands: { list: () => [] } },
      editing: () => null,
      selected: () => 'a',
      composition: () => false,
      textRange: () => null,
      rowRange: () => ({ anchor: 'a', head: 'c' }),
      roots: () => ['a', 'b', 'c'],
      forgetReferenceSpace: () => false,
      capabilities: {
        invoke: (promise: Promise<void>) => void promise,
        toggle: async () => {},
        bulkToggle: async (ids: readonly string[]) => {
          bulkToggled.push([...ids]);
        },
      },
      statusMenu: (id: string) => statusOpened.push(id),
      leaderMenu: (id: string) => leaderOpened.push(id),
    } as unknown as Parameters<typeof createOutlineKeyboard>[0]);
    const fire = (init: Partial<KeyboardEvent>) =>
      keyboard.structuralKey({
        target: scroll,
        metaKey: false,
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        repeat: false,
        preventDefault() {},
        ...init,
      } as unknown as KeyboardEvent);
    fire({ key: 'Enter', metaKey: true });
    fire({ key: 'Enter', metaKey: true, shiftKey: true });
    fire({ key: ' ' });
    expect(bulkToggled).toEqual([['a', 'b', 'c']]);
    expect(statusOpened).toEqual(['a']);
    expect(leaderOpened).toEqual(['a']);
  });

  test('Tab during cross-block textRange indents all spanned roots', () => {
    const edits: { kind: string; ids: string[] }[] = [];
    const harness = navigationHarness(['first', 'second', 'third']);
    const view = harness.view;
    const keyboard = createOutlineKeyboard({
      editor: { id: '0', view, mode: () => 'insert' },
      props: { vim: false },
      editing: () => '0',
      selected: () => '0',
      ids: () => ['0', '1', '2'],
      indices: () =>
        new Map([
          ['0', 0],
          ['1', 1],
          ['2', 2],
        ]),
      doc: { block: (id: string) => ({ text: ['first', 'second', 'third'][Number(id)] }) },
      textRange: () => ({ anchor: { id: '0', offset: 1 }, head: { id: '2', offset: 2 } }),
      rowRange: () => null,
      roots: () => ['0', '1', '2'],
      apply: (intent: { kind: string; ids: string[] }) => edits.push(intent),
      forgetReferenceSpace: () => false,
      slashKey: () => false,
      dateKey: () => false,
      popupKey: () => false,
      commitFieldEntry: () => false,
      setRowRange: () => {},
      setTextRange: () => {},
    } as unknown as Parameters<typeof createOutlineKeyboard>[0]);
    expect(
      keyboard.editorKey(
        { key: 'Tab', shiftKey: false, metaKey: false, ctrlKey: false, altKey: false } as unknown as KeyboardEvent,
        view,
      ),
    ).toBe(true);
    expect(edits).toEqual([{ kind: 'indent', ids: ['0', '1', '2'] }]);
  });
});
