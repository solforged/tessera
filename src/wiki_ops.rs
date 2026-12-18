//! Native OKF v0.3 writer, surgical frontmatter editor, `index.md` / `log.md`
//! maintenance, `lint`, `now.md`, ranked `lookup`, and lexical prompt `recall`.
//!
//! Replaces Node `memory-wiki`'s `write.js`, `frontmatter.js`, `lint.js`,
//! `lookup.js`, and `init.js` while keeping 100% on-disk and format parity.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jiff::Timestamp;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value as YamlValue;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::calendar;
use crate::config::{AppConfig, CONFIG_FILE, LOCAL_CONFIG_FILE, VAULT_DIR, home_dir};
use crate::error::{Result, TesseraError, validation};
use crate::lock::{WriteLock, git_commit_files};
use crate::model::{Staleness, TrustTier, WikiEntry};
use crate::okf::{parse_okf_timestamp_ms, scan_okf_area, split_frontmatter};
use crate::policy::{PrivateGuardCtx, contains_secret, private_reference};

pub const NOW_FILE: &str = "now.md";
pub const ALIASES_KEY: &str = "x-memory-wiki-aliases";

pub const ROOT_INDEX: &str = "---\nokf_version: \"0.3\"\ntitle: wiki\ndescription: Personal knowledge base for agents and their human. Look names, projects and jargon up here before guessing.\n---\n";

const DEFAULT_AGENTS_MD: &str = "# Wiki\n\nThis repository holds an OKF v0.3 personal knowledge base managed by Tessera.\nUse `tessera` CLI commands to read, capture, lint, and sync entries.\n";

const NON_CONCEPT_PAGES: &[&str] = &[
    "AGENTS.md",
    "CODE_OF_CONDUCT.md",
    "CONTRIBUTING.md",
    "LICENSE.md",
    "README.md",
    "SKILL.md",
    NOW_FILE,
];

static MD_LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!?\[[^\]]*\]\(([^)\s]+)(?:\s+[^)]*)?\)").expect("valid regex"));
static WIKILINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([^\[\]]+)\]\]").expect("valid regex"));
static GLOSSARY_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*[-*]\s+\*\*(.+?)\*\*(?:\s*\(([^)]+)\))?\s*:\s*(.+?)\s*$")
        .expect("valid glossary regex")
});
static SLUG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]*$").expect("valid slug regex"));

/// Maps a canonical OKF concept type (case-insensitively) to `(CanonicalType, dir)`.
pub fn type_dir(raw: &str) -> Option<(&'static str, &'static str)> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "concept" => Some(("Concept", "concepts")),
        "entity" => Some(("Entity", "entities")),
        "project" => Some(("Project", "projects")),
        "investigation" => Some(("Investigation", "investigations")),
        "source" => Some(("Source", "sources")),
        _ => None,
    }
}

pub fn is_valid_actor(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return false;
    }
    if let Some((a, b)) = s.split_once('/') {
        return !a.is_empty() && !b.is_empty();
    }
    if let Some((a, b)) = s.split_once(':') {
        return !a.is_empty() && !b.is_empty();
    }
    false
}

