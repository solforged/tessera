//! Drop-in `wiki` CLI compatibility layer (activated when `argv[0]` basename is `wiki`)
//! plus shared multi-area OKF query helpers used by `tessera wiki`, `sync`, and `area`.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::areas::{
    area_status, create_area, is_mounted, lock_area, restore_area, sync_area, unlock_area,
};
use crate::config::{AppConfig, DreamRole, is_agent_env};
use crate::dream::{
    self, DreamRunOptions,
    schedule::{
        DEFAULT_LEAF_INTERVAL, dream_schedule_status, install_dream_schedule,
        uninstall_dream_schedule,
    },
};
use crate::error::{Result, TesseraError, validation};
use crate::git_sync::{
    DEFAULT_SYNC_INTERVAL, format_sync_state_lines, git_sync_status, install_sync_schedule,
    sync_default, uninstall_sync_schedule,
};
use crate::hooks;
use crate::model::{Staleness, WikiEntry};
use crate::okf::scan_okf_area;
use crate::wiki_ops::{
    self, CaptureRequest, DeprecateRequest, LintLevel, file_sha256, find_entry,
    format_entry_summary, format_recall, init_wiki, lint, lookup_ranked, normalize_key, read_now,
    read_recent, recall_entries, reindex_indexes, verify, write_now,
};

#[derive(Debug, Parser)]
#[command(
    name = "wiki",
    version,
    about = "OKF v0.3 memory-wiki CLI (powered by Tessera)"
)]
struct WikiCli {
    #[arg(long = "area", global = true)]
    areas: Vec<String>,
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: WikiCompatCmd,
}

#[derive(Debug, Subcommand)]
enum WikiCompatCmd {
    Root,
    Init,
    Hook {
        target: String,
    },
    Lookup {
        words: Vec<String>,
    },
    Search {
        words: Vec<String>,
        #[arg(long = "type")]
        entry_type: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        stale: bool,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    List {
        #[arg(long = "type")]
        entry_type: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        stale: bool,
        #[arg(long)]
        limit: Option<usize>,
    },
    Show {
        words: Vec<String>,
    },
    Recall {
        words: Vec<String>,
    },
    Recent {
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    Now {
        words: Vec<String>,
        #[arg(long)]
        set: bool,
        #[arg(long)]
        body: Option<String>,
        #[arg(long = "body-file")]
        body_file: Option<String>,
        #[arg(long = "stale-after")]
        stale_after: Option<String>,
        #[arg(long)]
        preview: bool,
        #[arg(long = "if-match")]
        if_match: Option<String>,
    },
    Status,
    Context,
    Capture {
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[arg(long = "type")]
        entry_type: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long = "alias")]
        aliases: Vec<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long = "source")]
        sources: Vec<String>,
        #[arg(long = "replace-lists")]
        replace_lists: bool,
        #[arg(long)]
        body: Option<String>,
        #[arg(long = "body-file")]
        body_file: Option<String>,
        #[arg(long)]
        resource: Option<String>,
        #[arg(long = "stale-after")]
        stale_after: Option<String>,
        #[arg(long)]
        slug: Option<String>,
        #[arg(long)]
        preview: bool,
        #[arg(long = "if-match")]
        if_match: Option<String>,
    },
    Deprecate {
        words: Vec<String>,
        #[arg(long)]
        by: Option<String>,
        #[arg(long = "superseded-by")]
        superseded_by: Option<String>,
        #[arg(long)]
        preview: bool,
        #[arg(long = "if-match")]
        if_match: Option<String>,
    },
    Verify {
        words: Vec<String>,
        #[arg(long)]
        yes: bool,
    },
    Review,
    Index,
    Lint {
        #[arg(long)]
        strict: bool,
    },
    Sync {
        args: Vec<String>,
        #[arg(long, default_value = "origin")]
        remote: String,
        #[arg(long)]
        pull: bool,
        #[arg(long)]
        push: bool,
        #[arg(long)]
        interval: Option<u64>,
    },
    Area {
        args: Vec<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        sync: bool,
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        pull: bool,
        #[arg(long)]
        push: bool,
        #[arg(long = "allow-dirty")]
        allow_dirty: bool,
    },
    Dream {
        args: Vec<String>,
        #[arg(long)]
        now: bool,
        #[arg(long = "dry-run")]
        dry_run: bool,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        days: Option<f64>,
        #[arg(long)]
        role: Option<String>,
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        thinking: Option<String>,
        #[arg(long)]
        pull: bool,
        #[arg(long)]
        interval: Option<u64>,
    },
}

