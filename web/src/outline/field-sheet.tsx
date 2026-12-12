import {
  For,
  Show,
  createEffect,
  createMemo,
  createResource,
  createSignal,
  mapArray,
  on,
  onCleanup,
  untrack,
} from 'solid-js';
import type { Accessor, JSX } from 'solid-js';
import type { ChangeEvent, FieldDefinition, FieldKind, SubjectCriteria } from '../api/types';
import { FieldPicker } from '../fields/FieldPicker';
import { RelationPicker } from '../fields/RelationPicker';
import { writeFieldValue } from '../fields/value-editor';
import type { RelationPickIntent } from '../document/contract';
import type { OutlineIndex } from '../document/outline-index';
import { fieldHide } from '../core/hide';
import { isPhone } from '../ui/viewport';
import { entryAnchor, nextValueToFill, typeKeys } from '../fields/templates';
import { fieldLabel } from '../fields/kinds';
import { titleKey } from '../document/title-key';
import { isCatalogueField } from '../library/details';
import { fieldEntryId } from '../core/field-entry';
import { Icon } from '../ui/Icon';
import type { OutlineContext } from './context';
import { createFieldEntry } from '../fields/commands';
import { pendingCaretInput } from '../ui/pending-caret';
import { TaskFieldBed } from '../tasks/TaskFieldBed';
import { taskFieldName, type TaskFieldName } from '../tasks/task-fields';
import { newTask } from '../tasks/quick-date';

const noKeys: readonly string[] = [];

interface SheetState {
  owner: string;
  entries: readonly { id: string; field: string }[];
  template: readonly string[];
  present: ReadonlySet<string>;
  missing: readonly string[];
  /** Missing fields the owner's types require, shown whatever their Hide setting and even at rest. */
  required: ReadonlySet<string>;
}
interface PlacedSheet extends SheetState {
  anchor: string;
  depth: number;
}

export interface FieldSheet {
  FieldSlots(props: { id: string }): JSX.Element;
  Popups(): JSX.Element;
  /** Open the shared picker, including for an owner that does not yet have a field area. */
  pick(owner: string, anchor: HTMLElement): void;
  openTask(owner: string, field?: TaskFieldName, opener?: HTMLElement): void;
  hover(id: string | null): void;
  fill(entry: string): void;
  start(id: string): boolean;
  advance(id: string, backward?: boolean): void;
  key(event: KeyboardEvent, id: string): boolean;
  toggle(value: string, checked: boolean): void;
}

/** One resource per visible subject; responses only notify owners of that subject. */
function createSubjectCriteria(
  subjects: Accessor<readonly string[]>,
  lastChange: Accessor<ChangeEvent | null>,
  load: (subject: string) => Promise<SubjectCriteria>,
) {
  const resources = mapArray(subjects, subject => {
    const [criteria, { refetch }] = createResource(() => subject, load);
    createEffect(
      on(
        lastChange,
        change => {
          if (change?.blocks.some(block => block.id === subject) || change?.removed.includes(subject)) void refetch();
        },
        { defer: true },
      ),
    );
    const fields = createMemo(() => (!criteria.error ? (criteria()?.fields ?? []) : []), undefined, {
      equals: (a, b) => a.length === b.length && a.every((id, index) => id === b[index]),
    });
    return [subject, fields] as const;
  });
  return createMemo(() => new Map(resources()));
}

