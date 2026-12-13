//! Multi-harness transcript harvester (`pi`, `omp`, `claude`, `agy`) and dream state store.
//! Strips tool outputs/thinking/images, redacts secrets, drops tainted or excluded sessions,
//! and packs a bounded per-project round-robin digest.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jiff::Timestamp;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{AppConfig, expand_tilde, shared_wiki_cache_dir};
use crate::error::Result;
use crate::hooks::{hook_cache_dir, load_hook_session};
use crate::policy::{PrivateGuardCtx, private_reference, scrub_secrets};

pub const DREAM_MARKER: &str = "<!-- memory-wiki-dream -->";
pub const DEFAULT_LOOKBACK_DAYS: f64 = 7.0;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_USER_CHARS: usize = 1200;
const MAX_ASSISTANT_CHARS: usize = 1500;
const MAX_CODE_BLOCK_CHARS: usize = 500;
const MAX_RUN_HISTORY: usize = 20;

const TAINT_TYPES: &[&str] = &["memory-private", "memory-wiki.private", "llm-wiki.private"];

static TRIVIAL_USER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(ok|okay|k|yes|y|no|n|yep|nope|thanks|thank you|thx|ty|cool|nice|sure|got it|sounds good|lgtm|continue|go ahead|do it)[.!?]*$")
        .expect("valid trivial regex")
});
static CODE_BLOCK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)```.*?```").expect("valid fence regex"));
static AGY_USER_REQ_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)<USER_REQUEST>(.*?)</USER_REQUEST>").expect("valid agy req regex")
});
static AGY_META_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)<(?:ADDITIONAL_METADATA|USER_SETTINGS_CHANGE|SYSTEM_MESSAGE)>.*?</(?:ADDITIONAL_METADATA|USER_SETTINGS_CHANGE|SYSTEM_MESSAGE)>")
        .expect("valid agy meta regex")
});
static CLAUDE_STRIP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)<(?:system-reminder|local-command-caveat)>.*?</(?:system-reminder|local-command-caveat)>")
        .expect("valid claude strip regex")
});

