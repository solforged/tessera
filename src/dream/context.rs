//! Deterministic 0-token context & prompt builder for 3-pillar overnight dreaming:
//! OKF manifest, local repo source-drift detection, lint/staleness/orphan triage,
//! preloaded concept bodies, PLUS compact open-task and card-deck inventories so
//! overnight proposals never duplicate existing commitments or flashcards.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::Timestamp;

use crate::config::{AppConfig, expand_tilde};
use crate::dream::harvest::{DREAM_MARKER, DreamState, HarvestOutput};
use crate::error::Result;
use crate::model::{CardBody, ProposalState, Staleness, WikiEntry};
use crate::okf::{parse_okf_timestamp_ms, scan_okf_area};
use crate::wiki_ops::{LintFinding, LintLevel, NowPage, lint, read_now, recall_entries};
use crate::yaml_store;

const MAX_PRELOADS: usize = 14;
const MAX_PRELOAD_CHARS: usize = 24_000;
const MAX_DRIFT: usize = 6;
const MAX_DRIFT_CHARS: usize = 1500;
const MAX_ORPHAN_PRELOADS: usize = 4;
const HYGIENE_INTERVAL_MS: i64 = 7 * 86_400_000;

#[derive(Debug, Clone)]
pub struct DriftedSource {
    pub id: String,
    pub resource: String,
    pub commits: Vec<String>,
    pub excerpt: String,
}

#[derive(Debug, Clone)]
pub struct PreloadedEntry {
    pub id: String,
    pub reason: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct DreamContext {
    pub files: Vec<WikiEntry>,
    pub manifest: String,
    pub preloaded: Vec<PreloadedEntry>,
    pub drifted_sources: Vec<DriftedSource>,
    pub lint_issues: Vec<LintFinding>,
    pub stale_count: usize,
    pub orphan_count: usize,
    pub hygiene_due: bool,
    pub now_page: Option<NowPage>,
    pub now_needs_refresh: bool,
    pub repo_activity: String,
    pub task_inventory: String,
    pub card_inventory: String,
    pub has_actionable_work: bool,
}

fn discover_repos(repo_roots: &[String], home: &Path) -> BTreeMap<String, PathBuf> {
    let mut repos = BTreeMap::new();
    for raw in repo_roots {
        let abs = expand_tilde(raw, home);
        let Ok(rd) = fs::read_dir(&abs) else {
            continue;
        };
        for entry in rd.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.') {
                continue;
            }
            let p = entry.path();
            if entry.file_type().is_ok_and(|ft| ft.is_dir())
                && p.join(".git").exists()
                && !repos.contains_key(name_str)
            {
                repos.insert(name_str.to_owned(), p);
            }
        }
    }
    repos
}

fn resolve_repo_source(
    resource: &str,
    repos: &BTreeMap<String, PathBuf>,
    home: &Path,
) -> Option<(PathBuf, String, PathBuf)> {
    let trimmed = resource.trim();
    if trimmed.is_empty() || trimmed.contains("://") || trimmed.starts_with("session:") {
        return None;
    }
    if trimmed.starts_with("~/") || trimmed.starts_with('/') {
        let abs = expand_tilde(trimmed, home);
        if !abs.is_file() {
            return None;
        }
        for repo_path in repos.values() {
            if let Ok(rel) = abs.strip_prefix(repo_path) {
                return Some((
                    repo_path.clone(),
                    rel.to_string_lossy().replace('\\', "/"),
                    abs,
                ));
            }
        }
        return None;
    }
    let (repo_name, rel_path) = trimmed.split_once('/')?;
    let repo_path = repos.get(repo_name)?;
    if rel_path.is_empty() {
        return None;
    }
    let abs = repo_path.join(rel_path);
    abs.is_file()
        .then_some((repo_path.clone(), rel_path.to_owned(), abs))
}

