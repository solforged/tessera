use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use jiff::Timestamp;

use tessera::areas::{
    area_status, create_area, is_mounted, lock_area, restore_area, sync_area, unlock_area,
};
use tessera::config::{self, AppConfig, DreamRole, is_agent_env};
use tessera::daemon::{self, DaemonClient, DaemonRequest};
use tessera::dream::{
    self, DreamRunOptions,
    schedule::{
        DEFAULT_LEAF_INTERVAL, dream_schedule_status, install_dream_schedule,
        uninstall_dream_schedule,
    },
};
use tessera::error::{Result, TesseraError, validation};
use tessera::fsrs::{self, Grade};
use tessera::git_sync::{
    DEFAULT_SYNC_INTERVAL, SyncOptions, format_sync_state_lines, git_sync_status,
    has_local_changes, install_sync_schedule, schedule_debounced_sync, sync_schedule_status,
    sync_with_options, uninstall_sync_schedule, wait_for_debounce,
};
use tessera::hooks;
use tessera::index::{
    AgendaView, CardUnitDetail, CardUnitRow, EntryDetail, EntrySummary, RebuildStats, ReviewStats,
    SummaryCounts, TaskFilter, TriageItem,
};
use tessera::model::{Card, CardBody, Priority, Task, TaskStatus};
use tessera::okf::scan_okf_area;
use tessera::ops::{
    CardAddRequest, ReviewGradeReceipt, SourceAddRequest, TaskAddRequest, TaskDoneReceipt,
    TaskSetRequest, UndoReceipt,
};
use tessera::ui::hub::{self, HubTab};
use tessera::ui::show;
use tessera::wiki_ops::{
    self, CaptureRequest, DeprecateRequest, LintLevel, file_sha256, format_recall, init_wiki, lint,
    read_now, read_recent, recall_entries, reindex_indexes, verify, write_now,
};

#[derive(Debug, Parser)]
#[command(
    name = "tessera",
    version,
    about = "Tern-native personal knowledge, tasks, clocking, and FSRS-6 study engine over OKF Markdown"
)]
struct Cli {
    /// Override wiki root directory (defaults to $TESSERA_HOME or ~/.local/share/tessera)
    #[arg(long, global = true)]
    root: Option<PathBuf>,

    /// Override cache directory (defaults to $XDG_CACHE_HOME/tessera)
    #[arg(long, global = true)]
    cache_dir: Option<PathBuf>,

    /// Target area (default space unless an unlocked private area is explicitly named)
    #[arg(long, global = true, default_value = "default")]
    area: String,

    /// Override daemon Unix socket path
    #[arg(long, global = true)]
    socket: Option<PathBuf>,

    /// Bypass the daemon and execute directly against SQLite and files
    #[arg(long, global = true)]
    direct: bool,

