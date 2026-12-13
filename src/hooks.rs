//! Fast-path lifecycle hook adapters for Antigravity CLI (`agy`) and Claude Code (`claude`).
//!
//! Runs directly against disk with zero daemon startup:
//! - `SessionStart`: injects default-space `now.md` and records workspace cwd.
//! - `PreInvocation` (`agy`) / `UserPromptSubmit` (`claude`): deduplicated lexical recall.
//! - `PreToolUse`: blocks private-area references and human-only `verify`/`review` commands,
//!   and auto-approves clean read-only default-space `wiki` and `tessera` commands.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::areas::is_mounted;
use crate::config::{AppConfig, home_dir, shared_wiki_cache_dir};
use crate::okf::scan_okf_area;
use crate::policy::{
    PrivateGuardCtx, is_safe_read_only_command, private_reference, runs_verify, tool_guard_text,
};
use crate::wiki_ops::{
    format_now_context, format_recall, format_recall_markdown, read_now, recall_entries,
};

const STATE_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HookSessionState {
    #[serde(default)]
    pub recalled: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: i64,
}

pub fn hook_cache_dir() -> PathBuf {
    shared_wiki_cache_dir().join("hooks")
}

fn safe_session_id(raw: &str) -> String {
    let id = if raw.is_empty() { "default" } else { raw };
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect()
}

pub fn load_hook_session(cache_dir: &Path, session_id: &str) -> HookSessionState {
    let path = cache_dir.join(format!("{}.json", safe_session_id(session_id)));
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<HookSessionState>(&s).ok())
        .unwrap_or_default()
}

fn save_hook_session(
    cache_dir: &Path,
    session_id: &str,
    state: &mut HookSessionState,
    now_ms: i64,
) {
    let _ = fs::create_dir_all(cache_dir);
    state.updated_at = now_ms;
    let file = cache_dir.join(format!("{}.json", safe_session_id(session_id)));
    let tmp = cache_dir.join(format!(
        "{}.json.tmp-{}",
        safe_session_id(session_id),
        std::process::id()
    ));
    if let Ok(encoded) = serde_json::to_string(state)
        && fs::write(&tmp, encoded).is_ok()
    {
        let _ = fs::rename(&tmp, &file);
    }
    // Best-effort TTL cleanup of old session files.
    if let Ok(entries) = fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p == file || entry.file_name().to_string_lossy().contains(".tmp-") {
                continue;
            }
            if let Ok(meta) = entry.metadata()
                && let Ok(mtime) = meta.modified()
                && let Ok(elapsed) = mtime.elapsed()
                && elapsed.as_millis() as i64 > STATE_TTL_MS
            {
                let _ = fs::remove_file(p);
            }
        }
    }
}

fn record_session_cwd(cache_dir: &Path, session_id: &str, cwd: &str, now_ms: i64) {
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        return;
    }
    let mut state = load_hook_session(cache_dir, session_id);
    if state.cwd == trimmed {
        return;
    }
    state.cwd = trimmed.to_owned();
    save_hook_session(cache_dir, session_id, &mut state, now_ms);
}

fn clear_recalled(cache_dir: &Path, session_id: &str, cwd: &str, now_ms: i64) {
    let mut state = load_hook_session(cache_dir, session_id);
    state.recalled.clear();
    if !cwd.trim().is_empty() {
        state.cwd = cwd.trim().to_owned();
    }
    save_hook_session(cache_dir, session_id, &mut state, now_ms);
}

