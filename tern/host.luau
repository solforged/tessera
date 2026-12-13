--!strict
-- Tessera Tern host half.
--
-- Keeps one `tessera events --jsonl` stream open and drives the `tessera/status` chrome
-- widget from it. Nothing ticks while no work clock is running; a timer ticks once a second
-- only while a task work session is active. Interactive surfaces are TSP binaries opened by
-- window.luau.

local txt = require("./lib/text")

type Link = "connecting" | "live" | "offline"

type ActiveWork = {
	sessionId: string,
	taskId: string,
	taskTitle: string,
	startedAtMs: number,
	note: string,
}

type Snapshot = {
	entries: number,
	sources: number,
	wikiDrafts: number,
	staleEntries: number,
	tasksOpen: number,
	tasksOverdue: number,
	tasksToday: number,
	tasksProposed: number,
	cardsUnitsActive: number,
	cardsDueReview: number,
	cardsDueNew: number,
	cardsProposed: number,
	triageTotal: number,
	activeWork: ActiveWork?,
}

local WIDGET_ID = "status"
local INITIAL_BACKOFF_MS = 1000
local MAX_BACKOFF_MS = 10000
local BAR_TEXT_MAX = 48
local CARD_TEXT_MAX = 180

local link: Link = "connecting"
local lastFailure: string? = nil
local snapshot: Snapshot? = nil
local eventChild: Child? = nil
local lastStderr = ""
local warnedStderr = ""
local reconnectTimer: TimerHandle? = nil
local tickTimer: TimerHandle? = nil
local reconnectDelayMs = INITIAL_BACKOFF_MS
local unloading = false

-- Wall-clock calibration against monotonic `tern.now()` (same bracket technique as Clio).
local offsetLoMs = -math.huge
local offsetHiMs = math.huge

local function sampleClock()
	local mono = tern.now()
	local floorMs = os.time() * 1000
	local lo, hi = floorMs - mono, floorMs + 1000 - mono
	if lo >= offsetHiMs or hi <= offsetLoMs then
		offsetLoMs, offsetHiMs = lo, hi
	else
		offsetLoMs, offsetHiMs = math.max(offsetLoMs, lo), math.min(offsetHiMs, hi)
	end
end

local function wallNowMs(): number
	return tern.now() + (offsetLoMs + offsetHiMs) / 2
end

local function calibrateClock(readingsLeft: number)
	sampleClock()
	if readingsLeft > 0 then
		tern.timer(125, function()
			calibrateClock(readingsLeft - 1)
		end)
	end
end

local function str(value: any): string
	return if type(value) == "string" then value else ""
end

local function num(value: any, fallback: number): number
	return if type(value) == "number" then value else fallback
end

local function parseActiveWork(raw: any): ActiveWork?
	if type(raw) ~= "table" or type(raw.task_id) ~= "string" or type(raw.started_at_ms) ~= "number" then
		return nil
	end
	local title = str(raw.task_title)
	if title == "" then
		title = raw.task_id
	end
	return {
		sessionId = str(raw.session_id),
		taskId = raw.task_id,
		taskTitle = title,
		startedAtMs = raw.started_at_ms,
		note = str(raw.note),
	}
end

local function parseSnapshot(raw: any): Snapshot?
	if type(raw) ~= "table" then
		return nil
	end
	return {
		entries = num(raw.entries, 0),
		sources = num(raw.sources, 0),
		wikiDrafts = num(raw.wiki_drafts, 0),
		staleEntries = num(raw.stale_entries, 0),
		tasksOpen = num(raw.tasks_open, 0),
		tasksOverdue = num(raw.tasks_overdue, 0),
		tasksToday = num(raw.tasks_today, 0),
		tasksProposed = num(raw.tasks_proposed, 0),
		cardsUnitsActive = num(raw.cards_units_active, 0),
		cardsDueReview = num(raw.cards_due_review, 0),
		cardsDueNew = num(raw.cards_due_new, 0),
		cardsProposed = num(raw.cards_proposed, 0),
		triageTotal = num(raw.triage_total, 0),
		activeWork = parseActiveWork(raw.active_work),
	}
end

local function elapsedMs(work: ActiveWork): number
	return math.max(0, wallNowMs() - work.startedAtMs)
end

local function runTessera(args: { string }, done: (res: ProcessResult) -> ())
	local argv = { "tessera" }
	for _, arg in args do
		table.insert(argv, arg)
	end
	local opts: ProcessOptions = { timeout_ms = 8000 }
	local startError: string? = nil
	xpcall(function()
		tern.process.run(argv, opts, done)
	end, function(err: any)
		startError = txt.errorText(err)
	end)
	if startError ~= nil then
		tern.log.warn("could not run tessera:", startError)
		done({ status = -1, stdout = "", stderr = startError, timed_out = false })
	end
end

local function stopTick()
	if tickTimer then
		tickTimer:cancel()
		tickTimer = nil
	end