pub fn file_sha256(text: &str) -> String {
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    let bytes = h.finalize();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn slug_of(title: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in title.nfkd() {
        if unicode_normalization::char::is_combining_mark(ch) {
            continue;
        }
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').chars().take(80).collect()
}

/// Case-, punctuation-, and spacing-insensitive normalization matching `lookup.js`.
/// `+` and `#` remain significant (e.g. `c++`, `c#`).
pub fn normalize_key(text: &str) -> String {
    let mut out = String::new();
    let mut last_space = true;
    for ch in text.nfkc() {
        if ch.is_alphanumeric() || ch == '+' || ch == '#' {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_owned()
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn escape_md_link_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '[' | ']' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn encode_uri_path(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn utc_iso_seconds(now: Timestamp) -> String {
    let s = now.to_string();
    if let Some((head, _)) = s.split_once('.') {
        format!("{head}Z")
    } else {
        s
    }
}

// ---- Surgical YAML frontmatter editor -----------------------------------------------------------

#[derive(Debug, Clone)]
pub enum FmValue {
    Plain(String),
    Quoted(String),
    FlowList(Vec<String>),
    Stamp { by: String, at: String },
    Sources(Vec<String>),
    Delete,
}

fn yaml_scalar(val: &str) -> String {
    let needs_quote = val.is_empty()
        || val.starts_with([
            ' ', '-', '?', ':', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '[', '{',
        ])
        || val.ends_with(' ')
        || val.contains(": ")
        || val.contains(" #")
        || val.contains('\n')
        || matches!(
            val.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "~"
        )
        || val.parse::<f64>().is_ok();
    if needs_quote {
        yaml_quoted(val)
    } else {
        val.to_owned()
    }
}

fn yaml_quoted(val: &str) -> String {
    let mut out = String::with_capacity(val.len() + 2);
    out.push('"');
    for ch in val.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn render_fm_pair(key: &str, value: &FmValue) -> String {
    match value {
        FmValue::Delete => String::new(),
        FmValue::Plain(s) => format!("{key}: {}\n", yaml_scalar(s)),
        FmValue::Quoted(s) => format!("{key}: {}\n", yaml_quoted(s)),
        FmValue::FlowList(items) => {
            let inner: Vec<String> = items.iter().map(|s| yaml_scalar(s)).collect();
            format!("{key}: [{}]\n", inner.join(", "))
        }
        FmValue::Stamp { by, at } => {
            format!(
                "{key}: {{ by: {}, at: {} }}\n",
                yaml_quoted(by),
                yaml_quoted(at)
            )
        }
        FmValue::Sources(resources) => {
            if resources.is_empty() {
                return format!("{key}: []\n");
            }
            let mut out = format!("{key}:\n");
            for r in resources {
                out.push_str(&format!("  - resource: {}\n", yaml_scalar(r)));
            }
            out
        }
    }
}

/// Finds `(start_byte, end_byte)` line spans of top-level keys in block YAML frontmatter.
fn frontmatter_key_spans(yaml: &str) -> BTreeMap<String, (usize, usize)> {
    let mut starts: Vec<(String, usize)> = Vec::new();
    let mut offset = 0;
    for line in yaml.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if !trimmed.is_empty()
            && !trimmed.starts_with(' ')
            && !trimmed.starts_with('\t')
            && !trimmed.starts_with('#')
            && let Some((key, _)) = trimmed.split_once(':')
            && !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            starts.push((key.to_owned(), offset));
        }
        offset += line.len();
    }
    let mut spans = BTreeMap::new();
    for i in 0..starts.len() {
        let (ref key, start) = starts[i];
        let end = if i + 1 < starts.len() {
            starts[i + 1].1
        } else {
            yaml.len()
        };
        spans.insert(key.clone(), (start, end));
    }
    spans
}

pub fn compose_frontmatter(pairs: &[(&str, FmValue)], body: Option<&str>) -> String {
    let mut yaml = String::new();
    for (k, v) in pairs {
        yaml.push_str(&render_fm_pair(k, v));
    }
    let trimmed = body.unwrap_or("").trim();
    if trimmed.is_empty() {
        format!("---\n{yaml}---\n")
    } else {
        format!("---\n{yaml}---\n\n{trimmed}\n")
    }
}

/// Surgically updates top-level keys in existing frontmatter, keeping untouched keys/comments byte-for-byte.
pub fn edit_frontmatter(raw: &str, pairs: &[(&str, FmValue)]) -> Result<String> {
    let (Some(yaml_slice), body) = split_frontmatter(raw) else {
        return Err(validation("file has no YAML frontmatter to edit"));
    };
    let mut yaml = yaml_slice.to_owned();
    if !yaml.is_empty() && !yaml.ends_with('\n') {
        yaml.push('\n');
    }
    let spans = frontmatter_key_spans(&yaml);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut added = String::new();

    for (key, value) in pairs {
        if let Some(&(start, end)) = spans.get(*key) {
            edits.push((start, end, render_fm_pair(key, value)));
        } else if !matches!(value, FmValue::Delete) {
            added.push_str(&render_fm_pair(key, value));
        }
    }

    edits.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (start, end, replacement) in edits {
        yaml.replace_range(start..end, &replacement);
    }
    yaml.push_str(&added);
    Ok(format!("---\n{yaml}---\n{body}"))
}

/// Appends a `{ by, at }` verification stamp to the `verified` sequence in frontmatter.
pub fn append_verified_stamp(raw: &str, by: &str, at: &str) -> Result<String> {
    let (Some(yaml_slice), body) = split_frontmatter(raw) else {
        return Err(validation("file has no YAML frontmatter to edit"));
    };
    let mut yaml = yaml_slice.to_owned();
    if !yaml.is_empty() && !yaml.ends_with('\n') {
        yaml.push('\n');
    }
    let stamp_str = format!("{{ by: {}, at: {} }}", yaml_quoted(by), yaml_quoted(at));
    let spans = frontmatter_key_spans(&yaml);
    if let Some(&(start, end)) = spans.get("verified") {
        let block = &yaml[start..end];
        let lines: Vec<&str> = block.lines().collect();
        if lines.len() > 1 && lines[1].trim_start().starts_with('-') {
            let indent: String = lines[1].chars().take_while(|c| *c == ' ').collect();
            let addition = format!("{indent}- {stamp_str}\n");
            yaml.insert_str(end, &addition);
            return Ok(format!("---\n{yaml}---\n{body}"));
        }
        // Parse any existing inline/single verified entry and promote to block sequence.
        let mut items = Vec::new();
        if let Ok(YamlValue::Mapping(m)) = serde_yaml_ng::from_str::<YamlValue>(block)
            && let Some(val) = m.get(YamlValue::String("verified".into()))
        {
            let existing: Vec<&YamlValue> = match val {
                YamlValue::Sequence(seq) => seq.iter().collect(),
                YamlValue::Null => Vec::new(),
                other => vec![other],
            };
            for ev in existing {
                if let Some(ev_map) = ev.as_mapping()
                    && let (Some(eb), Some(ea)) = (
                        ev_map
                            .get(YamlValue::String("by".into()))
                            .and_then(YamlValue::as_str),
                        ev_map
                            .get(YamlValue::String("at".into()))
                            .and_then(YamlValue::as_str),
                    )
                {
                    items.push(format!(
                        "  - {{ by: {}, at: {} }}\n",
                        yaml_quoted(eb),
                        yaml_quoted(ea)
                    ));
                }
            }
        }
        items.push(format!("  - {stamp_str}\n"));
        let replacement = format!("verified:\n{}", items.concat());
        yaml.replace_range(start..end, &replacement);
        return Ok(format!("---\n{yaml}---\n{body}"));
    }

    yaml.push_str(&format!("verified:\n  - {stamp_str}\n"));
    Ok(format!("---\n{yaml}---\n{body}"))
}

// ---- Atomic multi-file staging & rollback -------------------------------------------------------

struct FileChanges {
    before: Vec<(PathBuf, Option<String>)>,
}

impl FileChanges {
    fn new() -> Self {
        Self { before: Vec::new() }
    }

    fn write(&mut self, path: &Path, content: &str) -> Result<()> {
        let prev = match fs::read_to_string(path) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(TesseraError::Io(e)),
        };
        if prev.as_deref() == Some(content) {
            return Ok(());
        }
        if !self.before.iter().any(|(p, _)| p == path) {
            self.before.push((path.to_path_buf(), prev));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, content)?;
        Ok(())
    }

    fn paths(&self) -> Vec<PathBuf> {
        self.before.iter().map(|(p, _)| p.clone()).collect()
    }

    fn rollback(&self) {
        for (path, prev) in self.before.iter().rev() {
            match prev {
                Some(old) => {
                    let _ = fs::write(path, old);
                }
                None => {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }

    fn commit_or_rollback(
        &self,
        area_root: &Path,
        message: &str,
        commit_git: bool,
    ) -> Result<bool> {
        if !commit_git || self.before.is_empty() {
            return Ok(false);
        }
        let paths = self.paths();
        match git_commit_files(area_root, &paths, message) {
            Ok(committed) => Ok(committed),
            Err(err) => {
                self.rollback();
                Err(err)
            }
        }
    }
}

// ---- log.md and index.md generation -------------------------------------------------------------

pub fn update_log_text(existing: Option<&str>, date: &str, entry: &str) -> String {
    let heading = format!("## {date}");
    let Some(raw) = existing else {
        return format!("# Update Log\n\n{heading}\n\n* {entry}\n");
    };
    let mut lines: Vec<String> = raw.split('\n').map(str::to_owned).collect();
    if let Some(first) = lines.iter().position(|l| l.starts_with("## ")) {
        if lines[first].trim() == heading {
            let mut at = first + 1;
            while at < lines.len() && lines[at].trim().is_empty() {
                at += 1;
            }
            let section_end = lines[at..]
                .iter()
                .position(|l| l.starts_with("## "))
                .map_or(lines.len(), |offset| at + offset);
            let want = entry.trim();
            let already_logged = lines[at..section_end].iter().any(|l| {
                l.trim()
                    .strip_prefix("* ")
                    .or_else(|| l.trim().strip_prefix("- "))
                    .is_some_and(|item| item.trim() == want)
            });
            if !already_logged {
                lines.insert(at, format!("* {entry}"));
            }
        } else {
            lines.splice(
                first..first,
                [heading, String::new(), format!("* {entry}"), String::new()],
            );
        }
    } else {
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        lines.push(String::new());
        lines.push(heading);
        lines.push(String::new());
        lines.push(format!("* {entry}"));
        lines.push(String::new());
    }
    let mut out = lines.join("\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Sort key for entry lines in `index.md`: case-insensitive, lowercase first on
/// ties. The JS memory-wiki orders them with `localeCompare`, and both tools
/// rebuild the index after every sync, so a different order makes them undo
/// each other's index in a new commit on each pass. Matches `localeCompare`
/// for letters, digits, spaces and common punctuation, not for accented
/// letters.
fn index_title_key(title: &str) -> (String, std::cmp::Reverse<String>) {
    (title.to_lowercase(), std::cmp::Reverse(title.to_owned()))
}

/// Renders every OKF §8 `index.md` for `area`, preserving root frontmatter.
pub fn render_indexes(
    cfg: &AppConfig,
    area: &str,
    now_ms: i64,
) -> Result<BTreeMap<PathBuf, String>> {
    let area_root = cfg.area_root(area)?;
    let scanned = scan_okf_area(&area_root, area, &cfg.private_areas, now_ms)?;

    #[derive(Default)]
    struct DirNode {
        files: Vec<WikiEntry>,
        subdirs: BTreeMap<String, usize>,
    }

    let mut dirs: BTreeMap<String, DirNode> = BTreeMap::new();
    dirs.entry(String::new()).or_default();

    for entry in scanned.entries {
        let mut dir = match entry.rel_path.rsplit_once('/') {
            Some((d, _)) => d.to_owned(),
            None => String::new(),
        };
        dirs.entry(dir.clone()).or_default().files.push(entry);
        while !dir.is_empty() {
            let (parent, name) = match dir.rsplit_once('/') {
                Some((p, n)) => (p.to_owned(), n.to_owned()),
                None => (String::new(), dir.clone()),
            };
            *dirs
                .entry(parent.clone())
                .or_default()
                .subdirs
                .entry(name)
                .or_insert(0) += 1;
            dir = parent;
        }
    }

    let mut out = BTreeMap::new();
    for (dir, node) in dirs {
        let mut sections = Vec::new();
        if !node.subdirs.is_empty() {
            let lines: Vec<String> = node
                .subdirs
                .iter()
                .map(|(name, count)| {
                    let noun = if *count == 1 { "document" } else { "documents" };
                    format!(
                        "* [{}]({}/) - {} {}",
                        escape_md_link_text(name),
                        encode_uri_path(name),
                        count,
                        noun
                    )
                })
                .collect();
            sections.push(format!("# Directories\n\n{}", lines.join("\n")));
        }
        let mut types: Vec<String> = node
            .files
            .iter()
            .map(|e| e.entry_type.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        types.sort();
        for t in types {
            let mut matching: Vec<&WikiEntry> =
                node.files.iter().filter(|e| e.entry_type == t).collect();
            matching.sort_by_cached_key(|e| index_title_key(&e.title));
            let lines: Vec<String> = matching
                .into_iter()
                .map(|e| {
                    let base = e.rel_path.rsplit('/').next().unwrap_or(&e.rel_path);
                    let about = if e.description.is_empty() {
                        String::new()
                    } else {
                        format!(" - {}", one_line(&e.description))
                    };
                    format!(
                        "* [{}]({}){}",
                        escape_md_link_text(&e.title),
                        encode_uri_path(base),
                        about
                    )
                })
                .collect();
            sections.push(format!("# {t}\n\n{}", lines.join("\n")));
        }

        let abs = if dir.is_empty() {
            area_root.join("index.md")
        } else {
            area_root.join(&dir).join("index.md")
        };
        let body = sections.join("\n\n");
        if dir.is_empty() && area == "default" {
            let existing = fs::read_to_string(&abs).unwrap_or_else(|_| ROOT_INDEX.to_owned());
            let head = match split_frontmatter(&existing) {
                (Some(fm), _) => format!("---\n{fm}---\n"),
                (None, _) => ROOT_INDEX.to_owned(),
            };
            let full = if body.is_empty() {
                head
            } else {
                format!("{head}\n{body}\n")
            };
            out.insert(abs, full);
        } else if !body.is_empty() {
            out.insert(abs, format!("{body}\n"));
        }
    }
    Ok(out)
}

fn finalize_okf_write(
    cfg: &AppConfig,
    area: &str,
    changes: &mut FileChanges,
    now: Timestamp,
    log_entry: &str,
    commit_msg: &str,
    commit_git: bool,
) -> Result<bool> {
    let area_root = cfg.area_root(area)?;
    let log_path = area_root.join("log.md");
    let prev_log = fs::read_to_string(&log_path).ok();
    let date = calendar::local_today();
    let next_log = update_log_text(prev_log.as_deref(), &date, log_entry);
    changes.write(&log_path, &next_log)?;

    for (abs, text) in render_indexes(cfg, area, now.as_millisecond())? {
        changes.write(&abs, &text)?;
    }

    changes.commit_or_rollback(&area_root, commit_msg, commit_git)
}

pub fn reindex_indexes(
    cfg: &AppConfig,
    areas: &[String],
    commit_git: bool,
) -> Result<Vec<PathBuf>> {
    let now_ms = Timestamp::now().as_millisecond();
    let mut written = Vec::new();
    for area in areas {
        let area_root = cfg.area_root(area)?;
        let _lock = WriteLock::acquire(&area_root)?;
        let mut changes = FileChanges::new();
        for (abs, text) in render_indexes(cfg, area, now_ms)? {
            changes.write(&abs, &text)?;
        }
        let changed = changes.paths();
        changes.commit_or_rollback(&area_root, "Rebuild the index", commit_git)?;
        written.extend(changed);
    }
    Ok(written)
}

// ---- Wiki init ----------------------------------------------------------------------------------

pub fn init_wiki(root: &Path, human: &str, commit_git: bool) -> Result<()> {
    if root.join("index.md").exists() {
        return Err(validation(format!(
            "{} already holds a wiki",
            root.display()
        )));
    }
    fs::create_dir_all(root)?;
    let date = calendar::local_today();
    let settings = format!(
        concat!(
            "# Tessera settings. Dot-files are outside the OKF bundle.\n\n",
            "# Who verify records as the reviewer.\n",
            "human: {human}\n\n",
            "# Private areas: encrypted vaults mounted at <root>/<name> while unlocked.\n",
            "areas:\n",
            "  personal:\n",
            "    image: {vault_dir}/personal.sparsebundle\n",
            "    vault: {vault_dir}/personal.gocryptfs\n",
            "    size: 2g\n",
            "    passphrase: [op, read, \"op://Private/tessera personal/password\"]\n",
            "  work:\n",
            "    image: {vault_dir}/work.sparsebundle\n",
            "    vault: {vault_dir}/work.gocryptfs\n",
            "    size: 2g\n",
            "    passphrase: [op, read, \"op://Private/tessera work/password\"]\n",
        ),
        human = human,
        vault_dir = VAULT_DIR,
    );
    let gitignore = format!(
        "/{VAULT_DIR}/\n/{LOCAL_CONFIG_FILE}\n/.wiki-write.lock/\n/personal/\n/work/\n\
         /.obsidian/workspace.json\n/.obsidian/workspace-mobile.json\n/.obsidian/cache\n\
         /.obsidian/plugins/\n/.trash/\n.DS_Store\n"
    );
    let files: Vec<(&str, String)> = vec![
        ("index.md", ROOT_INDEX.to_owned()),
        (
            "log.md",
            format!("# Update Log\n\n## {date}\n\n* **Initialization**: Created the wiki.\n"),
        ),
        ("AGENTS.md", DEFAULT_AGENTS_MD.to_owned()),
        (CONFIG_FILE, settings),
        (".gitignore", gitignore),
    ];
    let mut paths = Vec::new();
    for (name, content) in &files {
        let p = root.join(name);
        fs::write(&p, content)?;
        paths.push(p);
    }
    if commit_git {
        let status = std::process::Command::new("git")
            .args(["-C"])
            .arg(root)
            .args(["init", "--quiet"])
            .output()?;
        if !status.status.success() {
            return Err(TesseraError::Git(
                String::from_utf8_lossy(&status.stderr).trim().to_owned(),
            ));
        }
        git_commit_files(root, &paths, "Initialize the wiki")?;
    }
    Ok(())
}

// ---- Capture, Deprecate, Verify, Now, Recent ----------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaptureRequest {
    pub by: String,
    pub id: Option<String>,
    pub entry_type: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub body: Option<String>,
    #[serde(default)]
    pub aliases: Option<Vec<String>>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub sources: Option<Vec<String>>,
    #[serde(default)]
    pub replace_lists: bool,
    pub resource: Option<String>,
    pub stale_after: Option<String>,
    pub slug: Option<String>,
    pub area: Option<String>,
    #[serde(default)]
    pub preview: bool,
    pub if_match: Option<String>,
    /// Optional `x-tessera-*` fields when capturing `type: Source`.
    pub source_kind: Option<String>,
    #[serde(default)]
    pub source_authors: Vec<String>,
    pub source_year: Option<String>,
    pub source_citation_key: Option<String>,
    pub source_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureReceipt {
    pub id: String,
    pub path: PathBuf,
    pub area: String,
    pub created: bool,
    pub was_stable: bool,
    pub status: String,
    pub tier: TrustTier,
    pub revision: String,
    pub committed: bool,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeprecateRequest {
    pub id: String,
    pub by: String,
    pub superseded_by: Option<String>,
    pub area: Option<String>,
    #[serde(default)]
    pub preview: bool,
    pub if_match: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeprecateReceipt {
    pub id: String,
    pub path: PathBuf,
    pub area: String,
    pub superseded_by: Option<String>,
    pub revision: String,
    pub committed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReceipt {
    pub id: String,
    pub area: String,
    pub status: String,
    pub tier: TrustTier,
    pub committed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NowPage {
    pub area: String,
    #[serde(rename = "ref")]
    pub ref_path: String,
    pub path: PathBuf,
    pub text: String,
    pub bytes: usize,
    pub limit: usize,
    pub truncated: bool,
    pub stale_after: Option<String>,
    pub staleness: Staleness,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentLogEntry {
    pub area: String,
    pub date: String,
    pub entry: String,
}

fn check_default_leak(cfg: &AppConfig, text: &str) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    if contains_secret(text) {
        return Err(TesseraError::Policy(
            "refused: default-space entries must not contain credentials, keys, or tokens".into(),
        ));
    }
    if !cfg.private_areas.is_empty() {
        let home = home_dir();
        let ctx = PrivateGuardCtx {
            root: &cfg.wiki_root,
            areas: &cfg.private_areas,
            mounted: &[],
            cwd: "",
            home: &home,
            check_commands: false,
        };
        if let Some(reason) = private_reference(text, &ctx) {
            return Err(TesseraError::Policy(format!(
                "refused: default-space entries must not reference private content ({reason})"
            )));
        }
    }
    Ok(())
}

fn resolve_link_target(target: &str, from_rel: &str) -> LinkResolution {
    let stripped = target.split('#').next().unwrap_or("").trim();
    if stripped.is_empty()
        || stripped.contains("://")
        || stripped.starts_with("mailto:")
        || stripped.starts_with("session:")
    {
        return LinkResolution::External;
    }
    let mut stack: Vec<&str> = Vec::new();
    if let Some(abs) = stripped.strip_prefix('/') {
        for seg in abs.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    if stack.pop().is_none() {
                        return LinkResolution::Outside;
                    }
                }
                other => stack.push(other),
            }
        }
    } else {
        if let Some((parent, _)) = from_rel.rsplit_once('/') {
            for seg in parent.split('/') {
                if !seg.is_empty() {
                    stack.push(seg);
                }
            }
        }
        for seg in stripped.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    if stack.pop().is_none() {
                        return LinkResolution::Outside;
                    }
                }
                other => stack.push(other),
            }
        }
    }
    LinkResolution::Internal(stack.join("/"))
}

enum LinkResolution {
    External,
    Outside,
    Internal(String),
}

fn extract_raw_links(body: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for (idx, line) in body.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let cleaned = strip_inline_code(line);
        for caps in MD_LINK_RE.captures_iter(&cleaned) {
            if caps.get(0).is_some_and(|m| m.as_str().starts_with('!')) {
                continue;
            }
            if let Some(m) = caps.get(1) {
                out.push((idx + 1, m.as_str().to_owned()));
            }
        }
    }
    out
}

fn extract_wikilinks(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let cleaned = strip_inline_code(line);
        for m in WIKILINK_RE.find_iter(&cleaned) {
            out.push(m.as_str().to_owned());
        }
    }
    out
}

fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
        } else if !in_code {
            out.push(ch);
        }
    }
    out
}

fn merge_unique_strings(
    existing: &[String],
    incoming: &[String],
    norm: impl Fn(&str) -> String,
) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for item in existing.iter().chain(incoming.iter()) {
        let trimmed = item.trim();
        let key = norm(trimmed);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        out.push(trimmed.to_owned());
    }
    out
}

fn normalize_source_resource(raw: &str) -> String {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix("resource:")
        && !rest.starts_with("//")
    {
        return rest.trim().to_owned();
    }
    t.to_owned()
}

fn existing_sources_from_raw(raw: &str) -> Vec<String> {
    let (Some(yaml), _) = split_frontmatter(raw) else {
        return Vec::new();
    };
    let Ok(YamlValue::Mapping(fm)) = serde_yaml_ng::from_str::<YamlValue>(yaml) else {
        return Vec::new();
    };
    let Some(val) = fm.get(YamlValue::String("sources".into())) else {
        return Vec::new();
    };
    let list: Vec<&YamlValue> = match val {
        YamlValue::Sequence(seq) => seq.iter().collect(),
        YamlValue::Null => Vec::new(),
        other => vec![other],
    };
    let mut out = Vec::new();
    for item in list {
        if let Some(s) = item.as_str() {
            let clean = normalize_source_resource(s);
            if !clean.is_empty() {
                out.push(clean);
            }
        } else if let Some(m) = item.as_mapping()
            && let Some(s) = m
                .get(YamlValue::String("resource".into()))
                .and_then(YamlValue::as_str)
        {
            let clean = normalize_source_resource(s);
            if !clean.is_empty() {
                out.push(clean);
            }
        }
    }
    out
}

fn check_name_clash(entries: &[WikiEntry], names: &[String], self_rel: Option<&str>) -> Result<()> {
    let wanted: BTreeSet<String> = names
        .iter()
        .map(|s| normalize_key(s))
        .filter(|s| !s.is_empty())
        .collect();
    for e in entries {
        if Some(e.rel_path.as_str()) == self_rel {
            continue;
        }
        for name in std::iter::once(&e.title).chain(e.aliases.iter()) {
            if wanted.contains(&normalize_key(name)) {
                return Err(validation(format!(
                    "\"{name}\" already names {}; update that concept instead",
                    e.id
                )));
            }
        }
    }
    Ok(())
}

pub fn find_entry<'a>(entries: &'a [WikiEntry], query: &str) -> Option<&'a WikiEntry> {
    let needle = query.trim().trim_end_matches(".md");
    if let Some(hit) = entries.iter().find(|e| e.id == needle) {
        return Some(hit);
    }
    entries.iter().find(|e| {
        e.id.rsplit('/')
            .next()
            .is_some_and(|slug| slug.eq_ignore_ascii_case(needle))
    })
}