fn detect_drift(
    root: &Path,
    files: &[WikiEntry],
    repos: &BTreeMap<String, PathBuf>,
    home: &Path,
) -> (Vec<DriftedSource>, BTreeSet<String>) {
    let mut hits = Vec::new();
    let mut drifted_ids = BTreeSet::new();
    for file in files {
        if hits.len() >= MAX_DRIFT {
            break;
        }
        let Some(gen_at) = file.generated_at.as_deref() else {
            continue;
        };
        let Some(gen_ms) = parse_okf_timestamp_ms(gen_at) else {
            continue;
        };
        let Ok(since_ts) = Timestamp::from_millisecond(gen_ms + 1000) else {
            continue;
        };
        let since_iso = since_ts.to_string();
        let raw = fs::read_to_string(root.join(&file.rel_path)).unwrap_or_default();
        let sources = extract_frontmatter_sources(&raw);
        for resource in sources {
            if hits.len() >= MAX_DRIFT {
                break;
            }
            let Some((repo_path, rel_path, abs)) = resolve_repo_source(&resource, repos, home)
            else {
                continue;
            };
            let Ok(log_out) = Command::new("git")
                .arg("-C")
                .arg(&repo_path)
                .args([
                    "log",
                    &format!("--since={since_iso}"),
                    "--oneline",
                    "-n",
                    "5",
                    "--",
                    &rel_path,
                ])
                .output()
            else {
                continue;
            };
            let log_txt = String::from_utf8_lossy(&log_out.stdout).trim().to_owned();
            if !log_out.status.success() || log_txt.is_empty() {
                continue;
            }
            let commits: Vec<String> = log_txt.lines().map(str::to_owned).collect();
            let oldest = commits
                .last()
                .and_then(|l| l.split_whitespace().next())
                .unwrap_or("HEAD");
            let diff_txt = Command::new("git")
                .arg("-C")
                .arg(&repo_path)
                .args([
                    "diff",
                    "--unified=1",
                    &format!("{oldest}^..HEAD"),
                    "--",
                    &rel_path,
                ])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fs::read_to_string(&abs).unwrap_or_default());
            let excerpt: String = diff_txt.chars().take(MAX_DRIFT_CHARS).collect();
            hits.push(DriftedSource {
                id: file.id.clone(),
                resource,
                commits,
                excerpt,
            });
            drifted_ids.insert(file.id.clone());
        }
    }
    (hits, drifted_ids)
}

fn extract_frontmatter_sources(raw: &str) -> Vec<String> {
    let (Some(yaml), _) = crate::okf::split_frontmatter(raw) else {
        return Vec::new();
    };
    let Ok(serde_yaml_ng::Value::Mapping(m)) =
        serde_yaml_ng::from_str::<serde_yaml_ng::Value>(yaml)
    else {
        return Vec::new();
    };
    let Some(val) = m.get(serde_yaml_ng::Value::String("sources".into())) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(seq) = val.as_sequence() {
        for item in seq {
            if let Some(s) = item.as_str() {
                out.push(s.trim().to_owned());
            } else if let Some(sub) = item.as_mapping()
                && let Some(r) = sub
                    .get(serde_yaml_ng::Value::String("resource".into()))
                    .and_then(serde_yaml_ng::Value::as_str)
            {
                out.push(r.trim().to_owned());
            }
        }
    }
    out
}

fn recent_repo_activity(repos: &BTreeMap<String, PathBuf>, now_ms: i64) -> String {
    let since = Timestamp::from_millisecond(now_ms - 14 * 86_400_000)
        .map(|t| t.to_string())
        .unwrap_or_default();
    let mut lines = Vec::new();
    for (name, repo_path) in repos {
        if let Ok(out) = Command::new("git")
            .arg("-C")
            .arg(repo_path)
            .args(["log", &format!("--since={since}"), "--oneline", "-n", "5"])
            .output()
            && out.status.success()
        {
            let txt = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if !txt.is_empty() {
                lines.push(format!("- {name}:\n  {}", txt.replace('\n', "\n  ")));
            }
        }
    }
    lines.join("\n").chars().take(2500).collect()
}