end

-- Ticks once per second only while a work clock is active, landing right after each whole second.
local function startTick()
	stopTick()
	local snap = snapshot
	if unloading or link ~= "live" or snap == nil or snap.activeWork == nil then
		return
	end
	local delayMs = math.max(20, math.floor(1010 - elapsedMs(snap.activeWork) % 1000))
	tickTimer = tern.timer(delayMs, function()
		tickTimer = nil
		sampleClock()
		tern.chrome.refresh()
		startTick()
	end)
end

local function adopt(snap: Snapshot)
	snapshot = snap
	sampleClock()
	startTick()
	tern.chrome.refresh()
end

local connectEventStream: () -> ()

local function scheduleReconnect()
	local delayMs = reconnectDelayMs
	reconnectDelayMs = math.min(delayMs * 2, MAX_BACKOFF_MS)
	reconnectTimer = tern.timer(delayMs, function()
		reconnectTimer = nil
		connectEventStream()
	end)
end

local function goOffline(why: string)
	local repeated = why == lastFailure
	link = "offline"
	lastFailure = why
	snapshot = nil
	stopTick()
	if repeated then
		tern.log.debug("tessera event stream is still down:", why)
	else
		tern.log.warn("tessera event stream is down:", why)
	end
	tern.chrome.refresh()
	scheduleReconnect()
end

local function markLive()
	if link == "live" then
		return
	end
	link = "live"
	lastFailure = nil
	warnedStderr = ""
	reconnectDelayMs = INITIAL_BACKOFF_MS
	tern.chrome.refresh()
end

local function onEventLine(line: string)
	if line == "" then
		return
	end
	local ok, ev = pcall(tern.json.decode, line)
	if not ok or type(ev) ~= "table" then
		tern.log.warn("tessera events: unreadable line:", txt.truncate(line, 120))
		return
	end
	if ev.event == "snapshot" then
		local snap = parseSnapshot(ev.counts)
		if snap == nil then
			tern.log.warn("tessera events: unreadable snapshot")
			return
		end
		markLive()
		adopt(snap)
	elseif ev.event == "error" then
		markLive()
		tern.log.warn("tessera daemon error:", str(ev.message))
	end
end

connectEventStream = function()
	if unloading or eventChild ~= nil then
		return
	end
	link = "connecting"
	lastStderr = ""
	tern.chrome.refresh()
	local opts: SpawnOptions = {
		split = "lines",
		stdout = onEventLine,
		stderr = function(line: string)
			if line == "" then
				return
			end
			lastStderr = txt.lastLine(line)
			if line == warnedStderr then
				tern.log.debug("tessera events:", line)
			else
				warnedStderr = line
				tern.log.warn("tessera events:", line)
			end
		end,
		exit = function(res: SpawnExit)
			eventChild = nil
			if unloading then
				return
			end
			if lastStderr ~= "" then
				goOffline(txt.truncate(lastStderr, CARD_TEXT_MAX))
			elseif res.status == 0 then
				goOffline("The Tessera daemon closed the connection.")
			else
				goOffline(`tessera events exited with status {res.status}`)
			end
		end,
	}
	local ok, childOrErr = pcall(tern.process.spawn, { "tessera", "events", "--jsonl" }, opts)
	if ok then
		eventChild = childOrErr
	else
		goOffline(`could not start tessera: {txt.errorText(childOrErr)}`)
	end
end

local function reconnectNow()
	if link ~= "offline" then
		return
	end
	if reconnectTimer then
		reconnectTimer:cancel()
		reconnectTimer = nil
	end
	reconnectDelayMs = INITIAL_BACKOFF_MS
	connectEventStream()
end

local function button(id: string, label: string): WidgetCardButton
	return { id = id, label = label }
end

local function connectingView(): WidgetView
	return {
		text = "Tessera",
		tone = "muted",
		card = { { id = "status", label = "Status", text = "Connecting…", tone = "muted" } },
	}
end

local function offlineView(why: string, retrying: boolean): WidgetView
	local status: WidgetCardRow = {
		id = "status",
		label = "Status",
		text = if retrying then "Reconnecting…" else "Disconnected",
		tone = "error",
	}
	if not retrying then
		status.actions = { button("retry", "Retry") }
	end
	local reason: WidgetCardRow = { id = "reason", label = "Reason", text = why, tone = "muted" }
	return { text = "Tessera offline", icon = "warn", tone = "error", card = { status, reason } }
end

