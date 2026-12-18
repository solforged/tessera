//! Security policy, secret scrubbing, shell command parsing, and private-area
//! taint/boundary guards shared across OKF writes, harness hooks, and dreaming.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::config::is_loopback_url;

/// Credential, token, private key, and 1Password secret URI patterns never written to the default space.
static SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:(?:sk|pk)_(?:live|test)_[A-Za-z0-9]{16,}|sk-(?:proj-|ant-)?[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|AGE-SECRET-KEY-1[0-9A-Z]{20,}|op://[^\s\x22'`<>]+|Bearer\s+[A-Za-z0-9._-]{24,})\b|-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
    )
    .expect("valid secret regex")
});

static AREA_FLAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"--area(?:=|\s+)["']?([\w-]+)"#).expect("valid area regex"));

const VALUE_FLAGS: &[&str] = &[
    "--area",
    "--type",
    "--tag",
    "--limit",
    "--by",
    "--id",
    "--title",
    "--description",
    "--alias",
    "--source",
    "--body",
    "--body-file",
    "--resource",
    "--stale-after",
    "--slug",
    "--superseded-by",
    "--if-match",
    "--status",
    "--remote",
    "--from",
    "--host",
    "--days",
    "--model",
    "--thinking",
    "--role",
    "--interval",
    "--root",
    "--cache-dir",
    "--socket",
    "--project",
    "--deck",
];

const WIKI_READ_ONLY_CMDS: &[&str] = &[
    "lookup", "search", "show", "list", "recent", "status", "root", "lint", "now", "recall",
];

const SHELL_TOOLS: &[&str] = &[
    "run_command",
    "Bash",
    "bash",
    "eval",
    "run_workflow",
    "PowerShell",
    "terminal",
    "execute_code",
];

const FILE_EDIT_TOOLS: &[&str] = &[
    "write_file",
    "edit_file",
    "write_to_file",
    "replace_file_content",
    "multi_replace_file_content",
    "Write",
    "Edit",
    "MultiEdit",
    "NotebookEdit",
    "write",
    "patch",
];

const FILE_BODY_KEYS: &[&str] = &[
    "Content",
    "Target",
    "Replacement",
    "Edits",
    "CodeContent",
    "TargetContent",
    "ReplacementContent",
    "ReplacementChunks",
    "content",
    "old_string",
    "new_string",
    "new_source",
    "edits",
    "old_text",
    "new_text",
    "oldText",
    "newText",
];

const SEARCH_TOOLS: &[&str] = &["Grep", "grep", "grep_search", "search_files"];
const SEARCH_BODY_KEYS: &[&str] = &["pattern", "Query"];

pub fn contains_secret(text: &str) -> bool {
    SECRET_RE.is_match(text)
}

pub fn scrub_secrets(text: &str) -> String {
    SECRET_RE.replace_all(text, "[redacted]").into_owned()
}

pub fn is_local_model(
    provider: Option<&str>,
    model_id: Option<&str>,
    base_url: Option<&str>,
    local_providers: &[String],
) -> bool {
    let Some(prov) = provider else {
        return false;
    };
    if !local_providers.iter().any(|p| p == prov) {
        return false;
    }
    if prov == "local" {
        return true;
    }
    if let Some(id) = model_id
        && (id == "cloud" || id.ends_with("-cloud") || id.ends_with(":cloud"))
    {
        return false;
    }
    base_url.is_some_and(is_loopback_url)
}

/// Flattens every string inside a JSON value, one per line.
pub fn input_text(value: &Value) -> String {
    let mut parts = Vec::new();
    collect_strings(value, &mut parts);
    parts.join("\n")
}

fn collect_strings<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::String(s) => out.push(s.as_str()),
        Value::Array(arr) => {
            for item in arr {
                collect_strings(item, out);
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_strings(v, out);
            }
        }
        _ => {}
    }
}

/// Extracts guard-relevant text from a tool call and whether CLI command checks apply.
pub fn tool_guard_text(tool_name: &str, args: &Value) -> (String, bool) {
    if SHELL_TOOLS.contains(&tool_name) {
        return (input_text(args), true);
    }
    let Some(obj) = args.as_object() else {
        return (input_text(args), false);
    };
    let skip: Option<&[&str]> = if FILE_EDIT_TOOLS.contains(&tool_name) {
        Some(FILE_BODY_KEYS)
    } else if SEARCH_TOOLS.contains(&tool_name) {
        Some(SEARCH_BODY_KEYS)
    } else {
        None
    };
    let Some(skip_keys) = skip else {
        return (input_text(args), false);
    };
    let mut parts = Vec::new();
    for (k, v) in obj {
        if !skip_keys.contains(&k.as_str()) {
            collect_strings(v, &mut parts);
        }
    }
    (parts.join("\n"), false)
}

