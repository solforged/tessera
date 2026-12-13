// omp extension backed directly by the Rust `tessera` binary (zero Node memory-wiki deps).
// Provides `wiki`, `wiki_capture`, and `tessera` tools, `/wiki` and `/tessera` commands,
// session-start `now.md` context injection, deduplicated lexical recall, and strict
// local-model taint protection for private areas.
import { spawnSync } from "node:child_process";
import type { ExtensionAPI, ExtensionContext } from "@oh-my-pi/pi-coding-agent";
import { type RecallEntry, renderRecall } from "./recall.ts";

type Model = ExtensionContext["model"];

const RECALL = "memory-wiki.recall";
const NOTE = "memory-wiki.note";
const TAINT = "memory-wiki.private";
const ROLES = [
  "default",
  "smol",
  "slow",
  "plan",
  "task",
  "tiny",
  "memory",
  "commit",
  "vision",
  "advisor",
  "widget",
  "image",
];
const DEFAULT_LOCAL_PROVIDERS = ["llama.cpp", "lm-studio", "ollama", "local"];
const OUTPUT_MAX = 30_000;
const ALLOWED_WHEN_WITHHELD =
  /^\/(model|models|modelpreset|wiki|tessera|new|clear|resume|exit|quit|settings)\b/;
const WITHHELD =
  "[tessera] This conversation holds private wiki content and has been withheld because the current model does not run on the user's machine. Switch back to a local model or start a new session.";

function clip(text: string): string {
  return text.length > OUTPUT_MAX
    ? `${text.slice(0, OUTPUT_MAX)}\n… output cut at ${OUTPUT_MAX} characters; narrow the query.`
    : text;
}

function isLoopbackUrl(url?: string): boolean {
  if (!url?.trim()) return false;
  try {
    const host = new URL(url).hostname.toLowerCase();
    return host === "localhost" || host === "[::1]" || host.startsWith("127.");
  } catch {
    return false;
  }
}

function isLocalModel(model: Model): boolean {
  if (!model || !DEFAULT_LOCAL_PROVIDERS.includes(model.provider)) return false;
  if (model.provider === "local") return true;
  if (/(^|[-:])cloud$/.test(model.id ?? "")) return false;
  return isLoopbackUrl((model as { baseUrl?: string }).baseUrl);
}

function runTessera(args: string[], opts: { stdin?: string; defaultOnly?: boolean } = {}): string {
  const env = { ...process.env };
  if (opts.defaultOnly) env.MEMORY_WIKI_DEFAULT_ONLY = "1";
  const res = spawnSync("tessera", args, {
    encoding: "utf8",
    input: opts.stdin,
    env,
    timeout: 15_000,
  });
  if (res.error) throw new Error(`could not run tessera: ${res.error.message}`);
  if (res.status !== 0) {
    throw new Error((res.stderr || res.stdout || `tessera exited with ${res.status}`).trim());
  }
  return res.stdout;
}

function runTesseraJson<T = unknown>(args: string[], opts: { stdin?: string; defaultOnly?: boolean } = {}): T {
  const out = runTessera(args, opts).trim();
  return JSON.parse(out) as T;
}

