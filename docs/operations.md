# Tessera Operations and Maintenance

Practical reference for running, troubleshooting, and evolving Tessera
(and its `memory-wiki` compatibility layer) across a `nomos`-managed
fleet. For the data model, FSRS-6 rules, and Tern UI contract, see
[design.md](design.md).

## Architecture at a glance

```text
  Local clients                                   Remote / cloud (future)
  ─────────────                                   ───────────────────────
  agy, claude ──▶ hooks.json ──▶ wiki hook ───┐   External service / cloud
  omp         ──▶ tessera.ts ──▶ tessera CLI ─┤   agent (e.g. Hermes Cloud)
  tern        ──▶ tessera.path ─▶ daemon.sock ┤         │ (planned Option B:
  hermes      ──▶ hermes/__init__.py ─────────┘          Streamable HTTP MCP)
                                              │
                                              ▼
                       ~/.local/bin/wiki (sets TESSERA_COMPAT=wiki)
                                              │
                                              ▼
                       ~/.local/bin/tessera (or mise-installed v2)
                          │                                 │
             reads/writes │ (.wiki-write.lock)              │ rebuildable cache
                          ▼                                 ▼
             ~/.local/share/memory-wiki/       $XDG_CACHE_HOME/tessera/
               ├─ concepts/, entities/,          └─ index-<area>.db (SQLite WAL/FTS5)
               │  projects/, investigations/,  $XDG_CACHE_HOME/memory-wiki/
               │  sources/ (*.md, OKF v0.3)      ├─ sync/state.json
               ├─ index.md, log.md               ├─ dream/state.json
               ├─ now.md (<= 2 KB)               └─ hooks/<session>.json
               ├─ tasks/*.yaml, cards/*.yaml
               ├─ .tessera/events/<host>.jsonl
               └─ personal/, work/ (gitignored, encrypted)
                          │
   every 10m via nomos    │ (plus detached `wiki sync` after Hermes writes)
   nomos-wiki-job sync    ▼
             Git remote `origin` (default: private GitHub repo)
```

### Core invariants

- **One writer implementation per host:** every harness invokes the same
  `tessera` binary (directly or via `wiki` / `TESSERA_COMPAT=wiki`).
- **One write lock per area:** `.wiki-write.lock/pid` (with stale-PID
  recovery) serializes `capture`, `deprecate`, `verify`, `now --set`,
  `sync`, and `daemon` commits on the same host.
- **Unsigned local commits:** `lock.rs` passes `-c commit.gpgsign=false`
  so unattended writes never spoof human signatures or stall on an SSH
  prompt.
- **Default-space isolation:** hosted agents (`ANTIGRAVITY_AGENT`,
  hosted `CLAUDECODE`, `HERMES_AGENT`) and `MEMORY_WIKI_DEFAULT_ONLY=1`
  cannot access private areas (`personal/`, `work/`) or run `verify`.
- **Disposable caches:** deleting `~/.cache/tessera/` or
  `~/.cache/memory-wiki/hooks/` loses no durable data.

## Where things live

### This repository (`tessera`)

| Path | Role |
| --- | --- |
| `src/wiki_compat.rs` | `wiki` argv0 / `TESSERA_COMPAT=wiki` CLI entrypoint |
| `src/wiki_ops.rs` | OKF `capture`, `deprecate`, `verify`, `now.md`, `--if-match`, `index.md`, `log.md`, `format_now_context` |
| `src/okf.rs` | Bundle walk, YAML frontmatter parser, `find_profile_id` (`x-memory-wiki-profile: true`) |
| `src/lock.rs` | `.wiki-write.lock` directory lock and atomic unsigned Git commit helper |
| `src/git_sync.rs` | `sync` fetch/merge/auto-resolve/push loop, schedule detection, `state.json` |
| `src/hooks.rs` | Zero-daemon hooks for `agy`, `claude`, and `hermes` |
| `src/policy.rs` | Secret detection/scrubbing, private-area path guards, safe read-only command allowlist |
| `src/config.rs` | Root resolution, `.memory-wiki*.yml` overlay, actor inference, agent-env detection |
| `src/daemon.rs` | Auto-started local Unix-socket JSON-RPC daemon, file watcher, 5 s event-log flush |
| `src/dream/` | 3-pillar overnight synthesis (currently unscheduled by default) |
| `hermes/` | Hermes Agent `memory-wiki` memory provider plugin (`__init__.py`, `plugin.yaml`) |
| `omp/` | `omp` extension (`extension.ts`, `recall.ts`) |
| `tern/` | Thin Tern Luau plugin (`plugin.toml`, `host.luau`, `window.luau`) |
| `skills/` | Shared agent skills (`tessera`, `park`, `wiki-sync`) |
| `.github/workflows/release.yml` | Builds `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin` tarballs on `v*` tags |