pub fn dream_cache_dir() -> PathBuf {
    shared_wiki_cache_dir().join("dream")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    pub role: String,
    pub text: String,
    pub ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarvestedSession {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub source: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub title: String,
    #[serde(rename = "maxTs")]
    pub max_ts: i64,
    pub turns: Vec<Turn>,
}

#[derive(Debug, Clone)]
pub struct HarvestOutput {
    pub sessions: Vec<HarvestedSession>,
    pub digest_text: String,
    pub truncated: bool,
    pub total_user_turns: usize,
    pub substantive_turns: usize,
    pub skipped_tainted: usize,
    pub skipped_excluded: usize,
    pub discovered_files: usize,
    pub scanned_files: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DreamAppliedSummary {
    pub kind: String,
    pub id: String,
    #[serde(default, rename = "wasStable", skip_serializing_if = "Option::is_none")]
    pub was_stable: Option<bool>,
    #[serde(
        default,
        rename = "supersededBy",
        skip_serializing_if = "Option::is_none"
    )]
    pub superseded_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DreamRejectedSummary {
    pub kind: String,
    pub target: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DreamRunRecord {
    pub id: String,
    pub role: String,
    pub at: String,
    pub status: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub applied: Vec<DreamAppliedSummary>,
    #[serde(default)]
    pub rejected: Vec<DreamRejectedSummary>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub commits: Vec<String>,
    #[serde(default)]
    pub reverted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamState {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default, rename = "lastRunAt")]
    pub last_run_at: Option<String>,
    #[serde(default, rename = "lastSucceededAt")]
    pub last_succeeded_at: Option<String>,
    #[serde(default, rename = "lastHygieneAt")]
    pub last_hygiene_at: Option<String>,
    #[serde(default, rename = "lastPublishedAt")]
    pub last_published_at: Option<String>,
    #[serde(default, rename = "lastPublishedHash")]
    pub last_published_hash: Option<String>,
    #[serde(default, rename = "remoteWatermarks")]
    pub remote_watermarks: BTreeMap<String, i64>,
    #[serde(default)]
    pub runs: Vec<DreamRunRecord>,
}

fn default_version() -> u32 {
    1
}

impl Default for DreamState {
    fn default() -> Self {
        Self {
            version: 1,
            last_run_at: None,
            last_succeeded_at: None,
            last_hygiene_at: None,
            last_published_at: None,
            last_published_hash: None,
            remote_watermarks: BTreeMap::new(),
            runs: Vec::new(),
        }
    }
}

pub fn load_dream_state(cache_dir: &Path) -> DreamState {
    fs::read_to_string(cache_dir.join("state.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<DreamState>(&s).ok())
        .unwrap_or_default()
}

pub fn save_dream_state(cache_dir: &Path, state: &mut DreamState) -> Result<()> {
    fs::create_dir_all(cache_dir)?;
    state.runs.truncate(MAX_RUN_HISTORY);
    let path = cache_dir.join("state.json");
    let tmp = cache_dir.join(format!("state.json.tmp-{}", std::process::id()));
    fs::write(&tmp, format!("{}\n", serde_json::to_string_pretty(state)?))?;
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn discover_transcript_files(
    home: &Path,
    override_dirs: Option<&BTreeMap<String, Vec<PathBuf>>>,
) -> Vec<(String, PathBuf)> {
    let default_dirs;
    let map: &BTreeMap<String, Vec<PathBuf>> = if let Some(ov) = override_dirs {
        ov
    } else {
        let xdg_data = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let mut pi_dirs = vec![
            xdg_data.join("pi/agent/sessions"),
            home.join(".pi/agent/sessions"),
        ];
        if let Ok(pi_dir) = std::env::var("PI_CODING_AGENT_DIR")
            && !pi_dir.trim().is_empty()
        {
            pi_dirs.insert(0, PathBuf::from(pi_dir).join("sessions"));
        }
        let claude_dir = std::env::var("CLAUDE_CONFIG_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude"))
            .join("projects");
        default_dirs = BTreeMap::from([
            ("pi".into(), pi_dirs),
            ("omp".into(), vec![home.join(".omp/agent/sessions")]),
            ("claude".into(), vec![claude_dir]),
            (
                "agy".into(),
                vec![home.join(".gemini/antigravity-cli/brain")],
            ),
        ]);
        &default_dirs
    };

    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (source, dirs) in map {
        for dir in dirs {
            for candidate in list_jsonl_files(dir, source == "agy") {
                if let Ok(real) = fs::canonicalize(&candidate)
                    && seen.insert(real.clone())
                {
                    out.push((source.clone(), real));
                }
            }
        }
    }
    out
}

fn list_jsonl_files(root: &Path, is_agy: bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(rd) = fs::read_dir(root) else {
        return found;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with('.') {
            continue;
        }
        let full = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if is_agy {
            if ft.is_dir() {
                let t = full.join(".system_generated/logs/transcript.jsonl");
                if t.is_file() {
                    found.push(t);
                }
            }
            continue;
        }
        if ft.is_file() && name_str.ends_with(".jsonl") {
            found.push(full);
        } else if ft.is_dir()
            && let Ok(sub) = fs::read_dir(&full)
        {
            for child in sub.flatten() {
                let cn = child.file_name();
                let Some(cs) = cn.to_str() else { continue };
                if !cs.starts_with('.')
                    && cs.ends_with(".jsonl")
                    && child.file_type().is_ok_and(|t| t.is_file())
                {
                    found.push(child.path());
                }
            }
        }
    }
    found
}

fn text_blocks(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|b| match b {
                Value::String(s) => Some(s.as_str()),
                Value::Object(m) if m.get("type").and_then(Value::as_str) == Some("text") => {
                    m.get("text").and_then(Value::as_str)
                }
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned(),
        _ => String::new(),
    }
}

fn agy_user_text(raw: &str) -> String {
    let blocks: Vec<&str> = AGY_USER_REQ_RE
        .captures_iter(raw)
        .filter_map(|c| c.get(1).map(|m| m.as_str().trim()))
        .filter(|s| !s.is_empty())
        .collect();
    if !blocks.is_empty() {
        return blocks.join("\n\n");
    }
    AGY_META_RE.replace_all(raw, "").trim().to_owned()
}

fn claude_user_text(raw: &str) -> String {
    CLAUDE_STRIP_RE.replace_all(raw, "").trim().to_owned()
}

fn condense(text: &str, limit: usize) -> String {
    let scrubbed = scrub_secrets(text).replace("\r\n", "\n");
    let fenced = CODE_BLOCK_RE.replace_all(&scrubbed, |caps: &regex::Captures<'_>| {
        let block = &caps[0];
        if block.len() > MAX_CODE_BLOCK_CHARS {
            let head: String = block.chars().take(220).collect();
            format!("{head}\n…[code omitted]\n```")
        } else {
            block.to_owned()
        }
    });
    let mut collapsed = String::with_capacity(fenced.len());
    let mut blanks = 0;
    for line in fenced.lines() {
        if line.trim().is_empty() {
            blanks += 1;
            if blanks <= 1 {
                collapsed.push('\n');
            }
        } else {
            blanks = 0;
            collapsed.push_str(line);
            collapsed.push('\n');
        }
    }
    let clean = collapsed.trim();
    if clean.chars().count() > limit {
        let head: String = clean.chars().take(limit.saturating_sub(1)).collect();
        format!("{}…", head.trim_end())
    } else {
        clean.to_owned()
    }
}

fn parse_ts_ms(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_str)
        .and_then(|s| s.parse::<Timestamp>().ok())
        .map(|t| t.as_millisecond())
        .unwrap_or(0)
}

fn active_branch_ids(graph: &[(String, String, bool)]) -> Option<BTreeSet<String>> {
    let mut by_id: BTreeMap<&str, &str> = BTreeMap::new();
    let mut leaf: Option<&str> = None;
    for (id, parent, is_msg) in graph {
        if !id.is_empty() {
            by_id.insert(id.as_str(), parent.as_str());
        }
        if *is_msg && !id.is_empty() {
            leaf = Some(id.as_str());
        }
    }
    let mut cur = leaf?;
    let mut keep = BTreeSet::new();
    while !cur.is_empty() && keep.insert(cur.to_owned()) {
        cur = by_id.get(cur).copied().unwrap_or("");
    }
    Some(keep)
}

fn is_excluded_cwd(
    cwd: &str,
    exclude_paths: &[String],
    root: &Path,
    areas: &BTreeSet<String>,
    home: &Path,
) -> bool {
    if cwd.trim().is_empty() {
        return false;
    }
    let norm = expand_tilde(cwd, home);
    for blocked_name in std::iter::once(".vaults").chain(areas.iter().map(String::as_str)) {
        let blocked = root.join(blocked_name);
        if norm == blocked || norm.starts_with(&blocked) {
            return true;
        }
    }
    let norm_low = norm.to_string_lossy().to_ascii_lowercase();
    exclude_paths.iter().any(|raw| {
        let exp = expand_tilde(raw, home);
        if raw.starts_with('/') || raw.starts_with("~/") {
            norm == exp || norm.starts_with(&exp)
        } else {
            norm_low.contains(&raw.to_ascii_lowercase())
        }
    })
}

enum ParsedFile {
    SkipSelf,
    SkipTainted,
    Session(HarvestedSession),
}

fn parse_tree_session(file_path: &Path, source: &str, since_ms: i64) -> Result<ParsedFile> {
    let raw = fs::read_to_string(file_path)?;
    let mut session_id = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_owned();
    let mut cwd = String::new();
    let mut title = String::new();
    let mut tainted = false;
    let mut max_ts = 0i64;
    let mut graph: Vec<(String, String, bool)> = Vec::new();
    let mut messages: Vec<(String, String, String, i64)> = Vec::new();

    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let typ = obj.get("type").and_then(Value::as_str).unwrap_or("");
        if typ == "session" {
            if let Some(id) = obj.get("id").and_then(Value::as_str) {
                session_id = id.to_owned();
            }
            if let Some(c) = obj.get("cwd").and_then(Value::as_str) {
                cwd = c.to_owned();
            }
            continue;
        }
        if typ == "session_info"
            && let Some(n) = obj.get("name").and_then(Value::as_str).map(str::trim)
            && !n.is_empty()
        {
            title = n.to_owned();
        }
        if matches!(typ, "title" | "title_change")
            && let Some(t) = obj.get("title").and_then(Value::as_str).map(str::trim)
            && !t.is_empty()
        {
            title = t.to_owned();
        }
        let custom_taint = typ == "custom"
            && obj
                .get("customType")
                .and_then(Value::as_str)
                .is_some_and(|ct| TAINT_TYPES.contains(&ct))
            && obj.pointer("/data/tainted").and_then(Value::as_bool) != Some(false);
        let msg_taint = typ == "custom_message"
            && obj.pointer("/details/private").and_then(Value::as_bool) == Some(true);
        if custom_taint || msg_taint {
            tainted = true;
            continue;
        }

        let ts = parse_ts_ms(obj.get("timestamp"));
        max_ts = max_ts.max(ts);
        let role = obj
            .pointer("/message/role")
            .and_then(Value::as_str)
            .unwrap_or("");
        let is_msg = typ == "message" && matches!(role, "user" | "assistant");
        if let Some(id) = obj.get("id").and_then(Value::as_str) {
            let parent = obj
                .get("parentId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            graph.push((id.to_owned(), parent, is_msg));
        }
        if !is_msg {
            continue;
        }
        let text = text_blocks(obj.pointer("/message/content"));
        if text.is_empty() {
            continue;
        }
        if text.contains(DREAM_MARKER) {
            return Ok(ParsedFile::SkipSelf);
        }
        messages.push((
            obj.get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            role.to_owned(),
            text,
            ts,
        ));
    }
    if tainted {
        return Ok(ParsedFile::SkipTainted);
    }
    let keep = active_branch_ids(&graph);
    let turns: Vec<Turn> = messages
        .into_iter()
        .filter(|(id, _, _, ts)| {
            keep.as_ref()
                .is_none_or(|k| id.is_empty() || k.contains(id))
                && (*ts == 0 || *ts > since_ms)
        })
        .map(|(_, role, text, ts)| {
            let cap = if role == "user" {
                MAX_USER_CHARS
            } else {
                MAX_ASSISTANT_CHARS
            };
            Turn {
                role,
                text: condense(&text, cap),
                ts,
            }
        })
        .collect();
    Ok(ParsedFile::Session(HarvestedSession {
        host: None,
        source: source.to_owned(),
        session_id,
        cwd,
        title,
        max_ts,
        turns,
    }))
}

fn parse_claude_session(
    file_path: &Path,
    since_ms: i64,
    root: &Path,
    areas: &BTreeSet<String>,
    home: &Path,
) -> Result<ParsedFile> {
    let raw = fs::read_to_string(file_path)?;
    let mut session_id = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("claude")
        .to_owned();
    let mut cwd = String::new();
    let mut title = String::new();
    let mut max_ts = 0i64;
    let mut graph: Vec<(String, String, bool)> = Vec::new();
    let mut messages: Vec<(String, String, String, i64)> = Vec::new();

    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(sid) = obj.get("sessionId").and_then(Value::as_str).map(str::trim)
            && !sid.is_empty()
        {
            session_id = sid.to_owned();
        }
        if cwd.is_empty()
            && let Some(c) = obj.get("cwd").and_then(Value::as_str).map(str::trim)
            && !c.is_empty()
        {
            cwd = c.to_owned();
        }
        let typ = obj.get("type").and_then(Value::as_str).unwrap_or("");
        if typ == "custom-title"
            && let Some(t) = obj
                .get("customTitle")
                .and_then(Value::as_str)
                .map(str::trim)
            && !t.is_empty()
        {
            title = t.to_owned();
        } else if title.is_empty()
            && typ == "summary"
            && let Some(s) = obj.get("summary").and_then(Value::as_str).map(str::trim)
            && !s.is_empty()
        {
            title = s.to_owned();
        }
        if obj.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let ts = parse_ts_ms(obj.get("timestamp"));
        max_ts = max_ts.max(ts);
        let is_user = typ == "user"
            && obj.pointer("/message/role").and_then(Value::as_str) == Some("user")
            && obj.get("isMeta").and_then(Value::as_bool) != Some(true);
        let is_assistant = typ == "assistant"
            && obj.pointer("/message/role").and_then(Value::as_str) == Some("assistant")
            && obj.get("isApiErrorMessage").and_then(Value::as_bool) != Some(true);
        let text = if is_user {
            claude_user_text(&text_blocks(obj.pointer("/message/content")))
        } else if is_assistant {
            text_blocks(obj.pointer("/message/content"))
        } else {
            String::new()
        };
        let is_msg = !text.is_empty();
        if let Some(uuid) = obj.get("uuid").and_then(Value::as_str) {
            let parent = obj
                .get("parentUuid")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            graph.push((uuid.to_owned(), parent, is_msg));
        }
        if !is_msg {
            continue;
        }
        if text.contains(DREAM_MARKER) {
            return Ok(ParsedFile::SkipSelf);
        }
        if !areas.is_empty() {
            let ctx = PrivateGuardCtx {
                root,
                areas,
                mounted: &[],
                cwd: &cwd,
                home,
                check_commands: true,
            };
            if private_reference(&text, &ctx).is_some() {
                return Ok(ParsedFile::SkipTainted);
            }
        }
        messages.push((
            obj.get("uuid")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            if is_user { "user" } else { "assistant" }.to_owned(),
            text,
            ts,
        ));
    }
    let keep = active_branch_ids(&graph);
    let turns: Vec<Turn> = messages
        .into_iter()
        .filter(|(id, _, _, ts)| {
            keep.as_ref()
                .is_none_or(|k| id.is_empty() || k.contains(id))
                && (*ts == 0 || *ts > since_ms)
        })
        .map(|(_, role, text, ts)| {
            let cap = if role == "user" {
                MAX_USER_CHARS
            } else {
                MAX_ASSISTANT_CHARS
            };
            Turn {
                role,
                text: condense(&text, cap),
                ts,
            }
        })
        .collect();
    Ok(ParsedFile::Session(HarvestedSession {
        host: None,
        source: "claude".into(),
        session_id,
        cwd,
        title,
        max_ts,
        turns,
    }))
}