fn validate_capture_content(
    cfg: &AppConfig,
    area: &str,
    area_root: &Path,
    rel: &str,
    blob: &str,
    body: Option<&str>,
    sources: &[String],
) -> Result<Vec<String>> {
    if area == "default" {
        check_default_leak(cfg, blob)?;
    }
    let mut warnings = Vec::new();
    if let Some(text) = body {
        for (_, target) in extract_raw_links(text) {
            match resolve_link_target(&target, rel) {
                LinkResolution::External => {}
                LinkResolution::Outside => {
                    warnings.push(format!("link \"{target}\" leaves the wiki root"));
                }
                LinkResolution::Internal(resolved) => {
                    if area == "default"
                        && let Some(first) = resolved.split('/').next()
                        && cfg.private_areas.contains(first)
                    {
                        return Err(TesseraError::Policy(format!(
                            "link \"{target}\" leads from the default space into a private area"
                        )));
                    }
                    if !resolved.is_empty()
                        && resolved != rel
                        && !area_root.join(&resolved).exists()
                    {
                        warnings.push(format!("link \"{target}\" has no target ({resolved})"));
                    }
                }
            }
        }
        let wl = extract_wikilinks(text);
        if let Some(first) = wl.first() {
            warnings.push(format!(
                "contains wikilink {first}; OKF requires relative Markdown links such as [Title](../entities/slug.md)"
            ));
        }
    }
    for src in sources {
        if src.starts_with('/')
            && let LinkResolution::Internal(resolved) = resolve_link_target(src, rel)
            && !area_root.join(&resolved).exists()
        {
            warnings.push(format!(
                "source \"{src}\" starts with \"/\" (OKF treats leading \"/\" as bundle-root-relative); use \"<repo>/<path>\" for local repo files"
            ));
        }
    }
    Ok(warnings)
}

