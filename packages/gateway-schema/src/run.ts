import type { HarnessRunCapability } from "./capability.js";
import type { PageCursor } from "./cursor.js";
import type { SchemaVersion } from "./version.js";

export type RunStatus =
  | "unclaimed"
  | "claimed"
  | "running"
  | "retry_queued"
  | "released";

export type ReleaseReason =
  | "completed"
  | "tracker_inactive"
  | "tracker_terminal"
  | "cancelled"
  | "cancel_failed"
  | "retry_exhausted";

/** Operational phase observed by the client for a long-running run. */
export type RunPhase =
  | "active"
  | "quiet"
  | "degraded"
  | "stalled"
  | "retry_queued"
  | "cancelled"
  | "detached"
  | "completed";

/** Stream-level liveness classification. */
export type RunStreamLiveness =
  | "healthy"
  | "stale"
  | "dead"
  | "detached"
  | "degraded"
  | "stalled";

/** Progress event emitted during a long-running run. */
export interface RunProgress {
  sequence: number;
  event_id: string;
  happened_at: string;
  kind: string;
  summary: string;
}

/** Compact snapshot of the current run liveness surface. */
export interface RunLivenessEnvelope {
  phase: RunPhase;
  stream: RunStreamLiveness;
  latest_progress?: RunProgress | null;
  harness_acknowledged?: boolean;
  cancel_failed?: boolean;
  detached?: boolean;
}

/** Details of a harness/scheduler disagreement. */
export interface HarnessSchedulerDisagreement {
  scheduler_status: RunStatus;
  harness_status: string;
  detected_at: string;
  resolution_path: string;
}

/** Diagnostic hints surfaced when multiple subsystems disagree. */
export interface RunDiagnostics {
  harness_scheduler_disagreement?: HarnessSchedulerDisagreement | null;
  /** True while a cancel/force-stop request is pending acknowledgement. */
  cancel_requested?: boolean;
  /** True when the harness acknowledged a cancel/force-stop request. */
  cancel_acknowledged?: boolean;
  /** True when a cancel/force-stop request was not acknowledged. */
  cancel_failed?: boolean;
  /** True when a cancel/force-stop request timed out before acknowledgement. */
  cancel_timed_out?: boolean;
  /** Machine-readable cancel reason supplied by the orchestrator. */
  cancel_reason?: string | null;
}

/** Actions the client may safely invoke in the current run state. */
export interface SafeActions {
  retry: boolean;
  cancel: boolean;
  rehydrate: boolean;
  detach: boolean;
}

/** Lifecycle state of a run from the orchestrator's perspective. */
export type RunLifecycleState =
  | "eligible"
  | "queued"
  | "claimed"
  | "running"
  | "paused"
  | "releasing"
  | "completed"
  | "failed"
  | "canceled"
  | "retry_exhausted"
  // Idle in the control plane but parked in a non-active tracker state
  // (e.g. a recovered workspace waiting in Backlog/Triage): not dispatchable
  // until its tracker state becomes active.
  | "backlog";

/** Action a client may dispatch on a run. */
export type RunAction =
  | "retry"
  | "cancel"
  | "pause"
  | "resume"
  | "rehydrate"
  | "detach"
  | "comment"
  | "create_followup"
  | "open_workspace"
  | "debug";

/** Provider speed tier, ordered by cost. */
export type ServiceTier = "standard" | "fast" | "ultrafast";

/** What a run asked the provider for and what the harness confirmed. */
export interface ExecutionProfile {
  requested_model?: string;
  effective_model?: string;
  requested_service_tier: ServiceTier;
  effective_service_tier: ServiceTier;
  /** Which setting selected the requested tier. */
  service_tier_source: string;
  reasoning_effort?: string;
}

/** Why an active issue is parked without model inference. */
export interface IssueWait {
  reason:
    | "human"
    | "checks"
    | "merge"
    | "review"
    | "external_dependency"
    | "scheduled_time"
    | "no_progress"
    | "repeated_failures"
    | "budget_exhausted";
  detail: string;
  /** Unix time in milliseconds. */
  since: number;
  tracker_state: string;
  /** Unix time in milliseconds. */
  wake_at?: number;
}

/** Durable totals across every run of an issue. Input includes cache reads. */
export interface IssueUsage {
  model_runs: number;
  input_tokens: number;
  cache_read_tokens: number;
  output_tokens: number;
  total_tokens: number;
}

