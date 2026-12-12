import { For, Show, onCleanup } from 'solid-js';
import { Button } from '../ui/Button';
import { isPhone } from '../ui/viewport';
import { Seg } from '../ui/Seg';

/** Only a permanent lock disables the input. A save must leave the switch focused for Undo and Redo. */
export function SettingSwitch(props: {
  id?: string;
  label?: string;
  describedBy?: string;
  checked: boolean;
  busy: boolean;
  disabled?: boolean;
  onChange(checked: boolean): Promise<unknown>;
}) {
  let input!: HTMLInputElement;
  // A saved Today template replaces its section rows. Follow the same switch, never a user who tabbed away.
  onCleanup(() => {
    if (!input.id || document.activeElement !== input) return;
    queueMicrotask(() => {
      if (document.activeElement === document.body) document.getElementById(input.id)?.focus({ preventScroll: true });
    });
  });
  return (
    <input
      ref={input}
      id={props.id}
      class="settings-switch"
      type="checkbox"
      role="switch"
      aria-label={props.label}
      aria-describedby={props.describedBy}
      checked={props.checked}
      disabled={props.disabled}
      aria-disabled={props.disabled || props.busy}
      onClick={event => {
        // Cancel native activation (including Space and label clicks) before it fires change.
        if (props.busy) event.preventDefault();
      }}
      onChange={async () => {
        await props.onChange(input.checked);
        // A rejected change may leave the acknowledged value unchanged, so Solid won't write it again.
        input.checked = props.checked;
      }}
    />
  );
}

/** One choice among a few: the phone's segmented control, or the mode tabs everywhere else. */
export function Choice<T extends string>(props: {
  label: string;
  value: T;
  options: readonly { value: T; label: string }[];
  disabled?: boolean;
  onChange(value: T): void;
}) {
  return (
    <Show
      when={isPhone()}
      fallback={
        <div class="mode-tabs settings-segments" role="group" aria-label={props.label}>
          <For each={props.options}>
            {option => (
              <Button
                aria-pressed={props.value === option.value}
                disabled={props.disabled}
                onClick={() => props.onChange(option.value)}
              >
                {option.label}
              </Button>
            )}
          </For>
        </div>
      }
    >
      <Seg label={props.label} value={props.value} options={props.options} onChange={props.onChange} />
    </Show>
  );
}
