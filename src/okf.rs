//! OKF v0.3 bundle reader, frontmatter parser, trust/staleness evaluator,
//! and Markdown link extractor compatible with `memory-wiki`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use jiff::Timestamp;
use regex::Regex;
use serde_yaml_ng::{Mapping, Value};

use crate::error::{Result, TesseraError};
use crate::model::{InvestigationState, SourceMeta, Staleness, TrustTier, WikiEntry};

const ALIASES_KEY: &str = "x-memory-wiki-aliases";
const LEGACY_ALIASES_KEY: &str = "x-llm-wiki-aliases";
const PROFILE_KEY: &str = "x-memory-wiki-profile";

static LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!?\[[^\]]*\]\(([^)\s]+)(?:\s+[^)]*)?\)").expect("valid regex"));

#[derive(Debug, Clone)]
pub struct ScanOutput {
    pub entries: Vec<WikiEntry>,
    pub warnings: Vec<String>,
}

/// Walks an area root and parses all OKF v0.3 concept Markdown files.
///
/// Honors OKF §3.2:
/// - Skips dot-files and dot-directories.
/// - Skips configured private area directories when scanning `"default"`.
/// - Refuses symlinks pointing outside the area root.
/// - Treats `index.md`, `log.md`, and files without a frontmatter `type` as non-concepts.
pub fn scan_okf_area(
    area_root: &Path,
    area: &str,
    private_areas: &BTreeSet<String>,
    now_ms: i64,
) -> Result<ScanOutput> {
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let canonical_root = match fs::canonicalize(area_root) {
        Ok(p) => p,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ScanOutput { entries, warnings });
        }
        Err(err) => return Err(TesseraError::Io(err)),
    };
    let mut rel_files = Vec::new();
    walk_dir(
        &canonical_root,
        area_root,
        "",
        area == "default",
        private_areas,
        &mut rel_files,
        &mut warnings,
    )?;
    rel_files.sort();

    for rel in rel_files {
        if !rel.ends_with(".md") {
            continue;
        }
        let base = rel.rsplit('/').next().unwrap_or(&rel);
        if base == "index.md" || base == "log.md" {
            continue;
        }
        let abs = area_root.join(&rel);
        let raw = fs::read_to_string(&abs)?;
        match parse_okf_markdown(&rel, area, &raw, private_areas, now_ms) {
            Ok(Some(entry)) => entries.push(entry),
            Ok(None) => {}
            Err(err) => warnings.push(format!("{rel}: {err}")),
        }
    }

    Ok(ScanOutput { entries, warnings })
}

/// Returns the ID of the first non-deprecated OKF entry marked `x-memory-wiki-profile: true`.
pub fn find_profile_id(area_root: &Path, private_areas: &BTreeSet<String>) -> Option<String> {
    let canonical_root = fs::canonicalize(area_root).ok()?;
    let mut rel_files = Vec::new();
    let mut warnings = Vec::new();
    walk_dir(
        &canonical_root,
        area_root,
        "",
        true,
        private_areas,
        &mut rel_files,
        &mut warnings,
    )
    .ok()?;
    rel_files.sort();
    for rel in rel_files {
        if !rel.ends_with(".md") {
            continue;
        }
        let base = rel.rsplit('/').next().unwrap_or(&rel);
        if base == "index.md" || base == "log.md" {
            continue;
        }
        let Ok(raw) = fs::read_to_string(area_root.join(&rel)) else {
            continue;
        };
        if !raw.contains(PROFILE_KEY) {
            continue;
        }
        let (Some(fm_str), _) = split_frontmatter(&raw) else {
            continue;
        };
        let Ok(Value::Mapping(fm)) = serde_yaml_ng::from_str::<Value>(fm_str) else {
            continue;
        };
        if present_string(&fm, "type").is_none() {
            continue;
        }
        let deprecated = present_string(&fm, "status").as_deref() == Some("deprecated");
        let is_profile = get_value(&fm, PROFILE_KEY).and_then(Value::as_bool) == Some(true);
        if is_profile && !deprecated {
            return Some(rel.strip_suffix(".md").unwrap_or(&rel).to_owned());
        }
    }
    None
}