/** Every eligible owner has one stable field area, independent of selection and editing. */
export function createFieldSheet(
  context: Pick<
    OutlineContext,
    | 'doc'
    | 'props'
    | 'fields'
    | 'disposed'
    | 'definitionsById'
    | 'definitions'
    | 'indices'
    | 'selected'
    | 'selectedIds'
    | 'editing'
    | 'zoom'
    | 'folds'
    | 'apply'
    | 'setMessage'
    | 'showNotice'
    | 'templateFor'
    | 'requiredFor'
    | 'anyTemplate'
    | 'hasTemplate'
    | 'baseDepth'
    | 'setSelected'
    | 'editAt'
    | 'rowFocus'
  >,
  options: {
    offerValue(id: string, field: FieldDefinition): void;
    controlledId(): string | undefined;
    closeControlled(): void;
    onField(field: FieldDefinition): void;
    hiddenCounts: Accessor<ReadonlyMap<string, number>>;
    revealed: Accessor<ReadonlySet<string>>;
    reveal(owner: string): void;
  },
): FieldSheet {
  const {
    doc,
    props,
    definitionsById,
    definitions,
    indices,
    selected,
    selectedIds,
    editing,
    zoom,
    folds,
    apply,
    setMessage,
    templateFor,
    anyTemplate,
    hasTemplate,
    baseDepth,
  } = context;
  const [taskRequest, setTaskRequest] = createSignal<{ owner: string; field?: TaskFieldName; opener?: HTMLElement }>();
  const [dismissedTask, setDismissedTask] = createSignal<string>();
  createEffect(
    on(selected, owner => {
      setDismissedTask(undefined);
      if (taskRequest()?.owner !== owner) setTaskRequest(undefined);
    }),
  );
  function openTask(owner: string, field?: TaskFieldName, opener?: HTMLElement) {
    context.setSelected(owner);
    setDismissedTask(undefined);
    setTaskRequest({ owner, field, opener });
  }
  const fieldOf = (id: string) => definitionsById().get(fieldEntryId(doc.block(id)?.text ?? '') ?? '');
  // The type keys of each tagged row, with the text they came from, as of the last owner scan. Only a note whose
  // types have a template ever fills it; unchanged text is not tokenized again.
  let memberships = new Map<string, { text: string; keys: readonly string[] }>();
  const [membershipVersion, setMembershipVersion] = createSignal(0);
  // Inspect only committed changed blocks for tag changes; ordinary value typing never invalidates the owner scan.
  createEffect(
    on(props.workshop.lastChange, change => {
      if (!anyTemplate()) return;
      let changed = false;
      for (const block of change?.blocks ?? []) {
        if (block.page_id !== doc.pageId) continue;
        const previous = memberships.get(block.id)?.keys ?? noKeys;
        const next = typeKeys(block.text, []);
        if (previous.length !== next.length || previous.some((key, index) => key !== next[index])) changed = true;
      }
      if (changed) setMembershipVersion(value => value + 1);
    }),
  );
  // Only blocks with entries, a template or apparatus get per-owner memos/resources. The document lists the few rows
  // holding a task, project, perspective, manual types or an entry-shaped text; tags are read only while some type has
  // a template, and only a tag with one makes its row an owner. The page itself is always an owner.
  const candidates = createMemo(() => {
    doc.outline.version();
    doc.archivedVersion();
    membershipVersion();
    const known = definitionsById(),
      owners = new Set<string>([props.pageId]);
    const consider = (id: string) => {
      if (!doc.isArchived(id)) owners.add(id);
    };
    for (const id of doc.capabilityIds('task')) consider(id);
    for (const id of doc.capabilityIds('project')) consider(id);
    for (const row of doc.citingRows()) if (row.subject !== null) consider(row.id);
    for (const id of doc.capabilityIds('entry'))
      if (!doc.isArchived(id) && known.has(fieldEntryId(doc.block(id)?.text ?? '') ?? ''))
        owners.add(doc.outline.parentOf(id));
    const tagged = new Map<string, { text: string; keys: readonly string[] }>();
    if (anyTemplate()) {
      for (const id of doc.capabilityIds('manual')) {
        const block = doc.block(id);
        if (
          block &&
          !doc.isArchived(id) &&
          hasTemplate(
            typeKeys(
              untrack(() => block.text),
              block.manual_types,
            ),
          )
        )
          owners.add(id);
      }
      (doc.outline as OutlineIndex).each(0, Infinity, row => {
        if (doc.isArchived(row.id)) return;
        const text = untrack(() => doc.block(row.id)?.text ?? '');
        if (!text.includes('#')) return;
        const previous = memberships.get(row.id);
        const entry = previous?.text === text ? previous : { text, keys: typeKeys(text, []) };
        tagged.set(row.id, entry);
        if (hasTemplate(entry.keys)) owners.add(row.id);
      });
    }
    memberships = tagged;
    // Areas stack in outline order, the page first.
    return [...owners].sort((a, b) => doc.outline.indexOf(a) - doc.outline.indexOf(b));
  });
  function stateFor(owner: string, subjects: readonly string[] = []): SheetState {
    const known = definitionsById(),
      block = doc.block(owner);
    const entries = untrack(() =>
      doc.outline.children(owner).flatMap(id => {
        const field = doc.isArchived(id) ? null : fieldEntryId(doc.block(id)?.text ?? '');
        return field && known.has(field) ? [{ id, field }] : [];
      }),
    );
    const present = new Set(entries.map(entry => entry.field));
    const keys = [
      ...typeKeys(
        untrack(() => block?.text ?? ''),
        block?.manual_types ?? [],
      ),
      ...(block?.task?.status ? ['task'] : []),
      ...(block?.project ? ['project'] : []),
    ];
    const apparatus = block?.position
      ? definitions()
          .filter(field => ['gist', 'work'].includes(field.name.trim().toLowerCase()))
          .sort(
            (a, b) => Number(a.name.trim().toLowerCase() === 'work') - Number(b.name.trim().toLowerCase() === 'work'),
          )
          .map(field => field.id)
      : [];
    const template = [
      ...new Set([
        ...apparatus,
        ...subjects,
        ...templateFor(keys),
        ...(block?.task && !block.task.status
          ? definitions()
              .filter(field => field.built_in && field.name === 'scheduled')
              .map(field => field.id)
          : []),
      ]),
    ].filter(id => known.has(id) && !(block?.source && isCatalogueField(known.get(id)!.name)));
    const missing = template.filter(id => !present.has(id));
    const required = context.requiredFor(keys);
    return { owner, entries, template, present, missing, required: new Set(missing.filter(id => required.has(id))) };
  }
  const subjects = createMemo(
    () => {
      const visible = indices(),
        result = new Set<string>();
      for (const owner of candidates()) {
        if (!visible.has(owner) && !(owner === props.pageId && !zoom())) continue;
        const subject = doc.block(owner)?.position?.subject_id;
        if (subject) result.add(subject);
      }
      return [...result];
    },
    undefined,
    { equals: (a, b) => a.length === b.length && a.every((id, index) => id === b[index]) },
  );
  const criteria = createSubjectCriteria(
    subjects,
    props.workshop.lastChange,
    async subject => (await props.workshop.api.positions({ subject, limit: 0 })).criteria,
  );
  const owners = mapArray(candidates, owner =>
    createMemo(() => {
      doc.outline.version();
      doc.archivedVersion();
      membershipVersion();
      const subject = doc.block(owner)?.position?.subject_id;
      return stateFor(owner, subject ? criteria().get(subject)?.() : undefined);
    }),
  );
  const states = createMemo(() => new Map(owners().map(state => [state().owner, state()])));
  // One pass over visible rows places every area; never re-scan a 1k-row page for each owner.
  const placed = createMemo(() => {
    const all = states(),
      rows = indices(),
      closed = folds();
    const entries = new Map<string, string>();
    for (const state of all.values()) for (const entry of state.entries) entries.set(entry.id, state.owner);
    // An owner's area follows the last shown row under its entries. Only entries anchor, so a page without any walks
    // no rows, and one with some walks only their subtrees.
    const anchors = new Map<string, string>();
    const anchored = new Map<string, number>();
    for (const [entry, owner] of entries) {
      const start = doc.outline.indexOf(entry);
      if (start < 0) continue;
      (doc.outline as OutlineIndex).each(start, doc.outline.subtreeEnd(start), row => {
        const at = rows.get(row.id);
        if (at === undefined || at <= (anchored.get(owner) ?? -1)) return;
        anchored.set(owner, at);
        anchors.set(owner, row.id);
      });
    }
    const byAnchor = new Map<string, PlacedSheet[]>();
    for (const state of all.values()) {
      if (closed.has(state.owner) || (!state.entries.length && !state.template.length)) continue;
      if (!rows.has(state.owner) && !(state.owner === props.pageId && !zoom())) continue;
      const anchor = anchors.get(state.owner) ?? state.owner;
      const value = { ...state, anchor, depth: doc.outline.depth(state.owner) + 1 - baseDepth() };
      const group = byAnchor.get(anchor);
      if (group) group.unshift(value);
      else byAnchor.set(anchor, [value]);
    }
    return byAnchor;
  });
  const [hovered, setHovered] = createSignal<string | null>(null);
  const [filling, setFilling] = createSignal<string | null>(null);
  const emptySlots = new Map<string, string>();
  function belongs(id: string | null, owner: string): boolean {
    if (!id) return false;
    if (id === owner) return true;
    for (let child = id; child !== props.pageId; ) {
      const parent = doc.outline.parentOf(child);
      if (parent === owner) return !!fieldOf(child);
      if (parent === child) break;
      child = parent;
    }
    return false;
  }
  const [picker, setPicker] = createSignal<{ owner: string; anchor: HTMLElement } | null>(null);
  const [instance, setInstance] = createSignal<{ owner: string; anchor: HTMLElement; field: FieldDefinition } | null>(
    null,
  );
  function pick(owner: string, anchor: HTMLElement) {
    setPicker({ owner, anchor });
  }
  function start(id: string): boolean {
    const field = fieldOf(id);
    if (field) {
      openField(doc.outline.parentOf(id), field.id);
      return true;
    }
    const entry = doc.outline.parentOf(id);
    setFilling(fieldOf(entry) ? doc.outline.parentOf(entry) : null);
    return false;
  }
  function openValue(entry: string, backward: boolean, current?: string) {
    const value = nextValueToFill(doc.outline.children(entry), id => !doc.isArchived(id), backward, current);
    if (!value) return false;
    // Going backward can land on a continuation still grouped under the first value.
    if (!indices().has(value)) context.setSelected(value);
    context.editAt(value, doc.block(value)?.text.length ?? 0, true);
    return true;
  }
  function openField(owner: string, fieldId: string, backward = false) {
    const field = definitionsById().get(fieldId);
    if (!field) return;
    setFilling(owner);
    const state = states().get(owner) ?? stateFor(owner);
    const entry = state.entries.find(entry => entry.field === fieldId);
    if (!entry) {
      add(owner, field);
      return;
    }
    if (!openValue(entry.id, backward)) fill(entry.id);
  }
  function advance(id: string, backward = false) {
    const owner = filling(),
      entry = doc.outline.parentOf(id),
      field = fieldOf(entry);
    if (!owner || !field) return;
    options.closeControlled();
    if (openValue(entry, backward, id)) return;
    const state = states().get(owner) ?? stateFor(owner);
    const order = [...new Set([...state.template, ...state.entries.map(entry => entry.field)])];
    const next = order[order.indexOf(field.id) + (backward ? -1 : 1)];
    if (next) openField(owner, next, backward);
    else context.rowFocus(id);
  }
  function key(event: KeyboardEvent, id: string): boolean {
    const owner = filling();
    const root = zoom();
    if (root && owner && doc.outline.indexOf(owner) < doc.outline.indexOf(root)) {
      setFilling(null);
      return false;
    }
    if (!owner || event.metaKey || event.ctrlKey || event.altKey || event.isComposing || event.keyCode === 229)
      return false;
    const entry = doc.outline.parentOf(id);
    const field = fieldOf(entry);
    if (!field || doc.outline.parentOf(entry) !== owner) {
      setFilling(null);
      return false;
    }
    if (event.key === 'Tab') {
      advance(id, event.shiftKey);
      return true;
    }
    if (event.key === 'Escape') {
      setFilling(null);
      options.closeControlled();
      context.rowFocus(id);
      return true;
    }
    if (event.key !== 'Enter' || event.shiftKey || doc.block(id)?.text.trim()) return false;
    setFilling(null);
    options.closeControlled();
    const createdEntry = emptySlots.get(id);
    if (createdEntry && doc.outline.children(createdEntry).length === 1 && !doc.outline.children(id).length) {
      apply({ kind: 'delete', ids: [createdEntry] }, false);
      emptySlots.delete(id);
    }
    const ordinary = doc.outline.children(owner).find(child => !doc.isArchived(child) && !fieldOf(child));
    if (ordinary) context.editAt(ordinary, 0, true);
    else {
      const after = doc.outline.children(owner).at(-1) ?? null;
      apply({ kind: 'insert', parentId: owner, after }, true);
    }
    return true;
  }
  // Enter skips an untouched value picker; once its query or highlight has been used, Enter is the picker's choice.
  let engaged: string | null = null;
  const controlledKey = (event: KeyboardEvent) => {
    const id = options.controlledId();
    if (!id) return;
    // The date editor validates and commits its draft before advancing the owner's slots.
    if (event.key === 'Tab' && event.target instanceof Element && event.target.closest('.date-picker')) return;
    const query =
      event.target instanceof HTMLInputElement && event.target.classList.contains('picker-input') ? event.target : null;
    if (query && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) engaged = id;
    if (event.key === 'Enter' && query && (query.value.trim() || engaged === id)) return;
    if (key(event, id)) {
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  };
  document.addEventListener('keydown', controlledKey, true);
  onCleanup(() => document.removeEventListener('keydown', controlledKey, true));
  function add(owner: string, field: FieldDefinition, valueText?: string, relationPick?: RelationPickIntent) {
    const name = taskFieldName(field);
    if (name && name !== 'project') {
      if (!doc.block(owner)?.task) {
        const value = newTask();
        if (name === 'status') value.status = 'todo';
        const result = doc.edit({ kind: 'task', id: owner, value });
        if (!result.ok) {
          setMessage(result.reason);
          return;
        }
      }
      openTask(owner, name);
      return;
    }
    setFilling(owner);
    const state = states().get(owner) ?? stateFor(owner);
    const after = entryAnchor(doc.outline.children(owner), state.entries, state.template, field.id);
    const checkbox = field.kind === 'checkbox';
    const result = relationPick
      ? writeFieldValue(doc, { field, ownerId: owner, after }, valueText ?? '', undefined, relationPick)
      : apply(
          {
            kind: 'addFieldEntries',
            parentId: owner,
            after,
            entries: [{ fieldId: field.id, value: valueText ?? (checkbox ? 'yes' : '') }],
          },
          !checkbox && !valueText,
        );
    const value = result?.ok ? result.caret?.id : undefined;
    if (value && !checkbox && !valueText) emptySlots.set(value, doc.outline.parentOf(value));
    // Retain a newly chosen hidden field before the queued structural caret restore checks visible rows.
    if (value && fieldHide(field) !== 'never') context.setSelected(value);
    if (value && (checkbox || valueText)) context.rowFocus(value);
    if (value && !checkbox && !valueText) queueMicrotask(() => options.offerValue(value, field));
  }
  function choose(owner: string, anchor: HTMLElement, field: FieldDefinition) {
    if (field.kind === 'instance') setInstance({ owner, anchor, field });
    else add(owner, field);
  }
  let cancelCreationInput: (() => void) | undefined;
  onCleanup(() => cancelCreationInput?.());
  // A source's catalogue fields belong to its header and card, so its own Add field never offers or creates them.
  async function create(owner: string, name: string, kind: FieldKind, anchor: HTMLElement, source: EventTarget | null) {
    if (doc.block(owner)?.source && isCatalogueField(name)) {
      context.showNotice(`Edit ${name.trim()} in the source's details.`);
      return;
    }
    const register = context.fields.error ? undefined : context.fields();
    if (!register) {
      setMessage('Field definitions are unavailable. Try again when connected.');
      return;
    }
    let createdValue!: string,
      left = false,
      write: Promise<void> | undefined;
    // The accepting picker can hand focus back to its button before the new row exists.
    const ownsTarget = (target: EventTarget | null) =>
      target === source || (target === anchor && anchor instanceof HTMLButtonElement);
    const pending = ['text', 'number', 'span', 'url', 'identifier'].includes(kind)
      ? pendingCaretInput.prepare({
          ownsTarget,
          onText: text => {
            // Once the value is live, keep the requested caret current even if its host hasn't mounted yet.
            if (editing() === createdValue) {
              apply({ kind: 'text', id: createdValue, text, caret: text.length }, true);
              return;
            }
            write = props.workshop.queueCreatedValueText(createdValue, doc.pageId, text);
            void write.catch(error => setMessage(error instanceof Error ? error.message : String(error)));
          },
          onLeave: () => {
            left = true;
            if (editing() === createdValue) {
              setFilling(null);
              context.rowFocus(createdValue);
            }
          },
        })
      : undefined;
    cancelCreationInput = pending;
    try {
      const { field, value, change } = await createFieldEntry(
        props.workshop,
        doc,
        register,
        owner,
        name,
        kind,
        valueId => {
          createdValue = valueId;
        },
      );
      // New input can extend a write already in flight. Hand off only after the latest accepted prefix is committed.
      for (let current = write; current; current = write !== current ? write : undefined) await current;
      if (context.disposed) return;
      options.onField(field);
      if (pending?.signal.aborted) {
        const focus = document.activeElement;
        if (!left || pending !== cancelCreationInput || (focus !== document.body && !ownsTarget(focus))) return;
      }
      const bufferedText = write ? doc.block(value)?.text : '';
      if (bufferedText) {
        let expected = bufferedText;
        const replace = async (text: string) => {
          await doc.flush();
          const block = doc.block(value);
          if (!block || block.text !== expected) throw new Error('The field value changed. Nothing was overwritten.');
          await props.workshop.commit(
            [{ op: 'edit_text', id: value, base_revision: block.revision, text }],
            'Edit new field value',
            [doc.pageId],
          );
          expected = text;
        };
        doc.rememberChange({ undo: () => replace(''), redo: () => replace(bufferedText) });
      }
      setFilling(left ? null : owner);
      context.setSelected(value);
      if (pending && !pending.signal.aborted) pendingCaretInput.begin(props.pane, value);
      if (kind === 'checkbox' || left) context.rowFocus(value);
      else context.editAt(value, doc.block(value)?.text.length ?? 0, true);
      context.showNotice(`Created field “${field.name}”`, bufferedText ? undefined : change.undo);
    } catch (error) {
      pending?.();
      setMessage(error instanceof Error ? error.message : String(error));
    }
  }
  function fill(entry: string) {
    const field = fieldOf(entry);
    if (!field) return;
    setFilling(doc.outline.parentOf(entry));
    const checkbox = field.kind === 'checkbox';
    const result = apply({ kind: 'insert', parentId: entry, after: null, text: checkbox ? 'yes' : '' }, !checkbox);
    const value = result?.ok ? result.caret?.id : undefined;
    if (value && !checkbox) queueMicrotask(() => options.offerValue(value, field));
  }
  function toggle(value: string, checked: boolean) {
    const result = doc.edit({ kind: 'text', id: value, text: checked ? 'no' : 'yes' });
    if (!result.ok) setMessage(result.reason);
  }
  function Area(area: { state: PlacedSheet }) {
    if (doc.block(area.state.owner)?.task) {
      // Keep outline task rows compact by default; expand the full task bed on explicit request or at the root/zoomed task.
      const focused = () =>
        dismissedTask() !== area.state.owner &&
        (taskRequest()?.owner === area.state.owner ||
          (!isPhone() && (area.state.owner === props.pageId || zoom() === area.state.owner)));
      return (
        <Show when={focused()}>
          <div
            class="field-slots task-field-slots"
            style={{ '--slot-depth': area.state.depth }}
            data-field-owner={area.state.owner}
          >
            <TaskFieldBed
              workshop={props.workshop}
              doc={doc}
              id={area.state.owner}
              fields={definitions()}
              template={area.state.template}
              contextDate={doc.root()?.kind === 'journal' ? doc.root()!.text : props.workshop.todayDate()}
              sheet={isPhone()}
              initialField={taskRequest()?.owner === area.state.owner ? taskRequest()?.field : undefined}
              opener={taskRequest()?.owner === area.state.owner ? taskRequest()?.opener : undefined}
              onFieldOpened={() =>
                setTaskRequest(request =>
                  request?.owner === area.state.owner ? { owner: request.owner, opener: request.opener } : request,
                )
              }
              onDismiss={() => {
                setTaskRequest(undefined);
                context.rowFocus(area.state.owner);
                setDismissedTask(area.state.owner);
              }}
            />
          </div>
        </Show>
      );
    }
    const root = () => area.state.owner === props.pageId;
    const multiSelected = () => selectedIds().length > 1;
    // A page owner is never selected or edited itself, so its slots stay at rest; nested owners show them only while focused on a single row.
    const focused = () =>
      root() ||
      (!multiSelected() &&
        (filling() === area.state.owner ||
          belongs(selected(), area.state.owner) ||
          belongs(editing(), area.state.owner)));
    const shown = (id: string) => area.state.required.has(id) || fieldHide(definitionsById().get(id)) === 'never';
    const missing = createMemo(() =>
      focused()
        ? area.state.missing.filter(id => options.revealed().has(area.state.owner) || shown(id))
        : area.state.missing.filter(id => area.state.required.has(id)),
    );
    const hidden = () =>
      (options.hiddenCounts().get(area.state.owner) ?? 0) + area.state.missing.filter(id => !shown(id)).length;
    const active = () =>
      belongs(hovered(), area.state.owner) ||
      belongs(selected(), area.state.owner) ||
      belongs(editing(), area.state.owner);
    const Controls = () => (
      <div class="field-area-controls" classList={{ 'field-area-active': active(), 'field-area-root': root() }}>
        <button
          type="button"
          class="field-area-add"
          aria-haspopup="dialog"
          aria-expanded={picker()?.owner === area.state.owner}
          onClick={event => pick(area.state.owner, event.currentTarget)}
        >
          <Icon name="plus" />
          {root() ? 'Add field' : 'Field'}
        </button>
        <Show when={hidden()}>
          <button
            type="button"
            class="field-area-hidden"
            aria-expanded={options.revealed().has(area.state.owner)}
            onClick={() => options.reveal(area.state.owner)}
          >
            {hidden()} hidden
          </button>
        </Show>
      </div>
    );
    return (
      <Show when={root() || missing().length} fallback={<Controls />}>
        <div
          class="field-slots"
          classList={{ 'field-slots-root': root() }}
          data-field-owner={area.state.owner}
          style={{ '--slot-depth': area.state.depth }}
          onPointerEnter={() => setHovered(area.state.owner)}
          onPointerLeave={() => setHovered(null)}
        >
          <For each={missing()}>
            {id => (
              <Show when={definitionsById().get(id)}>
                {field => (
                  <button
                    type="button"
                    class="field-slot"
                    aria-label={`Add ${fieldLabel(field())} value`}
                    onClick={event => choose(area.state.owner, event.currentTarget, field())}
                  >
                    <span class="field-slot-label">
                      <Icon name="field" />
                      <span>{fieldLabel(field())}</span>
                    </span>
                    <span class="field-slot-value">
                      <span class="field-slot-add" aria-hidden="true">
                        Add…
                      </span>
                    </span>
                  </button>
                )}
              </Show>
            )}
          </For>
          <Controls />
        </div>
      </Show>
    );
  }
  function FieldSlots(slotProps: { id: string }) {
    return <For each={placed().get(slotProps.id)}>{state => <Area state={state} />}</For>;
  }
  function pickerFields(owner: string) {
    const block = doc.block(owner);
    return definitions().filter(
      field => (!block?.source || !isCatalogueField(field.name)) && (!!block?.task || !taskFieldName(field)),
    );
  }
  function pickerTemplateLabel(owner: string) {
    const block = doc.block(owner);
    if (block?.position) return 'From this recipe';
    const keys = [
      ...typeKeys(block?.text ?? '', block?.manual_types ?? []),
      ...(block?.task?.status ? ['task'] : []),
      ...(block?.project ? ['project'] : []),
    ];
    const names = new Map<string, string>();
    for (const field of context.fields.error ? [] : (context.fields()?.fields ?? []))
      for (const type of field.types) {
        names.set(type.id.toLowerCase(), type.name);
        names.set(titleKey(type.name), type.name);
      }
    return [...new Set(keys.flatMap(key => names.get(key) ?? []))].join(' · ') || 'Template';
  }
  function Popups() {
    return (
      <>
        <Show keyed when={picker()}>
          {value => (
            <FieldPicker
              anchor={value.anchor}
              label="Add field"
              fields={pickerFields(value.owner)}
              template={(states().get(value.owner) ?? stateFor(value.owner)).template}
              templateLabel={pickerTemplateLabel(value.owner)}
              exclude={(states().get(value.owner) ?? stateFor(value.owner)).present}
              onPick={field => {
                setPicker(null);
                choose(value.owner, value.anchor, field);
              }}
              onCreate={(name, kind, source) => {
                setPicker(null);
                void create(value.owner, name, kind, value.anchor, source);
              }}
              onDismiss={() => setPicker(null)}
            />
          )}
        </Show>
        <Show when={instance()}>
          {value => (
            <RelationPicker
              anchor={value().anchor}
              field={value().field}
              workshop={props.workshop}
              owner={{ id: value().owner, page: doc.block(value().owner)?.pageId ?? '' }}
              onDismiss={() => setInstance(null)}
              onError={setMessage}
              onPick={intent => {
                add(value().owner, value().field, `[[${intent.targetId ?? intent.query.trim()}]]`, intent);
                setInstance(null);
              }}
            />
          )}
        </Show>
      </>
    );
  }
  return { FieldSlots, Popups, pick, openTask, hover: setHovered, fill, toggle, start, key, advance };
}
