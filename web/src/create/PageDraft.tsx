import { For, Show, createMemo, createResource, createSignal, createUniqueId, onMount } from 'solid-js';
import type { NoteKind } from '../api/types';
import type { WorkshopClient } from '../document/contract';
import { pendingCaretInput } from '../ui/pending-caret';
import { besideKey, opensBeside } from '../core/beside';
import type { OpenTarget } from '../core/contract';
import { Button } from '../ui/Button';
import type { CreatedNote, CreateKind } from './request';
import { DraftFields } from './DraftFields';
import { createPageDraft, type DraftFieldsState } from './draft';
import { foldName } from '../outline/names';
import { titleKey } from '../document/title-key';
import { kindNoun } from './kinds';
import { trackSlipLoading } from './slip-loading';

const gistPrompt: Record<string, (noun: string) => string> = {
  note: () => 'First line, optional',
  type: noun =>
    noun === 'person'
      ? 'Who they are, in a line'
      : noun === 'group'
        ? 'What the group is, in a line'
        : noun === 'thesis'
          ? 'The claim, in a sentence'
          : `What the ${noun} is, in a sentence`,
  question: () => 'Why it matters, in a sentence',
  project: () => 'The outcome, in a sentence',
};

export function PageDraft(props: {
  workshop: WorkshopClient;
  kind: CreateKind;
  noteKind?: NoteKind;
  text: string;
  gist: string;
  fields: DraftFieldsState;
  sheet: boolean;
  onTextChange(text: string): void;
  onGistChange(text: string): void;
  onFieldsChange(fields: DraftFieldsState): void;
  onBusyChange(busy: boolean): void;
  onDismiss(): void;
  onCreated?(note: CreatedNote): void;
  onOpen(target: OpenTarget, beside: boolean): void;
  onAdded(): void;
  status: string;
  defaultBeside?: boolean;
}) {
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal('');
  const id = createUniqueId();
  let title!: HTMLTextAreaElement;
  let gistInput: HTMLTextAreaElement | undefined;
  const mode = () => (props.kind.startsWith('type:') ? 'type' : props.kind);
  const noun = () => (props.noteKind ? kindNoun(props.noteKind) : props.kind === 'note' ? 'note' : props.kind);
  const query = () => props.text.trim();
  const [existing] = createResource(
    () => query() || false,
    async text => ({ title: text, id: await props.workshop.pageByTitle(text, false) }),
  );
  // Find's Pages scope combines completion (aliases) and text search (infix titles); titles named inside a longer draft,
  // such as Kitchen renovation in “Is the kitchen renovation worth it?”, come first.
  const [similar] = createResource(
    () => query() || false,
    async text => {
      const [names, hits] = await Promise.all([props.workshop.api.complete(text, 40), props.workshop.api.search(text)]);
      const folded = ` ${foldName(text).replace(/[^\p{L}\p{N}]+/gu, ' ')} `;
      const rows = new Map<string, { id: string; text: string; alias: string | null }>();
      for (const page of props.workshop.roots()) {
        if (page.kind !== 'page' || page.archived) continue;
        const name = foldName(page.text)
          .replace(/[^\p{L}\p{N}]+/gu, ' ')
          .trim();
        if (name.length >= 4 && folded.includes(` ${name} `) && name !== folded.trim())
          rows.set(page.id, { id: page.id, text: page.text, alias: null });
      }
      for (const row of names)
        if (row.kind === 'page' && !rows.has(row.id))
          rows.set(row.id, { id: row.id, text: row.text, alias: row.alias });
      for (const hit of hits)
        if (hit.block.kind === 'page' && !rows.has(hit.block.id))
          rows.set(hit.block.id, { id: hit.block.id, text: hit.block.text, alias: null });
      return [...rows.values()];
    },
  );
  const [type] = createResource(
    () => props.noteKind?.type_id || false,
    key => props.workshop.api.type(key),
  );
  const [recipes] = createResource(
    () => props.noteKind?.type_id || false,
    async id => (await props.workshop.api.cardTemplates(id)).filter(recipe => recipe.applied),
  );
  const found = () => (existing.latest?.title === query() ? (existing.latest.id ?? undefined) : undefined);
  const [kinds] = createResource(
    () => found() || false,
    key => props.workshop.api.noteKinds(key),
  );
  const member = () =>
    !!found() && (props.kind === 'note' || kinds()?.some(kind => kind.key === (props.noteKind?.key ?? props.kind)));
  const typePage = () => mode() === 'type' && !!props.noteKind && titleKey(query()) === titleKey(props.noteKind.name);
  trackSlipLoading(() => type.loading || recipes.loading || existing.loading || similar.loading);
  const matches = createMemo(() => (query() ? (similar() ?? []).filter(row => row.id !== found()).slice(0, 4) : []));
  const fit = () => {
    title.style.height = 'auto';
    title.style.height = `${title.scrollHeight}px`;
    if (gistInput) {
      gistInput.style.height = 'auto';
      gistInput.style.height = `${gistInput.scrollHeight}px`;
    }
  };
  onMount(() => {
    fit();
    title.focus();
    title.setSelectionRange(title.value.length, title.value.length);
  });

  async function submit(beside: boolean, again = false) {
    const text = query();
    if (!text || busy() || typePage()) return;
    setBusy(true);
    props.onBusyChange(true);
    setError('');
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    const pending = pendingCaretInput.prepare();
    try {
      const { pageId, caretId, caretOffset, note } = await createPageDraft(props.workshop, {
        kind: props.kind,
        noteKind: props.noteKind,
        text,
        gist: props.gist,
        fields: props.fields,
      });
      props.onAdded();
      if (note) props.onCreated?.(note);
      if (again) {
        pending();
        queueMicrotask(() => {
          fit();
          title.focus();
        });
      } else {
        if (!caretId) pending();
        props.onOpen(
          { kind: 'page', pageId, ...(caretId ? { caretId, caretOffset } : {}) },
          beside || !!props.defaultBeside,
        );
      }
    } catch (reason) {
      pending();
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
      props.onBusyChange(false);
    }
  }
  function keydown(event: KeyboardEvent) {
    if (event.key !== 'Enter' || event.isComposing) return;
    if (
      !event.metaKey &&
      !event.ctrlKey &&
      event.target instanceof HTMLElement &&
      !event.target.matches('.create-page-title, .new-kind-gist')
    )
      return;
    event.preventDefault();
    event.stopPropagation();
    const beside = opensBeside(event) && !event.shiftKey;
    const again = event.shiftKey && !event.altKey;
    void submit(beside, again);
  }
  return (
    <form
      class="create-page"
      classList={{ 'create-recipe': !!recipes()?.length }}
      onSubmit={event => {
        event.preventDefault();
        void submit(false);
      }}
      onKeyDown={keydown}
    >
      <Show when={recipes()?.length}>
        <div class="create-recipe-tag">
          <span class="outline-tag">#{props.noteKind?.name}</span>
          <span>{type()?.fields.length ?? 0} template fields</span>
        </div>
      </Show>
      <label class={recipes()?.length ? 'create-field-label' : 'visually-hidden'} for={`${id}-title`}>
        {recipes()?.length ? 'Note text' : 'Title'}
      </label>
      <textarea
        ref={title}
        id={`${id}-title`}
        class="create-page-title"
        rows={1}
        value={props.text}
        disabled={busy()}
        autocomplete="off"
        placeholder={`Name the ${noun()}`}
        onInput={event => {
          props.onTextChange(event.currentTarget.value.replace(/[\r\n]+/g, ' '));
          fit();
          setError('');
        }}
      />
      <Show
        when={!typePage() && found()}
        fallback={
          <Show when={!typePage() && !recipes()?.length}>
            <label class="visually-hidden" for={`${id}-gist`}>
              Gist
            </label>
            <textarea
              ref={gistInput}
              id={`${id}-gist`}
              class="new-kind-gist"
              rows={1}
              value={props.gist}
              disabled={busy()}
              autocomplete="off"
              placeholder={gistPrompt[mode()]?.(noun())}
              onInput={event => {
                props.onGistChange(event.currentTarget.value.replace(/[\r\n]+/g, ' '));
                fit();
              }}
            />
          </Show>
        }
      >
        <p class="new-kind-note">
          “{query()}”{' '}
          {member()
            ? `is already ${/^[aeiou]/i.test(noun()) ? 'an' : 'a'} ${noun()}.`
            : `already exists; it will be ${mode() === 'type' ? `filed under ${props.noteKind!.name}` : `made ${/^[aeiou]/i.test(noun()) ? 'an' : 'a'} ${noun()}`}.`}
        </p>
      </Show>
      <Show when={typePage()}>
        <p class="new-kind-note">“{props.noteKind!.name}” names the tag itself.</p>
      </Show>
      <Show when={!typePage()}>
        <DraftFields
          workshop={props.workshop}
          kind={props.kind}
          fieldIds={type()?.fields ?? []}
          existingId={found()}
          disabled={busy()}
          value={props.fields}
          onChange={props.onFieldsChange}
          recipes={recipes()}
          atomText={props.text}
        />
      </Show>
      <Show when={error() || existing.error || similar.error}>
        <p class="error" role="alert">
          {error() || String(existing.error ?? similar.error)}
        </p>
      </Show>
      <footer class="create-foot">
        <span class="create-keys">
          <Show
            when={props.status}
            fallback={
              <Show
                when={recipes()?.length}
                fallback={
                  <Show when={!props.sheet}>
                    <kbd>↵</kbd> Create <kbd>{besideKey}↵</kbd> Beside <kbd>⇧↵</kbd> Another <kbd>esc</kbd> Close
                  </Show>
                }
              >
                Note and cards saved together
              </Show>
            }
          >
            {text => <span role="status">{text()}</span>}
          </Show>
        </span>
        <Button
          type="submit"
          class="bordered create-add"
          disabled={!query() || busy() || typePage() || (mode() === 'type' && (!props.noteKind || recipes.loading))}
        >
          {busy()
            ? 'Saving…'
            : member()
              ? `Open ${noun()}`
              : found()
                ? `File as ${noun()}`
                : recipes()?.length
                  ? `Add ${noun()}`
                  : `Create ${noun()}`}
        </Button>
        <Show when={!props.sheet}>
          <Button class="create-cancel" disabled={busy()} onClick={props.onDismiss}>
            {props.status && !query() ? 'Done' : 'Cancel'}
          </Button>
        </Show>
      </footer>
      <Show when={matches().length}>
        <div class="create-matches" role="group" aria-label="Similar notes">
          <p class="new-kind-matches-label">Similar notes</p>
          <For each={matches()}>
            {row => (
              <div class="create-match">
                <span>
                  {row.text}
                  <Show when={row.alias}>{alias => <span class="reference-via"> via {alias()}</span>}</Show>
                </span>
                <Button disabled={busy()} onClick={() => props.onGistChange(`${props.gist} [[${row.text}]]`)}>
                  Link
                </Button>
                <Button disabled={busy()} onClick={() => props.onOpen({ kind: 'page', pageId: row.id }, false)}>
                  Open
                </Button>
              </div>
            )}
          </For>
        </div>
      </Show>
    </form>
  );
}