/// Resolves `--area` flags (`default`, named unlocked private area, or `all`).
pub fn resolve_open_areas(cfg: &AppConfig, requested: &[String]) -> Result<Vec<String>> {
    let raw: Vec<String> = if requested.is_empty() {
        vec!["default".into()]
    } else {
        requested.to_vec()
    };
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for item in raw {
        if item == "default" {
            if seen.insert("default".into()) {
                out.push("default".into());
            }
        } else if item == "all" {
            if seen.insert("default".into()) {
                out.push("default".into());
            }
            if !cfg.default_only {
                for name in &cfg.private_areas {
                    if is_mounted(&cfg.wiki_root, name) && seen.insert(name.clone()) {
                        out.push(name.clone());
                    }
                }
            }
        } else {
            if cfg.default_only {
                return Err(TesseraError::Policy(
                    "private areas are disabled in this environment (MEMORY_WIKI_DEFAULT_ONLY)"
                        .into(),
                ));
            }
            if !cfg.private_areas.contains(&item) {
                return Err(validation(format!("unknown area \"{item}\"")));
            }
            if !is_mounted(&cfg.wiki_root, &item) {
                return Err(validation(format!(
                    "area \"{item}\" is locked; unlock it first"
                )));
            }
            if seen.insert(item.clone()) {
                out.push(item);
            }
        }
    }
    Ok(out)
}

pub fn load_entries(cfg: &AppConfig, areas: &[String], now_ms: i64) -> Result<Vec<WikiEntry>> {
    let mut all = Vec::new();
    for area in areas {
        let root = cfg.area_root(area)?;
        let scanned = scan_okf_area(&root, area, &cfg.private_areas, now_ms)?;
        all.extend(scanned.entries);
    }
    Ok(all)
}

pub fn describe_entry_json(cfg: &AppConfig, e: &WikiEntry) -> Value {
    let abs = cfg
        .area_root(&e.area)
        .unwrap_or_else(|_| cfg.wiki_root.clone())
        .join(&e.rel_path);
    let rev = fs::read_to_string(&abs)
        .map(|s| file_sha256(&s))
        .unwrap_or_default();
    let stale_val = match e.staleness {
        Staleness::Fresh => Value::Bool(false),
        Staleness::Stale => Value::Bool(true),
        Staleness::Malformed => Value::String("malformed".into()),
    };
    json!({
        "id": e.id,
        "path": abs,
        "area": e.area,
        "type": e.entry_type,
        "title": e.title,
        "description": e.description,
        "aliases": e.aliases,
        "tags": e.tags,
        "status": e.status,
        "tier": e.tier.as_str(),
        "stale": stale_val,
        "stale_after": e.stale_after,
        "revision": rev,
        "superseded_by": e.superseded_by,
        "generated_by": e.generated_by,
        "generated_at": e.generated_at,
    })
}