fn parse_agy_session(
    file_path: &Path,
    since_ms: i64,
    root: &Path,
    areas: &BTreeSet<String>,
    home: &Path,
    hook_cache: &Path,
) -> Result<ParsedFile> {
    let session_id = file_path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("agy")
        .to_owned();
    let cwd = load_hook_session(hook_cache, &session_id).cwd;
    let raw = fs::read_to_string(file_path)?;
    let mut max_ts = 0i64;
    let mut turns = Vec::new();

    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let ts = parse_ts_ms(obj.get("created_at"));
        max_ts = max_ts.max(ts);
        let typ = obj.get("type").and_then(Value::as_str).unwrap_or("");
        if typ == "USER_INPUT" {
            let content = agy_user_text(obj.get("content").and_then(Value::as_str).unwrap_or(""));
            if content.is_empty() {
                continue;
            }
            if content.contains(DREAM_MARKER) {
                return Ok(ParsedFile::SkipSelf);
            }
            if !areas.is_empty() {
                let ctx = PrivateGuardCtx {
                    root,
                    areas,
                    mounted: &[],
                    cwd: &cwd,
                    home,
                    check_commands: true,
                };
                if private_reference(&content, &ctx).is_some() {
                    return Ok(ParsedFile::SkipTainted);
                }
            }
            if ts == 0 || ts > since_ms {
                turns.push(Turn {
                    role: "user".into(),
                    text: condense(&content, MAX_USER_CHARS),
                    ts,
                });
            }
        } else if typ == "PLANNER_RESPONSE"
            && obj
                .get("tool_calls")
                .and_then(Value::as_array)
                .is_none_or(|a| a.is_empty())
            && let Some(content) = obj.get("content").and_then(Value::as_str).map(str::trim)
            && !content.is_empty()
            && (ts == 0 || ts > since_ms)
        {
            turns.push(Turn {
                role: "assistant".into(),
                text: condense(content, MAX_ASSISTANT_CHARS),
                ts,
            });
        }
    }
    Ok(ParsedFile::Session(HarvestedSession {
        host: None,
        source: "agy".into(),
        session_id,
        cwd,
        title: String::new(),
        max_ts,
        turns,
    }))
}

