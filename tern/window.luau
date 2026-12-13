--!strict
-- Tessera Tern window half: palette commands, quick-capture prompts, pickers, the
-- `tern-tessera:` link route used by host.luau's widget card, beside-pane `tessera show`,
-- and Carly tools (default space only).

local txt = require("./lib/text")

type Run = { ok: boolean, out: string, err: string }

type TaskRow = {
	id: string,
	title: string,
	status: string,
	scheduled: string?,
	deadline: string?,
	project: string?,
}

type EntrySummary = {
	id: string,
	entry_type: string,
	title: string,
	description: string,
	status: string,
	tier: string,
	staleness: string,
}

local HUB_TAB_NAME = "Tessera"
local QUICK_MS = 10000
local LIST_MS = 20000

local function tessera(args: { string }, timeoutMs: number, done: (run: Run, cx: WindowCx) -> ())
	local argv = { "tessera" }
	for _, arg in args do
		table.insert(argv, arg)
	end
	local opts: ProcessOptions = { timeout_ms = timeoutMs }
	local function finished(res: ProcessResult, cx: WindowCx?)
		if cx ~= nil then
			local run: Run = if res.status == 0
				then { ok = true, out = txt.trim(res.stdout), err = "" }
				else { ok = false, out = "", err = txt.failure(res) }
			done(run, cx)
		end
	end
	local startError: string? = nil
	xpcall(function()
		tern.process.run(argv, opts, finished)
	end, function(err: any)
		startError = txt.errorText(err)
	end)
	if startError ~= nil then
		local failed: Run = { ok = false, out = "", err = `could not start tessera: {startError}` }
		tern.timer(0, function(cx: WindowCx?)
			if cx ~= nil then
				done(failed, cx)
			end
		end)
	end
end

-- Local CLI commands run on the window's machine, so hide them on iOS and remote sessions.
-- Opening the hub or beside-pane views runs through layout on the session host everywhere.
local function unavailableReason(cx: WindowCx): string?
	if tern.runtime.os == "ios" then
		return "Local processes are not supported on iOS."
	end
	if cx.hosts:current().kind ~= "local" then
		return "This window shows a remote session; open the Tessera tab to act on the session host."
	end
	return nil
end

local function localAvailable(cx: WindowCx): boolean
	return unavailableReason(cx) == nil
end

local function localCommand(id: string, title: string, icon: string, run: (cx: WindowCx) -> ())
	tern.command({
		id = id,
		title = title,
		icon = icon,
		available = localAvailable,
		run = function(cx: WindowCx)
			local why = unavailableReason(cx)
			if why ~= nil then
				cx:toast("error", title, why)
				return
			end
			run(cx)
		end,
	})
end

local function decodeJson(text: string): any?
	local ok, decoded = pcall(tern.json.decode, text)
	return if ok and type(decoded) == "table" then decoded else nil
end