fn walk_dir(
    canonical_root: &Path,
    area_root: &Path,
    rel_dir: &str,
    is_default_area: bool,
    private_areas: &BTreeSet<String>,
    out: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let dir_path = if rel_dir.is_empty() {
        area_root.to_path_buf()
    } else {
        area_root.join(rel_dir)
    };
    let mut read = match fs::read_dir(&dir_path) {
        Ok(iter) => iter.collect::<std::io::Result<Vec<_>>>()?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(TesseraError::Io(err)),
    };
    read.sort_by_key(|e| e.file_name());

    for item in read {
        let name = item.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with('.') {
            continue;
        }
        if rel_dir.is_empty() && is_default_area && private_areas.contains(name_str) {
            continue;
        }
        let rel = if rel_dir.is_empty() {
            name_str.to_owned()
        } else {
            format!("{rel_dir}/{name_str}")
        };
        let ft = item.file_type()?;
        if ft.is_symlink() {
            match fs::canonicalize(item.path()) {
                Ok(target) => {
                    if target != *canonical_root && !target.starts_with(canonical_root) {
                        warnings.push(format!("{rel}: symbolic link leaves the bundle root"));
                    } else if target.is_file() {
                        out.push(rel);
                    }
                }
                Err(_) => continue,
            }
        } else if ft.is_dir() {
            walk_dir(
                canonical_root,
                area_root,
                &rel,
                is_default_area,
                private_areas,
                out,
                warnings,
            )?;
        } else if ft.is_file() {
            out.push(rel);
        }
    }
    Ok(())
}

/// Splits optional leading YAML frontmatter (`---` ... `---`) from Markdown body.
pub fn split_frontmatter(raw: &str) -> (Option<&str>, &str) {
    let normalized = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let rest = if let Some(r) = normalized.strip_prefix("---\r\n") {
        r
    } else if let Some(r) = normalized.strip_prefix("---\n") {
        r
    } else {
        return (None, raw);
    };

    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" || trimmed == "..." {
            let fm = &rest[..offset];
            let body = &rest[offset + line.len()..];
            return (Some(fm), body);
        }
        offset += line.len();
    }
    if rest.trim_end_matches(['\r', '\n']) == "---" {
        return (Some(""), "");
    }
    (None, raw)
}

pub fn parse_okf_markdown(
    rel_path: &str,
    area: &str,
    raw: &str,
    private_areas: &BTreeSet<String>,
    now_ms: i64,
) -> Result<Option<WikiEntry>> {
    let (Some(fm_str), body) = split_frontmatter(raw) else {
        return Ok(None);
    };
    let val: Value = serde_yaml_ng::from_str(fm_str).map_err(|err| TesseraError::Yaml {
        path: Path::new(rel_path).to_path_buf(),
        message: err.to_string(),
    })?;
    let Some(fm) = val.as_mapping() else {
        return Ok(None);
    };
    let Some(entry_type) = present_string(fm, "type") else {
        return Ok(None);
    };

    let id = rel_path.strip_suffix(".md").unwrap_or(rel_path).to_owned();
    let title = present_string(fm, "title").unwrap_or_else(|| title_from_rel(rel_path));
    let description = present_string(fm, "description").unwrap_or_default();

    let mut aliases = Vec::new();
    let mut seen_alias = BTreeSet::new();
    for key in [ALIASES_KEY, LEGACY_ALIASES_KEY] {
        for item in string_list(fm, key) {
            if seen_alias.insert(item.clone()) {
                aliases.push(item);
            }
        }
    }
    let tags = string_list(fm, "tags");
    let status = present_string(fm, "status").unwrap_or_else(|| "stable".into());
    let tier = evaluate_trust_tier(fm);
    let stale_after = present_string(fm, "stale_after");
    let staleness = evaluate_staleness(stale_after.as_deref(), now_ms);
    let superseded_by = present_string(fm, "superseded_by");

    let (generated_by, generated_at) = match get_value(fm, "generated").and_then(Value::as_mapping)
    {
        Some(gen_map) => (present_string(gen_map, "by"), present_string(gen_map, "at")),
        None => (None, None),
    };

    let investigation_state = if entry_type.eq_ignore_ascii_case("Investigation") {
        present_string(fm, "x-tessera-state")
            .and_then(|s| InvestigationState::parse(&s))
            .or(Some(InvestigationState::Active))
    } else {
        present_string(fm, "x-tessera-state").and_then(|s| InvestigationState::parse(&s))
    };

    let source_meta = if entry_type.eq_ignore_ascii_case("Source") {
        Some(parse_source_meta(fm))
    } else {
        None
    };

    let links = extract_internal_links(body, rel_path, area, private_areas);

    Ok(Some(WikiEntry {
        id,
        area: area.to_owned(),
        rel_path: rel_path.to_owned(),
        entry_type,
        title,
        description,
        aliases,
        tags,
        status,
        tier,
        stale_after,
        staleness,
        superseded_by,
        generated_by,
        generated_at,
        investigation_state,
        source_meta,
        links,
        body: body.to_owned(),
    }))
}

