use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{cursor::PageCursor, version::SchemaVersion};

/// Run lifecycle states that reflect the full lifecycle including eligibility
/// and workspace state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunLifecycleState {
    Eligible,
    Queued,
    Claimed,
    Running,
    Paused,
    Releasing,
    Completed,
    Failed,
    Canceled,
    RetryExhausted,
    /// The issue is idle in the control plane but its tracker state is not a
    /// configured active state (e.g. a recovered workspace parked in Backlog
    /// or Triage). It is not dispatchable until the tracker state becomes
    /// active, so it is reported as backlog rather than eligible.
    Backlog,
}

/// Run detail exposed by `/api/v1/runs/{run_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunDetail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_capability:
        Option<crate::opensymphony_gateway_schema::capability::HarnessRunCapability>,
    /// Model, service tier and effort of the latest run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_profile: Option<Box<crate::opensymphony_domain::ExecutionProfile>>,
    /// Why the issue is parked without model inference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<crate::opensymphony_domain::IssueWait>,
    /// Durable totals across every run of the issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_usage: Option<crate::opensymphony_domain::IssueUsage>,
    pub schema_version: SchemaVersion,
    pub run_id: String,
    pub issue_id: String,
    pub issue_identifier: String,
    pub worker_id: String,
    pub status: RunStatus,
    pub lifecycle_state: RunLifecycleState,
    pub claimed_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub release_reason: Option<ReleaseReason>,
    pub turn_count: u32,
    /// Configured turn budget. A value of 0 means the budget is unknown.
    pub max_turns: u32,
    pub retry_attempt: Option<u32>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    /// Elapsed runtime in whole seconds. A value of 0 means runtime is unknown
    /// unless the run is actively running and has a start timestamp.
    pub runtime_seconds: u64,
    pub conversation_id: Option<String>,
    /// Logical workspace identifier for hosted mode.
    pub workspace_id: Option<String>,
    /// Local filesystem path (absent in hosted mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    /// Git branch associated with the issue workspace, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    /// Pull request URL associated with the issue workspace, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// Harness type (e.g. "openhands", "codex_app_server").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_type: Option<String>,
    /// Full Codex thread id for Codex-app-server runs, so the desktop can open
    /// the `codex://threads/<id>` deep link directly. Absent for OpenHands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_thread_id: Option<String>,
    /// Brief human-readable summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Blocker description when the run is blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<String>,
    /// Current durable hierarchy generation, when this run is a parent whose
    /// child scope is versioned. Clients must send this value with `replan`
    /// actions so stale operator views cannot clear a newer fence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy_generation: Option<u64>,
    pub error: Option<String>,
    /// Actions the client may perform on this run.
    #[serde(default)]
    pub allowed_actions: Vec<RunAction>,
    /// Liveness envelope describing the phase, stream health, and latest progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liveness: Option<RunLivenessEnvelope>,
    /// Diagnostic hints surfaced when multiple subsystems disagree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<RunDiagnostics>,
    /// Actions the client may safely invoke in the current state.
    #[serde(default)]
    pub safe_actions: SafeActions,
    /// True when the harness session has been detached from the run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
    /// True when the harness acknowledged a cancel/force-stop request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_acknowledged: bool,
    /// True when a cancel/force-stop request was not acknowledged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_failed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_requested: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_timed_out: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_reason: Option<String>,
    /// Sanitized repository and parent lifecycle facts. Absent facts remain
    /// absent instead of being inferred by clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<RunOperatorSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunOperatorSnapshot {
    pub routing_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_project_set: Vec<String>,
    pub linear_project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_status: Option<String>,
    pub parent: Option<RunParentSnapshot>,
    pub repository: Option<RunRepositorySnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leases: Vec<RunLeaseSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<RunRepairSnapshot>,
    pub memory: Option<RunMemorySnapshot>,
    pub containment: Option<RunContainmentSnapshot>,
    pub provider: Option<RunProviderSnapshot>,
    pub verification: Option<RunVerificationSnapshot>,
    pub cleanup: Option<RunCleanupSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRepositorySnapshot {
    pub canonical_id: String,
    pub display_alias: String,
    pub safe_remote_fingerprint: Option<String>,
    pub config_generation: Option<String>,
    pub inventory_generation: Option<String>,
    pub checkout_generation: Option<String>,
    pub target_branch: Option<String>,
    pub target_commit: Option<String>,
    pub instruction_source: Option<String>,
    pub instruction_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunParentSnapshot {
    pub parent_id: String,
    pub state: Option<String>,
    pub hierarchy_generation: Option<u64>,
    pub blocked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub descendant_repositories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkout_handles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunLeaseSnapshot {
    pub owner_id: String,
    pub owner_kind: String,
    pub repository_id: String,
    pub checkout_generation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRepairSnapshot {
    pub id: String,
    pub repository_id: Option<String>,
    pub status: String,
    pub pull_request_url: Option<String>,
    pub target_commit: Option<String>,
    pub instruction_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunMemorySnapshot {
    pub scope: String,
    pub source_freshness: Option<String>,
    pub degraded: bool,
    pub overlay_provenance: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunContainmentSnapshot {
    pub requested_scope: Option<String>,
    pub effective_containment: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunProviderSnapshot {
    pub provider: String,
    pub step: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunVerificationSnapshot {
    pub attempts: u32,
    pub status: String,
    pub final_evidence: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCleanupSnapshot {
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<String>,
    pub retry_count: u32,
}

/// Action a client may dispatch on a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunAction {
    Retry,
    Replan,
    Cancel,
    Pause,
    Resume,
    Rehydrate,
    Detach,
    Comment,
    CreateFollowup,
    OpenWorkspace,
    Debug,
}

/// Operational phase observed by the client for a long-running run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    Active,
    Quiet,
    Degraded,
    Stalled,
    RetryQueued,
    Cancelled,
    Detached,
    Completed,
}

/// Stream-level liveness classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStreamLiveness {
    Healthy,
    Stale,
    Dead,
    Detached,
    Degraded,
    Stalled,
}

/// Compact snapshot of the current run liveness surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunLivenessEnvelope {
    pub phase: RunPhase,
    pub stream: RunStreamLiveness,
    pub latest_progress: Option<RunProgress>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub harness_acknowledged: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_failed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
}

/// Progress event emitted during a long-running run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunProgress {
    pub sequence: u64,
    pub event_id: String,
    pub happened_at: DateTime<Utc>,
    pub kind: String,
    pub summary: String,
}

/// Diagnostic hints for operator-facing tooling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunDiagnostics {
    /// True when the scheduler reports retry queued but the harness session
    /// still appears active for the same issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_scheduler_disagreement: Option<HarnessSchedulerDisagreement>,
    /// True when the harness acknowledged a cancel/force-stop request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_acknowledged: bool,
    /// True when a cancel/force-stop request was not acknowledged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_failed: bool,
    /// True while a cancel/force-stop request is pending acknowledgement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_requested: bool,
    /// True when a cancel/force-stop request timed out before acknowledgement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_timed_out: bool,
    /// Machine-readable cancel reason supplied by the orchestrator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_reason: Option<String>,
}

/// Details of a harness/scheduler disagreement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessSchedulerDisagreement {
    pub scheduler_status: RunStatus,
    pub harness_status: String,
    pub detected_at: DateTime<Utc>,
    pub resolution_path: String,
}

/// Actions the client may safely invoke in the current run state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafeActions {
    #[serde(default)]
    pub retry: bool,
    #[serde(default)]
    pub cancel: bool,
    #[serde(default)]
    pub rehydrate: bool,
    #[serde(default)]
    pub detach: bool,
    /// True when the parent is fenced by `HierarchyChanged` and can accept a
    /// generation-checked replan action.
    #[serde(default)]
    pub replan: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Unclaimed,
    Claimed,
    Running,
    Paused,
    RetryQueued,
    Released,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseReason {
    Completed,
    TrackerInactive,
    TrackerTerminal,
    Cancelled,
    CancelFailed,
    RetryExhausted,
}

/// Paged run events for `/api/v1/runs/{run_id}/events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEventPage {
    pub schema_version: SchemaVersion,
    pub run_id: String,
    pub next_cursor: Option<PageCursor>,
    pub events: Vec<RunEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEvent {
    pub sequence: u64,
    pub event_id: String,
    pub happened_at: DateTime<Utc>,
    pub kind: String,
    pub summary: String,
    /// Typed payload when the kind is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
    /// Original raw payload for forward compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_payload: Option<serde_json::Value>,
}

/// File change kind inside a changed-files entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Created,
    Modified,
    Removed,
}

