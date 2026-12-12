import { For, Show, createEffect, createMemo, createResource, createSignal, on, onMount } from 'solid-js';
import type { JSX } from 'solid-js';
import { Dynamic } from 'solid-js/web';
import type { Block, TaskState } from '../api/types';
import type { CaptureIntent, CaptureReceipt, WorkshopClient } from '../document/contract';
import { textTokens } from '../document/text-tokens';
import type { Token as TextToken } from '../document/text-tokens';
import { capturePresentation, editCaptureDraft, inboxQuestion } from './draft';
import { openReferenceRange } from '../outline/completion';
import { completeNames, displayTitle, foldName } from '../outline/names';
import type { TitleTargets } from '../outline/link-titles';
import { completeTypes, typeSpelling, typeTokenAt } from '../outline/type-completion';
import { createPageIcon } from '../outline/source';
import { noteKindIcon } from '../notes/kinds';
import { parseCardText } from '../core/card-text';
import { matchTaskPrefix } from '../model/tasks';
import { captureDateToken, dateSuggestions, insideProtectedSyntax, newTask, planDateToken } from '../tasks/quick-date';
import { relativeDate } from '../tasks/relative-date';
import type { SectionTarget } from '../tasks/today-template';
import { Icon } from '../ui/Icon';
import type { IconName } from '../ui/Icon';
import { Popup } from '../ui/Popup';
import './capture.css';

/** An open `[[page` or `#type` query in the draft, and the text a choice replaces. */
interface Token {
  kind: 'page' | 'type';
  from: number;
  to: number;
  query: string;
}
interface Choice {
  title: string;
  id?: string;
  create?: boolean;
  block?: Block;
  alias?: string | null;
  icon?: string | null;
}

/** `[[` before the caret with no closing pair yet; the range runs on through a closing pair already typed. */
function pageTokenAt(text: string, caret: number): Token | null {
  const open = text.lastIndexOf('[[', caret - 2);
  if (open < 0 || /\]\]|[\r\n]/.test(text.slice(open + 2, caret)) || insideProtectedSyntax(text, open)) return null;
  return { kind: 'page', ...openReferenceRange(text, open, caret, false) };
}

export interface CaptureFieldProps {
  workshop: WorkshopClient;
  /** The default schedule when `schedule` is set; typed dates such as `@today` count from the workshop's today. */
  contextDate(): string;
  /** Schedules a task with no date of its own on the context date, as Agenda's Today does. */
  schedule?: boolean;
  /** Every capture is a task; the kind toggle is hidden. */
  taskOnly?: boolean;
  initialTask?: boolean;
  initialText?: string;
  /** The slip owns kind selection and the draft across body switches. */
  fixedKind?: boolean;
  /** Today's Inbox line infers questions without changing the destination. */
  inlineInbox?: boolean;
  /** Chosen page identities travel with the slip's text across remounts. */
  picked?: TitleTargets;
  onTextChange?(text: string): void;
  targetPageId?: string;
  /** A written Today section to file under. */
  section?: SectionTarget;
  question?: boolean;
  label: string;
  placeholder: string;
  /** A bordered text field with a gilt plus, its date preview inside the right end, as Agenda's Add a task. */
  boxed?: boolean;
  /** One faint line beneath a boxed field. */
  hint?: string;
  /** Faint text at a boxed field's right end while no date preview shows. */
  trailing?: string;
  /** Leads the line in place of its bullet, such as the slip's kind chip. */
  leading?: JSX.Element;
  /** Rewrites the saved text, such as a pasted link into a titled one. */
  prepare?(text: string): string;
  /** After outbox acceptance, `next` holds text entered while saving; Shift+Enter also keeps the field open. */
  onSaved?(again: boolean, receipt: CaptureReceipt, next: string): void;
  /** Escape with no completion open. */
  onCancel?(): void;
  /** Called when the task toggle changes, or when `[] ` / empty Backspace toggles task mode inside a `fixedKind` host. */
  onTaskChange?(task: boolean): void;
  inputRef?(input: HTMLInputElement | HTMLTextAreaElement): void;
  /** Rendered after the field, before the preview, such as the sheet's footer. */
  children?: (state: { task: () => boolean; busy: () => boolean; submit(again: boolean): void }) => JSX.Element;
}

