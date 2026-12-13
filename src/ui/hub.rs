//! Persistent tabbed TSP hub (`tessera open [--tab agenda|review|wiki|triage]`).
//!
//! Follows Tern's design guide and Clio's surface conventions:
//! - Sans typography, tabular figures, color only for state.
//! - Responsive phone stacking below `NARROW_COLS` (90 cols) with touch actions everywhere.
//! - Spare keycaps, one-line legend ending in `? keys`, omitted at phone width.
//! - Live daemon event feed keeps the hub in sync with CLI/agent writes and external file edits.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use tern_sdk::ui::{
    self, Bound, ButtonSize, Column, Extent, Node, StatItem, TableRow, TextAlign, TextCell, Tone,
    View,
};
use tern_sdk::{
    Error as TernError, Event, Font, Input, Key, Options, Session, SurfaceOptions, spans,
};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use crate::config::AppConfig;
use crate::daemon::{DaemonClient, DaemonEvent, DaemonRequest};
use crate::error::{Result, TesseraError};
use crate::fsrs::{self, Grade};
use crate::index::{
    AgendaView, CardUnitDetail, CardUnitRow, EntryDetail, EntrySummary, ReviewStats, SummaryCounts,
    TaskFilter, TriageItem,
};
use crate::model::{Priority, Staleness, Task, TaskStatus};
use crate::ui::{
    HUB_STYLE, NARROW_COLS, format_duration_ms, format_interval_days, mono, muted,
    open_target_externally, truncate_chars,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HubTab {
    #[default]
    Agenda,
    Review,
    Wiki,
    Triage,
}

impl HubTab {
    const ALL: [Self; 4] = [Self::Agenda, Self::Review, Self::Wiki, Self::Triage];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Agenda => "agenda",
            Self::Review => "review",
            Self::Wiki => "wiki",
            Self::Triage => "triage",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|t| t.id().eq_ignore_ascii_case(s))
    }

    pub const fn turn(self, back: bool) -> Self {
        let idx = match self {
            Self::Agenda => 0,
            Self::Review => 1,
            Self::Wiki => 2,
            Self::Triage => 3,
        };
        Self::ALL[(idx + if back { 3 } else { 1 }) % 4]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum AgendaFilter {
    #[default]
    TodayAndOverdue,
    Upcoming,
    AllOpen,
    Unplanned,
    Done,
}

impl AgendaFilter {
    const fn id(self) -> &'static str {
        match self {
            Self::TodayAndOverdue => "today",
            Self::Upcoming => "upcoming",
            Self::AllOpen => "all",
            Self::Unplanned => "unplanned",
            Self::Done => "done",
        }
    }

    fn from_id(s: &str) -> Option<Self> {
        match s {
            "today" => Some(Self::TodayAndOverdue),
            "upcoming" => Some(Self::Upcoming),
            "all" => Some(Self::AllOpen),
            "unplanned" => Some(Self::Unplanned),
            "done" => Some(Self::Done),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum WikiTypeFilter {
    #[default]
    All,
    Concept,
    Entity,
    Project,
    Investigation,
    Source,
}

impl WikiTypeFilter {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Concept,
        Self::Entity,
        Self::Project,
        Self::Investigation,
        Self::Source,
    ];

    const fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Concept => "concept",
            Self::Entity => "entity",
            Self::Project => "project",
            Self::Investigation => "investigation",
            Self::Source => "source",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Concept => "Concept",
            Self::Entity => "Entity",
            Self::Project => "Project",
            Self::Investigation => "Investigation",
            Self::Source => "Source",
        }
    }

    fn as_type_filter(self) -> Option<String> {
        match self {
            Self::All => None,
            other => Some(other.label().to_owned()),
        }
    }

    fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.id() == s)
    }
}

