---
name: park
description: "Checkpoints durable session findings, open PRs or issues, blockers, and next steps into Tessera's memory-wiki as a draft Project or Investigation entry (plus optional proposed follow-up tasks). Use when pausing, handing off, or parking a long session."
---

# Park session state

Save durable session state to Tessera (`~/.local/share/memory-wiki`) before pausing, handing off, or compacting a long session.

## Steps

1. Load the `tessera` skill, then look up any existing entry matching the topic, repository, issue, or investigation (`wiki` tool in omp, or `tessera wiki lookup` / `tessera wiki search` in the shell). If you will update an existing entry's body, read it first with `tessera wiki show <id>` (`--body` replaces the entire body).
2. Create or update one concise draft entry (`wiki_capture` in omp, or `tessera wiki capture` in the shell) holding only durable state — prefer updating the owning `Project` or creating a time-bounded `Investigation` with `--stale-after` set about 14 days out (rather than minting permanent `Project` entries for sub-works or short-lived tasks):
   - current status and verified decisions or findings;
   - open pull requests, issues, and blockers with exact numbers and repositories;
   - deferred experiments or checks to revisit later;
   - saved diagram or artifact paths, if any (cite repo files in `sources` as `<repo>/<path>`, never bare `/` OS paths);
   - concrete next steps.
3. If there is a concrete deferred follow-up action the user hasn't already tracked, optionally queue it into Triage with `tessera task add "<action>" --project <entry_id> --proposed --by <harness>/<model>` so it appears in Tern Triage without cluttering Today's Agenda.
4. Never run `tessera wiki verify`, `wiki verify`, or `tessera triage accept` on a wiki draft, and never record credentials or private-area details in the default space.
5. When `context_notes` is available, replace it with a compact block (at most 20 lines) holding only the checkout or worktree path, branch, active PR or issue IDs, the wiki entry ID just updated, saved artifact paths, and the immediate next step.
6. Report the wiki entry ID, what was captured (including any proposed task IDs), and whether uncommitted changes remain in the checkout.
