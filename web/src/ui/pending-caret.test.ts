import { expect, test } from 'bun:test';
import { pendingCaretInput } from './pending-caret';

class Control extends EventTarget {
  isContentEditable = true;
  send(type: string, init = {}) {
    const event = Object.assign(new Event(type, { cancelable: true }), init);
    this.dispatchEvent(event);
    return event.defaultPrevented;
  }
}

// Bun has EventTarget but no DOM. Keep the capture roots local to each synchronous input sequence.
function inputTest(name: string, run: (control: Control) => void) {
  test(name, () => {
    const control = new Control();
    const originals = new Map<string, PropertyDescriptor | undefined>();
    try {
      for (const [key, value] of Object.entries({ window: control, document: control, HTMLElement: Control })) {
        originals.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
        Object.defineProperty(globalThis, key, { configurable: true, value });
      }
      run(control);
    } finally {
      pendingCaretInput.cancel();
      for (const [key, descriptor] of originals) {
        if (descriptor) Object.defineProperty(globalThis, key, descriptor);
        else Reflect.deleteProperty(globalThis, key);
      }
    }
  });
}

inputTest('typing on the relinquishing control spans creation and binding to the note', control => {
  const writes: string[] = [];
  pendingCaretInput.prepare({
    ownsTarget: target => target === control,
    onBind: id => id === 'note',
    onText: text => writes.push(text),
  });
  control.send('focusin');
  expect(control.send('keydown', { key: 'a' })).toBe(true);
  expect(control.send('beforeinput', { inputType: 'insertText', data: 'e\u0301' })).toBe(true);
  control.send('keydown', { key: 'Backspace' });
  pendingCaretInput.begin('beside', 'note');
  control.send('keydown', { key: 'b' });
  control.send('beforeinput', { inputType: 'insertText', data: 'c' });
  expect(writes).toEqual(['a', 'ae\u0301', 'a', 'ab', 'abc']);
  pendingCaretInput.begin('another-pane', 'note');
  expect(control.send('keydown', { key: 'd' })).toBe(false);
});

inputTest('another row cannot inherit an annotation prefix while the note is being created', control => {
  const pending = pendingCaretInput.prepare({ ownsTarget: target => target === control, onBind: id => id === 'note' });
  control.send('keydown', { key: 'a' });
  pendingCaretInput.begin('beside', 'other');
  expect(pending.signal.aborted).toBe(true);
  expect(control.send('keydown', { key: 'b' })).toBe(false);
});

inputTest('unrelated editables keep their own typing and Escape', control => {
  const origin = new EventTarget();
  let left = false;
  for (const type of ['focusin', 'keydown', 'beforeinput']) {
    const pending = pendingCaretInput.prepare({
      ownsTarget: target => target === origin,
      onLeave: () => (left = true),
    });
    expect(control.send(type, { key: 'Escape', inputType: 'insertText', data: 'a' })).toBe(false);
    expect(pending.signal.aborted).toBe(true);
  }
  expect(left).toBe(false);
});

inputTest('a pointer press releases typing even if the original control keeps focus', control => {
  const pending = pendingCaretInput.prepare({ ownsTarget: target => target === control });
  control.send('pointerdown');
  expect(pending.signal.aborted).toBe(true);
  expect(control.send('keydown', { key: 'a' })).toBe(false);
});

inputTest('composition and modified keys stay native; only plain Escape leaves the handoff', control => {
  let left = 0;
  const pending = pendingCaretInput.prepare({ ownsTarget: target => target === control, onLeave: () => left++ });
  expect(control.send('keydown', { key: 'Escape', keyCode: 229 })).toBe(false);
  expect(control.send('keydown', { key: 'a', isComposing: true })).toBe(false);
  expect(control.send('beforeinput', { inputType: 'insertText', data: 'a', isComposing: true })).toBe(false);
  expect(control.send('keydown', { key: 'Escape', ctrlKey: true })).toBe(false);
  expect(control.send('keydown', { key: 'b' })).toBe(false);
  expect(left).toBe(0);
  control.send('keydown', { key: 'Escape' });
  expect(left).toBe(1);
  expect(pending.signal.aborted).toBe(true);
});