pub fn count_substantive_turns(sessions: &[HarvestedSession]) -> (usize, usize) {
    let mut total_user = 0;
    let mut substantive = 0;
    for s in sessions {
        for t in &s.turns {
            if t.role != "user" {
                continue;
            }
            total_user += 1;
            let trimmed = t.text.trim();
            if trimmed.chars().count() >= 12 && !TRIVIAL_USER_RE.is_match(trimmed) {
                substantive += 1;
            }
        }
    }
    (total_user, substantive)
}

fn format_turn(t: &Turn) -> String {
    let who = if t.role == "user" {
        "USER"
    } else {
        "ASSISTANT"
    };
    if t.ts > 0
        && let Ok(ts) = Timestamp::from_millisecond(t.ts)
    {
        let iso = ts.to_string();
        let short = iso.get(..16).unwrap_or(&iso).replace('T', " ");
        return format!("{who} [{short}Z]: {}", t.text);
    }
    format!("{who}: {}", t.text)
}

pub fn pack_digest(
    sessions: Vec<HarvestedSession>,
    max_chars: usize,
) -> (String, bool, Vec<HarvestedSession>) {
    if sessions.is_empty() {
        return (String::new(), false, Vec::new());
    }
    let mut by_project: BTreeMap<String, Vec<HarvestedSession>> = BTreeMap::new();
    for s in sessions {
        let key = format!(
            "{}:{}",
            s.host.as_deref().unwrap_or(""),
            if s.cwd.is_empty() {
                format!("{}:{}", s.source, s.session_id)
            } else {
                s.cwd.clone()
            }
        );
        by_project.entry(key).or_default().push(s);
    }
    let mut queues: Vec<Vec<HarvestedSession>> = by_project
        .into_values()
        .map(|mut list| {
            list.sort_by_key(|s| std::cmp::Reverse(s.max_ts));
            list
        })
        .collect();
    queues.sort_by_key(|q| std::cmp::Reverse(q.first().map(|s| s.max_ts).unwrap_or(0)));

    let mut ordered = Vec::new();
    loop {
        let mut any = false;
        for q in &mut queues {
            if !q.is_empty() {
                ordered.push(q.remove(0));
                any = true;
            }
        }
        if !any {
            break;
        }
    }

    let mut blocks = Vec::new();
    let mut included = Vec::new();
    let mut used = 0usize;
    let mut truncated = false;

    for s in ordered {
        let sid: String = s.session_id.chars().take(12).collect();
        let host_prefix = s
            .host
            .as_deref()
            .map(|h| format!("{h}:"))
            .unwrap_or_default();
        let mut head_parts = vec![format!("### Session {host_prefix}{}/{sid}", s.source)];
        if !s.cwd.is_empty() {
            head_parts.push(format!("cwd={}", s.cwd));
        }
        if !s.title.is_empty() {
            head_parts.push(format!("title=\"{}\"", s.title));
        }
        let head = head_parts.join(" | ");
        let mut lines = vec![head.clone()];
        lines.extend(s.turns.iter().map(format_turn));
        let block = format!("{}\n", lines.join("\n"));

        if used + block.len() <= max_chars {
            used += block.len();
            blocks.push(block);
            included.push(s);
            continue;
        }
        truncated = true;
        let budget = max_chars.saturating_sub(used + head.len() + 32);
        if budget > 250 {
            let mut tail = Vec::new();
            let mut tail_len = 0;
            for t in s.turns.iter().rev() {
                let line = format_turn(t);
                if tail_len + line.len() + 1 > budget {
                    break;
                }
                tail_len += line.len() + 1;
                tail.push(line);
            }
            tail.reverse();
            if !tail.is_empty() {
                let mut part = vec![head];
                if tail.len() < s.turns.len() {
                    part.push("…(earlier turns omitted)…".into());
                }
                part.extend(tail);
                blocks.push(format!("{}\n", part.join("\n")));
                included.push(s);
            }
        }
        break;
    }
    (blocks.join("\n"), truncated, included)
}

