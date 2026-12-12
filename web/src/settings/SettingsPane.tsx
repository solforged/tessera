import { For, Show, createEffect, createMemo, createResource, createSignal, onCleanup, onMount } from 'solid-js';
import type { JSX } from 'solid-js';
import type { Backups, WorkshopInfo } from '../api/types';
import { DEMO, EMBEDDED, MOBILE } from '../core/mode';
import type { WorkshopClient } from '../document/contract';
import type { OpenTarget, PaneId, SettingsViewState } from '../core/contract';
import { besideHint, opensBeside } from '../core/beside';
import { Button } from '../ui/Button';
import { Icon } from '../ui/Icon';
import { Picker } from '../ui/Picker';
import { isPhone, matchesReducedMotion } from '../ui/viewport';
import { setThemePreference, themePreference } from '../ui/theme';
import { size, sync } from '../sync/state';
import { backupCovers, backupLabel, backupStale } from './backup';
import { cancelConfirm, escapeConfirm, focusCancel } from './confirm-focus';
import { HubDevices, PhoneDevices } from './DevicesSection';
import { BrowserBackups } from './BrowserBackups';
import {
  forgetWorkshop,
  knownWorkshops,
  loadWorkshops,
  workshopLabel,
  workshopOpening,
  workshopPlace,
  openWorkshop,
  reloadWorkshop,
  workshopName,
  workshopsHome,
} from './notebooks';
import { AgentSettings } from '../agent/AgentSettings';
import {
  deviceZone as currentDeviceZone,
  isoDate,
  isoMinute,
  matchZones,
  workshopZone,
  zoneChoices,
  zoneLabel,
  zoneOffset,
} from './time';
import type { ZoneChoice } from './time';
import { TodaySettings } from './TodaySettings';
import { PhoneAbout } from './About';
import { Choice, SettingSwitch } from './Choice';
import { Group } from './Group';
import '../ui/field-sheet.css';
import './settings.css';
import './devices.css';

const themes = [
  { value: 'system', label: 'System' },
  { value: 'light', label: 'Light' },
  { value: 'dark', label: 'Dark' },
] as const;

