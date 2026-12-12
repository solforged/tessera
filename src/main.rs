use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use jiff::Timestamp;

use tessera::calendar;
use tessera::config::AppConfig;
use tessera::error::Result;
use tessera::index::IndexDb;

#[derive(Debug, Parser)]
#[command(
    name = "tessera",
    version,
    about = "Tern-native personal knowledge, tasks, clocking, and FSRS-6 study engine over OKF Markdown"
)]
struct Cli {
    /// Override wiki root directory (defaults to $MEMORY_WIKI_HOME or ~/.local/share/memory-wiki)
    #[arg(long, global = true)]
    root: Option<PathBuf>,

    /// Override cache directory (defaults to $XDG_CACHE_HOME/tessera)
    #[arg(long, global = true)]
    cache_dir: Option<PathBuf>,

    /// Target area (default space unless unlocked private area is explicitly named)
    #[arg(long, global = true, default_value = "default")]
    area: String,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Rebuild the local SQLite cache from disk
    Reindex {
        #[arg(long)]
        json: bool,
    },
    /// Show counts for wiki, agenda, clocking, cards, and triage
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Show today's (or a given date's) agenda
    Agenda {
        /// Civil date (YYYY-MM-DD) or natural date (defaults to today)
        date: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Inspect OKF wiki entries and joined tasks/cards/backlinks
    Wiki {
        #[command(subcommand)]
        cmd: WikiCmd,
    },
    /// Inspect FSRS card units and review stats
    Card {
        #[command(subcommand)]
        cmd: CardCmd,
    },
}

