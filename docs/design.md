# Tessera v2 Design

Tessera v2 is a Tern-native personal knowledge, task, clocking, and spaced-repetition system built around `memory-wiki`'s [Open Knowledge Format (OKF)](https://github.com/open-knowledge-format/open-knowledge-format/blob/main/SPEC.md) v0.3 Markdown core.

It replaces Tessera v1's manual block-outliner and standalone web/Tauri apps with a single lean Rust binary (`src/`), an auto-started local Unix-socket daemon, interactive **TSP (`tern-sdk`)** surfaces that also work on Tern mobile over Tailscale, and a thin **Tern Luau plugin** (`tern/`).

---

## 1. Position, Paradigm, and Boundaries

### Why v2 Exists
Primary PKM interaction has shifted from manual outline entry in a standalone app to **LLMs doing most of the drafting and synthesis** while daily work happens in **Tern**. Knowledge splits into two complementary jobs:

1. **External memory (for you and agents):** OKF Markdown entries (`Concept`, `Entity`, `Project`, `Investigation`, `Source`, and `now.md`) maintained by live agents and overnight dreaming, with human verification.
2. **Internalized memory and commitments (for you):** **FSRS-6 Cards** (what you actually want in your own head — languages, classics, concepts, systems) and **Tasks + Clocked Work** (what you commit to doing), where agents can propose items while you triage, grade, and execute them in Tern.

### Explicitly Out of Scope (Cut from v1)
- Block outliner, CodeMirror/Solid web client, TanStack virtualization, supertag-style field beds, and daily journals.
- Standalone macOS, Android, and iOS Tauri apps, the WASM/OPFS browser build, and custom hub/replica SQLite sync.
- Embedded EPUB/web ingestion engine and formal perspectives comparison matrices. (Tern's native formatted Markdown editor, native EPUB/PDF previews, and `Send selection to agent` replace them.)
- Hourly drag-and-drop week calendar grids, checkbox-free appointments, outline-syntax card operators (`>>`, `<<`, `<>`, `>>>`, `>>1.`, `;;`), tag card recipes, and image occlusion.

### Staged Takeover of `memory-wiki`
Tessera v2 points directly at `~/.local/share/memory-wiki` (`$MEMORY_WIKI_HOME`):

- **Phase 1 (Immediate daily use):** Tessera v2 runs alongside the active Node `memory-wiki` fleet setup (`agy`/`claude`/`omp`/`xi` hooks, Forgejo `wiki sync`, and `sigil` dreaming). It reads all existing OKF entries, adds `sources/`, `tasks/`, `cards/`, `.tessera/events/`, FSRS-6 review, Agenda, Clocking, and the unified Tern TSP hub. When you verify or deprecate an OKF wiki draft from Tessera's Triage tab during Phase 1, Tessera delegates that single action to the existing `wiki` CLI (with `MEMORY_WIKI_HUMAN_CONFIRMED=1`, matching `memory-wiki`'s Tern plugin) so `index.md` and `log.md` have one writer until Phase 2.
- **Phase 2 (Full unification):** Tessera v2 absorbs OKF `capture`/`deprecate`/`lint`/`verify`, harness hooks (`agy`, `claude`, `omp`, `xi`), Forgejo Git sync, cross-platform private-area handling, and an upgraded 3-pillar overnight `dream` (proposing draft wiki entries, follow-up tasks, and flashcards), retiring Node `memory-wiki`.

---

## 2. Core Invariants

### 1. Disjoint Hybrid Truth Model (One Owner per Concern)
Every piece of data has one canonical owner and one sync path (Git):

| Layer | Location (inside wiki repo or area) | Owner & Semantics |
| --- | --- | --- |
| **Knowledge prose** | `concepts/`, `entities/`, `projects/`, `investigations/`, `sources/`, `now.md` | Pure OKF v0.3 Markdown. Agents and humans can rewrite prose freely without touching task or card identity. |
| **Structured Tasks & Cards** | `tasks/*.yaml`, `cards/*.yaml` | Authored definitions with explicit stable ULIDs and links to OKF entry IDs (`projects/clio`, `sources/histories`). Non-`.md` files are OKF assets (§3.2), so Node `memory-wiki`'s `wiki lint` and `index.md` ignore them cleanly in Phase 1 while Git syncs them normally. |
| **Operational history** | `.tessera/events/<host>.jsonl` | Append-only per-host event logs for FSRS grades/resets/undos, task completions/undos, and clocked work sessions. Dot-directories are outside OKF (§3.2 rule 4) and per-host files eliminate multi-host Git merge conflicts. |
| **Local query cache** | `$XDG_CACHE_HOME/tessera/index.db` | Rebuildable SQLite WAL database (never committed). Materializes FTS5 search, backlinks, effective FSRS schedules, task/project joins, retention stats, and 14-day forecasts. Deleting it loses nothing. |