export function SettingsPane(props: {
  pane: PaneId;
  view: SettingsViewState;
  section?: 'notebooks' | 'devices' | 'agent' | 'today';
  deviceId?: string | null;
  workshop: WorkshopClient;
  onOpen(target: OpenTarget, beside: boolean): void;
  onViewChange(view: SettingsViewState): void;
}) {
  const [error, setError] = createSignal('');
  const [info] = createResource(async () => {
    try {
      return await props.workshop.api.workshop();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      return undefined;
    }
  });
  const [service] = createResource(
    () => !EMBEDDED,
    async () => {
      try {
        return await props.workshop.api.service();
      } catch (reason) {
        setError(reason instanceof Error ? reason.message : String(reason));
        return undefined;
      }
    },
  );
  // The phone gets a grouped list; its About also says how big the workshop is. The browser build cannot measure a folder.
  const phone = () => isPhone();
  const [workshopSize] = createResource(
    () => phone() && !DEMO,
    async () => {
      try {
        return (await props.workshop.api.workshopSize()).size;
      } catch {
        return undefined;
      }
    },
  );
  const [backups, { mutate: updateBackups }] = createResource(
    () => !EMBEDDED,
    async () => {
      try {
        return await props.workshop.api.backups();
      } catch (reason) {
        setError(reason instanceof Error ? reason.message : String(reason));
        return undefined;
      }
    },
  );
  const [backingUp, setBackingUp] = createSignal(false);
  const [removingBackups, setRemovingBackups] = createSignal(false);
  const [restoringBackup, setRestoringBackup] = createSignal(false);
  const [confirmBackup, setConfirmBackup] = createSignal<string | null>(null);
  // Back up now with nothing changed since the newest backup makes none; the status says so until the next change.
  const [unchangedAt, setUnchangedAt] = createSignal<number | undefined>();
  const unchanged = () => backupCovers(unchangedAt(), props.workshop.changeSequence());
  const backupBusy = () => backingUp() || removingBackups() || restoringBackup();
  const confirmTrigger = () => (confirmBackup()?.startsWith('restore:') ? 'restore' : 'delete');
  const cancelBackup = (from: Element) => cancelConfirm(from, confirmTrigger(), () => setConfirmBackup(null));
  const cancelBackupOnEscape = (event: KeyboardEvent & { currentTarget: Element }) =>
    escapeConfirm(event, confirmTrigger(), () => setConfirmBackup(null));
  const otherBytes = createMemo(() => backups()?.others.reduce((total, other) => total + other.size, 0) ?? 0);
  // The newest change's time tells a stale backup from an unchanged workshop.
  const [latestChange] = createResource(
    () => !EMBEDDED && props.workshop.changeSequence(),
    async () => {
      try {
        return (await props.workshop.api.history(1))[0]?.created_at;
      } catch {
        return undefined;
      }
    },
  );
  const removeBackups = async (remove: () => Promise<Backups>) => {
    if (backupBusy()) return;
    setRemovingBackups(true);
    setError('');
    try {
      updateBackups(await remove());
      setUnchangedAt(undefined);
      setConfirmBackup(null);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setRemovingBackups(false);
    }
  };
  const backUp = async () => {
    if (backupBusy()) return;
    setBackingUp(true);
    setError('');
    setUnchangedAt(undefined);
    // A change committed while the backup runs may not be in it, so only the sequence seen before it starts is covered.
    const covered = props.workshop.changeSequence();
    try {
      const result = await props.workshop.api.createBackup();
      updateBackups(result.backups);
      setUnchangedAt(result.created ? undefined : covered);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBackingUp(false);
    }
  };
  const restoreBackup = async (name: string) => {
    if (backupBusy()) return;
    setRestoringBackup(true);
    setError('');
    try {
      const current = await props.workshop.api.workshop();
      await props.workshop.api.restoreBackup(name);
      setConfirmBackup(null);
      await reloadWorkshop(props.workshop.api, current.path, 'The restored workshop');
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      setRestoringBackup(false);
    }
  };
  const [workshopPath, setWorkshopPath] = createSignal('');
  // A typed name that fails to open is explained beside the field, where it can be corrected.
  const [openError, setOpenError] = createSignal('');
  let pathInput: HTMLInputElement | undefined;
  const [forgetting, setForgetting] = createSignal<string | null>(null);
  const report = (reason: unknown) => setError(reason instanceof Error ? reason.message : String(reason));
  // A typed name or path goes by its last folder name while it opens.
  const switchTo = (
    path: string,
    create: boolean,
    label = workshopName(path.split('/').filter(Boolean).at(-1) ?? path),
  ) => {
    setError('');
    void openWorkshop(props.workshop, path, create, label).catch(report);
  };
  const openTyped = (create: boolean) => {
    const path = workshopPath().trim();
    if (!path) return;
    setError('');
    setOpenError('');
    void openWorkshop(props.workshop, path, create, workshopName(path.split('/').filter(Boolean).at(-1) ?? path)).catch(
      reason => {
        setOpenError(reason instanceof Error ? reason.message : String(reason));
        pathInput?.focus();
      },
    );
  };
  const forget = async (path: string) => {
    if (forgetting()) return;
    setForgetting(path);
    setError('');
    try {
      await forgetWorkshop(props.workshop.api, path);
    } catch (reason) {
      report(reason);
    } finally {
      setForgetting(null);
    }
  };
  const deviceZone = currentDeviceZone();
  const zone = workshopZone(props.workshop);
  const [zoneTime, setZoneTime] = createSignal(Date.now());
  const [zoneAnchor, setZoneAnchor] = createSignal<HTMLElement | null>(null);
  const [zoneQuery, setZoneQuery] = createSignal('');
  // The zones are listed only while the picker is open, and keep their last rows when it closes, so it never redraws them empty.
  const zones = createMemo<ZoneChoice[]>(previous => (zoneAnchor() ? zoneChoices(deviceZone, zone()) : previous), []);
  const zoneRows = createMemo<ZoneChoice[]>(
    previous => (zoneAnchor() ? matchZones(zones(), zoneQuery(), id => zoneOffset(id, zoneTime())) : previous),
    [],
  );
  let region!: HTMLDivElement;
  let main!: HTMLDivElement;
  // Where the pane was left; zero for one just opened.
  const leftAt = props.view.scroll;
  // Rows load after the pane opens, so its page can be too short at first to scroll back to where it was left. Each
  // change in its size tries again until the offset is reached or the reader takes over, and the page's own scrolls
  // are not saved meanwhile, so the place to return to is not replaced by wherever the short page happened to end.
  let restoreWatch: ResizeObserver | undefined;
  const stopRestore = () => {
    restoreWatch?.disconnect();
    restoreWatch = undefined;
  };
  const restoreScroll = (offset: number) => {
    region.scrollTop = offset;
    if (region.scrollTop >= offset - 1) return;
    restoreWatch = new ResizeObserver(() => {
      region.scrollTop = offset;
      if (region.scrollTop >= offset - 1) stopRestore();
    });
    restoreWatch.observe(main);
    restoreWatch.observe(region);
  };
  onCleanup(stopRestore);
  // Devices: the Mac shares and pairs; the phone copies. The browser demo does not sync.
  const devices = !EMBEDDED || MOBILE;
  const [deviceCount, setDeviceCount] = createSignal(0);
  const sections = createMemo(() => [
    { key: 'preferences', label: 'Preferences', count: 0 },
    { key: 'today', label: 'Today', count: 0 },
    ...(DEMO && !MOBILE ? [{ key: 'backups', label: 'Backups', count: 0 }] : []),
    ...(EMBEDDED
      ? []
      : [
          { key: 'notebooks', label: 'Workshops', count: knownWorkshops()?.notebooks.length ?? 0 },
          { key: 'backups', label: 'Backups', count: backups()?.backups.length ?? 0 },
        ]),
    ...(devices ? [{ key: 'devices', label: 'Devices', count: deviceCount() }] : []),
    ...(DEMO ? [] : [{ key: 'agent', label: 'Models', count: 0 }]),
    { key: 'about', label: 'About', count: 0 },
  ]);
  const number = (key: string) => sections().findIndex(section => section.key === key) + 1;
  const sectionId = (key: string) => `settings-${key}-${props.pane}`;
  const [current, setCurrent] = createSignal('preferences');
  const [scrolled, setScrolled] = createSignal(false);
  // A chosen section stays current until manual scrolling, since the last sections may not reach the header.
  const [chosen, setChosen] = createSignal<string | null>(null);
  const stickyHeaderHeight = () => {
    const header = region.querySelector<HTMLElement>('.settings-header');
    return header && getComputedStyle(header).position === 'sticky' ? header.offsetHeight : 0;
  };
  const follow = () => {
    setScrolled(region.scrollTop > 0);
    if (chosen()) {
      setCurrent(chosen()!);
      return;
    }
    const header = stickyHeaderHeight();
    let key = sections()[0]!.key;
    for (const section of sections()) {
      const element = document.getElementById(sectionId(section.key));
      if (element && element.getBoundingClientRect().top - region.getBoundingClientRect().top <= header + 1)
        key = section.key;
    }
    if (region.scrollTop > 0 && region.scrollTop + region.clientHeight >= region.scrollHeight - 1)
      key = sections().at(-1)!.key;
    setCurrent(key);
  };
  const release = () => {
    stopRestore();
    if (chosen()) {
      setChosen(null);
      follow();
    }
  };
  const reveal = (key: string) => {
    const element = document.getElementById(sectionId(key));
    if (!element) return;
    stopRestore();
    setChosen(key);
    setCurrent(key);
    const header = stickyHeaderHeight();
    const smooth = !matchesReducedMotion();
    const top = element.getBoundingClientRect().top - region.getBoundingClientRect().top + region.scrollTop - header;
    region.scrollTo({ top, behavior: smooth ? 'smooth' : 'auto' });
  };
  const when = (value: number) => isoMinute(value, zone());
  const heading = (index: number, key: string, label: string, aside?: JSX.Element) =>
    phone() ? (
      <span class="settings-group-label" id={`${sectionId(key)}-heading`}>
        {label}
      </span>
    ) : (
      <h2 class="field-section-head" id={`${sectionId(key)}-heading`}>
        <span class="field-rubric">{String(index).padStart(2, '0')}</span>
        <span>{label}</span>
        <span class="section-rule" />
        {aside}
      </h2>
    );
  const zoneText = () => zoneLabel(zone(), zoneTime());
  const diagnostics = (value: WorkshopInfo) => (
    <dl>
      <dt>Id</dt>
      <dd>{value.id}</dd>
      {!EMBEDDED && (
        <Show when={service()}>
          {service => (
            <>
              <dt>URL</dt>
              <dd class="settings-path">{pathText(`http://127.0.0.1:${service().port}`)}</dd>
              <dt>Assets</dt>
              <dd class="settings-path">{pathText(service().assets)}</dd>
              <Show when={service().launch_agent.installed}>
                <dt>Launch agent</dt>
                <dd>Installed</dd>
              </Show>
            </>
          )}
        </Show>
      )}
    </dl>
  );
  const pathText = (value: string) =>
    value.split('/').map((part, index) => (
      <>
        {index > 0 && (
          <>
            /<wbr />
          </>
        )}
        {part}
      </>
    ));
  createEffect(() => {
    const key = current();
    queueMicrotask(() => {
      const chips = region.querySelector<HTMLElement>('.settings-index');
      const selected = chips?.querySelector<HTMLElement>(`[data-section="${key}"]`);
      if (!chips || !selected) return;
      if (selected.offsetLeft < chips.scrollLeft) chips.scrollLeft = selected.offsetLeft;
      else if (selected.offsetLeft + selected.offsetWidth > chips.scrollLeft + chips.clientWidth)
        chips.scrollLeft = selected.offsetLeft + selected.offsetWidth - chips.clientWidth;
    });
  });
  createEffect(() => {
    const section = props.section;
    // The sidebar switcher's Open or create… lands here ready to type a name.
    if (section)
      requestAnimationFrame(() => {
        // Back and Forward return to where the pane was left, not to the top of the section it opened at.
        if (!leftAt) reveal(section);
        if (section === 'notebooks')
          region.querySelector<HTMLInputElement>('.notebooks-path-input')?.focus({ preventScroll: true });
      });
  });
  onMount(() => {
    restoreScroll(leftAt);
    follow();
    void props.workshop
      .refreshSettings()
      .catch(reason => setError(reason instanceof Error ? reason.message : String(reason)));
    if (!EMBEDDED) void loadWorkshops(props.workshop.api).catch(report);
  });
  const change = async (key: 'time_zone' | 'vim' | 'confirm_view_delete', value: string) => {
    setError('');
    try {
      await props.workshop.setSetting(key, value);
    } catch {
      /* The document owns the save error and retains acknowledged values. */
    }
  };
  const settingHistory = async (redo: boolean) => {
    try {
      if (redo) await props.workshop.redoSetting();
      else await props.workshop.undoSetting();
    } catch {
      /* The document displays the revision conflict or save error. */
    }
  };
  return (
    <div
      ref={region}
      class="settings-pane"
      tabIndex={0}
      aria-label="Settings"
      onScroll={() => {
        if (!restoreWatch) props.onViewChange({ scroll: region.scrollTop });
        follow();
      }}
      onWheel={release}
      onTouchStart={release}
      onPointerDown={stopRestore}
      onKeyDown={event => {
        stopRestore();
        if (['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '].includes(event.key)) release();
        // Text fields keep their own undo; the pane's ⌘Z undoes settings everywhere else.
        if (
          (event.metaKey || event.ctrlKey) &&
          !event.altKey &&
          event.key.toLowerCase() === 'z' &&
          !(
            event.target instanceof HTMLElement &&
            event.target.closest('input:not([type="checkbox"]), textarea, [contenteditable="true"]')
          )
        ) {
          event.preventDefault();
          void settingHistory(event.shiftKey);
        }
      }}
    >
      <div class="settings-layout">
        <div ref={main} class="settings-main">
          <header class="settings-header" data-scrolled={scrolled() ? '' : undefined}>
            <div class="settings-heading">
              <h1>Settings</h1>
            </div>
            <Show when={!phone()}>
              <span class="settings-status" role="status">
                {props.workshop.settingsMessage()}
              </span>
              <Button
                icon="undo"
                label="Undo setting"
                shortcut="⌘Z"
                disabled={!props.workshop.canUndoSetting()}
                onClick={() => {
                  void settingHistory(false);
                }}
              />
              <Button
                icon="redo"
                label="Redo setting"
                shortcut="⌘⇧Z"
                disabled={!props.workshop.canRedoSetting()}
                onClick={() => {
                  void settingHistory(true);
                }}
              />
              <Button
                class="bordered settings-history"
                icon="clock"
                title={`Every change to this workshop, with Undo · ${besideHint}`}
                onClick={event => props.onOpen({ kind: 'history' }, opensBeside(event))}
              >
                History
              </Button>
              <nav class="settings-index" aria-label="Settings sections">
                <For each={sections()}>
                  {section => (
                    <button
                      type="button"
                      class="settings-index-item"
                      data-section={section.key}
                      aria-current={current() === section.key ? 'location' : undefined}
                      onClick={() => reveal(section.key)}
                    >
                      <span>{section.label}</span>
                      <Show when={section.count > 0}>
                        <span class="settings-count">{section.count}</span>
                      </Show>
                    </button>
                  )}
                </For>
              </nav>
            </Show>
          </header>
          <Show when={error()}>
            <p class="error" role="alert">
              {error()}
            </p>
          </Show>
          {/* Settings save at once, so on a phone only a failed save speaks, as a notice under the title. */}
          <Show when={phone() && props.workshop.settingsError()}>
            {reason => (
              <p class="error" role="alert">
                Couldn’t save · {reason()}
              </p>
            )}
          </Show>
          <section id={sectionId('preferences')} aria-labelledby={`${sectionId('preferences')}-heading`}>
            <Group heading={heading(1, 'preferences', 'Preferences')}>
              <div class="settings-row">
                <div class="settings-label">
                  <span class="settings-name">
                    Theme<span class="settings-scope">This device</span>
                  </span>
                  <p>Follows the system unless you choose light or dark.</p>
                </div>
                <Choice label="Theme" value={themePreference()} options={themes} onChange={setThemePreference} />
              </div>
              <div class="settings-row settings-vim">
                <div class="settings-label">
                  <span class="settings-name">
                    <label for={`settings-vim-${props.pane}`}>Vim keys</label>
                    <span class="settings-scope">Workshop</span>
                  </span>
                  <p>Normal, insert and visual modes inside a note; j and k move between notes.</p>
                </div>
                <SettingSwitch
                  id={`settings-vim-${props.pane}`}
                  checked={props.workshop.vim()}
                  busy={props.workshop.settingsBusy()}
                  onChange={on => change('vim', String(on))}
                />
              </div>
              <div class="settings-row">
                <div class="settings-label">
                  <span class="settings-name">
                    <label for={`settings-confirm_view_delete-${props.pane}`}>Ask before deleting views</label>
                    <span class="settings-scope">Workshop</span>
                  </span>
                  <p>Library, task and table views.</p>
                </div>
                <SettingSwitch
                  id={`settings-confirm_view_delete-${props.pane}`}
                  checked={props.workshop.confirmViewDelete()}
                  busy={props.workshop.settingsBusy()}
                  onChange={on => change('confirm_view_delete', String(on))}
                />
              </div>
              <div class="settings-row">
                <div class="settings-label">
                  <span class="settings-name">
                    Journal day<span class="settings-scope">Workshop</span>
                  </span>
                  <p>Decides which day Today opens and when scheduled times fall.</p>
                </div>
                <Button
                  class="bordered settings-select"
                  aria-label="Time zone"
                  aria-haspopup="listbox"
                  aria-expanded={zoneAnchor() !== null}
                  aria-disabled={props.workshop.settingsBusy()}
                  title={zone()}
                  onClick={event => {
                    if (props.workshop.settingsBusy()) return;
                    setZoneTime(Date.now());
                    setZoneAnchor(event.currentTarget);
                  }}
                >
                  <span class="settings-select-text">
                    <Show when={zone() === deviceZone}>
                      <span>Device</span>
                    </Show>
                    <Show when={phone()} fallback={<span class="settings-mono">{zoneText()}</span>}>
                      <span class="settings-zone-rest">
                        {zoneText().split(' · ')[0]} · <span class="settings-mono">{zoneText().split(' · ')[1]}</span>
                      </span>
                    </Show>
                  </span>
                  <Icon name="down" />
                </Button>
              </div>
            </Group>
            <Show when={zoneAnchor()}>
              {anchor => (
                <Picker<ZoneChoice>
                  anchor={anchor()}
                  placement="below"
                  class="settings-zone-picker"
                  width={360}
                  label="Choose time zone"
                  autofocus={!phone()}
                  rowHeight={52}
                  onDismiss={() => {
                    setZoneAnchor(null);
                    setZoneQuery('');
                  }}
                  query={zoneQuery()}
                  onQuery={setZoneQuery}
                  placeholder="Search time zones"
                  items={zoneRows()}
                  key={value => value.id}
                  isCurrent={value => value.id === zone()}
                  empty="No matching time zone."
                  onPick={value => {
                    setZoneAnchor(null);
                    setZoneQuery('');
                    void change('time_zone', value.id);
                  }}
                  row={value => (
                    <>
                      <Show when={value.id === zone()} fallback={<span class="icon" />}>
                        <Icon name="check" />
                      </Show>
                      <span class="settings-zone-text">
                        <span>{zoneLabel(value.id, zoneTime())}</span>
                        <span class="settings-zone-id">
                          {value.id}
                          {value.device ? ' · Device' : ''}
                        </span>
                      </span>
                    </>
                  )}
                />
              )}
            </Show>
          </section>
          <TodaySettings
            id={sectionId('today')}
            heading={heading(number('today'), 'today', 'Today')}
            pane={props.pane}
            workshop={props.workshop}
          />
          {DEMO && !MOBILE && (
            <BrowserBackups
              id={sectionId('backups')}
              heading={heading(number('backups'), 'backups', 'Backups')}
              when={when}
              onError={setError}
            />
          )}
          {!EMBEDDED && (
            <section
              id={sectionId('notebooks')}
              aria-labelledby={`${sectionId('notebooks')}-heading`}
              aria-busy={workshopOpening() !== null}
            >
              <Group
                heading={heading(number('notebooks'), 'notebooks', 'Workshops')}
                note={
                  workshopsHome() ? (
                    <>
                      Workshops made by name live in{' '}
                      <span class="settings-mono settings-path">{pathText(workshopsHome()!)}</span>. Opening one reloads
                      this window.
                    </>
                  ) : undefined
                }
              >
                <For each={knownWorkshops()?.notebooks}>
                  {entry => (
                    <div class="settings-row notebooks-entry" data-current={entry.current ? '' : undefined}>
                      <div class="settings-label">
                        <span class="settings-name">
                          {workshopLabel(entry)}
                          <Show when={entry.current}>
                            <span class="settings-scope">Open</span>
                          </Show>
                        </span>
                        <Show when={!entry.available ? entry.display_path : workshopPlace(entry)}>
                          {place => (
                            <p class="settings-mono notebooks-path settings-path" title={entry.path}>
                              {pathText(place())}
                            </p>
                          )}
                        </Show>
                        <Show when={!entry.available && entry.default}>
                          <p>Move the folder back or open it from its new location below.</p>
                        </Show>
                      </div>
                      <Show when={!entry.current} fallback={<span />}>
                        <span class="notebooks-actions">
                          <Show when={!entry.default}>
                            <Button
                              class="notebooks-forget"
                              disabled={forgetting() !== null}
                              title={
                                forgetting() !== null
                                  ? 'Wait for the workshop list to finish updating.'
                                  : 'Remove from this list; the workshop folder is not deleted.'
                              }
                              onClick={() => {
                                void forget(entry.path);
                              }}
                            >
                              Forget
                            </Button>
                          </Show>
                          <Show when={entry.available} fallback={<span class="settings-aside">Folder missing</span>}>
                            <Button
                              class="bordered"
                              disabled={workshopOpening() !== null}
                              onClick={() => switchTo(entry.path, false, workshopLabel(entry))}
                            >
                              Open
                            </Button>
                          </Show>
                        </span>
                      </Show>
                    </div>
                  )}
                </For>
                <form
                  class="settings-row notebooks-add"
                  onSubmit={event => {
                    event.preventDefault();
                    openTyped(false);
                  }}
                >
                  <div class="settings-label">
                    <span class="settings-name">
                      <label for={`settings-notebook-path-${props.pane}`}>Open or create</label>
                    </span>
                    <p>
                      A name, such as reading, or a folder anywhere, such as{' '}
                      <span class="settings-path">{pathText('~/Documents/reading')}</span>. Open uses a workshop that is
                      there; New starts an empty one.
                    </p>
                    <input
                      ref={pathInput}
                      id={`settings-notebook-path-${props.pane}`}
                      class="input notebooks-path-input"
                      aria-invalid={openError() ? true : undefined}
                      aria-describedby={openError() ? `settings-notebook-error-${props.pane}` : undefined}
                      type="text"
                      autocapitalize="off"
                      autocomplete="off"
                      spellcheck={false}
                      placeholder="reading"
                      value={workshopPath()}
                      disabled={workshopOpening() !== null}
                      onInput={event => {
                        setWorkshopPath(event.currentTarget.value);
                        setOpenError('');
                      }}
                    />
                    <Show when={openError()}>
                      <p class="error notebooks-error" id={`settings-notebook-error-${props.pane}`} role="alert">
                        {openError()}
                      </p>
                    </Show>
                  </div>
                  <span class="notebooks-actions">
                    <Button
                      type="submit"
                      class="bordered"
                      disabled={!workshopPath().trim() || workshopOpening() !== null}
                    >
                      Open
                    </Button>
                    <Button
                      class="bordered"
                      disabled={!workshopPath().trim() || workshopOpening() !== null}
                      onClick={() => openTyped(true)}
                    >
                      New
                    </Button>
                  </span>
                </form>
              </Group>
            </section>
          )}
          {!EMBEDDED && (
            <section
              id={sectionId('backups')}
              aria-labelledby={`${sectionId('backups')}-heading`}
              aria-busy={backupBusy()}
            >
              <Group
                heading={heading(number('backups'), 'backups', 'Backups')}
                note="This workshop is backed up once a day and before each update, unless nothing has changed. One a day is kept for a week and one a week for a month, with the copies taken before an update or restore kept for a week."
              >
                <div class="settings-row">
                  <div class="settings-label">
                    <span class="settings-name">Database and files</span>
                    <Show when={backups()}>
                      {value => (
                        <>
                          <p role="status">
                            <Show when={!restoringBackup()} fallback="Restoring…">
                              <Show when={value().backups[0]} fallback="No backups yet.">
                                {backup => (
                                  <>
                                    Last backup{' '}
                                    <time class="settings-mono" dateTime={new Date(backup().created_at).toISOString()}>
                                      {when(backup().created_at)}
                                    </time>
                                    {unchanged() ? '; nothing has changed since' : ''}
                                  </>
                                )}
                              </Show>
                            </Show>
                          </p>
                          <p class="settings-mono">
                            {value().backups.length} {value().backups.length === 1 ? 'backup' : 'backups'} ·{' '}
                            {size(value().store_size)}
                          </p>
                          <Show
                            when={value().automatic_failure}
                            fallback={
                              <Show when={backupStale(value().backups[0]?.created_at, latestChange(), Date.now())}>
                                <p class="settings-warning" role="alert">
                                  The workshop has changed, but the newest backup is more than two days old.
                                </p>
                              </Show>
                            }
                          >
                            {failure => (
                              <p class="settings-warning" role="alert">
                                The automatic backup failed at{' '}
                                <time class="settings-mono" dateTime={new Date(failure().at).toISOString()}>
                                  {when(failure().at)}
                                </time>
                                : {failure().message}
                              </p>
                            )}
                          </Show>
                        </>
                      )}
                    </Show>
                  </div>
                  <Button
                    class="bordered"
                    disabled={backupBusy()}
                    onClick={() => {
                      setConfirmBackup(null);
                      void backUp();
                    }}
                  >
                    {backingUp() ? 'Backing up…' : 'Back up now'}
                  </Button>
                </div>
                <Show when={(backups()?.backups.length ?? 0) > 0}>
                  <details class="settings-more">
                    <summary>
                      <Icon name="right" />
                      Stored backups
                    </summary>
                    <ul>
                      <For each={backups()!.backups}>
                        {(backup, index) => (
                          <li class="settings-backup-row">
                            <div>
                              <span>
                                {backupLabel(backup, when)} · {size(backup.size)}
                                {index() === 0 ? ' · newest' : ''}
                              </span>
                              <Show when={confirmBackup() === `restore:${backup.path}`}>
                                <p class="settings-empty">
                                  Replace the workshop with this backup? A backup of the current workshop is taken
                                  first. Paired phones keep changes made since then until they sync again.
                                </p>
                              </Show>
                            </div>
                            <span class="settings-backup-actions">
                              <Show
                                when={confirmBackup() === backup.path || confirmBackup() === `restore:${backup.path}`}
                                fallback={
                                  <>
                                    <Button
                                      data-confirm="restore"
                                      disabled={backupBusy()}
                                      onClick={() => setConfirmBackup(`restore:${backup.path}`)}
                                    >
                                      Restore
                                    </Button>
                                    <Show when={index() > 0}>
                                      <Button
                                        class="danger"
                                        data-confirm="delete"
                                        disabled={backupBusy()}
                                        onClick={() => setConfirmBackup(backup.path)}
                                      >
                                        Delete
                                      </Button>
                                    </Show>
                                  </>
                                }
                              >
                                <Show when={confirmBackup() === backup.path}>
                                  <span class="settings-backup-question">Delete?</span>
                                </Show>
                                <Button
                                  ref={focusCancel}
                                  disabled={backupBusy()}
                                  onClick={event => cancelBackup(event.currentTarget)}
                                  onKeyDown={cancelBackupOnEscape}
                                >
                                  Cancel
                                </Button>
                                <Button
                                  class="bordered danger"
                                  disabled={backupBusy()}
                                  onKeyDown={cancelBackupOnEscape}
                                  onClick={() => {
                                    void (confirmBackup() === backup.path
                                      ? removeBackups(() => props.workshop.api.deleteBackup(backup.name))
                                      : restoreBackup(backup.name));
                                  }}
                                >
                                  Confirm
                                </Button>
                              </Show>
                            </span>
                          </li>
                        )}
                      </For>
                    </ul>
                  </details>
                </Show>
                {/* Backups of workshops other than this one, including ones no longer on the list, until deleted here. */}
                <Show when={backups()?.others.length}>
                  <details class="settings-more">
                    <summary>
                      <Icon name="right" />
                      Other workshops · {size(otherBytes())}
                    </summary>
                    <ul>
                      <For each={backups()!.others}>
                        {other => (
                          <li class="settings-backup-row">
                            <span title={other.path}>
                              {other.name ? workshopName(other.name) : `${other.workshop_id.slice(0, 10)}…`} ·{' '}
                              {other.count} {other.count === 1 ? 'backup' : 'backups'}
                              {other.newest_at === null ? '' : ` · newest ${when(other.newest_at)}`} ·{' '}
                              {size(other.size)}
                            </span>
                            <span class="settings-backup-actions">
                              <Show
                                when={confirmBackup() === other.path}
                                fallback={
                                  <Button
                                    class="danger"
                                    data-confirm="delete"
                                    disabled={backupBusy()}
                                    onClick={() => setConfirmBackup(other.path)}
                                  >
                                    Delete
                                  </Button>
                                }
                              >
                                <span class="settings-backup-question">Delete all?</span>
                                <Button
                                  ref={focusCancel}
                                  disabled={backupBusy()}
                                  onClick={event => cancelBackup(event.currentTarget)}
                                  onKeyDown={cancelBackupOnEscape}
                                >
                                  Cancel
                                </Button>
                                <Button
                                  class="bordered danger"
                                  disabled={backupBusy()}
                                  onKeyDown={cancelBackupOnEscape}
                                  onClick={() => {
                                    void removeBackups(() => props.workshop.api.deleteOtherBackups(other.workshop_id));
                                  }}
                                >
                                  Confirm
                                </Button>
                              </Show>
                            </span>
                          </li>
                        )}
                      </For>
                    </ul>
                  </details>
                </Show>
              </Group>
            </section>
          )}
          {devices && (
            <section id={sectionId('devices')} aria-labelledby={`${sectionId('devices')}-heading`}>
              <Show
                when={MOBILE || sync.state()?.role === 'replica'}
                fallback={
                  <HubDevices
                    heading={heading(number('devices'), 'devices', 'Devices')}
                    when={when}
                    onError={setError}
                    onCount={setDeviceCount}
                    workshop={props.workshop}
                    deviceId={props.deviceId}
                    onOpenPage={pageId => props.onOpen({ kind: 'page', pageId }, false)}
                  />
                }
              >
                <PhoneDevices
                  heading={heading(number('devices'), 'devices', 'Devices')}
                  when={when}
                  onError={setError}
                  workshop={props.workshop}
                  deviceId={props.deviceId}
                  onOpenPage={pageId => props.onOpen({ kind: 'page', pageId }, false)}
                />
              </Show>
            </section>
          )}
          {!DEMO && (
            <AgentSettings
              id={sectionId('agent')}
              heading={heading(number('agent'), 'agent', 'Models')}
              api={props.workshop.api}
            />
          )}
          <section id={sectionId('about')} aria-labelledby={`${sectionId('about')}-heading`}>
            <Group heading={heading(number('about'), 'about', 'About')}>
              <Show
                when={phone() && info()}
                fallback={
                  <>
                    <Show when={info()}>
                      {value => (
                        <dl>
                          <dt>Workshop</dt>
                          <dd class="settings-path">{pathText(value().path)}</dd>
                          <dt>Created</dt>
                          <dd>{isoDate(value().created_at, zone())}</dd>
                          {!EMBEDDED && (
                            <Show when={service()}>
                              {service => (
                                <>
                                  <dt>Version</dt>
                                  <dd>
                                    {service().version}
                                    <Show when={service().build}>{build => <> · {build()}</>}</Show>
                                  </dd>
                                  {/* A missing launch agent needs the person; an installed one is a diagnostic. */}
                                  <Show when={!service().launch_agent.installed}>
                                    <dt>Launch agent</dt>
                                    <dd>
                                      Not installed<span class="settings-hint">Opening Tessera.app installs it.</span>
                                    </dd>
                                  </Show>
                                </>
                              )}
                            </Show>
                          )}
                        </dl>
                      )}
                    </Show>
                    <Show when={info()}>
                      {value => (
                        <details class="settings-more">
                          <summary>
                            <Icon name="right" />
                            Diagnostics
                          </summary>
                          {diagnostics(value())}
                        </details>
                      )}
                    </Show>
                  </>
                }
              >
                {value => (
                  <PhoneAbout info={value()} service={service()} bytes={workshopSize()} zone={zone()}>
                    {diagnostics(value())}
                  </PhoneAbout>
                )}
              </Show>
            </Group>
          </section>
        </div>
      </div>
    </div>
  );
}