#[derive(Debug, Subcommand)]
enum WikiCmd {
    Lookup {
        name: String,
        #[arg(long)]
        json: bool,
    },
    Search {
        words: Vec<String>,
        #[arg(long = "type")]
        entry_type: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum CardCmd {
    Ls {
        #[arg(long)]
        deck: Option<String>,
        #[arg(long)]
        due: bool,
        #[arg(long)]
        new: bool,
        #[arg(long)]
        proposed: bool,
        #[arg(long)]
        json: bool,
    },
    Stats {
        #[arg(long)]
        deck: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let cfg = AppConfig::load(cli.root.as_deref(), cli.cache_dir.as_deref())?;
    let now_ms = Timestamp::now().as_millisecond();
    let today = calendar::local_today();
    let db_path = cfg.index_db_path(&cli.area);
    let mut db = IndexDb::open(&db_path)?;

    match cli.command {
        Commands::Reindex { json } => {
            let stats = db.rebuild_from_disk(&cfg, &cli.area, now_ms)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else {
                println!(
                    "Indexed {} entries ({} sources), {} tasks, {} cards ({} units), {} events.",
                    stats.entries,
                    stats.sources,
                    stats.tasks,
                    stats.cards,
                    stats.card_units,
                    stats.events
                );
                for warn in &stats.warnings {
                    eprintln!("warning: {warn}");
                }
            }
        }
        Commands::Status { json } => {
            db.rebuild_from_disk(&cfg, &cli.area, now_ms)?;
            let counts = db.summary_counts(&today, now_ms)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&counts)?);
            } else {
                println!(
                    "Wiki: {} entries ({} sources, {} drafts, {} stale)",
                    counts.entries, counts.sources, counts.wiki_drafts, counts.stale_entries
                );
                println!(
                    "Tasks: {} open ({} overdue, {} today, {} proposed)",
                    counts.tasks_open,
                    counts.tasks_overdue,
                    counts.tasks_today,
                    counts.tasks_proposed
                );
                println!(
                    "Cards: {} active units ({} due review, {} new, {} proposed)",
                    counts.cards_units_active,
                    counts.cards_due_review,
                    counts.cards_due_new,
                    counts.cards_proposed
                );
                println!("Triage queue: {}", counts.triage_total);
                if let Some(work) = &counts.active_work {
                    println!(
                        "Clock: running on {}",
                        work.task_title.as_deref().unwrap_or(&work.task_id)
                    );
                }
            }
        }
        Commands::Agenda { date, json } => {
            db.rebuild_from_disk(&cfg, &cli.area, now_ms)?;
            let target = match date {
                Some(raw) => tessera::date_parse::parse_task_date(&raw, &today)?
                    .date
                    .unwrap_or(today),
                None => today,
            };
            let agenda = db.agenda(&target)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&agenda)?);
            } else {
                println!("Agenda · {}", agenda.date);
                print_task_group("Overdue", &agenda.overdue);
                print_task_group("Today", &agenda.today);
                print_task_group("Upcoming (7d)", &agenda.upcoming);
                print_task_group("Unplanned", &agenda.unplanned);
                print_task_group("Done", &agenda.done_today);
            }
        }
        Commands::Wiki { cmd } => {
            db.rebuild_from_disk(&cfg, &cli.area, now_ms)?;
            match cmd {
                WikiCmd::Lookup { name, json } => {
                    let hits = db.lookup_entry(&name)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&hits)?);
                    } else if hits.is_empty() {
                        println!("No entry named \"{name}\".");
                    } else {
                        for h in hits {
                            println!(
                                "{} ({}, {}, {}) {}",
                                h.title,
                                h.entry_type,
                                h.tier.as_str(),
                                h.status,
                                h.id
                            );
                            if !h.description.is_empty() {
                                println!("  {}", h.description);
                            }
                        }
                    }
                }
                WikiCmd::Search {
                    words,
                    entry_type,
                    limit,
                    json,
                } => {
                    let q = words.join(" ");
                    let hits = db.search_entries(&q, entry_type.as_deref(), limit)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&hits)?);
                    } else if hits.is_empty() {
                        println!("No matches.");
                    } else {
                        for h in hits {
                            println!("{} ({}, {}) {}", h.title, h.entry_type, h.status, h.id);
                            if !h.description.is_empty() {
                                println!("  {}", h.description);
                            }
                        }
                    }
                }
                WikiCmd::Show { id, json } => {
                    let detail = db.show_entry(&id)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&detail)?);
                    } else if let Some(d) = detail {
                        println!(
                            "{} ({}, {}, {}) [{}]",
                            d.entry.title,
                            d.entry.entry_type,
                            d.entry.tier.as_str(),
                            d.entry.status,
                            d.entry.id
                        );
                        if !d.entry.description.is_empty() {
                            println!("{}\n", d.entry.description);
                        }
                        if !d.open_tasks.is_empty() {
                            println!("Open tasks ({}):", d.open_tasks.len());
                            for t in &d.open_tasks {
                                println!("  - [{}] {}", t.status.as_str(), t.title);
                            }
                            println!();
                        }
                        if d.linked_cards > 0 {
                            println!("Linked cards: {}\n", d.linked_cards);
                        }
                        if !d.backlinks.is_empty() {
                            println!(
                                "Backlinks: {}",
                                d.backlinks
                                    .iter()
                                    .map(|b| b.id.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            );
                            println!();
                        }
                        println!("{}", d.entry.body.trim());
                    } else {
                        println!("Entry \"{id}\" not found.");
                    }
                }
            }
        }
        Commands::Card { cmd } => {
            db.rebuild_from_disk(&cfg, &cli.area, now_ms)?;
            match cmd {
                CardCmd::Ls {
                    deck,
                    due,
                    new,
                    proposed,
                    json,
                } => {
                    let units = db.list_card_units(now_ms, deck.as_deref(), due, new, proposed)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&units)?);
                    } else if units.is_empty() {
                        println!("No matching cards.");
                    } else {
                        for u in units {
                            let state = if u.is_new {
                                "new".to_owned()
                            } else {
                                format!("{}d", u.interval_days)
                            };
                            println!(
                                "[{} · {} · {}] {} -> {}",
                                u.deck, u.unit_key, state, u.front, u.back
                            );
                        }
                    }
                }
                CardCmd::Stats { deck, json } => {
                    let stats = db.review_stats(&today, now_ms, deck.as_deref())?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&stats)?);
                    } else {
                        println!(
                            "Review stats ({}): {} due, {} new, {} active ({} suspended)",
                            stats.date,
                            stats.due_review,
                            stats.due_new,
                            stats.total_units,
                            stats.suspended_units
                        );
                        if let Some(ret) = stats.retention_30d {
                            println!(
                                "Retention (30d): {:.1}% · Last 7d: {} · Streak: {}d",
                                ret * 100.0,
                                stats.reviews_last_7d,
                                stats.streak_days
                            );
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn print_task_group(label: &str, rows: &[tessera::model::Task]) {
    if rows.is_empty() {
        return;
    }
    println!("\n{label} ({}):", rows.len());
    for t in rows {
        let mut meta = Vec::new();
        if let Some(s) = &t.scheduled {
            meta.push(match &t.scheduled_time {
                Some(tm) => format!("@{s} {tm}"),
                None => format!("@{s}"),
            });
        }
        if let Some(d) = &t.deadline {
            meta.push(format!("due {d}"));
        }
        if let Some(p) = &t.project {
            meta.push(p.clone());
        }
        let suffix = if meta.is_empty() {
            String::new()
        } else {
            format!("  ({})", meta.join(" · "))
        };
        println!("  [{}] {}{suffix}", t.status.as_str(), t.title);
    }
}