/// Splits a shell string into command segments and quoted/unquoted argv tokens.
pub fn shell_segments(text: &str) -> Vec<Vec<String>> {
    let mut segments = Vec::new();
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;

    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;

    let push_token = |tokens: &mut Vec<String>, current: &mut String, has_token: &mut bool| {
        if *has_token {
            tokens.push(std::mem::take(current));
            *has_token = false;
        }
    };
    let push_segment = |segments: &mut Vec<Vec<String>>,
                        tokens: &mut Vec<String>,
                        current: &mut String,
                        has_token: &mut bool| {
        push_token(tokens, current, has_token);
        if !tokens.is_empty() {
            segments.push(std::mem::take(tokens));
        }
    };

    while i < chars.len() {
        let ch = chars[i];
        if quote == Some('\'') {
            if ch == '\'' {
                quote = None;
            } else {
                current.push(ch);
            }
            i += 1;
            continue;
        }
        if quote == Some('"') {
            if ch == '"' {
                quote = None;
            } else if ch == '\\' && i + 1 < chars.len() {
                i += 1;
                current.push(chars[i]);
            } else {
                current.push(ch);
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                has_token = true;
            }
            '\\' if i + 1 < chars.len() => {
                i += 1;
                current.push(chars[i]);
                has_token = true;
            }
            '\n' | ';' => {
                push_segment(&mut segments, &mut tokens, &mut current, &mut has_token);
            }
            '&' | '|' => {
                push_segment(&mut segments, &mut tokens, &mut current, &mut has_token);
                if i + 1 < chars.len() && chars[i + 1] == ch {
                    i += 1;
                }
            }
            c if c.is_whitespace() => {
                push_token(&mut tokens, &mut current, &mut has_token);
            }
            _ => {
                current.push(ch);
                has_token = true;
            }
        }
        i += 1;
    }
    push_segment(&mut segments, &mut tokens, &mut current, &mut has_token);
    segments
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliTool {
    Wiki,
    Tessera,
}

#[derive(Debug, Clone)]
pub struct CliInvocation {
    pub tool: CliTool,
    pub subcommand: String,
    pub positionals: Vec<String>,
    pub areas: Vec<String>,
    pub has_set: bool,
    pub has_sync: bool,
    pub raw: Vec<String>,
}

fn is_env_assignment(tok: &str) -> bool {
    let Some((name, _)) = tok.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn base_name(token: &str) -> &str {
    token.rsplit('/').next().unwrap_or(token)
}

/// Parses `wiki`, `wiki.js`, and `tessera` CLI invocations inside shell text.
pub fn cli_invocations(text: &str) -> Vec<CliInvocation> {
    let mut calls = Vec::new();
    for raw in shell_segments(text) {
        let mut i = 0;
        while i < raw.len() && is_env_assignment(&raw[i]) {
            i += 1;
        }
        if i < raw.len() && raw[i] == "env" {
            i += 1;
            while i < raw.len() && (raw[i].starts_with('-') || is_env_assignment(&raw[i])) {
                i += 1;
            }
        }
        if i >= raw.len() {
            continue;
        }
        let base = base_name(&raw[i]);
        let (tool, args_start) = if base == "wiki" || base == "wiki.js" {
            (CliTool::Wiki, i + 1)
        } else if base == "tessera" {
            (CliTool::Tessera, i + 1)
        } else if base == "node"
            && i + 1 < raw.len()
            && matches!(base_name(&raw[i + 1]), "wiki" | "wiki.js")
        {
            (CliTool::Wiki, i + 2)
        } else {
            continue;
        };

        let args = &raw[args_start..];
        let mut positionals = Vec::new();
        let mut areas = Vec::new();
        let mut has_set = false;
        let mut has_sync = false;
        let mut after_dd = false;
        let mut j = 0;
        while j < args.len() {
            let tok = &args[j];
            if !after_dd && tok == "--" {
                after_dd = true;
                j += 1;
                continue;
            }
            if !after_dd && tok.starts_with('-') {
                let (flag, eq_val) = match tok.split_once('=') {
                    Some((f, v)) => (f, Some(v)),
                    None => (tok.as_str(), None),
                };
                if flag == "--area" {
                    let val = if let Some(v) = eq_val {
                        Some(v.to_owned())
                    } else if j + 1 < args.len() {
                        j += 1;
                        Some(args[j].clone())
                    } else {
                        None
                    };
                    if let Some(v) = val {
                        areas.push(v);
                    }
                } else if flag == "--set" {
                    has_set = true;
                } else if flag == "--sync" {
                    has_sync = true;
                } else if eq_val.is_none() && VALUE_FLAGS.contains(&flag) {
                    j += 1;
                }
            } else {
                positionals.push(tok.clone());
            }
            j += 1;
        }

        calls.push(CliInvocation {
            tool,
            subcommand: positionals.first().cloned().unwrap_or_default(),
            positionals,
            areas,
            has_set,
            has_sync,
            raw,
        });
    }
    calls
}

#[derive(Debug, Clone)]
pub struct PrivateGuardCtx<'a> {
    pub root: &'a Path,
    pub areas: &'a BTreeSet<String>,
    pub mounted: &'a [String],
    pub cwd: &'a str,
    pub home: &'a Path,
    pub check_commands: bool,
}

fn root_spellings(root: &Path, home: &Path, cwd: &str) -> Vec<String> {
    let root_str = root.to_string_lossy().to_string();
    let home_str = home.to_string_lossy().to_string();
    let mut forms = BTreeSet::from([
        root_str.clone(),
        "$MEMORY_WIKI_HOME".into(),
        "${MEMORY_WIKI_HOME}".into(),
    ]);
    if let Some(rest) = root_str.strip_prefix(&format!("{home_str}/")) {
        for prefix in ["~", "$HOME", "${HOME}"] {
            forms.insert(format!("{prefix}/{rest}"));
        }
    }
    if let (Some(parent), Some(base)) = (root.parent(), root.file_name().and_then(|s| s.to_str()))
        && (base == "memory-wiki" || base == "llm-wiki")
        && parent.to_string_lossy().ends_with("/share")
    {
        forms.insert(format!("$XDG_DATA_HOME/{base}"));
        forms.insert(format!("${{XDG_DATA_HOME}}/{base}"));
    }
    if !cwd.is_empty() {
        let prefix = if cwd == "/" {
            "/".to_owned()
        } else {
            format!("{cwd}/")
        };
        if let Some(rel) = root_str.strip_prefix(&prefix)
            && !rel.is_empty()
            && !rel.starts_with("..")
        {
            forms.insert(rel.to_owned());
            forms.insert(format!("./{rel}"));
        }
    }
    forms.into_iter().collect()
}

fn is_token_boundary(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\'' | '=' | ':' | '(' | ',' | '[' | ']' | '{' | '}'
        )
}

