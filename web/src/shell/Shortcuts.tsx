import { createMemo, For, Show } from 'solid-js';
import type { Command, CommandRegistry } from '../core/contract';
import { keyLabel, keysLabel } from '../core/beside';
import { Popup } from '../ui/Popup';
import { isPhone } from '../ui/viewport';
import { cardOperators } from '../core/card-text';
import './shortcuts.css';

/** What can be written into a block. Operators come from the card parser so the sheet cannot drift from it. */
const syntax: { write: string; means: string }[] = [
  { write: '#tag', means: 'What this note is. A new name makes a new tag.' },
  { write: '#task', means: 'A checkbox, status, schedule, deadline, priority and repeat.' },
  { write: '#question', means: 'A revisit date, criteria and assessments.' },
  { write: '#project', means: 'An outcome, deadline and active state.' },
  { write: '#source', means: 'A snapshot, reading state and citation key.' },
  { write: 'name:: value', means: 'A field on this note. A name no field has makes one.' },
  {
    write: '>>  <<  <>  {{c1::…}}',
    means: `A card: ${(['>>', '<<', '<>'] as const).map(op => cardOperators[op].label).join(', ')}, cloze. Its tags are its decks. Also ${(['>>>', '>>1.', ';;'] as const).map(op => `${op} ${cardOperators[op].label}`).join(', ')}.`,
  },
  {
    write: '@friday  @due monday',
    means: 'Schedule or deadline on this note. It is not a task until it is tagged one.',
  },
  { write: '[[', means: 'A reference to another note.' },
  { write: '((', means: 'A frozen quote of another note.' },
  { write: '/', means: 'Everything else: tags, fields, task states, images, views.' },
];

const sections: Command['section'][] = [
  'Navigation',
  'Create',
  'Editing',
  'Outline',
  'Note',
  'Page',
  'View',
  'Vim',
  'Go to',
];

/** Keys and syntax on one sheet. Bindings are read from the command registry, so only mounted surfaces contribute. */
export function Shortcuts(props: { commands: CommandRegistry; onDismiss(): void }) {
  const groups = createMemo(() => {
    const bound = props.commands.list().filter(command => command.keys?.length);
    return sections
      .map(section => ({ section, commands: bound.filter(command => command.section === section) }))
      .filter(group => group.commands.length);
  });
  const sheet = isPhone();
  return (
    <Popup
      anchor={document.body}
      placement={sheet ? 'sheet' : 'top'}
      width={820}
      fitContent
      class="shortcuts"
      label="Keys and syntax"
      onDismiss={props.onDismiss}
    >
      <header class="shortcuts-head">
        <h2 class="popup-title">Keys and syntax</h2>
        <kbd>{keyLabel('⌘/')}</kbd>
      </header>
      {/* The sheet takes focus here, so PageDown, Space and the arrows scroll it. */}
      <div class="shortcuts-columns" tabIndex={0} role="region" aria-label="Keys and syntax reference">
        <section class="shortcuts-syntax" aria-label="Syntax">
          <h3 class="shortcuts-section">Write</h3>
          <dl>
            <For each={syntax}>
              {row => (
                <>
                  <dt>
                    <code>{row.write}</code>
                  </dt>
                  <dd>{row.means}</dd>
                </>
              )}
            </For>
          </dl>
        </section>
        <section class="shortcuts-keys" aria-label="Keys">
          <h3 class="shortcuts-section">Press</h3>
          <For each={groups()}>
            {group => (
              <>
                <h4 class="shortcuts-group">{group.section === 'Page' ? 'This note' : group.section}</h4>
                <dl>
                  <For each={group.commands}>
                    {command => (
                      <>
                        <dt>
                          <kbd>{keysLabel(command.keys!)}</kbd>
                        </dt>
                        <dd>{command.title}</dd>
                      </>
                    )}
                  </For>
                </dl>
              </>
            )}
          </For>
          <Show when={!groups().some(group => group.section === 'Outline')}>
            <p class="muted shortcuts-note">Open a note to see its outline keys.</p>
          </Show>
        </section>
      </div>
    </Popup>
  );
}