pub fn capture(cfg: &AppConfig, req: CaptureRequest, commit_git: bool) -> Result<CaptureReceipt> {
    if !is_valid_actor(&req.by) {
        return Err(validation(
            "by must be an actor: \"<producer>/<version>\" or \"<scheme>:<id>\" (§7)",
        ));
    }
    if let Some(sa) = &req.stale_after
        && parse_okf_timestamp_ms(sa).is_none()
    {
        return Err(validation(
            "stale_after must be an RFC 3339 date or date-time with an offset",
        ));
    }

    let area = req.area.as_deref().unwrap_or("default").to_owned();
    let area_root = cfg.area_root(&area)?;
    let now = Timestamp::now();
    let now_ms = now.as_millisecond();
    let at = utc_iso_seconds(now);

    let _lock = if req.preview {
        None
    } else {
        Some(WriteLock::acquire(&area_root)?)
    };

    let scanned = scan_okf_area(&area_root, &area, &cfg.private_areas, now_ms)?;

    let incoming_aliases = req.aliases.as_ref().map(|v| {
        v.iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    });
    let incoming_tags = req.tags.as_ref().map(|v| {
        v.iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    });
    let incoming_sources = req.sources.as_ref().map(|v| {
        v.iter()
            .map(|s| normalize_source_resource(s))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    });

    if let Some(target_id) = &req.id {
        let existing = find_entry(&scanned.entries, target_id)
            .ok_or_else(|| TesseraError::NotFound(format!("concept \"{target_id}\"")))?;
        let abs = area_root.join(&existing.rel_path);
        let existing_raw = fs::read_to_string(&abs)?;
        let rev = file_sha256(&existing_raw);
        if let Some(expected) = &req.if_match
            && expected != &rev
        {
            return Err(validation(format!(
                "{} changed since preview; preview again before writing",
                existing.id
            )));
        }

        let title_opt = req.title.as_deref().map(one_line).filter(|s| !s.is_empty());
        let desc_opt = req
            .description
            .as_deref()
            .map(one_line)
            .filter(|s| !s.is_empty());

        let final_aliases = incoming_aliases.as_ref().map(|inc| {
            if req.replace_lists {
                merge_unique_strings(&[], inc, normalize_key)
            } else {
                merge_unique_strings(&existing.aliases, inc, normalize_key)
            }
        });
        let final_tags = incoming_tags.as_ref().map(|inc| {
            if req.replace_lists {
                merge_unique_strings(&[], inc, |s| s.to_ascii_lowercase())
            } else {
                merge_unique_strings(&existing.tags, inc, |s| s.to_ascii_lowercase())
            }
        });
        let final_sources = incoming_sources.as_ref().map(|inc| {
            if req.replace_lists {
                merge_unique_strings(&[], inc, |s| s.to_owned())
            } else {
                let prev = existing_sources_from_raw(&existing_raw);
                merge_unique_strings(&prev, inc, |s| s.to_owned())
            }
        });

        let mut blob_parts: Vec<String> = Vec::new();
        if let Some(t) = &title_opt {
            blob_parts.push(t.clone());
        }
        if let Some(d) = &desc_opt {
            blob_parts.push(d.clone());
        }
        if let Some(b) = &req.body {
            blob_parts.push(b.clone());
        }
        if let Some(a) = &incoming_aliases {
            blob_parts.extend(a.iter().cloned());
        }
        if let Some(t) = &incoming_tags {
            blob_parts.extend(t.iter().cloned());
        }
        if let Some(s) = &incoming_sources {
            blob_parts.extend(s.iter().cloned());
        }
        let warnings = validate_capture_content(
            cfg,
            &area,
            &area_root,
            &existing.rel_path,
            &blob_parts.join("\n"),
            req.body.as_deref(),
            incoming_sources.as_deref().unwrap_or(&[]),
        )?;

        let mut check_names = Vec::new();
        if let Some(t) = &title_opt {
            check_names.push(t.clone());
        }
        if let Some(al) = &final_aliases {
            check_names.extend(al.iter().cloned());
        }
        check_name_clash(&scanned.entries, &check_names, Some(&existing.rel_path))?;

        let mut pairs: Vec<(&str, FmValue)> = Vec::new();
        if let Some(t) = &title_opt {
            pairs.push(("title", FmValue::Plain(t.clone())));
        }
        if let Some(d) = &desc_opt {
            pairs.push(("description", FmValue::Plain(d.clone())));
        }
        if let Some(res) = &req.resource {
            pairs.push(("resource", FmValue::Plain(res.clone())));
        }
        if let Some(tags) = &final_tags {
            pairs.push(("tags", FmValue::FlowList(tags.clone())));
        }
        if let Some(aliases) = &final_aliases {
            pairs.push((ALIASES_KEY, FmValue::FlowList(aliases.clone())));
        }
        pairs.push(("status", FmValue::Plain("draft".into())));
        pairs.push((
            "generated",
            FmValue::Stamp {
                by: req.by.clone(),
                at: at.clone(),
            },
        ));
        if let Some(sa) = &req.stale_after {
            pairs.push(("stale_after", FmValue::Quoted(sa.clone())));
        }
        if let Some(srcs) = &final_sources {
            pairs.push(("sources", FmValue::Sources(srcs.clone())));
        }

        let mut after = edit_frontmatter(&existing_raw, &pairs)?;
        if let Some(body_in) = &req.body {
            let (Some(fm), _) = split_frontmatter(&after) else {
                return Err(validation("missing frontmatter after edit"));
            };
            let trimmed = body_in.trim();
            after = if trimmed.is_empty() {
                format!("---\n{fm}---\n")
            } else {
                format!("---\n{fm}---\n\n{trimmed}\n")
            };
        }

        let was_stable = existing.status == "stable";
        if req.preview {
            return Ok(CaptureReceipt {
                id: existing.id.clone(),
                path: abs,
                area,
                created: false,
                was_stable,
                status: "draft".into(),
                tier: TrustTier::Unverified,
                revision: rev,
                committed: false,
                warnings,
                before: Some(existing_raw),
                after: Some(after),
            });
        }

        let title_for_log = title_opt.as_deref().unwrap_or(&existing.title);
        let log_entry = format!(
            "**Update**: Revised [{}]({}), now a draft.",
            escape_md_link_text(title_for_log),
            encode_uri_path(&existing.rel_path)
        );
        let mut changes = FileChanges::new();
        changes.write(&abs, &after)?;
        let committed = finalize_okf_write(
            cfg,
            &area,
            &mut changes,
            now,
            &log_entry,
            &format!("Capture {}", existing.id),
            commit_git,
        )?;
        let new_rev = file_sha256(&after);
        return Ok(CaptureReceipt {
            id: existing.id.clone(),
            path: abs,
            area,
            created: false,
            was_stable,
            status: "draft".into(),
            tier: TrustTier::Unverified,
            revision: new_rev,
            committed,
            warnings,
            before: None,
            after: None,
        });
    }

    // Create new OKF entry.
    let raw_type = req.entry_type.as_deref().ok_or_else(|| {
        validation("type is required (Concept, Entity, Project, Investigation, Source)")
    })?;
    let (canonical_type, dir) = type_dir(raw_type).ok_or_else(|| {
        validation("type must be one of: Concept, Entity, Project, Investigation, Source")
    })?;
    let title = req
        .title
        .as_deref()
        .map(one_line)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| validation("title is required"))?;
    let description = req
        .description
        .as_deref()
        .map(one_line)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| validation("description is required"))?;

    let slug = match req.slug.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s.to_owned(),
        None => slug_of(&title),
    };
    if !SLUG_RE.is_match(&slug) {
        return Err(validation(
            "the title gives no usable file name; pass --slug (a-z, 0-9, -)",
        ));
    }

    let rel = format!("{dir}/{slug}.md");
    let id = format!("{dir}/{slug}");
    let abs = area_root.join(&rel);
    if abs.exists() {
        return Err(validation(format!(
            "{id} exists; pass --id {id} to update it"
        )));
    }
    let empty_rev = file_sha256("");
    if let Some(expected) = &req.if_match
        && expected != &empty_rev
    {
        return Err(validation(format!(
            "{id} changed since preview; preview again before writing"
        )));
    }

    let aliases = incoming_aliases
        .as_deref()
        .map(|v| merge_unique_strings(&[], v, normalize_key))
        .unwrap_or_default();
    let tags = incoming_tags
        .as_deref()
        .map(|v| merge_unique_strings(&[], v, |s| s.to_ascii_lowercase()))
        .unwrap_or_default();
    let sources = incoming_sources
        .as_deref()
        .map(|v| merge_unique_strings(&[], v, |s| s.to_owned()))
        .unwrap_or_default();

    let mut blob_parts = vec![title.clone(), description.clone()];
    if let Some(b) = &req.body {
        blob_parts.push(b.clone());
    }
    blob_parts.extend(aliases.iter().cloned());
    blob_parts.extend(tags.iter().cloned());
    blob_parts.extend(sources.iter().cloned());
    let warnings = validate_capture_content(
        cfg,
        &area,
        &area_root,
        &rel,
        &blob_parts.join("\n"),
        req.body.as_deref(),
        &sources,
    )?;

    let mut check_names = vec![title.clone()];
    check_names.extend(aliases.iter().cloned());
    check_name_clash(&scanned.entries, &check_names, None)?;

    let mut pairs: Vec<(&str, FmValue)> = vec![
        ("type", FmValue::Plain(canonical_type.into())),
        ("title", FmValue::Plain(title.clone())),
        ("description", FmValue::Plain(description)),
    ];
    if let Some(res) = &req.resource {
        pairs.push(("resource", FmValue::Plain(res.clone())));
    }
    if !tags.is_empty() {
        pairs.push(("tags", FmValue::FlowList(tags)));
    }
    if !aliases.is_empty() {
        pairs.push((ALIASES_KEY, FmValue::FlowList(aliases)));
    }
    pairs.push(("status", FmValue::Plain("draft".into())));
    if canonical_type == "Source" {
        if let Some(k) = &req.source_kind {
            pairs.push(("x-tessera-kind", FmValue::Plain(k.clone())));
        }
        if !req.source_authors.is_empty() {
            pairs.push((
                "x-tessera-authors",
                FmValue::FlowList(req.source_authors.clone()),
            ));
        }
        if let Some(y) = &req.source_year {
            pairs.push(("x-tessera-year", FmValue::Quoted(y.clone())));
        }
        if let Some(ck) = &req.source_citation_key {
            pairs.push(("x-tessera-citation-key", FmValue::Plain(ck.clone())));
        }
        if let Some(f) = &req.source_file {
            pairs.push(("x-tessera-file", FmValue::Plain(f.clone())));
        }
    }
    pairs.push((
        "generated",
        FmValue::Stamp {
            by: req.by.clone(),
            at,
        },
    ));
    if let Some(sa) = &req.stale_after {
        pairs.push(("stale_after", FmValue::Quoted(sa.clone())));
    }
    if !sources.is_empty() {
        pairs.push(("sources", FmValue::Sources(sources)));
    }

    let after = compose_frontmatter(&pairs, req.body.as_deref());
    if req.preview {
        return Ok(CaptureReceipt {
            id,
            path: abs,
            area,
            created: true,
            was_stable: false,
            status: "draft".into(),
            tier: TrustTier::Unverified,
            revision: empty_rev,
            committed: false,
            warnings,
            before: Some(String::new()),
            after: Some(after),
        });
    }

    let log_entry = format!(
        "**Creation**: Added [{}]({}) as a draft {}.",
        escape_md_link_text(&title),
        encode_uri_path(&rel),
        canonical_type
    );
    let mut changes = FileChanges::new();
    changes.write(&abs, &after)?;
    let committed = finalize_okf_write(
        cfg,
        &area,
        &mut changes,
        now,
        &log_entry,
        &format!("Capture {id}"),
        commit_git,
    )?;

    Ok(CaptureReceipt {
        id,
        path: abs,
        area,
        created: true,
        was_stable: false,
        status: "draft".into(),
        tier: TrustTier::Unverified,
        revision: file_sha256(&after),
        committed,
        warnings,
        before: None,
        after: None,
    })
}