### 2. Identity Outlives Wording
- **Cards** key FSRS scheduling and review history on `(card_id, unit_key)` where `unit_key` is `fwd`, `rev`, or `c1`..`cN`. Editing a card's wording or moving it to another `cards/*.yaml` file preserves its full review history and schedule.
- **Tasks** key completion occurrences and clocked work sessions on `task_id`. Renaming, rescheduling, or moving a task between `tasks/*.yaml` files keeps its history intact.
- Current FSRS memory state is always deterministically derivable by replaying effective (non-undone) review events in `(at_ms, host, event_id)` order.

### 3. Intent-Based Two-Tier Trust Gate
- **Active immediately (with attribution + undo):** Human quick-capture (Tern palette/hub/CLI) and explicitly requested live agent writes (`tessera task add`, `tessera card add`).
- **Draft / proposed (held out of active queues):** Ambient agent suggestions and overnight `dream` proposals pass `--proposed` (`proposal: draft`). They stay out of Today's Agenda and FSRS Due queues until accepted, edited, or dismissed in Tern's **Triage** tab alongside `memory-wiki` entry drafts and due revisits.

### 4. Area-Ready Isolation and Taint Boundaries
- Every area (`default`, `personal`, `work`) uses the exact same internal directory layout (`concepts/`, `sources/`, `tasks/`, `cards/`, `.tessera/events/<host>.jsonl`) and gets its own isolated SQLite cache file (`index-<area>.db`).
- Tessera v2 honors `MEMORY_WIKI_DEFAULT_ONLY=1` and hosted-agent environment checks (`ANTIGRAVITY_AGENT`, hosted `CLAUDECODE`), refusing private areas, verify/accept shortcuts, and cross-boundary links from `default` into any private area.
- Phase 1 Tern surfaces and Carly tools serve the `default` area only (matching `memory-wiki`'s rule that agents can inspect Tern surfaces). Cross-platform Linux private mounts (`gocryptfs`/age) and gated private views follow in Phase 2.

### 5. Write Serialization and Git Hygiene (Phase 1 Coexistence)
- Before committing to a wiki repo, Tessera v2 acquires `memory-wiki`'s exact `.wiki-write.lock` directory lock (`<area>/.wiki-write.lock/pid`, stale-PID recovery) so concurrent `wiki capture`, `wiki sync`, `wiki dream`, and `tessera` writes never collide on `.git/index.lock`.
- Authored changes (`tasks/`, `cards/`, `sources/`) commit atomically as unsigned local commits (matching `memory-wiki`'s convention so unattended commits never spoof human signatures), rolling back file writes if a Git hook rejects the commit.
- Routine operational events (card grades, task checkoffs, clock ticks) append immediately to `.tessera/events/<host>.jsonl` and SQLite in <1 ms, and **batch-commit** to Git on review session end, clock stop, or a 5-second idle debounce — never touching `log.md` or `index.md` — so `wiki sync` is never blocked by a perpetually dirty tree.

---

## 3. On-Disk Formats

### 3.1 OKF Knowledge Entries & `Source` Type
Existing OKF entries (`concepts/`, `entities/`, `projects/`, `investigations/`, `now.md`) keep their exact `memory-wiki` format unchanged. Two additive conventions extend them cleanly:

1. **Light `Investigation` lifecycle (optional frontmatter key):**
   `x-tessera-state: active | recurrent | parked | answered` (defaults to `active` when absent; OKF §4.1 allows `x-*` extension keys without lint warnings).
2. **`Source` OKF type (`sources/<slug>.md`):**
   Valid OKF v0.3 concept immediately indexed by existing `memory-wiki`:

```yaml
---
type: Source
title: Histories
description: Polybius's account of the rise of Rome and the anacyclosis cycle (Shuckburgh translation).
tags: [classics, history, greek]
x-memory-wiki-aliases: [Polybius Histories]
status: stable
x-tessera-kind: book        # book | paper | article | glossa | video
x-tessera-authors: [Polybius]
x-tessera-year: "-146"
x-tessera-citation-key: polybius-histories
x-tessera-file: ~/Books/polybius-histories.epub   # optional local EPUB/PDF opened in Tern
sources:
  - resource: https://reader.solforged.io/greek/polybius/
stale_after: 2027-06-01
---
## Key passages & notes
...
```

### 3.2 Tasks (`tasks/*.yaml`)
Grouped by bucket (`tasks/inbox.yaml`, `tasks/<project-slug>.yaml`, etc.) to keep diffs small and files browsable. File placement is organizational only; canonical linkage is the `project` ID.

```yaml
schema: 1
tasks:
  - id: 01JM8K9X2A4B5C6D7E8F9G0H1J
    title: Port natural date parser to Rust
    status: todo                # todo | doing | waiting | done | canceled
    proposal: active            # active (default if omitted) | draft | dismissed
    scheduled: 2026-12-14       # civil YYYY-MM-DD
    scheduled_time: "09:30"     # optional local HH:MM
    deadline: 2026-12-18        # civil YYYY-MM-DD
    deadline_time: null
    warning_days: 2             # optional; requires deadline
    repeat:                     # optional; requires scheduled or deadline
      every: 1
      unit: week                # day | week | month | year
      mode: catch_up            # fixed | catch_up | after_completion
    priority: high              # high | medium | low
    project: projects/tessera   # optional OKF entry ID
    refs:                       # optional related OKF IDs or URLs
      - investigations/local-qwen4-on-amarna
    tags: [rust, tern]
    notes: "Match web/src/tasks/date-input.test.ts vectors."
    completed_on: null          # civil YYYY-MM-DD; set iff status == done
    created_by: human:admin
    created_at: 2026-12-12T23:50:00Z
```

**Task invariants (carried over from v1 `task_store.rs` and `work_store.rs`):**
- `scheduled_time` requires `scheduled`; `deadline_time` and `warning_days` require `deadline`; `repeat` requires at least one planning date.
- `completed_on` is required when `status == done` and forbidden otherwise.
- Completing a repeating task records a `task_complete` occurrence snapshot and advances its planning window via `calendar::advance_window` (preserving the exact signed day separation between `scheduled` and `deadline`), returning `status` to `todo`.
- At most **one** unreversed clocked work session may run across the area at a time. Completing, canceling, or deleting the running task requires stopping the clock first (or using atomic `done --stop-clock`).

### 3.3 Cards (`cards/*.yaml`)
Grouped by deck/topic (`cards/greek-plato.yaml`, `cards/systems.yaml`, `cards/inbox.yaml`). Deck membership comes from the file stem (default deck), `tags`, or query predicates.

```yaml
schema: 1
deck: Greek — Plato
tags: [greek, plato]            # inherited by every card in this file
cards:
  - id: 01JM8M1P7Q8R9S0T1V2W3X4Y5Z
    kind: basic                 # basic | cloze
    front: "ἀρετή, -ῆς, ἡ"
    back: "excellence, virtue"
    bidirectional: true         # derives stable units: fwd and rev
    hint: "1st declension feminine"
    notes: "In Plato's Meno & Euthyphro, often functional excellence rather than Victorian 'morality'."
    source: sources/plato-meno  # optional OKF entry ID or URL
    locator: "71e"              # optional passage/Stephanus/chapter locator
    tags: [vocab]
    proposal: active            # active (default) | draft | dismissed
    suspended: false
    created_by: omp/claude-opus-5-5
    created_at: 2026-12-12T23:55:00Z

  - id: 01JM8M2A1B2C3D4E5F6G7H8J9K
    kind: cloze
    text: "In FSRS-6 at 90% retention, the scheduled interval simplifies directly to {{c1::stability::S}}."
    notes: "Rounded ties-to-even, clamped to [1, 36500] days."
    source: projects/tessera
    tags: [fsrs]
    created_by: human:admin
    created_at: 2026-12-12T23:56:00Z
```

**Unit derivation:**
- `kind: basic` produces `unit_key = "fwd"`, plus `unit_key = "rev"` when `bidirectional: true`.
- `kind: cloze` parses `{{cN::answer}}` and `{{cN::answer::hint}}` (respecting code spans) and produces one unit per distinct positive integer `cN`.
- `suspended: true` or `proposal != active` excludes derived units from Review Due/New queues without erasing review history.

### 3.4 Per-Host Operational Event Logs (`.tessera/events/<host>.jsonl`)
One JSON object per line, strictly append-only. `<host>` matches `memory-wiki`'s normalized host slug (`amarna`, `hyperion`, `aster`, `sigil`). Every event carries `id` (ULID), `at_ms` (Unix epoch ms), `host`, `actor`, and tagged `kind`:

```json
{"id":"01JM8M...","at_ms":1797148800000,"host":"amarna","actor":"human:admin","kind":"review_grade","card_id":"01JM8L...","unit_key":"fwd","grade":"good","shown_hash":"a1b2c3d4","scheduler":"fsrs-6"}
{"id":"01JM8N...","at_ms":1797148805000,"host":"amarna","actor":"human:admin","kind":"review_undo","target_event_id":"01JM8M..."}
{"id":"01JM8P...","at_ms":1797149000000,"host":"amarna","actor":"human:admin","kind":"review_reset","card_id":"01JM8L...","unit_key":"fwd"}
{"id":"01JM8Q...","at_ms":1797149100000,"host":"amarna","actor":"human:admin","kind":"task_complete","task_id":"01JM8K...","completed_on":"2026-12-12","prev_scheduled":"2026-12-12","prev_deadline":"2026-12-14","next_scheduled":"2026-12-19","next_deadline":"2026-12-21"}
{"id":"01JM8R...","at_ms":1797149110000,"host":"amarna","actor":"human:admin","kind":"task_complete_undo","target_event_id":"01JM8Q..."}
{"id":"01JM8S...","at_ms":1797149200000,"host":"amarna","actor":"human:admin","kind":"work_start","session_id":"01JM8S...","task_id":"01JM8K...","note":"Porting date parser"}
{"id":"01JM8T...","at_ms":1797151000000,"host":"amarna","actor":"human:admin","kind":"work_stop","session_id":"01JM8S...","note":"Porting date parser + tests"}
{"id":"01JM8U...","at_ms":1797151050000,"host":"amarna","actor":"human:admin","kind":"work_reverse","session_id":"01JM8S..."}
```

**Deterministic replay rules:**
- SQLite ingests all `.tessera/events/*.jsonl` files in `(at_ms, host, id)` order.
- `review_undo` removes its target `review_grade` or `review_reset` from the effective review stream; FSRS state for `(card_id, unit_key)` replays cleanly from `scheduler::new_card(created_at_ms)` across effective events.
- `shown_hash` (short SHA-256 of front+back at review time) lets the Review card sheet detect when a card was reworded since its last review and offer `Keep progress` or `Reset` (emitting `review_reset`).
- If two hosts somehow both emit an open `work_start` while offline before syncing, replay treats the newest `work_start` as the active clock and flags the earlier unclosed session for one-click reconciliation rather than failing to index.

---

## 4. v1 Core Extraction Audit

Before archiving Tessera v1, we extract only self-contained, battle-tested domain logic — leaving behind v1's block-outliner schema, 55 SQLite migrations, Solid/Tauri/WASM stacks, and sync engine:

| v1 Source | Disposition | Target in v2 | Notes |
| --- | --- | --- | --- |
| `crates/tessera-core/src/scheduler.rs` (275 lines, `archive/v1-outliner`) | **Copy verbatim** | `src/fsrs.rs` | Zero SQLite coupling; pinned py-fsrs FSRS-6 weights + 5 official test vectors. Drop `ts_rs::TS`. |
| `crates/tessera-core/src/calendar.rs` (584 lines, `archive/v1-outliner`) | **Copy verbatim** | `src/calendar.rs` | Depends only on `jiff` + `serde`. Full leap-year, boundary, and `fixed`/`catch_up`/`after_completion` test suite. Drop `ts_rs::TS` and v1 `storage` wrapper. |
| `web/src/model/tasks.ts` (`parseTaskDate`) + `date-input.test.ts` (`archive/v1-outliner`) | **Port to Rust** | `src/date_parse.rs` | Parses `today`, `tomorrow`, `yesterday`, weekdays, `next mon`, `+2d`, `in 2 weeks`, `oct 12`, `12 oct 2027`, `9am`/`3:30pm`/`09:30`, and leading `by`/`due` deadlines. |
| `crates/tessera-core/src/card_text.rs` (`archive/v1-outliner`) | **Extract cloze subset** | `src/cloze.rs` | Keep `{{cN::answer::hint}}` + protected inline/fenced code spans (~150 lines). Cut all outline operators (`>>`, `<<`, `<>`, `>>>`, `>>1.`, `;;`). |
| `review_store.rs`, `task_store.rs`, `work_store.rs` (`archive/v1-outliner`) | **Port invariants only** | `src/index.rs`, `src/ops.rs` | Carry over effective-event FSRS replay, 14-day forecast, 30-day retention & streak math, task validation rules, and single-running-clock guard — implemented cleanly on the new flat SQLite cache. |

---

## 5. Daemon, CLI, and Agent Contract

### 5.1 Auto-Started Daemon & Event Stream (Clio Pattern)
- `tessera daemon` listens on `$XDG_RUNTIME_DIR/tessera.sock` (Linux) or `~/.local/state/tessera/tessera.sock` (macOS) using newline-delimited JSON-RPC. Any mutating or streaming command auto-starts the daemon if absent.
- The daemon owns:
  1. Single-writer coordination and incremental file watching (`notify`) over the wiki root (reindexing changed `.md`, `.yaml`, and `.jsonl` files into SQLite automatically when you or an agent edits files directly).
  2. Live clocked work-session state (emitting `clock_state` snapshots with `started_at_ms` anchor so Tern's widget extrapolates elapsed time cleanly without polling).
  3. Debounced Git commits (5 s after event-log writes; immediate on session finish/clock stop/authored writes), honoring `.wiki-write.lock`.
  4. `tessera events --jsonl` NDJSON stream broadcasting `{ event: "snapshot", clock, counts: { today_open, overdue, cards_due, triage_total }, updated_at_ms }` plus `data_changed` notifications for open TSP panes.
- **Fast read-only fallback:** Latency-sensitive read commands (`tessera wiki lookup`, `tessera status`, and Phase 2 harness hooks) can open `$XDG_CACHE_HOME/tessera/index.db` directly in read-only WAL mode (<10 ms) if the daemon is cold.

### 5.2 CLI Grammar
Every command outputs clean plain text / ANSI outside Tern, structured TSP inside Tern where interactive, and supports `--json` for scripts and agents:

```text
# Interactive Tern TSP surfaces
tessera open [--tab agenda|review|wiki|triage]
tessera show <entry-id>                 # Beside-pane entry/project/source viewer (or plain summary)
tessera review [deck-or-query]          # Opens Review directly (or CLI review fallback)
tessera triage                          # Opens unified Triage queue

# Tasks & Clocking
tessera agenda [date|today|week] [--json]
tessera task ls [query] [--project ID] [--status S] [--proposed] [--json]
tessera task add "<text>" [--project ID] [--scheduled DATE] [--due DATE] [--repeat SPEC]
                          [--priority P] [--tag T]... [--proposed] [--by ACTOR]
tessera task set <id> [--status S] [--scheduled DATE] [--due DATE] [--priority P] [--project ID]
tessera task done <id> [--on DATE] [--stop-clock]
tessera task clock start <id> [--note TEXT]
tessera task clock stop [--note TEXT]
tessera task clock status [--json]

# Cards
tessera card ls [deck-or-query] [--due|--new|--proposed|--suspended] [--json]
tessera card add --front "..." --back "..." [--bidirectional] [--deck NAME] [--hint "..."]
                 [--notes "..."] [--source ID] [--locator "..."] [--tag T]... [--proposed] [--by ACTOR]
tessera card add --cloze "..." [--deck NAME] [--notes "..."] [--source ID] [--proposed] [--by ACTOR]
tessera card suspend <id> | resume <id> | reset <id> [--unit KEY]

# Knowledge & Sources (Phase 1 reads + Source creation; Phase 2 absorbs full `wiki` CLI)
tessera wiki lookup <name> [--json]
tessera wiki search <words> [--type T] [--tag T] [--json]
tessera wiki show <id> [--json]         # Includes linked open tasks, card counts, and backlinks
tessera source add --title "..." --kind book|paper|article|glossa [--author ...] [--file PATH] [--url URL]

# Triage, Undo & Ops
tessera triage ls [--json]
tessera triage accept <id> | dismiss <id> | revisit <id> <date>
tessera undo                            # Reverts last local Tessera action (task/card/grade/triage)
tessera reindex                         # Force full SQLite cache rebuild from Git files
tessera status [--json]
tessera events --jsonl
```

### 5.3 Three-Pillar Agent & Dreaming Contract
- **Live agents (`omp`, `xi`, `agy`, `claude`, Carly):**
  - Read and write tasks, cards, and sources via CLI `--json` (or Carly tools in Tern).
  - Prompt recall stays compact (`now.md` + exact title/alias recall — never dumping the task list into every turn). Calling `show <project-or-concept-id>` automatically returns its **linked open tasks** and **linked card count** alongside its Markdown body and backlinks.
  - Explicit user-requested writes (`"add a task to..."`, `"make cards from..."`) omit `--proposed` and become active immediately, attributed to `--by <harness>/<model>` and reversible via `tessera undo`.
  - Speculative or ambient suggestions pass `--proposed` (`proposal: draft`) and wait in Tern Triage.
- **Overnight dreaming (Phase 2 upgrade to `wiki dream`):**
  - Extends `sigil`'s existing transcript-harvesting pass so a single nightly run can emit three validated draft kinds into the default space:
    1. Draft OKF updates/entries (`concepts/`, `projects/`, `investigations/`, `sources/`, `now.md`).
    2. Draft follow-up tasks (`tasks/inbox.yaml` or `<project>.yaml` with `proposal: draft`) from unresolved session commitments.
    3. Draft flashcards (`cards/<topic>.yaml` with `proposal: draft`) from durable concepts, mistakes, or Glossa/reading passages engaged with during the day.
  - All overnight writes remain strictly `proposal: draft` / `status: draft`, never polluting active Today or FSRS Due until accepted in Tern Triage.

---

## 6. Tern Integration

### 6.1 Surface Conventions (`tern docs guides/design` & Clio Parity)
- `font = "sans"` across the hub; tabular figures for dates, counts, durations, and intervals; mono only for clocks/IDs.
- **Phone-first responsiveness:** Every master/detail view stacks cleanly below ~90 columns and exposes touch controls (buttons, row menus) for every action — zero keyboard-only paths.
- **Spare keys:** Keycaps appear only on primary actions (`Space` reveal, `1–4` grade, `x` complete, `w` clock toggle); one-line bottom legend ending in `? keys`, omitted at phone width.
- **Undo over confirm:** Completing tasks, grading cards, and accepting/dismissing triage items run immediately and offer a toast/button `Undo (z)`. Confirm strips apply only to destructive actions (deleting a task/card with history, resetting FSRS progress).

### 6.2 Persistent TSP Hub (`tessera open`)
One fullscreen `screen` surface pinned in a dedicated Tern tab (`Tessera`), switched via `tabs` (`Tab`/`⇧Tab` or tap):

1. **Agenda tab:**
   - Top stats strip: `Overdue`, `Today`, `Clocked today`, and active timer banner (with `Stop` / `Done`) when clocked in.
   - Sections: **Overdue** (with `Move all → Today/Tomorrow`), **Today** (untimed then timed, priority/project badges), **Upcoming (7 days)**, and foldable **Inbox / Unplanned** & **Done today**.
   - Filter bar (search text, project, status, tag) + master/detail card beside the table showing notes, linked project/refs, work-session log, and buttons (`Done x`, `Clock w`, `Today t`, `Tomorrow m`, `Edit file e`).
2. **Review tab:**
   - Landing: Deck ledger (All cards + per-deck/tag rows with `Due`, `New`, `Total`), 14-day bar forecast, compact stats line (30-day retention, 7-day count, streak), and gilt primary `Start review (Space)` button.
   - Live session: Clean reading sheet — source/deck header, prompt (`front` or gapped cloze), `Reveal (Space)` button, then answer with post-reveal `notes`/context, `Open source (o)` (opens wiki entry, local EPUB, or Glossa URL), and 4 grade buttons (`1 Again`, `2 Hard`, `3 Good`, `4 Easy`) showing exact FSRS-6 next intervals. `z` undoes the last grade; changed-wording detection shows before/after with `Keep progress` / `Reset`.
3. **Wiki tab:**
   - Type filter (`All | Concept | Entity | Project | Investigation | Source`) + search box over all OKF entries.
   - Master table beside a detail card showing description, trust tier/status, `stale_after`, **linked open tasks** (with inline `Done`/`Clock`), **linked cards** (with `Study these cards`), backlinks, `Edit in Tern (e)` (opens `.md` in Tern's native Markdown editor), and for `Source` entries `Open file / URL (o)` (opens local EPUB/PDF in Tern beside the pane).
4. **Triage tab:**
   - Unified review queue ordered by kind/recency:
     - **Wiki drafts** (`status: draft`) — diff/preview + `Verify` / `Deprecate` / `Edit`.
     - **Due revisits & stale** (`stale_after <= today`) — `Revisited (+30d / pick)` / `Keep` / `Open`.
     - **Proposed tasks** (`proposal: draft`) — `Accept` (with quick schedule) / `Dismiss`.
     - **Proposed cards** (`proposal: draft`) — front/back preview + `Accept into deck` / `Edit` / `Dismiss`.
   - Every action advances smoothly to the next item with instant `Undo (z)`.

### 6.3 Beside-Pane Entry View (`tessera show <id>`)
Clicking a recall link in `omp` or an entry link opens a compact TSP entry card beside the focused coding/agent pane showing the entry's text, trust state, linked open tasks, linked cards, backlinks, and `Edit file` (Tern native Markdown editor) — never pulling focus away from your active tab.

### 6.4 Thin Tern Luau Plugin (`tern/`)
Mirrors Clio's plugin split (`tern/`):
- **`tern/plugin.toml`:** `schema = 1`, `id = "tessera"`, `host = "host.luau"`, `window = "window.luau"` (no custom Luau blocks).
- **`tern/host.luau`:**
  - Keeps one `tessera events --jsonl` stream open with backoff reconnects (`connecting | live | offline`).
  - Publishes the `tessera/status` chrome widget:
    - When clocked into a task: ticks elapsed `h:mm:ss` beside the task title (1 s timer only while clocked in, extrapolated from `started_at_ms`), with card buttons `Stop`, `Done`, `Open Agenda`.
    - When idle: shows compact muted counts (`3 today · 12 due · 4 triage`, omitting zero counts) with card rows to jump straight to `Agenda`, `Review`, `Triage`, or `Clock in`.
- **`tern/window.luau`:**
  - Terse palette commands under `Tessera`: `Open hub`, `Agenda`, `Start review`, `Triage queue`, `Add task…`, `Add card…`, `Clock in…`, `Stop clock`, `Look up…`. (Commands that open panes route through the session host so they work on Tern mobile and remote hosts; local CLI prompts hide gracefully on remote/iOS just like Clio.)
  - Link routing (`tern.route.open`): claims `tern-tessera:` URLs from the widget and optionally claims default-space wiki entry links (replacing `memory-wiki`'s plugin once Phase 2 cuts over).
  - Carly tools (`lookup`, `search`, `show`, `agenda`, `tasks`, `add_task`, `add_card`): default space only, enforcing `--proposed` unless explicitly requested by the user.

---

## 7. Crate Layout and Delivery Roadmap

Single Rust crate matching Clio's layout (split only if a second Rust consumer later imports it):

```text
tessera/
├── Cargo.toml             # edition = 2024, tern-sdk, rusqlite, jiff, clap, tokio, serde, serde_yaml, ulid, notify
├── mise.toml
├── docs/
│   └── design.md          # this document (becomes docs/design.md after archiving v1)
├── src/
│   ├── main.rs            # CLI entrypoint (clap)
│   ├── lib.rs             # Module wiring
│   ├── config.rs          # ~/.local/share/memory-wiki resolution, .memory-wiki.yml + local overlay, host slug
│   ├── lock.rs            # .wiki-write.lock compatible directory lock + atomic Git commit helper
│   ├── fsrs.rs            # Extracted from v1 scheduler.rs (FSRS-6)
│   ├── calendar.rs        # Extracted from v1 calendar.rs (civil dates + repeaters)
│   ├── date_parse.rs      # Ported from v1 parseTaskDate (natural dates + clock times)
│   ├── cloze.rs           # Extracted cloze subset from v1 card_text.rs
│   ├── okf.rs             # OKF v0.3 frontmatter/trust/staleness/link reader (incl. Source & Investigation state)
│   ├── model.rs           # Pure domain types (Entry, Source, Task, Card, CardUnit, Events, Agenda, ReviewStats)
│   ├── yaml_store.rs      # Deterministic YAML reader/writer for tasks/*.yaml and cards/*.yaml
│   ├── events.rs          # Append-only .tessera/events/<host>.jsonl reader/writer + deterministic replay
│   ├── index.rs           # Rebuildable SQLite WAL + FTS5 cache, backlinks, FSRS materialization, agenda queries
│   ├── ops.rs             # Validated transactional operations + undo journal
│   ├── daemon.rs          # Auto-started Unix-socket JSON-RPC daemon, file watcher, live clock, NDJSON stream
│   └── ui/
│       ├── mod.rs         # Shared formatting, plain ANSI fallback, tern-sdk helpers
│       ├── hub.rs         # Tabbed TSP hub shell (Agenda | Review | Wiki | Triage)
│       ├── agenda.rs      # Agenda & clocked work view
│       ├── review.rs      # FSRS deck landing, forecast, card sheet, grading
│       ├── wiki.rs        # Wiki/Source browser + beside-pane `tessera show`
│       └── triage.rs      # Unified drafts/revisits/proposed tasks & cards queue
├── tern/
│   ├── plugin.toml        # Tern Luau plugin manifest (schema = 1)
│   ├── host.luau          # Event stream watcher + live clock/counts chrome widget
│   ├── window.luau        # Palette commands, quick-capture pickers, link routes, Carly tools
│   └── lib/text.luau      # Shared helpers
└── skills/                # Agent skill instructing omp/xi/agy/claude on Tessera v2 CLI & trust gate
```

### Vertical Slices

#### Phase 1 — Daily Use in Tern over Live `~/.local/share/memory-wiki`
1. **Slice 1 — Archive v1, Foundation & Index:**
   - Tag/branch v1 (`archive/v1-outliner`), scaffold the lean Rust crate, extract `fsrs.rs`, `calendar.rs`, `date_parse.rs`, and `cloze.rs` with their unit tests passing.
   - Implement `config.rs`, `okf.rs` (including `Source` and `x-tessera-state`), `yaml_store.rs` (`tasks/*.yaml`, `cards/*.yaml`), `events.rs` (`.tessera/events/<host>.jsonl` replay), `lock.rs` (`.wiki-write.lock` + Git commit), and `index.rs` (SQLite FTS5 + FSRS/agenda materialization).
   - Smoke-test indexing against a copy of your real `~/.local/share/memory-wiki` with `wiki lint` passing at zero new warnings.
2. **Slice 2 — Operations, CLI & Daemon:**
   - Implement `ops.rs` (task CRUD, completion + repeater advancement, single-clock start/stop/note, card CRUD/suspend/reset, FSRS grade/undo, source add, triage accept/dismiss/revisit, `tessera undo`).
   - Implement `daemon.rs` (auto-started Unix socket, file watcher, live clock, debounced Git commit, `events --jsonl`) and the full `--json` + plain ANSI CLI contract.
3. **Slice 3 — Tern TSP Hub, Mobile Polish & Luau Plugin:**
   - Build `tessera open` (`Agenda | Review | Wiki | Triage`) and `tessera show <id>` in `tern-sdk` following Tern's design guide, verifying narrow/phone stacking and touch paths.
   - Build `tern/` (`host.luau` live clock/counts chrome widget, `window.luau` palette commands, quick-capture prompts, pickers, link routing, Carly tools) and agent skill.

#### Phase 2 — Full Unification & Node `memory-wiki` Retirement
4. **Slice 4 — Native OKF Writes, Hooks & Git Sync:**
   - Absorb `wiki capture`, `wiki deprecate`, `wiki verify`, `wiki now`, `wiki lint`, `wiki index`, `wiki hook agy|claude`, `omp` extension parity, and Forgejo `git-sync` (plus a `wiki` compatibility symlink/shim) into the Rust binary.
   - Add cross-platform private-area encryption support (`gocryptfs` on Linux + existing sparsebundle/`age`-bundle parity on macOS) and gated private views.
5. **Slice 5 — Upgraded 3-Pillar Overnight Dream:**
   - Port `wiki dream` (standalone, primary on `sigil`, leaf digests on `refs/dream/hosts/<host>`) into Rust, extending it to propose draft follow-up tasks and draft flashcards alongside wiki updates into Tern Triage, and retire Node `memory-wiki`.
