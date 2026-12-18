"""Tessera wiki as a Hermes Agent memory provider.

Runs the `tessera` binary directly: `tessera hook hermes` puts `now.md` and the
user profile pointer in the system prompt, recalls entries a prompt names, and
guards tool calls; `tessera wiki` subcommands back the `wiki` and `wiki_capture`
tools. Like the other hosted harnesses, Hermes reads and writes the default
space only.

The wiki is the user's, shared by every harness and Hermes profile, so
nothing here is bound to `hermes_home`.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path
from typing import Any, Optional

from agent.memory_provider import MemoryProvider, RecallStatus

TIMEOUT_S = 10
LIST_LIMIT = 80
RECENT_LIMIT = 20
TYPES = "Concept, Entity, Project, Investigation, Source"


def _executable(path: Path) -> Optional[str]:
    return str(path) if path.is_file() and os.access(path, os.X_OK) else None


def _tessera_cmd() -> Optional[tuple[list[str], dict[str, str]]]:
    """Resolve the `tessera` binary plus required environment."""
    home = Path.home()
    data_home = Path(os.environ.get("XDG_DATA_HOME") or home / ".local" / "share")
    base_env = {"TESSERA_DEFAULT_ONLY": "1", "GIT_TERMINAL_PROMPT": "0"}
    tessera = (
        shutil.which("tessera")
        or _executable(data_home / "mise" / "shims" / "tessera")
        or _executable(home / ".local" / "bin" / "tessera")
    )
    return ([tessera], base_env) if tessera else None


def _run(argv: list[str], stdin: str = "") -> subprocess.CompletedProcess[str]:
    resolved = _tessera_cmd()
    if resolved is None:
        raise RuntimeError("tessera binary not found on PATH, in mise shims, or in ~/.local/bin")
    cmd, extra_env = resolved
    return subprocess.run(
        [*cmd, *argv],
        input=stdin,
        capture_output=True,
        encoding="utf-8",
        timeout=TIMEOUT_S,
        env={**os.environ, **extra_env},
    )


def _trigger_sync() -> None:
    """Best-effort detached sync after a local write so edits reach the remote quickly."""
    resolved = _tessera_cmd()
    if resolved is None:
        return
    cmd, extra_env = resolved
    try:
        subprocess.Popen(
            [*cmd, "sync"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
            env={**os.environ, **extra_env},
        )
    except OSError:
        pass


def _hook(payload: dict[str, Any]) -> dict[str, Any]:
    result = _run(["hook", "hermes"], json.dumps(payload))
    if result.returncode != 0:
        raise RuntimeError(result.stderr.strip() or f"tessera hook exited with {result.returncode}")
    return json.loads(result.stdout or "{}")


def _guard_tool_call(tool_name: str = "", args: Optional[dict[str, Any]] = None, **_: Any) -> Optional[dict[str, str]]:
    """Hermes ``pre_tool_call``: block ``tessera wiki verify`` and access to private areas."""
    if tool_name in ("wiki", "wiki_capture"):
        return None  # they run the CLI default-only
    from agent.runtime_cwd import resolve_agent_cwd

    args = args or {}
    cwd = args.get("workdir") or str(resolve_agent_cwd())
    try:
        return _hook({"event": "pre_tool_call", "tool_name": tool_name, "args": args, "cwd": cwd}) or None
    except Exception as error:
        # A check that cannot run blocks only calls that mention the wiki.
        dumped = json.dumps(args)
        if "wiki" not in dumped and "tessera" not in dumped:
            return None
        return {"action": "block", "message": f"tessera could not check this call: {error}"}


def _flag(name: str, value: Any) -> str:
    # --name=value, so a value that starts with "-" is never read as a flag.
    return f"--{name}={value}"


def _read_argv(args: dict[str, Any]) -> tuple[list[str], bool]:
    query = (args.get("query") or args.get("id") or "").strip()
    words = ["--", query] if query else []
    filters = [_flag(key, args[key]) for key in ("type", "status") if args.get(key)]
    match args.get("op"):
        case "lookup":
            return ["wiki", "lookup", *words], False
        case "search":
            return ["wiki", "search", *filters, *words], False
        case "show":
            return ["wiki", "show", "--json", *words], True
        case "list":
            return ["wiki", "list", *filters, _flag("limit", LIST_LIMIT)], False
        case "recent":
            return ["wiki", "recent", _flag("limit", RECENT_LIMIT)], False
        case "now":
            return ["wiki", "now", "--json"], True
        case op:
            raise ValueError(f"unknown wiki op {op!r}")


def _capture_argv(args: dict[str, Any], actor: str) -> tuple[list[str], str]:
    """The CLI command for a ``wiki_capture`` call and the body it reads from stdin."""
    body = args.get("body")
    if_match = args.get("if_match")
    match_flag = [_flag("if-match", if_match)] if if_match else []
    match args.get("op") or "capture":
        case "now":
            argv = ["wiki", "now", "--json", "--set", "--body-file=-", *match_flag]
            if args.get("stale_after"):
                argv.append(_flag("stale-after", args["stale_after"]))
            return argv, body or ""
        case "deprecate":
            argv = ["wiki", "deprecate", "--json", _flag("by", actor), *match_flag]
            if args.get("superseded_by"):
                argv.append(_flag("superseded-by", args["superseded_by"]))
            return [*argv, *(["--", args["id"]] if args.get("id") else [])], ""
        case "capture":
            argv = ["wiki", "capture", "--json", _flag("by", actor), *match_flag]
            for key, name in (
                ("id", "id"),
                ("type", "type"),
                ("title", "title"),
                ("description", "description"),
                ("stale_after", "stale-after"),
                ("slug", "slug"),
            ):
                if args.get(key):
                    argv.append(_flag(name, args[key]))
            for key, name in (("aliases", "alias"), ("tags", "tag"), ("sources", "source")):
                argv += [_flag(name, value) for value in args.get(key) or []]
            if args.get("replace_lists"):
                argv.append("--replace-lists")
            if body is None:
                return argv, ""
            return [*argv, "--body-file=-"], body
        case op:
            raise ValueError(f"unknown wiki_capture op {op!r}")


WIKI_TOOL = {
    "name": "wiki",
    "description": (
        "Read the user's wiki of names, terms, projects, investigations, sources, recent "
        "log entries, and now.md. Look a name up here before guessing what it means. Results carry "
        "a status and trust tier; show and now return JSON including `revision` for `if_match`."
    ),
    "parameters": {
        "type": "object",
        "properties": {
            "op": {
                "type": "string",
                "enum": ["lookup", "search", "show", "list", "recent", "now"],
                "description": (
                    "lookup: exact title/alias else near names. search: full text. show: one entry. "
                    "list: entries. recent: newest log lines. now: current context."
                ),
            },
            "query": {
                "type": "string",
                "description": "lookup: a name. search: words. show: an id such as concepts/sparse-bundle.",
            },
            "id": {"type": "string", "description": "Alias for query when op=show."},
            "type": {"type": "string", "description": f"search, list: only this type ({TYPES})."},
            "status": {"type": "string", "description": "search, list: draft, stable, or deprecated."},
        },
        "required": ["op"],
    },
}

WIKI_CAPTURE_TOOL = {
    "name": "wiki_capture",
    "description": (
        "Record or update an entry in the user's wiki (as a draft), deprecate one, or update "
        'now.md. Look up first and call wiki(op="show") before replacing body, passing its '
        "`revision` as `if_match` when updating to avoid overwriting concurrent edits. On update, "
        "aliases/tags/sources merge unless replace_lists is set. Avoid editing stable entries for "
        "cosmetic tweaks."
    ),
    "parameters": {
        "type": "object",
        "properties": {
            "op": {"type": "string", "enum": ["capture", "deprecate", "now"], "description": "Default: capture."},
            "id": {"type": "string", "description": "Update or deprecate this entry. Omit to create one."},
            "type": {"type": "string", "description": f"For a new entry: {TYPES}."},
            "title": {"type": "string", "description": "The short canonical name being defined. For a new entry."},
            "description": {
                "type": "string",
                "description": "One sentence: all that a lookup returns. For a new entry.",
            },
            "body": {
                "type": "string",
                "description": (
                    "Markdown detail (or complete now.md text for op=now). Replaces the body on update; "
                    'read the entry with wiki(op="show") first.'
                ),
            },
            "aliases": {
                "type": "array",
                "items": {"type": "string"},
                "description": "Other names it goes by (1-2 char all-lowercase aliases never auto-recall).",
            },
            "tags": {"type": "array", "items": {"type": "string"}},
            "sources": {
                "type": "array",
                "items": {"type": "string"},
                "description": (
                    "Provenance: URLs (https://...), repo-relative file paths (<repo>/<path>), or "
                    "session:<harness>/<id>. Never bare /Users/... paths."
                ),
            },
            "replace_lists": {
                "type": "boolean",
                "description": "Replace aliases/tags/sources on update instead of merging.",
            },
            "stale_after": {
                "type": "string",
                "description": "RFC 3339 date or date-time (e.g. 2026-12-19) when this entry or now.md should be re-checked.",
            },
            "slug": {
                "type": "string",
                "description": "File slug (a-z, 0-9, -) for a new entry when title has no ASCII letters.",
            },
            "superseded_by": {"type": "string", "description": "Replacement path when op=deprecate."},
            "if_match": {
                "type": "string",
                "description": "Revision SHA-256 from a prior wiki show/now call; rejects stale writes.",
            },
        },
    },
}


class TesseraProvider(MemoryProvider):
    def __init__(self) -> None:
        self._actor = "hermes/agent"
        self._recalled = 0  # entries the last prefetch injected

    @property
    def name(self) -> str:
        return "tessera"

    def is_available(self) -> bool:
        return _tessera_cmd() is not None

    def unavailable_reason(self) -> str:
        return "tessera binary not found on PATH, in mise shims, or in ~/.local/bin."

    def initialize(self, session_id: str, **kwargs: Any) -> None:
        pass  # the wiki lives outside hermes_home; each hook call names its session

    def system_prompt_block(self) -> str:
        return _hook({"event": "system_prompt"}).get("context", "")

    def on_turn_start(self, turn_number: int, message: str, *, model: str = "", **kwargs: Any) -> None:
        if model:
            self._actor = "hermes/" + "-".join(model.split())

    def prefetch(self, query: str, *, session_id: str = "") -> str:
        self._recalled = 0
        found = _hook({"event": "prefetch", "prompt": query, "session_id": session_id})
        self._recalled = found.get("count", 0)
        return found.get("context", "")

    def recall_status(self) -> Optional[RecallStatus]:
        return RecallStatus(provider_label="tessera", count=self._recalled) if self._recalled else None

    def get_tool_schemas(self) -> list[dict[str, Any]]:
        return [WIKI_TOOL, WIKI_CAPTURE_TOOL]

    def handle_tool_call(self, tool_name: str, args: dict[str, Any], **kwargs: Any) -> str:
        is_write = tool_name != "wiki"
        if is_write:
            argv, stdin, expect_json = *_capture_argv(args, self._actor), True
        else:
            argv, expect_json = _read_argv(args)
            stdin = ""
        result = _run(argv, stdin)
        if result.returncode != 0:
            return json.dumps({"error": (result.stderr or result.stdout).strip()}, ensure_ascii=False)
        if is_write:
            _trigger_sync()
        raw = result.stdout.strip()
        if expect_json:
            try:
                return json.dumps({"result": json.loads(raw)}, ensure_ascii=False)
            except json.JSONDecodeError:
                pass
        return json.dumps({"result": raw}, ensure_ascii=False)


def register(ctx) -> None:
    ctx.register_memory_provider(TesseraProvider())
    ctx.register_hook("pre_tool_call", _guard_tool_call)