local function typedIn(pane: PaneInfo, prefix: string): boolean
	local running = pane.running
	if running == nil then
		return false
	end
	local line = txt.trim(running.line)
	return line == prefix or string.sub(line, 1, #prefix + 1) == prefix .. " "
end

-- Focuses the existing named Tessera tab, or opens one running `tessera open --tab <tab>`.
local function openHub(cx: WindowCx, tab: string)
	for _, info in cx.session:tabs() do
		if info.name == HUB_TAB_NAME then
			cx.layout:focus(info.pane)
			return
		end
	end
	for _, pane in cx.session:panes() do
		if typedIn(pane, "tessera open") then
			if pane.parked == true then
				cx.layout:unpark(pane.pane)
			else
				cx.layout:focus(pane.pane)
			end
			return
		end
	end
	local command = `tessera open --tab {tab}`
	local pane = cx.layout:new_tab({ command = command })
	if pane == nil then
		cx:toast("error", "Could not open Tessera", "Tern could not start a tab for it.")
		return
	end
	local tabInfo = cx.session:tab_of(pane)
	if tabInfo ~= nil then
		cx.layout:name_tab(tabInfo, HUB_TAB_NAME)
	end
end

-- Opens a focused `tessera show <id>` pane beside the focused pane (or in a new tab).
local function openShowBeside(cx: WindowCx, entryId: string)
	local command = `tessera show {txt.shellQuote(entryId)}`
	local focused = cx.session:focused()
	local pane: number? = nil
	if focused ~= nil then
		pane = cx.layout:split(focused, "right", { command = command })
	end
	if pane == nil then
		pane = cx.layout:new_tab({ command = command })
	end
	if pane == nil then
		cx:toast("error", `Could not open {entryId}`, "Tern could not start a pane for it.")
	end
end

-- ---- Always-available hub commands (desktop, remote, and mobile) ----

tern.command({
	id = "open",
	title = "Tessera: Open hub",
	icon = "open",
	run = function(cx: WindowCx)
		openHub(cx, "agenda")
	end,
})

tern.command({
	id = "agenda",
	title = "Tessera: Agenda",
	icon = "check",
	run = function(cx: WindowCx)
		openHub(cx, "agenda")
	end,
})

tern.command({
	id = "review",
	title = "Tessera: Start review",
	icon = "sparkle",
	run = function(cx: WindowCx)
		openHub(cx, "review")
	end,
})

tern.command({
	id = "wiki",
	title = "Tessera: Wiki",
	icon = "note",
	run = function(cx: WindowCx)
		openHub(cx, "wiki")
	end,
})

tern.command({
	id = "triage",
	title = "Tessera: Triage queue",
	icon = "inbox",
	run = function(cx: WindowCx)
		openHub(cx, "triage")
	end,
})

-- Link route used by host.luau's widget card buttons.
tern.route.link(function(link: LinkRequest, cx: WindowCx): RouteDecision?
	local tab = string.match(link.url, "^tern%-tessera:(%l+)$")
	if tab == "agenda" or tab == "review" or tab == "wiki" or tab == "triage" then
		openHub(cx, tab)
		return { handled = true }
	end
	return nil
end)

-- ---- Local quick-capture & control commands ----

localCommand("add-task", "Tessera: Add task…", "plus", function(cx: WindowCx)
	cx:prompt({
		placeholder = "Task title (optional @today, @fri, or @by next monday)",
		icon = "plus",
		action = "add",
	}):next(function(text: string?, _err: string?, fresh: WindowCx?)
		if text == nil or fresh == nil then
			return
		end
		local title = txt.trim(text)
		if title == "" then
			return
		end
		tessera({ "task", "add", "--json", "--", title }, QUICK_MS, function(run, doneCx)
			if not run.ok then
				doneCx:toast("error", "Could not add task", run.err)
				return
			end
			local task = decodeJson(run.out)
			local label = if task ~= nil and type(task.title) == "string" then task.title else title
			doneCx:toast("success", `Added task: {label}`)
		end)
	end)
end)

localCommand("add-card", "Tessera: Add card…", "sparkle", function(cx: WindowCx)
	cx:prompt({
		placeholder = "Front :: Back  |  Front <> Back (bidir)  |  {{c1::cloze}} text",
		icon = "sparkle",
		action = "add",
	}):next(function(text: string?, _err: string?, fresh: WindowCx?)
		if text == nil or fresh == nil then
			return
		end
		local input = txt.trim(text)
		if input == "" then
			return
		end

		local function submitCard(args: { string })
			tessera(args, QUICK_MS, function(run, doneCx)
				if not run.ok then
					doneCx:toast("error", "Could not add card", run.err)
					return
				end
				doneCx:toast("success", "Added card to review deck")
			end)
		end

		if string.find(input, "{{c%d+::") ~= nil then
			submitCard({ "card", "add", "--cloze", input, "--json" })
			return
		end

		local biFront, biBack = string.match(input, "^(.-)%s*<>%s*(.+)$")
		if biFront ~= nil and biBack ~= nil then
			submitCard({ "card", "add", "--front", txt.trim(biFront), "--back", txt.trim(biBack), "--bidirectional", "--json" })
			return
		end

		local front, back = string.match(input, "^(.-)%s*::%s*(.+)$")
		if front ~= nil and back ~= nil then
			submitCard({ "card", "add", "--front", txt.trim(front), "--back", txt.trim(back), "--json" })
			return
		end

		-- No inline delimiter: ask for the back on a second prompt.
		fresh:prompt({
			placeholder = `Back for “{txt.truncate(input, 40)}”`,
			icon = "sparkle",
			action = "add",
		}):next(function(backText: string?, _err2: string?, backCx: WindowCx?)
			if backText == nil or backCx == nil then
				return
			end
			local trimmedBack = txt.trim(backText)
			if trimmedBack == "" then
				return
			end
			submitCard({ "card", "add", "--front", input, "--back", trimmedBack, "--json" })
		end)
	end)
end)

localCommand("clock-in", "Tessera: Clock in…", "play", function(_cx: WindowCx)
	tessera({ "task", "ls", "--json" }, LIST_MS, function(run, fresh)
		if not run.ok then
			fresh:toast("error", "Clock in", run.err)
			return
		end
		local tasks = decodeJson(run.out) :: { TaskRow }?
		if tasks == nil then
			fresh:toast("error", "Clock in", "tessera did not print a task list.")
			return
		end
		if #tasks == 0 then
			fresh:toast("info", "No open tasks to clock into")
			return
		end
		local items: { PickItem } = table.create(#tasks)
		for i, task in tasks do
			local parts: { string } = { task.status }
			if task.scheduled ~= nil then
				table.insert(parts, `@{task.scheduled}`)
			end
			if task.deadline ~= nil then
				table.insert(parts, `due {task.deadline}`)
			end
			if task.project ~= nil then
				table.insert(parts, task.project)
			end
			items[i] = {
				label = task.title,
				detail = table.concat(parts, " · "),
				task = task,
			}
		end
		fresh:pick({
			items = items,
			placeholder = `Clock into {txt.plural(#tasks, "open task")}`,
			icon = "play",
			action = "start",
		}):next(function(item: PickItem?, _err: string?, pickedCx: WindowCx?)
			if item == nil or pickedCx == nil then
				return
			end
			local task = item.task :: TaskRow
			tessera({ "task", "clock", "start", "--", task.id }, QUICK_MS, function(startRun, doneCx)
				if startRun.ok then
					doneCx:toast("success", `Clock started: {task.title}`)
				else
					doneCx:toast("error", "Could not start clock", startRun.err)
				end
			end)
		end)
	end)
end)

localCommand("stop-clock", "Tessera: Stop clock", "stop", function(_cx: WindowCx)
	tessera({ "task", "clock", "stop" }, QUICK_MS, function(run, fresh)
		if run.ok then
			fresh:toast("success", if run.out ~= "" then run.out else "Clock stopped")
		else
			fresh:toast("error", "Stop clock", run.err)
		end
	end)
end)

localCommand("lookup", "Tessera: Look up…", "search", function(_cx: WindowCx)
	tessera({ "wiki", "list", "--json" }, LIST_MS, function(run, fresh)
		if not run.ok then
			fresh:toast("error", "Look up", run.err)
			return
		end
		local entries = decodeJson(run.out) :: { EntrySummary }?
		if entries == nil then
			fresh:toast("error", "Look up", "tessera did not print a wiki list.")
			return
		end
		if #entries == 0 then
			fresh:toast("info", "No wiki entries indexed")
			return
		end
		local items: { PickItem } = table.create(#entries)
		for i, entry in entries do
			local meta: { string } = { entry.entry_type, entry.status }
			if entry.description ~= "" then
				table.insert(meta, entry.description)
			end
			items[i] = {
				label = entry.title,
				detail = table.concat(meta, " · "),
				entryId = entry.id,
			}
		end
		fresh:pick({
			items = items,
			placeholder = `Look up {txt.plural(#entries, "entry")}`,
			icon = "search",
			action = "show",
		}):next(function(item: PickItem?, _err: string?, pickedCx: WindowCx?)
			if item ~= nil and pickedCx ~= nil then
				openShowBeside(pickedCx, item.entryId :: string)
			end
		end)
	end)
end)

-- Window-only gated private area commands: private entries never enter host blocks,
-- the persistent TSP hub, or Carly tools.
type AreaStateRow = {
	name: string,
	backend: string,
	mountpoint: string,
	exists: boolean,
	mounted: boolean,
}

local UNLOCK_MS = 120000

localCommand("lookup-private", "Tessera: Look up private…", "lock", function(_cx: WindowCx)
	tessera({ "area", "status", "--json" }, QUICK_MS, function(run, fresh)
		if not run.ok then
			fresh:toast("error", "Could not check private areas.")
			return
		end
		local areas = decodeJson(run.out) :: { AreaStateRow }?
		if areas == nil then
			fresh:toast("error", "Could not read private area states.")
			return
		end
		local unlocked: { AreaStateRow } = {}
		for _, a in areas do
			if a.mounted then
				table.insert(unlocked, a)
			end
		end
		if #unlocked == 0 then
			fresh:toast("info", "No private area is unlocked.", "Run Tessera: Unlock private area… first.")
			return
		end
		local chosenArea = unlocked[1]
		local function pickEntryIn(area: AreaStateRow, pickCx: WindowCx)
			tessera({ "--direct", "--area", area.name, "wiki", "list", "--json" }, LIST_MS, function(lrun, lcx)
				if not lrun.ok then
					lcx:toast("error", "Could not list private entries.")
					return
				end
				local entries = decodeJson(lrun.out) :: { EntrySummary }?
				if entries == nil or #entries == 0 then
					lcx:toast("info", `No entries in {area.name}.`)
					return
				end
				local items: { PickItem } = table.create(#entries)
				for i, entry in entries do
					local meta: { string } = { area.name, entry.entry_type, entry.status }
					if entry.description ~= "" then
						table.insert(meta, entry.description)
					end
					items[i] = {
						label = entry.title,
						detail = table.concat(meta, " · "),
						path = `{area.mountpoint}/{entry.id}.md`,
					}
				end
				lcx:pick({
					items = items,
					placeholder = `Private entries ({area.name})`,
					icon = "lock",
					action = "open",
				}):next(function(item: PickItem?, _err: string?, openCx: WindowCx?)
					if item ~= nil and openCx ~= nil then
						openCx:open(item.path :: string, "preview")
					end
				end)
			end)
		end
		if #unlocked == 1 then
			pickEntryIn(chosenArea, fresh)
		else
			local areaItems: { PickItem } = table.create(#unlocked)
			for i, a in unlocked do
				areaItems[i] = { label = a.name, detail = a.backend, area = a }
			end
			fresh:pick({
				items = areaItems,
				placeholder = "Choose unlocked private area",
				icon = "lock",
				action = "open",
			}):next(function(item: PickItem?, _err: string?, nextCx: WindowCx?)
				if item ~= nil and nextCx ~= nil then
					pickEntryIn(item.area :: AreaStateRow, nextCx)
				end
			end)
		end
	end)
end)

localCommand("unlock-area", "Tessera: Unlock private area…", "lock", function(_cx: WindowCx)
	tessera({ "area", "status", "--json" }, QUICK_MS, function(run, fresh)
		if not run.ok then
			fresh:toast("error", "Could not check private areas.")
			return
		end
		local areas = decodeJson(run.out) :: { AreaStateRow }?
		if areas == nil then
			return
		end
		local items: { PickItem } = {}
		for _, a in areas do
			if a.exists and not a.mounted then
				table.insert(items, { label = a.name, detail = a.backend })
			end
		end
		if #items == 0 then
			fresh:toast("info", "No locked private areas to unlock.")
			return
		end
		fresh:pick({
			items = items,
			placeholder = "Unlock a private area",
			icon = "lock",
			action = "unlock",
		}):next(function(item: PickItem?, _err: string?, _nextCx: WindowCx?)
			if item == nil then
				return
			end
			tessera({ "area", "unlock", "--", item.label }, UNLOCK_MS, function(urun, doneCx)
				if urun.ok then
					doneCx:toast("success", if urun.out ~= "" then urun.out else `Unlocked {item.label}`)
				else
					doneCx:toast("error", "Could not unlock private area", urun.err)
				end
			end)
		end)
	end)
end)

localCommand("lock-areas", "Tessera: Lock private areas", "lock", function(_cx: WindowCx)
	tessera({ "area", "lock", "--all" }, QUICK_MS, function(run, fresh)
		if run.ok then
			fresh:toast("success", if run.out ~= "" then run.out else "Locked private areas")
		else
			fresh:toast("error", "Could not lock private areas.")
		end
	end)
end)

-- ---- Carly exports (desktop only, default space only) ----

if tern.carly then
	local function localHere(cx: WindowCx, call: ExportCall): boolean
		local why = unavailableReason(cx)
		if why ~= nil then
			call:fail(why)
		end
		return why == nil
	end

	local function runJsonCall(args: { string }, timeoutMs: number, call: ExportCall)
		tessera(args, timeoutMs, function(run)
			if not run.ok then
				call:fail(run.err)
				return
			end
			local decoded = decodeJson(run.out)
			if decoded == nil then
				call:fail("unreadable JSON answer from tessera")
				return
			end
			call:reply(decoded)
		end)
		return call:wait(timeoutMs + 2000)
	end

	tern.carly.export("status", {
		sig = "() -> {[string]: any}",
		doc = "Current Tessera counts (wiki entries, sources, open/overdue/today tasks, due FSRS cards, triage queue, and active work clock) in the default space.",
	}, function(cx: WindowCx, call: ExportCall)
		if not localHere(cx, call) then
			return
		end
		return runJsonCall({ "status", "--json" }, QUICK_MS, call)
	end)

	tern.carly.export("agenda", {
		sig = "(date: string?) -> {[string]: any}",
		doc = "Tasks grouped into overdue, today, upcoming (7d), unplanned, and done_today for the given civil/natural date (default today) in the default space.",
	}, function(date: any, cx: WindowCx, call: ExportCall)
		if not localHere(cx, call) then
			return
		end
		local args = { "agenda", "--json" }
		if type(date) == "string" and txt.trim(date) ~= "" then
			table.insert(args, "--")
			table.insert(args, txt.trim(date))
		end
		return runJsonCall(args, QUICK_MS, call)
	end)

	tern.carly.export("tasks", {
		sig = "(query: string?) -> {{[string]: any}}",
		doc = "List open tasks in the default space, optionally filtered by a substring query.",
	}, function(query: any, cx: WindowCx, call: ExportCall)
		if not localHere(cx, call) then
			return
		end
		local args = { "task", "ls", "--json" }
		if type(query) == "string" and txt.trim(query) ~= "" then
			table.insert(args, "--")
			table.insert(args, txt.trim(query))
		end
		return runJsonCall(args, LIST_MS, call)
	end)

	tern.carly.export("lookup", {
		sig = "(name: string) -> {{[string]: any}}",
		doc = "Look up an unfamiliar name, project, or term against titles and aliases in the default wiki.",
	}, function(name: any, cx: WindowCx, call: ExportCall)
		if not localHere(cx, call) then
			return
		end
		if type(name) ~= "string" or txt.trim(name) == "" then
			call:fail("Pass a nonempty lookup name.")
			return
		end
		return runJsonCall({ "wiki", "lookup", "--json", "--", txt.trim(name) }, QUICK_MS, call)
	end)

	tern.carly.export("search", {
		sig = "(query: string) -> {{[string]: any}}",
		doc = "Full-text search across default-space wiki entries and sources.",
	}, function(query: any, cx: WindowCx, call: ExportCall)
		if not localHere(cx, call) then
			return
		end
		if type(query) ~= "string" or txt.trim(query) == "" then
			call:fail("Pass a nonempty search query.")
			return
		end
		return runJsonCall({ "wiki", "search", "--json", "--", txt.trim(query) }, QUICK_MS, call)
	end)

	tern.carly.export("show", {
		sig = "(id: string) -> {[string]: any}",
		doc = "Read a default-space wiki entry or source by ID along with its backlinks, open tasks, and linked card count.",
	}, function(id: any, cx: WindowCx, call: ExportCall)
		if not localHere(cx, call) then
			return
		end
		if type(id) ~= "string" or txt.trim(id) == "" then
			call:fail("Pass a nonempty entry ID.")
			return
		end
		return runJsonCall({ "wiki", "show", "--json", "--", txt.trim(id) }, QUICK_MS, call)
	end)

	tern.carly.export("add_task", {
		sig = "(title: string, proposed: boolean?) -> {[string]: any}",
		doc = "Add a task to the default space. Supports trailing @date or @by date shorthand. Set proposed=true for speculative/unsolicited suggestions so they wait in Triage; omit or pass false when the user explicitly asked to add the task.",
	}, function(title: any, proposed: any, cx: WindowCx, call: ExportCall)
		if not localHere(cx, call) then
			return
		end
		if type(title) ~= "string" or txt.trim(title) == "" then
			call:fail("Pass a nonempty task title.")
			return
		end
		local args = { "task", "add", "--json", "--by", "carly" }
		if proposed == true then
			table.insert(args, "--proposed")
		end
		table.insert(args, "--")
		table.insert(args, txt.trim(title))
		return runJsonCall(args, QUICK_MS, call)
	end)

	tern.carly.export("add_card", {
		sig = "(front: string, back: string, deck: string?, proposed: boolean?) -> {[string]: any}",
		doc = "Add an FSRS study card to the default space. Set proposed=true for ambient/unsolicited suggestions so they wait in Triage; omit or pass false when the user explicitly asked to add the card.",
	}, function(front: any, back: any, deck: any, proposed: any, cx: WindowCx, call: ExportCall)
		if not localHere(cx, call) then
			return
		end
		if type(front) ~= "string" or txt.trim(front) == "" or type(back) ~= "string" or txt.trim(back) == "" then
			call:fail("Pass nonempty front and back strings.")
			return
		end
		local args = { "card", "add", "--front", txt.trim(front), "--back", txt.trim(back), "--by", "carly", "--json" }
		if type(deck) == "string" and txt.trim(deck) ~= "" then
			table.insert(args, "--deck")
			table.insert(args, txt.trim(deck))
		end
		if proposed == true then
			table.insert(args, "--proposed")
		end
		return runJsonCall(args, QUICK_MS, call)
	end)

	tern.carly.context(function()
		return 'The user uses Tessera for tasks, FSRS study cards, work clocking, and OKF wiki knowledge. Use plugins.tessera.status(), agenda(), tasks(), lookup(), search(), show(), add_task(), and add_card() (pass proposed=true for unsolicited suggestions).'
	end)
end