pub fn search_entries_ranked(
    entries: &[WikiEntry],
    query: &str,
    entry_type: Option<&str>,
    tags: &[String],
    status: Option<&str>,
    stale_only: bool,
    limit: usize,
) -> Vec<(WikiEntry, usize, String)> {
    let words: Vec<String> = normalize_key(query)
        .split_whitespace()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let wanted_tags: Vec<String> = tags.iter().map(|t| t.to_ascii_lowercase()).collect();

    let count_word = |hay: &[String], w: &str| hay.iter().filter(|x| x.as_str() == w).count();
    let has_sub = |hay: &[String], w: &str| w.len() >= 3 && hay.iter().any(|x| x.contains(w));
    let tokenize = |s: &str| -> Vec<String> {
        normalize_key(s)
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    };

    let mut ranked: Vec<(usize, bool, usize, WikiEntry, String)> = Vec::new();
    for e in entries {
        if let Some(t) = entry_type
            && !e.entry_type.eq_ignore_ascii_case(t)
        {
            continue;
        }
        if let Some(st) = status
            && !e.status.eq_ignore_ascii_case(st)
        {
            continue;
        }
        if stale_only && e.staleness == Staleness::Fresh {
            continue;
        }
        if !wanted_tags.is_empty() {
            let et: BTreeSet<String> = e.tags.iter().map(|t| t.to_ascii_lowercase()).collect();
            if wanted_tags.iter().any(|w| !et.contains(w)) {
                continue;
            }
        }
        let title_w = tokenize(&e.title);
        let alias_w: Vec<String> = e.aliases.iter().flat_map(|a| tokenize(a)).collect();
        let desc_w = tokenize(&e.description);
        let tag_w: Vec<String> = e.tags.iter().flat_map(|t| tokenize(t)).collect();
        let body_w = tokenize(&e.body);

        let mut matched = 0usize;
        let mut score = 0usize;
        for w in &words {
            let ts = if count_word(&title_w, w) > 0 {
                8
            } else if has_sub(&title_w, w) {
                3
            } else {
                0
            };
            let als = if count_word(&alias_w, w) > 0 {
                6
            } else if has_sub(&alias_w, w) {
                2
            } else {
                0
            };
            let ds = if count_word(&desc_w, w) > 0 {
                4
            } else if has_sub(&desc_w, w) {
                1
            } else {
                0
            };
            let tgs = if count_word(&tag_w, w) > 0 {
                3
            } else if has_sub(&tag_w, w) {
                1
            } else {
                0
            };
            let bx = count_word(&body_w, w).min(5);
            let bs = if bx > 0 {
                bx
            } else if has_sub(&body_w, w) {
                1
            } else {
                0
            };
            let sum = ts + als + ds + tgs + bs;
            if sum > 0 {
                matched += 1;
            }
            score += sum;
        }
        if !words.is_empty() && matched == 0 {
            continue;
        }
        let snippet_line = e
            .body
            .lines()
            .find(|line| {
                let lw = tokenize(line);
                words.iter().any(|w| count_word(&lw, w) > 0)
            })
            .or_else(|| {
                e.body.lines().find(|line| {
                    let lw = tokenize(line);
                    words.iter().any(|w| has_sub(&lw, w))
                })
            })
            .unwrap_or(&e.description);
        let snippet: String = snippet_line.trim().chars().take(200).collect();
        ranked.push((matched, e.status == "deprecated", score, e.clone(), snippet));
    }

    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.cmp(&b.1))
            .then(b.2.cmp(&a.2))
            .then(a.3.title.cmp(&b.3.title))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, score, e, snip)| (e, score, snip))
        .collect()
}