    /// Skip automatic Git commits on write (useful for dry testing)
    #[arg(long, global = true)]
    no_git: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum StatusArg {
    Todo,
    Doing,
    Waiting,
    Done,
    Canceled,
}

impl From<StatusArg> for TaskStatus {
    fn from(value: StatusArg) -> Self {
        match value {
            StatusArg::Todo => Self::Todo,
            StatusArg::Doing => Self::Doing,
            StatusArg::Waiting => Self::Waiting,
            StatusArg::Done => Self::Done,
            StatusArg::Canceled => Self::Canceled,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PriorityArg {
    High,
    Medium,
    Low,
}

impl From<PriorityArg> for Priority {
    fn from(value: PriorityArg) -> Self {
        match value {
            PriorityArg::High => Self::High,
            PriorityArg::Medium => Self::Medium,
            PriorityArg::Low => Self::Low,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum GradeArg {
    Again,
    Hard,
    Good,
    Easy,
}

impl From<GradeArg> for Grade {
    fn from(value: GradeArg) -> Self {
        match value {
            GradeArg::Again => Self::Again,
            GradeArg::Hard => Self::Hard,
            GradeArg::Good => Self::Good,
            GradeArg::Easy => Self::Easy,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TabArg {
    Agenda,
    Review,
    Wiki,
    Triage,
}

impl From<TabArg> for HubTab {
    fn from(value: TabArg) -> Self {
        match value {
            TabArg::Agenda => Self::Agenda,
            TabArg::Review => Self::Review,
            TabArg::Wiki => Self::Wiki,
            TabArg::Triage => Self::Triage,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Open the interactive Tessera hub (Agenda | Review | Wiki | Triage)
    Open {
        /// Initial tab to show
        #[arg(long, value_enum, default_value_t = TabArg::Agenda)]
        tab: TabArg,
    },
    /// Open a focused beside-pane view of a wiki entry (with plain-text fallback)
    Show {
        /// Entry id (e.g. projects/tessera) or slug
        id: String,
    },
    /// Run or stop the local Unix-socket daemon
    Daemon {
        /// Stop a running daemon gracefully
        #[arg(long)]
        stop: bool,
    },
    /// Stream live daemon state snapshots and change events as NDJSON
    Events {
        #[arg(long, default_value_t = true)]
        jsonl: bool,
    },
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
    /// Create, update, complete, list, and clock tasks
    Task {
        #[command(subcommand)]
        cmd: TaskCmd,
    },
    /// Create, list, suspend, and inspect FSRS cards
    Card {
        #[command(subcommand)]
        cmd: CardCmd,
    },
    /// Study due FSRS cards interactively, or grade/preview/undo/reset from CLI
    Review {
        /// Optional deck to launch directly into an interactive review session
        #[arg(long)]
        deck: Option<String>,
        #[command(subcommand)]
        cmd: Option<ReviewCmd>,
    },
    /// Look up, search, list, and show OKF wiki entries
    Wiki {
        #[command(subcommand)]
        cmd: WikiCmd,
    },
    /// Manage reading and citation sources (OKF type: Source)
    Source {
        #[command(subcommand)]
        cmd: SourceCmd,
    },
    /// Triage wiki drafts, due revisits, and proposed tasks/cards
    Triage {
        #[command(subcommand)]
        cmd: Option<TriageCmd>,
    },
    /// Undo the most recent local Tessera mutation
    Undo {
        #[arg(long)]
        json: bool,
    },
    /// Run a fast-path agent harness lifecycle hook (`agy`, `claude`, or `hermes`)
    Hook {
        /// Target harness (`agy`, `claude`, or `hermes`)
        target: String,
    },
    /// Sync the default-space wiki Git repository with a remote
    Sync {
        #[command(subcommand)]
        cmd: Option<SyncCmd>,
    },
    /// Manage encrypted private areas (`status`, `create`, `unlock`, `lock`, `sync`, `restore`)
    Area {
        #[command(subcommand)]
        cmd: Option<AreaCmd>,
    },
    /// Run, inspect, undo, or schedule 3-pillar overnight dreaming
    Dream {
        #[command(subcommand)]
        cmd: Option<DreamCmd>,
    },
    /// Print the active wiki root directory
    Root,
}

#[derive(Debug, Subcommand)]
enum TaskCmd {
    Ls {
        query: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        status: Option<StatusArg>,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        proposed: bool,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    Add {
        /// Task title (supports trailing `@date` or `@by date` shorthand)
        title: String,
        #[arg(long)]
        scheduled: Option<String>,
        #[arg(long = "due")]
        deadline: Option<String>,
        #[arg(long)]
        warning_days: Option<u32>,
        /// Repeat spec (+1w fixed, ++1w catch-up, .+3d after completion)
        #[arg(long)]
        repeat: Option<String>,
        #[arg(long)]
        priority: Option<PriorityArg>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long = "ref")]
        refs: Vec<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        notes: Option<String>,
        /// Mark as a draft proposal held in Triage until accepted
        #[arg(long)]
        proposed: bool,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Set {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        status: Option<StatusArg>,
        #[arg(long)]
        scheduled: Option<String>,
        #[arg(long = "due")]
        deadline: Option<String>,
        #[arg(long)]
        warning_days: Option<u32>,
        #[arg(long)]
        clear_warning: bool,
        #[arg(long)]
        repeat: Option<String>,
        #[arg(long)]
        priority: Option<PriorityArg>,
        #[arg(long)]
        clear_priority: bool,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        clear_project: bool,
        #[arg(long)]
        notes: Option<String>,
        #[arg(long)]
        stop_clock: bool,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Done {
        id: String,
        #[arg(long)]
        on: Option<String>,
        #[arg(long)]
        stop_clock: bool,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Reopen {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Rm {
        id: String,
        #[arg(long)]
        json: bool,
    },
    MoveOverdue {
        /// Target date (e.g. today, tomorrow, 2026-12-14)
        target_date: String,
        #[arg(long)]
        json: bool,
    },
    Clock {
        #[command(subcommand)]
        cmd: ClockCmd,
    },
}

#[derive(Debug, Subcommand)]
enum ClockCmd {
    Start {
        task_id: String,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Stop {
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Note {
        note: String,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Status {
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
    Add(Box<CardAddArgs>),
    Suspend {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Resume {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Rm {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, clap::Args)]
struct CardAddArgs {
    #[arg(long)]
    front: Option<String>,
    #[arg(long)]
    back: Option<String>,
    #[arg(long)]
    bidirectional: bool,
    #[arg(long)]
    cloze: Option<String>,
    #[arg(long)]
    deck: Option<String>,
    #[arg(long)]
    hint: Option<String>,
    #[arg(long)]
    notes: Option<String>,
    #[arg(long)]
    source: Option<String>,
    #[arg(long)]
    locator: Option<String>,
    #[arg(long = "tag")]
    tags: Vec<String>,
    #[arg(long)]
    proposed: bool,
    #[arg(long)]
    by: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Subcommand)]
enum ReviewCmd {
    /// Fetch the next due (or new) card unit with its 4-grade FSRS interval previews
    Next {
        #[arg(long)]
        deck: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Grade {
        card_id: String,
        unit_key: String,
        grade: GradeArg,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Undo {
        event_id: Option<String>,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Reset {
        card_id: String,
        unit_key: String,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Flush {
        #[arg(long)]
        json: bool,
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
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    List {
        #[arg(long = "type")]
        entry_type: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long)]
        json: bool,
    },
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a new OKF v0.3 wiki at the configured root
    Init,
    /// Create or update an OKF entry as a draft
    Capture(Box<WikiCaptureArgs>),
    /// Retire an OKF entry (`status: deprecated`)
    Deprecate {
        id: String,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        superseded_by: Option<String>,
        #[arg(long)]
        preview: bool,
        #[arg(long)]
        if_match: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Record human verification on an OKF draft (`status: stable`)
    Verify {
        id: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    /// Read or replace `now.md`
    Now {
        words: Vec<String>,
        #[arg(long)]
        set: bool,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        body_file: Option<String>,
        #[arg(long)]
        stale_after: Option<String>,
        #[arg(long)]
        preview: bool,
        #[arg(long)]
        if_match: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show recent `log.md` entries
    Recent {
        #[arg(long, default_value_t = 15)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Lexical prompt recall against titles and aliases
    Recall {
        words: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Check OKF v0.3 conformance, links, and staleness
    Lint {
        #[arg(long)]
        strict: bool,
        #[arg(long)]
        json: bool,
    },
    /// Regenerate OKF `index.md` files
    Index,
}

#[derive(Debug, clap::Args)]
struct WikiCaptureArgs {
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
    #[arg(long)]
    replace_lists: bool,
    #[arg(long)]
    body: Option<String>,
    #[arg(long)]
    body_file: Option<String>,
    #[arg(long)]
    resource: Option<String>,
    #[arg(long)]
    stale_after: Option<String>,
    #[arg(long)]
    slug: Option<String>,
    #[arg(long)]
    preview: bool,
    #[arg(long)]
    if_match: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Subcommand)]
enum SyncCmd {
    Run {
        #[arg(long, default_value = "origin")]
        remote: String,
        #[arg(long)]
        pull: bool,
        #[arg(long)]
        push: bool,
        /// Commit uncommitted default-space edits (after secret checks) before syncing
        #[arg(long)]
        autocommit: bool,
        /// Optional origin label appended to autocommit subjects (e.g. `mobile`)
        #[arg(long)]
        source: Option<String>,
        /// Wait for the configured quiet window and skip if nothing local needs pushing
        #[arg(long)]
        debounced: bool,
        #[arg(long)]
        json: bool,
    },
    Status {
        #[arg(long, default_value = "origin")]
        remote: String,
        #[arg(long)]
        json: bool,
    },
    Schedule {
        action: Option<String>,
        #[arg(long, default_value = "origin")]
        remote: String,
        #[arg(long)]
        interval: Option<u64>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum DreamCmd {
    Run {
        #[arg(long)]
        now: bool,
        #[arg(long)]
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
        json: bool,
    },
    Status {
        #[arg(long)]
        pull: bool,
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Undo {
        #[arg(long)]
        json: bool,
    },
    Schedule {
        action: Option<String>,
        #[arg(long)]
        role: Option<String>,
        #[arg(long)]
        interval: Option<u64>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum AreaCmd {
    Status {
        #[arg(long)]
        json: bool,
    },
    Create {
        name: String,
    },
    Unlock {
        name: String,
    },
    Lock {
        name: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        sync: bool,
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        allow_dirty: bool,
    },
    Sync {
        name: String,
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        pull: bool,
        #[arg(long)]
        push: bool,
        #[arg(long)]
        allow_dirty: bool,
        #[arg(long)]
        json: bool,
    },
    Restore {
        name: String,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum SourceCmd {
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long = "author")]
        authors: Vec<String>,
        #[arg(long, allow_hyphen_values = true)]
        year: Option<String>,
        #[arg(long)]
        citation_key: Option<String>,
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        stale_after: Option<String>,
        #[arg(long)]
        proposed: bool,
        #[arg(long)]
        by: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum TriageCmd {
    Ls {
        #[arg(long)]
        json: bool,
    },
    Accept {
        id: String,
        #[arg(long)]
        scheduled: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Dismiss {
        id: String,
        #[arg(long)]
        json: bool,
    },
    Revisit {
        id: String,
        /// Natural or ISO date (e.g. +30d, 2027-01-15) or `clear`
        date: String,
        #[arg(long)]
        json: bool,
    },
}

struct ExecCtx {
    cfg: AppConfig,
    area: String,
    root_override: Option<PathBuf>,
    cache_override: Option<PathBuf>,
    socket_path: PathBuf,
    direct: bool,
    commit_git: bool,
}

impl ExecCtx {
    async fn call(&self, req: DaemonRequest) -> Result<serde_json::Value> {
        let is_mutation = req.is_mutation();
        if !self.direct && self.area == "default" {
            let client = DaemonClient::new(self.socket_path.clone());
            return client
                .request_or_start(
                    &req,
                    self.root_override.as_deref(),
                    self.cache_override.as_deref(),
                    &self.area,
                )
                .await;
        }
        let val = daemon::execute_direct(&self.cfg, &self.area, req, self.commit_git)?;
        if is_mutation {
            self.nudge_sync();
        }
        Ok(val)
    }

    fn nudge_sync(&self) {
        if self.commit_git && self.area == "default" {
            schedule_debounced_sync(&self.cfg, "origin");
        }
    }

    async fn reindex_if_running(&self) {
        if !self.direct && self.area == "default" && self.socket_path.exists() {
            let client = DaemonClient::new(self.socket_path.clone());
            let _ = client.send_once(&DaemonRequest::Reindex).await;
        }
    }
}

fn main() -> ExitCode {
    // Fast synchronous path for `hook <agy|claude|hermes>` without starting Tokio.
    let raw_args: Vec<String> = std::env::args().collect();
    if raw_args.get(1).map(String::as_str) == Some("hook")
        && !raw_args.iter().any(|a| a == "--help" || a == "-h")
        && let Some(target) = raw_args.get(2)
    {
        return match hooks::run_hook_stdio(target, None) {
            Ok(out) => {
                println!("{out}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::from(2)
            }
        };
    }

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    let cfg = AppConfig::load(cli.root.as_deref(), cli.cache_dir.as_deref())?;
    let socket_path = match cli.socket {
        Some(p) => p,
        None => config::default_socket_path()?,
    };
    let ctx = ExecCtx {
        cfg,
        area: cli.area,
        root_override: cli.root,
        cache_override: cli.cache_dir,
        socket_path,
        direct: cli.direct,
        commit_git: !cli.no_git,
    };

    match cli.command {
        Commands::Open { tab } => {
            let client = DaemonClient::new(ctx.socket_path.clone());
            hub::run_hub(
                &ctx.cfg,
                &client,
                ctx.socket_path.clone(),
                ctx.root_override.as_deref(),
                ctx.cache_override.as_deref(),
                &ctx.area,
                tab.into(),
                None,
            )
            .await?;
        }
        Commands::Show { id } => {
            let client = DaemonClient::new(ctx.socket_path.clone());
            show::run_show(
                &ctx.cfg,
                &client,
                ctx.root_override.as_deref(),
                ctx.cache_override.as_deref(),
                &ctx.area,
                &id,
            )
            .await?;
        }
        Commands::Daemon { stop } => {
            if stop {
                let client = DaemonClient::new(ctx.socket_path.clone());
                let _ = client.send_once(&DaemonRequest::Shutdown).await;
                println!("Daemon stopped.");
            } else {
                daemon::run_daemon(ctx.cfg, ctx.area, ctx.socket_path, ctx.commit_git).await?;
            }
        }
        Commands::Events { .. } => {
            let client = DaemonClient::new(ctx.socket_path.clone());
            client
                .stream_events_to_stdout(
                    ctx.root_override.as_deref(),
                    ctx.cache_override.as_deref(),
                    &ctx.area,
                )
                .await?;
        }
        Commands::Reindex { json } => {
            let val = ctx.call(DaemonRequest::Reindex).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let stats: RebuildStats = serde_json::from_value(val)?;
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
            let val = ctx.call(DaemonRequest::Status).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let counts: SummaryCounts = serde_json::from_value(val)?;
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
            let val = ctx.call(DaemonRequest::Agenda { date }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let agenda: AgendaView = serde_json::from_value(val)?;
                println!("Agenda · {}", agenda.date);
                print_task_group("Overdue", &agenda.overdue);
                print_task_group("Today", &agenda.today);
                print_task_group("Upcoming (7d)", &agenda.upcoming);
                print_task_group("Unplanned", &agenda.unplanned);
                print_task_group("Done", &agenda.done_today);
            }
        }
        Commands::Task { cmd } => handle_task(&ctx, cmd).await?,
        Commands::Card { cmd } => handle_card(&ctx, cmd).await?,
        Commands::Review { deck, cmd } => match cmd {
            Some(sub) => handle_review(&ctx, sub).await?,
            None => {
                let client = DaemonClient::new(ctx.socket_path.clone());
                hub::run_hub(
                    &ctx.cfg,
                    &client,
                    ctx.socket_path.clone(),
                    ctx.root_override.as_deref(),
                    ctx.cache_override.as_deref(),
                    &ctx.area,
                    HubTab::Review,
                    Some(deck),
                )
                .await?;
            }
        },
        Commands::Wiki { cmd } => handle_wiki(&ctx, cmd).await?,
        Commands::Source { cmd } => match cmd {
            SourceCmd::Add {
                title,
                description,
                kind,
                authors,
                year,
                citation_key,
                file,
                url,
                tags,
                stale_after,
                proposed,
                by,
                json,
            } => {
                let val = ctx
                    .call(DaemonRequest::SourceAdd {
                        req: SourceAddRequest {
                            title,
                            description,
                            kind,
                            authors,
                            year,
                            citation_key,
                            file,
                            url,
                            tags,
                            stale_after,
                            proposed,
                            actor: by,
                        },
                    })
                    .await?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&val)?);
                } else {
                    println!("Created source {}", val["id"].as_str().unwrap_or(""));
                }
            }
        },
        Commands::Triage { cmd } => match cmd {
            Some(sub) => handle_triage(&ctx, sub).await?,
            None => {
                let client = DaemonClient::new(ctx.socket_path.clone());
                hub::run_hub(
                    &ctx.cfg,
                    &client,
                    ctx.socket_path.clone(),
                    ctx.root_override.as_deref(),
                    ctx.cache_override.as_deref(),
                    &ctx.area,
                    HubTab::Triage,
                    None,
                )
                .await?;
            }
        },
        Commands::Undo { json } => {
            let val = ctx.call(DaemonRequest::Undo).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let rec: UndoReceipt = serde_json::from_value(val)?;
                println!("Undid: {}", rec.summary);
            }
        }
        Commands::Hook { target } => {
            let out = hooks::run_hook_stdio(&target, ctx.root_override.as_deref())?;
            println!("{out}");
        }
        Commands::Sync { cmd } => handle_sync(&ctx, cmd).await?,
        Commands::Area { cmd } => handle_area(&ctx, cmd)?,
        Commands::Dream { cmd } => handle_dream(&ctx, cmd).await?,
        Commands::Root => {
            println!("{}", ctx.cfg.wiki_root.display());
        }
    }
    Ok(())
}

async fn handle_task(ctx: &ExecCtx, cmd: TaskCmd) -> Result<()> {
    match cmd {
        TaskCmd::Ls {
            query,
            project,
            status,
            tag,
            proposed,
            all,
            json,
        } => {
            let filter = TaskFilter {
                query,
                project,
                status: status.map(Into::into),
                tag,
                proposed_only: proposed,
                include_done: all,
            };
            let val = ctx.call(DaemonRequest::TaskList { filter }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let tasks: Vec<Task> = serde_json::from_value(val)?;
                if tasks.is_empty() {
                    println!("No matching tasks.");
                } else {
                    for t in tasks {
                        print_task_line(&t);
                    }
                }
            }
        }
        TaskCmd::Add {
            title,
            scheduled,
            deadline,
            warning_days,
            repeat,
            priority,
            project,
            refs,
            tags,
            notes,
            proposed,
            by,
            json,
        } => {
            let val = ctx
                .call(DaemonRequest::TaskAdd {
                    req: TaskAddRequest {
                        title,
                        scheduled,
                        deadline,
                        warning_days,
                        repeat,
                        priority: priority.map(Into::into),
                        project,
                        refs,
                        tags,
                        notes,
                        proposed,
                        actor: by,
                    },
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let task: Task = serde_json::from_value(val)?;
                let label = if proposed {
                    "Proposed task"
                } else {
                    "Added task"
                };
                println!("{label} {} · {}", task.id, task.title);
            }
        }
        TaskCmd::Set {
            id,
            title,
            status,
            scheduled,
            deadline,
            warning_days,
            clear_warning,
            repeat,
            priority,
            clear_priority,
            project,
            clear_project,
            notes,
            stop_clock,
            by,
            json,
        } => {
            let req = TaskSetRequest {
                id,
                title,
                status: status.map(Into::into),
                scheduled,
                deadline,
                warning_days: if clear_warning {
                    Some(None)
                } else {
                    warning_days.map(Some)
                },
                repeat,
                priority: if clear_priority {
                    Some(None)
                } else {
                    priority.map(|p| Some(p.into()))
                },
                project: if clear_project {
                    Some(None)
                } else {
                    project.map(Some)
                },
                notes: notes.map(Some),
                stop_clock,
                actor: by,
            };
            let val = ctx.call(DaemonRequest::TaskSet { req }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let task: Task = serde_json::from_value(val)?;
                println!(
                    "Updated {} · [{}] {}",
                    task.id,
                    task.status.as_str(),
                    task.title
                );
            }
        }
        TaskCmd::Done {
            id,
            on,
            stop_clock,
            by,
            json,
        } => {
            let val = ctx
                .call(DaemonRequest::TaskDone {
                    id,
                    on,
                    stop_clock,
                    actor: by,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let rec: TaskDoneReceipt = serde_json::from_value(val)?;
                if rec.repeated {
                    let next = rec
                        .task
                        .scheduled
                        .as_deref()
                        .or(rec.task.deadline.as_deref())
                        .unwrap_or("next");
                    println!("Completed {} (advanced to {next})", rec.task.title);
                } else {
                    println!("Completed {}", rec.task.title);
                }
            }
        }
        TaskCmd::Reopen { id, json } => {
            let val = ctx.call(DaemonRequest::TaskReopen { id }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let task: Task = serde_json::from_value(val)?;
                println!("Reopened {}", task.title);
            }
        }
        TaskCmd::Rm { id, json } => {
            let val = ctx.call(DaemonRequest::TaskRm { id }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let task: Task = serde_json::from_value(val)?;
                println!("Removed task {}", task.title);
            }
        }
        TaskCmd::MoveOverdue { target_date, json } => {
            let val = ctx
                .call(DaemonRequest::TaskMoveOverdue { target_date })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!(
                    "Moved {} overdue task(s).",
                    val["moved"].as_u64().unwrap_or(0)
                );
            }
        }
        TaskCmd::Clock { cmd } => match cmd {
            ClockCmd::Start {
                task_id,
                note,
                by,
                json,
            } => {
                let val = ctx
                    .call(DaemonRequest::ClockStart {
                        task_id,
                        note,
                        actor: by,
                    })
                    .await?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&val)?);
                } else {
                    println!(
                        "Clock started (session {})",
                        val["session_id"].as_str().unwrap_or("")
                    );
                }
            }
            ClockCmd::Stop { note, by, json } => {
                let val = ctx
                    .call(DaemonRequest::ClockStop { note, actor: by })
                    .await?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&val)?);
                } else {
                    println!(
                        "Clock stopped (session {})",
                        val["session_id"].as_str().unwrap_or("")
                    );
                }
            }
            ClockCmd::Note { note, by, json } => {
                let val = ctx
                    .call(DaemonRequest::ClockNote { note, actor: by })
                    .await?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&val)?);
                } else {
                    println!("Updated running work session note.");
                }
            }
            ClockCmd::Status { json } => {
                let val = ctx.call(DaemonRequest::Status).await?;
                let counts: SummaryCounts = serde_json::from_value(val)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&counts.active_work)?);
                } else if let Some(w) = counts.active_work {
                    let elapsed =
                        (Timestamp::now().as_millisecond() - w.started_at_ms).max(0) / 1000;
                    println!(
                        "Running on {} ({:02}:{:02}:{:02})",
                        w.task_title.as_deref().unwrap_or(&w.task_id),
                        elapsed / 3600,
                        (elapsed % 3600) / 60,
                        elapsed % 60
                    );
                    if let Some(n) = w.note {
                        println!("  note: {n}");
                    }
                } else {
                    println!("No work session running.");
                }
            }
        },
    }
    Ok(())
}

async fn handle_card(ctx: &ExecCtx, cmd: CardCmd) -> Result<()> {
    match cmd {
        CardCmd::Ls {
            deck,
            due,
            new,
            proposed,
            json,
        } => {
            let val = ctx
                .call(DaemonRequest::CardList {
                    deck,
                    due,
                    new,
                    proposed,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let units: Vec<CardUnitRow> = serde_json::from_value(val)?;
                if units.is_empty() {
                    println!("No matching cards.");
                } else {
                    for u in units {
                        let state = if u.is_new {
                            "new".to_owned()
                        } else {
                            format!("{}d", u.interval_days)
                        };
                        println!(
                            "{} [{}:{} · {} · {}] {} -> {}",
                            u.card_id,
                            u.deck,
                            u.unit_key,
                            state,
                            u.proposal.as_str(),
                            u.front,
                            u.back
                        );
                    }
                }
            }
        }
        CardCmd::Stats { deck, json } => {
            let val = ctx.call(DaemonRequest::CardStats { deck }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let stats: ReviewStats = serde_json::from_value(val)?;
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
        CardCmd::Add(args) => {
            let CardAddArgs {
                front,
                back,
                bidirectional,
                cloze,
                deck,
                hint,
                notes,
                source,
                locator,
                tags,
                proposed,
                by,
                json,
            } = *args;
            let body = match (cloze, front, back) {
                (Some(text), None, None) => CardBody::Cloze { text },
                (None, Some(f), Some(b)) => CardBody::Basic {
                    front: f,
                    back: b,
                    bidirectional,
                },
                _ => {
                    return Err(validation(
                        "provide either `--front ... --back ...` or `--cloze ...`",
                    ));
                }
            };
            let val = ctx
                .call(DaemonRequest::CardAdd {
                    req: CardAddRequest {
                        body,
                        deck,
                        hint,
                        notes,
                        source,
                        locator,
                        tags,
                        proposed,
                        actor: by,
                    },
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let card: Card = serde_json::from_value(val)?;
                let verb = if proposed { "Proposed" } else { "Added" };
                println!("{verb} card {} in {}", card.id, card.deck);
            }
        }
        CardCmd::Suspend { id, json } => {
            let val = ctx
                .call(DaemonRequest::CardSuspend {
                    id,
                    suspended: true,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!("Suspended card {}", val["id"].as_str().unwrap_or(""));
            }
        }
        CardCmd::Resume { id, json } => {
            let val = ctx
                .call(DaemonRequest::CardSuspend {
                    id,
                    suspended: false,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!("Resumed card {}", val["id"].as_str().unwrap_or(""));
            }
        }
        CardCmd::Rm { id, json } => {
            let val = ctx.call(DaemonRequest::CardRm { id }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!("Removed card {}", val["id"].as_str().unwrap_or(""));
            }
        }
    }
    Ok(())
}

async fn handle_review(ctx: &ExecCtx, cmd: ReviewCmd) -> Result<()> {
    match cmd {
        ReviewCmd::Next { deck, json } => {
            let due_val = ctx
                .call(DaemonRequest::CardList {
                    deck: deck.clone(),
                    due: true,
                    new: false,
                    proposed: false,
                })
                .await?;
            let mut units: Vec<CardUnitRow> = serde_json::from_value(due_val)?;
            if units.is_empty() {
                let new_val = ctx
                    .call(DaemonRequest::CardList {
                        deck,
                        due: false,
                        new: true,
                        proposed: false,
                    })
                    .await?;
                units = serde_json::from_value(new_val)?;
            }
            let Some(first) = units.into_iter().next() else {
                if json {
                    println!("null");
                } else {
                    println!("All caught up.");
                }
                return Ok(());
            };
            let detail_val = ctx
                .call(DaemonRequest::CardUnitDetail {
                    card_id: first.card_id,
                    unit_key: first.unit_key,
                })
                .await?;
            let Some(detail) = serde_json::from_value::<Option<CardUnitDetail>>(detail_val)? else {
                return Ok(());
            };
            let now_ms = Timestamp::now().as_millisecond();
            let previews = fsrs::previews(&detail.schedule, now_ms);
            if json {
                let payload = serde_json::json!({
                    "card": detail,
                    "previews": previews.iter().map(|(g, s)| serde_json::json!({
                        "grade": g.as_str(),
                        "interval_days": s.interval_days,
                    })).collect::<Vec<_>>(),
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("[{} · {}]", detail.deck, detail.unit_key);
                println!("Front: {}", detail.front);
                if let Some(h) = &detail.hint {
                    println!("Hint:  {h}");
                }
                println!("Back:  {}", detail.back);
                if let Some(n) = &detail.notes {
                    println!("Notes: {n}");
                }
                let p_str = previews
                    .iter()
                    .map(|(g, s)| format!("{}={}d", g.as_str(), s.interval_days))
                    .collect::<Vec<_>>()
                    .join(" · ");
                println!("Next:  {p_str}");
            }
        }
        ReviewCmd::Grade {
            card_id,
            unit_key,
            grade,
            by,
            json,
        } => {
            let val = ctx
                .call(DaemonRequest::ReviewGrade {
                    card_id,
                    unit_key,
                    grade: grade.into(),
                    actor: by,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let rec: ReviewGradeReceipt = serde_json::from_value(val)?;
                println!(
                    "Graded {}:{} as {} (next in {}d)",
                    rec.card_id,
                    rec.unit_key,
                    rec.grade.as_str(),
                    rec.schedule.interval_days
                );
            }
        }
        ReviewCmd::Undo { event_id, by, json } => {
            let val = ctx
                .call(DaemonRequest::ReviewUndo {
                    target_event_id: event_id,
                    actor: by,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!(
                    "Undid review event {}",
                    val["undone_event_id"].as_str().unwrap_or("")
                );
            }
        }
        ReviewCmd::Reset {
            card_id,
            unit_key,
            by,
            json,
        } => {
            let val = ctx
                .call(DaemonRequest::ReviewReset {
                    card_id,
                    unit_key,
                    actor: by,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!(
                    "Reset progress (event {})",
                    val["event_id"].as_str().unwrap_or("")
                );
            }
        }
        ReviewCmd::Flush { json } => {
            let val = ctx.call(DaemonRequest::FlushGit).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else if val["committed"].as_bool() == Some(true) {
                println!("Committed pending event log.");
            } else {
                println!("No uncommitted event changes.");
            }
        }
    }
    Ok(())
}

async fn handle_wiki(ctx: &ExecCtx, cmd: WikiCmd) -> Result<()> {
    match cmd {
        WikiCmd::Lookup { name, json } => {
            let val = ctx
                .call(DaemonRequest::WikiLookup { name: name.clone() })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let hits: Vec<EntrySummary> = serde_json::from_value(val)?;
                if hits.is_empty() {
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
        }
        WikiCmd::Search {
            words,
            entry_type,
            status,
            limit,
            json,
        } => {
            let query = words.join(" ");
            let fetch_limit = if status.is_some() {
                limit.saturating_mul(4).max(1000)
            } else {
                limit
            };
            let val = ctx
                .call(DaemonRequest::WikiSearch {
                    query,
                    entry_type,
                    limit: fetch_limit,
                })
                .await?;
            let mut hits: Vec<EntrySummary> = serde_json::from_value(val)?;
            if let Some(st) = status.as_deref() {
                hits.retain(|h| h.status == st);
            }
            hits.truncate(limit);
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
        WikiCmd::List {
            entry_type,
            status,
            limit,
            json,
        } => {
            let val = ctx.call(DaemonRequest::WikiList { entry_type }).await?;
            let mut hits: Vec<EntrySummary> = serde_json::from_value(val)?;
            if let Some(st) = status.as_deref() {
                hits.retain(|h| h.status == st);
            }
            if let Some(lim) = limit {
                hits.truncate(lim);
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else {
                for h in hits {
                    println!("[{}] {} ({})", h.entry_type, h.title, h.id);
                }
            }
        }
        WikiCmd::Show { id, json } => {
            let mut val = ctx.call(DaemonRequest::WikiShow { id: id.clone() }).await?;
            if json {
                if let Some(obj) = val.as_object_mut()
                    && let Some(rel) = obj
                        .get("entry")
                        .and_then(|e| e.get("rel_path"))
                        .and_then(|r| r.as_str())
                    && let Ok(root) = ctx.cfg.area_root(&ctx.area)
                    && let Ok(raw) = fs::read_to_string(root.join(rel))
                {
                    obj.insert(
                        "revision".into(),
                        serde_json::Value::String(file_sha256(&raw)),
                    );
                }
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else if let Some(d) = serde_json::from_value::<Option<EntryDetail>>(val)? {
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
                        print_task_line(t);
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
        WikiCmd::Init => {
            init_wiki(&ctx.cfg.wiki_root, &ctx.cfg.human, ctx.commit_git)?;
            println!("Created the wiki in {}", ctx.cfg.wiki_root.display());
        }
        WikiCmd::Capture(args) => {
            let actor = ctx.cfg.infer_actor(args.by.as_deref());
            let body_text = if args.body.is_some() || args.body_file.is_some() {
                Some(read_body_input(args.body, args.body_file, &[])?)
            } else {
                None
            };
            let rec = wiki_ops::capture(
                &ctx.cfg,
                CaptureRequest {
                    by: actor,
                    id: args.id,
                    entry_type: args.entry_type,
                    title: args.title,
                    description: args.description,
                    body: body_text,
                    aliases: (!args.aliases.is_empty()).then_some(args.aliases),
                    tags: (!args.tags.is_empty()).then_some(args.tags),
                    sources: (!args.sources.is_empty()).then_some(args.sources),
                    replace_lists: args.replace_lists,
                    resource: args.resource,
                    stale_after: args.stale_after,
                    slug: args.slug,
                    area: Some(ctx.area.clone()),
                    preview: args.preview,
                    if_match: args.if_match,
                    ..Default::default()
                },
                ctx.commit_git,
            )?;
            if !args.preview && ctx.area == "default" {
                ctx.reindex_if_running().await;
                ctx.nudge_sync();
            }
            if args.json || args.preview {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                let verb = if rec.created { "Created" } else { "Updated" };
                println!("{verb} {} as a draft: {}", rec.id, rec.path.display());
                for w in &rec.warnings {
                    println!("Warning: {w}");
                }
            }
        }
        WikiCmd::Deprecate {
            id,
            by,
            superseded_by,
            preview,
            if_match,
            json,
        } => {
            let actor = ctx.cfg.infer_actor(by.as_deref());
            let rec = wiki_ops::deprecate(
                &ctx.cfg,
                DeprecateRequest {
                    id,
                    by: actor,
                    superseded_by,
                    area: Some(ctx.area.clone()),
                    preview,
                    if_match,
                },
                ctx.commit_git,
            )?;
            if !preview && ctx.area == "default" {
                ctx.reindex_if_running().await;
                ctx.nudge_sync();
            }
            if json || preview {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!("Deprecated {}", rec.id);
            }
        }
        WikiCmd::Verify { id, yes, json } => {
            if is_agent_env() {
                return Err(TesseraError::Policy(
                    "verify records a person's review and cannot run inside an agent session"
                        .into(),
                ));
            }
            let confirmed = yes || std::env::var("TESSERA_HUMAN_CONFIRMED").as_deref() == Ok("1");
            if !confirmed {
                use std::io::{IsTerminal, Write};
                if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                    return Err(TesseraError::Policy(
                        "verify records a person's review, so it needs a terminal".into(),
                    ));
                }
                print!("Record {} as having confirmed {id}? [y/N] ", ctx.cfg.human);
                std::io::stdout().flush()?;
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    println!("Not verified.");
                    return Ok(());
                }
            }
            let rec = verify(&ctx.cfg, &ctx.area, &id, &ctx.cfg.human, ctx.commit_git)?;
            if ctx.area == "default" {
                ctx.reindex_if_running().await;
                ctx.nudge_sync();
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!("Verified {}: {}, {}", rec.id, rec.status, rec.tier.as_str());
            }
        }
        WikiCmd::Now {
            words,
            set,
            body,
            body_file,
            stale_after,
            preview,
            if_match,
            json,
        } => {
            if set {
                let content = read_body_input(body, body_file, &words)?;
                let page = write_now(
                    &ctx.cfg,
                    &ctx.area,
                    &content,
                    stale_after.as_deref(),
                    preview,
                    if_match.as_deref(),
                    ctx.commit_git,
                )?;
                if !preview {
                    ctx.reindex_if_running().await;
                    ctx.nudge_sync();
                }
                if json || preview {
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
                let now_ms = Timestamp::now().as_millisecond();
                let pages = read_now(&ctx.cfg, std::slice::from_ref(&ctx.area), now_ms)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&pages)?);
                } else if pages.is_empty() {
                    println!("No now.md in {}.", ctx.area);
                } else {
                    for p in pages {
                        println!(
                            "{} ({}/{} bytes)\n\n{}",
                            p.ref_path, p.bytes, p.limit, p.text
                        );
                    }
                }
            }
        }
        WikiCmd::Recent { limit, json } => {
            let items = read_recent(&ctx.cfg, std::slice::from_ref(&ctx.area), limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else if items.is_empty() {
                println!("No log entries yet.");
            } else {
                for it in items {
                    println!("{}  {}", it.date, it.entry);
                }
            }
        }
        WikiCmd::Recall { words, json } => {
            let prompt = if words.is_empty() {
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf)?;
                buf
            } else {
                words.join(" ")
            };
            let now_ms = Timestamp::now().as_millisecond();
            let area_root = ctx.cfg.area_root(&ctx.area)?;
            let now_text: String = read_now(&ctx.cfg, std::slice::from_ref(&ctx.area), now_ms)?
                .into_iter()
                .map(|p| p.text)
                .collect::<Vec<_>>()
                .join("\n");
            let entries =
                scan_okf_area(&area_root, &ctx.area, &ctx.cfg.private_areas, now_ms)?.entries;
            let hits = recall_entries(&ctx.cfg, &entries, &prompt, &now_text, 8);
            if json {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else if !hits.is_empty() {
                println!("{}", format_recall(&hits));
            }
        }
        WikiCmd::Lint { strict, json } => {
            let now_ms = Timestamp::now().as_millisecond();
            let findings = lint(&ctx.cfg, std::slice::from_ref(&ctx.area), now_ms)?;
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
            if json {
                println!("{}", serde_json::to_string_pretty(&findings)?);
            } else {
                for f in &findings {
                    println!("{:<7} {}: {}", f.level.as_str(), f.rel, f.message);
                }
                println!("{errors} errors, {warnings} warnings, {notes} notes");
            }
            if errors > 0 || (strict && warnings > 0) {
                return Err(validation("wiki lint reported failures"));
            }
        }
        WikiCmd::Index => {
            let written =
                reindex_indexes(&ctx.cfg, std::slice::from_ref(&ctx.area), ctx.commit_git)?;
            if written.is_empty() {
                println!("Every index.md is current.");
            } else {
                ctx.reindex_if_running().await;
                ctx.nudge_sync();
                for p in written {
                    println!("{}", p.display());
                }
            }
        }
    }
    Ok(())
}

async fn handle_sync(ctx: &ExecCtx, cmd: Option<SyncCmd>) -> Result<()> {
    if ctx.area != "default" {
        return Err(validation(
            "sync operates on the default space only (use `tessera area sync <name>`)",
        ));
    }
    match cmd.unwrap_or(SyncCmd::Run {
        remote: "origin".into(),
        pull: false,
        push: false,
        autocommit: false,
        source: None,
        debounced: false,
        json: false,
    }) {
        SyncCmd::Run {
            remote,
            pull,
            push,
            autocommit,
            source,
            debounced,
            json,
        } => {
            let autocommit = !pull && (autocommit || ctx.cfg.sync.autocommit);
            if debounced {
                if !wait_for_debounce(&ctx.cfg, None)? {
                    return Ok(());
                }
                if !has_local_changes(&ctx.cfg.wiki_root, &remote, autocommit) {
                    return Ok(());
                }
            }
            let opts = SyncOptions {
                remote,
                pull_only: pull,
                push_only: push,
                autocommit,
                autocommit_source: source.or_else(|| ctx.cfg.sync.autocommit_source.clone()),
                coalesce: true,
                cache_dir_override: None,
            };
            let outcome = sync_with_options(&ctx.cfg, &opts)?;
            if outcome.pulled {
                ctx.reindex_if_running().await;
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else if outcome.status == "skipped" {
                println!(
                    "sync skipped: {}",
                    outcome.reason.as_deref().unwrap_or("unknown")
                );
            } else {
                let mut extras = Vec::new();
                if outcome.autocommitted {
                    extras.push("autocommitted".to_owned());
                }
                if outcome.coalesced > 0 {
                    extras.push(format!("coalesced={}", outcome.coalesced));
                }
                let suffix = if extras.is_empty() {
                    String::new()
                } else {
                    format!(", {}", extras.join(", "))
                };
                println!(
                    "Synced {} ({}, pulled={}, pushed={}{suffix})",
                    outcome.branch,
                    outcome.merge_mode.as_deref().unwrap_or("up-to-date"),
                    outcome.pulled,
                    outcome.pushed
                );
            }
        }
        SyncCmd::Status { remote, json } => {
            let st = git_sync_status(&ctx.cfg, &remote, None)?;
            if json {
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
                    "Schedule: {} ({}, {})",
                    if st.schedule.loaded {
                        "loaded"
                    } else if st.schedule.installed {
                        "installed"
                    } else {
                        "not installed"
                    },
                    st.schedule.backend,
                    st.schedule.label
                );
                for line in format_sync_state_lines(&st.state) {
                    println!("{line}");
                }
            }
        }
        SyncCmd::Schedule {
            action,
            remote,
            interval,
            json,
        } => match action.as_deref().unwrap_or("status") {
            "status" => {
                let st = sync_schedule_status();
                if json {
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
                    &ctx.cfg,
                    &remote,
                    interval.unwrap_or(DEFAULT_SYNC_INTERVAL),
                )?;
                if json {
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
            other => return Err(validation(format!("unknown schedule action \"{other}\""))),
        },
    }
    Ok(())
}

fn handle_area(ctx: &ExecCtx, cmd: Option<AreaCmd>) -> Result<()> {
    match cmd.unwrap_or(AreaCmd::Status { json: false }) {
        AreaCmd::Status { json } => {
            let states = area_status(&ctx.cfg);
            if json {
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
        AreaCmd::Create { name } => {
            create_area(&ctx.cfg, &name)?;
            println!("Created private area {name} (left locked).");
        }
        AreaCmd::Unlock { name } => {
            let changed = unlock_area(&ctx.cfg, &name)?;
            println!(
                "{}",
                if changed {
                    format!("Unlocked {name}.")
                } else {
                    format!("{name} is already unlocked.")
                }
            );
        }
        AreaCmd::Lock {
            name,
            all,
            force,
            sync,
            remote,
            allow_dirty,
        } => {
            let names: Vec<String> = if all {
                ctx.cfg.private_areas.iter().cloned().collect()
            } else if let Some(n) = name {
                vec![n]
            } else {
                return Err(validation("area lock needs <name> or --all"));
            };
            for area_name in names {
                if sync && is_mounted(&ctx.cfg.wiki_root, &area_name) {
                    let _ = sync_area(
                        &ctx.cfg,
                        &area_name,
                        remote.as_deref(),
                        force,
                        false,
                        false,
                        allow_dirty,
                    )?;
                }
                if lock_area(&ctx.cfg, &area_name, force)? {
                    println!("Locked {area_name}.");
                }
            }
        }
        AreaCmd::Sync {
            name,
            remote,
            force,
            pull,
            push,
            allow_dirty,
            json,
        } => {
            let rec = sync_area(
                &ctx.cfg,
                &name,
                remote.as_deref(),
                force,
                pull,
                push,
                allow_dirty,
            )?;
            if json {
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
        AreaCmd::Restore {
            name,
            from,
            remote,
            json,
        } => {
            let rec = restore_area(&ctx.cfg, &name, from.as_deref(), remote.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!("Restored {} from {} ({})", rec.area, rec.source, rec.branch);
            }
        }
    }
    Ok(())
}

async fn handle_dream(ctx: &ExecCtx, cmd: Option<DreamCmd>) -> Result<()> {
    if ctx.area != "default" {
        return Err(validation(
            "dream operates on the default space only (never private areas)",
        ));
    }
    match cmd.unwrap_or(DreamCmd::Run {
        now: false,
        dry_run: false,
        force: false,
        days: None,
        role: None,
        remote: None,
        host: None,
        model: None,
        thinking: None,
        json: false,
    }) {
        DreamCmd::Run {
            now,
            dry_run,
            force,
            days,
            role,
            remote,
            host,
            model,
            thinking,
            json,
        } => {
            let role_override = match role.as_deref() {
                Some(r) => Some(DreamRole::parse(r).ok_or_else(|| {
                    validation("--role must be \"standalone\", \"primary\", or \"leaf\"")
                })?),
                None => None,
            };
            let thinking_opt = thinking.map(|t| if t == "none" { None } else { Some(t) });
            let res = dream::run_dream(
                &ctx.cfg,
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
            if !dry_run && !res.applied.is_empty() {
                let _ = ctx.call(DaemonRequest::Reindex).await;
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                print!("{}", res.digest);
            }
        }
        DreamCmd::Status { pull, remote, json } => {
            let st = dream::dream_status(&ctx.cfg, pull, remote.as_deref(), None);
            if json {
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
                    "Schedule: {} ({}, {})",
                    if st.schedule.loaded {
                        "loaded"
                    } else if st.schedule.installed {
                        "installed"
                    } else {
                        "not installed"
                    },
                    st.schedule.backend,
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
        DreamCmd::Undo { json } => {
            let rec = dream::undo_dream(&ctx.cfg, None)?;
            let _ = ctx.call(DaemonRequest::Reindex).await;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!("Reverted {} ({} commits).", rec.run_id, rec.reverted.len());
            }
        }
        DreamCmd::Schedule {
            action,
            role,
            interval,
            json,
        } => {
            let eff_role = match role.as_deref() {
                Some(r) => DreamRole::parse(r).ok_or_else(|| {
                    validation("--role must be \"standalone\", \"primary\", or \"leaf\"")
                })?,
                None => ctx.cfg.dream.role,
            };
            match action.as_deref().unwrap_or("status") {
                "status" => {
                    let st = dream_schedule_status();
                    if json {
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
                        &ctx.cfg,
                        eff_role,
                        interval.unwrap_or(DEFAULT_LEAF_INTERVAL),
                    )?;
                    if json {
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
    }
    Ok(())
}

async fn handle_triage(ctx: &ExecCtx, cmd: TriageCmd) -> Result<()> {
    match cmd {
        TriageCmd::Ls { json } => {
            let val = ctx.call(DaemonRequest::TriageList).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                let items: Vec<TriageItem> = serde_json::from_value(val)?;
                if items.is_empty() {
                    println!("Triage queue is clear.");
                } else {
                    for item in items {
                        match item {
                            TriageItem::ProposedTask { task } => {
                                println!("[proposed task] {} · {}", task.id, task.title);
                            }
                            TriageItem::ProposedCard {
                                card_id,
                                deck,
                                front,
                                back,
                                ..
                            } => {
                                println!("[proposed card] {card_id} ({deck}) {front} -> {back}");
                            }
                            TriageItem::WikiDraft {
                                id,
                                entry_type,
                                title,
                                ..
                            } => {
                                println!("[wiki draft]    {id} ({entry_type}) {title}");
                            }
                            TriageItem::WikiStale {
                                id,
                                entry_type,
                                title,
                                stale_after,
                                ..
                            } => {
                                let due = stale_after.as_deref().unwrap_or("malformed");
                                println!("[revisit {due}] {id} ({entry_type}) {title}");
                            }
                        }
                    }
                }
            }
        }
        TriageCmd::Accept {
            id,
            scheduled,
            json,
        } => {
            let human_confirmed = !ctx.cfg.default_only && !is_agent_env();
            let val = ctx
                .call(DaemonRequest::TriageAccept {
                    id,
                    schedule: scheduled,
                    human_confirmed,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!("{}", val["summary"].as_str().unwrap_or("Accepted."));
            }
        }
        TriageCmd::Dismiss { id, json } => {
            let human_confirmed = !ctx.cfg.default_only && !is_agent_env();
            let val = ctx
                .call(DaemonRequest::TriageDismiss {
                    id,
                    human_confirmed,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!("{}", val["summary"].as_str().unwrap_or("Dismissed."));
            }
        }
        TriageCmd::Revisit { id, date, json } => {
            let val = ctx.call(DaemonRequest::TriageRevisit { id, date }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!("{}", val["summary"].as_str().unwrap_or("Updated revisit."));
            }
        }
    }
    Ok(())
}

fn print_task_group(label: &str, rows: &[Task]) {
    if rows.is_empty() {
        return;
    }
    println!("\n{label} ({}):", rows.len());
    for t in rows {
        print_task_line(t);
    }
}

fn print_task_line(t: &Task) {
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
    if let Some(p) = &t.priority {
        meta.push(format!("!{}", p.as_str()));
    }
    if let Some(proj) = &t.project {
        meta.push(proj.clone());
    }
    let suffix = if meta.is_empty() {
        String::new()
    } else {
        format!("  ({})", meta.join(" · "))
    };
    println!("  [{}] {}  {}{suffix}", t.status.as_str(), t.id, t.title);
}

fn read_body_input(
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
            std::io::stdin().read_to_string(&mut buf)?;
            return Ok(buf);
        }
        return Ok(fs::read_to_string(PathBuf::from(bf))?);
    }
    if !positional_words.is_empty() {
        return Ok(positional_words.join(" "));
    }
    let mut buf = String::new();
    std::io::stdin().read_to_string(&mut buf)?;
    Ok(buf)
}