### Fleet wiring (`nomos`)

- `modules/apps/memory-wiki/mise.agents.toml` — installs `tessera` (once
  pinned to major `2`), clones `solforged/tessera` to
  `~/.local/share/nomos/tessera`, installs the `wiki` / `nomos-wiki-job`
  / `nomos-wiki-link` scripts, merges `agy`/`claude` hooks, and registers
  the 10-minute sync schedule (`dev.mise.memory-wiki-sync-timer.timer` on
  Linux, `dev.mise.memory-wiki-sync` LaunchAgent on macOS).
- `bin/nomos-wiki-link` — links `skills/*`, `omp/extension.ts`, `tern/`,
  and `hermes/` from `~/.local/share/nomos/tessera` (falling back to
  `~/src/tessera` without `--check` if the bootstrap clone lacks
  `skills/`), and retires legacy `memory-wiki` links.
- `modules/ai/hermes-agent/` and `config/agents/hermes-agent/config.yaml`
  — opt-in Hermes module enabled per host in `.config/mise/miserc.toml`.
- `config/git/pre-push` — runs `gitleaks` on all pushes and requires SSH
  commit signatures only on `solforged/nomos` (or repos with
  `git config nomos.requireSignedPush true`), so unsigned wiki pushes
  pass through.

### Runtime paths on a host

- Wiki repo: `~/.local/share/memory-wiki` (override with
  `MEMORY_WIKI_HOME`).
- Optional shared/local config inside the wiki root: `.memory-wiki.yml`
  (tracked) and `.memory-wiki.local.yml` (gitignored, per host).
- Profile pointer: mark one live entry with `x-memory-wiki-profile: true`
  in frontmatter (currently `entities/solforged.md`). All three session
  hooks (`agy`, `claude`, `hermes`) emit a one-line pointer to it beside
  `now.md` so the agent reads it on demand.

## Client integrations

- **`agy` and `claude`:** wired via hook configs calling
  `~/.local/bin/wiki hook agy` or `claude`. Read-only default-space
  `wiki`/`tessera` shell calls are auto-approved; `verify` and
  private-area references are blocked.
- **`omp`:** `tessera.ts` calls `tessera` directly and tracks private
  session taint when local models unlock private areas.
- **`tern`:** `tessera.path` loads `tern/`, which streams
  `tessera events --jsonl` from the local daemon and exposes TSP tabs.
- **`hermes`:** `~/.hermes/plugins/memory-wiki` links to `hermes/`.
  - The plugin resolves `wiki` then `tessera` (`TESSERA_COMPAT=wiki`) on
    `PATH` or in `~/.local/bin`, with no Node.js runtime required.
  - `wiki(op="show"|"now")` and all `wiki_capture` ops return JSON
    containing `revision` (SHA-256). Pass `if_match` on updates,
    deprecations, and `now` edits to reject stale writes.
  - Successful `wiki_capture` calls launch a detached best-effort
    `wiki sync` so edits push without waiting for the 10-minute timer.
  - Hermes plugins are opt-in in Hermes v1.0+, so on a fresh host enable
    both the plugin and the provider:

    ```sh
    hermes plugins enable memory-wiki
    hermes config set memory.provider memory-wiki
    ```

    Then restart the gateway (`systemctl --user restart hermes-gateway`
    on Linux; `hermes gateway restart --detach` on macOS) and verify with
    `hermes memory status`.
  - Hermes `state.db` transcript harvesting is intentionally not ported
    into `src/dream/harvest.rs` while dreaming stays unscheduled.

## Sync and conflict recovery

Check current sync health and the active schedule:

```sh
tessera sync status        # or: wiki sync status (add --json for raw fields)
tessera sync run           # force fetch + merge + push now
```

`sync_schedule_status` checks both Tessera's own units
(`tessera-sync.timer` / `io.sowilo.memory-wiki.sync`) and
`nomos`-managed units (`dev.mise.memory-wiki-sync-timer.timer` /
`dev.mise.memory-wiki-sync`), preferring a loaded unit.
`tessera sync schedule install|uninstall` only touches Tessera's own
unit names so it will not clobber a `nomos`-managed timer.

### How sync handles races and conflicts

- **Dirty working tree:** if tracked/untracked files (other than
  `.wiki-write.lock`) are uncommitted — including during the daemon's 5 s
  event-log flush window — sync skips cleanly and tries again next tick.
