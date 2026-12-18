# Tessera Operations and Maintenance

Practical reference for running, troubleshooting, and evolving Tessera
across a `nomos`-managed fleet. For the data model, FSRS-6 rules, and
Tern UI contract, see [design.md](design.md).

## Architecture at a glance

```text
  Local clients                                   Remote / cloud (future)
  ─────────────                                   ───────────────────────
  agy, claude ──▶ hooks.json ──▶ tessera hook ┐   External service / cloud
  omp         ──▶ tessera.ts ──▶ tessera CLI ─┤   agent (e.g. Hermes Cloud)
  tern        ──▶ tessera.path ─▶ daemon.sock ┤         │ (planned Option B:
  hermes      ──▶ hermes/__init__.py ─────────┘          Streamable HTTP MCP)
                                              │
                                              ▼
                       `tessera` (mise-installed v4, or `~/.local/bin/tessera`)
                          │                                 │
             reads/writes │ (.wiki-write.lock)              │ rebuildable cache
                          ▼                                 ▼
             ~/.local/share/tessera/           $XDG_CACHE_HOME/tessera/
               ├─ concepts/, entities/,          ├─ index-<area>.db (SQLite WAL/FTS5)
               │  projects/, investigations/,    ├─ sync/state.json
               │  sources/ (*.md, OKF v0.3)      ├─ dream/state.json
               ├─ index.md, log.md               └─ hooks/<session>.json
               ├─ now.md (<= 2 KB)
               ├─ tasks/*.yaml, cards/*.yaml
               ├─ .tessera/events/<host>.jsonl
               └─ personal/, work/ (gitignored, encrypted)
                          │
   every 10m via nomos    │ (plus detached `tessera sync` after Hermes writes)
   nomos-tessera-job sync ▼
             Git remote `origin` (private Forgejo or GitHub repo)
```

### Core invariants

- **One writer implementation per host:** every harness invokes the same
  `tessera` binary directly.
- **One write lock per area:** `.wiki-write.lock/pid` (with stale-PID
  recovery) serializes `capture`, `deprecate`, `verify`, `now --set`,
  `sync`, and `daemon` commits on the same host.
- **Unsigned local commits:** `lock.rs` passes `-c commit.gpgsign=false`
  so unattended writes never spoof human signatures or stall on an SSH
  prompt.
- **Default-space isolation:** hosted agents (`ANTIGRAVITY_AGENT`,
  hosted `CLAUDECODE`, `HERMES_AGENT`) and `TESSERA_DEFAULT_ONLY=1`
  cannot access private areas (`personal/`, `work/`) or run `verify`.
- **Disposable cache:** deleting `~/.cache/tessera/` loses no durable data.

## Where things live

### This repository (`tessera`)

| Path | Role |
| --- | --- |
| `src/main.rs` | `tessera` CLI entrypoint (including zero-Tokio `hook` fast path and `wiki` subcommands) |
| `src/wiki_ops.rs` | OKF `capture`, `deprecate`, `verify`, `now.md`, `--if-match`, `index.md`, `log.md`, `format_now_context` |
| `src/okf.rs` | Bundle walk, YAML frontmatter parser, `find_profile_id` (`x-memory-wiki-profile: true`) |
| `src/lock.rs` | `.wiki-write.lock` directory lock and atomic unsigned Git commit helper |
| `src/git_sync.rs` | `sync` fetch/merge/auto-resolve/push loop, schedule detection, `state.json` |
| `src/hooks.rs` | Zero-daemon hooks for `agy`, `claude`, and `hermes` |
| `src/policy.rs` | Secret detection/scrubbing, private-area path guards, safe read-only command allowlist |
| `src/config.rs` | Root resolution, `.tessera*.yml` overlay, actor inference, agent-env detection |
| `src/daemon.rs` | Auto-started local Unix-socket JSON-RPC daemon, file watcher, 5 s event-log flush |
| `src/dream/` | 3-pillar overnight synthesis (currently unscheduled by default) |
| `hermes/` | Hermes Agent `tessera` memory provider plugin (`__init__.py`, `plugin.yaml`) |
| `omp/` | `omp` extension (`extension.ts`, `recall.ts`) |
| `tern/` | Thin Tern Luau plugin (`plugin.toml`, `host.luau`, `window.luau`) |
| `skills/` | Shared agent skills (`tessera`, `park`, `wiki-sync`) |
| `.github/workflows/release.yml` | Builds `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin` tarballs on `v*` tags |

### Fleet wiring (`nomos`)

