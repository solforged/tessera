import { Show, createEffect, createMemo, createSignal, onCleanup } from 'solid-js';
import type { NoteState, RevisitAction } from '../api/types';
import type { DocumentChange, WorkshopClient } from '../document/contract';
import { DatePicker } from '../tasks/DatePicker';
import { Button } from '../ui/Button';
import { Menu } from '../ui/Menu';
import { changeRevisit, workingNote } from './revisits';
import { calendarDate } from '../tasks/relative-date';
import { isPhone } from '../ui/viewport';
import './revisits.css';

export function NoteRevisit(props: { id: string; workshop: WorkshopClient }) {
  const [note, setNote] = createSignal<NoteState>(workingNote());
  const [date, setDate] = createSignal<string | null>(null);
  const [changed, setChanged] = createSignal(false);
  const [question, setQuestion] = createSignal(false);
  const [menu, setMenu] = createSignal<HTMLElement>();
  const [picker, setPicker] = createSignal<HTMLElement>();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal('');
  const [history, setHistory] = createSignal<DocumentChange>();
  const [undone, setUndone] = createSignal(false);
  // "Changed after resolution" follows the note's own text, so while a resolved note reads unchanged, a change to
  // this page counts too. Otherwise typing on the page would refetch on every save.
  const pageChanges = createMemo((count: number) => {
    const pages = props.workshop.lastChange()?.pages;
    if (!note().resolved_at || changed()) return count;
    return !pages || pages.includes(props.id) ? count + 1 : count;
  }, 0);
  createEffect(() => {
    const id = props.id;
    props.workshop.changed('revisits');
    pageChanges();
    props.workshop.connection();
    // A newly created page is editable before the service has acknowledged its root.
    if (props.workshop.lookup(id)()?.revision === 0) return;
    const controller = new AbortController();
    void props.workshop.api.capabilities(id, controller.signal).then(
      value => {
        if (controller.signal.aborted) return;
        setError('');
        setNote(value.note ?? workingNote());
        setChanged(value.note_changed ?? false);
        setQuestion(!!value.question);
        setDate(value.question ? value.question.state.review_on : (value.note?.revisit_on ?? null));
      },
      reason => {
        if (!controller.signal.aborted) setError(String(reason));
      },
    );
    onCleanup(() => controller.abort());
  });
  async function change(action: RevisitAction, next: string | null) {
    setBusy(true);
    setError('');
    try {
      setHistory(await changeRevisit(props.workshop, props.id, action, next));
      setUndone(false);
    } catch (reason) {
      setError(String(reason));
      throw reason;
    } finally {
      setBusy(false);
    }
  }
  async function travel() {
    const change = history();
    if (!change) return;
    setBusy(true);
    setError('');
    try {
      await (undone() ? change.redo() : change.undo());
      setUndone(value => !value);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }
  const due = () => !note().resolved_at && !!date() && date()! <= props.workshop.todayDate();
  // On a phone Revisit is a tint capsule with its glyph, and its date reads in prose.
  const phone = isPhone();
  return (
    <span class="note-revisit">
      <Button
        kind={phone ? 'tint' : undefined}
        icon={phone ? 'history' : undefined}
        disabled={busy()}
        aria-haspopup="menu"
        data-due={due() ? '' : undefined}
        onClick={event => setMenu(event.currentTarget)}
      >
        {note().resolved_at
          ? 'Resolved'
          : date()
            ? `Revisit ${phone ? calendarDate(date()!, props.workshop.todayDate()) : date()}`
            : 'Revisit'}
      </Button>
      <Show when={changed()}>
        <span>Changed after resolution</span>
      </Show>
      <Show when={history()}>
        <Button
          disabled={busy()}
          onClick={() => {
            void travel();
          }}
        >
          {undone() ? 'Redo revisit' : 'Undo revisit'}
        </Button>
      </Show>
      <Show when={error()}>
        <span class="error" role="alert">
          {error()}
        </span>
      </Show>
      <Show keyed when={menu()}>
        {anchor => (
          <Menu
            anchor={anchor}
            label="Revisit"
            onDismiss={() => setMenu(undefined)}
            items={[
              { label: 'Set revisit date…', action: () => setPicker(anchor) },
              ...(question()
                ? date()
                  ? [
                      {
                        label: 'Clear revisit',
                        action: () => {
                          void change('resolve', null).catch(() => {});
                        },
                      },
                    ]
                  : []
                : [
                    {
                      label: note().resolved_at ? 'Reopen' : 'Resolve',
                      action: () => {
                        void change(note().resolved_at ? 'reopen' : 'resolve', null).catch(() => {});
                      },
                    },
                  ]),
            ]}
          />
        )}
      </Show>
      <Show keyed when={picker()}>
        {anchor => (
          <DatePicker
            workshop={props.workshop}
            anchor={anchor}
            label="Set revisit date"
            presets="revisit"
            value={date()}
            contextDate={props.workshop.todayDate()}
            onDismiss={() => setPicker(undefined)}
            onSelect={value => change('later', value.date)}
          />
        )}
      </Show>
    </span>
  );
}