- **Concurrent push race:** if another host pushes between fetch and
  push, `sync_default` retries up to 3 times on `non-fast-forward`,
  `fetch first`, `cannot lock ref`, or `stale info`.
- **Generated file conflicts:** divergent edits to `index.md`,
  `*/index.md`, and `log.md` resolve automatically (`merge-auto`).
- **Content conflicts:** concurrent edits to the same `.md` file,
  `now.md`, `tasks/*.yaml`, or `cards/*.yaml` abort the merge to keep the
  tree clean, record `lastStatus: "conflict"` plus the conflicting paths
  in `~/.cache/memory-wiki/sync/state.json`, print them in `sync status`,
  and append a one-line notice in `SessionStart` / `system_prompt` hooks.

To resolve a stalled conflict:

```sh
wiki sync status
git -C ~/.local/share/memory-wiki merge origin/main
# Resolve markers in the listed files, then:
git -C ~/.local/share/memory-wiki add -A
git -C ~/.local/share/memory-wiki commit --no-edit
wiki sync run
```

## Switching the Git remote (for example to Forgejo)

The default space syncs with whichever remote `origin` points to, as long
as it accepts unattended SSH pushes of unsigned commits with
`GIT_TERMINAL_PROMPT=0` (for example a repo-scoped deploy key or the
host's SSH key):

```sh
git -C ~/.local/share/memory-wiki remote set-url origin git@<forgejo-host>:<owner>/wiki.git
wiki sync run
```

Note on tailnet-only Forgejo: hosts on your Tailscale network can sync
directly, but any off-tailnet service (such as a hosted cloud agent)
cannot reach a tailnet-only Forgejo unless it joins the tailnet or sits
behind an authenticated tunnel/proxy.

## Releases and fleet rollout

1. Run checks locally:

   ```sh
   mise -C ~/src/tessera run check
   ```

2. Bump the version in `Cargo.toml`, `tern/plugin.toml`, and `Cargo.lock`
   (via `cargo update -p tessera --offline`), commit, push `main`, and
   push an annotated or lightweight `vX.Y.Z` tag:

   ```sh
   git -C ~/src/tessera push origin main
   git -C ~/src/tessera tag vX.Y.Z
   git -C ~/src/tessera push origin vX.Y.Z
   ```

3. Wait for the `Release` workflow to publish tarballs and `SHA256SUMS`.
4. On the workstation where you develop Tessera, install straight from
   the checkout when testing unreleased changes:

   ```sh
   mise -C ~/src/tessera run install
   ```

5. Once `main` is pushed, refresh `~/.local/share/nomos/tessera` (or run
   `mise run switch` in `nomos`) and verify links with
   `nomos-wiki-link --check`. On `sigil`, signed pull applies updates
   automatically after `git sign && git push` in `nomos`.

## Future: remote and cloud writers (Option B)

If you decide to give a hosted cloud agent (such as Hermes Cloud) or
another remote service direct write access without giving it a Git clone,
deploy key, and sync timer, keep Git as the single source of truth and
add **one thin, service-agnostic writer** in front of `tessera`:

- **Where it runs:** one always-on host (`sigil` or `codex`) with
  `MEMORY_WIKI_DEFAULT_ONLY=1` so encrypted private areas never live on
  or leave through the server.
- **Protocol:** a small authenticated **Streamable HTTP MCP** endpoint
  (or minimal JSON-HTTP bridge wrapped in MCP) — bearer token or OAuth,
  reachable over Tailscale on-net and via Tailscale Funnel or Cloudflare
  Tunnel for off-tailnet clients.
- **Contract (reusing existing `tessera` invariants):**
  - Read tools: `lookup`, `search`, `show` (with `revision`), `list`,
    `recent`, `now` (with `revision`).
  - Write tool: `capture` / `deprecate` / `now` requiring `--by <actor>`
    and forwarding `--if-match <revision>` (optionally offering an append
    operation or parking conflicting prose as a draft for Triage instead
    of rejecting).
  - Every write acquires `.wiki-write.lock`, validates OKF and secret
    rules through `tessera`, commits once, updates `index.md`/`log.md`
    once, and runs `sync_default` immediately (with its 3-attempt push
    retry) so local workstations pull clean history.
- **Client adapter:** any MCP-capable client connects directly with zero
  custom code. Only if a specific harness also wants automatic `now.md`
  injection, per-turn `prefetch` recall, or `pre_tool_call` guards does
  it need a thin `MemoryProvider` plugin talking to the same endpoint
  instead of spawning a local subprocess.
