# Tessera

Tessera is a Tern-native personal knowledge, task, clocking, and spaced-repetition
system built over an [Open Knowledge Format (OKF)](https://github.com/open-knowledge-format/open-knowledge-format/blob/main/SPEC.md)
v0.3 Markdown wiki (`~/.local/share/memory-wiki`).

- **Pure OKF prose** (`concepts/`, `entities/`, `projects/`, `investigations/`,
  `sources/`, `now.md`) stays human- and agent-editable in Git.
- **Structured collections** (`tasks/*.yaml`, `cards/*.yaml`) carry explicit stable
  ULIDs and link to OKF entries without risking prose rewrites.
- **Per-host append-only event logs** (`.tessera/events/<host>.jsonl`) record
  FSRS-6 review history, task occurrences, and clocked work sessions without Git
  merge conflicts.
- **Rebuildable local SQLite cache** (`$XDG_CACHE_HOME/tessera/index.db`) powers
  instant FTS5 search, backlinks, agendas, and FSRS scheduling.

See [docs/design.md](docs/design.md) for the full architecture and delivery plan.
The earlier v1 block-outliner, Solid web client, and Tauri apps are preserved on
the `archive/v1-outliner` branch and `v1-outliner-archive` tag.

## Development

```sh
mise run test
mise run lint
```

## License

Copyright (c) 2026 solforged. [GPL-3.0-only](LICENSE).
