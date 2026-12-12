import { EditorView } from '@codemirror/view';

const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

export type PendingCaret = (() => void) & { readonly signal: AbortSignal };

/** One pending caret handoff, shared by action submission and shell navigation. */
function createPendingCaretInput() {
  let cancel: (() => void) | undefined;
  let bind: ((pane: string, blockId: string) => boolean) | undefined;
  const prepare = (callbacks?: {
    onText?(text: string): void;
    onLeave?(): void;
    /** The control relinquishing focus may still receive keys until the editor mounts. */
    ownsTarget?(target: EventTarget | null): boolean;
    /** Transfer ownership to the shell, or return false for another operation's row. */
    onBind?(blockId: string): boolean;
  }): PendingCaret => {
    cancel?.();
    let text = '',
      composing = false,
      disposed = false,
      accepting = true;
    let destination: { pane: string; blockId: string } | undefined;
    const controller = new AbortController();
    const options = { capture: true, signal: controller.signal };
    // The operation owns captured input until focus or an explicit cancellation, never elapsed time.
    const stop = () => {
      if (disposed) return;
      disposed = true;
      cancel = undefined;
      bind = undefined;
      controller.abort();
    };
    cancel = stop;
    const acceptsTarget = (target: EventTarget | null) => {
      if (target === document.body || target === document.documentElement || callbacks?.ownsTarget?.(target))
        return true;
      // An unrelated editable owns its input, even if focus later returns to the origin.
      if (target instanceof HTMLElement && (target.isContentEditable || target.closest('input, textarea, select')))
        stop();
      return false;
    };
    const deliver = () => {
      if (disposed || composing || !destination) return;
      const focused = document.activeElement;
      if (
        !(focused instanceof HTMLElement) ||
        !focused.matches('.cm-content') ||
        focused.closest('[data-block-id]')?.getAttribute('data-block-id') !== destination.blockId ||
        focused.closest('section.pane')?.getAttribute('data-pane') !== destination.pane
      )
        return;
      const view = EditorView.findFromDOM(focused);
      if (!view?.hasFocus) return;
      stop();
      if (text && !callbacks?.onText) view.dispatch(view.state.replaceSelection(text), { userEvent: 'input.type' });
    };
    bind = (pane, blockId) => {
      if (callbacks?.onBind?.(blockId) === false) return false;
      destination = { pane, blockId };
      queueMicrotask(deliver);
      return true;
    };
    const backspace = () => {
      let last = 0;
      for (const part of graphemes.segment(text)) last = part.index;
      text = text.slice(0, last);
    };
    document.addEventListener(
      'focusin',
      event => {
        const target = event.target;
        if (!(target instanceof HTMLElement)) return;
        if (
          destination &&
          target.matches('.cm-content') &&
          target.closest('[data-block-id]')?.getAttribute('data-block-id') === destination.blockId &&
          target.closest('section.pane')?.getAttribute('data-pane') === destination.pane
        ) {
          // CM restores its requested selection after focusing during mount.
          queueMicrotask(deliver);
        } else acceptsTarget(target);
      },
      options,
    );
    window.addEventListener(
      'keydown',
      event => {
        if (disposed || !acceptsTarget(event.target) || composing || event.isComposing || event.keyCode === 229) return;
        const plain = !event.ctrlKey && !event.metaKey && !event.altKey;
        if (event.key === 'Escape' && plain && !event.shiftKey) {
          callbacks?.onLeave?.();
          stop();
          return;
        }
        if (!accepting || ['Shift', 'Control', 'Meta', 'Alt', 'AltGraph', 'CapsLock'].includes(event.key)) return;
        if (event.key === 'Backspace' && plain) backspace();
        else if (plain && [...event.key].length === 1) text += event.key;
        else {
          // Only plain text and Backspace can be buffered faithfully. An editing key or chord
          // seals intake: deliver the prefix at focus, but leave that key to native handling,
          // never replay it later against another selection or undo history.
          accepting = false;
          deliver();
          return;
        }
        callbacks?.onText?.(text);
        event.preventDefault();
        event.stopImmediatePropagation();
      },
      options,
    );
    document.addEventListener(
      'beforeinput',
      event => {
        if (disposed || !accepting || !acceptsTarget(event.target) || composing || event.isComposing) return;
        if (event.inputType === 'deleteContentBackward') backspace();
        else if (event.inputType === 'insertText' && event.data) text += event.data;
        else {
          accepting = false;
          deliver();
          return;
        }
        callbacks?.onText?.(text);
        event.preventDefault();
        event.stopImmediatePropagation();
      },
      options,
    );
    document.addEventListener(
      'compositionstart',
      () => {
        deliver();
        composing = true;
      },
      options,
    );
    document.addEventListener(
      'compositionend',
      () => {
        composing = false;
        queueMicrotask(deliver);
      },
      options,
    );
    document.addEventListener('pointerdown', stop, options);
    return Object.assign(stop, { signal: controller.signal });
  };
  return {
    prepare,
    cancel: () => cancel?.(),
    begin(pane: string, blockId: string) {
      if (!bind?.(pane, blockId)) {
        prepare();
        bind!(pane, blockId);
      }
      bind = undefined;
    },
  };
}

export const pendingCaretInput = createPendingCaretInput();
