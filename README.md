# Tessera

Tessera is a Tern-native personal knowledge, task, clocking, and spaced-repetition
system built over an [Open Knowledge Format (OKF)](https://github.com/open-knowledge-format/open-knowledge-format/blob/main/SPEC.md)
v0.3 Markdown wiki (`~/.local/share/memory-wiki`).

- **Pure OKF prose** (`concepts/`, `entities/`, `projects/`, `investigations/`,
  `sources/`, `now.md`) stays human- and agent-editable in Git, with native OKF
  v0.3 writes, linting, verification, and `wiki` argv0 CLI compatibility.
- **Structured collections** (`tasks/*.yaml`, `cards/*.yaml`) carry explicit stable
  ULIDs and link to OKF entries without risking prose rewrites.
- **Per-host append-only event logs** (`.tessera/events/<host>.jsonl`) record
  FSRS-6 review history, task occurrences, and clocked work sessions without Git
  merge conflicts.
- **Rebuildable local SQLite cache** (`$XDG_CACHE_HOME/tessera/index.db`) powers
  instant FTS5 search, backlinks, agendas, and FSRS scheduling.
- **Harness hooks, Git sync, private areas, and 3-pillar dreaming** run from the
  same binary: zero-daemon `agy`/`claude`/`hermes` hooks (`tessera hook`), an `omp/`
  extension, a Hermes Agent memory provider (`hermes/`), Git sync (`tessera sync`), encrypted private areas on macOS
  (`sparsebundle`) and Linux (`gocryptfs` + `age` bundles), and overnight
  multi-host `tessera dream` proposing draft wiki updates, follow-up tasks, and
  FSRS flashcards into Triage.
- **Tern-native UI** (`tessera open`, `tessera show <id>`, and the bundled `tern/`
  plugin) provides a persistent tabbed hub (`Agenda | Review | Wiki | Triage`),
  beside-pane entry viewer, live work-clock bar widget, palette capture, window-only
  gated private commands, and Carly tools, with automatic plain-text fallback
  outside Tern.

See [docs/design.md](docs/design.md) for the full architecture and delivery plan,
[docs/operations.md](docs/operations.md) for setup, sync recovery, and releases,
and [skills/tessera/SKILL.md](skills/tessera/SKILL.md) for agent usage.
The earlier v1 block-outliner, Solid web client, and Tauri apps are preserved on
the `archive/v1-outliner` branch and `v1-outliner-archive` tag.

## Development & Install

```sh
mise run check     # fmt, clippy -D warnings, nextest
mise run install   # build release binary to ~/.local/bin/tessera and link tern/ plugin
```

## License

Copyright (c) 2026 solforged. [GPL-3.0-only](LICENSE).