fn build_task_and_card_inventories(area_root: &Path) -> (String, String) {
    let tasks = yaml_store::load_all_tasks(area_root).unwrap_or_default();
    let task_lines: Vec<String> = tasks
        .iter()
        .filter(|t| {
            (t.proposal == ProposalState::Active && t.status.is_open())
                || t.proposal == ProposalState::Draft
        })
        .take(40)
        .map(|t| {
            let tag = if t.proposal == ProposalState::Draft {
                "proposed"
            } else {
                t.status.as_str()
            };
            let proj = t
                .project
                .as_deref()
                .map(|p| format!(" [{p}]"))
                .unwrap_or_default();
            format!("- ({tag}){proj} {}", t.title)
        })
        .collect();
    let task_inv = if task_lines.is_empty() {
        "(none)".into()
    } else {
        task_lines.join("\n")
    };

    let cards = yaml_store::load_all_cards(area_root).unwrap_or_default();
    let mut deck_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut fronts = Vec::new();
    for c in &cards {
        if c.proposal == ProposalState::Dismissed {
            continue;
        }
        *deck_counts.entry(c.deck.clone()).or_insert(0) += 1;
        if fronts.len() < 40 {
            let preview = match &c.body {
                CardBody::Basic { front, .. } => front.as_str(),
                CardBody::Cloze { text } => text.as_str(),
            };
            let short: String = preview.chars().take(90).collect();
            fronts.push(format!("- [{}] {short}", c.deck));
        }
    }
    let decks_line = if deck_counts.is_empty() {
        "Decks: (none yet)".into()
    } else {
        let parts: Vec<String> = deck_counts
            .iter()
            .map(|(d, n)| format!("{d} ({n})"))
            .collect();
        format!("Existing decks: {}", parts.join(", "))
    };
    let card_inv = if fronts.is_empty() {
        decks_line
    } else {
        format!("{decks_line}\nRecent fronts:\n{}", fronts.join("\n"))
    };

    (task_inv, card_inv)
}