pub fn harvest_transcripts(
    cfg: &AppConfig,
    state: &DreamState,
    now_ms: i64,
    days: Option<f64>,
    home: &Path,
    source_dirs: Option<&BTreeMap<String, Vec<PathBuf>>>,
    host: Option<&str>,
) -> HarvestOutput {
    let since_ms = if let Some(d) = days {
        now_ms - (d * 86_400_000.0) as i64
    } else if let Some(last) = state
        .last_run_at
        .as_deref()
        .and_then(|s| s.parse::<Timestamp>().ok())
    {
        last.as_millisecond()
    } else {
        now_ms - (DEFAULT_LOOKBACK_DAYS * 86_400_000.0) as i64
    };

    let discovered = discover_transcript_files(home, source_dirs);
    let discovered_files = discovered.len();
    let hook_cache = hook_cache_dir();
    let mut sessions = Vec::new();
    let mut skipped_tainted = 0;
    let mut skipped_excluded = 0;
    let mut scanned_files = 0;

    for (source, path) in discovered {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if meta.len() == 0 || meta.len() > MAX_FILE_BYTES || mtime_ms <= since_ms {
            continue;
        }
        scanned_files += 1;

        let parsed = match source.as_str() {
            "agy" => parse_agy_session(
                &path,
                since_ms,
                &cfg.wiki_root,
                &cfg.private_areas,
                home,
                &hook_cache,
            ),
            "claude" => {
                parse_claude_session(&path, since_ms, &cfg.wiki_root, &cfg.private_areas, home)
            }
            _ => parse_tree_session(&path, &source, since_ms),
        };
        let mut session = match parsed {
            Ok(ParsedFile::Session(s)) => s,
            Ok(ParsedFile::SkipTainted) => {
                skipped_tainted += 1;
                continue;
            }
            Ok(ParsedFile::SkipSelf) | Err(_) => continue,
        };

        if is_excluded_cwd(
            &session.cwd,
            &cfg.dream.exclude_paths,
            &cfg.wiki_root,
            &cfg.private_areas,
            home,
        ) {
            skipped_excluded += 1;
            continue;
        }
        if !cfg.private_areas.is_empty() {
            let ctx = PrivateGuardCtx {
                root: &cfg.wiki_root,
                areas: &cfg.private_areas,
                mounted: &[],
                cwd: &session.cwd,
                home,
                check_commands: true,
            };
            if session
                .turns
                .iter()
                .any(|t| private_reference(&t.text, &ctx).is_some())
            {
                skipped_tainted += 1;
                continue;
            }
        }
        if !session.turns.iter().any(|t| t.role == "user") {
            continue;
        }
        if session.max_ts == 0 {
            session.max_ts = mtime_ms;
        }
        if let Some(h) = host {
            session.host = Some(h.to_owned());
        }
        sessions.push(session);
    }

    let (total_user_turns, substantive_turns) = count_substantive_turns(&sessions);
    let (digest_text, truncated, included) = pack_digest(sessions, cfg.dream.max_input_chars);
    HarvestOutput {
        sessions: included,
        digest_text,
        truncated,
        total_user_turns,
        substantive_turns,
        skipped_tainted,
        skipped_excluded,
        discovered_files,
        scanned_files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiki_ops::init_wiki;
    use tempfile::TempDir;

    #[test]
    fn harvests_clean_sessions_scrubs_secrets_and_skips_private_taint() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("wiki");
        init_wiki(&root, "human:test", true).unwrap();
        let mut cfg = AppConfig::from_paths(root.clone(), tmp.path().join("cache")).unwrap();
        cfg.private_areas.insert("personal".into());

        let omp_dir = tmp.path().join("omp-sessions");
        fs::create_dir_all(&omp_dir).unwrap();
        let now_ms = Timestamp::now().as_millisecond();

        // Clean session containing a secret that must be scrubbed.
        let clean = format!(
            concat!(
                "{{\"type\":\"session\",\"id\":\"clean-1\",\"cwd\":\"/tmp/tessera\"}}\n",
                "{{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":{ts},\"message\":{{\"role\":\"user\",\"content\":\"We migrated FSRS-6 to Rust and tested token ghp_1234567890abcdefghij123456 in isolation.\"}}}}\n",
                "{{\"type\":\"message\",\"id\":\"m2\",\"parentId\":\"m1\",\"timestamp\":{ts},\"message\":{{\"role\":\"assistant\",\"content\":\"Great, FSRS-6 tests are passing.\"}}}}\n"
            ),
            ts = now_ms - 1000
        );
        fs::write(omp_dir.join("clean.jsonl"), clean).unwrap();

        // Tainted session referencing private area `personal` must be skipped entirely.
        let tainted = format!(
            concat!(
                "{{\"type\":\"session\",\"id\":\"priv-1\",\"cwd\":\"/tmp/tessera\"}}\n",
                "{{\"type\":\"message\",\"id\":\"p1\",\"timestamp\":{ts},\"message\":{{\"role\":\"user\",\"content\":\"Please run wiki lookup --area personal medical notes.\"}}}}\n"
            ),
            ts = now_ms - 500
        );
        fs::write(omp_dir.join("tainted.jsonl"), tainted).unwrap();

        let mut sources = BTreeMap::new();
        sources.insert("omp".into(), vec![omp_dir]);
        let out = harvest_transcripts(
            &cfg,
            &DreamState::default(),
            now_ms,
            Some(2.0),
            tmp.path(),
            Some(&sources),
            Some("amarna"),
        );

        assert_eq!(out.discovered_files, 2);
        assert_eq!(out.skipped_tainted, 1);
        assert_eq!(out.sessions.len(), 1);
        assert_eq!(out.sessions[0].session_id, "clean-1");
        assert!(out.digest_text.contains("[redacted]"));
        assert!(!out.digest_text.contains("ghp_1234567890"));
    }
}