pub fn deprecate(
    cfg: &AppConfig,
    req: DeprecateRequest,
    commit_git: bool,
) -> Result<DeprecateReceipt> {
    if !is_valid_actor(&req.by) {
        return Err(validation(
            "by must be an actor: \"<producer>/<version>\" or \"<scheme>:<id>\" (§7)",
        ));
    }
    let area = req.area.as_deref().unwrap_or("default").to_owned();
    let area_root = cfg.area_root(&area)?;
    let now = Timestamp::now();
    let now_ms = now.as_millisecond();
    let at = utc_iso_seconds(now);

    let _lock = if req.preview {
        None
    } else {
        Some(WriteLock::acquire(&area_root)?)
    };

    let scanned = scan_okf_area(&area_root, &area, &cfg.private_areas, now_ms)?;
    let entry = find_entry(&scanned.entries, &req.id)
        .ok_or_else(|| TesseraError::NotFound(format!("concept \"{}\"", req.id)))?;
    let abs = area_root.join(&entry.rel_path);
    let existing_raw = fs::read_to_string(&abs)?;
    let rev = file_sha256(&existing_raw);
    if let Some(expected) = &req.if_match
        && expected != &rev
    {
        return Err(validation(format!(
            "{} changed since preview; preview again before writing",
            entry.id
        )));
    }

    let mut pairs = vec![
        ("status", FmValue::Plain("deprecated".into())),
        (
            "generated",
            FmValue::Stamp {
                by: req.by.clone(),
                at,
            },
        ),
    ];
    let sup = req
        .superseded_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(target) = &sup {
        if area == "default"
            && let LinkResolution::Internal(resolved) = resolve_link_target(target, &entry.rel_path)
            && let Some(first) = resolved.split('/').next()
            && cfg.private_areas.contains(first)
        {
            return Err(TesseraError::Policy(format!(
                "superseded_by \"{target}\" leads from the default space into a private area"
            )));
        }
        pairs.push(("superseded_by", FmValue::Plain(target.clone())));
    }

    let after = edit_frontmatter(&existing_raw, &pairs)?;
    if req.preview {
        return Ok(DeprecateReceipt {
            id: entry.id.clone(),
            path: abs,
            area,
            superseded_by: sup,
            revision: rev,
            committed: false,
            before: Some(existing_raw),
            after: Some(after),
        });
    }

    let note = match &sup {
        Some(s) => format!(" (superseded by {s})"),
        None => String::new(),
    };
    let log_entry = format!(
        "**Deprecation**: Retired [{}]({}){}.",
        escape_md_link_text(&entry.title),
        encode_uri_path(&entry.rel_path),
        note
    );
    let mut changes = FileChanges::new();
    changes.write(&abs, &after)?;
    let committed = finalize_okf_write(
        cfg,
        &area,
        &mut changes,
        now,
        &log_entry,
        &format!("Deprecate {}", entry.id),
        commit_git,
    )?;

    Ok(DeprecateReceipt {
        id: entry.id.clone(),
        path: abs,
        area,
        superseded_by: sup,
        revision: file_sha256(&after),
        committed,
        before: None,
        after: None,
    })
}

pub fn verify(
    cfg: &AppConfig,
    area: &str,
    entry_ref: &str,
    by: &str,
    commit_git: bool,
) -> Result<VerifyReceipt> {
    if !by.starts_with("human:") {
        return Err(TesseraError::Policy(
            "only a human: actor verifies (§5.3)".into(),
        ));
    }
    let area_root = cfg.area_root(area)?;
    let now = Timestamp::now();
    let now_ms = now.as_millisecond();
    let at = utc_iso_seconds(now);

    let _lock = WriteLock::acquire(&area_root)?;
    let scanned = scan_okf_area(&area_root, area, &cfg.private_areas, now_ms)?;
    let entry = find_entry(&scanned.entries, entry_ref)
        .ok_or_else(|| TesseraError::NotFound(format!("concept \"{entry_ref}\"")))?;
    if entry.status == "deprecated" {
        return Err(validation(format!("{} is deprecated", entry.id)));
    }
    let abs = area_root.join(&entry.rel_path);
    let mut text = fs::read_to_string(&abs)?;
    if entry.status != "stable" {
        text = edit_frontmatter(&text, &[("status", FmValue::Plain("stable".into()))])?;
    }
    text = append_verified_stamp(&text, by, &at)?;

    let log_entry = format!(
        "**Verification**: [{}]({}) confirmed by {}.",
        escape_md_link_text(&entry.title),
        encode_uri_path(&entry.rel_path),
        by
    );
    let mut changes = FileChanges::new();
    changes.write(&abs, &text)?;
    let committed = finalize_okf_write(
        cfg,
        area,
        &mut changes,
        now,
        &log_entry,
        &format!("Verify {}", entry.id),
        commit_git,
    )?;

    Ok(VerifyReceipt {
        id: entry.id.clone(),
        area: area.to_owned(),
        status: "stable".into(),
        tier: TrustTier::HumanReviewed,
        committed,
    })
}

pub fn read_now(cfg: &AppConfig, areas: &[String], now_ms: i64) -> Result<Vec<NowPage>> {
    let mut pages = Vec::new();
    for area in areas {
        let area_root = cfg.area_root(area)?;
        let abs = area_root.join(NOW_FILE);
        let Ok(raw) = fs::read_to_string(&abs) else {
            continue;
        };
        let (fm_opt, body) = split_frontmatter(&raw);
        let stale_after = fm_opt.and_then(|yaml| {
            serde_yaml_ng::from_str::<YamlValue>(yaml)
                .ok()
                .and_then(|v| {
                    v.as_mapping()
                        .and_then(|m| m.get(YamlValue::String("stale_after".into())))
                        .and_then(YamlValue::as_str)
                        .map(str::to_owned)
                })
        });
        let staleness = match stale_after.as_deref() {
            None => Staleness::Fresh,
            Some(s) => match parse_okf_timestamp_ms(s) {
                Some(ms) if now_ms >= ms => Staleness::Stale,
                Some(_) => Staleness::Fresh,
                None => Staleness::Malformed,
            },
        };
        let trimmed = body.trim();
        let bytes = trimmed.len();
        let truncated = bytes > cfg.now_limit;
        let text = if truncated {
            truncate_utf8(trimmed, cfg.now_limit)
        } else {
            trimmed.to_owned()
        };
        let ref_path = if area == "default" {
            NOW_FILE.to_owned()
        } else {
            format!("{area}/{NOW_FILE}")
        };
        pages.push(NowPage {
            area: area.clone(),
            ref_path,
            path: abs,
            text,
            bytes,
            limit: cfg.now_limit,
            truncated,
            stale_after,
            staleness,
            revision: file_sha256(&raw),
        });
    }
    Ok(pages)
}

pub fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

pub fn write_now(
    cfg: &AppConfig,
    area: &str,
    body_text: &str,
    stale_after: Option<&str>,
    preview: bool,
    if_match: Option<&str>,
    commit_git: bool,
) -> Result<NowPage> {
    let area_root = cfg.area_root(area)?;
    let body = body_text.trim();
    if body.is_empty() {
        return Err(validation("now.md text is required"));
    }
    if area == "default" {
        check_default_leak(cfg, body)?;
    }
    if body.len() > cfg.now_limit {
        return Err(validation(format!(
            "now.md is {} bytes, over its {}-byte limit",
            body.len(),
            cfg.now_limit
        )));
    }
    let refresh = match stale_after.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => {
            if parse_okf_timestamp_ms(s).is_none() {
                return Err(validation(
                    "stale_after must be an RFC 3339 date or date-time with an offset",
                ));
            }
            s.to_owned()
        }
        None => calendar::add_days(&calendar::local_today(), 14)?,
    };
    let abs = area_root.join(NOW_FILE);
    let existing = fs::read_to_string(&abs).unwrap_or_default();
    let rev = file_sha256(&existing);
    if let Some(expected) = if_match
        && expected != rev
    {
        return Err(validation(
            "now.md changed since preview; preview again before writing",
        ));
    }
    let after = format!("---\nstale_after: \"{refresh}\"\n---\n\n{body}\n");
    let ref_path = if area == "default" {
        NOW_FILE.to_owned()
    } else {
        format!("{area}/{NOW_FILE}")
    };
    if preview {
        return Ok(NowPage {
            area: area.to_owned(),
            ref_path,
            path: abs,
            text: body.to_owned(),
            bytes: body.len(),
            limit: cfg.now_limit,
            truncated: false,
            stale_after: Some(refresh),
            staleness: Staleness::Fresh,
            revision: rev,
        });
    }
    let now = Timestamp::now();
    let _lock = WriteLock::acquire(&area_root)?;
    let mut changes = FileChanges::new();
    changes.write(&abs, &after)?;
    let _ = finalize_okf_write(
        cfg,
        area,
        &mut changes,
        now,
        &format!("**Context**: Updated [{NOW_FILE}]({NOW_FILE})."),
        &format!("Update {ref_path}"),
        commit_git,
    )?;
    Ok(NowPage {
        area: area.to_owned(),
        ref_path,
        path: abs,
        text: body.to_owned(),
        bytes: body.len(),
        limit: cfg.now_limit,
        truncated: false,
        stale_after: Some(refresh),
        staleness: Staleness::Fresh,
        revision: file_sha256(&after),
    })
}