pub fn run_wiki_compat() -> Result<i32> {
    let cli = WikiCli::parse();
    let cfg = AppConfig::load(None, None)?;
    let now_ms = Timestamp::now().as_millisecond();

    match cli.cmd {
        WikiCompatCmd::Root => {
            println!("{}", cfg.wiki_root.display());
            Ok(0)
        }
        WikiCompatCmd::Hook { target } => {
            let out = hooks::run_hook_stdio(&target, None)?;
            println!("{out}");
            Ok(0)
        }
        WikiCompatCmd::Init => {
            init_wiki(&cfg.wiki_root, &cfg.human, true)?;
            println!("Created the wiki in {}", cfg.wiki_root.display());
            Ok(0)
        }
        WikiCompatCmd::Lookup { words } => {
            let term = words.join(" ");
            if term.trim().is_empty() {
                return Err(validation("lookup needs a name"));
            }
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let entries = load_entries(&cfg, &areas, now_ms)?;
            let res = lookup_ranked(&entries, &term, 5);
            if cli.json {
                let payload = json!({
                    "term": term,
                    "exact": res.exact.iter().map(|e| describe_entry_json(&cfg, e)).collect::<Vec<_>>(),
                    "candidates": res.candidates.iter().map(|e| describe_entry_json(&cfg, e)).collect::<Vec<_>>(),
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else if !res.exact.is_empty() {
                for e in &res.exact {
                    println!("{}", format_entry_summary(e));
                }
            } else {
                println!("Nothing is named \"{term}\".");
                if !res.candidates.is_empty() {
                    println!("Near names:");
                    for e in &res.candidates {
                        println!("{}", format_entry_summary(e));
                    }
                }
            }
            Ok(0)
        }
        WikiCompatCmd::Search {
            words,
            entry_type,
            tags,
            status,
            stale,
            limit,
        } => {
            let query = words.join(" ");
            if query.trim().is_empty()
                && entry_type.is_none()
                && tags.is_empty()
                && status.is_none()
                && !stale
            {
                return Err(validation(
                    "search needs words or a filter (--type, --tag, --status, --stale)",
                ));
            }
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let entries = load_entries(&cfg, &areas, now_ms)?;
            let hits = search_entries_ranked(
                &entries,
                &query,
                entry_type.as_deref(),
                &tags,
                status.as_deref(),
                stale,
                limit,
            );
            if cli.json {
                let arr: Vec<Value> = hits
                    .iter()
                    .map(|(e, score, snip)| {
                        let mut v = describe_entry_json(&cfg, e);
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert("score".into(), json!(score));
                            obj.insert("snippet".into(), json!(snip));
                        }
                        v
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&arr)?);
            } else if hits.is_empty() {
                println!("No concept matches.");
            } else {
                for (e, _, snip) in hits {
                    println!("{}", format_entry_summary(&e));
                    if !snip.is_empty() {
                        println!("  > {snip}");
                    }
                }
            }
            Ok(0)
        }
        WikiCompatCmd::List {
            entry_type,
            tags,
            status,
            stale,
            limit,
        } => {
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let entries = load_entries(&cfg, &areas, now_ms)?;
            let wanted_tags: Vec<String> = tags.iter().map(|t| t.to_ascii_lowercase()).collect();
            let mut filtered: Vec<WikiEntry> = entries
                .into_iter()
                .filter(|e| {
                    entry_type
                        .as_deref()
                        .is_none_or(|t| e.entry_type.eq_ignore_ascii_case(t))
                })
                .filter(|e| {
                    status
                        .as_deref()
                        .is_none_or(|s| e.status.eq_ignore_ascii_case(s))
                })
                .filter(|e| !stale || e.staleness != Staleness::Fresh)
                .filter(|e| {
                    wanted_tags.is_empty()
                        || wanted_tags
                            .iter()
                            .all(|w| e.tags.iter().any(|t| t.eq_ignore_ascii_case(w)))
                })
                .collect();
            if let Some(lim) = limit {
                filtered.truncate(lim);
            }
            if cli.json {
                let arr: Vec<Value> = filtered
                    .iter()
                    .map(|e| describe_entry_json(&cfg, e))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&arr)?);
            } else if filtered.is_empty() {
                println!("The wiki has no matching concepts.");
            } else {
                for e in &filtered {
                    println!("{}", format_entry_summary(e));
                }
            }
            Ok(0)
        }
        WikiCompatCmd::Show { words } => {
            let needle = words.join(" ");
            if needle.trim().is_empty() {
                return Err(validation("show needs an entry id"));
            }
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let entries = load_entries(&cfg, &areas, now_ms)?;
            let entry = find_entry(&entries, &needle)
                .ok_or_else(|| TesseraError::NotFound(format!("concept \"{needle}\"")))?;
            let abs = cfg.area_root(&entry.area)?.join(&entry.rel_path);
            let raw = fs::read_to_string(&abs)?;
            if cli.json {
                let links: Vec<Value> = entry
                    .links
                    .iter()
                    .filter_map(|id| find_entry(&entries, id))
                    .map(|t| json!({ "id": t.id, "title": t.title }))
                    .collect();
                let backlinks: Vec<Value> = entries
                    .iter()
                    .filter(|other| other.links.iter().any(|l| l == &entry.id))
                    .map(|o| json!({ "id": o.id, "title": o.title }))
                    .collect();
                let mut v = describe_entry_json(&cfg, entry);
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("body".into(), json!(entry.body));
                    obj.insert("links".into(), json!(links));
                    obj.insert("backlinks".into(), json!(backlinks));
                }
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!("{}\n\n{}", format_entry_summary(entry), raw.trim_end());
            }
            Ok(0)
        }
        WikiCompatCmd::Recall { words } => {
            let prompt = if words.is_empty() {
                let mut buf = String::new();
                io::stdin().read_to_string(&mut buf)?;
                buf
            } else {
                words.join(" ")
            };
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let now_text: String = read_now(&cfg, &areas, now_ms)?
                .into_iter()
                .map(|p| p.text)
                .collect::<Vec<_>>()
                .join("\n");
            let entries = load_entries(&cfg, &areas, now_ms)?;
            let hits = recall_entries(&cfg, &entries, &prompt, &now_text, 8);
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else if !hits.is_empty() {
                println!("{}", format_recall(&hits));
            }
            Ok(0)
        }
        WikiCompatCmd::Recent { limit } => {
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let items = read_recent(&cfg, &areas, limit)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else if items.is_empty() {
                println!("No log entries yet.");
            } else {
                for it in items {
                    if it.area == "default" {
                        println!("{}  {}", it.date, it.entry);
                    } else {
                        println!("{}  [{}] {}", it.date, it.area, it.entry);
                    }
                }
            }
            Ok(0)
        }
        WikiCompatCmd::Now {
            words,
            set,
            body,
            body_file,
            stale_after,
            preview,
            if_match,
        } => {
            if set {
                let content = read_body_input(body, body_file, &words)?;
                let area = cli.areas.first().map(String::as_str).unwrap_or("default");
                let page = write_now(
                    &cfg,
                    area,
                    &content,
                    stale_after.as_deref(),
                    preview,
                    if_match.as_deref(),
                    true,
                )?;
                if cli.json || preview {
                    println!("{}", serde_json::to_string_pretty(&page)?);
                } else {
                    println!(
                        "Updated {} ({}/{} bytes, refresh {}).",
                        page.ref_path,
                        page.bytes,
                        page.limit,
                        page.stale_after.as_deref().unwrap_or("never")
                    );
                }
            } else {
                let areas = resolve_open_areas(&cfg, &cli.areas)?;
                let pages = read_now(&cfg, &areas, now_ms)?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&pages)?);
                } else if pages.is_empty() {
                    println!("No now.md in selected areas.");
                } else {
                    for (i, p) in pages.iter().enumerate() {
                        if i > 0 {
                            println!("\n---\n");
                        }
                        println!(
                            "{} ({}/{} bytes{})\n\n{}",
                            p.ref_path,
                            p.bytes,
                            p.limit,
                            p.stale_after
                                .as_deref()
                                .map(|s| format!(", refresh {s}"))
                                .unwrap_or_default(),
                            p.text
                        );
                    }
                }
            }
            Ok(0)
        }
        WikiCompatCmd::Status => {
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let entries = load_entries(&cfg, &areas, now_ms)?;
            let drafts = entries.iter().filter(|e| e.status == "draft").count();
            let stale = entries
                .iter()
                .filter(|e| e.staleness != Staleness::Fresh)
                .count();
            let now_pages = read_now(&cfg, &areas, now_ms)?;
            let states = area_status(&cfg);
            if cli.json {
                let payload = json!({
                    "root": cfg.wiki_root,
                    "defaultOnly": cfg.default_only,
                    "entries": entries.len(),
                    "drafts": drafts,
                    "stale": stale,
                    "now": now_pages,
                    "areas": states,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!(
                    "{}: {} entries, {} drafts, {} stale",
                    cfg.wiki_root.display(),
                    entries.len(),
                    drafts,
                    stale
                );
                for p in now_pages {
                    println!(
                        "{}: {}/{} bytes, refresh {}",
                        p.ref_path,
                        p.bytes,
                        p.limit,
                        p.stale_after.as_deref().unwrap_or("never")
                    );
                }
                for st in states {
                    let label = if !st.exists {
                        "not created"
                    } else if st.mounted {
                        "unlocked"
                    } else {
                        "locked"
                    };
                    println!("{}: {label}", st.name);
                }
            }
            Ok(0)
        }
        WikiCompatCmd::Context => {
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let entries = load_entries(&cfg, &areas, now_ms)?;
            let payload = json!({
                "root": cfg.wiki_root,
                "defaultOnly": cfg.default_only,
                "localProviders": cfg.local_providers,
                "now": read_now(&cfg, &areas, now_ms)?,
                "concepts": entries.iter().map(|e| describe_entry_json(&cfg, e)).collect::<Vec<_>>(),
                "areas": area_status(&cfg),
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
            Ok(0)
        }
        WikiCompatCmd::Capture {
            by,
            id,
            entry_type,
            title,
            description,
            aliases,
            tags,
            sources,
            replace_lists,
            body,
            body_file,
            resource,
            stale_after,
            slug,
            preview,
            if_match,
        } => {
            let actor = cfg.infer_actor(by.as_deref());
            let body_text = if body.is_some() || body_file.is_some() {
                Some(read_body_input(body, body_file, &[])?)
            } else {
                None
            };
            let rec = wiki_ops::capture(
                &cfg,
                CaptureRequest {
                    by: actor,
                    id,
                    entry_type,
                    title,
                    description,
                    body: body_text,
                    aliases: (!aliases.is_empty()).then_some(aliases),
                    tags: (!tags.is_empty()).then_some(tags),
                    sources: (!sources.is_empty()).then_some(sources),
                    replace_lists,
                    resource,
                    stale_after,
                    slug,
                    area: cli.areas.first().cloned(),
                    preview,
                    if_match,
                    ..Default::default()
                },
                true,
            )?;
            if cli.json || preview {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                let verb = if rec.created { "Created" } else { "Updated" };
                println!("{verb} {} as a draft: {}", rec.id, rec.path.display());
                for w in &rec.warnings {
                    println!("Warning: {w}");
                }
            }
            Ok(0)
        }
        WikiCompatCmd::Deprecate {
            words,
            by,
            superseded_by,
            preview,
            if_match,
        } => {
            let id = words.join(" ");
            if id.trim().is_empty() {
                return Err(validation("deprecate needs an entry id"));
            }
            let human_confirmed = std::env::var("MEMORY_WIKI_HUMAN_CONFIRMED").as_deref()
                == Ok("1")
                && !is_agent_env();
            let actor = by
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if human_confirmed {
                        cfg.human.clone()
                    } else {
                        cfg.infer_actor(None)
                    }
                });
            let rec = wiki_ops::deprecate(
                &cfg,
                DeprecateRequest {
                    id,
                    by: actor,
                    superseded_by,
                    area: cli.areas.first().cloned(),
                    preview,
                    if_match,
                },
                true,
            )?;
            if cli.json || preview {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                let note = rec
                    .superseded_by
                    .as_deref()
                    .map(|s| format!(" (superseded by {s})"))
                    .unwrap_or_default();
                println!("Deprecated {}{note}", rec.id);
            }
            Ok(0)
        }
        WikiCompatCmd::Verify { words, yes } => {
            if is_agent_env() {
                return Err(TesseraError::Policy(
                    "verify records a person's review and cannot run inside an agent session"
                        .into(),
                ));
            }
            let id = words.join(" ");
            if id.trim().is_empty() {
                return Err(validation("verify needs an entry id"));
            }
            let area = cli.areas.first().map(String::as_str).unwrap_or("default");
            let confirmed =
                yes || std::env::var("MEMORY_WIKI_HUMAN_CONFIRMED").as_deref() == Ok("1");
            if !confirmed {
                if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                    return Err(TesseraError::Policy(
                        "verify records a person's review, so it needs a terminal".into(),
                    ));
                }
                print!("Record {} as having confirmed {id}? [y/N] ", cfg.human);
                io::stdout().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    println!("Not verified.");
                    return Ok(1);
                }
            }
            let rec = verify(&cfg, area, &id, &cfg.human, true)?;
            println!("Verified {}: {}, {}", rec.id, rec.status, rec.tier.as_str());
            Ok(0)
        }
        WikiCompatCmd::Review => {
            if is_agent_env() {
                return Err(TesseraError::Policy(
                    "review records a person's review and cannot run inside an agent session"
                        .into(),
                ));
            }
            println!("Use `tessera triage` to review pending drafts interactively in Tern.");
            Ok(0)
        }
        WikiCompatCmd::Index => {
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let written = reindex_indexes(&cfg, &areas, true)?;
            if written.is_empty() {
                println!("Every index.md is current.");
            } else {
                for p in written {
                    println!("{}", p.display());
                }
            }
            Ok(0)
        }
        WikiCompatCmd::Lint { strict } => {
            let areas = resolve_open_areas(&cfg, &cli.areas)?;
            let findings = lint(&cfg, &areas, now_ms)?;
            let errors = findings
                .iter()
                .filter(|f| f.level == LintLevel::Error)
                .count();
            let warnings = findings
                .iter()
                .filter(|f| f.level == LintLevel::Warning)
                .count();
            let notes = findings
                .iter()
                .filter(|f| f.level == LintLevel::Info)
                .count();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&findings)?);
            } else {
                for f in &findings {
                    println!("{:<7} {}: {}", f.level.as_str(), f.rel, f.message);
                }
                println!("{errors} errors, {warnings} warnings, {notes} notes");
            }
            Ok(if errors > 0 || (strict && warnings > 0) {
                1
            } else {
                0
            })
        }
        WikiCompatCmd::Sync {
            args,
            remote,
            pull,
            push,
            interval,
        } => {
            let sub = args.first().map(String::as_str).unwrap_or("run");
            match sub {
                "status" => {
                    let st = git_sync_status(&cfg, &remote, None)?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    } else {
                        println!(
                            "Remote:   {} ({})",
                            st.remote,
                            st.remote_url.as_deref().unwrap_or("not configured")
                        );
                        println!(
                            "Branch:   {} (ahead {}, behind {}{})",
                            st.branch.as_deref().unwrap_or("detached"),
                            st.ahead,
                            st.behind,
                            if st.dirty { ", dirty" } else { "" }
                        );
                        println!(
                            "Schedule: {} ({})",
                            if st.schedule.loaded {
                                "loaded"
                            } else if st.schedule.installed {
                                "installed"
                            } else {
                                "not installed"
                            },
                            st.schedule.label
                        );
                        for line in format_sync_state_lines(&st.state) {
                            println!("{line}");
                        }
                    }
                    Ok(0)
                }
                "schedule" => {
                    let act = args.get(1).map(String::as_str).unwrap_or("status");
                    match act {
                        "status" => {
                            let st = crate::git_sync::sync_schedule_status();
                            if cli.json {
                                println!("{}", serde_json::to_string_pretty(&st)?);
                            } else {
                                println!(
                                    "{}: installed={}, loaded={}",
                                    st.label, st.installed, st.loaded
                                );
                            }
                        }
                        "install" => {
                            let st = install_sync_schedule(
                                &cfg,
                                &remote,
                                interval.unwrap_or(DEFAULT_SYNC_INTERVAL),
                            )?;
                            if cli.json {
                                println!("{}", serde_json::to_string_pretty(&st)?);
                            } else {
                                println!("Installed {} at {}", st.label, st.path.display());
                            }
                        }
                        "uninstall" => {
                            let removed = uninstall_sync_schedule()?;
                            println!(
                                "{}",
                                if removed {
                                    "Uninstalled sync schedule."
                                } else {
                                    "Sync schedule was not installed."
                                }
                            );
                        }
                        other => {
                            return Err(validation(format!(
                                "unknown sync schedule action \"{other}\""
                            )));
                        }
                    }
                    Ok(0)
                }
                "run" => {
                    let outcome = sync_default(&cfg, &remote, pull, push, None)?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&outcome)?);
                    } else if outcome.status == "skipped" {
                        println!(
                            "sync skipped: {}",
                            outcome.reason.as_deref().unwrap_or("unknown")
                        );
                    } else {
                        println!(
                            "Synced {} ({}, pulled={}, pushed={})",
                            outcome.branch,
                            outcome.merge_mode.as_deref().unwrap_or("up-to-date"),
                            outcome.pulled,
                            outcome.pushed
                        );
                    }
                    Ok(0)
                }
                other => Err(validation(format!("unknown sync subcommand \"{other}\""))),
            }
        }
        WikiCompatCmd::Area {
            args,
            all,
            force,
            sync: do_sync,
            remote,
            from,
            pull,
            push,
            allow_dirty,
        } => {
            let sub = args.first().map(String::as_str).unwrap_or("status");
            let target = args.get(1).map(String::as_str);
            match sub {
                "status" => {
                    let states = area_status(&cfg);
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&states)?);
                    } else if states.is_empty() {
                        println!("No private areas configured.");
                    } else {
                        for st in states {
                            let s = if !st.exists {
                                "not created"
                            } else if st.mounted {
                                "unlocked"
                            } else {
                                "locked"
                            };
                            println!("{} [{}]: {s}", st.name, st.backend);
                        }
                    }
                }
                "create" => {
                    let name = target.ok_or_else(|| validation("area create needs <name>"))?;
                    create_area(&cfg, name)?;
                    println!("Created private area {name} (left locked).");
                }
                "unlock" => {
                    let name = target.ok_or_else(|| validation("area unlock needs <name>"))?;
                    let changed = unlock_area(&cfg, name)?;
                    println!(
                        "{}",
                        if changed {
                            format!("Unlocked {name}.")
                        } else {
                            format!("{name} is already unlocked.")
                        }
                    );
                }
                "lock" => {
                    let names: Vec<String> = if all {
                        cfg.private_areas.iter().cloned().collect()
                    } else if let Some(n) = target {
                        vec![n.to_owned()]
                    } else {
                        return Err(validation("area lock needs <name> or --all"));
                    };
                    for name in names {
                        if do_sync && is_mounted(&cfg.wiki_root, &name) {
                            let _ = sync_area(
                                &cfg,
                                &name,
                                remote.as_deref(),
                                force,
                                pull,
                                push,
                                allow_dirty,
                            )?;
                        }
                        if lock_area(&cfg, &name, force)? {
                            println!("Locked {name}.");
                        }
                    }
                }
                "sync" => {
                    let name = target.ok_or_else(|| validation("area sync needs <name>"))?;
                    let rec = sync_area(
                        &cfg,
                        name,
                        remote.as_deref(),
                        force,
                        pull,
                        push,
                        allow_dirty,
                    )?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&rec)?);
                    } else {
                        println!(
                            "Synced area {} (pulled={}, pushed={})",
                            rec.area,
                            rec.pulled.len(),
                            rec.pushed
                        );
                    }
                }
                "restore" => {
                    let name = target.ok_or_else(|| validation("area restore needs <name>"))?;
                    let rec = restore_area(&cfg, name, from.as_deref(), remote.as_deref())?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&rec)?);
                    } else {
                        println!("Restored {} from {} ({})", rec.area, rec.source, rec.branch);
                    }
                }
                other => return Err(validation(format!("unknown area action \"{other}\""))),
            }
            Ok(0)
        }
        WikiCompatCmd::Dream {
            args,
            now,
            dry_run,
            force,
            days,
            role,
            remote,
            host,
            model,
            thinking,
            pull,
            interval,
        } => {
            if cli.areas.iter().any(|a| a != "default") {
                return Err(validation(
                    "dream operates on the default space only (never private areas)",
                ));
            }
            let sub = args.first().map(String::as_str).unwrap_or("run");
            let role_override = match role.as_deref() {
                Some(r) => Some(DreamRole::parse(r).ok_or_else(|| {
                    validation("--role must be \"standalone\", \"primary\", or \"leaf\"")
                })?),
                None => None,
            };
            match sub {
                "status" => {
                    let st = dream::dream_status(&cfg, pull, remote.as_deref(), None);
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    } else {
                        println!(
                            "Role:     {} (remote: {}, host: {})",
                            st.role.as_str(),
                            st.remote,
                            st.host
                        );
                        println!("Model:    {}", st.model);
                        println!(
                            "Schedule: {} ({})",
                            if st.schedule.loaded {
                                "loaded"
                            } else if st.schedule.installed {
                                "installed"
                            } else {
                                "not installed"
                            },
                            st.schedule.label
                        );
                        println!("Last run: {}", st.last_run_at.as_deref().unwrap_or("never"));
                        if let Some(d) = st
                            .primary_run
                            .as_ref()
                            .map(|p| p.digest.as_str())
                            .or(st.last_digest.as_deref())
                        {
                            println!("\n{}", d.trim_end());
                        }
                    }
                }
                "undo" => {
                    let rec = dream::undo_dream(&cfg, None)?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&rec)?);
                    } else {
                        println!("Reverted {} ({} commits).", rec.run_id, rec.reverted.len());
                    }
                }
                "schedule" => {
                    let act = args.get(1).map(String::as_str).unwrap_or("status");
                    let eff_role = role_override.unwrap_or(cfg.dream.role);
                    match act {
                        "status" => {
                            let st = dream_schedule_status();
                            if cli.json {
                                println!("{}", serde_json::to_string_pretty(&st)?);
                            } else {
                                println!(
                                    "{}: installed={}, loaded={}",
                                    st.label, st.installed, st.loaded
                                );
                            }
                        }
                        "install" => {
                            let st = install_dream_schedule(
                                &cfg,
                                eff_role,
                                interval.unwrap_or(DEFAULT_LEAF_INTERVAL),
                            )?;
                            if cli.json {
                                println!("{}", serde_json::to_string_pretty(&st)?);
                            } else {
                                println!("Installed {} at {}", st.label, st.path.display());
                            }
                        }
                        "uninstall" => {
                            let removed = uninstall_dream_schedule()?;
                            println!(
                                "{}",
                                if removed {
                                    "Uninstalled dream schedule."
                                } else {
                                    "Dream schedule was not installed."
                                }
                            );
                        }
                        other => {
                            return Err(validation(format!(
                                "unknown dream schedule action \"{other}\""
                            )));
                        }
                    }
                }
                "run" => {
                    let thinking_opt = thinking.map(|t| if t == "none" { None } else { Some(t) });
                    let res = dream::run_dream(
                        &cfg,
                        DreamRunOptions {
                            role: role_override,
                            remote,
                            host,
                            bypass_guards: now,
                            force,
                            dry_run,
                            days,
                            model,
                            thinking: thinking_opt,
                            ..Default::default()
                        },
                    )?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        print!("{}", res.digest);
                    }
                }
                other => return Err(validation(format!("unknown dream action \"{other}\""))),
            }
            Ok(0)
        }
    }
}

pub fn read_body_input(
    body: Option<String>,
    body_file: Option<String>,
    positional_words: &[String],
) -> Result<String> {
    if let Some(b) = body {
        return Ok(b);
    }
    if let Some(bf) = body_file {
        if bf == "-" {
            let mut buf = String::new();
            io::stdin().read_to_string(&mut buf)?;
            return Ok(buf);
        }
        return Ok(fs::read_to_string(PathBuf::from(bf))?);
    }
    if !positional_words.is_empty() {
        return Ok(positional_words.join(" "));
    }
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    Ok(buf)
}