fn normalize_posix(raw: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(last) = stack.last()
                    && *last != ".."
                {
                    stack.pop();
                } else {
                    stack.push("..");
                }
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        ".".into()
    } else {
        stack.join("/")
    }
}

fn has_glob_meta(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '*' | '?' | '[' | ']' | '{' | '}'))
}

fn protected_reason(first: &str) -> String {
    if first == ".vaults" {
        "the encrypted vaults directory".into()
    } else if first == ".memory-wiki.local.yml" {
        "the local sync settings file".into()
    } else {
        format!("a path into the {first} area")
    }
}

/// Returns a human-readable reason if `text` references private wiki content,
/// encrypted vaults, `.memory-wiki.local.yml`, or private CLI invocations.
pub fn private_reference(text: &str, ctx: &PrivateGuardCtx<'_>) -> Option<String> {
    let mut protected_roots: BTreeSet<String> = ctx.areas.clone();
    protected_roots.insert(".vaults".into());
    protected_roots.insert(".memory-wiki.local.yml".into());

    let root_str = ctx.root.to_string_lossy();
    let inside = ctx.cwd == root_str || ctx.cwd.starts_with(&format!("{root_str}/"));
    if inside {
        let rel = ctx
            .cwd
            .strip_prefix(root_str.as_ref())
            .unwrap_or("")
            .trim_start_matches('/');
        let first = rel.split('/').next().unwrap_or("");
        if ctx.areas.contains(first) {
            return Some(format!("the working directory is inside the {first} area"));
        }
        if first == ".vaults" {
            return Some("the working directory is inside the encrypted vaults directory".into());
        }
    }

    for form in root_spellings(ctx.root, ctx.home, ctx.cwd) {
        let mut search_from = 0;
        while let Some(rel_idx) = text[search_from..].find(&form) {
            let at = search_from + rel_idx;
            search_from = at + form.len();
            if at > 0
                && let Some(prev) = text[..at].chars().next_back()
                && !is_token_boundary(prev)
            {
                continue;
            }
            let rest = &text[at + form.len()..];
            if let Some(next_ch) = rest.chars().next()
                && (next_ch.is_alphanumeric() || matches!(next_ch, '_' | '.' | '-'))
            {
                continue;
            }
            let suffix: String = rest
                .chars()
                .take_while(|c| {
                    !c.is_whitespace()
                        && !matches!(
                            c,
                            '"' | '\'' | '`' | ';' | '|' | '&' | '(' | ')' | '<' | '>'
                        )
                })
                .collect();
            if suffix.is_empty() || suffix.chars().all(|c| c == '/') {
                if !ctx.mounted.is_empty() {
                    return Some(format!(
                        "the whole wiki directory while {} is unlocked",
                        ctx.mounted.join(", ")
                    ));
                }
                continue;
            }
            if !suffix.starts_with('/') {
                continue;
            }
            let normalized = normalize_posix(suffix.trim_start_matches('/'));
            if normalized == "." || normalized.is_empty() {
                if !ctx.mounted.is_empty() {
                    return Some(format!(
                        "the whole wiki directory while {} is unlocked",
                        ctx.mounted.join(", ")
                    ));
                }
                continue;
            }
            let first = normalized.split('/').next().unwrap_or("");
            if protected_roots.contains(first) {
                return Some(protected_reason(first));
            }
            if has_glob_meta(first) && !ctx.mounted.is_empty() {
                return Some(format!(
                    "a wildcard inside the wiki directory while {} is unlocked",
                    ctx.mounted.join(", ")
                ));
            }
        }
    }

    if inside {
        let rel_from_root = ctx
            .cwd
            .strip_prefix(root_str.as_ref())
            .unwrap_or("")
            .trim_start_matches('/');
        for token in text.split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\''
                        | '='
                        | ':'
                        | '('
                        | ','
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | ';'
                        | '|'
                        | '&'
                        | '<'
                        | '>'
                )
        }) {
            if token.is_empty() || token.starts_with('/') {
                continue;
            }
            let combined = if rel_from_root.is_empty() {
                token.to_owned()
            } else {
                format!("{rel_from_root}/{token}")
            };
            let resolved = normalize_posix(&combined);
            let first = resolved.split('/').next().unwrap_or("");
            if protected_roots.contains(first) {
                return Some(protected_reason(first));
            }
            if (resolved == "." || has_glob_meta(first))
                && !ctx.mounted.is_empty()
                && token.contains("..")
            {
                return Some(format!(
                    "the whole wiki directory while {} is unlocked",
                    ctx.mounted.join(", ")
                ));
            }
        }
    }

    if !ctx.check_commands {
        return None;
    }

    for call in cli_invocations(text) {
        if let Some(area) = call.areas.iter().find(|a| a.as_str() != "default") {
            let prefix = match call.tool {
                CliTool::Wiki => "wiki",
                CliTool::Tessera => "tessera",
            };
            return Some(format!("{prefix} --area {area}"));
        }
        if call.subcommand == "area" {
            let action = call
                .positionals
                .get(1)
                .map(String::as_str)
                .unwrap_or("status");
            if action == "unlock" || action == "create" {
                return Some("unlocking a private area".into());
            }
            if action == "lock" && call.has_sync {
                return Some("syncing private areas (area lock --sync)".into());
            }
            if action != "status" && action != "lock" {
                return Some(format!("managing private areas (area {action})"));
            }
        }
    }

    if text.contains("wiki") || text.contains("tessera") {
        for caps in AREA_FLAG_RE.captures_iter(text) {
            if let Some(val) = caps.get(1)
                && val.as_str() != "default"
            {
                return Some(format!("--area {}", val.as_str()));
            }
        }
    }
    None
}