fn parse_source_meta(fm: &Mapping) -> SourceMeta {
    let mut resources = Vec::new();
    if let Some(sources) = get_value(fm, "sources") {
        for item in value_as_list(sources) {
            if let Some(map) = item.as_mapping()
                && let Some(res) = present_string(map, "resource")
            {
                resources.push(res);
            } else if let Some(s) = item.as_str()
                && !s.trim().is_empty()
            {
                resources.push(s.trim().to_owned());
            }
        }
    }
    SourceMeta {
        kind: present_string(fm, "x-tessera-kind"),
        authors: string_list(fm, "x-tessera-authors"),
        year: present_scalar_string(fm, "x-tessera-year"),
        citation_key: present_string(fm, "x-tessera-citation-key"),
        file: present_string(fm, "x-tessera-file"),
        resources,
    }
}

fn title_from_rel(rel: &str) -> String {
    let stem = rel
        .rsplit('/')
        .next()
        .unwrap_or(rel)
        .strip_suffix(".md")
        .unwrap_or(rel);
    stem.replace(['-', '_'], " ")
}

fn get_value<'a>(map: &'a Mapping, key: &str) -> Option<&'a Value> {
    map.get(Value::String(key.into()))
}

fn is_present(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Sequence(seq) => !seq.is_empty(),
        _ => true,
    }
}