pub fn build_dream_context(
    cfg: &AppConfig,
    harvest: &HarvestOutput,
    state: &DreamState,
    now_ms: i64,
    force: bool,
    days: Option<f64>,
    home: &Path,
) -> Result<DreamContext> {
    let areas = vec!["default".to_owned()];
    let scanned = scan_okf_area(&cfg.wiki_root, "default", &cfg.private_areas, now_ms)?;
    let files = scanned.entries;
    let findings = lint(cfg, &areas, now_ms)?;
    let now_page = read_now(cfg, &areas, now_ms)?.into_iter().next();
    let now_needs_refresh = match &now_page {
        None => true,
        Some(p) => p.staleness != Staleness::Fresh,
    };

    let mut inbound: BTreeMap<String, usize> =
        files.iter().map(|f| (f.id.clone(), 0usize)).collect();
    for f in &files {
        for target in &f.links {
            if target != &f.id
                && let Some(cnt) = inbound.get_mut(target)
            {
                *cnt += 1;
            }
        }
    }

    let repos = discover_repos(&cfg.dream.repo_roots, home);
    let (drifted_sources, drifted_ids) = detect_drift(&cfg.wiki_root, &files, &repos, home);
    let lint_issues: Vec<LintFinding> = findings
        .into_iter()
        .filter(|f| matches!(f.level, LintLevel::Error | LintLevel::Warning))
        .collect();
    let lint_rels: BTreeSet<String> = lint_issues.iter().map(|f| f.rel.clone()).collect();
    let stale_files: Vec<&WikiEntry> = files
        .iter()
        .filter(|f| f.staleness != Staleness::Fresh)
        .collect();
    let orphan_files: Vec<&WikiEntry> = files
        .iter()
        .filter(|f| f.status != "deprecated" && inbound.get(&f.id).copied().unwrap_or(0) == 0)
        .collect();

    let last_hygiene_ms = state
        .last_hygiene_at
        .as_deref()
        .and_then(|s| s.parse::<Timestamp>().ok())
        .map(|t| t.as_millisecond())
        .unwrap_or(0);
    let hygiene_due = last_hygiene_ms == 0 || now_ms - last_hygiene_ms >= HYGIENE_INTERVAL_MS;

    let has_actionable_work = force
        || days.is_some()
        || harvest.substantive_turns >= cfg.dream.min_turns
        || !drifted_sources.is_empty()
        || !stale_files.is_empty()
        || !lint_issues.is_empty()
        || now_needs_refresh
        || (!orphan_files.is_empty() && hygiene_due);

    let manifest = files
        .iter()
        .map(|f| {
            let mut flags = Vec::new();
            if f.staleness != Staleness::Fresh {
                flags.push("STALE");
            }
            if drifted_ids.contains(&f.id) {
                flags.push("DRIFT");
            }
            if f.status != "deprecated" && inbound.get(&f.id).copied().unwrap_or(0) == 0 {
                flags.push("ORPHAN");
            }
            let aliases = if f.aliases.is_empty() {
                String::new()
            } else {
                format!(" | aliases: {}", f.aliases.join(", "))
            };
            let tags = if f.tags.is_empty() {
                String::new()
            } else {
                format!(" | tags: {}", f.tags.join(", "))
            };
            let flag_str = if flags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", flags.join(","))
            };
            format!(
                "- {} | {} | {}/{} | \"{}\"{aliases}{tags}{flag_str} — {}",
                f.id,
                f.entry_type,
                f.status,
                f.tier.as_str(),
                f.title,
                f.description
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let mut queue: Vec<(&WikiEntry, &'static str)> = Vec::new();
    let mut queued = BTreeSet::new();
    let mut enqueue =
        |f: &'static str, entry: &WikiEntry, queue: &mut Vec<(String, &'static str)>| {
            if queue.len() < MAX_PRELOADS && queued.insert(entry.id.clone()) {
                queue.push((entry.id.clone(), f));
            }
        };
    let mut q_ids: Vec<(String, &'static str)> = Vec::new();
    for f in files.iter().filter(|f| drifted_ids.contains(&f.id)) {
        enqueue("source-drift", f, &mut q_ids);
    }
    for f in &stale_files {
        enqueue("stale", f, &mut q_ids);
    }
    for f in files.iter().filter(|f| lint_rels.contains(&f.rel_path)) {
        enqueue("lint", f, &mut q_ids);
    }
    if !harvest.digest_text.is_empty() {
        for hit in recall_entries(cfg, &files, &harvest.digest_text, "", 12) {
            let base_id = hit.id.split('#').next().unwrap_or(&hit.id);
            if let Some(f) = files.iter().find(|e| e.id == base_id) {
                enqueue("mentioned", f, &mut q_ids);
            }
        }
    }
    if !orphan_files.is_empty() {
        let offset = (state.runs.len() * MAX_ORPHAN_PRELOADS) % orphan_files.len();
        for i in 0..MAX_ORPHAN_PRELOADS.min(orphan_files.len()) {
            let f = orphan_files[(offset + i) % orphan_files.len()];
            enqueue("orphan", f, &mut q_ids);
        }
    }
    for (id, reason) in &q_ids {
        if let Some(e) = files.iter().find(|f| &f.id == id) {
            queue.push((e, reason));
        }
    }

    let mut preloaded = Vec::new();
    let mut chars = 0usize;
    for (file, reason) in queue {
        let mut lines = vec![
            format!(
                "#### {} ({}, {}, {}; {reason})",
                file.id,
                file.entry_type,
                file.status,
                file.tier.as_str()
            ),
            format!("title: {}", file.title),
            format!("description: {}", file.description),
        ];
        if !file.aliases.is_empty() {
            lines.push(format!("aliases: {}", file.aliases.join(", ")));
        }
        if !file.tags.is_empty() {
            lines.push(format!("tags: {}", file.tags.join(", ")));
        }
        let body = if file.body.trim().is_empty() {
            "(empty body)"
        } else {
            file.body.trim()
        };
        lines.push(format!("\n{body}"));
        let text = lines.join("\n");
        if chars + text.len() > MAX_PRELOAD_CHARS && !preloaded.is_empty() {
            break;
        }
        chars += text.len();
        preloaded.push(PreloadedEntry {
            id: file.id.clone(),
            reason: (*reason).to_owned(),
            text,
        });
    }

    let (task_inventory, card_inventory) = build_task_and_card_inventories(&cfg.wiki_root);
    let repo_activity = if now_needs_refresh {
        recent_repo_activity(&repos, now_ms)
    } else {
        String::new()
    };

    Ok(DreamContext {
        stale_count: stale_files.len(),
        orphan_count: orphan_files.len(),
        files,
        manifest,
        preloaded,
        drifted_sources,
        lint_issues,
        hygiene_due,
        now_page,
        now_needs_refresh,
        repo_activity,
        task_inventory,
        card_inventory,
        has_actionable_work,
    })
}

pub fn build_dream_prompts(
    ctx: &DreamContext,
    harvest: &HarvestOutput,
    cfg: &AppConfig,
    date_iso: &str,
) -> (String, String) {
    let max_writes = cfg.dream.max_writes;
    let max_tasks = cfg.dream.max_task_proposals;
    let max_cards = cfg.dream.max_card_proposals;
    let now_limit = cfg.now_limit.min(1800);

    let system = format!(
        "{DREAM_MARKER}\n\
You are the overnight 3-pillar consolidation (\"dream\") pass for Tessera (an OKF v0.3 memory-wiki + tasks + FSRS-6 study system).\n\
Output ONLY a single valid JSON object matching the schema below. No prose outside JSON.\n\n\
Rules:\n\
1. Pillar 1 — Wiki knowledge (`creates`, `updates`, `deprecations`, `now`):\n\
   - Capture only durable knowledge useful across future sessions (user corrections, canonical Entity/Concept/Project/Investigation/Source entries, aliases, relative Markdown links, real drift).\n\
   - Fold narrow details into owning entries instead of minting transient files. Never include secrets, tokens, keys, or private-area info.\n\
   - Link entries with relative Markdown links like [Tern](../entities/tern.md), NEVER [[wikilinks]].\n\
   - ONLY set `body` for entries shown in `## Pre-loaded concepts` (or entries with an empty body). For manifest-only entries set `body: null`.\n\
   - Touch `stable` entries only for genuine factual drift. Total creates + updates + deprecations <= {max_writes}.\n\
   - Set `now` (<= {now_limit} UTF-8 bytes) ONLY when `now_needs_refresh` is true; otherwise null.\n\
2. Pillar 2 — Proposed follow-up tasks (`proposed_tasks`, <= {max_tasks}):\n\
   - Propose ONLY concrete, unresolved commitments or follow-ups explicitly deferred in transcripts (NOT already listed in Open/Proposed Tasks).\n\
   - All proposed tasks wait in Tern Triage (`proposal: draft`) for human approval. Return [] if none warrant proposing.\n\
3. Pillar 3 — Proposed FSRS flashcards (`proposed_cards`, <= {max_cards}):\n\
   - Propose ONLY high-value atomic flashcards (basic or `{{{{c1::answer}}}}` cloze) for durable concepts, non-obvious systems mechanics, language/classics items, or lessons learned that the user would benefit from retaining in their own memory.\n\
   - Never duplicate existing card fronts; prefer existing deck names when fitting. All proposed cards wait in Tern Triage (`proposal: draft`). Return [] if none warrant proposing.\n\n\
JSON schema:\n\
{{\n\
  \"summary\": \"1-2 sentence summary\",\n\
  \"creates\": [{{ \"type\": \"Concept|Entity|Project|Investigation|Source\", \"title\": \"...\", \"description\": \"...\", \"aliases\": [], \"tags\": [], \"sources\": [], \"stale_after\": null, \"body\": \"...\" }}],\n\
  \"updates\": [{{ \"id\": \"entities/example\", \"reason\": \"...\", \"title\": null, \"description\": null, \"aliases\": [], \"tags\": [], \"sources\": [], \"replace_lists\": false, \"stale_after\": null, \"body\": null }}],\n\
  \"deprecations\": [{{ \"id\": \"concepts/old\", \"superseded_by\": \"new.md\", \"reason\": \"...\" }}],\n\
  \"now\": null,\n\
  \"proposed_tasks\": [{{ \"title\": \"...\", \"project\": \"projects/example\", \"scheduled\": null, \"deadline\": null, \"priority\": \"high|medium|low\", \"tags\": [], \"notes\": null, \"reason\": \"...\" }}],\n\
  \"proposed_cards\": [{{ \"kind\": \"basic|cloze\", \"front\": \"...\", \"back\": \"...\", \"bidirectional\": false, \"text\": null, \"deck\": \"Systems\", \"hint\": null, \"notes\": null, \"source\": \"projects/example\", \"locator\": null, \"tags\": [], \"reason\": \"...\" }}],\n\
  \"notes\": []\n\
}}"
    );

    let mut sections = vec![format!(
        "Date: {date_iso} | max_writes: {max_writes} | max_task_proposals: {max_tasks} | max_card_proposals: {max_cards} | now_needs_refresh: {}",
        ctx.now_needs_refresh
    )];
    if let Some(np) = &ctx.now_page {
        sections.push(format!("## Current now.md\n{}", np.text));
    }
    if !ctx.repo_activity.is_empty() {
        sections.push(format!(
            "## Recent local repo commits (14d)\n{}",
            ctx.repo_activity
        ));
    }
    sections.push(format!(
        "## Wiki Manifest ({} concepts, {} orphans, {} stale)\n{}",
        ctx.files.len(),
        ctx.orphan_count,
        ctx.stale_count,
        if ctx.manifest.is_empty() {
            "(empty)"
        } else {
            &ctx.manifest
        }
    ));
    sections.push(format!(
        "## Open & Proposed Tasks (do not duplicate)\n{}",
        ctx.task_inventory
    ));
    sections.push(format!(
        "## Card Decks & Recent Fronts (do not duplicate)\n{}",
        ctx.card_inventory
    ));
    if !ctx.lint_issues.is_empty() {
        let lines: Vec<String> = ctx
            .lint_issues
            .iter()
            .map(|f| format!("- {} {}: {}", f.level.as_str(), f.rel, f.message))
            .collect();
        sections.push(format!("## Lint warnings/errors\n{}", lines.join("\n")));
    }
    if !ctx.drifted_sources.is_empty() {
        let blocks: Vec<String> = ctx
            .drifted_sources
            .iter()
            .map(|d| {
                format!(
                    "### {} <- {}\n{}\n{}",
                    d.id,
                    d.resource,
                    d.commits.join("\n"),
                    d.excerpt
                )
            })
            .collect();
        sections.push(format!("## Drifted local sources\n{}", blocks.join("\n\n")));
    }
    if !ctx.preloaded.is_empty() {
        let blocks: Vec<&str> = ctx.preloaded.iter().map(|p| p.text.as_str()).collect();
        sections.push(format!(
            "## Pre-loaded concepts\n{}",
            blocks.join("\n\n---\n\n")
        ));
    }
    sections.push(format!(
        "## New transcripts ({} sessions, {} substantive turns{})\n{}",
        harvest.sessions.len(),
        harvest.substantive_turns,
        if harvest.truncated { ", truncated" } else { "" },
        if harvest.digest_text.is_empty() {
            "(none)"
        } else {
            &harvest.digest_text
        }
    ));

    (system, sections.join("\n\n"))
}