pub fn read_recent(cfg: &AppConfig, areas: &[String], limit: usize) -> Result<Vec<RecentLogEntry>> {
    let mut items = Vec::new();
    for area in areas {
        let area_root = cfg.area_root(area)?;
        let Ok(raw) = fs::read_to_string(area_root.join("log.md")) else {
            continue;
        };
        let mut current_date: Option<String> = None;
        for line in raw.lines() {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix("## ") {
                current_date = Some(rest.trim().to_owned());
            } else if let Some(entry) = t.strip_prefix("* ").or_else(|| t.strip_prefix("- "))
                && let Some(date) = &current_date
            {
                items.push(RecentLogEntry {
                    area: area.clone(),
                    date: date.clone(),
                    entry: entry.trim().to_owned(),
                });
            }
        }
    }
    items.sort_by(|a, b| b.date.cmp(&a.date));
    items.truncate(limit);
    Ok(items)
}

// ---- OKF v0.3 Linter (§11.1) --------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LintLevel {
    Error,
    Warning,
    Info,
}

impl LintLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LintFinding {
    pub level: LintLevel,
    pub rel: String,
    pub message: String,
}

pub fn lint(cfg: &AppConfig, areas: &[String], now_ms: i64) -> Result<Vec<LintFinding>> {
    let mut findings = Vec::new();
    for area in areas {
        lint_area(cfg, area, now_ms, &mut findings)?;
    }
    findings.sort_by(|a, b| a.rel.cmp(&b.rel).then(a.level.cmp(&b.level)));
    Ok(findings)
}

