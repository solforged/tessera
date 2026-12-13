--!strict
-- Pure text, time, and process error helpers shared by host.luau and window.luau.

local text = {}

-- `m:ss`, or `h:mm:ss` from an hour up.
function text.duration(ms: number): string
	local total = math.floor(math.max(ms, 0) / 1000)
	local hours = math.floor(total / 3600)
	local mins = math.floor((total % 3600) / 60)
	local secs = total % 60
	if hours > 0 then
		return string.format("%d:%02d:%02d", hours, mins, secs)
	end
	return string.format("%d:%02d", mins, secs)
end

function text.plural(count: number, noun: string): string
	return if count == 1 then `{count} {noun}` else `{count} {noun}s`
end

function text.trim(s: string): string
	local trimmed = string.gsub(s, "^%s+", "")
	trimmed = string.gsub(trimmed, "%s+$", "")
	return trimmed
end

-- Cuts to `maxChars` characters, ellipsis included, never inside a UTF-8 sequence.
function text.truncate(s: string, maxChars: number): string
	local count, bad = utf8.len(s)
	if count == nil then
		s = string.sub(s, 1, (bad :: number) - 1)
		count = utf8.len(s)
	end
	if (count :: number) <= maxChars then
		return s
	end
	local firstCut = utf8.offset(s, maxChars) :: number
	return (string.gsub(string.sub(s, 1, firstCut - 1), "%s+$", "")) .. "…"
end

-- The last non-empty stderr line without a leading `error: ` prefix.
function text.lastLine(stderr: string): string
	local last = ""
	for line in string.gmatch(stderr, "[^\r\n]+") do
		last = line
	end
	return text.trim((string.gsub(last, "^error:%s*", "")))
end

function text.failure(res: ProcessResult): string
	if res.timed_out then
		return "tessera timed out"
	end
	local line = text.lastLine(res.stderr)
	if line == "" then
		return `tessera exited with status {res.status}`
	end
	return line
end

function text.errorText(err: any): string
	return (string.gsub(tostring(err), "^runtime error: ", ""))
end

-- Single-quote shell escaping for POSIX shells launched via layout commands.
function text.shellQuote(arg: string): string
	return "'" .. (string.gsub(arg, "'", "'\\''")) .. "'"
end

return text
