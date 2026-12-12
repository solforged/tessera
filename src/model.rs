//! Pure domain types for OKF knowledge entries, Sources, Tasks, Cards, and operational events.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::calendar::{Repeater, advance_repeat, validate_civil_date, validate_clock_time};
use crate::cloze::parse_cloze_units;
use crate::error::{Result, validation};
use crate::fsrs::{Grade, SchedulingState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    #[default]
    Active,
    Draft,
    Dismissed,
}

impl ProposalState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Draft => "draft",
            Self::Dismissed => "dismissed",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::Active
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Todo,
    Doing,
    Waiting,
    Done,
    Canceled,
}

impl TaskStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Waiting => "waiting",
            Self::Done => "done",
            Self::Canceled => "canceled",
        }
    }

    pub const fn is_open(self) -> bool {
        matches!(self, Self::Todo | Self::Doing | Self::Waiting)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    High,
    Medium,
    Low,
}

impl Priority {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    pub const fn rank(self) -> i32 {
        match self {
            Self::High => 1,
            Self::Medium => 2,
            Self::Low => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvestigationState {
    Active,
    Recurrent,
    Parked,
    Answered,
}

impl InvestigationState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Recurrent => "recurrent",
            Self::Parked => "parked",
            Self::Answered => "answered",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "active" => Some(Self::Active),
            "recurrent" => Some(Self::Recurrent),
            "parked" => Some(Self::Parked),
            "answered" => Some(Self::Answered),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrustTier {
    Unverified,
    MachineConfirmed,
    HumanReviewed,
}

impl TrustTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::MachineConfirmed => "machine-confirmed",
            Self::HumanReviewed => "human-reviewed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Staleness {
    Fresh,
    Stale,
    Malformed,
}

impl Staleness {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Stale => "stale",
            Self::Malformed => "malformed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SourceMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citation_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiEntry {
    pub id: String,
    pub area: String,
    pub rel_path: String,
    pub entry_type: String,
    pub title: String,
    pub description: String,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub status: String,
    pub tier: TrustTier,
    pub stale_after: Option<String>,
    pub staleness: Staleness,
    pub superseded_by: Option<String>,
    pub generated_by: Option<String>,
    pub generated_at: Option<String>,
    pub investigation_state: Option<InvestigationState>,
    pub source_meta: Option<SourceMeta>,
    /// Resolved bundle-relative target IDs from Markdown links in the body.
    pub links: Vec<String>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    /// Relative path to owning `tasks/*.yaml` file (not serialized into YAML item).
    #[serde(skip)]
    pub file: String,
    pub title: String,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "ProposalState::is_default")]
    pub proposal: ProposalState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeater>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

impl Task {
    pub fn validate(&self) -> Result<()> {
        validate_ulid(&self.id, "task id")?;
        if self.title.trim().is_empty() {
            return Err(validation("task title cannot be empty"));
        }
        for (date, time) in [
            (&self.scheduled, &self.scheduled_time),
            (&self.deadline, &self.deadline_time),
        ] {
            if let Some(d) = date {
                validate_civil_date(d)?;
            }
            if let Some(t) = time {
                if date.is_none() {
                    return Err(validation("task time requires its planning date"));
                }
                validate_clock_time(t)?;
            }
        }
        if self.warning_days.is_some() && self.deadline.is_none() {
            return Err(validation("task warning_days requires a deadline"));
        }
        if let Some(repeat) = &self.repeat {
            if self.scheduled.is_none() && self.deadline.is_none() {
                return Err(validation("recurrence requires a planning date"));
            }
            advance_repeat("0001-01-01", "0001-01-01", repeat)?;
        }
        match (self.status, self.completed_on.as_deref()) {
            (TaskStatus::Done, Some(date)) => validate_civil_date(date)?,
            (TaskStatus::Done, None) => {
                return Err(validation("done task requires completed_on date"));
            }
            (_, Some(_)) => {
                return Err(validation("non-done task cannot carry completed_on"));
            }
            (_, None) => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CardBody {
    Basic {
        front: String,
        back: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        bidirectional: bool,
    },
    Cloze {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    /// Relative path to owning `cards/*.yaml` file.
    #[serde(skip)]
    pub file: String,
    /// Deck label inherited from owning `cards/*.yaml` file (or filename stem).
    #[serde(skip)]
    pub deck: String,
    #[serde(flatten)]
    pub body: CardBody,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "ProposalState::is_default")]
    pub proposal: ProposalState,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suspended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedCardUnit {
    pub card_id: String,
    pub unit_key: String,
    pub front: String,
    pub back: String,
    pub content_hash: String,
}

impl Card {
    pub fn validate_and_derive(&self) -> Result<Vec<DerivedCardUnit>> {
        validate_ulid(&self.id, "card id")?;
        match &self.body {
            CardBody::Basic {
                front,
                back,
                bidirectional,
            } => {
                let f = front.trim();
                let b = back.trim();
                if f.is_empty() || b.is_empty() {
                    return Err(validation("basic card front and back cannot be empty"));
                }
                let mut units = vec![DerivedCardUnit {
                    card_id: self.id.clone(),
                    unit_key: "fwd".into(),
                    front: f.to_owned(),
                    back: b.to_owned(),
                    content_hash: hash_unit(f, b),
                }];
                if *bidirectional {
                    units.push(DerivedCardUnit {
                        card_id: self.id.clone(),
                        unit_key: "rev".into(),
                        front: b.to_owned(),
                        back: f.to_owned(),
                        content_hash: hash_unit(b, f),
                    });
                }
                Ok(units)
            }
            CardBody::Cloze { text } => {
                let parsed = parse_cloze_units(text)?;
                Ok(parsed
                    .into_iter()
                    .map(|u| {
                        let hash = hash_unit(&u.front, &u.back);
                        DerivedCardUnit {
                            card_id: self.id.clone(),
                            unit_key: u.key,
                            front: u.front,
                            back: u.back,
                            content_hash: hash,
                        }
                    })
                    .collect())
            }
        }
    }
}

pub fn hash_unit(front: &str, back: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(front.as_bytes());
    hasher.update([0]);
    hasher.update(back.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

pub fn validate_ulid(id: &str, label: &str) -> Result<()> {
    ulid::Ulid::from_string(id)
        .map(|_| ())
        .map_err(|_| validation(format!("{label} \"{id}\" is not a valid ULID")))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub id: String,
    pub at_ms: i64,
    pub host: String,
    pub actor: String,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    ReviewGrade {
        card_id: String,
        unit_key: String,
        grade: Grade,
        shown_hash: String,
        scheduler: String,
    },
    ReviewReset {
        card_id: String,
        unit_key: String,
    },
    ReviewUndo {
        target_event_id: String,
    },
    TaskComplete {
        task_id: String,
        completed_on: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev_scheduled: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev_deadline: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_scheduled: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_deadline: Option<String>,
    },
    TaskCompleteUndo {
        target_event_id: String,
    },
    WorkStart {
        session_id: String,
        task_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    WorkStop {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    WorkNote {
        session_id: String,
        note: String,
    },
    WorkReverse {
        session_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterializedCardUnit {
    pub card_id: String,
    pub unit_key: String,
    pub deck: String,
    pub file: String,
    pub front: String,
    pub back: String,
    pub content_hash: String,
    pub hint: Option<String>,
    pub notes: Option<String>,
    pub source: Option<String>,
    pub locator: Option<String>,
    pub tags: Vec<String>,
    pub proposal: ProposalState,
    pub suspended: bool,
    pub schedule: SchedulingState,
    pub last_shown_hash: Option<String>,
    pub wording_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkSession {
    pub session_id: String,
    pub task_id: String,
    pub started_at_ms: i64,
    pub ended_at_ms: Option<i64>,
    pub note: Option<String>,
    pub reversed: bool,
    pub host: String,
    /// True when multiple hosts synced concurrent unclosed `work_start` events.
    pub conflict_unclosed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskOccurrence {
    pub event_id: String,
    pub task_id: String,
    pub at_ms: i64,
    pub completed_on: String,
    pub prev_scheduled: Option<String>,
    pub prev_deadline: Option<String>,
    pub next_scheduled: Option<String>,
    pub next_deadline: Option<String>,
    pub undone: bool,
}