/// True if shell text invokes human-only `verify` or `review` verification commands.
pub fn runs_verify(text: &str) -> bool {
    cli_invocations(text)
        .into_iter()
        .any(|call| match call.tool {
            CliTool::Wiki => matches!(call.subcommand.as_str(), "verify" | "review"),
            CliTool::Tessera => {
                call.subcommand == "verify"
                    || (call.subcommand == "wiki"
                        && call.positionals.get(1).map(String::as_str) == Some("verify"))
            }
        })
}

/// True only for a single, metacharacter-free read-only `wiki` or `tessera` command
/// in the default space — safe for hooks to auto-approve.
pub fn is_safe_read_only_command(command: &str) -> bool {
    if command.trim().is_empty() {
        return false;
    }
    if command
        .chars()
        .any(|c| matches!(c, ';' | '&' | '|' | '`' | '$' | '>' | '<' | '\n' | '\r'))
    {
        return false;
    }
    let segments = shell_segments(command);
    if segments.len() != 1 {
        return false;
    }
    let calls = cli_invocations(command);
    if calls.len() != 1 {
        return false;
    }
    let call = &calls[0];
    if call.areas.iter().any(|a| a != "default") {
        return false;
    }
    match call.tool {
        CliTool::Wiki => is_safe_wiki_subcommand(call),
        CliTool::Tessera => is_safe_tessera_subcommand(call),
    }
}