/** Run detail exposed by the gateway. */
export interface RunDetail {
  harness_capability?: HarnessRunCapability;
  execution_profile?: ExecutionProfile;
  wait?: IssueWait;
  issue_usage?: IssueUsage;
  schema_version: SchemaVersion;
  run_id: string;
  issue_id: string;
  issue_identifier: string;
  worker_id: string;
  status: RunStatus;
  /** Lifecycle state of the run from the orchestrator's perspective. */
  lifecycle_state?: RunLifecycleState;
  claimed_at: string;
  started_at?: string;
  finished_at?: string;
  release_reason?: ReleaseReason;
  turn_count: number;
  /** Configured turn budget. A value of 0 means the budget is unknown. */
  max_turns: number;
  retry_attempt?: number;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  /**
   * Elapsed runtime in whole seconds. A value of 0 means runtime is unknown
   * unless the run is actively running and has a start timestamp.
   */
  runtime_seconds: number;
  conversation_id?: string;
  /** Logical workspace identifier for hosted mode. */
  workspace_id?: string;
  /** Local filesystem path (absent in hosted mode). */
  workspace_path?: string;
  /** Git branch associated with the issue workspace, when known. */
  branch_name?: string;
  /** Pull request URL associated with the issue workspace, when known. */
  pr_url?: string;
  /** Harness type (e.g. "openhands", "codex_app_server"). */
  harness_type?: string;
  /**
   * Full Codex thread id for Codex-app-server runs, so the desktop can open
   * the `codex://threads/<id>` deep link directly. Absent for OpenHands.
   */
  codex_thread_id?: string;
  /** Brief human-readable summary of the run. */
  summary?: string;
  /** Blocker description when the run is blocked. */
  blocker?: string;
  error?: string;
  /** Actions the client may perform on this run, regardless of safety state. */
  allowed_actions?: RunAction[];
  /** Liveness envelope describing the phase, stream health, and latest progress. */
  liveness?: RunLivenessEnvelope | null;
  /** Diagnostic hints surfaced when multiple subsystems disagree. */
  diagnostics?: RunDiagnostics | null;
  /** Actions the client may safely invoke in the current state. */
  safe_actions?: SafeActions | null;
  /** True when the harness session has been detached from the run. */
  detached?: boolean;
  /** True when the harness acknowledged a cancel/force-stop request. */
  cancel_acknowledged?: boolean;
  /** True when a cancel/force-stop request was not acknowledged. */
  cancel_failed?: boolean;
  /** True while a cancel/force-stop request is pending acknowledgement. */
  cancel_requested?: boolean;
  /** True when a cancel/force-stop request timed out before acknowledgement. */
  cancel_timed_out?: boolean;
  /** Machine-readable cancel reason supplied by the orchestrator. */
  cancel_reason?: string | null;
  /** Sanitized multi-repository and parent lifecycle facts. */
  operator?: RunOperatorSnapshot | null;
}

export interface RunOperatorSnapshot {
  routing_mode?: string | null;
  active_project_set: string[];
  linear_project?: string | null;
  binding_status?: string | null;
  parent?: RunParentSnapshot | null;
  repository?: RunRepositorySnapshot | null;
  leases: RunLeaseSnapshot[];
  repairs: RunRepairSnapshot[];
  memory?: RunMemorySnapshot | null;
  containment?: RunContainmentSnapshot | null;
  provider?: RunProviderSnapshot | null;
  verification?: RunVerificationSnapshot | null;
  cleanup?: RunCleanupSnapshot | null;
}

export interface RunRepositorySnapshot {
  canonical_id: string;
  display_alias: string;
  safe_remote_fingerprint?: string | null;
  config_generation?: string | null;
  inventory_generation?: string | null;
  checkout_generation?: string | null;
  target_branch?: string | null;
  target_commit?: string | null;
  instruction_source?: string | null;
  instruction_hash?: string | null;
}

export interface RunParentSnapshot {
  parent_id: string;
  state?: string | null;
  hierarchy_generation?: number | null;
  blocked_reason?: string | null;
  descendant_repositories: string[];
  checkout_handles: string[];
}

export interface RunLeaseSnapshot {
  owner_id: string;
  owner_kind: string;
  repository_id: string;
  checkout_generation: string;
}

export interface RunRepairSnapshot {
  id: string;
  repository_id?: string | null;
  status: string;
  pull_request_url?: string | null;
  target_commit?: string | null;
  instruction_hash?: string | null;
}

export interface RunMemorySnapshot {
  scope: string;
  source_freshness?: string | null;
  degraded: boolean;
  overlay_provenance?: string | null;
}

export interface RunContainmentSnapshot {
  requested_scope?: string | null;
  effective_containment: string;
}

export interface RunProviderSnapshot {
  provider: string;
  step: string;
  status: string;
}

export interface RunVerificationSnapshot {
  attempts: number;
  status: string;
  final_evidence?: string | null;
}

export interface RunCleanupSnapshot {
  status: string;
  blockers: string[];
  retry_count: number;
}

/** Paged run events. */
export interface RunEventPage {
  schema_version: SchemaVersion;
  run_id: string;
  next_cursor?: PageCursor;
  events: RunEvent[];
}

export interface RunEvent {
  sequence: number;
  event_id: string;
  happened_at: string;
  kind: string;
  summary: string;
  payload?: unknown;
  raw_payload?: unknown;
}

/** Kind of change for a single file. */
export type FileChangeKind = "created" | "modified" | "removed";

/** Single changed-file entry for `/api/v1/runs/{run_id}/files`. */
export interface ChangedFileEntry {
  /** Workspace-relative path (never a raw absolute local path). */
  path: string;
  change_kind: FileChangeKind;
  lines_added: number;
  lines_removed: number;
  size_bytes?: number;
}

/** Single line inside a diff hunk. */
export type DiffLine =
  | { type: "context"; line: string }
  | { type: "addition"; line: string }
  | { type: "deletion"; line: string };

/** A contiguous hunk inside a unified diff. */
export interface DiffHunk {
  /** Path of the file this hunk belongs to, relative to the workspace root. */
  file_path: string;
  header: string;
  start_line: number;
  old_line_count: number;
  new_line_count: number;
  lines: DiffLine[];
}

/** Paged diff response for `/api/v1/runs/{run_id}/diffs`. */
export interface FileDiffPage {
  schema_version: SchemaVersion;
  run_id: string;
  file_path: string;
  next_cursor?: PageCursor;
  hunks: DiffHunk[];
  total_lines_added: number;
  total_lines_removed: number;
}