fn present_string(map: &Mapping, key: &str) -> Option<String> {
    let val = get_value(map, key)?;
    if !is_present(val) {
        return None;
    }
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn present_scalar_string(map: &Mapping, key: &str) -> Option<String> {
    present_string(map, key)
}

fn value_as_list(val: &Value) -> Vec<&Value> {
    if !is_present(val) {
        return Vec::new();
    }
    match val {
        Value::Sequence(seq) => seq.iter().collect(),
        other => vec![other],
    }
}

fn string_list(map: &Mapping, key: &str) -> Vec<String> {
    let Some(val) = get_value(map, key) else {
        return Vec::new();
    };
    value_as_list(val)
        .into_iter()
        .filter_map(|item| match item {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .collect()
}

/// Parses OKF §5 timestamp: either `YYYY-MM-DD` (UTC start of day) or RFC 3339 with offset.
pub fn parse_okf_timestamp_ms(raw: &str) -> Option<i64> {
    let text = raw.trim();
    if text.len() == 10
        && text.as_bytes()[4] == b'-'
        && text.as_bytes()[7] == b'-'
        && crate::calendar::validate_civil_date(text).is_ok()
    {
        let iso = format!("{text}T00:00:00Z");
        return iso.parse::<Timestamp>().ok().map(|t| t.as_millisecond());
    }
    text.parse::<Timestamp>().ok().map(|t| t.as_millisecond())
}

fn evaluate_trust_tier(fm: &Mapping) -> TrustTier {
    let since = match get_value(fm, "generated").and_then(Value::as_mapping) {
        Some(gen_map) => match present_string(gen_map, "at") {
            Some(at_str) => parse_okf_timestamp_ms(&at_str).unwrap_or(i64::MAX),
            None => i64::MIN,
        },
        None => i64::MIN,
    };

    let mut tier = TrustTier::Unverified;
    if let Some(verified) = get_value(fm, "verified") {
        for event in value_as_list(verified) {
            let Some(ev_map) = event.as_mapping() else {
                continue;
            };
            let (Some(by), Some(at_str)) =
                (present_string(ev_map, "by"), present_string(ev_map, "at"))
            else {
                continue;
            };
            let Some(at_ms) = parse_okf_timestamp_ms(&at_str) else {
                continue;
            };
            if at_ms < since {
                continue;
            }
            if by.starts_with("human:") {
                return TrustTier::HumanReviewed;
            }
            tier = TrustTier::MachineConfirmed;
        }
    }
    tier
}

fn evaluate_staleness(stale_after: Option<&str>, now_ms: i64) -> Staleness {
    let Some(raw) = stale_after else {
        return Staleness::Fresh;
    };
    match parse_okf_timestamp_ms(raw) {
        Some(at_ms) if now_ms >= at_ms => Staleness::Stale,
        Some(_) => Staleness::Fresh,
        None => Staleness::Malformed,
    }
}

/// Extracts unique internal OKF entry IDs referenced by relative Markdown links,
/// skipping fenced/inline code blocks and external URLs.
pub fn extract_internal_links(
    body: &str,
    from_rel: &str,
    area: &str,
    private_areas: &BTreeSet<String>,
) -> Vec<String> {
    let mut out = BTreeSet::new();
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
        for caps in LINK_RE.captures_iter(&cleaned) {
            if caps.get(0).is_some_and(|m| m.as_str().starts_with('!')) {
                continue;
            }
            let target = &caps[1];
            if let Some(resolved) = resolve_internal_link(target, from_rel, area, private_areas) {
                out.insert(resolved);
            }
        }
    }
    out.into_iter().collect()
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

fn resolve_internal_link(
    raw_target: &str,
    from_rel: &str,
    area: &str,
    private_areas: &BTreeSet<String>,
) -> Option<String> {
    let target = raw_target.split('#').next().unwrap_or("").trim();
    if target.is_empty()
        || target.contains("://")
        || target.starts_with("mailto:")
        || target.starts_with("session:")
    {
        return None;
    }

    let mut stack: Vec<&str> = Vec::new();
    if let Some(abs_bundle) = target.strip_prefix('/') {
        for seg in abs_bundle.split('/') {
            apply_segment(&mut stack, seg)?;
        }
    } else {
        if let Some((parent, _)) = from_rel.rsplit_once('/') {
            for seg in parent.split('/') {
                if !seg.is_empty() {
                    stack.push(seg);
                }
            }
        }
        for seg in target.split('/') {
            apply_segment(&mut stack, seg)?;
        }
    }

    if stack.is_empty() {
        return None;
    }
    let joined = stack.join("/");
    if !joined.ends_with(".md") {
        return None;
    }
    if area == "default"
        && stack
            .first()
            .is_some_and(|first| private_areas.contains(*first))
    {
        return None;
    }
    Some(joined.strip_suffix(".md").unwrap_or(&joined).to_owned())
}

fn apply_segment<'a>(stack: &mut Vec<&'a str>, seg: &'a str) -> Option<()> {
    match seg {
        "" | "." => Some(()),
        ".." => {
            stack.pop()?;
            Some(())
        }
        other => {
            stack.push(other);
            Some(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_okf_trust_staleness_links_and_source() {
        let md = r#"---
type: Source
title: Histories
description: Polybius's account of the rise of Rome.
tags: [classics, history]
x-memory-wiki-aliases: [Polybius]
status: stable
x-tessera-kind: book
x-tessera-authors: [Polybius]
x-tessera-year: -146
x-tessera-file: ~/Books/histories.epub
generated: { by: "omp/claude-opus-5-5", at: "2026-12-10T10:00:00Z" }
verified:
  - { by: "human:admin", at: "2026-12-11T10:00:00Z" }
stale_after: 2026-12-12
---
See [Clio](../projects/clio.md) and `[ignored](../entities/fake.md)`.
Also [external](https://example.com) and [private](../personal/secret.md).
"#;
        let private = BTreeSet::from(["personal".to_owned()]);
        let now = parse_okf_timestamp_ms("2026-12-12T12:00:00Z").unwrap();
        let entry = parse_okf_markdown("sources/histories.md", "default", md, &private, now)
            .unwrap()
            .unwrap();
        assert_eq!(entry.id, "sources/histories");
        assert_eq!(entry.entry_type, "Source");
        assert_eq!(entry.tier, TrustTier::HumanReviewed);
        assert_eq!(entry.staleness, Staleness::Stale);
        assert_eq!(entry.aliases, vec!["Polybius"]);
        assert_eq!(entry.links, vec!["projects/clio"]);
        let meta = entry.source_meta.unwrap();
        assert_eq!(meta.kind.as_deref(), Some("book"));
        assert_eq!(meta.year.as_deref(), Some("-146"));
        assert_eq!(meta.file.as_deref(), Some("~/Books/histories.epub"));
    }

    #[test]
    fn revision_newer_than_verification_demotes_tier() {
        let md = r#"---
type: Project
title: Clio
description: Music library manager.
status: draft
generated: { by: "omp/claude-opus-5-5", at: "2026-12-12T23:28:57Z" }
verified:
  - { by: "human:admin", at: "2026-12-12T19:43:19Z" }
---
Body text.
"#;
        let entry = parse_okf_markdown("projects/clio.md", "default", md, &BTreeSet::new(), 0)
            .unwrap()
            .unwrap();
        assert_eq!(entry.tier, TrustTier::Unverified);
        assert_eq!(entry.status, "draft");
    }
}