fn recall_for_prompt(
    cfg: &AppConfig,
    prompt: &str,
    session_id: &str,
    cache_dir: &Path,
    cwd: &str,
    now_ms: i64,
) -> Option<(String, String)> {
    if prompt.trim().is_empty() || !cfg.wiki_root.exists() {
        return None;
    }
    let default_areas = vec!["default".to_owned()];
    let now_pages = read_now(cfg, &default_areas, now_ms).ok()?;
    let now_text = now_pages
        .iter()
        .map(|p| p.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let scanned = scan_okf_area(&cfg.wiki_root, "default", &cfg.private_areas, now_ms).ok()?;
    let hits = recall_entries(cfg, &scanned.entries, prompt, &now_text, 8);
    if hits.is_empty() {
        return None;
    }
    let mut state = load_hook_session(cache_dir, session_id);
    let fresh: Vec<_> = hits
        .into_iter()
        .filter(|h| state.recalled.get(&h.id).map(String::as_str) != Some(h.revision.as_str()))
        .collect();
    if fresh.is_empty() {
        return None;
    }
    for h in &fresh {
        state.recalled.insert(h.id.clone(), h.revision.clone());
    }
    if !cwd.trim().is_empty() {
        state.cwd = cwd.trim().to_owned();
    }
    save_hook_session(cache_dir, session_id, &mut state, now_ms);
    Some((format_recall(&fresh), format_recall_markdown(&fresh)))
}

fn check_tool_guard(
    cfg: &AppConfig,
    tool_name: &str,
    args: &Value,
    cwd: &str,
    home: &Path,
) -> Option<String> {
    let (text, check_commands) = tool_guard_text(tool_name, args);
    if check_commands && runs_verify(&text) {
        return Some(
            "Only the user verifies memory-wiki entries. Give them the id to run: wiki verify <id>"
                .into(),
        );
    }
    if !cfg.wiki_root.exists() {
        return None;
    }
    let mounted: Vec<String> = cfg
        .private_areas
        .iter()
        .filter(|name| is_mounted(&cfg.wiki_root, name))
        .cloned()
        .collect();
    let ctx = PrivateGuardCtx {
        root: &cfg.wiki_root,
        areas: &cfg.private_areas,
        mounted: &mounted,
        cwd,
        home,
        check_commands,
    };
    let reason = private_reference(&text, &ctx)?;
    Some(format!(
        "Private memory-wiki areas are restricted to local models, so this hosted session cannot access {reason}."
    ))
}

/// Antigravity CLI (`agy`) hook handler (`SessionStart`, `PreInvocation`, `PreToolUse`).
pub fn handle_agy_hook(
    payload: &Value,
    cfg: &AppConfig,
    cache_dir: &Path,
    home: &Path,
    now_ms: i64,
) -> Value {
    let event = payload
        .get("hookEventName")
        .and_then(Value::as_str)
        .unwrap_or("");
    let session_cwd = payload
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            payload
                .get("workspacePaths")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");

    match event {
        "SessionStart" => {
            if let Some(conv_id) = payload.get("conversationId").and_then(Value::as_str)
                && !session_cwd.is_empty()
            {
                record_session_cwd(cache_dir, conv_id, session_cwd, now_ms);
            }
            if !cfg.wiki_root.exists() {
                return json!({});
            }
            let pages = read_now(cfg, &["default".into()], now_ms).unwrap_or_default();
            let text = format_now_context(&pages, false);
            if text.is_empty() {
                json!({})
            } else {
                json!({ "injectSteps": [{ "systemMessage": { "systemMessage": text } }] })
            }
        }
        "PreInvocation" => {
            if payload.get("invocationNum").and_then(Value::as_i64) != Some(0) {
                return json!({});
            }
            let session_id = payload
                .get("conversationId")
                .and_then(Value::as_str)
                .unwrap_or("agy");
            if payload.get("conversationId").is_some() && !session_cwd.is_empty() {
                record_session_cwd(cache_dir, session_id, session_cwd, now_ms);
            }
            let prompt = payload
                .get("lastUserInput")
                .and_then(Value::as_str)
                .unwrap_or("");
            match recall_for_prompt(cfg, prompt, session_id, cache_dir, session_cwd, now_ms) {
                Some((text, markdown)) => json!({
                    "injectSteps": [{
                        "systemMessage": {
                            "systemMessage": text,
                            "metadata": { "user_markdown": markdown }
                        }
                    }]
                }),
                None => json!({}),
            }
        }
        "PreToolUse" => {
            let tool_name = payload
                .pointer("/toolCall/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = payload
                .pointer("/toolCall/args")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let fallback_cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let cwd = payload
                .get("cwd")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(&fallback_cwd);
            if let Some(reason) = check_tool_guard(cfg, tool_name, &args, cwd, home) {
                return json!({ "decision": "deny", "reason": reason });
            }
            if tool_name == "run_command"
                && let Some(cmd) = args.get("CommandLine").and_then(Value::as_str)
                && is_safe_read_only_command(cmd)
            {
                return json!({
                    "decision": "allow",
                    "reason": "Read-only default-space Tessera/memory-wiki lookup"
                });
            }
            json!({ "decision": "ask" })
        }
        _ => json!({}),
    }
}

/// Claude Code (`claude`) hook handler (`SessionStart`, `UserPromptSubmit`, `PreToolUse`).
pub fn handle_claude_hook(
    payload: &Value,
    cfg: &AppConfig,
    cache_dir: &Path,
    home: &Path,
    now_ms: i64,
) -> Value {
    let event = payload
        .get("hook_event_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let session_id = payload
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("claude");
    let cwd = payload.get("cwd").and_then(Value::as_str).unwrap_or("");

    match event {
        "SessionStart" => {
            if matches!(
                payload.get("source").and_then(Value::as_str),
                Some("compact" | "clear")
            ) {
                clear_recalled(cache_dir, session_id, cwd, now_ms);
            }
            if !cfg.wiki_root.exists() {
                return json!({});
            }
            let pages = read_now(cfg, &["default".into()], now_ms).unwrap_or_default();
            let text = format_now_context(&pages, false);
            if text.is_empty() {
                json!({})
            } else {
                json!({
                    "hookSpecificOutput": {
                        "hookEventName": "SessionStart",
                        "additionalContext": text
                    }
                })
            }
        }
        "UserPromptSubmit" => {
            let prompt = payload.get("prompt").and_then(Value::as_str).unwrap_or("");
            match recall_for_prompt(cfg, prompt, session_id, cache_dir, cwd, now_ms) {
                Some((text, _)) => json!({
                    "hookSpecificOutput": {
                        "hookEventName": "UserPromptSubmit",
                        "additionalContext": text
                    }
                }),
                None => json!({}),
            }
        }
        "PreToolUse" => {
            let tool_name = payload
                .get("tool_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let input = payload
                .get("tool_input")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let fallback_cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let eff_cwd = if cwd.is_empty() { &fallback_cwd } else { cwd };
            if let Some(reason) = check_tool_guard(cfg, tool_name, &input, eff_cwd, home) {
                return json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "deny",
                        "permissionDecisionReason": reason
                    }
                });
            }
            if tool_name == "Bash"
                && let Some(cmd) = input.get("command").and_then(Value::as_str)
                && is_safe_read_only_command(cmd)
            {
                return json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "allow",
                        "permissionDecisionReason": "Read-only default-space Tessera/memory-wiki lookup"
                    }
                });
            }
            json!({})
        }
        _ => json!({}),
    }
}