fn lint_area(
    cfg: &AppConfig,
    area: &str,
    now_ms: i64,
    findings: &mut Vec<LintFinding>,
) -> Result<()> {
    let area_root = cfg.area_root(area)?;
    let scanned = scan_okf_area(&area_root, area, &cfg.private_areas, now_ms)?;
    for warn in scanned.warnings {
        if let Some((rel, msg)) = warn.split_once(": ") {
            findings.push(LintFinding {
                level: LintLevel::Warning,
                rel: rel.to_owned(),
                message: msg.to_owned(),
            });
        }
    }

    // Collect all markdown files in area for structural checks.
    let mut md_files = Vec::new();
    collect_md_files(
        &area_root,
        "",
        area == "default",
        &cfg.private_areas,
        &mut md_files,
    )?;
    md_files.sort();

    // Case-collision check (§6).
    let mut lower_seen: BTreeMap<String, String> = BTreeMap::new();
    for rel in &md_files {
        let low = rel.to_ascii_lowercase();
        if let Some(prev) = lower_seen.get(&low) {
            findings.push(LintFinding {
                level: LintLevel::Warning,
                rel: rel.clone(),
                message: format!("differs from {prev} only by case (§6)"),
            });
        } else {
            lower_seen.insert(low, rel.clone());
        }
    }

    // Bundle-root index.md check (§8.1).
    if area == "default" {
        let root_idx = fs::read_to_string(area_root.join("index.md")).ok();
        let has_version = root_idx
            .as_deref()
            .and_then(|raw| split_frontmatter(raw).0)
            .and_then(|fm| serde_yaml_ng::from_str::<YamlValue>(fm).ok())
            .and_then(|v| {
                v.as_mapping()?
                    .get(YamlValue::String("okf_version".into()))
                    .cloned()
            })
            .is_some();
        if !has_version {
            findings.push(LintFinding {
                level: LintLevel::Warning,
                rel: "index.md".into(),
                message: "the bundle-root index.md should declare okf_version (§8.1)".into(),
            });
        }
    }

    let mut inbound: BTreeSet<String> = BTreeSet::new();
    let mut named: BTreeMap<String, String> = BTreeMap::new();
    let mut concept_rels: Vec<String> = Vec::new();

    for rel in &md_files {
        let abs = area_root.join(rel);
        let Ok(raw) = fs::read_to_string(&abs) else {
            continue;
        };
        let base = rel.rsplit('/').next().unwrap_or(rel);
        let (fm_opt, body) = split_frontmatter(&raw);

        if base == "index.md" {
            if rel != "index.md" && fm_opt.is_some() {
                findings.push(LintFinding {
                    level: LintLevel::Error,
                    rel: rel.clone(),
                    message: "only the bundle-root index.md may have frontmatter (§8)".into(),
                });
            }
            continue;
        }
        if base == "log.md" {
            if fm_opt.is_some() {
                findings.push(LintFinding {
                    level: LintLevel::Error,
                    rel: rel.clone(),
                    message: "log.md has no frontmatter (§9)".into(),
                });
            }
            for line in body.lines() {
                if let Some(date) = line.strip_prefix("## ").map(str::trim)
                    && calendar::validate_civil_date(date).is_err()
                {
                    findings.push(LintFinding {
                        level: LintLevel::Error,
                        rel: rel.clone(),
                        message: format!("date heading \"{date}\" is not YYYY-MM-DD (§9)"),
                    });
                }
            }
            continue;
        }

        let fm_map = match fm_opt {
            Some(yaml) => match serde_yaml_ng::from_str::<YamlValue>(yaml) {
                Ok(YamlValue::Mapping(m)) => Some(m),
                Ok(_) => {
                    findings.push(LintFinding {
                        level: LintLevel::Error,
                        rel: rel.clone(),
                        message: "frontmatter: frontmatter is not a YAML mapping (§4)".into(),
                    });
                    continue;
                }
                Err(err) => {
                    findings.push(LintFinding {
                        level: LintLevel::Error,
                        rel: rel.clone(),
                        message: format!("frontmatter: {err} (§4)"),
                    });
                    continue;
                }
            },
            None => None,
        };

        let entry_type = fm_map
            .as_ref()
            .and_then(|m| m.get(YamlValue::String("type".into())))
            .and_then(YamlValue::as_str)
            .filter(|s| !s.is_empty());

        let Some(entry_type) = entry_type else {
            if !NON_CONCEPT_PAGES.contains(&base) {
                findings.push(LintFinding {
                    level: LintLevel::Warning,
                    rel: rel.clone(),
                    message: "not a concept: no frontmatter type (§3.2)".into(),
                });
            } else if base == NOW_FILE {
                let bytes = body.trim().len();
                if bytes > cfg.now_limit {
                    findings.push(LintFinding {
                        level: LintLevel::Warning,
                        rel: rel.clone(),
                        message: format!(
                            "now.md is {bytes} bytes, over its {}-byte limit",
                            cfg.now_limit
                        ),
                    });
                }
                if let Some(sa) = fm_map
                    .as_ref()
                    .and_then(|m| m.get(YamlValue::String("stale_after".into())))
                    .and_then(YamlValue::as_str)
                {
                    match parse_okf_timestamp_ms(sa) {
                        Some(ms) if now_ms >= ms => findings.push(LintFinding {
                            level: LintLevel::Warning,
                            rel: rel.clone(),
                            message: format!("stale since {sa}: refresh now.md"),
                        }),
                        None => findings.push(LintFinding {
                            level: LintLevel::Warning,
                            rel: rel.clone(),
                            message: format!(
                                "stale_after \"{sa}\" is not an RFC 3339 date or date-time with an offset (§5)"
                            ),
                        }),
                        _ => {}
                    }
                }
            }
            continue;
        };

        concept_rels.push(rel.clone());
        let fm = fm_map.as_ref().expect("mapping");

        // Check Markdown links and path fields.
        let mut check_target = |target: &str, what: &str| match resolve_link_target(target, rel) {
            LinkResolution::External => {}
            LinkResolution::Outside => findings.push(LintFinding {
                level: LintLevel::Warning,
                rel: rel.clone(),
                message: format!("{what} \"{target}\" leaves the bundle root (§6)"),
            }),
            LinkResolution::Internal(resolved) => {
                if area == "default"
                    && let Some(first) = resolved.split('/').next()
                    && cfg.private_areas.contains(first)
                {
                    findings.push(LintFinding {
                        level: LintLevel::Error,
                        rel: rel.clone(),
                        message: format!(
                            "{what} \"{target}\" leads from the default space into a private area"
                        ),
                    });
                    return;
                }
                if !resolved.is_empty() && !area_root.join(&resolved).exists() {
                    findings.push(LintFinding {
                        level: LintLevel::Warning,
                        rel: rel.clone(),
                        message: format!("{what} \"{target}\" has no target"),
                    });
                } else if resolved != *rel {
                    inbound.insert(resolved);
                }
            }
        };

        for (line_no, target) in extract_raw_links(body) {
            check_target(&target, &format!("line {line_no}: link"));
        }
        if let Some(sup) = fm
            .get(YamlValue::String("superseded_by".into()))
            .and_then(YamlValue::as_str)
        {
            check_target(sup, "superseded_by");
        }
        for src in existing_sources_from_raw(&raw) {
            if src.starts_with('/') || src.starts_with("./") || src.starts_with("../") {
                check_target(&src, "sources[].resource");
            }
        }

        let status = fm
            .get(YamlValue::String("status".into()))
            .and_then(YamlValue::as_str)
            .unwrap_or("stable");
        if !matches!(status, "draft" | "stable" | "deprecated") {
            findings.push(LintFinding {
                level: LintLevel::Warning,
                rel: rel.clone(),
                message: format!("status \"{status}\" is not draft, stable or deprecated (§5.4)"),
            });
        }
        if fm.get(YamlValue::String("superseded_by".into())).is_some() && status != "deprecated" {
            findings.push(LintFinding {
                level: LintLevel::Warning,
                rel: rel.clone(),
                message: "superseded_by means something only with status: deprecated (§5.4)".into(),
            });
        }
        if let Some(sa) = fm
            .get(YamlValue::String("stale_after".into()))
            .and_then(YamlValue::as_str)
        {
            match parse_okf_timestamp_ms(sa) {
                Some(ms) if now_ms >= ms => findings.push(LintFinding {
                    level: LintLevel::Warning,
                    rel: rel.clone(),
                    message: format!("stale since {sa}: check it again (§5.5)"),
                }),
                None => findings.push(LintFinding {
                    level: LintLevel::Warning,
                    rel: rel.clone(),
                    message: format!(
                        "stale_after \"{sa}\" is not an RFC 3339 date or date-time with an offset (§5)"
                    ),
                }),
                _ => {}
            }
        }

        if type_dir(entry_type).is_some() {
            let has_title = fm
                .get(YamlValue::String("title".into()))
                .and_then(YamlValue::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            let has_desc = fm
                .get(YamlValue::String("description".into()))
                .and_then(YamlValue::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !has_title {
                findings.push(LintFinding {
                    level: LintLevel::Warning,
                    rel: rel.clone(),
                    message: "no title".into(),
                });
            }
            if !has_desc {
                findings.push(LintFinding {
                    level: LintLevel::Warning,
                    rel: rel.clone(),
                    message: "no description: lookups return nothing to read".into(),
                });
            }
        }

        if let Some(entry) = scanned.entries.iter().find(|e| e.rel_path == *rel) {
            for name in std::iter::once(&entry.title).chain(entry.aliases.iter()) {
                let k = normalize_key(name);
                if k.is_empty() {
                    continue;
                }
                if let Some(other) = named.get(&k) {
                    if other != rel {
                        findings.push(LintFinding {
                            level: LintLevel::Warning,
                            rel: rel.clone(),
                            message: format!("\"{name}\" also names {other}"),
                        });
                    }
                } else {
                    named.insert(k, rel.clone());
                }
            }
        }
    }

    for rel in concept_rels {
        if !inbound.contains(&rel) {
            findings.push(LintFinding {
                level: LintLevel::Info,
                rel,
                message: "no other concept links here".into(),
            });
        }
    }
    Ok(())
}

fn collect_md_files(
    area_root: &Path,
    rel_dir: &str,
    is_default: bool,
    private_areas: &BTreeSet<String>,
    out: &mut Vec<String>,
) -> Result<()> {
    let dir = if rel_dir.is_empty() {
        area_root.to_path_buf()
    } else {
        area_root.join(rel_dir)
    };
    let entries = match fs::read_dir(&dir) {
        Ok(it) => it,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(TesseraError::Io(e)),
    };
    for item in entries.flatten() {
        let name = item.file_name();
        let Some(s) = name.to_str() else { continue };
        if s.starts_with('.') {
            continue;
        }
        if rel_dir.is_empty() && is_default && private_areas.contains(s) {
            continue;
        }
        let rel = if rel_dir.is_empty() {
            s.to_owned()
        } else {
            format!("{rel_dir}/{s}")
        };
        if let Ok(ft) = item.file_type() {
            if ft.is_dir() {
                collect_md_files(area_root, &rel, is_default, private_areas, out)?;
            } else if ft.is_file() && s.ends_with(".md") {
                out.push(rel);
            }
        }
    }
    Ok(())
}

// ---- Glossary, Ranked Lookup, and Lexical Prompt Recall -----------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallHit {
    pub id: String,
    pub area: String,
    pub entry_type: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub tier: TrustTier,
    pub staleness: Staleness,
    pub revision: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
struct PoolItem {
    id: String,
    area: String,
    rel_path: String,
    entry_type: String,
    title: String,
    aliases: Vec<String>,
    description: String,
    status: String,
    tier: TrustTier,
    staleness: Staleness,
    is_glossary: bool,
}

fn glossary_items(entry: &WikiEntry) -> Vec<PoolItem> {
    if !entry.entry_type.eq_ignore_ascii_case("glossary") || entry.body.is_empty() {
        return Vec::new();
    }
    let mut items = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut in_fence = false;
    for line in entry.body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let Some(caps) = GLOSSARY_LINE_RE.captures(line) else {
            continue;
        };
        let title = caps[1].trim().to_owned();
        if title.is_empty() {
            continue;
        }
        let aliases: Vec<String> = caps
            .get(2)
            .map(|m| {
                m.as_str()
                    .split(',')
                    .map(|s| s.trim().trim_matches('`').trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let base_slug = {
            let k = normalize_key(&title).replace(' ', "-");
            if k.is_empty() { "term".into() } else { k }
        };
        let count = seen.entry(base_slug.clone()).or_insert(0);
        *count += 1;
        let slug = if *count == 1 {
            base_slug
        } else {
            format!("{base_slug}-{count}")
        };
        items.push(PoolItem {
            id: format!("{}#{slug}", entry.id),
            area: entry.area.clone(),
            rel_path: entry.rel_path.clone(),
            entry_type: entry.entry_type.clone(),
            title,
            aliases,
            description: caps[3].trim().to_owned(),
            status: entry.status.clone(),
            tier: entry.tier,
            staleness: entry.staleness,
            is_glossary: true,
        });
    }
    items
}

fn verbatim_match(text: &str, name: &str) -> bool {
    let trimmed = name.trim();
    if !trimmed.chars().any(|c| c.is_uppercase() || c.is_numeric()) {
        return false;
    }
    let escaped = regex::escape(trimmed);
    let pattern = escaped.split_whitespace().collect::<Vec<_>>().join(r"\s+");
    let Ok(re) = Regex::new(&pattern) else {
        return false;
    };
    for m in re.find_iter(text) {
        let before_ok = text[..m.start()]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        let after_ok = text[m.end()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

fn explained_in_now(now_text: &str, title: &str) -> bool {
    let trimmed = title.trim();
    if now_text.is_empty() || trimmed.is_empty() {
        return false;
    }
    let pat = format!(
        r"(?i)(?:^|\n)(?:#{{1,4}}\s+|\*\*|[-*]\s+\*\*){}(?:\*\*|[:\s—–-])",
        regex::escape(trimmed)
    );
    Regex::new(&pat).is_ok_and(|re| re.is_match(now_text))
}

/// Whole-word longest-match lexical recall matching `lookup.js` semantics.
pub fn recall_entries(
    cfg: &AppConfig,
    entries: &[WikiEntry],
    prompt: &str,
    now_text: &str,
    limit: usize,
) -> Vec<RecallHit> {
    let mut table: BTreeMap<String, Vec<(PoolItem, String)>> = BTreeMap::new();
    let mut longest = 1usize;

    let mut add_item = |item: PoolItem| {
        let names: Vec<String> = std::iter::once(item.title.clone())
            .chain(item.aliases.iter().cloned())
            .collect();
        for name in names {
            let key = normalize_key(&name);
            if key.is_empty() {
                continue;
            }
            let wc = key.split(' ').count();
            longest = longest.max(wc);
            table.entry(key).or_default().push((item.clone(), name));
        }
    };

    for e in entries {
        if e.status != "stable" && e.status != "draft" {
            continue;
        }
        let g = glossary_items(e);
        if !g.is_empty() {
            for item in g {
                add_item(item);
            }
        } else {
            add_item(PoolItem {
                id: e.id.clone(),
                area: e.area.clone(),
                rel_path: e.rel_path.clone(),
                entry_type: e.entry_type.clone(),
                title: e.title.clone(),
                aliases: e.aliases.clone(),
                description: e.description.clone(),
                status: e.status.clone(),
                tier: e.tier,
                staleness: e.staleness,
                is_glossary: false,
            });
        }
    }

    let norm_prompt = normalize_key(prompt);
    if norm_prompt.is_empty() {
        return Vec::new();
    }
    let words: Vec<&str> = norm_prompt.split(' ').collect();
    let mut hits: Vec<PoolItem> = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut at = 0;

    while at < words.len() {
        let mut taken = 1;
        let max_count = longest.min(words.len() - at);
        for count in (1..=max_count).rev() {
            let key = words[at..at + count].join(" ");
            let Some(candidates) = table.get(&key) else {
                continue;
            };
            let named: Vec<&PoolItem> = candidates
                .iter()
                .filter(|(item, orig_name)| {
                    let has_lower = orig_name.chars().any(char::is_lowercase);
                    let starts_upper = orig_name
                        .trim()
                        .chars()
                        .next()
                        .is_some_and(char::is_uppercase);
                    let needs_case = key.chars().count() < 3
                        || !has_lower
                        || (item.is_glossary && !key.contains(' ') && starts_upper);
                    !needs_case || verbatim_match(prompt, orig_name)
                })
                .map(|(item, _)| item)
                .collect();
            if named.is_empty() {
                continue;
            }
            let concrete: Vec<&PoolItem> =
                named.iter().copied().filter(|i| !i.is_glossary).collect();
            let winners = if concrete.is_empty() { named } else { concrete };
            for item in winners {
                if !explained_in_now(now_text, &item.title) && seen_ids.insert(item.id.clone()) {
                    hits.push(item.clone());
                }
            }
            taken = count;
            break;
        }
        at += taken;
    }

    hits.into_iter()
        .take(limit)
        .map(|item| {
            let path = cfg
                .area_root(&item.area)
                .unwrap_or_else(|_| cfg.wiki_root.clone())
                .join(&item.rel_path);
            let rev = fs::read_to_string(&path)
                .map(|s| file_sha256(&s))
                .unwrap_or_default();
            RecallHit {
                id: item.id,
                area: item.area,
                entry_type: item.entry_type,
                title: item.title,
                description: item.description,
                status: item.status,
                tier: item.tier,
                staleness: item.staleness,
                revision: rev,
                path,
            }
        })
        .collect()
}

pub fn format_recall(hits: &[RecallHit]) -> String {
    let lines: Vec<String> = hits
        .iter()
        .map(|h| {
            let mut marks = vec![h.entry_type.clone(), h.tier.as_str().to_owned()];
            if h.status == "draft" {
                marks.push("draft".into());
            }
            if h.staleness != Staleness::Fresh {
                marks.push("stale: check before relying on it".into());
            }
            let desc = if h.description.is_empty() {
                "(no description)"
            } else {
                &h.description
            };
            format!("- {} ({}): {} [{}]", h.title, marks.join(", "), desc, h.id)
        })
        .collect();
    format!(
        "Wiki entries for names in this prompt:\n{}",
        lines.join("\n")
    )
}

pub fn format_recall_markdown(hits: &[RecallHit]) -> String {
    let items: Vec<String> = hits
        .iter()
        .map(|h| {
            let mut marks = vec![h.entry_type.clone()];
            if h.status == "draft" {
                marks.push("draft".into());
            }
            if h.staleness != Staleness::Fresh {
                marks.push("stale".into());
            }
            format!("**{}** ({})", h.title, marks.join(", "))
        })
        .collect();
    format!("*Wiki recall:* {}", items.join(" · "))
}

pub fn format_now_context(pages: &[NowPage], tools_mode: bool, profile: Option<&str>) -> String {
    if pages.is_empty() && profile.is_none() {
        return String::new();
    }
    let mut lines = Vec::new();
    for p in pages {
        lines.push(format!(
            "Current context from the user's wiki ({}), in their words. Live evidence and the user's instructions take precedence:",
            p.ref_path
        ));
        lines.push(String::new());
        lines.push(p.text.clone());
        lines.push(String::new());
        if p.truncated {
            lines.push(format!(
                "{} is over its {}-byte limit and was cut off here.",
                p.ref_path, p.limit
            ));
            lines.push(String::new());
        }
    }
    if let Some(id) = profile {
        if tools_mode {
            lines.push(format!(
                "The user's profile is the wiki entry `{id}`: read it with the `wiki` tool (`op: \"show\"`) when their background, circumstances, or preferences bear on the answer, and fold durable facts about them into it with `wiki_capture`."
            ));
        } else {
            lines.push(format!(
                "The user's profile is the wiki entry `{id}`: read it with `tessera wiki show {id}` when their background, circumstances, or preferences bear on the answer, and fold durable facts about them into it with `tessera wiki capture --id {id}`."
            ));
        }
    }
    if tools_mode {
        lines.push("More of the wiki is available on demand via the `wiki` tool (`lookup`, `search`, `show`, `recent`).".into());
        lines.push("When the user asks to remember something, corrects a fact, or introduces a durable term, host, tool, or project, record or update it with `wiki_capture` (or `op: \"now\"`) without asking first — check `show` before replacing a body, and fold narrow details into the owning entry instead of minting new files.".into());
    } else {
        lines.push("More of the wiki is available on demand via `tessera wiki lookup <name>`, `tessera wiki search <words>`, `tessera wiki show <id>`, and `tessera wiki recent`.".into());
        lines.push("When the user asks to remember something, corrects a fact, or introduces a durable term, host, tool, or project, record or update it with `tessera wiki capture` or `tessera wiki now --set` without asking first — check `tessera wiki show` before replacing a body, and fold narrow details into the owning entry instead of minting new files.".into());
    }
    lines.join("\n").trim().to_owned()
}

pub fn format_entry_summary(e: &WikiEntry) -> String {
    let mut marks = vec![e.entry_type.clone(), e.tier.as_str().to_owned()];
    if e.status != "stable" {
        marks.push(e.status.clone());
    }
    if e.staleness != Staleness::Fresh {
        marks.push("stale".into());
    }
    let head = format!("{} ({}) {}", e.title, marks.join(", "), e.id);
    if e.description.is_empty() {
        head
    } else {
        format!("{head}\n  {}", e.description)
    }
}

#[derive(Debug, Clone)]
pub struct LookupResult {
    pub exact: Vec<WikiEntry>,
    pub candidates: Vec<WikiEntry>,
}

fn edit_distance(a: &str, b: &str, max: usize) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len().abs_diff(bc.len()) > max {
        return max + 1;
    }
    let mut prev: Vec<usize> = (0..=bc.len()).collect();
    for (i, &ca) in ac.iter().enumerate() {
        let mut row = vec![i + 1];
        let mut best = i + 1;
        for (j, &cb) in bc.iter().enumerate() {
            let cost = usize::from(ca != cb);
            let val = (prev[j + 1] + 1).min(row[j] + 1).min(prev[j] + cost);
            best = best.min(val);
            row.push(val);
        }
        if best > max {
            return max + 1;
        }
        prev = row;
    }
    prev[bc.len()]
}

pub fn lookup_ranked(entries: &[WikiEntry], term: &str, limit: usize) -> LookupResult {
    let key = normalize_key(term);
    if key.is_empty() {
        return LookupResult {
            exact: Vec::new(),
            candidates: Vec::new(),
        };
    }
    let typos = (key.chars().count() / 5).max(1);
    let mut exact = Vec::new();
    let mut near: Vec<(usize, WikiEntry)> = Vec::new();
    for e in entries {
        let slug = e.id.rsplit('/').next().unwrap_or(&e.id);
        let names = std::iter::once(e.title.as_str())
            .chain(e.aliases.iter().map(String::as_str))
            .chain(std::iter::once(slug));
        let mut best = 0usize;
        for name in names {
            let n = normalize_key(name);
            if n.is_empty() {
                continue;
            }
            if n == key {
                best = 4;
                break;
            } else if n.starts_with(&key) || key.starts_with(&n) {
                best = best.max(3);
            } else if n.contains(&key) {
                best = best.max(2);
            } else if edit_distance(&n, &key, typos) <= typos {
                best = best.max(1);
            }
        }
        if best == 4 {
            exact.push(e.clone());
        } else if best > 0 {
            near.push((best, e.clone()));
        }
    }
    if !exact.is_empty() {
        return LookupResult {
            exact,
            candidates: Vec::new(),
        };
    }
    near.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.title.cmp(&b.1.title)));
    LookupResult {
        exact,
        candidates: near.into_iter().take(limit).map(|(_, e)| e).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn index_titles_sort_like_js_locale_compare() {
        let mut titles = vec![
            "Tern",
            "amarna",
            "Bramble",
            "codex NAS",
            "xi",
            "XI",
            "nomos-lite",
            "nomos",
        ];
        titles.sort_by_cached_key(|t| index_title_key(t));
        assert_eq!(
            titles,
            [
                "amarna",
                "Bramble",
                "codex NAS",
                "nomos",
                "nomos-lite",
                "Tern",
                "xi",
                "XI"
            ]
        );
    }

    #[test]
    fn init_capture_verify_deprecate_now_lint_and_recall_round_trip() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("wiki");
        init_wiki(&root, "human:admin", true).unwrap();
        let cfg = AppConfig::from_paths(root.clone(), tmp.path().join("cache")).unwrap();

        // Capture a draft Concept.
        let rec = capture(
            &cfg,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Concept".into()),
                title: Some("Sparse bundle".into()),
                description: Some("macOS encrypted disk image directory.".into()),
                aliases: Some(vec!["sparsebundle".into(), "SB".into()]),
                tags: Some(vec!["macos".into()]),
                body: Some("Stored under `.vaults/`.".into()),
                ..Default::default()
            },
            true,
        )
        .unwrap();
        assert_eq!(rec.id, "concepts/sparse-bundle");
        assert!(rec.created);
        assert!(rec.committed);

        // Secret leak is refused in default space.
        let leak = capture(
            &cfg,
            CaptureRequest {
                by: "antigravity/test".into(),
                entry_type: Some("Concept".into()),
                title: Some("Bad".into()),
                description: Some("Contains secret".into()),
                body: Some("token=ghp_1234567890abcdefghij123456".into()),
                ..Default::default()
            },
            true,
        );
        assert!(leak.is_err());

        // Verify as human:admin -> stable + human-reviewed + verified list entry.
        let ver = verify(
            &cfg,
            "default",
            "concepts/sparse-bundle",
            "human:admin",
            true,
        )
        .unwrap();
        assert_eq!(ver.status, "stable");
        assert_eq!(ver.tier, TrustTier::HumanReviewed);
        let raw = fs::read_to_string(root.join("concepts/sparse-bundle.md")).unwrap();
        assert!(raw.contains("status: stable"));
        assert!(raw.contains("verified:\n  - { by: \"human:admin\""));

        // Write now.md and verify recall respects verbatim case on 2-letter acronyms.
        let now_page = write_now(
            &cfg,
            "default",
            "## Focus\nBuilding Tessera.",
            None,
            false,
            None,
            true,
        )
        .unwrap();
        assert!(now_page.bytes > 0);

        let entries = scan_okf_area(
            &root,
            "default",
            &cfg.private_areas,
            Timestamp::now().as_millisecond(),
        )
        .unwrap()
        .entries;
        let hits = recall_entries(
            &cfg,
            &entries,
            "How does sparsebundle work?",
            &now_page.text,
            8,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "concepts/sparse-bundle");

        // All-caps 2-char alias "SB" matches verbatim uppercase only.
        assert_eq!(
            recall_entries(&cfg, &entries, "Check SB mount", "", 8).len(),
            1
        );
        assert!(recall_entries(&cfg, &entries, "Check sb mount", "", 8).is_empty());

        // Lint passes with zero errors and zero warnings!
        let findings = lint(&cfg, &["default".into()], Timestamp::now().as_millisecond()).unwrap();
        let errs: Vec<_> = findings
            .iter()
            .filter(|f| f.level != LintLevel::Info)
            .collect();
        assert!(errs.is_empty(), "unexpected lint findings: {errs:?}");

        // Deprecate entry cleanly.
        let dep = deprecate(
            &cfg,
            DeprecateRequest {
                id: "concepts/sparse-bundle".into(),
                by: "human:admin".into(),
                superseded_by: None,
                area: None,
                preview: false,
                if_match: None,
            },
            true,
        )
        .unwrap();
        assert_eq!(dep.id, "concepts/sparse-bundle");
        let after = fs::read_to_string(root.join("concepts/sparse-bundle.md")).unwrap();
        assert!(after.contains("status: deprecated"));
    }

    #[test]
    fn update_log_text_deduplicates_same_day_bullets_only() {
        let first = update_log_text(None, "2026-12-18", "**Update**: Revised A.");
        let dup = update_log_text(Some(&first), "2026-12-18", "**Update**: Revised A.");
        assert_eq!(first, dup);

        let other = update_log_text(Some(&dup), "2026-12-18", "**Update**: Revised B.");
        assert_eq!(other.matches("Revised A.").count(), 1);
        assert_eq!(other.matches("Revised B.").count(), 1);

        let next_day = update_log_text(Some(&other), "2026-12-19", "**Update**: Revised A.");
        assert_eq!(next_day.matches("Revised A.").count(), 2);
    }
}