export default function tesseraExtension(pi: ExtensionAPI) {
  const z = pi.zod;

  let tainted = false;
  const recalled = new Map<string, string>();
  const unlockedHere = new Set<string>();

  pi.registerMessageRenderer(RECALL, (message, { expanded }) => {
    const entries = (message.details as { entries?: RecallEntry[] } | undefined)?.entries;
    return entries?.length ? renderRecall(entries, expanded) : undefined;
  });

  const name = (model: Model) => (model ? `${model.provider}/${model.id}` : "no model");
  const hostedRoles = (ctx: ExtensionContext) => {
    const hosted = isLocalModel(ctx.model) ? [] : [`this session: ${name(ctx.model)}`];
    for (const role of ROLES) {
      const m = ctx.models.resolve(`@${role}`);
      if (m && !isLocalModel(m)) hosted.push(`${role}: ${name(m)}`);
    }
    return hosted;
  };
  const allLocal = (ctx: ExtensionContext) => hostedRoles(ctx).length === 0;
  const refusal = (ctx: ExtensionContext) =>
    `Private wiki areas require the session and every configured model role to run on this machine. Hosted now: ${hostedRoles(ctx).join("; ") || name(ctx.model)}.`;

  function touchPrivate() {
    if (tainted) return;
    tainted = true;
    pi.appendEntry(TAINT, { tainted: true });
  }

  function say(text: string) {
    pi.sendMessage(
      {
        customType: NOTE,
        content: text,
        display: true,
        excludeFromContext: true,
        attribution: "agent",
      },
      { triggerTurn: false },
    );
  }

  function restore(_event: unknown, ctx: ExtensionContext) {
    tainted = false;
    recalled.clear();
    for (const entry of ctx.sessionManager.getBranch()) {
      if (entry.type === "custom" && (entry.customType === TAINT || entry.customType === "llm-wiki.private")) {
        tainted = (entry.data as { tainted?: boolean } | undefined)?.tainted === true;
      }
      if (entry.type === "custom_message" && (entry.customType === RECALL || entry.customType === "llm-wiki.recall")) {
        const details = entry.details as { ids?: string[]; revisions?: string[] } | undefined;
        details?.ids?.forEach((id, i) => recalled.set(id, details.revisions?.[i] ?? ""));
      }
    }
  }

  pi.on("session_start", restore);
  pi.on("session_switch", restore);
  pi.on("session_branch", restore);
  pi.on("session_tree", restore);
  pi.on("session_compact", () => recalled.clear());
  pi.on("session_clear", () => {
    recalled.clear();
    if (tainted) pi.appendEntry(TAINT, { tainted: false });
    tainted = false;
  });
  pi.on("session_shutdown", () => {
    for (const area of unlockedHere) {
      try {
        runTessera(["area", "lock", area]);
      } catch {
        // best-effort lock on shutdown
      }
    }
  });

  // --- Context injection & prompt recall ---

  pi.on("before_agent_start", (event, ctx) => {
    if (ctx.agent.kind === "sub") return;
    const defaultOnly = !allLocal(ctx);
    let nowText = "";
    try {
      const pages = runTesseraJson<Array<{ ref: string; text: string; area: string }>>(
        ["--direct", "wiki", "now", "--json"],
        { defaultOnly },
      );
      if (pages.length > 0) {
        nowText = [
          ...pages.map(
            (p) =>
              `Current context from the user's memory-wiki (${p.ref}), in their words. Live evidence and the user's instructions take precedence:\n\n${p.text}`,
          ),
          "Use the `wiki` tool to look up/read entries, `wiki_capture` to record durable knowledge drafts, and `tessera` for tasks, cards, sources, and agenda (pass `proposed: true` for unsolicited suggestions).",
        ].join("\n\n");
      }
    } catch {
      return;
    }

    const systemPrompt = nowText
      ? Array.isArray(event.systemPrompt)
        ? [...event.systemPrompt, nowText]
        : `${event.systemPrompt}\n\n${nowText}`
      : undefined;

    if (event.reason !== "prompt" || !event.prompt?.trim()) {
      return systemPrompt ? { systemPrompt } : undefined;
    }

    try {
      const hits = runTesseraJson<
        Array<{
          id: string;
          area: string;
          entry_type: string;
          title: string;
          description: string;
          status: string;
          tier: string;
          staleness: string;
          revision: string;
          path: string;
        }>
      >(["--direct", "wiki", "recall", "--json"], { stdin: event.prompt, defaultOnly });

      const fresh = hits.filter((h) => recalled.get(h.id) !== h.revision);
      if (fresh.length === 0) return systemPrompt ? { systemPrompt } : undefined;
      for (const h of fresh) recalled.set(h.id, h.revision);

      const recallEntries: RecallEntry[] = fresh.map((h) => ({
        id: h.id,
        title: h.title,
        type: h.entry_type,
        tier: h.tier,
        status: h.status,
        stale: h.staleness !== "fresh",
        description: h.description,
        path: h.path,
        area: h.area,
      }));
      const lines = fresh.map(
        (h) => `- ${h.title} (${h.entry_type}, ${h.tier}${h.status === "draft" ? ", draft" : ""}): ${h.description || "(no description)"} [${h.id}]`,
      );
      return {
        ...(systemPrompt ? { systemPrompt } : {}),
        message: {
          customType: RECALL,
          content: `Wiki entries for names in this prompt:\n${lines.join("\n")}`,
          display: true,
          attribution: "agent",
          details: {
            ids: fresh.map((h) => h.id),
            revisions: fresh.map((h) => h.revision),
            private: false,
            entries: recallEntries,
          },
        },
      };
    } catch {
      return systemPrompt ? { systemPrompt } : undefined;
    }
  });

  // --- Private-area taint protection ---

  pi.on("input", (event, ctx) => {
    if (!tainted || allLocal(ctx) || ALLOWED_WHEN_WITHHELD.test(event.text)) return;
    ctx.ui.notify(
      "This session holds private wiki content, and a hosted model role is active. Switch back to an all-local profile or start a new session.",
      "error",
    );
    return { handled: true };
  });

  pi.on("context", (_event, ctx) => {
    if (!tainted || isLocalModel(ctx.model)) return;
    return {
      messages: [
        {
          role: "user",
          content: [{ type: "text", text: WITHHELD }],
          attribution: "agent",
          timestamp: Date.now(),
        },
      ],
    };
  });

  // --- Tools ---

  pi.registerTool({
    name: "wiki",
    label: "Wiki",
    description:
      "Read the user's OKF memory-wiki (lookup, search, show, list, recent, now). `show` includes linked open tasks, linked card count, and backlinks.",
    parameters: z.object({
      op: z.enum(["lookup", "search", "show", "list", "recent", "now"]),
      query: z.string().optional(),
      id: z.string().optional(),
      type: z.string().optional(),
      area: z.string().optional(),
    }),
    approval: "read",
    async execute(_id, params, _signal, _onUpdate, ctx) {
      const area = params.area ?? "default";
      if (area !== "default" && !allLocal(ctx)) throw new Error(refusal(ctx));
      if (area !== "default") touchPrivate();
      const base = area === "default" ? [] : ["--direct", "--area", area];
      const q = (params.query ?? params.id ?? "").trim();
      let args: string[];
      if (params.op === "lookup") args = [...base, "wiki", "lookup", q];
      else if (params.op === "search") {
        args = [...base, "wiki", "search", ...(params.type ? ["--type", params.type] : []), ...q.split(/\s+/).filter(Boolean)];
      } else if (params.op === "show") args = [...base, "wiki", "show", q];
      else if (params.op === "list") args = [...base, "wiki", "list", ...(params.type ? ["--type", params.type] : [])];
      else if (params.op === "recent") args = [...base, "wiki", "recent"];
      else args = [...base, "wiki", "now"];
      const out = runTessera(args, { defaultOnly: area === "default" });
      return { content: [{ type: "text", text: clip(out.trim() || "(empty)") }], details: { private: area !== "default" } };
    },
  });

  pi.registerTool({
    name: "wiki_capture",
    label: "Wiki Capture",
    description: "Create or update an OKF wiki entry as a draft, deprecate one, or update now.md.",
    parameters: z.object({
      op: z.enum(["capture", "deprecate", "now"]).optional(),
      id: z.string().optional(),
      type: z.string().optional(),
      title: z.string().optional(),
      description: z.string().optional(),
      body: z.string().optional(),
      aliases: z.array(z.string()).optional(),
      tags: z.array(z.string()).optional(),
      sources: z.array(z.string()).optional(),
      replace_lists: z.boolean().optional(),
      stale_after: z.string().optional(),
      slug: z.string().optional(),
      superseded_by: z.string().optional(),
      area: z.string().optional(),
    }),
    approval: "write",
    async execute(_id, params, _signal, _onUpdate, ctx) {
      const area = params.area ?? "default";
      if (area !== "default" && !allLocal(ctx)) throw new Error(refusal(ctx));
      if (tainted && area === "default") {
        const ok = await ctx.ui.confirm(
          "Write to the default (unencrypted) wiki from a private session?",
          "Confirm this write contains nothing private.",
        );
        if (!ok) return { content: [{ type: "text", text: "Cancelled." }] };
      }
      const by = `omp/${(ctx.model?.id ?? "unknown").replace(/\s+/g, "-")}`;
      const base = area === "default" ? [] : ["--direct", "--area", area];
      const op = params.op ?? "capture";
      if (op === "now") {
        const args = [...base, "wiki", "now", "--set", ...(params.stale_after ? ["--stale-after", params.stale_after] : [])];
        const out = runTessera(args, { stdin: params.body ?? "", defaultOnly: area === "default" });
        return { content: [{ type: "text", text: out.trim() }] };
      }
      if (op === "deprecate") {
        if (!params.id) throw new Error("deprecate requires id");
        const args = [
          ...base,
          "wiki",
          "deprecate",
          params.id,
          "--by",
          by,
          ...(params.superseded_by ? ["--superseded-by", params.superseded_by] : []),
        ];
        const out = runTessera(args, { defaultOnly: area === "default" });
        return { content: [{ type: "text", text: out.trim() }] };
      }
      const args = [...base, "wiki", "capture", "--by", by];
      if (params.id) args.push("--id", params.id);
      if (params.type) args.push("--type", params.type);
      if (params.title) args.push("--title", params.title);
      if (params.description) args.push("--description", params.description);
      if (params.replace_lists) args.push("--replace-lists");
      if (params.stale_after) args.push("--stale-after", params.stale_after);
      if (params.slug) args.push("--slug", params.slug);
      for (const a of params.aliases ?? []) args.push("--alias", a);
      for (const t of params.tags ?? []) args.push("--tag", t);
      for (const s of params.sources ?? []) args.push("--source", s);
      if (params.body !== undefined) args.push("--body-file", "-");
      const out = runTessera(args, { stdin: params.body, defaultOnly: area === "default" });
      if (area !== "default") touchPrivate();
      return { content: [{ type: "text", text: out.trim() }] };
    },
  });

  pi.registerTool({
    name: "tessera",
    label: "Tessera",
    description:
      "Read or capture tasks, FSRS-6 study cards, reading sources, and agenda/triage status in Tessera. Pass proposed=true for speculative/unsolicited task or card suggestions.",
    parameters: z.object({
      op: z.enum(["status", "agenda", "task_ls", "task_add", "task_done", "card_add", "source_add", "triage_ls"]),
      title: z.string().optional(),
      id: z.string().optional(),
      project: z.string().optional(),
      priority: z.enum(["high", "medium", "low"]).optional(),
      front: z.string().optional(),
      back: z.string().optional(),
      cloze: z.string().optional(),
      bidirectional: z.boolean().optional(),
      deck: z.string().optional(),
      source: z.string().optional(),
      kind: z.string().optional(),
      url: z.string().optional(),
      file: z.string().optional(),
      proposed: z.boolean().optional(),
    }),
    approval: "write",
    async execute(_id, params, _signal, _onUpdate, ctx) {
      const by = `omp/${(ctx.model?.id ?? "unknown").replace(/\s+/g, "-")}`;
      let args: string[];
      if (params.op === "status") args = ["status"];
      else if (params.op === "agenda") args = ["agenda"];
      else if (params.op === "task_ls") args = ["task", "ls", ...(params.project ? ["--project", params.project] : [])];
      else if (params.op === "triage_ls") args = ["triage", "ls"];
      else if (params.op === "task_done") {
        if (!params.id) throw new Error("task_done requires id");
        args = ["task", "done", params.id, "--by", by];
      } else if (params.op === "task_add") {
        if (!params.title) throw new Error("task_add requires title");
        args = ["task", "add", params.title, "--by", by];
        if (params.project) args.push("--project", params.project);
        if (params.priority) args.push("--priority", params.priority);
        if (params.proposed) args.push("--proposed");
      } else if (params.op === "card_add") {
        args = ["card", "add", "--by", by];
        if (params.cloze) args.push("--cloze", params.cloze);
        else {
          if (!params.front || !params.back) throw new Error("card_add requires front+back or cloze");
          args.push("--front", params.front, "--back", params.back);
          if (params.bidirectional) args.push("--bidirectional");
        }
        if (params.deck) args.push("--deck", params.deck);
        if (params.source) args.push("--source", params.source);
        if (params.proposed) args.push("--proposed");
      } else {
        if (!params.title) throw new Error("source_add requires title");
        args = ["source", "add", "--title", params.title, "--by", by];
        if (params.kind) args.push("--kind", params.kind);
        if (params.url) args.push("--url", params.url);
        if (params.file) args.push("--file", params.file);
        if (params.proposed) args.push("--proposed");
      }
      const out = runTessera(args, { defaultOnly: true });
      return { content: [{ type: "text", text: clip(out.trim()) }] };
    },
  });

  // --- /wiki command ---

  pi.registerCommand("wiki", {
    description: "Wiki: status | lookup <name> | lint | unlock <area> | lock [area]",
    handler: async (args, ctx) => {
      const [action = "status", ...rest] = args.trim().split(/\s+/).filter(Boolean);
      const arg = rest.join(" ");
      try {
        if (action === "status") {
          say(runTessera(["status"]).trim());
        } else if (action === "lookup") {
          say(runTessera(["wiki", "lookup", arg]).trim());
        } else if (action === "lint") {
          say(runTessera(["wiki", "lint"]).trim());
        } else if (action === "unlock") {
          if (!allLocal(ctx)) throw new Error(refusal(ctx));
          const out = runTessera(["area", "unlock", arg]);
          unlockedHere.add(arg);
          ctx.ui.notify(out.trim(), "info");
        } else if (action === "lock") {
          const out = runTessera(arg ? ["area", "lock", arg] : ["area", "lock", "--all"]);
          if (arg) unlockedHere.delete(arg);
          else unlockedHere.clear();
          ctx.ui.notify(out.trim() || "Locked.", "info");
        } else {
          throw new Error(`unknown action "${action}"`);
        }
      } catch (err) {
        ctx.ui.notify(`wiki: ${(err as Error).message}`, "error");
      }
    },
  });
}