/**
 * One durable line. `[[` and `#` complete atoms and tags, `@` schedules, and Enter saves.
 */
export function CaptureField(props: CaptureFieldProps) {
  let input!: HTMLInputElement | HTMLTextAreaElement;
  let line!: HTMLDivElement;
  const [draft, setDraft] = createSignal(props.initialText ?? '');
  const presentation = createMemo(() => capturePresentation(draft()));
  const tags = createMemo(() => textTokens(draft()).filter(token => token.kind === 'tag'));
  const [caret, setCaret] = createSignal(presentation().text.length);
  const [task, setTask] = createSignal(!!props.initialTask);
  const [pending, setPending] = createSignal(0);
  const busy = () => pending() > 0;
  const [error, setError] = createSignal('');
  const [index, setIndex] = createSignal(0);
  // Escape closes a completion until the text changes.
  const [dismissed, setDismissed] = createSignal<string | null>(null);
  const picked: TitleTargets = props.picked ?? new Map();
  const taskPrefix = createMemo(() => (!props.fixedKind || props.taskOnly ? matchTaskPrefix(draft()) : ''));
  const bodyText = createMemo(() => draft().slice(taskPrefix().length).trim());
  const hasCards = createMemo(() => parseCardText(bodyText()).cards.length > 0);
  const isTask = () => !!props.taskOnly || (!props.fixedKind && (task() || !!taskPrefix()));
  createEffect(on(task, value => props.onTaskChange?.(value), { defer: true }));

  const token = createMemo<Token | null>(() => {
    const text = presentation().text,
      at = caret();
    if (dismissed() === text) return null;
    const type = typeTokenAt(text, at);
    return pageTokenAt(text, at) ?? (type && { kind: 'type', ...type });
  });
  const [choices] = createResource(
    () => token() && `${token()!.kind}:${token()!.query}`,
    async (key): Promise<Choice[]> => {
      const kind = key.slice(0, key.indexOf(':')),
        query = key.slice(key.indexOf(':') + 1);
      // Stored titles carry their tags (`Title #[[id|source]]`); rows, the inserted name and the picked identity all read the tagless live title.
      const label = (text: string) => displayTitle(text, props.workshop.lookup);
      if (kind === 'type') {
        const result = await completeTypes(props.workshop, query);
        // A type whose name starts with the query leads, so Enter files under it rather than minting a tag; Create tag comes last.
        const key = foldName(query),
          starts = (title: string) => (foldName(title).startsWith(key) ? 0 : 1);
        const existing = result.rows
          .map(block => ({ title: label(block.text), id: block.id, icon: block.icon }))
          .sort((a, b) => starts(a.title) - starts(b.title));
        return [...existing, ...(result.canCreate ? [{ title: query.trim(), create: true }] : [])];
      }
      const result = await completeNames(props.workshop, query, props.workshop.roots());
      const rows: Choice[] = result.rows.map(({ page, alias }) => ({
        title: label(page.text),
        id: page.id,
        block: page,
        alias,
      }));
      const title = query.trim();
      return title && result.canCreate && !/^\d{4}-\d{2}-\d{2}$/.test(title)
        ? [...rows, { title, create: true }]
        : rows;
    },
  );
  // The registry gives each kind its own glyph; read it only once the draft holds a tag.
  const [kinds] = createResource(
    () => tags().length > 0 || undefined,
    () => props.workshop.api.noteIndex().then(value => value.kinds),
  );
  const tagIcon = (tag: TextToken): IconName => {
    const kind = kinds()?.find(value =>
      tag.id ? value.type_id === tag.id : foldName(value.name) === foldName(tag.value),
    );
    return kind ? noteKindIcon(kind) : 'tag';
  };
  // The boxed Add a task field is one clipped line; the slip's grows. Both share the input's props and value handling.
  const field = (props.boxed ? 'input' : 'textarea') as 'input';
  /** A one-line field that grows to hold a long line instead of scrolling it sideways. */
  const fit = () => {
    if (!(input instanceof HTMLTextAreaElement)) return;
    input.style.height = 'auto';
    input.style.height = `${input.scrollHeight + input.offsetHeight - input.clientHeight}px`;
  };
  createEffect(
    on(
      () => token()?.query,
      () => setIndex(0),
    ),
  );
  const open = () => !!token() && !!choices()?.length;

  const plan = createMemo(() => {
    const text = bodyText();
    const found = captureDateToken(text, props.workshop.todayDate());
    if (!found) return null;
    // A plain-word date suffix plans only a task; an explicit @ can schedule any atom.
    const explicit = text[found.from] === '@';
    if (!explicit && !isTask()) return null;
    const choice = found.query ? dateSuggestions(found.query, props.workshop.todayDate())[0] : undefined;
    return { token: found, choice, explicit };
  });
  const preview = createMemo(() => {
    const state = plan();
    if (!state) return null;
    if (!state.choice)
      return {
        warning: true,
        label: `Not a date: ${bodyText().slice(state.token.from, state.token.to)} · it stays in the text`,
      };
    const when = `${relativeDate(state.choice.date, props.workshop.todayDate())}${state.choice.time ? ` ${state.choice.time}` : ''}`;
    return { warning: false, label: `${state.token.field === 'deadline' ? `due ${when}` : when}` };
  });

  const replace = (from: number, to: number, insert: string) => {
    const text = presentation().text;
    const next = editCaptureDraft(draft(), text.slice(0, from) + insert + text.slice(to));
    setDraft(next);
    props.onTextChange?.(next);
    const at = from + capturePresentation(insert).text.length;
    setCaret(at);
    queueMicrotask(() => {
      input.value = capturePresentation(next).text;
      fit();
      input.setSelectionRange(at, at);
      input.focus();
    });
  };
  const choose = async (choice: Choice | undefined) => {
    const current = token();
    if (!current || !choice) return;
    let id = choice.id;
    if (choice.create && current.kind === 'page') {
      try {
        id = await props.workshop.createPage(choice.title);
      } catch (reason) {
        setError(reason instanceof Error ? reason.message : String(reason));
        return;
      }
    }
    if (current.kind === 'type') {
      replace(current.from, current.to, `${typeSpelling(choice.title, id || undefined)} `);
      return;
    }
    if (id) picked.set(foldName(choice.title), id);
    replace(current.from, current.to, `[[${choice.title}]]`);
  };

  // A submission owns its draft until IndexedDB accepts it; delivery then uses the workshop's durable queue.
  let accepting = false;
  const submit = async (again: boolean) => {
    const text = bodyText();
    if (!text || accepting) return;
    const submittedDraft = draft();
    const state = plan();
    let body = text,
      value: TaskState | null = null;
    if (state?.choice)
      ({ text: body, value } = planDateToken(text, state.token, state.choice, isTask() ? newTask('todo') : null));
    else if (isTask()) value = { ...newTask('todo'), scheduled: props.schedule ? props.contextDate() : null };
    const links = new Map(picked);
    accepting = true;
    setPending(count => count + 1);
    setError('');
    try {
      const receipt = await props.workshop.appendCapture(
        props.prepare ? props.prepare(body.trim()) : body.trim(),
        value,
        [...links],
        {
          targetPageId: props.targetPageId,
          question: props.question ?? (props.inlineInbox && inboxQuestion(text, isTask())),
          section: props.targetPageId ? undefined : props.section,
        } satisfies Pick<CaptureIntent, 'targetPageId' | 'question' | 'section'>,
      );
      // Typing while the storage transaction finishes stays in the next line.
      const next =
        draft() === submittedDraft
          ? ''
          : draft().startsWith(submittedDraft)
            ? draft().slice(submittedDraft.length)
            : draft();
      if (next !== draft()) {
        picked.clear();
        setDraft(next);
        const visible = capturePresentation(next).text;
        setCaret(visible.length);
        input.value = visible;
        fit();
        input.setSelectionRange(visible.length, visible.length);
      }
      if (!props.taskOnly && !again && !next) setTask(false);
      props.onSaved?.(again, receipt, next);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      accepting = false;
      setPending(count => count - 1);
    }
  };

  const keydown = (event: KeyboardEvent) => {
    if (event.isComposing) return;
    const count = choices()?.length ?? 0;
    if (open() && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
      event.preventDefault();
      setIndex(value => (value + (event.key === 'ArrowDown' ? 1 : -1) + count) % count);
    } else if (
      open() &&
      ((event.key === 'Enter' && !event.metaKey && !event.ctrlKey) || (event.key === 'Tab' && !event.shiftKey))
    ) {
      event.preventDefault();
      void choose(choices()?.[index()]);
    } else if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      void submit(event.shiftKey);
    } else if (event.key === 'Enter') {
      event.preventDefault();
      void submit(event.shiftKey);
    } else if (
      event.key === 'Backspace' &&
      !draft() &&
      input.selectionStart === 0 &&
      input.selectionEnd === 0 &&
      ((!props.fixedKind && !props.taskOnly && task()) || (props.fixedKind && props.onTaskChange))
    ) {
      event.preventDefault();
      if (!props.fixedKind) setTask(false);
      else props.onTaskChange?.(false);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      const completing = props.inlineInbox ? open() : !!token();
      if (token()) setDismissed(presentation().text);
      if (!completing) props.onCancel?.();
    }
  };
  const track = () => setCaret(input.selectionStart ?? input.value.length);
  const acceptInput = () => {
    if (input instanceof HTMLTextAreaElement && /[\r\n]/.test(input.value)) {
      // A line is one line: pasted breaks become spaces, as an input would have taken them.
      const at = input.value.slice(0, input.selectionStart ?? input.value.length).replace(/[\r\n]+/g, ' ').length;
      input.value = input.value.replace(/[\r\n]+/g, ' ');
      input.setSelectionRange(at, at);
    }
    const text = input.value;
    const prefix = matchTaskPrefix(text);
    const start = Math.max(0, (input.selectionStart ?? text.length) - prefix.length);
    const end = Math.max(0, (input.selectionEnd ?? text.length) - prefix.length);
    if (prefix && (!props.fixedKind || props.taskOnly || props.onTaskChange)) {
      if (!props.fixedKind) setTask(true);
      else props.onTaskChange?.(true);
      input.value = text.slice(prefix.length);
      input.setSelectionRange(start, end);
    }
    const next = editCaptureDraft(draft(), input.value);
    fit();
    setDraft(next);
    track();
    setError('');
    props.onTextChange?.(next);
  };
  onMount(() => {
    acceptInput();
    props.inputRef?.(input);
    requestAnimationFrame(fit);
  });

  return (
    <div class="capture-field" classList={{ busy: busy() }}>
      <div
        ref={line}
        class="capture-line"
        classList={{ 'capture-boxed': !!props.boxed }}
        onPointerDown={event => {
          if (
            props.boxed &&
            event.target !== input &&
            !(event.target instanceof Element && event.target.closest('button'))
          ) {
            event.preventDefault();
            input.focus();
          }
        }}
      >
        <Show
          when={!props.taskOnly && !props.fixedKind}
          fallback={
            props.boxed ? (
              <Icon name="plus" class="capture-plus" />
            ) : (
              (props.leading ?? <Icon name={props.taskOnly ? 'select' : 'bullet'} />)
            )
          }
        >
          <button
            type="button"
            class="capture-kind"
            aria-pressed={task()}
            aria-label={task() ? 'Task' : 'Make task'}
            title={task() ? 'Task' : 'Make task'}
            onMouseDown={event => event.preventDefault()}
            onClick={() => {
              setTask(value => !value);
              if (props.inlineInbox) input.focus();
            }}
          >
            <Icon
              name={
                isTask() || (plan()?.explicit && plan()?.choice)
                  ? 'select'
                  : hasCards()
                    ? 'card'
                    : props.boxed
                      ? 'plus'
                      : 'bullet'
              }
            />
          </button>
        </Show>
        <Dynamic
          component={field}
          ref={(element: HTMLInputElement) => {
            input = element;
            if (element instanceof HTMLTextAreaElement) element.rows = 1;
          }}
          class="capture-input"
          aria-label={props.label}
          placeholder={props.placeholder}
          value={presentation().text}
          aria-busy={busy()}
          autocomplete="off"
          spellcheck
          role="combobox"
          aria-expanded={open()}
          aria-autocomplete="list"
          onInput={event => {
            if (event.isComposing) {
              setDraft(editCaptureDraft(draft(), event.currentTarget.value));
              track();
              fit();
            } else acceptInput();
          }}
          onCompositionEnd={acceptInput}
          onKeyDown={keydown}
          onKeyUp={track}
          onClick={track}
          onSelect={track}
        />
        <Show when={preview()}>
          {state => (
            <span class="capture-inline-preview" classList={{ warning: state().warning }} role="status">
              <Show when={!state().warning}>
                <Icon name="calendar" />
              </Show>
              <span class="capture-inline-plan">{state().label}</span>
              <Show when={!state().warning && !props.children}>
                <span class="capture-inline-enter">↵ add</span>
              </Show>
            </span>
          )}
        </Show>
        <Show when={props.boxed && !preview() && props.trailing}>
          <span class="capture-trailing" aria-hidden="true">
            {props.trailing}
          </span>
        </Show>
      </div>
      <Show when={tags().length}>
        <div class="capture-tags" aria-label="Tags in draft">
          <For each={tags()}>
            {tag => (
              <span class="capture-tag">
                <Icon name={tagIcon(tag)} />
                {tag.value}
              </span>
            )}
          </For>
        </div>
      </Show>
      <Show when={open()}>
        <Popup
          anchor={line}
          role="listbox"
          label={token()?.kind === 'type' ? 'Tags' : 'Notes'}
          class="picker capture-choices"
          width={line.offsetWidth}
          autofocus={false}
          onDismiss={() => setDismissed(presentation().text)}
        >
          <div class="picker-list" onMouseDown={event => event.preventDefault()}>
            <For each={choices()}>
              {(choice, row) => {
                const pageIcon = choice.block ? createPageIcon(props.workshop, () => choice.block!) : undefined;
                const icon = (): IconName =>
                  choice.create
                    ? 'plus'
                    : token()?.kind === 'type'
                      ? choice.icon
                        ? noteKindIcon({ key: '', icon: choice.icon })
                        : 'tag'
                      : (pageIcon?.() ?? 'page');
                return (
                  <div
                    role="option"
                    aria-selected={index() === row()}
                    class="picker-row"
                    classList={{ selected: index() === row() }}
                    onMouseMove={() => {
                      if (index() !== row()) setIndex(row());
                    }}
                    onKeyDown={event => {
                      if (event.key === 'Enter') {
                        event.preventDefault();
                        void choose(choice);
                      }
                    }}
                    onClick={() => {
                      void choose(choice);
                    }}
                  >
                    <Icon name={icon()} />
                    <span class="picker-text">
                      {choice.create
                        ? `${token()?.kind === 'type' ? 'Create tag' : 'Create note'} “${choice.title}”`
                        : choice.title}
                    </span>
                    <Show when={choice.alias}>{alias => <span class="reference-via">via {alias()}</span>}</Show>
                  </div>
                );
              }}
            </For>
          </div>
        </Popup>
      </Show>
      <Show when={props.hint}>
        <p class="capture-hint">{props.hint}</p>
      </Show>
      <Show when={error()}>
        <p class="capture-error" role="alert">
          {error()}
        </p>
      </Show>
      {props.children?.({
        task: isTask,
        busy,
        submit: again => {
          void submit(again);
        },
      })}
    </div>
  );
}