#[derive(Debug, Clone)]
enum ReviewMode {
    Landing,
    Session {
        deck: Option<String>,
        queue: Vec<(String, String)>,
        index: usize,
        current: Option<Box<CardUnitDetail>>,
        revealed: bool,
        show_hint: bool,
        graded_counts: [usize; 4], // Again, Hard, Good, Easy
        last_event_id: Option<String>,
    },
    Done {
        deck: Option<String>,
        graded_counts: [usize; 4],
        last_event_id: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct ToastState {
    seq: u64,
    text: String,
    is_error: bool,
    expires: Instant,
}

#[derive(Debug, Clone)]
enum HubMsg {
    Noop,
    Quit,
    Refresh,
    Tab(HubTab),
    ToggleKeys,
    Undo,

    // Agenda
    SetAgendaFilter(AgendaFilter),
    SelectTask(String),
    CompleteTask(String),
    ReopenTask(String),
    MoveTaskDate(String, String),
    MoveAllOverdue(String),
    ToggleClock(String),
    StopClock,

    // Review
    SelectDeck(Option<String>),
    StartReview(Option<String>),
    RevealCard,
    ToggleHint,
    GradeCard(Grade),
    ResetCardProgress(String, String),
    UndoLastGrade,
    EndReview,

    // Wiki
    SetWikiType(WikiTypeFilter),
    SelectEntry(String),
    EditEntryInTern(String),
    OpenExternal(String),
    FocusSearch,
    ClearSearch,
    SearchEdit(SearchEdit),

    // Triage
    SelectTriage(String),
    TriageAccept(String, Option<String>),
    TriageDismiss(String),
    TriageRevisit(String, String),

    // Navigation
    MoveSelection(i32),
}

#[derive(Debug, Clone)]
enum SearchEdit {
    Insert(String),
    Backspace,
    Apply,
    Cancel,
}

struct HubApp {
    tab: HubTab,
    cols: u32,
    keys_open: bool,
    toast_seq: u64,
    toast: Option<ToastState>,

    counts: SummaryCounts,
    agenda: AgendaView,
    all_open_tasks: Vec<Task>,
    agenda_filter: AgendaFilter,
    selected_task_id: Option<String>,

    review_stats: ReviewStats,
    selected_deck: Option<String>,
    review_mode: ReviewMode,

    wiki_filter: WikiTypeFilter,
    wiki_search: String,
    wiki_search_editing: bool,
    wiki_entries: Vec<EntrySummary>,
    selected_entry_id: Option<String>,
    selected_entry_detail: Option<EntryDetail>,

    triage_items: Vec<TriageItem>,
    selected_triage_id: Option<String>,
}

impl HubApp {
    fn new(tab: HubTab) -> Self {
        Self {
            tab,
            cols: 120,
            keys_open: false,
            toast_seq: 0,
            toast: None,
            counts: SummaryCounts {
                entries: 0,
                sources: 0,
                wiki_drafts: 0,
                stale_entries: 0,
                tasks_open: 0,
                tasks_overdue: 0,
                tasks_today: 0,
                tasks_proposed: 0,
                cards_units_active: 0,
                cards_due_review: 0,
                cards_due_new: 0,
                cards_proposed: 0,
                triage_total: 0,
                active_work: None,
            },
            agenda: AgendaView {
                date: crate::calendar::local_today(),
                overdue: Vec::new(),
                today: Vec::new(),
                upcoming: Vec::new(),
                unplanned: Vec::new(),
                done_today: Vec::new(),
            },
            all_open_tasks: Vec::new(),
            agenda_filter: AgendaFilter::TodayAndOverdue,
            selected_task_id: None,
            review_stats: ReviewStats {
                date: crate::calendar::local_today(),
                due_review: 0,
                due_new: 0,
                total_units: 0,
                suspended_units: 0,
                retention_30d: None,
                reviews_last_7d: 0,
                streak_days: 0,
                forecast: Vec::new(),
                decks: Vec::new(),
            },
            selected_deck: None,
            review_mode: ReviewMode::Landing,
            wiki_filter: WikiTypeFilter::All,
            wiki_search: String::new(),
            wiki_search_editing: false,
            wiki_entries: Vec::new(),
            selected_entry_id: None,
            selected_entry_detail: None,
            triage_items: Vec::new(),
            selected_triage_id: None,
        }
    }

    fn narrow(&self) -> bool {
        self.cols < NARROW_COLS
    }

    fn notify(&mut self, text: impl Into<String>, is_error: bool) {
        self.toast_seq += 1;
        self.toast = Some(ToastState {
            seq: self.toast_seq,
            text: text.into(),
            is_error,
            expires: Instant::now() + Duration::from_secs(4),
        });
    }

    fn expire_toast(&mut self) {
        if self
            .toast
            .as_ref()
            .is_some_and(|t| Instant::now() >= t.expires)
        {
            self.toast = None;
        }
    }

    fn visible_tasks(&self) -> Vec<&Task> {
        match self.agenda_filter {
            AgendaFilter::TodayAndOverdue => self
                .agenda
                .overdue
                .iter()
                .chain(self.agenda.today.iter())
                .collect(),
            AgendaFilter::Upcoming => self.agenda.upcoming.iter().collect(),
            AgendaFilter::AllOpen => self.all_open_tasks.iter().collect(),
            AgendaFilter::Unplanned => self.agenda.unplanned.iter().collect(),
            AgendaFilter::Done => self.agenda.done_today.iter().collect(),
        }
    }

    fn selected_task(&self) -> Option<&Task> {
        let visible = self.visible_tasks();
        if let Some(id) = &self.selected_task_id
            && let Some(t) = visible.iter().find(|t| &t.id == id)
        {
            return Some(*t);
        }
        visible.first().copied()
    }

    fn selected_triage(&self) -> Option<&TriageItem> {
        if let Some(id) = &self.selected_triage_id
            && let Some(item) = self.triage_items.iter().find(|i| triage_item_id(i) == id)
        {
            return Some(item);
        }
        self.triage_items.first()
    }

    fn ensure_valid_selections(&mut self) {
        let task_ids: Vec<String> = self.visible_tasks().iter().map(|t| t.id.clone()).collect();
        if self
            .selected_task_id
            .as_ref()
            .is_none_or(|id| !task_ids.contains(id))
        {
            self.selected_task_id = task_ids.first().cloned();
        }

        let entry_ids: Vec<&str> = self.wiki_entries.iter().map(|e| e.id.as_str()).collect();
        if self
            .selected_entry_id
            .as_deref()
            .is_none_or(|id| !entry_ids.contains(&id))
        {
            self.selected_entry_id = self.wiki_entries.first().map(|e| e.id.clone());
        }

        let triage_ids: Vec<&str> = self.triage_items.iter().map(triage_item_id).collect();
        if self
            .selected_triage_id
            .as_deref()
            .is_none_or(|id| !triage_ids.contains(&id))
        {
            self.selected_triage_id = triage_ids.first().map(|s| (*s).to_owned());
        }
    }

    fn next_wake(&self) -> Option<Duration> {
        let mut wait = if self.counts.active_work.is_some() {
            Some(Duration::from_secs(1))
        } else {
            Some(Duration::from_secs(30))
        };
        if let Some(toast) = &self.toast {
            let rem = toast.expires.saturating_duration_since(Instant::now());
            wait = Some(wait.map_or(rem, |w| w.min(rem)));
        }
        wait
    }

    // ---- Rendering --------------------------------------------------------------------------

    fn view(&self, cfg: &AppConfig, now_ms: i64) -> View<HubMsg> {
        let narrow = self.narrow();
        let mut main: Vec<Node<HubMsg>> = vec![self.head_row(narrow, now_ms).into()];
        if !narrow {
            main.push(self.stats_strip(now_ms).into());
        }
        main.push(self.nav_tabs().into());
        main.push(self.active_tab_content(cfg, now_ms, narrow));

        let mut view = View::new()
            .main(ui::col().gap("md").children(main))
            .dock(self.dock(narrow));

        let mut layer: Vec<Node<HubMsg>> = Vec::new();
        if let Some(toast) = &self.toast {
            let t = ui::toast(toast.text.clone()).key(format!("toast{}", toast.seq));
            layer.push(if toast.is_error {
                t.tone(Tone::Error).into()
            } else {
                t.into()
            });
        }
        if self.keys_open {
            layer.push(Self::keys_sheet().into());
        }
        if !layer.is_empty() {
            view = view.layer(ui::col().children(layer));
        }
        view
    }

    fn head_row(&self, narrow: bool, now_ms: i64) -> ui::Row<HubMsg> {
        let mut right = ui::row().key("right").align("center").gap("sm");
        if let Some(work) = &self.counts.active_work {
            let elapsed = format_duration_ms(now_ms - work.started_at_ms);
            let label = format!(
                "● {} {}",
                truncate_chars(work.task_title.as_deref().unwrap_or(&work.task_id), 24),
                elapsed
            );
            right = right
                .child(ui::badge(label).key("clock_badge").tone(Tone::Accent))
                .child(
                    ui::button("Stop")
                        .key("stop_clock")
                        .size(ButtonSize::Sm)
                        .on_click(HubMsg::StopClock),
                );
        }
        right = right
            .child(
                ui::button(if narrow { "" } else { "Undo" })
                    .key("undo")
                    .icon("revert")
                    .variant("quiet")
                    .title("Undo last action (z)")
                    .on_click(HubMsg::Undo),
            )
            .child(
                ui::button(if narrow { "" } else { "Refresh" })
                    .key("refresh")
                    .icon("refresh")
                    .variant("quiet")
                    .title("Refresh (R)")
                    .on_click(HubMsg::Refresh),
            );
        if !narrow {
            right = right.child(
                ui::button("Quit")
                    .key("quit")
                    .variant("quiet")
                    .on_click(HubMsg::Quit),
            );
        }

        ui::row()
            .key("head")
            .justify("between")
            .align("center")
            .wrap(true)
            .gap("sm")
            .child(
                ui::row()
                    .align("center")
                    .gap("sm")
                    .child(ui::text(ui::span("Tessera").style("title")).key("title"))
                    .child(ui::text(muted(self.agenda.date.clone())).key("date")),
            )
            .child(right)
    }

    fn stats_strip(&self, now_ms: i64) -> ui::Stats<HubMsg> {
        let today_stat = StatItem::new(
            "Today",
            mono(format!(
                "{} open",
                self.counts.tasks_today + self.counts.tasks_overdue
            )),
        )
        .sub(if self.counts.tasks_overdue > 0 {
            format!("{} overdue", self.counts.tasks_overdue)
        } else {
            format!("{} total open", self.counts.tasks_open)
        });

        let clock_stat = match &self.counts.active_work {
            Some(w) => {
                StatItem::new("Clock", mono(format_duration_ms(now_ms - w.started_at_ms))).sub(
                    truncate_chars(w.task_title.as_deref().unwrap_or(&w.task_id), 24),
                )
            }
            None => StatItem::new("Clock", mono("Idle")).sub("Press w on a task"),
        };

        let due_total = self.counts.cards_due_review + self.counts.cards_due_new;
        let review_stat = StatItem::new("Review", mono(format!("{due_total} ready"))).sub(format!(
            "{} due · {} new",
            self.counts.cards_due_review, self.counts.cards_due_new
        ));

        let triage_stat =
            StatItem::new("Triage", mono(self.counts.triage_total.to_string())).sub(format!(
                "{} drafts · {} proposed",
                self.counts.wiki_drafts + self.counts.stale_entries,
                self.counts.tasks_proposed + self.counts.cards_proposed
            ));

        ui::stats([today_stat, clock_stat, review_stat, triage_stat]).key("stats")
    }

    fn nav_tabs(&self) -> ui::Tabs<HubMsg> {
        let count_span = |n: usize| {
            if n > 0 {
                muted(format!(" {n}"))
            } else {
                muted("")
            }
        };
        let agenda_n = self.counts.tasks_today + self.counts.tasks_overdue;
        let review_n = self.counts.cards_due_review + self.counts.cards_due_new;
        ui::tabs()
            .key("nav")
            .active(self.tab.id())
            .tab("agenda", spans!["Agenda", count_span(agenda_n)])
            .tab("review", spans!["Review", count_span(review_n)])
            .tab("wiki", spans!["Wiki", count_span(self.counts.entries)])
            .tab(
                "triage",
                spans!["Triage", count_span(self.counts.triage_total)],
            )
            .on_select(|id| HubTab::from_id(id).map_or(HubMsg::Noop, HubMsg::Tab))
    }

    fn active_tab_content(&self, cfg: &AppConfig, now_ms: i64, narrow: bool) -> Node<HubMsg> {
        match self.tab {
            HubTab::Agenda => self.render_agenda(narrow),
            HubTab::Review => self.render_review(now_ms, narrow),
            HubTab::Wiki => self.render_wiki(cfg, narrow),
            HubTab::Triage => self.render_triage(narrow),
        }
    }

    // ---- Agenda Tab -------------------------------------------------------------------------

    fn render_agenda(&self, narrow: bool) -> Node<HubMsg> {
        let mut toolbar = ui::row()
            .key("agenda_toolbar")
            .justify("between")
            .align("center")
            .wrap(true)
            .gap("sm")
            .child(
                ui::tabs()
                    .key("agenda_filter")
                    .variant("segmented")
                    .active(self.agenda_filter.id())
                    .tab(
                        "today",
                        format!(
                            "Today {}",
                            self.agenda.overdue.len() + self.agenda.today.len()
                        ),
                    )
                    .tab(
                        "upcoming",
                        format!("Upcoming {}", self.agenda.upcoming.len()),
                    )
                    .tab("all", format!("All {}", self.all_open_tasks.len()))
                    .tab(
                        "unplanned",
                        format!("Inbox {}", self.agenda.unplanned.len()),
                    )
                    .tab("done", format!("Done {}", self.agenda.done_today.len()))
                    .on_select(|id| {
                        AgendaFilter::from_id(id).map_or(HubMsg::Noop, HubMsg::SetAgendaFilter)
                    }),
            );

        if !self.agenda.overdue.is_empty() {
            toolbar = toolbar.child(
                ui::button(format!(
                    "Move {} overdue → Today",
                    self.agenda.overdue.len()
                ))
                .key("move_overdue")
                .size(ButtonSize::Sm)
                .on_click(HubMsg::MoveAllOverdue("today".into())),
            );
        }

        let tasks = self.visible_tasks();
        let table = self.tasks_table(&tasks, narrow);
        let detail = self.task_detail_card(narrow);

        let body: Node<HubMsg> = if narrow {
            let mut col = ui::col().key("agenda_body").gap("md");
            if let Some(card) = detail {
                col = col.child(card.role("detail-top"));
            }
            col.child(table).into()
        } else {
            let mut row = ui::row()
                .key("agenda_body")
                .align("stretch")
                .gap("lg")
                .child(ui::col().grow(1.0).basis(0.0).child(table));
            if let Some(card) = detail {
                row = row.child(
                    card.min(Bound::w(Extent::Ch(40.0)))
                        .max(Bound::w(Extent::Ch(54.0))),
                );
            }
            row.into()
        };

        ui::col()
            .key("agenda_tab")
            .gap("md")
            .child(toolbar)
            .child(body)
            .into()
    }

    fn tasks_table(&self, tasks: &[&Task], narrow: bool) -> ui::Table<HubMsg> {
        let mut table = ui::table()
            .key("tasks_table")
            .selectable(true)
            .empty("Nothing in this task view.")
            .col(Column::new("title", "Task").grow(1.0).priority(6.0))
            .col(Column::new("plan", "Plan").mono(true).priority(5.0));
        if !narrow {
            table = table
                .col(Column::new("project", "Project").priority(3.0))
                .col(Column::new("priority", "Prio").priority(2.0));
        }
        table = table
            .on_select(|id| HubMsg::SelectTask(id.to_owned()))
            .on_activate(|id| HubMsg::CompleteTask(id.to_owned()));

        if let Some(sel) = self.selected_task() {
            table = table.selected(sel.id.clone());
        }

        let running_id = self.counts.active_work.as_ref().map(|w| w.task_id.as_str());

        for task in tasks {
            let is_overdue = task.status.is_open()
                && (task
                    .scheduled
                    .as_deref()
                    .is_some_and(|d| d < self.agenda.date.as_str())
                    || task
                        .deadline
                        .as_deref()
                        .is_some_and(|d| d < self.agenda.date.as_str()));
            let dot_tone = if running_id == Some(task.id.as_str()) {
                Tone::Accent
            } else if is_overdue {
                Tone::Error
            } else if task.status == TaskStatus::Doing {
                Tone::Warning
            } else if task.status == TaskStatus::Done {
                Tone::Success
            } else {
                Tone::Muted
            };

            let title_cell = TextCell::new(task.title.clone()).dot(dot_tone);
            let plan = format_task_plan(task, &self.agenda.date);
            let mut row = TableRow::new(task.id.clone())
                .cell("title", title_cell)
                .cell("plan", plan);
            if !narrow {
                let proj = task
                    .project
                    .as_deref()
                    .map(|p| p.rsplit('/').next().unwrap_or(p))
                    .unwrap_or("");
                let prio = task.priority.map(Priority::as_str).unwrap_or("");
                row = row
                    .cell("project", muted(proj))
                    .cell("priority", muted(prio));
            }
            table = table.row(row);
        }
        table
    }

    fn task_detail_card(&self, narrow: bool) -> Option<ui::Card<HubMsg>> {
        let task = self.selected_task()?;
        let is_clocked = self
            .counts
            .active_work
            .as_ref()
            .is_some_and(|w| w.task_id == task.id);

        let mut actions = ui::row().gap("sm").wrap(true);
        if task.status.is_open() {
            let mut done_btn = ui::button("Done")
                .key("done")
                .variant("primary")
                .size(ButtonSize::Sm)
                .on_click(HubMsg::CompleteTask(task.id.clone()));
            if !narrow {
                done_btn = done_btn.keys(["x"]);
            }
            let mut clk_btn = ui::button(if is_clocked { "Stop clock" } else { "Clock in" })
                .key("clock")
                .size(ButtonSize::Sm)
                .on_click(HubMsg::ToggleClock(task.id.clone()));
            if !narrow {
                clk_btn = clk_btn.keys(["w"]);
            }
            actions = actions
                .child(done_btn)
                .child(clk_btn)
                .child(
                    ui::button("Today")
                        .key("today")
                        .size(ButtonSize::Sm)
                        .variant("quiet")
                        .on_click(HubMsg::MoveTaskDate(task.id.clone(), "today".into())),
                )
                .child(
                    ui::button("Tomorrow")
                        .key("tomorrow")
                        .size(ButtonSize::Sm)
                        .variant("quiet")
                        .on_click(HubMsg::MoveTaskDate(task.id.clone(), "tomorrow".into())),
                );
        } else {
            actions = actions.child(
                ui::button("Reopen")
                    .key("reopen")
                    .variant("primary")
                    .size(ButtonSize::Sm)
                    .on_click(HubMsg::ReopenTask(task.id.clone())),
            );
        }

        let mut kv = ui::kv().item("Status", task.status.as_str());
        if let Some(s) = &task.scheduled {
            let label = match &task.scheduled_time {
                Some(tm) => format!("{s} {tm}"),
                None => s.clone(),
            };
            kv = kv.item("Scheduled", label);
        }
        if let Some(d) = &task.deadline {
            let label = match &task.deadline_time {
                Some(tm) => format!("{d} {tm}"),
                None => d.clone(),
            };
            kv = kv.item("Deadline", label);
        }
        if let Some(rep) = &task.repeat {
            kv = kv.item("Repeat", format!("every {} {:?}", rep.every, rep.unit));
        }
        if let Some(p) = &task.project {
            kv = kv.item("Project", p.clone());
        }
        if let Some(pr) = task.priority {
            kv = kv.item("Priority", pr.as_str());
        }
        if !task.tags.is_empty() {
            kv = kv.item("Tags", task.tags.join(", "));
        }
        kv = kv.item("File", task.file.clone());

        let mut card = ui::card()
            .key("task_detail")
            .head(task.title.clone())
            .child(actions)
            .child(kv);
        if let Some(notes) = &task.notes {
            card = card.child(ui::rule()).child(ui::md(notes));
        }
        Some(card)
    }

    // ---- Review Tab -------------------------------------------------------------------------

    fn render_review(&self, now_ms: i64, narrow: bool) -> Node<HubMsg> {
        match &self.review_mode {
            ReviewMode::Landing => self.render_review_landing(narrow),
            ReviewMode::Session {
                deck,
                queue,
                index,
                current,
                revealed,
                show_hint,
                last_event_id,
                ..
            } => self.render_review_session(
                deck.as_deref(),
                queue.len(),
                *index,
                current.as_deref(),
                *revealed,
                *show_hint,
                last_event_id.is_some(),
                now_ms,
                narrow,
            ),
            ReviewMode::Done {
                deck,
                graded_counts,
                last_event_id,
            } => self.render_review_done(deck.as_deref(), *graded_counts, last_event_id.is_some()),
        }
    }

    fn render_review_landing(&self, narrow: bool) -> Node<HubMsg> {
        let mut table = ui::table()
            .key("decks_table")
            .selectable(true)
            .empty("No active cards yet. Add cards via CLI, Tern palette, or accept proposals in Triage.")
            .col(Column::new("deck", "Deck").grow(1.0).priority(6.0))
            .col(
                Column::new("due", "Due")
                    .align(TextAlign::End)
                    .mono(true)
                    .priority(5.0),
            )
            .col(
                Column::new("new", "New")
                    .align(TextAlign::End)
                    .mono(true)
                    .priority(4.0),
            )
            .col(
                Column::new("total", "Total")
                    .align(TextAlign::End)
                    .mono(true)
                    .priority(2.0),
            )
            .on_select(|id| {
                HubMsg::SelectDeck(if id == "__all__" {
                    None
                } else {
                    Some(id.to_owned())
                })
            })
            .on_activate(|id| {
                HubMsg::StartReview(if id == "__all__" {
                    None
                } else {
                    Some(id.to_owned())
                })
            });

        table = table.selected(
            self.selected_deck
                .clone()
                .unwrap_or_else(|| "__all__".into()),
        );

        table = table.row(
            TableRow::new("__all__")
                .cell("deck", "All cards")
                .cell("due", self.review_stats.due_review.to_string())
                .cell("new", self.review_stats.due_new.to_string())
                .cell("total", self.review_stats.total_units.to_string()),
        );
        for d in &self.review_stats.decks {
            table = table.row(
                TableRow::new(d.deck.clone())
                    .cell("deck", d.deck.clone())
                    .cell("due", d.due_review.to_string())
                    .cell("new", d.due_new.to_string())
                    .cell("total", d.total_units.to_string()),
            );
        }

        let (sel_name, sel_due, sel_new, sel_total) = match &self.selected_deck {
            Some(want) => self
                .review_stats
                .decks
                .iter()
                .find(|d| &d.deck == want)
                .map(|d| (d.deck.as_str(), d.due_review, d.due_new, d.total_units))
                .unwrap_or((
                    "All cards",
                    self.review_stats.due_review,
                    self.review_stats.due_new,
                    self.review_stats.total_units,
                )),
            None => (
                "All cards",
                self.review_stats.due_review,
                self.review_stats.due_new,
                self.review_stats.total_units,
            ),
        };
        let ready = sel_due + sel_new;
        let mut start_btn = ui::button(if ready > 0 {
            format!("Start review ({ready})")
        } else {
            "All caught up".into()
        })
        .key("start_review")
        .variant("primary")
        .disabled(ready == 0)
        .on_click(HubMsg::StartReview(self.selected_deck.clone()));
        if !narrow && ready > 0 {
            start_btn = start_btn.keys(["Space"]);
        }

        let ret_str = self
            .review_stats
            .retention_30d
            .map(|r| format!("{:.1}%", r * 100.0))
            .unwrap_or_else(|| "—".into());
        let next_7d: usize = self
            .review_stats
            .forecast
            .iter()
            .skip(1)
            .take(7)
            .map(|f| f.count)
            .sum();

        let summary_card = ui::card()
            .key("review_summary")
            .head(sel_name)
            .child(start_btn)
            .child(
                ui::kv()
                    .item("Due now", format!("{sel_due} review · {sel_new} new"))
                    .item("Active units", sel_total.to_string())
                    .item("30d retention", ret_str)
                    .item("Last 7 days", self.review_stats.reviews_last_7d.to_string())
                    .item("Streak", format!("{}d", self.review_stats.streak_days))
                    .item("Next 7d load", format!("{next_7d} due")),
            );

        if narrow {
            ui::col()
                .key("review_landing")
                .gap("md")
                .child(summary_card.role("detail-top"))
                .child(table)
                .into()
        } else {
            ui::row()
                .key("review_landing")
                .align("stretch")
                .gap("lg")
                .child(ui::col().grow(1.0).basis(0.0).child(table))
                .child(
                    summary_card
                        .min(Bound::w(Extent::Ch(38.0)))
                        .max(Bound::w(Extent::Ch(50.0))),
                )
                .into()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_review_session(
        &self,
        deck: Option<&str>,
        total: usize,
        index: usize,
        current: Option<&CardUnitDetail>,
        revealed: bool,
        show_hint: bool,
        can_undo: bool,
        now_ms: i64,
        narrow: bool,
    ) -> Node<HubMsg> {
        let Some(card) = current else {
            return ui::empty("No cards remaining in this session.").into();
        };

        let header = ui::row()
            .key("session_head")
            .justify("between")
            .align("center")
            .child(ui::text(spans![
                ui::span(deck.unwrap_or("All cards")),
                muted(format!("  {} of {total} · {}", index + 1, card.unit_key))
            ]))
            .child(
                ui::row()
                    .gap("sm")
                    .child(
                        ui::button("Undo")
                            .key("undo_grade")
                            .size(ButtonSize::Sm)
                            .variant("quiet")
                            .disabled(!can_undo)
                            .on_click(HubMsg::UndoLastGrade),
                    )
                    .child(
                        ui::button("End review")
                            .key("end_review")
                            .size(ButtonSize::Sm)
                            .variant("quiet")
                            .on_click(HubMsg::EndReview),
                    ),
            );

        let progress = ui::progress()
            .key("session_progress")
            .value(index as f64 / total.max(1) as f64);

        let mut sheet = ui::card()
            .key("card_sheet")
            .head(match (&card.source, &card.locator) {
                (Some(s), Some(loc)) => format!("{} · {s} ({loc})", card.deck),
                (Some(s), None) => format!("{} · {s}", card.deck),
                (None, _) => card.deck.clone(),
            })
            .child(ui::md(format!("### {}", card.front)));

        if let Some(hint) = &card.hint {
            if show_hint || revealed {
                sheet = sheet.child(ui::text(muted(format!("Hint: {hint}"))));
            } else {
                sheet = sheet.child(
                    ui::button("Show hint")
                        .key("hint_btn")
                        .size(ButtonSize::Sm)
                        .variant("quiet")
                        .on_click(HubMsg::ToggleHint),
                );
            }
        }

        if card.wording_changed {
            sheet = sheet.child(
                ui::row()
                    .align("center")
                    .justify("between")
                    .gap("sm")
                    .child(ui::badge("Card wording changed since last review").tone(Tone::Warning))
                    .child(
                        ui::button("Reset progress")
                            .key("reset_prog")
                            .size(ButtonSize::Sm)
                            .on_click(HubMsg::ResetCardProgress(
                                card.card_id.clone(),
                                card.unit_key.clone(),
                            )),
                    ),
            );
        }

        if !revealed {
            let mut reveal_btn = ui::button("Reveal answer")
                .key("reveal")
                .variant("primary")
                .on_click(HubMsg::RevealCard);
            if !narrow {
                reveal_btn = reveal_btn.keys(["Space"]);
            }
            sheet = sheet.child(ui::rule()).child(reveal_btn);
        } else {
            sheet = sheet
                .child(ui::rule())
                .child(ui::md(format!("### {}", card.back)));
            if let Some(notes) = &card.notes {
                sheet = sheet.child(ui::md(notes));
            }
            if let Some(src) = &card.source {
                sheet = sheet.child(
                    ui::button(format!("Open source: {src}"))
                        .key("open_src")
                        .size(ButtonSize::Sm)
                        .variant("quiet")
                        .on_click(HubMsg::OpenExternal(src.clone())),
                );
            }

            let previews = fsrs::previews(&card.schedule, now_ms);
            let mut grades_row = ui::row()
                .key("grades")
                .role("grade-row")
                .gap("sm")
                .wrap(true);
            for (idx, (grade, next)) in previews.iter().enumerate() {
                let label = format!(
                    "{} · {}",
                    title_grade(*grade),
                    format_interval_days(next.interval_days)
                );
                let mut btn = ui::button(label)
                    .key(format!("grade_{idx}"))
                    .on_click(HubMsg::GradeCard(*grade));
                if *grade == Grade::Good {
                    btn = btn.variant("primary");
                }
                if !narrow {
                    btn = btn.keys([format!("{}", idx + 1)]);
                }
                grades_row = grades_row.child(btn);
            }
            sheet = sheet.child(ui::rule()).child(grades_row);
        }

        ui::col()
            .key("review_session")
            .gap("md")
            .child(header)
            .child(progress)
            .child(sheet)
            .into()
    }

    fn render_review_done(
        &self,
        deck: Option<&str>,
        counts: [usize; 4],
        can_undo: bool,
    ) -> Node<HubMsg> {
        let total: usize = counts.iter().sum();
        let remembered = total.saturating_sub(counts[0]);
        let pct = if total > 0 {
            (remembered as f64 / total as f64) * 100.0
        } else {
            100.0
        };
        let mut actions = ui::row().gap("sm").child(
            ui::button("Back to decks")
                .key("back_decks")
                .variant("primary")
                .on_click(HubMsg::EndReview),
        );
        if can_undo {
            actions = actions.child(
                ui::button("Undo last grade")
                    .key("undo_done")
                    .on_click(HubMsg::UndoLastGrade),
            );
        }
        ui::card()
            .key("review_done")
            .head(format!("Done · {}", deck.unwrap_or("All cards")))
            .child(ui::text(format!(
                "Reviewed {total} card(s) — {remembered} remembered ({pct:.0}%)."
            )))
            .child(
                ui::kv()
                    .item("Again", counts[0].to_string())
                    .item("Hard", counts[1].to_string())
                    .item("Good", counts[2].to_string())
                    .item("Easy", counts[3].to_string()),
            )
            .child(actions)
            .into()
    }

    // ---- Wiki Tab ---------------------------------------------------------------------------

    fn render_wiki(&self, cfg: &AppConfig, narrow: bool) -> Node<HubMsg> {
        let mut input = ui::input()
            .key("wiki_search")
            .icon("search")
            .text(self.wiki_search.clone())
            .placeholder("Search wiki (/ to focus)…")
            .clear(true)
            .on_focus(HubMsg::FocusSearch)
            .on_action("clear", HubMsg::ClearSearch);
        if self.wiki_search_editing {
            input = input.mode("filter");
        }

        let mut type_tabs = ui::tabs()
            .key("wiki_type")
            .variant("segmented")
            .active(self.wiki_filter.id());
        for f in WikiTypeFilter::ALL {
            type_tabs = type_tabs.tab(f.id(), f.label());
        }
        type_tabs = type_tabs
            .on_select(|id| WikiTypeFilter::from_id(id).map_or(HubMsg::Noop, HubMsg::SetWikiType));

        let toolbar: Node<HubMsg> = if narrow {
            ui::col()
                .key("wiki_toolbar")
                .gap("sm")
                .child(input)
                .child(type_tabs)
                .into()
        } else {
            ui::row()
                .key("wiki_toolbar")
                .align("center")
                .wrap(true)
                .gap("md")
                .child(ui::col().grow(1.0).basis(0.0).child(input))
                .child(type_tabs)
                .into()
        };

        let mut table = ui::table()
            .key("wiki_table")
            .selectable(true)
            .empty("No matching wiki entries.")
            .col(Column::new("title", "Title").grow(1.0).priority(6.0))
            .col(Column::new("type", "Type").priority(4.0))
            .col(Column::new("status", "State").priority(3.0))
            .on_select(|id| HubMsg::SelectEntry(id.to_owned()))
            .on_activate(|id| HubMsg::EditEntryInTern(id.to_owned()));

        if let Some(sel) = &self.selected_entry_id {
            table = table.selected(sel.clone());
        }
        for e in &self.wiki_entries {
            let dot = match (e.status.as_str(), e.staleness) {
                ("deprecated", _) => Tone::Error,
                (_, Staleness::Stale | Staleness::Malformed) => Tone::Warning,
                ("draft", _) => Tone::Warning,
                _ => Tone::Success,
            };
            let state_text = if e.staleness != Staleness::Fresh {
                format!("{} · stale", e.status)
            } else {
                e.status.clone()
            };
            table = table.row(
                TableRow::new(e.id.clone())
                    .cell("title", TextCell::new(e.title.clone()).dot(dot))
                    .cell("type", muted(e.entry_type.clone()))
                    .cell("status", muted(state_text)),
            );
        }

        let detail_card = self.wiki_detail_card(cfg, narrow);

        let body: Node<HubMsg> = if narrow {
            let mut col = ui::col().key("wiki_body").gap("md");
            if let Some(card) = detail_card {
                col = col.child(card.role("detail-top"));
            }
            col.child(table).into()
        } else {
            let mut row = ui::row()
                .key("wiki_body")
                .align("stretch")
                .gap("lg")
                .child(ui::col().grow(1.0).basis(0.0).child(table));
            if let Some(card) = detail_card {
                row = row.child(
                    card.min(Bound::w(Extent::Ch(42.0)))
                        .max(Bound::w(Extent::Ch(58.0))),
                );
            }
            row.into()
        };

        ui::col()
            .key("wiki_tab")
            .gap("md")
            .child(toolbar)
            .child(body)
            .into()
    }

    fn wiki_detail_card(&self, _cfg: &AppConfig, narrow: bool) -> Option<ui::Card<HubMsg>> {
        let d = self.selected_entry_detail.as_ref()?;
        let e = &d.entry;

        let mut edit_btn = ui::button("Edit in Tern")
            .key("edit_md")
            .variant("primary")
            .size(ButtonSize::Sm)
            .on_click(HubMsg::EditEntryInTern(e.id.clone()));
        if !narrow {
            edit_btn = edit_btn.keys(["e"]);
        }

        let mut actions = ui::row().gap("sm").wrap(true).child(edit_btn);
        if let Some(meta) = &e.source_meta {
            if let Some(file) = &meta.file {
                actions = actions.child(
                    ui::button("Open file")
                        .key("open_src_file")
                        .size(ButtonSize::Sm)
                        .on_click(HubMsg::OpenExternal(file.clone())),
                );
            } else if let Some(url) = meta.resources.first() {
                actions = actions.child(
                    ui::button("Open URL")
                        .key("open_src_url")
                        .size(ButtonSize::Sm)
                        .on_click(HubMsg::OpenExternal(url.clone())),
                );
            }
        }

        let mut kv = ui::kv()
            .item("ID", e.id.clone())
            .item("Trust", format!("{} · {}", e.status, e.tier.as_str()));
        if let Some(stale) = &e.stale_after {
            kv = kv.item("Revisit", stale.clone());
        }
        if let Some(state) = e.investigation_state {
            kv = kv.item("State", state.as_str());
        }
        if d.linked_cards > 0 {
            kv = kv.item("Linked cards", d.linked_cards.to_string());
        }
        if !d.backlinks.is_empty() {
            let names = d
                .backlinks
                .iter()
                .map(|b| b.title.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            kv = kv.item("Backlinks", names);
        }

        let mut card = ui::card()
            .key("wiki_detail")
            .head(e.title.clone())
            .child(actions);
        if !e.description.is_empty() {
            card = card.child(ui::text(muted(e.description.clone())));
        }
        card = card.child(kv);

        if !d.open_tasks.is_empty() {
            let mut tc = ui::col().gap("xs");
            for t in d.open_tasks.iter().take(5) {
                tc = tc.child(
                    ui::row()
                        .justify("between")
                        .align("center")
                        .child(ui::text(truncate_chars(&t.title, 36)))
                        .child(
                            ui::button("Done")
                                .size(ButtonSize::Sm)
                                .variant("quiet")
                                .on_click(HubMsg::CompleteTask(t.id.clone())),
                        ),
                );
            }
            card = card.child(ui::rule().label("Open tasks")).child(tc);
        }

        if !e.body.trim().is_empty() {
            let excerpt = truncate_chars(e.body.trim(), 700);
            card = card.child(ui::rule()).child(ui::md(excerpt));
        }
        Some(card)
    }

    // ---- Triage Tab -------------------------------------------------------------------------

    fn render_triage(&self, narrow: bool) -> Node<HubMsg> {
        let mut table = ui::table()
            .key("triage_table")
            .selectable(true)
            .empty("Triage queue is clear.")
            .col(Column::new("kind", "Kind").priority(4.0))
            .col(Column::new("title", "Item").grow(1.0).priority(6.0))
            .on_select(|id| HubMsg::SelectTriage(id.to_owned()))
            .on_activate(|id| HubMsg::TriageAccept(id.to_owned(), None));

        if let Some(sel) = self.selected_triage() {
            table = table.selected(triage_item_id(sel).to_owned());
        }

        for item in &self.triage_items {
            let (id, kind_lbl, title, dot) = match item {
                TriageItem::ProposedTask { task } => {
                    (task.id.as_str(), "Task", task.title.clone(), Tone::Accent)
                }
                TriageItem::ProposedCard {
                    card_id,
                    front,
                    deck,
                    ..
                } => (
                    card_id.as_str(),
                    "Card",
                    format!("{front} ({deck})"),
                    Tone::Accent,
                ),
                TriageItem::WikiDraft { id, title, .. } => {
                    (id.as_str(), "Draft", title.clone(), Tone::Warning)
                }
                TriageItem::WikiStale { id, title, .. } => {
                    (id.as_str(), "Revisit", title.clone(), Tone::Warning)
                }
            };
            table = table.row(
                TableRow::new(id)
                    .cell("kind", muted(kind_lbl))
                    .cell("title", TextCell::new(title).dot(dot)),
            );
        }

        let detail = self.triage_detail_card(narrow);

        if narrow {
            let mut col = ui::col().key("triage_tab").gap("md");
            if let Some(card) = detail {
                col = col.child(card.role("detail-top"));
            }
            col.child(table).into()
        } else {
            let mut row = ui::row()
                .key("triage_tab")
                .align("stretch")
                .gap("lg")
                .child(ui::col().grow(1.0).basis(0.0).child(table));
            if let Some(card) = detail {
                row = row.child(
                    card.min(Bound::w(Extent::Ch(42.0)))
                        .max(Bound::w(Extent::Ch(56.0))),
                );
            }
            row.into()
        }
    }

    fn triage_detail_card(&self, narrow: bool) -> Option<ui::Card<HubMsg>> {
        let item = self.selected_triage()?;
        match item {
            TriageItem::ProposedTask { task } => {
                let mut accept = ui::button("Accept")
                    .key("accept")
                    .variant("primary")
                    .size(ButtonSize::Sm)
                    .on_click(HubMsg::TriageAccept(task.id.clone(), None));
                if !narrow {
                    accept = accept.keys(["a"]);
                }
                let actions = ui::row()
                    .gap("sm")
                    .wrap(true)
                    .child(accept)
                    .child(
                        ui::button("Accept for Today")
                            .key("accept_today")
                            .size(ButtonSize::Sm)
                            .on_click(HubMsg::TriageAccept(task.id.clone(), Some("today".into()))),
                    )
                    .child(
                        ui::button("Dismiss")
                            .key("dismiss")
                            .size(ButtonSize::Sm)
                            .variant("quiet")
                            .on_click(HubMsg::TriageDismiss(task.id.clone())),
                    );
                let mut kv = ui::kv().item("Kind", "Proposed task");
                if let Some(by) = &task.created_by {
                    kv = kv.item("Proposed by", by.clone());
                }
                if let Some(p) = &task.project {
                    kv = kv.item("Project", p.clone());
                }
                Some(
                    ui::card()
                        .key("triage_detail")
                        .head(task.title.clone())
                        .child(actions)
                        .child(kv),
                )
            }
            TriageItem::ProposedCard {
                card_id,
                deck,
                front,
                back,
                source,
                created_by,
            } => {
                let mut accept = ui::button("Accept into deck")
                    .key("accept")
                    .variant("primary")
                    .size(ButtonSize::Sm)
                    .on_click(HubMsg::TriageAccept(card_id.clone(), None));
                if !narrow {
                    accept = accept.keys(["a"]);
                }
                let actions = ui::row().gap("sm").child(accept).child(
                    ui::button("Dismiss")
                        .key("dismiss")
                        .size(ButtonSize::Sm)
                        .variant("quiet")
                        .on_click(HubMsg::TriageDismiss(card_id.clone())),
                );
                let mut kv = ui::kv().item("Deck", deck.clone());
                if let Some(s) = source {
                    kv = kv.item("Source", s.clone());
                }
                if let Some(by) = created_by {
                    kv = kv.item("Proposed by", by.clone());
                }
                Some(
                    ui::card()
                        .key("triage_detail")
                        .head("Proposed card")
                        .child(actions)
                        .child(kv)
                        .child(ui::rule())
                        .child(ui::md(format!("**Front:** {front}\n\n**Back:** {back}"))),
                )
            }
            TriageItem::WikiDraft {
                id,
                entry_type,
                title,
                description,
                generated_by,
                generated_at,
            } => {
                let mut verify = ui::button("Verify")
                    .key("accept")
                    .variant("primary")
                    .size(ButtonSize::Sm)
                    .on_click(HubMsg::TriageAccept(id.clone(), None));
                if !narrow {
                    verify = verify.keys(["a"]);
                }
                let actions = ui::row()
                    .gap("sm")
                    .wrap(true)
                    .child(verify)
                    .child(
                        ui::button("Edit in Tern")
                            .key("edit_draft")
                            .size(ButtonSize::Sm)
                            .on_click(HubMsg::EditEntryInTern(id.clone())),
                    )
                    .child(
                        ui::button("Deprecate")
                            .key("dismiss")
                            .size(ButtonSize::Sm)
                            .variant("quiet")
                            .on_click(HubMsg::TriageDismiss(id.clone())),
                    );
                let mut kv = ui::kv()
                    .item("ID", id.clone())
                    .item("Type", entry_type.clone());
                if let Some(by) = generated_by {
                    kv = kv.item("Author", by.clone());
                }
                if let Some(at) = generated_at {
                    kv = kv.item("Updated", at.clone());
                }
                Some(
                    ui::card()
                        .key("triage_detail")
                        .head(title.clone())
                        .child(actions)
                        .child(ui::text(muted(description.clone())))
                        .child(kv),
                )
            }
            TriageItem::WikiStale {
                id,
                entry_type,
                title,
                description,
                stale_after,
                ..
            } => {
                let mut bump = ui::button("Revisited (+30d)")
                    .key("revisit_30")
                    .variant("primary")
                    .size(ButtonSize::Sm)
                    .on_click(HubMsg::TriageRevisit(id.clone(), "+30d".into()));
                if !narrow {
                    bump = bump.keys(["a"]);
                }
                let actions = ui::row()
                    .gap("sm")
                    .wrap(true)
                    .child(bump)
                    .child(
                        ui::button("+7d")
                            .key("revisit_7")
                            .size(ButtonSize::Sm)
                            .on_click(HubMsg::TriageRevisit(id.clone(), "+7d".into())),
                    )
                    .child(
                        ui::button("Clear")
                            .key("revisit_clear")
                            .size(ButtonSize::Sm)
                            .variant("quiet")
                            .on_click(HubMsg::TriageRevisit(id.clone(), "clear".into())),
                    )
                    .child(
                        ui::button("Edit")
                            .key("edit_stale")
                            .size(ButtonSize::Sm)
                            .variant("quiet")
                            .on_click(HubMsg::EditEntryInTern(id.clone())),
                    );
                let kv = ui::kv()
                    .item("ID", id.clone())
                    .item("Type", entry_type.clone())
                    .item("Due", stale_after.as_deref().unwrap_or("malformed"));
                Some(
                    ui::card()
                        .key("triage_detail")
                        .head(title.clone())
                        .child(actions)
                        .child(ui::text(muted(description.clone())))
                        .child(kv),
                )
            }
        }
    }

    fn dock(&self, narrow: bool) -> Node<HubMsg> {
        if narrow {
            return ui::row().key("dock").into();
        }
        let text = match self.tab {
            HubTab::Agenda => {
                "Tab switch · x done · w clock · t today · m tomorrow · z undo · ? keys"
            }
            HubTab::Review => match self.review_mode {
                ReviewMode::Landing => "Tab switch · Space start review · j/k deck · ? keys",
                ReviewMode::Session {
                    revealed: false, ..
                } => "Space reveal · h hint · z undo · Esc end · ? keys",
                ReviewMode::Session { revealed: true, .. } => {
                    "1 Again · 2 Hard · 3 Good · 4 Easy · z undo · Esc end · ? keys"
                }
                ReviewMode::Done { .. } => "Enter decks · z undo · ? keys",
            },
            HubTab::Wiki => "Tab switch · / search · e edit in Tern · j/k select · ? keys",
            HubTab::Triage => "Tab switch · a accept/verify · d dismiss · e edit · z undo · ? keys",
        };
        ui::text(muted(text)).key("legend").into()
    }

    fn keys_sheet() -> ui::Overlay<HubMsg> {
        let kv = ui::kv()
            .item("1–4 / Tab / ⇧Tab", "Switch Agenda, Review, Wiki, Triage")
            .item("j / k / ↑ / ↓", "Move selection")
            .item("x", "Complete selected task")
            .item("w", "Start or stop work clock")
            .item("t / m", "Schedule selected task Today / Tomorrow")
            .item("Space / 1–4", "Start review, reveal answer, grade card")
            .item("a / d", "Accept or dismiss triage item")
            .item("e", "Open selected wiki entry in Tern editor")
            .item("/", "Search wiki")
            .item("z", "Undo last action")
            .item("R / ? / q", "Refresh, toggle keys, quit");
        ui::overlay()
            .key("keys_overlay")
            .head("Keyboard shortcuts")
            .child(kv)
            .foot(
                ui::button("Close")
                    .variant("primary")
                    .on_click(HubMsg::ToggleKeys),
            )
    }
}

fn map_key(app: &HubApp, key: &Key) -> Option<HubMsg> {
    if key.is("ctrl+c") {
        return Some(HubMsg::Quit);
    }
    if app.keys_open {
        return matches!(key.name.as_str(), "escape" | "q" | "?").then_some(HubMsg::ToggleKeys);
    }
    if app.wiki_search_editing {
        if key.ctrl || key.alt || key.meta {
            return None;
        }
        return match key.name.as_str() {
            "escape" => Some(HubMsg::SearchEdit(SearchEdit::Cancel)),
            "enter" => Some(HubMsg::SearchEdit(SearchEdit::Apply)),
            "backspace" => Some(HubMsg::SearchEdit(SearchEdit::Backspace)),
            "paste" => key
                .text
                .clone()
                .map(|t| HubMsg::SearchEdit(SearchEdit::Insert(t))),
            _ => key
                .typed()
                .map(|t| HubMsg::SearchEdit(SearchEdit::Insert(t.to_owned()))),
        };
    }

    if key.ctrl || key.alt || key.meta {
        return None;
    }

    // Active review session shortcuts take priority.
    if app.tab == HubTab::Review
        && let ReviewMode::Session { revealed, .. } = &app.review_mode
    {
        return match (key.name.as_str(), *revealed) {
            ("escape", _) => Some(HubMsg::EndReview),
            ("space", false) | ("enter", false) => Some(HubMsg::RevealCard),
            ("h", false) => Some(HubMsg::ToggleHint),
            ("1", true) => Some(HubMsg::GradeCard(Grade::Again)),
            ("2", true) => Some(HubMsg::GradeCard(Grade::Hard)),
            ("3", true) | ("space", true) | ("enter", true) => Some(HubMsg::GradeCard(Grade::Good)),
            ("4", true) => Some(HubMsg::GradeCard(Grade::Easy)),
            ("z", _) => Some(HubMsg::UndoLastGrade),
            ("?", _) => Some(HubMsg::ToggleKeys),
            ("q", _) => Some(HubMsg::Quit),
            _ => None,
        };
    }

    match (key.name.as_str(), key.shift) {
        ("q", false) => Some(HubMsg::Quit),
        ("?", _) => Some(HubMsg::ToggleKeys),
        ("1", false) => Some(HubMsg::Tab(HubTab::Agenda)),
        ("2", false) => Some(HubMsg::Tab(HubTab::Review)),
        ("3", false) => Some(HubMsg::Tab(HubTab::Wiki)),
        ("4", false) => Some(HubMsg::Tab(HubTab::Triage)),
        ("tab", false) | ("]", _) => Some(HubMsg::Tab(app.tab.turn(false))),
        ("tab", true) | ("[", _) => Some(HubMsg::Tab(app.tab.turn(true))),
        ("r", true) => Some(HubMsg::Refresh),
        ("z", false) => Some(HubMsg::Undo),
        ("j" | "down", false) => Some(HubMsg::MoveSelection(1)),
        ("k" | "up", false) => Some(HubMsg::MoveSelection(-1)),
        ("/", _) if app.tab == HubTab::Wiki => Some(HubMsg::FocusSearch),
        ("escape", false) if app.tab == HubTab::Wiki && !app.wiki_search.is_empty() => {
            Some(HubMsg::ClearSearch)
        }
        ("x", false) if app.tab == HubTab::Agenda => app
            .selected_task()
            .map(|t| HubMsg::CompleteTask(t.id.clone())),
        ("w", false) if app.tab == HubTab::Agenda => app
            .selected_task()
            .map(|t| HubMsg::ToggleClock(t.id.clone())),
        ("t", false) if app.tab == HubTab::Agenda => app
            .selected_task()
            .map(|t| HubMsg::MoveTaskDate(t.id.clone(), "today".into())),
        ("m", false) if app.tab == HubTab::Agenda => app
            .selected_task()
            .map(|t| HubMsg::MoveTaskDate(t.id.clone(), "tomorrow".into())),
        ("space" | "enter", false) if app.tab == HubTab::Review => match &app.review_mode {
            ReviewMode::Landing => Some(HubMsg::StartReview(app.selected_deck.clone())),
            ReviewMode::Done { .. } => Some(HubMsg::EndReview),
            ReviewMode::Session { .. } => None,
        },
        ("e", false) if app.tab == HubTab::Wiki => {
            app.selected_entry_id.clone().map(HubMsg::EditEntryInTern)
        }
        ("a" | "enter", false) if app.tab == HubTab::Triage => {
            app.selected_triage().map(|i| match i {
                TriageItem::WikiStale { id, .. } => {
                    HubMsg::TriageRevisit(id.clone(), "+30d".into())
                }
                _ => HubMsg::TriageAccept(triage_item_id(i).to_owned(), None),
            })
        }
        ("d", false) if app.tab == HubTab::Triage => app
            .selected_triage()
            .map(|i| HubMsg::TriageDismiss(triage_item_id(i).to_owned())),
        ("e", false) if app.tab == HubTab::Triage => match app.selected_triage() {
            Some(TriageItem::WikiDraft { id, .. } | TriageItem::WikiStale { id, .. }) => {
                Some(HubMsg::EditEntryInTern(id.clone()))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Runs the persistent tabbed Tessera TSP hub. Outside Tern (or `TERN_TSP=0`), prints a clean
/// plain-text render of the requested tab.
#[allow(clippy::too_many_arguments)]
pub async fn run_hub(
    cfg: &AppConfig,
    client: &DaemonClient,
    socket_path: PathBuf,
    root_override: Option<&Path>,
    cache_override: Option<&Path>,
    area: &str,
    initial_tab: HubTab,
    auto_start_review_deck: Option<Option<String>>,
) -> Result<()> {
    let mut app = HubApp::new(initial_tab);
    reload_all(&mut app, client, root_override, cache_override, area).await?;

    if let Some(deck_opt) = auto_start_review_deck {
        app.tab = HubTab::Review;
        start_review_session(
            &mut app,
            client,
            root_override,
            cache_override,
            area,
            deck_opt,
        )
        .await?;
    }

    let Some(mut session) = Session::<HubMsg>::connect(Options::new().app("tessera"))
        .map_err(|e| TesseraError::Validation(e.to_string()))?
    else {
        let now_ms = Timestamp::now().as_millisecond();
        print!("{}", app.view(cfg, now_ms).plain(100));
        return Ok(());
    };

    let sf = session
        .open(
            SurfaceOptions::screen()
                .title("Tessera")
                .font(Font::Sans)
                .closable(true),
        )
        .map_err(|e| TesseraError::Validation(e.to_string()))?;
    let _ = session.stylesheet(sf, "hub", Some(HUB_STYLE));

    // Background event subscription from the daemon so external edits refresh the hub live.
    let (feed_tx, mut feed_rx) = mpsc::unbounded_channel::<DaemonEvent>();
    let waker = session.waker();
    tokio::spawn(async move {
        run_event_feed(socket_path, feed_tx, waker).await;
    });

    loop {
        let mut need_reload = false;
        while let Ok(ev) = feed_rx.try_recv() {
            match ev {
                DaemonEvent::Snapshot { counts, .. } => {
                    app.counts = counts;
                }
                DaemonEvent::DataChanged { .. } => {
                    need_reload = true;
                }
                DaemonEvent::Error { message } => {
                    app.notify(message, true);
                }
            }
        }
        if need_reload {
            let _ = reload_all(&mut app, client, root_override, cache_override, area).await;
        }
        app.expire_toast();
        app.cols = session.caps().cols;
        let now_ms = Timestamp::now().as_millisecond();

        if let Err(err) = session.render(sf, app.view(cfg, now_ms)) {
            if is_closed(&err) {
                return Ok(());
            }
            return Err(TesseraError::Validation(err.to_string()));
        }

        let wait = app.next_wake();
        let input = match tokio::task::block_in_place(|| session.next(wait)) {
            Ok(Some(inp)) => inp,
            Ok(None) => continue,
            Err(err) if is_closed(&err) => return Ok(()),
            Err(err) => return Err(TesseraError::Validation(err.to_string())),
        };

        let msg = match input {
            Input::Msg(m, _) => m,
            Input::Key(key) => {
                let Some(m) = map_key(&app, &key) else {
                    continue;
                };
                m
            }
            Input::Event(Event::Gone(_)) if !session.is_open(sf) => return Ok(()),
            Input::Event(_) | Input::Clipboard(_) => continue,
        };

        if apply_msg(
            &mut app,
            cfg,
            client,
            root_override,
            cache_override,
            area,
            msg,
        )
        .await?
        {
            let _ = session.close();
            return Ok(());
        }
    }
}

async fn run_event_feed(
    socket_path: PathBuf,
    tx: mpsc::UnboundedSender<DaemonEvent>,
    waker: Option<tern_sdk::Waker>,
) {
    loop {
        if let Ok(stream) = UnixStream::connect(&socket_path).await {
            let (read_half, mut write_half) = stream.into_split();
            let sub = format!(
                "{}\n",
                serde_json::to_string(&DaemonRequest::Subscribe).unwrap()
            );
            use tokio::io::AsyncWriteExt;
            if write_half.write_all(sub.as_bytes()).await.is_ok() {
                let mut reader = BufReader::new(read_half);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if let Ok(ev) = serde_json::from_str::<DaemonEvent>(line.trim()) {
                                if tx.send(ev).is_err() {
                                    return;
                                }
                                if let Some(w) = &waker {
                                    w.wake();
                                }
                            }
                        }
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Applies one UI message; returns `true` when the hub should quit.
async fn apply_msg(
    app: &mut HubApp,
    cfg: &AppConfig,
    client: &DaemonClient,
    root: Option<&Path>,
    cache: Option<&Path>,
    area: &str,
    msg: HubMsg,
) -> Result<bool> {
    match msg {
        HubMsg::Noop => {}
        HubMsg::Quit => {
            let _ = client
                .request_or_start(&DaemonRequest::FlushGit, root, cache, area)
                .await;
            return Ok(true);
        }
        HubMsg::Refresh => {
            reload_all(app, client, root, cache, area).await?;
            app.notify("Refreshed.", false);
        }
        HubMsg::Tab(tab) => {
            app.wiki_search_editing = false;
            app.tab = tab;
        }
        HubMsg::ToggleKeys => app.keys_open = !app.keys_open,
        HubMsg::Undo => match client
            .request_or_start(&DaemonRequest::Undo, root, cache, area)
            .await
        {
            Ok(v) => {
                let s = v["summary"].as_str().unwrap_or("Undone.");
                app.notify(format!("Undid: {s}"), false);
                reload_all(app, client, root, cache, area).await?;
            }
            Err(e) => app.notify(e.to_string(), true),
        },
        HubMsg::SetAgendaFilter(f) => {
            app.agenda_filter = f;
            app.ensure_valid_selections();
        }
        HubMsg::SelectTask(id) => app.selected_task_id = Some(id),
        HubMsg::CompleteTask(id) => match client
            .request_or_start(
                &DaemonRequest::TaskDone {
                    id,
                    on: None,
                    stop_clock: true,
                    actor: None,
                },
                root,
                cache,
                area,
            )
            .await
        {
            Ok(_) => {
                app.notify("Task completed (z to undo).", false);
                reload_all(app, client, root, cache, area).await?;
            }
            Err(e) => app.notify(e.to_string(), true),
        },
        HubMsg::ReopenTask(id) => match client
            .request_or_start(&DaemonRequest::TaskReopen { id }, root, cache, area)
            .await
        {
            Ok(_) => {
                app.notify("Task reopened.", false);
                reload_all(app, client, root, cache, area).await?;
            }
            Err(e) => app.notify(e.to_string(), true),
        },
        HubMsg::MoveTaskDate(id, date) => match client
            .request_or_start(
                &DaemonRequest::TaskSet {
                    req: crate::ops::TaskSetRequest {
                        id,
                        scheduled: Some(date.clone()),
                        ..Default::default()
                    },
                },
                root,
                cache,
                area,
            )
            .await
        {
            Ok(_) => {
                app.notify(format!("Scheduled for {date}."), false);
                reload_all(app, client, root, cache, area).await?;
            }
            Err(e) => app.notify(e.to_string(), true),
        },
        HubMsg::MoveAllOverdue(target_date) => match client
            .request_or_start(
                &DaemonRequest::TaskMoveOverdue {
                    target_date: target_date.clone(),
                },
                root,
                cache,
                area,
            )
            .await
        {
            Ok(v) => {
                let n = v["moved"].as_u64().unwrap_or(0);
                app.notify(
                    format!("Moved {n} overdue task(s) to {target_date}."),
                    false,
                );
                reload_all(app, client, root, cache, area).await?;
            }
            Err(e) => app.notify(e.to_string(), true),
        },
        HubMsg::ToggleClock(task_id) => {
            let is_running_here = app
                .counts
                .active_work
                .as_ref()
                .is_some_and(|w| w.task_id == task_id);
            let req = if is_running_here {
                DaemonRequest::ClockStop {
                    note: None,
                    actor: None,
                }
            } else {
                DaemonRequest::ClockStart {
                    task_id,
                    note: None,
                    actor: None,
                }
            };
            match client.request_or_start(&req, root, cache, area).await {
                Ok(_) => {
                    app.notify(
                        if is_running_here {
                            "Clock stopped."
                        } else {
                            "Clock started."
                        },
                        false,
                    );
                    reload_all(app, client, root, cache, area).await?;
                }
                Err(e) => app.notify(e.to_string(), true),
            }
        }
        HubMsg::StopClock => match client
            .request_or_start(
                &DaemonRequest::ClockStop {
                    note: None,
                    actor: None,
                },
                root,
                cache,
                area,
            )
            .await
        {
            Ok(_) => {
                app.notify("Clock stopped.", false);
                reload_all(app, client, root, cache, area).await?;
            }
            Err(e) => app.notify(e.to_string(), true),
        },
        HubMsg::SelectDeck(deck) => app.selected_deck = deck,
        HubMsg::StartReview(deck) => {
            start_review_session(app, client, root, cache, area, deck).await?;
        }
        HubMsg::RevealCard => {
            if let ReviewMode::Session { revealed, .. } = &mut app.review_mode {
                *revealed = true;
            }
        }
        HubMsg::ToggleHint => {
            if let ReviewMode::Session { show_hint, .. } = &mut app.review_mode {
                *show_hint = !*show_hint;
            }
        }
        HubMsg::GradeCard(grade) => {
            let target = match &app.review_mode {
                ReviewMode::Session {
                    current: Some(card),
                    ..
                } => Some((card.card_id.clone(), card.unit_key.clone())),
                _ => None,
            };
            if let Some((card_id, unit_key)) = target {
                match client
                    .request_or_start(
                        &DaemonRequest::ReviewGrade {
                            card_id,
                            unit_key,
                            grade,
                            actor: None,
                        },
                        root,
                        cache,
                        area,
                    )
                    .await
                {
                    Ok(v) => {
                        let ev_id = v["event_id"].as_str().map(str::to_owned);
                        let g_idx = match grade {
                            Grade::Again => 0,
                            Grade::Hard => 1,
                            Grade::Good => 2,
                            Grade::Easy => 3,
                        };
                        let next_pair = match &mut app.review_mode {
                            ReviewMode::Session {
                                queue,
                                index,
                                graded_counts,
                                last_event_id,
                                revealed,
                                show_hint,
                                ..
                            } => {
                                graded_counts[g_idx] += 1;
                                *last_event_id = ev_id;
                                *index += 1;
                                *revealed = false;
                                *show_hint = false;
                                queue.get(*index).cloned()
                            }
                            _ => None,
                        };
                        if let Some((cid, ukey)) = next_pair {
                            let fresh =
                                fetch_card_detail(client, root, cache, area, &cid, &ukey).await?;
                            if let ReviewMode::Session { current, .. } = &mut app.review_mode {
                                *current = fresh.map(Box::new);
                            }
                        } else if let ReviewMode::Session {
                            deck,
                            graded_counts,
                            last_event_id,
                            ..
                        } = &app.review_mode
                        {
                            app.review_mode = ReviewMode::Done {
                                deck: deck.clone(),
                                graded_counts: *graded_counts,
                                last_event_id: last_event_id.clone(),
                            };
                            let _ = client
                                .request_or_start(&DaemonRequest::FlushGit, root, cache, area)
                                .await;
                        }
                        reload_counts_and_review_stats(app, client, root, cache, area).await?;
                    }
                    Err(e) => app.notify(e.to_string(), true),
                }
            }
        }
        HubMsg::ResetCardProgress(card_id, unit_key) => {
            match client
                .request_or_start(
                    &DaemonRequest::ReviewReset {
                        card_id: card_id.clone(),
                        unit_key: unit_key.clone(),
                        actor: None,
                    },
                    root,
                    cache,
                    area,
                )
                .await
            {
                Ok(_) => {
                    let fresh =
                        fetch_card_detail(client, root, cache, area, &card_id, &unit_key).await?;
                    if let ReviewMode::Session { current, .. } = &mut app.review_mode {
                        *current = fresh.map(Box::new);
                    }
                    app.notify("Card progress reset.", false);
                }
                Err(e) => app.notify(e.to_string(), true),
            }
        }
        HubMsg::UndoLastGrade => {
            let last = match &app.review_mode {
                ReviewMode::Session { last_event_id, .. }
                | ReviewMode::Done { last_event_id, .. } => last_event_id.clone(),
                ReviewMode::Landing => None,
            };
            if let Some(ev_id) = last {
                match client
                    .request_or_start(
                        &DaemonRequest::ReviewUndo {
                            target_event_id: Some(ev_id),
                            actor: None,
                        },
                        root,
                        cache,
                        area,
                    )
                    .await
                {
                    Ok(_) => {
                        app.notify("Undid last grade.", false);
                        let deck = match &app.review_mode {
                            ReviewMode::Session { deck, .. } | ReviewMode::Done { deck, .. } => {
                                deck.clone()
                            }
                            ReviewMode::Landing => app.selected_deck.clone(),
                        };
                        reload_counts_and_review_stats(app, client, root, cache, area).await?;
                        start_review_session(app, client, root, cache, area, deck).await?;
                    }
                    Err(e) => app.notify(e.to_string(), true),
                }
            }
        }
        HubMsg::EndReview => {
            let _ = client
                .request_or_start(&DaemonRequest::FlushGit, root, cache, area)
                .await;
            app.review_mode = ReviewMode::Landing;
            reload_counts_and_review_stats(app, client, root, cache, area).await?;
        }
        HubMsg::SetWikiType(f) => {
            app.wiki_filter = f;
            reload_wiki(app, client, root, cache, area).await?;
        }
        HubMsg::SelectEntry(id) => {
            app.selected_entry_id = Some(id.clone());
            app.selected_entry_detail = fetch_entry_detail(client, root, cache, area, &id).await?;
        }
        HubMsg::EditEntryInTern(id) => {
            if let Some(detail) = fetch_entry_detail(client, root, cache, area, &id).await? {
                let abs = cfg
                    .area_root(&detail.entry.area)
                    .unwrap_or_else(|_| cfg.wiki_root.clone())
                    .join(&detail.entry.rel_path);
                match open_target_externally(&abs.to_string_lossy()) {
                    Ok(()) => app.notify(format!("Opened {}", detail.entry.rel_path), false),
                    Err(e) => app.notify(e, true),
                }
            }
        }
        HubMsg::OpenExternal(target) => {
            // If target is an OKF entry ID (no scheme and not a filesystem path), jump to it in Wiki!
            if !target.contains("://")
                && !target.starts_with('/')
                && !target.starts_with('~')
                && let Some(detail) = fetch_entry_detail(client, root, cache, area, &target).await?
            {
                app.tab = HubTab::Wiki;
                app.selected_entry_id = Some(detail.entry.id.clone());
                app.selected_entry_detail = Some(detail);
                return Ok(false);
            }
            match open_target_externally(&target) {
                Ok(()) => app.notify(format!("Opened {target}"), false),
                Err(e) => app.notify(e, true),
            }
        }
        HubMsg::FocusSearch => app.wiki_search_editing = true,
        HubMsg::ClearSearch => {
            app.wiki_search.clear();
            app.wiki_search_editing = false;
            reload_wiki(app, client, root, cache, area).await?;
        }
        HubMsg::SearchEdit(edit) => match edit {
            SearchEdit::Insert(text) => {
                app.wiki_search.push_str(&text);
                reload_wiki(app, client, root, cache, area).await?;
            }
            SearchEdit::Backspace => {
                app.wiki_search.pop();
                reload_wiki(app, client, root, cache, area).await?;
            }
            SearchEdit::Apply => {
                app.wiki_search_editing = false;
                reload_wiki(app, client, root, cache, area).await?;
            }
            SearchEdit::Cancel => {
                app.wiki_search_editing = false;
            }
        },
        HubMsg::SelectTriage(id) => app.selected_triage_id = Some(id),
        HubMsg::TriageAccept(id, schedule) => {
            let human_confirmed = !cfg.default_only && !crate::config::is_agent_env();
            match client
                .request_or_start(
                    &DaemonRequest::TriageAccept {
                        id,
                        schedule,
                        human_confirmed,
                    },
                    root,
                    cache,
                    area,
                )
                .await
            {
                Ok(v) => {
                    app.notify(v["summary"].as_str().unwrap_or("Accepted."), false);
                    reload_all(app, client, root, cache, area).await?;
                }
                Err(e) => app.notify(e.to_string(), true),
            }
        }
        HubMsg::TriageDismiss(id) => {
            let human_confirmed = !cfg.default_only && !crate::config::is_agent_env();
            match client
                .request_or_start(
                    &DaemonRequest::TriageDismiss {
                        id,
                        human_confirmed,
                    },
                    root,
                    cache,
                    area,
                )
                .await
            {
                Ok(v) => {
                    app.notify(v["summary"].as_str().unwrap_or("Dismissed."), false);
                    reload_all(app, client, root, cache, area).await?;
                }
                Err(e) => app.notify(e.to_string(), true),
            }
        }
        HubMsg::TriageRevisit(id, date) => match client
            .request_or_start(
                &DaemonRequest::TriageRevisit { id, date },
                root,
                cache,
                area,
            )
            .await
        {
            Ok(v) => {
                app.notify(v["summary"].as_str().unwrap_or("Revisit updated."), false);
                reload_all(app, client, root, cache, area).await?;
            }
            Err(e) => app.notify(e.to_string(), true),
        },
        HubMsg::MoveSelection(delta) => {
            move_selection(app, client, root, cache, area, delta).await?;
        }
    }
    Ok(false)
}

async fn move_selection(
    app: &mut HubApp,
    client: &DaemonClient,
    root: Option<&Path>,
    cache: Option<&Path>,
    area: &str,
    delta: i32,
) -> Result<()> {
    match app.tab {
        HubTab::Agenda => {
            let ids: Vec<String> = app.visible_tasks().iter().map(|t| t.id.clone()).collect();
            if let Some(next) = step_id(&ids, app.selected_task_id.as_deref(), delta) {
                app.selected_task_id = Some(next);
            }
        }
        HubTab::Review => {
            let mut ids = vec!["__all__".to_owned()];
            ids.extend(app.review_stats.decks.iter().map(|d| d.deck.clone()));
            let cur = app.selected_deck.as_deref().unwrap_or("__all__");
            if let Some(next) = step_id(&ids, Some(cur), delta) {
                app.selected_deck = if next == "__all__" { None } else { Some(next) };
            }
        }
        HubTab::Wiki => {
            let ids: Vec<String> = app.wiki_entries.iter().map(|e| e.id.clone()).collect();
            if let Some(next) = step_id(&ids, app.selected_entry_id.as_deref(), delta) {
                app.selected_entry_id = Some(next.clone());
                app.selected_entry_detail =
                    fetch_entry_detail(client, root, cache, area, &next).await?;
            }
        }
        HubTab::Triage => {
            let ids: Vec<String> = app
                .triage_items
                .iter()
                .map(|i| triage_item_id(i).to_owned())
                .collect();
            if let Some(next) = step_id(&ids, app.selected_triage_id.as_deref(), delta) {
                app.selected_triage_id = Some(next);
            }
        }
    }
    Ok(())
}

fn step_id(ids: &[String], current: Option<&str>, delta: i32) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    let idx = current
        .and_then(|c| ids.iter().position(|id| id == c))
        .unwrap_or(0) as isize;
    let next = (idx + delta as isize).clamp(0, (ids.len() - 1) as isize) as usize;
    ids.get(next).cloned()
}

async fn start_review_session(
    app: &mut HubApp,
    client: &DaemonClient,
    root: Option<&Path>,
    cache: Option<&Path>,
    area: &str,
    deck: Option<String>,
) -> Result<()> {
    let due_val = client
        .request_or_start(
            &DaemonRequest::CardList {
                deck: deck.clone(),
                due: true,
                new: false,
                proposed: false,
            },
            root,
            cache,
            area,
        )
        .await?;
    let mut rows: Vec<CardUnitRow> = serde_json::from_value(due_val)?;
    let new_val = client
        .request_or_start(
            &DaemonRequest::CardList {
                deck: deck.clone(),
                due: false,
                new: true,
                proposed: false,
            },
            root,
            cache,
            area,
        )
        .await?;
    let new_rows: Vec<CardUnitRow> = serde_json::from_value(new_val)?;
    rows.extend(new_rows);

    let queue: Vec<(String, String)> = rows.into_iter().map(|r| (r.card_id, r.unit_key)).collect();
    if queue.is_empty() {
        app.notify("No cards due in this deck.", false);
        app.review_mode = ReviewMode::Landing;
        return Ok(());
    }
    let first = fetch_card_detail(client, root, cache, area, &queue[0].0, &queue[0].1).await?;
    app.review_mode = ReviewMode::Session {
        deck,
        queue,
        index: 0,
        current: first.map(Box::new),
        revealed: false,
        show_hint: false,
        graded_counts: [0; 4],
        last_event_id: None,
    };
    Ok(())
}

async fn reload_all(
    app: &mut HubApp,
    client: &DaemonClient,
    root: Option<&Path>,
    cache: Option<&Path>,
    area: &str,
) -> Result<()> {
    reload_counts_and_review_stats(app, client, root, cache, area).await?;

    let agenda_val = client
        .request_or_start(&DaemonRequest::Agenda { date: None }, root, cache, area)
        .await?;
    app.agenda = serde_json::from_value(agenda_val)?;

    let tasks_val = client
        .request_or_start(
            &DaemonRequest::TaskList {
                filter: TaskFilter::default(),
            },
            root,
            cache,
            area,
        )
        .await?;
    app.all_open_tasks = serde_json::from_value(tasks_val)?;

    let triage_val = client
        .request_or_start(&DaemonRequest::TriageList, root, cache, area)
        .await?;
    app.triage_items = serde_json::from_value(triage_val)?;

    reload_wiki(app, client, root, cache, area).await?;
    app.ensure_valid_selections();
    Ok(())
}

async fn reload_counts_and_review_stats(
    app: &mut HubApp,
    client: &DaemonClient,
    root: Option<&Path>,
    cache: Option<&Path>,
    area: &str,
) -> Result<()> {
    let status_val = client
        .request_or_start(&DaemonRequest::Status, root, cache, area)
        .await?;
    app.counts = serde_json::from_value(status_val)?;

    let stats_val = client
        .request_or_start(&DaemonRequest::CardStats { deck: None }, root, cache, area)
        .await?;
    app.review_stats = serde_json::from_value(stats_val)?;
    Ok(())
}

async fn reload_wiki(
    app: &mut HubApp,
    client: &DaemonClient,
    root: Option<&Path>,
    cache: Option<&Path>,
    area: &str,
) -> Result<()> {
    let req = if app.wiki_search.trim().is_empty() {
        DaemonRequest::WikiList {
            entry_type: app.wiki_filter.as_type_filter(),
        }
    } else {
        DaemonRequest::WikiSearch {
            query: app.wiki_search.trim().to_owned(),
            entry_type: app.wiki_filter.as_type_filter(),
            limit: 100,
        }
    };
    let val = client.request_or_start(&req, root, cache, area).await?;
    app.wiki_entries = serde_json::from_value(val)?;
    app.ensure_valid_selections();
    app.selected_entry_detail = match &app.selected_entry_id {
        Some(id) => fetch_entry_detail(client, root, cache, area, id).await?,
        None => None,
    };
    Ok(())
}

async fn fetch_entry_detail(
    client: &DaemonClient,
    root: Option<&Path>,
    cache: Option<&Path>,
    area: &str,
    id: &str,
) -> Result<Option<EntryDetail>> {
    let val = client
        .request_or_start(
            &DaemonRequest::WikiShow { id: id.to_owned() },
            root,
            cache,
            area,
        )
        .await?;
    Ok(serde_json::from_value(val)?)
}

async fn fetch_card_detail(
    client: &DaemonClient,
    root: Option<&Path>,
    cache: Option<&Path>,
    area: &str,
    card_id: &str,
    unit_key: &str,
) -> Result<Option<CardUnitDetail>> {
    let val = client
        .request_or_start(
            &DaemonRequest::CardUnitDetail {
                card_id: card_id.to_owned(),
                unit_key: unit_key.to_owned(),
            },
            root,
            cache,
            area,
        )
        .await?;
    Ok(serde_json::from_value(val)?)
}

fn triage_item_id(item: &TriageItem) -> &str {
    match item {
        TriageItem::ProposedTask { task } => &task.id,
        TriageItem::ProposedCard { card_id, .. } => card_id,
        TriageItem::WikiDraft { id, .. } => id,
        TriageItem::WikiStale { id, .. } => id,
    }
}

fn format_task_plan(task: &Task, today: &str) -> String {
    let mut parts = Vec::new();
    if let Some(s) = &task.scheduled {
        let mut label = if s.as_str() < today {
            format!("since {s}")
        } else if s.as_str() == today {
            "today".into()
        } else {
            s.clone()
        };
        if let Some(tm) = &task.scheduled_time {
            label.push(' ');
            label.push_str(tm);
        }
        parts.push(label);
    }
    if let Some(d) = &task.deadline {
        let label = if d.as_str() == today {
            "due today".into()
        } else {
            format!("due {d}")
        };
        parts.push(label);
    }
    parts.join(" · ")
}

fn title_grade(g: Grade) -> &'static str {
    match g {
        Grade::Again => "Again",
        Grade::Hard => "Hard",
        Grade::Good => "Good",
        Grade::Easy => "Easy",
    }
}

fn is_closed(err: &TernError) -> bool {
    matches!(err, TernError::SurfaceClosed(_) | TernError::InputClosed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProposalState;

    fn key(name: &str) -> Key {
        Key {
            name: name.to_owned(),
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
            text: (name.chars().count() == 1).then(|| name.to_owned()),
        }
    }

    #[test]
    fn map_key_routes_global_tabs_and_review_session_grades() {
        let mut app = HubApp::new(HubTab::Agenda);
        assert!(matches!(
            map_key(&app, &key("2")),
            Some(HubMsg::Tab(HubTab::Review))
        ));
        assert!(matches!(map_key(&app, &key("?")), Some(HubMsg::ToggleKeys)));
        assert!(matches!(map_key(&app, &key("q")), Some(HubMsg::Quit)));

        // During an active review session, space reveals, and 1..=4 grade only after reveal.
        app.tab = HubTab::Review;
        app.review_mode = ReviewMode::Session {
            deck: Some("general".into()),
            queue: vec![("01J00000000000000000000001".into(), "basic".into())],
            index: 0,
            current: Some(Box::new(CardUnitDetail {
                card_id: "01J00000000000000000000001".into(),
                unit_key: "basic".into(),
                deck: "general".into(),
                file: "cards/general.yaml".into(),
                front: "Q".into(),
                back: "A".into(),
                content_hash: "sha256:abc".into(),
                hint: Some("H".into()),
                notes: None,
                source: None,
                locator: None,
                tags: Vec::new(),
                proposal: ProposalState::Active,
                suspended: false,
                schedule: fsrs::new_card(0),
                last_shown_hash: None,
                wording_changed: false,
            })),
            revealed: false,
            show_hint: false,
            graded_counts: [0; 4],
            last_event_id: None,
        };
        assert!(matches!(
            map_key(&app, &key("space")),
            Some(HubMsg::RevealCard)
        ));
        assert!(matches!(map_key(&app, &key("h")), Some(HubMsg::ToggleHint)));
        assert!(map_key(&app, &key("3")).is_none());

        if let ReviewMode::Session { revealed, .. } = &mut app.review_mode {
            *revealed = true;
        }
        assert!(matches!(
            map_key(&app, &key("3")),
            Some(HubMsg::GradeCard(Grade::Good))
        ));
        assert!(matches!(
            map_key(&app, &key("1")),
            Some(HubMsg::GradeCard(Grade::Again))
        ));
    }

    #[test]
    fn map_key_captures_typing_when_wiki_search_is_focused() {
        let mut app = HubApp::new(HubTab::Wiki);
        assert!(matches!(
            map_key(&app, &key("/")),
            Some(HubMsg::FocusSearch)
        ));
        app.wiki_search_editing = true;
        // 'q' should not quit while typing in the search bar!
        assert!(matches!(
            map_key(&app, &key("q")),
            Some(HubMsg::SearchEdit(SearchEdit::Insert(ref s))) if s == "q"
        ));
        assert!(matches!(
            map_key(&app, &key("escape")),
            Some(HubMsg::SearchEdit(SearchEdit::Cancel))
        ));
        assert!(matches!(
            map_key(&app, &key("enter")),
            Some(HubMsg::SearchEdit(SearchEdit::Apply))
        ));
    }

    #[test]
    fn hub_tabs_render_plain_text_without_panicking() {
        let cfg = AppConfig::load(Some(Path::new("/tmp/tessera-nonexistent-test")), None).unwrap();
        let now_ms = 1_700_000_000_000;
        for tab in HubTab::ALL {
            let mut app = HubApp::new(tab);
            for cols in [120, 60] {
                app.cols = cols;
                let text = app.view(&cfg, now_ms).plain(cols as usize);
                assert!(text.contains("Tessera"));
            }
        }
    }
}