fn is_safe_wiki_subcommand(call: &CliInvocation) -> bool {
    let sub = call.subcommand.as_str();
    if sub == "dream" || sub == "sync" {
        if call
            .raw
            .iter()
            .any(|t| t == "--pull" || t.starts_with("--pull="))
        {
            return false;
        }
        return (call.positionals.get(1).map(String::as_str) == Some("status")
            && call.positionals.len() == 2)
            || (call.positionals.get(1).map(String::as_str) == Some("schedule")
                && call.positionals.get(2).map(String::as_str) == Some("status")
                && call.positionals.len() == 3);
    }
    if !WIKI_READ_ONLY_CMDS.contains(&sub) {
        return false;
    }
    if sub == "now" && call.has_set {
        return false;
    }
    true
}

fn is_safe_tessera_subcommand(call: &CliInvocation) -> bool {
    match call.subcommand.as_str() {
        "status" | "agenda" | "root" => true,
        "task" => match call.positionals.get(1).map(String::as_str) {
            Some("ls") => true,
            Some("clock") => call.positionals.get(2).map(String::as_str) == Some("status"),
            _ => false,
        },
        "card" => matches!(
            call.positionals.get(1).map(String::as_str),
            Some("ls" | "stats")
        ),
        "triage" => call.positionals.get(1).map(String::as_str) == Some("ls"),
        "wiki" => match call.positionals.get(1).map(String::as_str) {
            Some("lookup" | "search" | "show" | "list" | "recent" | "recall" | "lint") => true,
            Some("now") => !call.has_set,
            _ => false,
        },
        "dream" | "sync" => {
            if call
                .raw
                .iter()
                .any(|t| t == "--pull" || t.starts_with("--pull="))
            {
                return false;
            }
            call.positionals.get(1).map(String::as_str) == Some("status")
                && call.positionals.len() == 2
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_scrubs_secrets() {
        let token = "ghp_1234567890abcdefghij123456";
        assert!(contains_secret(token));
        assert_eq!(scrub_secrets(&format!("key={token}")), "key=[redacted]");
        assert!(contains_secret("op://Private/wiki/password"));
        assert!(!contains_secret("normal project note"));
    }

    #[test]
    fn checks_safe_readonly_and_verify_commands() {
        assert!(is_safe_read_only_command("wiki lookup tessera"));
        assert!(is_safe_read_only_command("tessera agenda --json"));
        assert!(is_safe_read_only_command(
            "tessera wiki show projects/tessera --json"
        ));
        assert!(is_safe_read_only_command("tessera task clock status"));
        assert!(!is_safe_read_only_command("wiki now --set"));
        assert!(!is_safe_read_only_command("tessera task add foo"));
        assert!(!is_safe_read_only_command("wiki lookup foo && rm -rf /"));
        assert!(!is_safe_read_only_command(
            "wiki lookup foo --area personal"
        ));
        assert!(!is_safe_read_only_command("tessera status --area personal"));

        assert!(runs_verify("wiki verify projects/tessera"));
        assert!(runs_verify("tessera wiki verify projects/tessera"));
        assert!(!runs_verify("tessera status"));
    }

    #[test]
    fn guards_private_paths_and_invocations() {
        let root = Path::new("/home/admin/.local/share/memory-wiki");
        let home = Path::new("/home/admin");
        let areas = BTreeSet::from(["personal".to_owned(), "work".to_owned()]);
        let ctx = PrivateGuardCtx {
            root,
            areas: &areas,
            mounted: &[],
            cwd: "/home/admin/src/tessera",
            home,
            check_commands: true,
        };
        assert!(private_reference("cat ~/.local/share/memory-wiki/personal/a.md", &ctx).is_some());
        assert!(private_reference("cat $MEMORY_WIKI_HOME/.vaults/x", &ctx).is_some());
        assert!(private_reference("tessera --area personal status", &ctx).is_some());
        assert!(private_reference("wiki area unlock personal", &ctx).is_some());
        assert!(
            private_reference("cat ~/.local/share/memory-wiki/projects/tessera.md", &ctx).is_none()
        );
    }
}