- `modules/apps/tessera/mise.agents.toml` — installs `tessera` (pinned
  to major `4`), clones `solforged/tessera` to
  `~/.local/share/nomos/tessera`, installs the `nomos-tessera-job`,
  `nomos-tessera-daemon`, and `nomos-tessera-link` scripts, merges
  `agy`/`claude` hooks, keeps `tessera daemon` running for filesystem
  watching and debounced push-on-write, and registers the 2-minute sync
  schedule (`dev.mise.tessera-sync-timer.timer` on Linux,
  `dev.mise.tessera-sync` LaunchAgent on macOS).
- `hosts/sigil/mise.sigil.toml` and `bin/nomos-tessera-obsidian-bridge`
  — installs `npm:obsidian-headless` on `sigil` and runs a serialized
  60-second bridge loop between a dedicated default-space clone of
  `sol/wiki` and Obsidian Sync (for native Android/mobile access).
- `bin/nomos-tessera-link` — links `skills/*`, `omp/extension.ts`,
  `tern/`, and `hermes/` from `~/.local/share/nomos/tessera` (falling
  back to `~/src/tessera` without `--check` if the bootstrap clone lacks
  `skills/`), retires legacy `memory-wiki` links, and moves an unmigrated
  `~/.local/share/memory-wiki` checkout to `~/.local/share/tessera`.
- `modules/ai/hermes-agent/` and `config/agents/hermes-agent/config.yaml`
  — opt-in Hermes module enabled per host in `.config/mise/miserc.toml`.
- `config/git/pre-push` — runs `gitleaks` on all pushes and requires SSH
  commit signatures only on `solforged/nomos` (or repos with
  `git config nomos.requireSignedPush true`), so unsigned wiki pushes
  pass through.

### Runtime paths on a host

- Wiki repo: `~/.local/share/tessera` (override with `TESSERA_HOME`).
- Optional shared/local config inside the wiki root: `.tessera.yml`
  (tracked) and `.tessera.local.yml` (gitignored, per host).
- Profile pointer: mark one live entry with `x-memory-wiki-profile: true`
  in frontmatter (currently `entities/solforged.md`). All three session
  hooks (`agy`, `claude`, `hermes`) emit a one-line pointer to it beside
  `now.md` so the agent reads it on demand.

## Client integrations

- **`agy` and `claude`:** wired via hook configs calling
  `~/.local/share/mise/shims/tessera hook agy` or `claude`. Read-only
  default-space `tessera` shell calls are auto-approved; `verify` and
  private-area references are blocked.
- **`omp`:** `tessera.ts` calls `tessera` directly and tracks private
  session taint when local models unlock private areas.
- **`tern`:** `tessera.path` loads `tern/`, which streams
  `tessera events --jsonl` from the local daemon and exposes TSP tabs.
- **`hermes`:** `~/.hermes/plugins/tessera` links to `hermes/`.
  - The plugin resolves `tessera` on `PATH`, in `mise` shims
    (`$XDG_DATA_HOME/mise/shims/tessera`), or in `~/.local/bin`, with no
    Node.js runtime required.
  - `wiki(op="show"|"now")` and all `wiki_capture` ops return JSON
    containing `revision` (SHA-256). Pass `if_match` on updates,
    deprecations, and `now` edits to reject stale writes.
  - Successful `wiki_capture` calls launch a detached best-effort
    `tessera sync` so edits push without waiting for the 10-minute timer.
  - Hermes plugins are opt-in in Hermes v1.0+, so on a fresh host enable
    both the plugin and the provider:

    ```sh
    hermes plugins enable tessera
    hermes config set memory.provider tessera
    ```

    Then restart the gateway (`systemctl --user restart hermes-gateway`
    on Linux; `hermes gateway restart --detach` on macOS) and verify with
    `hermes memory status`.
  - Hermes `state.db` transcript harvesting is intentionally not ported
    into `src/dream/harvest.rs` while dreaming stays unscheduled.

## Sync and conflict recovery

Check current sync health and the active schedule:

```sh
tessera sync status        # add --json for raw fields
tessera sync run           # force fetch + merge + push now
```

`sync_schedule_status` checks both Tessera's own units
(`tessera-sync.timer` / `io.sowilo.tessera.sync`) and
`nomos`-managed units (`dev.mise.tessera-sync-timer.timer` /
`dev.mise.tessera-sync`), preferring a loaded unit.
`tessera sync schedule install|uninstall` only touches Tessera's own
unit names so it will not clobber a `nomos`-managed timer.

### How sync handles writes, coalescing, and conflicts

Default-space writes from the CLI, daemon, and watched filesystem edits
schedule a detached debounced sync (`sync.debounce_secs`, default `30`,
capped by `sync.max_wait_secs`, default `180`; disable with
`TESSERA_NO_AUTO_SYNC=1` or `sync.auto_push: false`). `SessionStart` /
`system_prompt` hooks also trigger a non-blocking detached
`tessera sync run --pull` when the last sync is older than
`sync.stale_pull_secs` (default `60`).