/// Single changed-file entry for `/api/v1/runs/{run_id}/files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFileEntry {
    /// Workspace-relative path (never a raw absolute local path).
    pub path: String,
    pub change_kind: FileChangeKind,
    pub lines_added: u32,
    pub lines_removed: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

/// Paged changed-files response for `/api/v1/runs/{run_id}/files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunFilesPage {
    pub schema_version: SchemaVersion,
    pub run_id: String,
    pub next_cursor: Option<PageCursor>,
    pub files: Vec<ChangedFileEntry>,
}

/// Single line inside a diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiffLine {
    Context { line: String },
    Addition { line: String },
    Deletion { line: String },
}

/// A contiguous hunk inside a unified diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    /// Path of the file this hunk belongs to, relative to the workspace root.
    pub file_path: String,
    pub header: String,
    pub start_line: u32,
    pub old_line_count: u32,
    pub new_line_count: u32,
    pub lines: Vec<DiffLine>,
}

/// Paged diff response for `/api/v1/runs/{run_id}/diffs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiffPage {
    pub schema_version: SchemaVersion,
    pub run_id: String,
    pub file_path: String,
    pub next_cursor: Option<PageCursor>,
    pub hunks: Vec<DiffHunk>,
    pub total_lines_added: u32,
    pub total_lines_removed: u32,
}
