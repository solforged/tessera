---
name: tessera
description: Manage the user's tasks, work clock, FSRS-6 spaced-repetition cards, reading sources, and unified agenda/triage over their OKF memory-wiki. Use when asked to capture tasks, create flashcards, log a source, check today's agenda, clock work, or review triage items.
---

# Tessera

Tessera manages tasks (`tasks/*.yaml`), FSRS-6 study cards (`cards/*.yaml`), reading/citation `Source` entries (`sources/*.md`), clocked work sessions (`.tessera/events/<host>.jsonl`), and unified reads over the user's OKF v0.3 wiki (`~/.local/share/memory-wiki`).

Every subcommand accepts `--json` for structured output.

## Trust gate

- **Explicit user request:** when the user asks you to add a task, card, or source, omit `--proposed` so it goes live immediately. Pass `--by <harness>/<model>` when you know it. Every write is attributed and reversible with `tessera undo`.
- **Ambient or speculative suggestion:** when proposing a follow-up task or card the user did not explicitly ask for (or during background synthesis), pass `--proposed`. Proposed items stay out of Today's Agenda and FSRS Due queues until the user accepts them in Triage.
- **Wiki drafts and verification:** only the user verifies OKF wiki drafts. Never run `tessera triage accept` on a wiki draft or run `wiki verify` from an agent session.

## Read

```sh
tessera status --json                 # wiki, agenda, card due, triage, and live clock counts
tessera agenda [date] --json          # overdue, today, upcoming (7d), unplanned, done_today
tessera task ls [--project ID] [--status S] [--tag T] [--proposed] [--all] --json
tessera card ls [--deck D] [--due] [--new] [--proposed] --json
tessera card stats [--deck D] --json  # 14-day forecast, 30d retention, streak, per-deck counts
tessera triage ls --json              # wiki drafts, due revisits, proposed tasks & cards
tessera wiki lookup <name> --json     # exact title/alias match
tessera wiki search <words> --json    # FTS5 search (--type Source|Project|Concept|Entity|Investigation)
tessera wiki show <id> --json         # entry + backlinks + open tasks + linked card count
```

## Write

```sh
# Tasks (supports trailing `@date` or `@by date` natural date shorthand)
tessera task add "Draft Q3 review @fri" --project projects/tessera --priority high --by <agent>
tessera task add "Pay rent" --due 2026-12-31 --warning-days 5 --repeat +1m --by <agent>
tessera task add "Maybe investigate WAL checkpoints" --proposed --by <agent>
tessera task set <id> --status waiting --scheduled "next monday"
tessera task done <id> [--stop-clock]
tessera task move-overdue today

# Work clock (single active session at a time)
tessera task clock start <task_id> [--note "..."]
tessera task clock note "Switching to parser tests"
tessera task clock stop [--note "..."]

# FSRS-6 study cards (basic, bidirectional, or numbered cloze)
tessera card add --front "…" --back "…" --deck <deck> [--hint "…"] [--notes "…"] \
  [--source sources/<slug>] [--locator "ch. 3"] [--tag T] [--proposed] --by <agent>
tessera card add --front "term" --back "gloss" --bidirectional --deck vocab --by <agent>
tessera card add --cloze "{{c1::Hyper-V::visor}} runs Type 1." --deck systems --by <agent>
tessera card suspend <id> | resume <id>

# Reading / citation sources (OKF type: Source)
tessera source add --title "The Histories" --kind book --author "Polybius" \
  --year -146 --file ~/Books/polybius.epub --tag history --by <agent>

# Revisit date on an OKF entry (`stale_after`)
tessera triage revisit <entry_id> "+30d"   # or ISO date, or `clear`

# Undo the most recent local Tessera mutation
tessera undo
```

## Phase 1 coexistence with `memory-wiki`

Use `wiki capture` / `wiki now` (see the `memory-wiki` skill) for writing or updating `Concept`, `Entity`, `Project`, and `Investigation` prose entries. Use `tessera` for tasks, work clocks, FSRS cards, `Source` entries, and unified reads. Both tools share `~/.local/share/memory-wiki` and coordinate via `.wiki-write.lock`.

## Private areas

Never pass `--area` for a private area (`personal`, `work`) or copy private content into the default space from a hosted-model session.