- **Dirty working tree:** with `sync.autocommit: true` (or
  `--autocommit [--source <label>]` on non-`--pull` runs), sync checks
  changed default-space files against `policy.rs` secret patterns and
  protected path guards, regenerates `index.md`, and commits them with a
  `Tessera-Auto: true` trailer. Without `--autocommit`, sync skips
  cleanly and retries on the next tick.
- **Pre-push coalescing & linear rebase:** automated Tessera commits
  carry a `Tessera-Auto: true` trailer. Before pushing, `sync` squashes
  contiguous unpushed automated commits into one grouped commit (leaving
  manual commits, merge commits, and un-reverted `dream` commit SHAs
  intact). When diverged, eligible unpushed automated commits rebase
  onto `origin` with automatic resolution for `log.md`, `index.md`, and
  `*/index.md` (`rebase-auto`), folding any trailing index update into
  the rebased/merged commit instead of adding `"Rebuild the index"`.
- **Concurrent push race:** if another host pushes between fetch and
  push, `sync` retries up to 3 times on `non-fast-forward`,
  `fetch first`, `cannot lock ref`, or `stale info`.
- **Generated file conflicts:** divergent edits to `index.md`,
  `*/index.md`, and `log.md` resolve automatically (`rebase-auto` or
  `merge-auto` when manual/dream commits are present).
- **Content conflicts:** concurrent edits to the same `.md` file,
  `now.md`, `tasks/*.yaml`, or `cards/*.yaml` abort the rebase/merge to
  keep the tree clean, record `lastStatus: "conflict"` plus the
  conflicting paths in `<cache>/sync/state.json`, print them in
  `sync status`, and append a one-line notice in `SessionStart` /
  `system_prompt` hooks.

### Obsidian Sync bridge (`sigil` / Android)

Git (Forgejo `sol/wiki`) remains the single source of truth for
workstations. Do not enable Obsidian Sync on desktop `~/.local/share/tessera`
checkouts; desktop Obsidian reads the Git checkout directly. Instead,
`sigil` runs `nomos-tessera-obsidian-bridge` every 60 seconds against a
dedicated default-space-only clone (`~/.local/share/tessera-obsidian-bridge`,
with `TESSERA_DEFAULT_ONLY=1` and `TESSERA_NO_AUTO_SYNC=1`) using
serialized one-shot steps:

1. `tessera --direct ... sync run --pull`
2. `ob sync --path "$bridge_dir"`
3. If dirty, `tessera --direct ... sync run --autocommit --source mobile`
   (plus one follow-up `ob sync` when indexes were regenerated or a
   concurrent remote commit was pulled).

One-time setup on `sigil` (after creating an Obsidian Sync vault and
ensuring `sigil` can SSH to `forgejo.ostrich-rigel.ts.net`):

```sh
git clone git@forgejo.ostrich-rigel.ts.net:sol/wiki.git ~/.local/share/tessera-obsidian-bridge
ob login
ob sync-setup --vault "<Vault Name>" --path ~/.local/share/tessera-obsidian-bridge
ob sync-config --path ~/.local/share/tessera-obsidian-bridge \
  --mode bidirectional \
  --conflict-strategy conflict \
  --excluded-folders ".tessera,personal,work,.vaults" \
  --file-types "image,pdf" \
  --configs ""
nomos-tessera-obsidian-bridge
```

To resolve a stalled conflict:

```sh
tessera sync status
git -C ~/.local/share/tessera merge origin/main
# Resolve markers in the listed files, then:
git -C ~/.local/share/tessera add -A
git -C ~/.local/share/tessera commit --no-edit
tessera sync run
```

## Switching the Git remote (for example to Forgejo)

The default space syncs with whichever remote `origin` points to, as long
as it accepts unattended SSH pushes of unsigned commits with
`GIT_TERMINAL_PROMPT=0` (for example a repo-scoped deploy key or the
host's SSH key):

```sh
git -C ~/.local/share/tessera remote set-url origin git@<forgejo-host>:<owner>/wiki.git
tessera sync run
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
   `nomos-tessera-link --check`. On `sigil`, signed pull applies updates
   automatically after `git sign && git push` in `nomos`.

## Future: remote and cloud writers (Option B)

If you decide to give a hosted cloud agent (such as Hermes Cloud) or
another remote service direct write access without giving it a Git clone,
deploy key, and sync timer, keep Git as the single source of truth and
add **one thin, service-agnostic writer** in front of `tessera`:

- **Where it runs:** one always-on host (`sigil` or `codex`) with
  `TESSERA_DEFAULT_ONLY=1` so encrypted private areas never live on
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
