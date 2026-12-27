//! Scheduling waits: why an active issue currently needs no model inference.

use serde::{Deserialize, Serialize};

use super::TimestampMs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    /// A person has to answer, approve or decide.
    Human,
    /// CI or another required check has to finish.
    Checks,
    /// An automated or human code review has to finish.
    Review,
    /// Ready for the trusted merge workflow.
    Merge,
    /// A credential, quota, permission or resource has to change.
    ExternalDependency,
    /// The issue resumes at `wake_at`.
    ScheduledTime,
    /// Consecutive successful runs changed nothing.
    NoProgress,
    /// Consecutive model-backed runs failed without changing anything.
    RepeatedFailures,
    /// A configured run or token budget is used up.
    BudgetExhausted,
}

impl WaitReason {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Human => "Waiting for human feedback",
            Self::Checks => "Waiting for checks",
            Self::Merge => "Ready and awaiting merge",
            Self::Review => "Waiting for review",
            Self::ExternalDependency => "Waiting for an external dependency",
            Self::ScheduledTime => "Waiting for a scheduled time",
            Self::NoProgress => "Parked after runs without progress",
            Self::RepeatedFailures => "Parked after repeated failures",
            Self::BudgetExhausted => "Parked because the issue budget is used up",
        }
    }
}

/// A parked issue stays visible and tracked, and holds no worker slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueWait {
    pub reason: WaitReason,
    pub detail: String,
    pub since: TimestampMs,
    /// Tracker state the issue was parked in. Leaving it ends the wait.
    pub tracker_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_at: Option<TimestampMs>,
}

impl IssueWait {
    pub fn summary(&self) -> String {
        if self.detail.is_empty() {
            self.reason.label().to_owned()
        } else {
            format!("{}: {}", self.reason.label(), self.detail)
        }
    }
}

/// What a worker reported about why it stopped. Workers write this instead of
/// polling; the orchestrator owns the wait.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerDisposition {
    pub waiting_for: WaitReason,
    pub detail: String,
    pub wake_at: Option<TimestampMs>,
}

/// Durable token and run totals for one issue across conversations, worker
/// attempts and orchestrator restarts.
///
/// `input_tokens` includes `cache_read_tokens`, matching provider reporting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueUsage {
    pub model_runs: u64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalEventKind {
    /// A comment or review decision written by a person.
    HumanFeedback,
    /// A review finding from an automated reviewer.
    ReviewFinding,
    /// Any other comment from an automated account.
    BotComment,
    /// The issue title or description.
    IssueContent,
    ChecksPassed,
    ChecksFailed,
    PullRequestMerged,
    PullRequestClosed,
    PullRequestConflicting,
}

/// One externally observed fact. `id` must be stable across deliveries and
/// change only when the fact itself is revised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalEvent {
    pub id: String,
    pub kind: ExternalEventKind,
    /// When the fact was created or last revised, if the provider says so.
    pub at: Option<TimestampMs>,
    /// Written with the identity the worker itself uses.
    pub worker_identity: bool,
}

/// Whether OpenSymphony can see the facts that would end a wait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Watch {
    /// The provider could not be asked this time.
    #[default]
    Unknown,
    Watched,
    /// Asking again will not help until something is reconfigured or linked.
    Unwatchable(String),
}

impl Watch {
    /// Both facts are needed.
    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unwatchable(why), _) | (_, Self::Unwatchable(why)) => Self::Unwatchable(why),
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Watched, Self::Watched) => Self::Watched,
        }
    }

    /// Either fact is enough.
    pub fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Watched, _) | (_, Self::Watched) => Self::Watched,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Unwatchable(why), Self::Unwatchable(_)) => Self::Unwatchable(why),
        }
    }
}

/// One look at everything that may end an issue's wait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IssueObservation {
    pub events: Vec<ExternalEvent>,
    pub checks: Watch,
    pub reviews: Watch,
    /// Something could not be read this time, so an event missing here may
    /// still exist.
    pub partial: bool,
    /// Display-only description of the current provider state.
    pub pull_status: Option<String>,
    /// An explicit hold blocks automated PR work.
    pub held: bool,
}

/// Public provider telemetry. Credential values and upstream bodies never cross this boundary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderObservation {
    pub provider: String,
    pub repository: String,
    pub credential_source: String,
    pub authenticated: Option<bool>,
    pub status: String,
    pub last_success_at: Option<TimestampMs>,
    pub last_error: Option<String>,
    pub limit: Option<u64>,
    pub remaining: Option<u64>,
    pub reset_at: Option<TimestampMs>,
    pub next_attempt_at: Option<TimestampMs>,
    pub parked_tasks: usize,
}