local function liveView(snap: Snapshot): WidgetView
	local todayTotal = snap.tasksOverdue + snap.tasksToday
	local dueTotal = snap.cardsDueReview + snap.cardsDueNew

	local rows: { WidgetCardRow } = {}

	local work = snap.activeWork
	if work ~= nil then
		local clockText = `{txt.duration(elapsedMs(work))} · {txt.truncate(work.taskTitle, CARD_TEXT_MAX - 16)}`
		table.insert(rows, {
			id = "clock",
			label = "Clock",
			text = clockText,
			tone = "accent",
			actions = { button("stop_clock", "Stop"), button("done_clocked", "Done") },
		})
	end

	local agendaText = if snap.tasksOverdue > 0
		then `{snap.tasksToday} today · {snap.tasksOverdue} overdue ({snap.tasksOpen} open)`
		else `{snap.tasksToday} today · {snap.tasksOpen} open`
	table.insert(rows, {
		id = "agenda",
		label = "Agenda",
		text = agendaText,
		tone = if snap.tasksOverdue > 0 then "warn" else nil,
		actions = { button("open_agenda", "Open Agenda") },
	})

	local reviewText = if dueTotal > 0
		then `{snap.cardsDueReview} review · {snap.cardsDueNew} new`
		else `All caught up ({snap.cardsUnitsActive} active)`
	table.insert(rows, {
		id = "review",
		label = "Review",
		text = reviewText,
		tone = if dueTotal > 0 then "accent" else "muted",
		actions = { button("open_review", if dueTotal > 0 then "Start review" else "Decks") },
	})

	local triageText = if snap.triageTotal > 0
		then `{txt.plural(snap.triageTotal, "item")} waiting`
		else "Clear"
	table.insert(rows, {
		id = "triage",
		label = "Triage",
		text = triageText,
		tone = if snap.triageTotal > 0 then "warn" else "muted",
		actions = { button("open_triage", "Triage") },
	})

	table.insert(rows, {
		id = "wiki",
		label = "Wiki",
		text = `{txt.plural(snap.entries, "entry")} · {txt.plural(snap.sources, "source")}`,
		tone = "muted",
		actions = { button("open_wiki", "Open Wiki") },
	})

	if work ~= nil then
		local barText = `{txt.duration(elapsedMs(work))} · {work.taskTitle}`
		return {
			text = txt.truncate(barText, BAR_TEXT_MAX),
			icon = "play",
			tone = "accent",
			card = rows,
		}
	end

	local parts: { string } = {}
	if todayTotal > 0 then
		table.insert(parts, `{todayTotal} today`)
	end
	if dueTotal > 0 then
		table.insert(parts, `{dueTotal} due`)
	end
	if snap.triageTotal > 0 then
		table.insert(parts, `{snap.triageTotal} triage`)
	end

	if #parts == 0 then
		return {
			text = "Tessera",
			icon = "note",
			tone = "muted",
			card = rows,
		}
	end

	local tone = if snap.tasksOverdue > 0 then "warn" else "accent"
	return {
		text = txt.truncate(table.concat(parts, " · "), BAR_TEXT_MAX),
		icon = "note",
		tone = tone,
		card = rows,
	}
end

local function currentView(): WidgetView
	local snap = snapshot
	if link == "live" and snap ~= nil then
		return liveView(snap)
	end
	local why = lastFailure
	if why ~= nil then
		return offlineView(why, link == "connecting")
	end
	return connectingView()
end

local styles: { WidgetStyle } = { "text" }
local widget: WidgetSpec = {
	name = "Tessera status",
	description = "Live work clock, today's tasks, due FSRS cards, and triage counts from Tessera",
	icon = "note",
	styles = styles,
	render = function(_pane): WidgetView?
		return currentView()
	end,
}
tern.chrome.widget(WIDGET_ID, widget)

local function perform(cx: EffectCx, what: string, args: { string })
	runTessera(args, function(res)
		if res.status ~= 0 then
			cx:toast("error", `Could not {what}`, txt.truncate(txt.failure(res), CARD_TEXT_MAX))
		end
	end)
end

tern.on("widget_action", function(ev: WidgetActionEvent, cx: EffectCx): boolean
	if ev.widget ~= WIDGET_ID then
		return false
	end
	local act = ev.act
	if act == "stop_clock" then
		perform(cx, "stop the work clock", { "task", "clock", "stop" })
	elseif act == "done_clocked" then
		local work = if snapshot ~= nil then snapshot.activeWork else nil
		if work == nil then
			cx:toast("info", "No work clock is running")
		else
			perform(cx, "complete the active task", { "task", "done", "--stop-clock", "--", work.taskId })
		end
	elseif act == "open_agenda" then
		cx:open("tern-tessera:agenda")
	elseif act == "open_review" then
		cx:open("tern-tessera:review")
	elseif act == "open_wiki" then
		cx:open("tern-tessera:wiki")
	elseif act == "open_triage" then
		cx:open("tern-tessera:triage")
	elseif act == "retry" then
		reconnectNow()
	else
		return false
	end
	return true
end)

tern.on("unload", function(_cx: EffectCx)
	unloading = true
	stopTick()
	if reconnectTimer then
		reconnectTimer:cancel()
		reconnectTimer = nil
	end
	if eventChild then
		eventChild:kill("terminate")
		eventChild = nil
	end
end)

calibrateClock(9)
connectEventStream()