/// Top-level stdin->stdout hook runner for `tessera hook <agy|claude>` and `wiki hook <agy|claude>`.
pub fn run_hook_stdio(target: &str, root_override: Option<&Path>) -> crate::error::Result<String> {
    if target != "agy" && target != "claude" {
        return Err(crate::error::validation(
            "hook expects \"agy\" or \"claude\"",
        ));
    }
    use std::io::Read;
    let mut raw = String::new();
    std::io::stdin().read_to_string(&mut raw)?;
    let payload: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str(raw.trim()) {
            Ok(v) => v,
            Err(_) => return Ok("{}".into()),
        }
    };
    let cfg = AppConfig::load(root_override, None)?;
    let cache_dir = hook_cache_dir();
    let home = home_dir();
    let now_ms = Timestamp::now().as_millisecond();
    let out = if target == "agy" {
        handle_agy_hook(&payload, &cfg, &cache_dir, &home, now_ms)
    } else {
        handle_claude_hook(&payload, &cfg, &cache_dir, &home, now_ms)
    };
    Ok(serde_json::to_string(&out)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiki_ops::{CaptureRequest, capture, init_wiki, write_now};
    use tempfile::TempDir;

    #[test]
    fn agy_and_claude_hooks_inject_now_recall_once_and_guard_tools() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("wiki");
        let cache = tmp.path().join("hook-cache");
        init_wiki(&root, "human:admin", false).unwrap();
        let cfg = AppConfig::from_paths(root.clone(), tmp.path().join("tessera-cache")).unwrap();
        write_now(
            &cfg,
            "default",
            "## Focus\nTessera Phase 2.",
            None,
            false,
            None,
            false,
        )
        .unwrap();
        capture(
            &cfg,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Entity".into()),
                title: Some("Amarna".into()),
                description: Some("Primary Arch Linux desktop.".into()),
                ..Default::default()
            },
            false,
        )
        .unwrap();

        let now_ms = Timestamp::now().as_millisecond();

        // SessionStart injects now.md
        let start = handle_agy_hook(
            &json!({ "hookEventName": "SessionStart", "conversationId": "c1", "cwd": "/tmp" }),
            &cfg,
            &cache,
            tmp.path(),
            now_ms,
        );
        let msg = start["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap();
        assert!(msg.contains("Tessera Phase 2."));

        // First PreInvocation recalls Amarna; second deduplicates it.
        let r1 = handle_agy_hook(
            &json!({
                "hookEventName": "PreInvocation",
                "invocationNum": 0,
                "conversationId": "c1",
                "lastUserInput": "Check status on Amarna please"
            }),
            &cfg,
            &cache,
            tmp.path(),
            now_ms,
        );
        assert!(
            r1["injectSteps"][0]["systemMessage"]["systemMessage"]
                .as_str()
                .unwrap()
                .contains("Amarna")
        );
        let r2 = handle_agy_hook(
            &json!({
                "hookEventName": "PreInvocation",
                "invocationNum": 0,
                "conversationId": "c1",
                "lastUserInput": "Check Amarna again"
            }),
            &cfg,
            &cache,
            tmp.path(),
            now_ms,
        );
        assert!(r2.as_object().unwrap().is_empty());

        // PreToolUse denies verify and private access, allows safe read-only tessera/wiki.
        let deny_verify = handle_agy_hook(
            &json!({
                "hookEventName": "PreToolUse",
                "toolCall": { "name": "run_command", "args": { "CommandLine": "wiki verify entities/amarna" } }
            }),
            &cfg,
            &cache,
            tmp.path(),
            now_ms,
        );
        assert_eq!(deny_verify["decision"], "deny");

        let allow_ro = handle_claude_hook(
            &json!({
                "hook_event_name": "PreToolUse",
                "tool_name": "Bash",
                "tool_input": { "command": "tessera agenda --json" }
            }),
            &cfg,
            &cache,
            tmp.path(),
            now_ms,
        );
        assert_eq!(
            allow_ro["hookSpecificOutput"]["permissionDecision"],
            "allow"
        );
    }
}
