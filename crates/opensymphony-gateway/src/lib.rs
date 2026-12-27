use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    ffi::OsStr,
    path::{Path as StdPath, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(test)]
use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use serde_json::json;

use async_stream::stream;
use async_trait::async_trait;
use axum::{
    Json, Router,
    body::Body,
    extract::{
        Path as AxumPath, Query, State,
        ws::{Message, WebSocket},
    },
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use tokio::process::Command as TokioCommand;
use tokio::{net::TcpListener, sync::broadcast, task::JoinHandle};
use tokio_util::io::ReaderStream;

use crate::opensymphony_domain::{
    EventStream, InMemoryEventJournal, RepositoryBindingOutcome, StreamBroker, TerminalLogStore,
    TimelineBuilder, TrackerIssue, TrackerIssueStateKind, belongs_to_run,
};
use crate::opensymphony_gateway_schema::{
    cursor::StreamCursor,
    envelope::{EntityKind, EntityRef},
    event_journal::{EventKind, EventPage, EventRecord, JournalError, StreamError},
    terminal::TerminalSnapshot,
    timeline::{
        RunLogEntry, RunLogPage, TerminalJumpResult, TerminalSearchMatch, TerminalSearchResult,
    },
};
use crate::opensymphony_memory::{
    CodeGraphProjectionError, CodeGraphSnapshotOptions, DEFAULT_AST_MAX_FILE_BYTES,
    DEFAULT_MEMORY_GRAPH_BUNDLE_ID, MemoryConfig, MemoryError, MemoryGraphAccess,
    MemoryGraphCommunityOptions, MemoryGraphProjectionError, code_file_outline_from_source,
    code_file_outline_from_workspace, code_graph_diff_overlay, code_graph_index_report,
    code_graph_repos, code_graph_snapshot, code_graph_symbol_detail, code_graph_updated_event,
    code_graph_workspace_diff_overlay, code_graph_workspace_snapshot, code_index_branch,
    code_index_repository_is_git, code_index_target, index_code_repository_at,
    index_code_repository_at_current_target, memory_completed_task_rows, memory_concept_detail,
    memory_graph_bundles, memory_graph_communities_with_options,
    memory_graph_search as search_memory_graph, memory_graph_snapshot_with_options,
};

pub mod action_handler;
pub mod task_graph_mutations;
use action_handler::ActionHandler;
// Re-export the task-graph mutation types at the gateway crate level so
// integration tests and host wiring can use them via
// `opensymphony::opensymphony_gateway::TaskGraphMilestoneRequest` etc.
pub use task_graph_mutations::{
    IssueOp, LinearClientMutationAdapter, LinearMutationClient, MilestoneOp, MutationError,
    MutationOp, SubIssueOp, TaskGraphEvidenceRequest, TaskGraphEvidenceResponse,
    TaskGraphIssueRequest, TaskGraphIssueResponse, TaskGraphMilestoneRequest,
    TaskGraphMilestoneResponse, TaskGraphMutationState, TaskGraphRelationRequest,
    TaskGraphRelationResponse, TaskGraphSubIssueRequest, TaskGraphSubIssueResponse,
    append_mutation_event, append_mutation_event_with_op, entity_kind_for, task_graph_router,
};

pub use crate::opensymphony_control::SnapshotStore;
pub use crate::opensymphony_domain::{
    ControlPlaneAgentServerStatus, ControlPlaneDaemonSnapshot, ControlPlaneDaemonState,
    ControlPlaneDaemonStatus, ControlPlaneFileChange, ControlPlaneFileChangeKind,
    ControlPlaneIssueRuntimeState, ControlPlaneIssueSnapshot, ControlPlaneMetricsSnapshot,
    ControlPlaneRecentEvent, ControlPlaneRecentEventKind, ControlPlaneWorkerOutcome,
    InMemoryEventJournal as DomainInMemoryEventJournal, ReleaseReason as DomainReleaseReason,
    SnapshotEnvelope, StreamBroker as DomainStreamBroker,
};
pub use crate::opensymphony_gateway_schema::{
    action::{
        ActionDispatch, ActionKind, ActionReceipt, ActionStatus, ActionTarget, ExpectedFollowup,
        PermissionResult,
    },
    approval::ApprovalRequest,
    capability::{
        AuthMode, FeatureCapability, GatewayCapabilities, HarnessCapability, TransportCapability,
    },
    code_graph::{
        CodeDiffOverlay, CodeFileOutline, CodeGraphAggregate, CodeGraphMode, CodeGraphSnapshot,
        CodeGraphTruncation, CodeIndexReport, CodeRepoList, CodeSymbolDetail,
    },
    cursor::PageCursor,
    event_journal::EventActor,
    event_journal::{EventPage as GatewayEventPage, JournalError as EventJournalError},
    memory_graph::{
        MemoryBundleList, MemoryCommunityList, MemoryCompletedTask, MemoryCompletedTaskPage,
        MemoryCompletedTaskSource, MemoryConceptDetail, MemoryGraphSnapshot,
        MemoryGraphUpdatedEvent, MemorySearchResponse, MemoryTaskPullRequest,
    },
    model_settings::{
        CodexCliProbe, CodexLocalReadiness, CredentialStatusResponse, ModelSettingsResponse,
        ProbeCommandResult,
    },
    run::{
        ChangedFileEntry, DiffHunk, DiffLine, FileChangeKind, FileDiffPage, ReleaseReason,
        RunAction, RunCleanupSnapshot, RunContainmentSnapshot, RunDetail, RunDiagnostics, RunEvent,
        RunEventPage, RunFilesPage, RunLeaseSnapshot, RunLifecycleState, RunLivenessEnvelope,
        RunMemorySnapshot, RunOperatorSnapshot, RunParentSnapshot, RunPhase, RunProgress,
        RunProviderSnapshot, RunRepairSnapshot, RunRepositorySnapshot, RunStatus,
        RunStreamLiveness, RunVerificationSnapshot, SafeActions,
    },
    snapshot::{
        DashboardSnapshot, GatewayHealth, GatewayMetrics, ProjectDetail, ProjectIssueSummary,
        ProjectIssuesPage, ProjectList, ProjectMilestoneSummary, ProjectSummary, SnapshotEventKind,
        SnapshotEventSummary,
    },
    task_graph::{DiffSummary, TaskGraphRuntimeOverlay, TaskGraphSnapshot, TaskGraphStateCategory},
    validation::{RunValidationSummary, ValidationStatus},
    version::{GATEWAY_SCHEMA_VERSION, SchemaVersion},
};

const GATEWAY_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
const CONTROL_PLANE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
const GATEWAY_JOURNAL_CAPACITY: usize = 10_000;
const GATEWAY_SUBSCRIBER_CAPACITY: usize = 256;
const GATEWAY_EVENT_PAGE_LIMIT: usize = 100;
const GATEWAY_WS_INIT_TIMEOUT: Duration = Duration::from_secs(10);
const CODEX_READINESS_CACHE_TTL: Duration = Duration::from_secs(30);
const CODEX_READINESS_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const CODEX_CLI_COMMAND: &str = "codex";
const PR_URL_CACHE_TTL: Duration = Duration::from_secs(60);
const PR_URL_MISS_TTL: Duration = Duration::from_secs(5);
const PR_URL_COMMAND: &str = "gh";

#[async_trait]
pub trait LinearTaskGraphClient: Send + Sync + 'static {
    async fn issues_by_identifiers(
        &self,
        identifiers: &[String],
    ) -> Result<Vec<TrackerIssue>, String>;

    /// The requested identifiers plus every backlog-state issue in the
    /// project, from one scan. Defaults to the plain identifier lookup so
    /// fakes without backlog data keep working unchanged.
    async fn task_graph_issues(&self, identifiers: &[String]) -> Result<Vec<TrackerIssue>, String> {
        self.issues_by_identifiers(identifiers).await
    }
}

#[async_trait]
impl LinearTaskGraphClient for crate::opensymphony_linear::LinearClient {
    async fn issues_by_identifiers(
        &self,
        identifiers: &[String],
    ) -> Result<Vec<TrackerIssue>, String> {
        self.project_issues_by_identifiers(identifiers)
            .await
            .map_err(|error| error.to_string())
    }

    async fn task_graph_issues(&self, identifiers: &[String]) -> Result<Vec<TrackerIssue>, String> {
        self.project_task_graph_issues(identifiers)
            .await
            .map_err(|error| error.to_string())
    }
}

// Only concurrent identical reads on this tracker client share a scan.
// The last reader drops the result. Mutations and profile changes cannot
// reuse a TTL cache containing stale project data.
type TaskScan = tokio::sync::OnceCell<Result<Vec<TrackerIssue>, String>>;
struct SharedTaskGraphClient {
    inner: Arc<dyn LinearTaskGraphClient>,
    scans: Mutex<HashMap<Vec<String>, std::sync::Weak<TaskScan>>>,
}
#[async_trait]
impl LinearTaskGraphClient for SharedTaskGraphClient {
    async fn issues_by_identifiers(&self, ids: &[String]) -> Result<Vec<TrackerIssue>, String> {
        self.inner.issues_by_identifiers(ids).await
    }
    async fn task_graph_issues(&self, ids: &[String]) -> Result<Vec<TrackerIssue>, String> {
        let scan = {
            let mut scans = self
                .scans
                .lock()
                .map_err(|_| "task scan unavailable".to_string())?;
            scans.retain(|_, slot| slot.strong_count() > 0);
            let slot = scans.entry(ids.to_vec()).or_default();
            slot.upgrade().unwrap_or_else(|| {
                let scan = Arc::new(TaskScan::new());
                *slot = Arc::downgrade(&scan);
                scan
            })
        };
        scan.get_or_init(|| self.inner.task_graph_issues(ids))
            .await
            .clone()
    }
}

fn stream_error_from_journal_error(err: &JournalError, cursor_sequence: u64) -> StreamError {
    match err {
        JournalError::InvalidCursor { .. } => StreamError::cursor_not_found(cursor_sequence),
        JournalError::PartitionNotFound { partition } => {
            StreamError::disconnected(format!("Partition not found: {partition}"))
        }
        JournalError::Backpressure { .. } => StreamError::backpressure(),
        JournalError::NotFound { event_id } => {
            StreamError::disconnected(format!("Event not found: {event_id}"))
        }
    }
}

fn serialize_stream_error(err: &StreamError) -> String {
    serde_json::to_string(err).expect("serialization of derived Serialize type should never fail")
}

fn ws_error_frame(err: &StreamError) -> String {
    format!("__error__ {}", serialize_stream_error(err))
}

fn ws_event_frame(event: &EventRecord) -> Result<String, serde_json::Error> {
    serde_json::to_string(event).map(|json| format!("__event__ {json}"))
}

async fn send_ws_frame(socket: &mut WebSocket, frame: String) -> Result<(), axum::Error> {
    socket.send(Message::Text(frame.into())).await
}

async fn send_ws_stream_error(
    socket: &mut WebSocket,
    err: &StreamError,
) -> Result<(), axum::Error> {
    send_ws_frame(socket, ws_error_frame(err)).await
}

async fn send_ws_server_error(
    socket: &mut WebSocket,
    message: &'static str,
) -> Result<(), axum::Error> {
    let err = StreamError::server_error(message);
    send_ws_stream_error(socket, &err).await
}

#[derive(Debug, Clone, Copy)]
enum WsReplayKind {
    Backlog,
    LagRecovery,
    Live,
}

impl WsReplayKind {
    fn serialize_error_message(self) -> &'static str {
        match self {
            Self::Backlog => "Failed to serialize backlog event",
            Self::LagRecovery => "Failed to serialize lag recovery event",
            Self::Live => "Failed to serialize live event",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::LagRecovery => "lag_recovery",
            Self::Live => "live",
        }
    }
}

async fn send_ws_event(
    socket: &mut WebSocket,
    event: &EventRecord,
    replay_kind: WsReplayKind,
) -> bool {
    match ws_event_frame(event) {
        Ok(frame) => send_ws_frame(socket, frame).await.is_ok(),
        Err(err) => {
            let _ = send_ws_server_error(socket, replay_kind.serialize_error_message()).await;
            tracing::warn!(
                event_id = %event.event_id,
                error = %err,
                replay_kind = replay_kind.label(),
                "Failed to serialize WebSocket event"
            );
            true
        }
    }
}

#[derive(Debug)]
struct BrokerConnectionGuard {
    broker: StreamBroker,
    connection_id: Arc<str>,
}

impl BrokerConnectionGuard {
    fn new(broker: StreamBroker, connection_id: Arc<str>) -> Self {
        Self {
            broker,
            connection_id,
        }
    }
}

impl Drop for BrokerConnectionGuard {
    fn drop(&mut self) {
        let broker = self.broker.clone();
        let connection_id = self.connection_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let join = handle.spawn(async move {
                broker.unregister_connection(&connection_id).await;
            });
            drop(join);
        }
    }
}

/// Shared state for the gateway server.
pub enum OperatorCommand {
    Response {
        interaction: crate::opensymphony_gateway_schema::approval::OperatorInteraction,
        answer: crate::opensymphony_gateway_schema::approval::OperatorAnswer,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
        delivery: OperatorCommandFence,
    },
    HarnessOperation {
        issue_identifier: String,
        run_id: String,
        operation_id: String,
        arguments: serde_json::Value,
        reply: tokio::sync::oneshot::Sender<Result<serde_json::Value, String>>,
        delivery: OperatorCommandFence,
    },
}

/// The gateway's failure receipt and the run loop's scheduler mutation race
/// through this fence. A queued command can never be applied after cancellation.
#[derive(Clone, Default)]
pub struct OperatorCommandFence(Arc<AtomicU8>);

impl OperatorCommandFence {
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn claim(&self) -> bool {
        self.0
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

struct OperatorCommandReceiptGuard(OperatorCommandFence);

impl Drop for OperatorCommandReceiptGuard {
    fn drop(&mut self) {
        // An HTTP handler can disappear before its explicit deadline when the
        // client disconnects. Only a run-loop claim can outrun this cancel.
        self.0.cancel();
    }
}

mod graph_admin;

pub struct GatewayState {
    graph_admin: Arc<graph_admin::GraphAdmin>,
    pub operator_commands: Option<tokio::sync::mpsc::Sender<OperatorCommand>>,
    pub store: SnapshotStore,
    pub journal: InMemoryEventJournal,
    pub broker: StreamBroker,
    pub terminal_log_store: Arc<tokio::sync::RwLock<TerminalLogStore>>,
    pub web_assets_dir: Option<String>,
    pub action_handler: ActionHandler,
    pub linear_mutations: Option<Arc<dyn LinearMutationClient>>,
    pub linear_task_graph: Option<Arc<dyn LinearTaskGraphClient>>,
    pub memory_config: Option<MemoryConfig>,
    pub harness_profiles:
        Arc<Vec<crate::opensymphony_gateway_schema::capability::HarnessProfileCapability>>,
    /// Normalized (trimmed, lowercased) workflow active-state names. The task
    /// graph consults these to decide whether an Idle issue is actually
    /// dispatchable — the authoritative signal the scheduler itself uses —
    /// rather than inferring it from the coarse graph category. Empty when no
    /// workflow config is wired in (bare test servers), in which case the
    /// category is used as a fallback.
    pub active_states: Arc<HashSet<String>>,
    /// Normalized workflow terminal-state names. Run detail uses this to
    /// distinguish a tracker-terminal release from a completed worker run
    /// that was parked because the tracker was merely inactive.
    pub terminal_states: Arc<HashSet<String>>,
    pub codex_readiness_cache: Arc<CodexReadinessCache>,
    pub workspace_scans: WorkspaceScans,
    pub comparison_bases: WorkspaceComparisonBases,
    pub pr_urls: PrUrls,
}

impl Clone for GatewayState {
    fn clone(&self) -> Self {
        Self {
            operator_commands: self.operator_commands.clone(),
            store: self.store.clone(),
            journal: self.journal.clone(),
            broker: self.broker.clone(),
            terminal_log_store: self.terminal_log_store.clone(),
            web_assets_dir: self.web_assets_dir.clone(),
            action_handler: self.action_handler.clone(),
            linear_mutations: self.linear_mutations.clone(),
            linear_task_graph: self.linear_task_graph.clone(),
            memory_config: self.memory_config.clone(),
            harness_profiles: self.harness_profiles.clone(),
            active_states: self.active_states.clone(),
            terminal_states: self.terminal_states.clone(),
            codex_readiness_cache: self.codex_readiness_cache.clone(),
            graph_admin: self.graph_admin.clone(),
            workspace_scans: self.workspace_scans.clone(),
            comparison_bases: self.comparison_bases.clone(),
            pr_urls: self.pr_urls.clone(),
        }
    }
}

/// Coalesces concurrent workspace git scans so simultaneous
/// `run_files`/`run_diffs`/`run_validation` requests for the same workspace
/// share a single subprocess sweep instead of each spawning their own.
///
/// This is deliberately a coalescer rather than a TTL cache: results are
/// never served after the computation that produced them finishes, so
/// callers always observe the current working-tree state.
#[derive(Clone, Default)]
pub struct WorkspaceScans {
    state: Arc<tokio::sync::Mutex<HashMap<PathBuf, WorkspaceScanReceiver>>>,
    trusted_target_branch: Option<Result<String, String>>,
}

#[derive(Clone, Default)]
pub struct WorkspaceComparisonBases {
    state: Arc<Mutex<HashMap<String, (PathBuf, WorkspaceComparisonBase)>>>,
    trusted_target_branch: Option<Result<String, String>>,
}

impl WorkspaceComparisonBases {
    fn with_target_branch(target_branch: Option<Result<String, String>>) -> Self {
        Self {
            state: Arc::new(Mutex::new(HashMap::new())),
            trusted_target_branch: target_branch,
        }
    }

    fn resolve(
        &self,
        run_id: &str,
        workspace_path: &StdPath,
    ) -> Result<WorkspaceComparisonBase, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "workspace comparison base cache poisoned".to_string())?;
        if let Some((cached_path, base)) = state.get(run_id)
            && cached_path == workspace_path
        {
            return Ok(base.clone());
        }
        let base = workspace_comparison_base(workspace_path, self.trusted_target_branch.as_ref())?;
        state.insert(
            run_id.to_string(),
            (workspace_path.to_path_buf(), base.clone()),
        );
        Ok(base)
    }
}

fn comparison_bases_for_memory_config(config: &MemoryConfig) -> WorkspaceComparisonBases {
    let target_branch =
        config.code_index_target_branch.clone().map(Ok).or_else(|| {
            Some(code_index_branch(&config.repo_root).map_err(|error| error.to_string()))
        });
    WorkspaceComparisonBases::with_target_branch(target_branch)
}

type WorkspaceScanReceiver = tokio::sync::watch::Receiver<Option<WorkspaceScanOutcome>>;

/// Result of one workspace git sweep: the comparison base (when resolvable)
/// and the changed-file listing derived from it.
#[derive(Clone)]
pub(crate) struct WorkspaceScanOutcome {
    comparison_base: Option<WorkspaceComparisonBase>,
    files: Result<Arc<Vec<WorkspaceRunFileChange>>, String>,
}

impl WorkspaceScans {
    fn with_target_branch(target_branch: Option<Result<String, String>>) -> Self {
        Self {
            state: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            trusted_target_branch: target_branch,
        }
    }

    pub(crate) async fn scan(&self, workspace_path: PathBuf) -> WorkspaceScanOutcome {
        let trusted_target_branch = self.trusted_target_branch.clone();
        let mut receiver = {
            let mut state = self.state.lock().await;
            if let Some(receiver) = state.get(&workspace_path) {
                receiver.clone()
            } else {
                let (sender, receiver) = tokio::sync::watch::channel(None);
                state.insert(workspace_path.clone(), receiver.clone());
                let entries = self.state.clone();
                let path = workspace_path.clone();
                tokio::spawn(async move {
                    let scan_path = path.clone();
                    let target_branch = trusted_target_branch.clone();
                    let outcome = tokio::task::spawn_blocking(move || {
                        compute_workspace_scan(&scan_path, target_branch.as_ref())
                    })
                    .await
                    .unwrap_or_else(|error| WorkspaceScanOutcome {
                        comparison_base: None,
                        files: Err(format!("workspace scan task failed: {error}")),
                    });
                    let _ = sender.send(Some(outcome));
                    entries.lock().await.remove(&path);
                });
                receiver
            }
        };

        if let Some(outcome) = receiver.borrow().clone() {
            return outcome;
        }
        if receiver.changed().await.is_ok()
            && let Some(outcome) = receiver.borrow().clone()
        {
            return outcome;
        }
        WorkspaceScanOutcome {
            comparison_base: None,
            files: Err("workspace scan ended before reporting a result".to_owned()),
        }
    }
}

fn compute_workspace_scan(
    workspace_path: &StdPath,
    trusted_target_branch: Option<&Result<String, String>>,
) -> WorkspaceScanOutcome {
    match workspace_comparison_base(workspace_path, trusted_target_branch) {
        Ok(base) => {
            let files =
                build_workspace_run_file_changes_with_base(workspace_path, &base).map(Arc::new);
            WorkspaceScanOutcome {
                comparison_base: Some(base),
                files,
            }
        }
        Err(error) => WorkspaceScanOutcome {
            comparison_base: None,
            files: Err(error),
        },
    }
}

/// Cache of `gh pr view` lookups keyed by workspace path.
///
/// Resolving a PR URL shells out to `gh`, which performs a network round
/// trip to the forge. That must never sit on the `run_detail` hot path (the
/// dashboard polls run detail for every task-graph node), so lookups are
/// resolved in the background: a request that misses the cache returns
/// `None` immediately and a later poll picks up the resolved URL.
#[derive(Clone, Default)]
pub struct PrUrls {
    state: Arc<Mutex<HashMap<PathBuf, PrUrlCacheEntry>>>,
}

struct PrUrlCacheEntry {
    resolved_at: Option<Instant>,
    url: Option<String>,
    in_flight: bool,
}

/// Misses expire much sooner than hits: a run usually gains its PR shortly
/// after starting, and caching `None` for the full TTL would keep showing
/// "Not found" long after the PR exists. A short miss TTL means the next
/// dashboard poll retries while resolved URLs stay cached for the full TTL.
fn pr_url_entry_fresh(entry: &PrUrlCacheEntry) -> bool {
    let ttl = if entry.url.is_some() {
        PR_URL_CACHE_TTL
    } else {
        PR_URL_MISS_TTL
    };
    entry
        .resolved_at
        .is_some_and(|resolved_at| resolved_at.elapsed() < ttl)
}

impl PrUrls {
    fn lookup(&self, workspace_path: PathBuf, program: impl Into<String>) -> Option<String> {
        let program = program.into();
        let mut state = self.state.lock().expect("pr url cache mutex poisoned");
        let entry = state
            .entry(workspace_path.clone())
            .or_insert(PrUrlCacheEntry {
                resolved_at: None,
                url: None,
                in_flight: false,
            });
        if pr_url_entry_fresh(entry) || entry.in_flight {
            return entry.url.clone();
        }
        entry.in_flight = true;
        let stale_url = entry.url.clone();
        drop(state);

        let cache = self.state.clone();
        tokio::task::spawn_blocking(move || {
            let url = workspace_pr_url_from_command(&workspace_path, &program);
            let mut state = cache.lock().expect("pr url cache mutex poisoned");
            state.insert(
                workspace_path,
                PrUrlCacheEntry {
                    resolved_at: Some(Instant::now()),
                    url,
                    in_flight: false,
                },
            );
        });
        stale_url
    }
}

#[derive(Debug, Default)]
pub struct CodexReadinessCache {
    state: tokio::sync::Mutex<CodexReadinessCacheState>,
}

#[derive(Debug, Default)]
struct CodexReadinessCacheState {
    entry: Option<CachedCodexReadiness>,
    in_flight: Option<tokio::sync::watch::Receiver<Option<CodexLocalReadiness>>>,
}

#[derive(Debug, Clone)]
struct CachedCodexReadiness {
    checked_at: Instant,
    readiness: CodexLocalReadiness,
}

impl axum::extract::FromRef<GatewayState> for SnapshotStore {
    fn from_ref(state: &GatewayState) -> Self {
        state.store.clone()
    }
}

impl axum::extract::FromRef<GatewayState> for WorkspaceScans {
    fn from_ref(state: &GatewayState) -> Self {
        state.workspace_scans.clone()
    }
}

impl axum::extract::FromRef<GatewayState> for WorkspaceComparisonBases {
    fn from_ref(state: &GatewayState) -> Self {
        state.comparison_bases.clone()
    }
}

impl axum::extract::FromRef<GatewayState> for PrUrls {
    fn from_ref(state: &GatewayState) -> Self {
        state.pr_urls.clone()
    }
}

/// V1 gateway server that exposes stable public DTO endpoints
/// on top of the internal control-plane `SnapshotStore`.
pub struct GatewayServer {
    operator_commands: Option<tokio::sync::mpsc::Sender<OperatorCommand>>,
    store: SnapshotStore,
    journal: InMemoryEventJournal,
    broker: StreamBroker,
    web_assets_dir: Option<String>,
    linear_mutations: Option<Arc<dyn LinearMutationClient>>,
    linear_task_graph: Option<Arc<dyn LinearTaskGraphClient>>,
    memory_config: Option<MemoryConfig>,
    harness_profiles:
        Arc<Vec<crate::opensymphony_gateway_schema::capability::HarnessProfileCapability>>,
    active_states: Arc<HashSet<String>>,
    terminal_states: Arc<HashSet<String>>,
    comparison_bases: WorkspaceComparisonBases,
    terminal_ingest_handle: Mutex<Option<JoinHandle<()>>>,
}

impl Clone for GatewayServer {
    fn clone(&self) -> Self {
        Self {
            operator_commands: self.operator_commands.clone(),
            store: self.store.clone(),
            journal: self.journal.clone(),
            broker: self.broker.clone(),
            web_assets_dir: self.web_assets_dir.clone(),
            linear_mutations: self.linear_mutations.clone(),
            linear_task_graph: self.linear_task_graph.clone(),
            memory_config: self.memory_config.clone(),
            harness_profiles: self.harness_profiles.clone(),
            active_states: self.active_states.clone(),
            terminal_states: self.terminal_states.clone(),
            comparison_bases: self.comparison_bases.clone(),
            // Each cloned server owns its own ingest handle. The task is tied
            // to the specific server instance that spawned it, so Drop aborts
            // reliably without depending on Arc uniqueness.
            terminal_ingest_handle: Mutex::new(None),
        }
    }
}

impl std::fmt::Debug for GatewayServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayServer")
            .field("store", &"<store>")
            .field("journal", &"<journal>")
            .field("broker", &"<broker>")
            .field("web_assets_dir", &self.web_assets_dir)
            .field(
                "linear_mutations",
                &self.linear_mutations.as_ref().map(|_| "..."),
            )
            .field(
                "linear_task_graph",
                &self.linear_task_graph.as_ref().map(|_| "..."),
            )
            .field("memory_config", &self.memory_config.as_ref().map(|_| "..."))
            .field("active_states", &self.active_states.len())
            .field("terminal_ingest_handle", &"<handle>")
            .finish()
    }
}

impl Drop for GatewayServer {
    fn drop(&mut self) {
        if let Some(handle) = self
            .terminal_ingest_handle
            .lock()
            .expect("terminal ingest handle mutex poisoned")
            .take()
        {
            handle.abort();
        }
    }
}

impl GatewayServer {
    pub fn new(store: SnapshotStore) -> Self {
        let journal =
            InMemoryEventJournal::new(GATEWAY_JOURNAL_CAPACITY, GATEWAY_SUBSCRIBER_CAPACITY);
        Self {
            operator_commands: None,
            journal: journal.clone(),
            broker: StreamBroker::new(journal.clone()),
            store,
            web_assets_dir: None,
            linear_mutations: None,
            linear_task_graph: None,
            memory_config: None,
            harness_profiles: Arc::new(Vec::new()),
            active_states: Arc::new(HashSet::new()),
            terminal_states: Arc::new(HashSet::new()),
            comparison_bases: WorkspaceComparisonBases::default(),
            terminal_ingest_handle: Mutex::new(None),
        }
    }

    /// Create a gateway server with a pre-configured journal and broker.
    pub fn with_journal(
        store: SnapshotStore,
        journal: InMemoryEventJournal,
        broker: StreamBroker,
    ) -> Self {
        Self {
            operator_commands: None,
            store,
            journal,
            broker,
            web_assets_dir: None,
            linear_mutations: None,
            linear_task_graph: None,
            memory_config: None,
            harness_profiles: Arc::new(Vec::new()),
            active_states: Arc::new(HashSet::new()),
            terminal_states: Arc::new(HashSet::new()),
            comparison_bases: WorkspaceComparisonBases::default(),
            terminal_ingest_handle: Mutex::new(None),
        }
    }

    pub fn with_operator_commands(
        mut self,
        commands: tokio::sync::mpsc::Sender<OperatorCommand>,
    ) -> Self {
        self.operator_commands = Some(commands);
        self
    }

    pub fn with_harness_profiles(
        mut self,
        profiles: Vec<crate::opensymphony_gateway_schema::capability::HarnessProfileCapability>,
    ) -> Self {
        self.harness_profiles = Arc::new(profiles);
        self
    }

    /// Enable serving of the built web client from the given directory.
    pub fn with_web_assets(mut self, dir: impl Into<String>) -> Self {
        self.web_assets_dir = Some(dir.into());
        self
    }

    /// Install a Linear mutation client for the `/api/v1/taskgraph/*`
    /// endpoints. The endpoints respond with 503 until this is configured
    /// because the host client must not call Linear without an explicit
    /// adapter wired in (tests inject fakes; production wires
    /// `LinearClientMutationAdapter`).
    pub fn with_linear_mutations(mut self, client: Option<Arc<dyn LinearMutationClient>>) -> Self {
        self.linear_mutations = client;
        self
    }

    /// Install a Linear GraphQL read client for the project task graph.
    ///
    /// The task graph read endpoint intentionally requires Linear relation
    /// data. Without this client it returns 503 instead of synthesizing or
    /// omitting dependency edges from stale control-plane snapshots.
    pub fn with_linear_task_graph(
        mut self,
        client: Option<Arc<dyn LinearTaskGraphClient>>,
    ) -> Self {
        self.linear_task_graph = client.map(|inner| {
            Arc::new(SharedTaskGraphClient {
                inner,
                scans: Mutex::default(),
            }) as Arc<dyn LinearTaskGraphClient>
        });
        self
    }

    /// Install the local memory catalog used by `/api/v1/memory/*` reads.
    pub fn with_memory_config(mut self, config: Option<MemoryConfig>) -> Self {
        self.comparison_bases = config
            .as_ref()
            .map(comparison_bases_for_memory_config)
            .unwrap_or_default();
        self.memory_config = config;
        self
    }

    /// Install the workflow's active-state names so the task graph can decide
    /// whether an Idle issue is genuinely dispatchable (matching the
    /// scheduler's own active-state test) instead of inferring it from the
    /// coarse graph category. Names are normalized (trimmed, lowercased).
    pub fn with_active_states(mut self, states: impl IntoIterator<Item = String>) -> Self {
        self.active_states = Arc::new(
            states
                .into_iter()
                .map(|state| state.trim().to_ascii_lowercase())
                .collect(),
        );
        self
    }

    /// Install the workflow's terminal-state names so run detail can preserve
    /// an explicit `TrackerInactive` reason until the tracker actually enters
    /// a configured terminal state.
    pub fn with_terminal_states(mut self, states: impl IntoIterator<Item = String>) -> Self {
        self.terminal_states = Arc::new(
            states
                .into_iter()
                .map(|state| state.trim().to_ascii_lowercase())
                .collect(),
        );
        self
    }

    /// Extract clones of the journal and broker so the caller can keep them for testing.
    pub fn journal_and_broker(self) -> (InMemoryEventJournal, StreamBroker) {
        (self.journal.clone(), self.broker.clone())
    }

    pub fn router(&self) -> Router {
        let terminal_log_store = Arc::new(tokio::sync::RwLock::new(TerminalLogStore::new()));
        let state = GatewayState {
            operator_commands: self.operator_commands.clone(),
            store: self.store.clone(),
            journal: self.journal.clone(),
            broker: self.broker.clone(),
            terminal_log_store: terminal_log_store.clone(),
            web_assets_dir: self.web_assets_dir.clone(),
            action_handler: ActionHandler::new(self.journal.clone()),
            linear_mutations: self.linear_mutations.clone(),
            linear_task_graph: self.linear_task_graph.clone(),
            memory_config: self.memory_config.clone(),
            harness_profiles: self.harness_profiles.clone(),
            active_states: self.active_states.clone(),
            terminal_states: self.terminal_states.clone(),
            codex_readiness_cache: Arc::new(CodexReadinessCache::default()),
            graph_admin: Arc::default(),
            workspace_scans: WorkspaceScans::with_target_branch(self.memory_config.as_ref().map(
                |config| code_index_branch(&config.repo_root).map_err(|error| error.to_string()),
            )),
            comparison_bases: self.comparison_bases.clone(),
            pr_urls: PrUrls::default(),
        };

        // Abort any previous terminal ingest task associated with this server
        // instance so router rebuilds don't leak background tasks.
        {
            let mut handle = self
                .terminal_ingest_handle
                .lock()
                .expect("terminal ingest handle mutex poisoned");
            if let Some(old) = handle.take() {
                old.abort();
            }
        }

        // Background task: ingest terminal/log events from the journal into the
        // terminal log store so scrollback and search remain consistent across
        // reconnect, server restart, and long-running replays.
        let journal = self.journal.clone();
        let mut subscriber = journal.subscribe();
        let handle = tokio::spawn(async move {
            // Reconcile existing journal backlog before subscribing to live events.
            let records = journal.all_events().await;
            {
                let mut store = terminal_log_store.write().await;
                for record in records.iter().filter(|r| r.kind.is_high_volume()) {
                    store.ingest_event_record(record);
                }
            }
            while let Ok(event) = subscriber.recv().await {
                let Ok(record) = event else { continue };
                if !record.kind.is_high_volume() {
                    continue;
                }
                let mut store = terminal_log_store.write().await;
                store.ingest_event_record(&record);
            }
        });
        *self
            .terminal_ingest_handle
            .lock()
            .expect("terminal ingest handle mutex poisoned") = Some(handle);
        let mut router = Router::new()
            .route("/healthz", get(healthz))
            .route("/api/v1/snapshot", get(control_snapshot))
            .route("/api/v1/control/events", get(control_events))
            .route("/api/v1/capabilities", get(capabilities))
            .route("/api/v1/model-settings", get(model_settings))
            .route(
                "/api/v1/model-settings/credential-status",
                get(model_credential_statuses),
            )
            .route("/api/v1/dashboard/snapshot", get(dashboard_snapshot))
            .route("/api/v1/events", get(events))
            .route("/api/v1/event-journal", get(event_journal_query))
            .route("/api/v1/streams/events", get(event_stream_ws))
            .route("/api/v1/memory/administration", post(graph_admin::request))
            .route("/api/v1/memory/bundles", get(get_memory_bundles))
            .route(
                "/api/v1/memory/bundles/{bundle_id}/graph",
                get(get_memory_graph),
            )
            .route(
                "/api/v1/memory/bundles/{bundle_id}/concepts/{*concept_id}",
                get(get_memory_concept),
            )
            .route(
                "/api/v1/memory/bundles/{bundle_id}/communities",
                get(get_memory_communities),
            )
            .route("/api/v1/memory/search", get(search_memory))
            .route(
                "/api/v1/memory/completed-tasks",
                get(get_memory_completed_tasks),
            )
            .route("/api/v1/code/repos", get(get_code_repos))
            .route("/api/v1/code/repos/{repo_id}/graph", get(get_code_graph))
            .route(
                "/api/v1/code/repos/{repo_id}/symbols/{symbol_key}",
                get(get_code_symbol_detail),
            )
            .route(
                "/api/v1/code/repos/{repo_id}/diff-overlay",
                get(get_code_diff_overlay),
            )
            .route("/api/v1/code/repos/{repo_id}/index", post(index_code_repo))
            .route("/api/v1/projects", get(list_projects))
            .route("/api/v1/projects/{project_id}", get(get_project))
            .route(
                "/api/v1/projects/{project_id}/taskgraph",
                get(get_task_graph),
            )
            .route("/api/v1/runs/{run_id}", get(get_run_detail))
            .route(
                "/api/v1/runs/{run_id}/code/outline",
                get(get_run_code_outline),
            )
            .route(
                "/api/v1/runs/{run_id}/code/diff-overlay",
                get(get_run_code_diff_overlay),
            )
            .route("/api/v1/runs/{run_id}/code/graph", get(get_run_code_graph))
            .route("/api/v1/runs/{run_id}/events", get(get_run_events))
            .route("/api/v1/runs/{run_id}/files", get(get_run_files))
            .route("/api/v1/runs/{run_id}/diffs", get(get_run_diffs))
            .route("/api/v1/runs/{run_id}/validation", get(get_run_validation))
            .route("/api/v1/runs/{run_id}/approvals", get(get_run_approvals))
            .route("/api/v1/runs/{run_id}/inputs", get(get_run_inputs))
            .route("/api/v1/runs/{run_id}/timeline", get(get_run_timeline))
            .route("/api/v1/runs/{run_id}/logs", get(get_run_logs))
            .route(
                "/api/v1/runs/{run_id}/terminal/{stream_id}",
                get(get_terminal_snapshot),
            )
            .route(
                "/api/v1/runs/{run_id}/terminal/{stream_id}/search",
                get(search_terminal),
            )
            .route(
                "/api/v1/runs/{run_id}/terminal/{stream_id}/jump",
                get(jump_terminal_to_event),
            )
            .route("/api/v1/actions/dispatch", post(dispatch_action));

        if self.web_assets_dir.is_some() {
            router = router
                .route("/app", get(web_asset_handler))
                .route("/app/", get(web_asset_handler))
                .route("/app/{*path}", get(web_asset_handler));
        }

        // Merge in the `/api/v1/taskgraph/*` mutation routers. They carry
        // their own dedicated state container so the gateway state type
        // doesn't have to expose every internal field to the mutation
        // handlers (which only need the journal and the optional mutation
        // client).
        let mutation_state = TaskGraphMutationState {
            journal: self.journal.clone(),
            linear_mutations: self.linear_mutations.clone(),
        };
        let mutation_router = task_graph_router().with_state(mutation_state);
        router = router.nest("/api/v1/taskgraph", mutation_router);

        router.with_state(state)
    }

    pub async fn serve(self, listener: TcpListener) -> std::io::Result<()> {
        axum::serve(listener, self.router()).await
    }
}

/// Map internal control-plane state into the public dashboard snapshot DTO.
pub fn control_plane_to_dashboard_snapshot(envelope: &SnapshotEnvelope) -> DashboardSnapshot {
    let snapshot = &envelope.snapshot;
    let health = daemon_state_to_gateway_health(snapshot.daemon.state);
    let metrics = GatewayMetrics {
        running_issue_count: snapshot.metrics.running_issues,
        retry_queue_depth: snapshot.metrics.retry_queue_depth,
        total_input_tokens: snapshot.metrics.input_tokens,
        total_output_tokens: snapshot.metrics.output_tokens,
        total_cache_read_tokens: snapshot.metrics.cache_read_tokens,
        total_cost_micros: snapshot.metrics.total_cost_micros,
    };

    let projects = if snapshot.issues.is_empty() {
        Vec::new()
    } else {
        let running = snapshot
            .issues
            .iter()
            .filter(|i| matches!(i.runtime_state, ControlPlaneIssueRuntimeState::Running))
            .count() as u32;
        let completed = snapshot
            .issues
            .iter()
            .filter(|i| matches!(i.last_outcome, ControlPlaneWorkerOutcome::Completed))
            .count() as u32;
        let failed = snapshot
            .issues
            .iter()
            .filter(|i| matches!(i.last_outcome, ControlPlaneWorkerOutcome::Failed))
            .count() as u32;

        vec![ProjectSummary {
            project_id: "default".into(),
            name: "OpenSymphony".into(),
            milestone_count: 0,
            issue_count: snapshot.issues.len() as u32,
            running_count: running,
            completed_count: completed,
            failed_count: failed,
        }]
    };

    let recent_events = snapshot
        .recent_events
        .iter()
        .map(|e| SnapshotEventSummary {
            happened_at: e.happened_at,
            issue_identifier: e.issue_identifier.clone(),
            kind: recent_event_kind_to_snapshot_event_kind(&e.kind),
            summary: e.summary.clone(),
        })
        .collect();

    DashboardSnapshot {
        provider_observations: snapshot.daemon.provider_observations.clone(),
        schema_version: SchemaVersion::v1(),
        generated_at: snapshot.generated_at,
        sequence: envelope.sequence,
        health,
        metrics,
        projects,
        recent_events,
    }
}

fn daemon_state_to_gateway_health(state: ControlPlaneDaemonState) -> GatewayHealth {
    match state {
        ControlPlaneDaemonState::Ready => GatewayHealth::Healthy,
        ControlPlaneDaemonState::Degraded => GatewayHealth::Degraded,
        ControlPlaneDaemonState::Starting => GatewayHealth::Starting,
        ControlPlaneDaemonState::Stopped => GatewayHealth::Failed,
    }
}

fn recent_event_kind_to_snapshot_event_kind(
    kind: &ControlPlaneRecentEventKind,
) -> SnapshotEventKind {
    match kind {
        ControlPlaneRecentEventKind::WorkerStarted => SnapshotEventKind::WorkerStarted,
        ControlPlaneRecentEventKind::WorkspacePrepared => SnapshotEventKind::WorkspacePrepared,
        ControlPlaneRecentEventKind::StreamAttached => SnapshotEventKind::StreamAttached,
        ControlPlaneRecentEventKind::SnapshotPublished => SnapshotEventKind::SnapshotPublished,
        ControlPlaneRecentEventKind::WorkerCompleted => SnapshotEventKind::WorkerCompleted,
        ControlPlaneRecentEventKind::RetryScheduled => SnapshotEventKind::RetryScheduled,
        ControlPlaneRecentEventKind::ClientAttached => SnapshotEventKind::ClientAttached,
        ControlPlaneRecentEventKind::ClientDetached => SnapshotEventKind::ClientDetached,
        ControlPlaneRecentEventKind::Warning => SnapshotEventKind::Warning,
    }
}

fn build_capabilities() -> GatewayCapabilities {
    GatewayCapabilities {
        harness_profiles: Vec::new(),
        schema_version: SchemaVersion::v1(),
        gateway_version: env!("CARGO_PKG_VERSION").into(),
        supported_api_versions: vec!["1.0.0".into()],
        transports: vec![
            TransportCapability {
                transport: "sse".into(),
                modes: vec!["snapshot".into()],
                supported_encodings: vec!["utf-8".into(), "base64".into()],
                bidirectional: false,
            },
            TransportCapability {
                transport: "websocket".into(),
                modes: vec!["json".into(), "binary".into()],
                supported_encodings: vec!["utf-8".into(), "base64".into()],
                bidirectional: true,
            },
            TransportCapability {
                transport: "http".into(),
                modes: vec!["rest".into()],
                supported_encodings: vec!["utf-8".into()],
                bidirectional: false,
            },
        ],
        harnesses: vec![
            HarnessCapability::openhands_agent_server(),
            HarnessCapability::codex_app_server_local(),
            HarnessCapability::acp(),
            HarnessCapability::rust_native_future(),
        ],
        features: vec![
            FeatureCapability {
                feature: "task_graph".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "action_dispatch".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "action_receipts".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "run_detail".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "event_journal".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "terminal_stream".into(),
                available: false,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "action_dispatch".into(),
                available: false,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "planning".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "approval".into(),
                available: false,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "rehydrate".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "linear_sync".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "openhands_harness".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "codex_harness".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "model_settings".into(),
                available: true,
                requires_auth: false,
                requires_plan: None,
            },
            FeatureCapability {
                feature: "hosted_mode".into(),
                available: false,
                requires_auth: true,
                requires_plan: None,
            },
        ],
        auth_modes: vec![AuthMode::None, AuthMode::ApiKey],
        max_event_page_size: 1000,
        max_terminal_frame_batch: 500,
    }
}

async fn capabilities(State(state): State<GatewayState>) -> Json<GatewayCapabilities> {
    let mut capabilities = build_capabilities();
    capabilities.harness_profiles = state.harness_profiles.as_ref().clone();
    Json(capabilities)
}

pub fn model_settings_for_llm_api_key(llm_api_key: Option<&str>) -> ModelSettingsResponse {
    ModelSettingsResponse::local_default(llm_api_key.is_some_and(|value| !value.trim().is_empty()))
}

pub fn model_settings_for_llm_api_key_and_codex_readiness(
    llm_api_key: Option<&str>,
    codex_readiness: CodexLocalReadiness,
) -> ModelSettingsResponse {
    ModelSettingsResponse::local_with_codex_readiness(
        llm_api_key.is_some_and(|value| !value.trim().is_empty()),
        codex_readiness,
    )
}

async fn build_model_settings(state: &GatewayState) -> ModelSettingsResponse {
    let llm_api_key = std::env::var("LLM_API_KEY").ok();
    let codex_readiness = state
        .codex_readiness_cache
        .readiness(CODEX_CLI_COMMAND)
        .await;
    model_settings_for_llm_api_key_and_codex_readiness(llm_api_key.as_deref(), codex_readiness)
}

async fn detect_codex_local_readiness(command: &str) -> CodexLocalReadiness {
    let (version, app_server_help, login_status) = tokio::join!(
        run_codex_probe(command, ["--version"]),
        run_codex_probe(command, ["app-server", "--help"]),
        run_codex_probe(command, ["login", "status"])
    );

    CodexLocalReadiness::from_probe(CodexCliProbe {
        command: command.into(),
        version,
        app_server_help,
        login_status,
    })
}

async fn run_codex_probe<const N: usize>(command: &str, args: [&str; N]) -> ProbeCommandResult {
    let mut process = TokioCommand::new(command);
    let args_display = args.join(" ");
    process.kill_on_drop(true).args(args);
    match tokio::time::timeout(CODEX_READINESS_PROBE_TIMEOUT, process.output()).await {
        Err(_) => {
            tracing::warn!(
                command,
                args = %args_display,
                timeout_ms = CODEX_READINESS_PROBE_TIMEOUT.as_millis(),
                "codex readiness probe timed out"
            );
            ProbeCommandResult::Failure {
                stdout: String::new(),
                stderr: format!(
                    "codex readiness probe timed out after {}ms",
                    CODEX_READINESS_PROBE_TIMEOUT.as_millis()
                ),
            }
        }
        Ok(Ok(output)) if output.status.success() => ProbeCommandResult::Success {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        Ok(Ok(output)) => {
            tracing::warn!(
                command,
                args = %args_display,
                status = ?output.status.code(),
                "codex readiness probe exited unsuccessfully"
            );
            ProbeCommandResult::Failure {
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            }
        }
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            tracing::warn!(
                command,
                args = %args_display,
                error = %error,
                "codex readiness probe command was not found"
            );
            ProbeCommandResult::NotFound
        }
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            tracing::warn!(
                command,
                args = %args_display,
                error = %error,
                "codex readiness probe was blocked by local permission policy"
            );
            ProbeCommandResult::PermissionDenied {
                detail: error.to_string(),
            }
        }
        Ok(Err(error)) => {
            tracing::warn!(
                command,
                args = %args_display,
                error = %error,
                "codex readiness probe failed to execute"
            );
            ProbeCommandResult::Failure {
                stdout: String::new(),
                stderr: error.to_string(),
            }
        }
    }
}

impl CodexReadinessCache {
    /// Production readiness checks always use the hardcoded Codex CLI command.
    /// Tests pass a fake executable path here to exercise the subprocess path.
    async fn readiness(&self, command: &str) -> CodexLocalReadiness {
        let receiver = {
            let mut state = self.state.lock().await;
            if let Some(cached) = state.entry.as_ref()
                && cached.checked_at.elapsed() < CODEX_READINESS_CACHE_TTL
            {
                return cached.readiness.clone();
            }

            if let Some(receiver) = state.in_flight.as_ref() {
                receiver.clone()
            } else {
                let (sender, receiver) = tokio::sync::watch::channel(None);
                state.in_flight = Some(receiver.clone());
                let command = command.to_owned();
                tokio::spawn(async move {
                    let readiness = detect_codex_local_readiness(&command).await;
                    let _ = sender.send(Some(readiness));
                });
                receiver
            }
        };

        let refresh = await_codex_readiness_refresh(receiver, command).await;
        let mut state = self.state.lock().await;
        state.in_flight = None;
        match refresh {
            CodexReadinessRefresh::Ready(readiness) => {
                state.entry = Some(CachedCodexReadiness {
                    checked_at: Instant::now(),
                    readiness: readiness.clone(),
                });
                readiness
            }
            CodexReadinessRefresh::RefreshFailed(readiness) => readiness,
        }
    }
}

#[derive(Debug)]
enum CodexReadinessRefresh {
    Ready(CodexLocalReadiness),
    RefreshFailed(CodexLocalReadiness),
}

async fn await_codex_readiness_refresh(
    mut receiver: tokio::sync::watch::Receiver<Option<CodexLocalReadiness>>,
    command: &str,
) -> CodexReadinessRefresh {
    if let Some(readiness) = receiver.borrow().clone() {
        return CodexReadinessRefresh::Ready(readiness);
    }
    if receiver.changed().await.is_ok()
        && let Some(readiness) = receiver.borrow().clone()
    {
        return CodexReadinessRefresh::Ready(readiness);
    }

    tracing::error!(
        command,
        "codex readiness refresh ended before reporting status"
    );
    let mut readiness = CodexLocalReadiness::not_checked();
    readiness.command = command.into();
    readiness.checked_by = "codex_readiness_refresh_failed".into();
    readiness.detail =
        "Codex readiness refresh ended before reporting supported command status.".into();
    CodexReadinessRefresh::RefreshFailed(readiness)
}

async fn model_settings(State(state): State<GatewayState>) -> Json<ModelSettingsResponse> {
    Json(build_model_settings(&state).await)
}

async fn model_credential_statuses(
    State(state): State<GatewayState>,
) -> Json<CredentialStatusResponse> {
    Json(CredentialStatusResponse::from_model_settings(
        &build_model_settings(&state).await,
    ))
}

#[derive(Debug, Default, serde::Deserialize)]
struct MemoryVisibilityQuery {
    visibility: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct MemoryGraphQuery {
    visibility: Option<String>,
    include_tags: Option<bool>,
    include_citations: Option<bool>,
    include_source_refs: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct MemorySearchQuery {
    q: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
    visibility: Option<String>,
}

async fn get_memory_bundles(
    State(state): State<GatewayState>,
    Query(params): Query<MemoryVisibilityQuery>,
) -> Result<Json<MemoryBundleList>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_memory(&state)?;
    let access = memory_graph_access(params.visibility.as_deref())?;
    memory_graph_bundles(config, access)
        .map(Json)
        .map_err(memory_graph_error)
}

async fn get_memory_graph(
    State(state): State<GatewayState>,
    AxumPath(bundle_id): AxumPath<String>,
    Query(params): Query<MemoryGraphQuery>,
) -> Result<Json<MemoryGraphSnapshot>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_memory(&state)?;
    let access = memory_graph_access(params.visibility.as_deref())?;
    memory_graph_snapshot_with_options(config, &bundle_id, access, community_options(&params))
        .map(Json)
        .map_err(memory_graph_error)
}

async fn get_memory_concept(
    State(state): State<GatewayState>,
    AxumPath((bundle_id, concept_id)): AxumPath<(String, String)>,
    Query(params): Query<MemoryVisibilityQuery>,
) -> Result<Json<MemoryConceptDetail>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_memory(&state)?;
    let access = memory_graph_access(params.visibility.as_deref())?;
    memory_concept_detail(config, &bundle_id, &concept_id, access)
        .map(Json)
        .map_err(memory_graph_error)
}

async fn get_memory_communities(
    State(state): State<GatewayState>,
    AxumPath(bundle_id): AxumPath<String>,
    Query(params): Query<MemoryGraphQuery>,
) -> Result<Json<MemoryCommunityList>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_memory(&state)?;
    let access = memory_graph_access(params.visibility.as_deref())?;
    memory_graph_communities_with_options(config, &bundle_id, access, community_options(&params))
        .map(Json)
        .map_err(memory_graph_error)
}

async fn search_memory(
    State(state): State<GatewayState>,
    Query(params): Query<MemorySearchQuery>,
) -> Result<Json<MemorySearchResponse>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_memory(&state)?;
    let query = params
        .query
        .or(params.q)
        .and_then(|query| {
            let query = query.trim().to_string();
            (!query.is_empty()).then_some(query)
        })
        .ok_or_else(|| {
            memory_graph_response(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                "memory search requires `query` or `q`",
            )
        })?;
    let access = memory_graph_access(params.visibility.as_deref())?;
    search_memory_graph(config, &query, params.limit.unwrap_or(10), access)
        .map(Json)
        .map_err(memory_graph_error)
}

#[derive(Debug, Default, serde::Deserialize)]
struct MemoryCompletedTasksQuery {
    q: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
    sort: Option<String>,
    visibility: Option<String>,
}

const MEMORY_COMPLETED_TASKS_DEFAULT_LIMIT: usize = 25;
const MEMORY_COMPLETED_TASKS_MAX_LIMIT: usize = 100;

/// Completed tasks for the task graph's "Completed" pane. Rows come from
/// the memory catalog first (capsules carry PR evidence and survive Linear
/// archival) merged with orchestrator-known completed issues that have not
/// been captured yet — the Linear API is never touched on this path.
async fn get_memory_completed_tasks(
    State(state): State<GatewayState>,
    Query(params): Query<MemoryCompletedTasksQuery>,
) -> Result<Json<MemoryCompletedTaskPage>, (StatusCode, Json<serde_json::Value>)> {
    let access = memory_graph_access(params.visibility.as_deref())?;
    // Memory is optional here: a local run with no catalog still has
    // orchestrator-known completions to show. Without it we serve an empty
    // memory row set rather than 503, since the desktop Completed pane is
    // the only place `done` nodes surface.
    let mut rows = match state.memory_config.as_ref() {
        Some(config) => memory_completed_task_rows(config, access).map_err(memory_graph_error)?,
        None => Vec::new(),
    };

    // Control-plane issues carry no visibility metadata, and `captured` is
    // built from the access-filtered rows — merging them under
    // `visibility=public` would reintroduce privately-captured tasks (title
    // and PR URL) as `orchestrator` rows. Public views therefore serve
    // memory-backed rows only.
    let merge_orchestrator = access == MemoryGraphAccess::AllAccessible;
    let envelope = state.store.current().await;
    let captured = rows
        .iter()
        .map(|row| row.issue_key.to_ascii_uppercase())
        .collect::<HashSet<_>>();
    for issue in &envelope.snapshot.issues {
        if !merge_orchestrator
            || !matches!(
                issue.runtime_state,
                ControlPlaneIssueRuntimeState::Completed
            )
            || captured.contains(&issue.identifier.to_ascii_uppercase())
        {
            continue;
        }
        rows.push(MemoryCompletedTask {
            issue_key: issue.identifier.clone(),
            concept_id: String::new(),
            bundle_id: None,
            title: issue.title.clone(),
            state: Some(issue.tracker_state.clone()),
            milestone: None,
            url: None,
            completed_at: issue.finished_at.or(Some(issue.last_event_at)),
            prs: issue
                .pr_url
                .as_deref()
                .map(pull_request_from_url)
                .into_iter()
                .collect(),
            source: MemoryCompletedTaskSource::Orchestrator,
        });
    }

    let query = params
        .query
        .or(params.q)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    if let Some(query) = &query {
        let needle = query.to_ascii_lowercase();
        rows.retain(|row| completed_task_matches(row, &needle));
    }

    let sort = parse_completed_tasks_sort(params.sort.as_deref());
    sort_completed_tasks(&mut rows, sort);

    let total = rows.len();
    let limit = params
        .limit
        .unwrap_or(MEMORY_COMPLETED_TASKS_DEFAULT_LIMIT)
        .clamp(1, MEMORY_COMPLETED_TASKS_MAX_LIMIT);
    let offset = params.offset.unwrap_or(0).min(total);
    let tasks = rows.into_iter().skip(offset).take(limit).collect();

    Ok(Json(MemoryCompletedTaskPage {
        schema_version: SchemaVersion::v1(),
        bundle_id: DEFAULT_MEMORY_GRAPH_BUNDLE_ID.to_string(),
        tasks,
        total,
        offset,
        limit,
        sort: sort.as_str().to_string(),
        query,
        generated_at: Utc::now(),
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompletedTasksSort {
    CompletedDesc,
    CompletedAsc,
    IdAsc,
    IdDesc,
    TitleAsc,
    TitleDesc,
    PrDesc,
    PrAsc,
}

impl CompletedTasksSort {
    fn as_str(self) -> &'static str {
        match self {
            Self::CompletedDesc => "completed_desc",
            Self::CompletedAsc => "completed_asc",
            Self::IdAsc => "id_asc",
            Self::IdDesc => "id_desc",
            Self::TitleAsc => "title_asc",
            Self::TitleDesc => "title_desc",
            Self::PrDesc => "pr_desc",
            Self::PrAsc => "pr_asc",
        }
    }
}

fn parse_completed_tasks_sort(value: Option<&str>) -> CompletedTasksSort {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("completed_asc") => CompletedTasksSort::CompletedAsc,
        Some("id_asc") => CompletedTasksSort::IdAsc,
        Some("id_desc") => CompletedTasksSort::IdDesc,
        Some("title_asc") => CompletedTasksSort::TitleAsc,
        Some("title_desc") => CompletedTasksSort::TitleDesc,
        Some("pr_desc") => CompletedTasksSort::PrDesc,
        Some("pr_asc") => CompletedTasksSort::PrAsc,
        _ => CompletedTasksSort::CompletedDesc,
    }
}

fn sort_completed_tasks(rows: &mut [MemoryCompletedTask], sort: CompletedTasksSort) {
    match sort {
        // Rows without a completion date sort last in either direction (the
        // leading `is_none()` key), instead of `Option`'s None-first order.
        CompletedTasksSort::CompletedDesc => rows.sort_by_key(|row| {
            (
                row.completed_at.is_none(),
                std::cmp::Reverse(row.completed_at),
                std::cmp::Reverse(issue_key_sort_key(&row.issue_key)),
            )
        }),
        CompletedTasksSort::CompletedAsc => rows.sort_by_key(|row| {
            (
                row.completed_at.is_none(),
                row.completed_at,
                issue_key_sort_key(&row.issue_key),
            )
        }),
        CompletedTasksSort::IdAsc => {
            rows.sort_by_key(|row| issue_key_sort_key(&row.issue_key));
        }
        CompletedTasksSort::IdDesc => {
            rows.sort_by_key(|row| std::cmp::Reverse(issue_key_sort_key(&row.issue_key)));
        }
        CompletedTasksSort::TitleAsc => rows.sort_by(|left, right| {
            left.title
                .to_ascii_lowercase()
                .cmp(&right.title.to_ascii_lowercase())
        }),
        CompletedTasksSort::TitleDesc => rows.sort_by(|left, right| {
            right
                .title
                .to_ascii_lowercase()
                .cmp(&left.title.to_ascii_lowercase())
        }),
        CompletedTasksSort::PrDesc => {
            rows.sort_by_key(|row| std::cmp::Reverse(latest_pr_number(row)));
        }
        CompletedTasksSort::PrAsc => {
            rows.sort_by_key(latest_pr_number);
        }
    }
}

/// Natural sort key so `COE-99` orders before `COE-100`.
fn issue_key_sort_key(issue_key: &str) -> (String, u64) {
    let (prefix, number) = issue_key
        .rfind(['-', '_'])
        .map(|at| (&issue_key[..at], &issue_key[at + 1..]))
        .unwrap_or((issue_key, ""));
    (
        prefix.to_ascii_uppercase(),
        number.parse::<u64>().unwrap_or(0),
    )
}

fn latest_pr_number(row: &MemoryCompletedTask) -> u64 {
    row.prs.iter().map(|pr| pr.number).max().unwrap_or(0)
}

fn completed_task_matches(row: &MemoryCompletedTask, needle: &str) -> bool {
    row.issue_key.to_ascii_lowercase().contains(needle)
        || row.title.to_ascii_lowercase().contains(needle)
        || row
            .state
            .as_deref()
            .is_some_and(|state| state.to_ascii_lowercase().contains(needle))
        || row
            .milestone
            .as_deref()
            .is_some_and(|milestone| milestone.to_ascii_lowercase().contains(needle))
        || row.prs.iter().any(|pr| {
            pr.title.to_ascii_lowercase().contains(needle)
                || format!("#{}", pr.number).contains(needle)
        })
}

#[derive(Debug, Default, serde::Deserialize)]
struct CodeReposQuery {
    include_stale: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct CodeGraphQuery {
    repo_id: Option<String>,
    mode: Option<String>,
    path: Option<String>,
    symbol_key: Option<String>,
    depth: Option<usize>,
    aggregate: Option<String>,
    include_stale: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct CodeSymbolQuery {
    include_stale: Option<bool>,
    visibility: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct CodeDiffQuery {
    base_revision: Option<String>,
    base: Option<String>,
    head_revision: Option<String>,
    head: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct RunCodeOutlineQuery {
    file_path: Option<String>,
    path: Option<String>,
    repo_id: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct RunCodeDiffOverlayQuery {
    repo_id: Option<String>,
    limit: Option<usize>,
}

async fn get_code_repos(
    State(state): State<GatewayState>,
    Query(params): Query<CodeReposQuery>,
) -> Result<Json<CodeRepoList>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_code_memory(&state)?;
    code_graph_repos(&config, params.include_stale.unwrap_or(false))
        .map(Json)
        .map_err(code_graph_error)
}

async fn get_code_graph(
    State(state): State<GatewayState>,
    AxumPath(repo_id): AxumPath<String>,
    Query(params): Query<CodeGraphQuery>,
) -> Result<Json<CodeGraphSnapshot>, (StatusCode, Json<serde_json::Value>)> {
    let config = code_memory_for_graph_read(&configured_code_memory(&state)?, &repo_id).await?;
    let options = CodeGraphSnapshotOptions {
        mode: parse_code_graph_mode(params.mode.as_deref())?,
        path: params.path,
        symbol_key: params.symbol_key,
        depth: params.depth.unwrap_or(1).clamp(1, 8),
        aggregate: parse_code_graph_aggregate(params.aggregate.as_deref())?,
        include_stale: params.include_stale.unwrap_or(false),
    };
    code_graph_snapshot(&config, &repo_id, options)
        .map(Json)
        .map_err(code_graph_error)
}

async fn get_code_symbol_detail(
    State(state): State<GatewayState>,
    AxumPath((repo_id, symbol_key)): AxumPath<(String, String)>,
    Query(params): Query<CodeSymbolQuery>,
) -> Result<Json<CodeSymbolDetail>, (StatusCode, Json<serde_json::Value>)> {
    let config = code_memory_for_graph_read(&configured_code_memory(&state)?, &repo_id).await?;
    let access = memory_graph_access(params.visibility.as_deref())?;
    code_graph_symbol_detail(
        &config,
        &repo_id,
        &symbol_key,
        params.include_stale.unwrap_or(false),
        access,
    )
    .map(Json)
    .map_err(code_graph_error)
}

async fn get_code_diff_overlay(
    State(state): State<GatewayState>,
    AxumPath(repo_id): AxumPath<String>,
    Query(params): Query<CodeDiffQuery>,
) -> Result<Json<CodeDiffOverlay>, (StatusCode, Json<serde_json::Value>)> {
    let config = code_memory_for_graph_read(&configured_code_memory(&state)?, &repo_id).await?;
    let base_revision = revision_param(params.base_revision, params.base, "base_revision")?;
    let head_revision = revision_param(params.head_revision, params.head, "head_revision")?;
    code_graph_diff_overlay(
        &config,
        &repo_id,
        &base_revision,
        &head_revision,
        params.limit.unwrap_or(500).clamp(1, 5_000),
    )
    .map(Json)
    .map_err(code_graph_error)
}

pub(crate) fn code_index_status(
    repo_id: &str,
    status: crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus,
    head_revision: Option<String>,
    message: &str,
) -> CodeIndexReport {
    let indexed_at = Utc::now();
    CodeIndexReport {
        schema_version: SchemaVersion::v1(),
        repo_id: repo_id.to_owned(),
        status,
        head_revision,
        parsed_files: 0,
        persisted_documents: 0,
        persisted_symbols: 0,
        persisted_edges: 0,
        persisted_diagnostics: 0,
        stale_rows: 0,
        skipped_files: Vec::new(),
        diagnostics: vec![message.into()],
        cursor: crate::opensymphony_memory::code_graph_cursor(repo_id, indexed_at),
        indexed_at,
    }
}

async fn index_code_repo(
    State(state): State<GatewayState>,
    AxumPath(repo_id): AxumPath<String>,
) -> Result<Json<CodeIndexReport>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_code_memory(&state)?;
    let config = code_memory_for_repository(config, &repo_id).await?;
    if !config.enabled || !config.code_intel.enabled || !config.code_intel.ast.enabled {
        let report = index_code_repository_at(&config, &repo_id, None).map_err(code_graph_error)?;
        append_code_index_status_event(&state.journal, &repo_id, &report)
            .await
            .map_err(|_| {
                code_graph_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "event_journal_error",
                    "failed to append code index unavailable event",
                )
            })?;
        return Ok(Json(report));
    }
    if !config.code_refresh.is_empty() {
        let refresh = config.code_refresh.get(&repo_id).ok_or_else(|| {
            code_graph_response(
                StatusCode::BAD_REQUEST,
                "unknown_repository",
                "Unknown Code Graph repository",
            )
        })?;
        let accepted = code_index_status(
            &repo_id,
            crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus::Accepted,
            None,
            "Checking the integration branch",
        );
        append_code_index_status_event(&state.journal, &repo_id, &accepted)
            .await
            .map_err(|_| {
                code_graph_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "event_journal_error",
                    "Cannot journal index request",
                )
            })?;
        refresh.request(true);
        return Ok(Json(accepted));
    }
    let preflight_config = config.clone();
    let (target, repository_is_git) = tokio::task::spawn_blocking(move || {
        let target = code_index_target(&preflight_config)?;
        let repository_is_git = code_index_repository_is_git(&preflight_config);
        Ok::<_, CodeGraphProjectionError>((target, repository_is_git))
    })
    .await
    .map_err(|error| {
        code_graph_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "code_index_preflight_failed",
            &format!("code index preflight task failed: {error}"),
        )
    })?
    .map_err(code_graph_error)?;
    let Some((target_branch, head_revision)) = target else {
        if repository_is_git {
            let report_config = config.clone();
            let report_repo_id = repo_id.clone();
            let report = tokio::task::spawn_blocking(move || {
                index_code_repository_at(&report_config, &report_repo_id, None)
            })
            .await
            .map_err(|error| {
                code_graph_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "code_index_task_failed",
                    &format!("code index task failed: {error}"),
                )
            })?
            .map_err(code_graph_error)?;
            append_code_index_status_event(&state.journal, &repo_id, &report)
                .await
                .map_err(|_| {
                    code_graph_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "event_journal_error",
                        "failed to append code index unavailable event",
                    )
                })?;
            return Ok(Json(report));
        }
        let report_config = config.clone();
        let report_repo_id = repo_id.clone();
        let report = tokio::task::spawn_blocking(move || {
            code_graph_index_report(&report_config, &report_repo_id)
        })
        .await
        .map_err(|error| {
            code_graph_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "code_index_report_failed",
                &format!("code index report task failed: {error}"),
            )
        })?
        .map_err(code_graph_error)?;
        if matches!(
            report.status,
            crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus::Completed
        ) {
            append_code_graph_updated_event(
                &state.journal,
                &config,
                &repo_id,
                report.head_revision.clone(),
            )
            .await
            .map_err(|_| {
                code_graph_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "event_journal_error",
                    "failed to append code graph update event",
                )
            })?;
        }
        return Ok(Json(report));
    };

    let accepted = code_index_status(
        &repo_id,
        crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus::Accepted,
        Some(head_revision.clone()),
        &format!("indexing target branch `{target_branch}`"),
    );
    append_code_index_status_event(&state.journal, &repo_id, &accepted)
        .await
        .map_err(|_| {
            code_graph_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "event_journal_error",
                "failed to append code index accepted event",
            )
        })?;

    let journal = state.journal.clone();
    let job_config = config.clone();
    let event_config = config.clone();
    let job_repo_id = repo_id.clone();
    let job_repo_id_for_index = job_repo_id.clone();
    let mut progress = accepted.clone();
    progress.status = crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus::Progress;
    progress
        .diagnostics
        .push("indexing target branch".to_string());
    let failure_cursor = accepted.cursor.clone();
    tokio::spawn(async move {
        let _ = append_code_index_status_event(&journal, &progress.repo_id, &progress).await;
        let result = tokio::task::spawn_blocking(move || {
            index_code_repository_at_current_target(
                &job_config,
                &job_repo_id_for_index,
                Some((target_branch, head_revision)),
            )
        })
        .await;
        match result {
            Ok(Ok(report)) => {
                let _ = append_code_index_status_event(&journal, &report.repo_id, &report).await;
                if matches!(
                    report.status,
                    crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus::Completed
                ) {
                    let _ = append_code_graph_updated_event(
                        &journal,
                        &event_config,
                        &report.repo_id,
                        report.head_revision.clone(),
                    )
                    .await;
                }
            }
            Ok(Err(error)) => {
                let failed = CodeIndexReport {
                    schema_version: SchemaVersion::v1(),
                    repo_id: job_repo_id,
                    status: crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus::Failed,
                    head_revision: None,
                    parsed_files: 0,
                    persisted_documents: 0,
                    persisted_symbols: 0,
                    persisted_edges: 0,
                    persisted_diagnostics: 0,
                    stale_rows: 0,
                    skipped_files: Vec::new(),
                    diagnostics: vec![error.to_string()],
                    cursor: failure_cursor.clone(),
                    indexed_at: Utc::now(),
                };
                let _ = append_code_index_status_event(&journal, &failed.repo_id, &failed).await;
            }
            Err(error) => {
                let failed = CodeIndexReport {
                    schema_version: SchemaVersion::v1(),
                    repo_id: job_repo_id,
                    status: crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus::Failed,
                    head_revision: None,
                    parsed_files: 0,
                    persisted_documents: 0,
                    persisted_symbols: 0,
                    persisted_edges: 0,
                    persisted_diagnostics: 0,
                    stale_rows: 0,
                    skipped_files: Vec::new(),
                    diagnostics: vec![format!("code index task failed: {error}")],
                    cursor: failure_cursor,
                    indexed_at: Utc::now(),
                };
                let _ = append_code_index_status_event(&journal, &failed.repo_id, &failed).await;
            }
        }
    });
    Ok(Json(accepted))
}

pub(crate) async fn append_code_index_status_event(
    journal: &InMemoryEventJournal,
    repo_id: &str,
    report: &CodeIndexReport,
) -> Result<(), String> {
    let payload = serde_json::to_value(report).map_err(|error| error.to_string())?;
    let kind = if matches!(
        report.status,
        crate::opensymphony_gateway_schema::code_graph::CodeIndexStatus::Failed
    ) {
        EventKind::CodeIndexFailed {
            repo_id: repo_id.to_string(),
        }
    } else {
        EventKind::CodeIndexProgress {
            repo_id: repo_id.to_string(),
        }
    };
    journal
        .append(
            EventRecord::builder()
                .actor(EventActor::system("gateway"))
                .entity_ref(EntityRef {
                    kind: EntityKind::Repository,
                    id: repo_id.to_string(),
                    identifier: None,
                })
                .kind(kind)
                .summary(format!(
                    "code index {} for {repo_id}",
                    format!("{:?}", report.status).to_ascii_lowercase()
                ))
                .payload(payload)
                .happened_at(report.indexed_at)
                .build(),
        )
        .await
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
}

pub(crate) async fn append_code_graph_updated_event(
    journal: &InMemoryEventJournal,
    config: &MemoryConfig,
    repo_id: &str,
    head_revision: Option<String>,
) -> Result<(), String> {
    let update = code_graph_updated_event(config, repo_id, head_revision)
        .map_err(|error| error.to_string())?;
    let payload = serde_json::to_value(&update).map_err(|error| error.to_string())?;
    journal
        .append(
            EventRecord::builder()
                .actor(EventActor::system("gateway"))
                .entity_ref(EntityRef {
                    kind: EntityKind::Repository,
                    id: repo_id.to_string(),
                    identifier: None,
                })
                .kind(EventKind::CodeGraphUpdated {
                    repo_id: repo_id.to_string(),
                })
                .summary(format!("code graph updated for {repo_id}"))
                .payload(payload)
                .happened_at(update.updated_at)
                .build(),
        )
        .await
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
}

async fn get_run_code_outline(
    State(state): State<GatewayState>,
    AxumPath(run_id): AxumPath<String>,
    Query(params): Query<RunCodeOutlineQuery>,
) -> Result<Json<CodeFileOutline>, (StatusCode, Json<serde_json::Value>)> {
    let envelope = state.store.current().await;
    let issue = find_issue_snapshot(&envelope, &run_id).ok_or_else(|| {
        code_graph_response(StatusCode::NOT_FOUND, "run_not_found", "run not found")
    })?;
    let workspace_path = workspace_path_for_issue(&envelope, issue).ok_or_else(|| {
        code_graph_response(
            StatusCode::NOT_FOUND,
            "workspace_not_found",
            "run workspace is not available",
        )
    })?;
    let raw_path = params
        .file_path
        .as_deref()
        .or(params.path.as_deref())
        .ok_or_else(|| {
            code_graph_response(
                StatusCode::BAD_REQUEST,
                "invalid_code_path",
                "`file_path` is required",
            )
        })?;
    let relative_path = validate_workspace_relative_path(raw_path)?;
    let file_path = contained_workspace_path(&workspace_path, &relative_path)?;
    let file_path = resolve_contained_workspace_file(&workspace_path, &file_path).await?;
    let repo_id = run_repository_id(
        params.repo_id,
        &workspace_path,
        state.memory_config.as_ref(),
        issue.repository_binding.as_ref(),
    )
    .await?;
    let selected_config = match (repo_id.as_deref(), state.memory_config.clone()) {
        (Some(repo_id), Some(config)) => {
            Some(code_memory_for_live_graph_read(&config, repo_id).await?)
        }
        _ => None,
    };
    let max_file_bytes = selected_config
        .as_ref()
        .map(|config| config.code_intel.ast.max_file_bytes)
        .or_else(|| {
            state
                .memory_config
                .as_ref()
                .map(|config| config.code_intel.ast.max_file_bytes)
        })
        .unwrap_or(DEFAULT_AST_MAX_FILE_BYTES);
    let metadata = tokio::fs::metadata(&file_path).await.map_err(|_| {
        code_graph_response(
            StatusCode::NOT_FOUND,
            "code_file_not_found",
            "requested run file is not available",
        )
    })?;
    if metadata.len() > max_file_bytes {
        return Err(code_graph_response(
            StatusCode::BAD_REQUEST,
            "code_file_too_large",
            "requested run file exceeds the repository code-intelligence limit",
        ));
    }
    let run_identifier = issue.identifier.clone();
    if let (Some(repo_id), Some(config)) = (repo_id.clone(), selected_config.clone()) {
        let comparison_bases = comparison_bases_for_memory_config(&config);
        let overlay_run_identifier = run_identifier.clone();
        let overlay_relative_path = relative_path.clone();
        let snapshot = tokio::task::spawn_blocking(move || {
            let Ok(base) = comparison_bases.resolve(&overlay_run_identifier, &workspace_path)
            else {
                return Ok(None);
            };
            code_file_outline_from_workspace(
                &config,
                &repo_id,
                &workspace_path,
                &overlay_run_identifier,
                &base.merge_base,
                &overlay_relative_path,
            )
            .map(Some)
        })
        .await
        .unwrap_or_else(|error| {
            Err(CodeGraphProjectionError::InvalidRequest(format!(
                "code outline resolver task failed: {error}"
            )))
        });
        match snapshot {
            Ok(Some(snapshot)) => return Ok(Json(snapshot)),
            Ok(None) => {}
            Err(CodeGraphProjectionError::IndexUnavailable)
            | Err(CodeGraphProjectionError::RepoNotFound(_))
            | Err(CodeGraphProjectionError::RevisionNotFound(_))
            | Err(CodeGraphProjectionError::FileNotFound(_)) => {}
            Err(error) => return Err(code_graph_error(error)),
        }
    }
    let source = tokio::fs::read_to_string(&file_path).await.map_err(|_| {
        code_graph_response(
            StatusCode::NOT_FOUND,
            "code_file_not_found",
            "requested run file is not available",
        )
    })?;
    tokio::task::spawn_blocking(move || {
        code_file_outline_from_source(&run_identifier, repo_id, &relative_path, &source)
    })
    .await
    .unwrap_or_else(|error| {
        Err(MemoryError::InvalidInput(format!(
            "code outline parser task failed: {error}"
        )))
    })
    .map(Json)
    .map_err(code_graph_memory_error)
}

async fn get_run_code_diff_overlay(
    State(state): State<GatewayState>,
    AxumPath(run_id): AxumPath<String>,
    Query(params): Query<RunCodeDiffOverlayQuery>,
) -> Result<Json<CodeDiffOverlay>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_code_memory(&state)?;
    let envelope = state.store.current().await;
    let issue = find_issue_snapshot(&envelope, &run_id).ok_or_else(|| {
        code_graph_response(StatusCode::NOT_FOUND, "run_not_found", "run not found")
    })?;
    let workspace_path = workspace_path_for_issue(&envelope, issue).ok_or_else(|| {
        code_graph_response(
            StatusCode::NOT_FOUND,
            "workspace_not_found",
            "run workspace is not available",
        )
    })?;
    let repo_id = run_repository_id(
        params.repo_id,
        &workspace_path,
        Some(&config),
        issue.repository_binding.as_ref(),
    )
    .await?
    .ok_or_else(|| {
        code_graph_response(
            StatusCode::BAD_REQUEST,
            "repo_id_required",
            "run code diff overlay requires a repo id",
        )
    })?;
    let config = code_memory_for_live_graph_read(&config, &repo_id).await?;
    let comparison_bases = comparison_bases_for_memory_config(&config);
    let limit = params.limit.unwrap_or(500).clamp(1, 5_000);
    let overlay = tokio::task::spawn_blocking({
        let workspace_path = workspace_path.clone();
        let repo_id = repo_id.clone();
        let run_id = run_id.clone();
        move || {
            let base = comparison_bases
                .resolve(&run_id, &workspace_path)
                .map_err(CodeGraphProjectionError::InvalidRequest)?;
            code_graph_workspace_diff_overlay(
                &config,
                &repo_id,
                &workspace_path,
                &run_id,
                &base.merge_base,
                limit,
            )
        }
    })
    .await
    .unwrap_or_else(|error| {
        Err(CodeGraphProjectionError::InvalidRequest(format!(
            "code diff resolver task failed: {error}"
        )))
    })
    .map_err(code_graph_error)?;
    Ok(Json(overlay))
}

async fn get_run_code_graph(
    State(state): State<GatewayState>,
    AxumPath(run_id): AxumPath<String>,
    Query(params): Query<CodeGraphQuery>,
) -> Result<Json<CodeGraphSnapshot>, (StatusCode, Json<serde_json::Value>)> {
    let config = configured_code_memory(&state)?;
    let envelope = state.store.current().await;
    let issue = find_issue_snapshot(&envelope, &run_id).ok_or_else(|| {
        code_graph_response(StatusCode::NOT_FOUND, "run_not_found", "run not found")
    })?;
    let workspace_path = workspace_path_for_issue(&envelope, issue).ok_or_else(|| {
        code_graph_response(
            StatusCode::NOT_FOUND,
            "workspace_not_found",
            "run workspace is not available",
        )
    })?;
    let repo_id = run_repository_id(
        params.repo_id,
        &workspace_path,
        Some(&config),
        issue.repository_binding.as_ref(),
    )
    .await?
    .ok_or_else(|| {
        code_graph_response(
            StatusCode::BAD_REQUEST,
            "repo_id_required",
            "run code graph requires a repo id",
        )
    })?;
    let config = code_memory_for_live_graph_read(&config, &repo_id).await?;
    let options = CodeGraphSnapshotOptions {
        mode: parse_code_graph_mode(params.mode.as_deref())?,
        path: params.path,
        symbol_key: params.symbol_key,
        depth: params.depth.unwrap_or(1).clamp(1, 8),
        aggregate: parse_code_graph_aggregate(params.aggregate.as_deref())?,
        include_stale: params.include_stale.unwrap_or(false),
    };
    let comparison_bases = comparison_bases_for_memory_config(&config);
    let snapshot = tokio::task::spawn_blocking(move || {
        let base = comparison_bases
            .resolve(&run_id, &workspace_path)
            .map_err(CodeGraphProjectionError::InvalidRequest)?;
        code_graph_workspace_snapshot(
            &config,
            &repo_id,
            &workspace_path,
            &run_id,
            &base.merge_base,
            options,
        )
    })
    .await
    .unwrap_or_else(|error| {
        Err(CodeGraphProjectionError::InvalidRequest(format!(
            "code graph resolver task failed: {error}"
        )))
    })
    .map(Json)
    .map_err(code_graph_error)?;
    Ok(snapshot)
}

fn revision_param(
    canonical: Option<String>,
    alias: Option<String>,
    name: &str,
) -> Result<String, (StatusCode, Json<serde_json::Value>)> {
    canonical
        .or(alias)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            code_graph_response(
                StatusCode::BAD_REQUEST,
                "revision_required",
                &format!("`{name}` is required"),
            )
        })
}

fn parse_code_graph_mode(
    value: Option<&str>,
) -> Result<CodeGraphMode, (StatusCode, Json<serde_json::Value>)> {
    match value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("atlas") => Ok(CodeGraphMode::Atlas),
        Some("file") => Ok(CodeGraphMode::File),
        Some("neighborhood") => Ok(CodeGraphMode::Neighborhood),
        Some(_) => Err(code_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_code_graph_mode",
            "unsupported code graph mode",
        )),
    }
}

fn parse_code_graph_aggregate(
    value: Option<&str>,
) -> Result<Option<CodeGraphAggregate>, (StatusCode, Json<serde_json::Value>)> {
    match value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None => Ok(None),
        Some("directory") => Ok(Some(CodeGraphAggregate::Directory)),
        Some("community") => Ok(Some(CodeGraphAggregate::Community)),
        Some(_) => Err(code_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_code_graph_aggregate",
            "unsupported code graph aggregate",
        )),
    }
}

fn validate_workspace_relative_path(
    raw_path: &str,
) -> Result<String, (StatusCode, Json<serde_json::Value>)> {
    let path = StdPath::new(raw_path);
    if path.is_absolute() {
        return Err(code_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_code_path",
            "absolute paths are not allowed",
        ));
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => {
                parts.push(part.to_string_lossy().to_string());
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                return Err(code_graph_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_code_path",
                    "parent traversal is not allowed",
                ));
            }
            _ => {
                return Err(code_graph_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_code_path",
                    "unsupported path component",
                ));
            }
        }
    }
    if parts.is_empty() {
        Err(code_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_code_path",
            "path must not be empty",
        ))
    } else {
        Ok(parts.join("/"))
    }
}

fn contained_workspace_path(
    workspace_path: &StdPath,
    relative_path: &str,
) -> Result<PathBuf, (StatusCode, Json<serde_json::Value>)> {
    let root = normalize_path(workspace_path);
    let candidate = normalize_path(&root.join(relative_path));
    if candidate.starts_with(&root) {
        Ok(candidate)
    } else {
        Err(code_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_code_path",
            "path is outside the workspace",
        ))
    }
}

async fn resolve_contained_workspace_file(
    workspace_path: &StdPath,
    file_path: &StdPath,
) -> Result<PathBuf, (StatusCode, Json<serde_json::Value>)> {
    let root = tokio::fs::canonicalize(workspace_path).await.map_err(|_| {
        code_graph_response(
            StatusCode::NOT_FOUND,
            "workspace_not_found",
            "run workspace is not available",
        )
    })?;
    let resolved = tokio::fs::canonicalize(file_path).await.map_err(|_| {
        code_graph_response(
            StatusCode::NOT_FOUND,
            "code_file_not_found",
            "requested run file is not available",
        )
    })?;
    if resolved.starts_with(&root) {
        Ok(resolved)
    } else {
        Err(code_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_code_path",
            "path is outside the workspace",
        ))
    }
}

fn code_repo_id_for_workspace(
    workspace_path: &StdPath,
    config: Option<&MemoryConfig>,
) -> Option<String> {
    if let Some(config) = config {
        let workspace_remote =
            command_single_line(workspace_path, "git", &["remote", "get-url", "origin"])
                .ok()
                .map(|remote| normalize_git_remote(&remote));
        for (repository_id, source) in &config.repository_sources {
            let source_root = std::fs::canonicalize(&source.root).ok();
            let same_workspace = source_root == std::fs::canonicalize(workspace_path).ok();
            let same_local_origin = workspace_remote
                .as_deref()
                .filter(|origin| StdPath::new(origin).is_absolute())
                .and_then(|origin| std::fs::canonicalize(origin).ok())
                .zip(source_root)
                .is_some_and(|(origin, root)| origin == root);
            let same_remote = workspace_remote.as_deref().is_some_and(|remote| {
                command_single_line(&source.root, "git", &["remote", "get-url", "origin"])
                    .is_ok_and(|source_remote| normalize_git_remote(&source_remote) == remote)
            });
            if same_workspace || same_local_origin || same_remote {
                return Some(repository_id.clone());
            }
        }
        if !config.repository_sources.is_empty() {
            return None;
        }
    }
    command_single_line(workspace_path, "git", &["remote", "get-url", "origin"])
        .ok()
        .as_deref()
        .and_then(repo_id_from_remote_url)
        .or_else(|| {
            workspace_path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.is_empty())
                .map(str::to_string)
        })
}

async fn run_repository_id(
    requested: Option<String>,
    workspace_path: &StdPath,
    config: Option<&MemoryConfig>,
    binding: Option<&RepositoryBindingOutcome>,
) -> Result<Option<String>, (StatusCode, Json<serde_json::Value>)> {
    let bound = binding
        .and_then(|binding| binding.repository_id())
        .map(|repository_id| repository_id.as_str().to_owned());
    let fallback = if bound.is_none() {
        let workspace_path = workspace_path.to_path_buf();
        let config = config.cloned();
        Some(
            tokio::task::spawn_blocking(move || {
                code_repo_id_for_workspace(&workspace_path, config.as_ref())
            })
            .await
            .map_err(|error| {
                code_graph_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "repo_resolution_failed",
                    &format!("repository resolution task failed: {error}"),
                )
            })?,
        )
    } else {
        None
    };
    let bound = bound.or(fallback.flatten());
    if config.is_some_and(|config| !config.repository_sources.is_empty())
        && let Some(requested) = requested.as_deref()
    {
        match bound.as_deref() {
            Some(bound) if requested == bound => {}
            Some(_) => {
                return Err(code_graph_response(
                    StatusCode::BAD_REQUEST,
                    "repo_binding_mismatch",
                    "requested repository does not match the run workspace repository",
                ));
            }
            None => {
                return Err(code_graph_response(
                    StatusCode::BAD_REQUEST,
                    "repo_binding_unresolved",
                    "run workspace repository could not be resolved",
                ));
            }
        }
    }
    Ok(requested.or(bound))
}

fn normalize_git_remote(remote: &str) -> String {
    let mut value = remote.trim().to_string();
    for scheme in ["https://", "http://", "ssh://", "git://"] {
        if let Some(stripped) = value.strip_prefix(scheme) {
            value = stripped.to_string();
            break;
        }
    }
    if let Some(stripped) = value.strip_prefix("git@") {
        if let Some((host, path)) = stripped.split_once(':') {
            value = format!("{host}/{path}");
        } else if let Some((host, path)) = stripped.split_once('/') {
            value = format!("{host}/{path}");
        }
    }
    let value = value
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .trim_end_matches('/');
    let (host, path) = value.split_once('/').unwrap_or((value, ""));
    if path.is_empty() {
        host.to_ascii_lowercase()
    } else {
        format!("{}/{}", host.to_ascii_lowercase(), path)
    }
}

fn repo_id_from_remote_url(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches(".git").trim_end_matches('/');
    let name = trimmed
        .rsplit(['/', ':'])
        .next()
        .map(str::trim)
        .filter(|name| !name.is_empty())?;
    Some(name.to_string())
}

fn configured_code_memory(
    state: &GatewayState,
) -> Result<MemoryConfig, (StatusCode, Json<serde_json::Value>)> {
    state
        .memory_config
        .as_ref()
        .map(MemoryConfig::graph_read_config)
        .ok_or_else(|| {
            code_graph_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "memory_not_configured",
                "code graph endpoints require a configured memory catalog",
            )
        })
}

async fn code_memory_for_repository(
    mut config: MemoryConfig,
    repo_id: &str,
) -> Result<MemoryConfig, (StatusCode, Json<serde_json::Value>)> {
    if let Some(source) = config.repository_sources.get(repo_id) {
        config.repo_root = source.root.clone();
        config.code_index_target_branch = source.target_branch.clone();
        if config
            .code_refresh
            .get(repo_id)
            .is_some_and(|slot| slot.mirror_source.is_some())
        {
            return Ok(config);
        }
        let root = source.root.clone();
        let local_config = tokio::task::spawn_blocking(move || MemoryConfig::load(&root, None))
            .await
            .map_err(|error| {
                code_graph_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "memory_config_load_failed",
                    &format!("repository memory config task failed: {error}"),
                )
            })?
            .map_err(code_graph_memory_error)?;
        config.enabled = local_config.enabled;
        config.code_intel = local_config.code_intel;
        return Ok(config);
    }
    if !config.repository_sources.is_empty() {
        return Err(code_graph_response(
            StatusCode::BAD_REQUEST,
            "unknown_repository",
            &format!("unknown canonical repository id `{repo_id}`"),
        ));
    }
    Ok(config)
}

async fn code_memory_for_graph_read(
    config: &MemoryConfig,
    repo_id: &str,
) -> Result<MemoryConfig, (StatusCode, Json<serde_json::Value>)> {
    let config = code_memory_for_repository(config.clone(), repo_id).await?;
    if !config.enabled || !config.code_intel.enabled {
        return Err(code_graph_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "code_graph_unavailable",
            "code intelligence is disabled for the selected repository",
        ));
    }
    Ok(config)
}

async fn code_memory_for_live_graph_read(
    config: &MemoryConfig,
    repo_id: &str,
) -> Result<MemoryConfig, (StatusCode, Json<serde_json::Value>)> {
    let config = code_memory_for_graph_read(config, repo_id).await?;
    if !config.code_intel.ast.enabled {
        return Err(code_graph_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "code_graph_unavailable",
            "AST code intelligence is disabled for the selected repository",
        ));
    }
    Ok(config)
}

fn code_graph_error(error: CodeGraphProjectionError) -> (StatusCode, Json<serde_json::Value>) {
    let message = error.to_string();
    match error {
        CodeGraphProjectionError::IndexUnavailable => code_graph_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "code_graph_unavailable",
            &message,
        ),
        CodeGraphProjectionError::RepoNotFound(_) => {
            code_graph_response(StatusCode::NOT_FOUND, "code_repo_not_found", &message)
        }
        CodeGraphProjectionError::FileNotFound(_) => {
            code_graph_response(StatusCode::NOT_FOUND, "code_file_not_found", &message)
        }
        CodeGraphProjectionError::RevisionNotFound(_) => {
            code_graph_response(StatusCode::NOT_FOUND, "code_revision_not_found", &message)
        }
        CodeGraphProjectionError::SymbolNotFound(_) => {
            code_graph_response(StatusCode::NOT_FOUND, "code_symbol_not_found", &message)
        }
        CodeGraphProjectionError::InvalidRequest(_) => code_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_code_graph_request",
            &message,
        ),
        CodeGraphProjectionError::Memory(source) => code_graph_memory_error(source),
    }
}

fn code_graph_memory_error(error: MemoryError) -> (StatusCode, Json<serde_json::Value>) {
    match error {
        MemoryError::InvalidInput(_) => code_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_code_graph_request",
            "invalid code graph request",
        ),
        _ => code_graph_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "code_graph_error",
            "code graph projection failed",
        ),
    }
}

fn code_graph_response(
    status: StatusCode,
    code: &str,
    message: &str,
) -> (StatusCode, Json<serde_json::Value>) {
    (
        status,
        Json(json!({
            "error": {
                "code": code,
                "message": message
            }
        })),
    )
}

fn pull_request_from_url(url: &str) -> MemoryTaskPullRequest {
    let number = url
        .rsplit('/')
        .find_map(|segment| segment.parse::<u64>().ok())
        .unwrap_or(0);
    MemoryTaskPullRequest {
        number,
        title: String::new(),
        url: Some(url.to_string()),
        // No merge evidence on this path; the memory-backed row replaces
        // this one after capture and carries the real merge state.
        merged: true,
        merged_at: None,
    }
}

fn configured_memory(
    state: &GatewayState,
) -> Result<&MemoryConfig, (StatusCode, Json<serde_json::Value>)> {
    state.memory_config.as_ref().ok_or_else(|| {
        memory_graph_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "memory_not_configured",
            "memory graph endpoints require a configured memory catalog",
        )
    })
}

fn memory_graph_access(
    visibility: Option<&str>,
) -> Result<MemoryGraphAccess, (StatusCode, Json<serde_json::Value>)> {
    match visibility
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("all") | Some("all_accessible") => Ok(MemoryGraphAccess::AllAccessible),
        Some("public") => Ok(MemoryGraphAccess::Public),
        Some("private") => Err(memory_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_visibility",
            "`visibility=private` is ambiguous; omit the parameter or use `visibility=all_accessible` for the local accessible catalog",
        )),
        Some(other) => Err(memory_graph_response(
            StatusCode::BAD_REQUEST,
            "invalid_visibility",
            &format!("unsupported memory visibility `{other}`"),
        )),
    }
}

fn community_options(params: &MemoryGraphQuery) -> MemoryGraphCommunityOptions {
    MemoryGraphCommunityOptions {
        include_tags: params.include_tags.unwrap_or(false),
        include_citations: params.include_citations.unwrap_or(false),
        include_source_refs: params.include_source_refs.unwrap_or(false),
    }
}

fn memory_graph_error(error: MemoryGraphProjectionError) -> (StatusCode, Json<serde_json::Value>) {
    let message = error.to_string();
    match error {
        MemoryGraphProjectionError::BundleNotFound(_) => {
            memory_graph_response(StatusCode::NOT_FOUND, "bundle_not_found", &message)
        }
        MemoryGraphProjectionError::ConceptNotFound(_) => {
            memory_graph_response(StatusCode::NOT_FOUND, "concept_not_found", &message)
        }
        MemoryGraphProjectionError::Memory(source) => {
            let (status, code) = memory_graph_memory_error_status(&source);
            memory_graph_response(status, code, memory_graph_memory_error_message(&source))
        }
    }
}

fn memory_graph_memory_error_status(error: &MemoryError) -> (StatusCode, &'static str) {
    match error {
        MemoryError::InvalidInput(_) => (StatusCode::BAD_REQUEST, "invalid_memory_request"),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "memory_graph_error"),
    }
}

fn memory_graph_memory_error_message(error: &MemoryError) -> &'static str {
    match error {
        MemoryError::InvalidInput(_) => "invalid memory graph request",
        _ => "memory graph projection failed",
    }
}

fn memory_graph_response(
    status: StatusCode,
    code: &str,
    message: &str,
) -> (StatusCode, Json<serde_json::Value>) {
    (
        status,
        Json(json!({
            "error": {
                "code": code,
                "message": message
            }
        })),
    )
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct GatewayHealthzResponse {
    pub status: String,
    pub current_sequence: u64,
    pub published_at: DateTime<Utc>,
    pub issue_count: usize,
}

async fn healthz(State(state): State<GatewayState>) -> Json<GatewayHealthzResponse> {
    let envelope = state.store.current().await;
    Json(GatewayHealthzResponse {
        status: "ok".to_owned(),
        current_sequence: envelope.sequence,
        published_at: envelope.published_at,
        issue_count: envelope.snapshot.issue_count(),
    })
}

async fn control_snapshot(State(state): State<GatewayState>) -> Json<SnapshotEnvelope> {
    Json(state.store.current().await)
}

async fn dashboard_snapshot(State(state): State<GatewayState>) -> Json<DashboardSnapshot> {
    let envelope = state.store.current().await;
    Json(control_plane_to_dashboard_snapshot(&envelope))
}

async fn await_operator_delivery(
    received: tokio::sync::oneshot::Receiver<Result<(), String>>,
    delivery: &OperatorCommandFence,
    deadline: Duration,
) -> Result<Result<(), String>, ()> {
    tokio::pin!(received);
    match tokio::time::timeout(deadline, &mut received).await {
        Ok(result) => result.map_err(|_| ()),
        Err(_) if delivery.cancel() => Err(()),
        // The run loop has already claimed the command. Its result is now
        // authoritative; a timeout must not report failure before application.
        Err(_) => received.await.map_err(|_| ()),
    }
}

/// POST /api/v1/actions/dispatch
///
/// Validates the action against the current snapshot state, publishes an audit
/// event to the journal, and returns a receipt so callers can correlate with
/// follow-up events via the event stream.
async fn dispatch_action(
    State(state): State<GatewayState>,
    Json(action): Json<ActionDispatch>,
) -> impl IntoResponse {
    let envelope = state.store.current().await;
    if action.action_kind == ActionKind::HarnessOperation {
        let reject = |reason: String| {
            ActionReceipt::rejected(
                uuid::Uuid::new_v4().to_string(),
                action.correlation_id.clone(),
                action.action_kind,
                reason,
            )
        };
        let permission = state.action_handler.permission_for_action(&action);
        if !permission.allowed {
            return (
                StatusCode::FORBIDDEN,
                Json(
                    reject("permission denied for harness operation".into())
                        .with_permission(permission),
                ),
            );
        }
        let (issue_identifier, run_id, operation_id, arguments) =
            match harness_operation_action(&envelope, &action) {
                Ok(operation) => operation,
                Err(error) => {
                    let receipt = reject(error);
                    return (dispatch_rejection_status(&receipt), Json(receipt));
                }
            };
        let Some(commands) = &state.operator_commands else {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(reject("harness operation path is unavailable".into())),
            );
        };
        let Ok(permit) = commands.try_reserve() else {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(reject("harness operation path is unavailable".into())),
            );
        };
        // Reserve capacity, then validate authorization and audit before the
        // runtime can observe an effect. The permit prevents a queue-full race.
        let receipt = state
            .action_handler
            .dispatch(action.clone(), &envelope)
            .await;
        if receipt.status != ActionStatus::Accepted {
            return (dispatch_rejection_status(&receipt), Json(receipt));
        }
        let failed = |reason: String| {
            let mut failure = receipt.clone();
            failure.status = ActionStatus::Rejected;
            failure.reason = Some(reason);
            failure.expected_followup.clear();
            failure
        };
        let receipt_guard = OperatorCommandReceiptGuard(OperatorCommandFence::default());
        let (reply, received) = tokio::sync::oneshot::channel();
        permit.send(OperatorCommand::HarnessOperation {
            issue_identifier,
            run_id,
            operation_id,
            arguments,
            reply,
            delivery: receipt_guard.0.clone(),
        });
        let (status, final_receipt) =
            match tokio::time::timeout(Duration::from_secs(10), received).await {
                Ok(Ok(Ok(result))) => {
                    let mut completed = receipt.clone();
                    completed.result = Some(result);
                    (StatusCode::OK, completed)
                }
                Ok(Ok(Err(error))) => (StatusCode::CONFLICT, failed(error)),
                Ok(Err(_)) => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    failed("harness operation path closed; outcome is unknown".into()),
                ),
                Err(_) => (
                    StatusCode::GATEWAY_TIMEOUT,
                    failed("harness operation timed out; outcome is unknown".into()),
                ),
            };
        if let Err(error) =
            append_harness_operation_outcome(&state.journal, &action, &final_receipt).await
        {
            tracing::warn!(?error, "failed to journal harness operation outcome");
        }
        return (status, Json(final_receipt));
    }
    if matches!(
        action.action_kind,
        ActionKind::InputResponse | ActionKind::PlanDecision
    ) || (action.action_kind == ActionKind::ApprovalDecision
        && action.target_entity.entity_kind == EntityKind::Run)
    {
        let reject = |reason: String| {
            ActionReceipt::rejected(
                uuid::Uuid::new_v4().to_string(),
                action.correlation_id.clone(),
                action.action_kind,
                reason,
            )
        };
        let permission = state.action_handler.permission_for_action(&action);
        if !permission.allowed {
            let receipt = reject("permission denied for operator response".into())
                .with_permission(permission);
            return (StatusCode::FORBIDDEN, Json(receipt));
        }
        let (interaction, answer) = match operator_action(&envelope, &action) {
            Ok(value) => value,
            Err(error) => {
                let receipt = reject(error);
                return (dispatch_rejection_status(&receipt), Json(receipt));
            }
        };
        let Some(commands) = &state.operator_commands else {
            let receipt = reject("operator response path is unavailable".into());
            return (StatusCode::SERVICE_UNAVAILABLE, Json(receipt));
        };
        let receipt_guard = OperatorCommandReceiptGuard(OperatorCommandFence::default());
        let (reply, received) = tokio::sync::oneshot::channel();
        if commands
            .try_send(OperatorCommand::Response {
                interaction,
                answer,
                reply,
                delivery: receipt_guard.0.clone(),
            })
            .is_err()
        {
            let receipt = reject("operator response path is unavailable".into());
            return (StatusCode::SERVICE_UNAVAILABLE, Json(receipt));
        }
        match await_operator_delivery(received, &receipt_guard.0, Duration::from_secs(30)).await {
            Ok(Ok(())) => {
                let receipt = state.action_handler.dispatch(action, &envelope).await;
                return (StatusCode::OK, Json(receipt));
            }
            Ok(Err(error)) => {
                let receipt = reject(error);
                return (StatusCode::CONFLICT, Json(receipt));
            }
            Err(()) => {
                let receipt = reject("operator response delivery timed out".into());
                return (StatusCode::SERVICE_UNAVAILABLE, Json(receipt));
            }
        }
    }
    let receipt = state.action_handler.dispatch(action, &envelope).await;

    match receipt.status {
        ActionStatus::Accepted => (StatusCode::OK, Json(receipt)),
        ActionStatus::Rejected => {
            let status = dispatch_rejection_status(&receipt);
            (status, Json(receipt))
        }
    }
}

async fn append_harness_operation_outcome(
    journal: &InMemoryEventJournal,
    action: &ActionDispatch,
    receipt: &ActionReceipt,
) -> Result<(), JournalError> {
    let kind = if receipt.status == ActionStatus::Accepted {
        EventKind::GatewayActionCompleted {
            action: action.action_kind.to_string(),
        }
    } else {
        EventKind::GatewayActionFailed {
            action: action.action_kind.to_string(),
            reason: receipt
                .reason
                .clone()
                .unwrap_or_else(|| "operation failed".into()),
        }
    };
    journal.append(
        EventRecord::builder()
            .actor(EventActor::system("gateway"))
            .correlation_id(action.correlation_id.clone())
            .entity_ref(EntityRef {
                kind: EntityKind::Run,
                id: action.target_entity.entity_id.clone(),
                identifier: None,
            })
            .kind(kind)
            .summary(format!("Harness operation {}", if receipt.status == ActionStatus::Accepted { "completed" } else { "failed" }))
            .payload(serde_json::json!({
                "action_id": receipt.action_id,
                "correlation_id": action.correlation_id,
                "status": if receipt.status == ActionStatus::Accepted { "completed" } else { "failed" },
                "reason": receipt.reason,
            }))
            .build()
    ).await.map(|_| ())
}

fn harness_operation_action(
    envelope: &SnapshotEnvelope,
    action: &ActionDispatch,
) -> Result<(String, String, String, serde_json::Value), String> {
    if action.target_entity.entity_kind != EntityKind::Run
        || action.idempotency_key.is_some()
        || action.correlation_id.trim().is_empty()
    {
        return Err(
            "harness operation requires a run target, correlation and no replay key".into(),
        );
    }
    let payload = action
        .payload
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .ok_or("harness operation payload is missing")?;
    if payload.len() != 3
        || payload
            .keys()
            .any(|key| !matches!(key.as_str(), "run_id" | "operation_id" | "arguments"))
    {
        return Err("harness operation payload contains unsupported fields".into());
    }
    let run_id = payload
        .get("run_id")
        .and_then(serde_json::Value::as_str)
        .filter(|run_id| !run_id.is_empty() && run_id.len() <= 1024)
        .ok_or("run_id is missing or invalid")?;
    let operation_id = payload
        .get("operation_id")
        .and_then(serde_json::Value::as_str)
        .ok_or("operation_id is missing")?;
    let arguments = payload
        .get("arguments")
        .filter(|arguments| {
            serde_json::to_vec(arguments).is_ok_and(|bytes| bytes.len() <= 16 * 1024)
        })
        .ok_or("operation arguments exceed limits")?;
    let issue = find_issue_snapshot(envelope, &action.target_entity.entity_id)
        .ok_or("target run not found")?;
    if issue.runtime_state != ControlPlaneIssueRuntimeState::Running
        || issue.harness_capability.as_ref().is_none_or(|capability| {
            capability.harness != "acp"
                || capability.run_binding_id.as_deref() != Some(run_id)
                || !capability
                    .operations
                    .iter()
                    .any(|operation| operation.operation_id == operation_id)
        })
    {
        return Err("operation is not enabled on the active ACP run".into());
    }
    Ok((
        issue.identifier.clone(),
        run_id.into(),
        operation_id.into(),
        arguments.clone(),
    ))
}

fn operator_action(
    envelope: &SnapshotEnvelope,
    action: &ActionDispatch,
) -> Result<
    (
        crate::opensymphony_gateway_schema::approval::OperatorInteraction,
        crate::opensymphony_gateway_schema::approval::OperatorAnswer,
    ),
    String,
> {
    use crate::opensymphony_gateway_schema::approval::{
        OperatorAnswer, OperatorInteractionKind, OperatorQuestionAnswer,
    };
    if action.target_entity.entity_kind != EntityKind::Run
        || action.idempotency_key.is_some()
        || action.correlation_id.trim().is_empty()
    {
        return Err(
            "operator response requires a run target, unique correlation and no replay key".into(),
        );
    }
    let payload = action
        .payload
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .ok_or("operator response payload is missing")?;
    let issue = find_issue_snapshot(envelope, &action.target_entity.entity_id)
        .ok_or("target run not found")?;
    let request_id = payload
        .get("request_id")
        .and_then(serde_json::Value::as_str)
        .ok_or("request_id is missing")?;
    let request = issue
        .operator_interactions
        .iter()
        .find(|request| request.request_id == request_id)
        .ok_or("operator request is stale or already answered")?;
    if request.issue_id
        != payload
            .get("issue_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
        || request.run_id
            != payload
                .get("run_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
        || request.session_id
            != payload
                .get("session_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
        || Some(request.generation)
            != payload
                .get("generation")
                .and_then(serde_json::Value::as_u64)
        || payload.get("rpc_id").and_then(serde_json::Value::as_str)
            != Some(request.rpc_id.as_str())
        || request.expires_at <= Utc::now()
    {
        return Err("operator request binding is stale or expired".into());
    }
    let answer = match (request.kind, action.action_kind) {
        (OperatorInteractionKind::Permission, ActionKind::ApprovalDecision) => {
            let decision = payload
                .get("decision")
                .and_then(serde_json::Value::as_str)
                .ok_or("approval decision is missing")?;
            if decision == "cancelled" {
                OperatorAnswer::Cancel
            } else {
                if !matches!(decision, "approved" | "rejected") {
                    return Err("invalid approval decision".into());
                }
                let id = payload
                    .get("option_id")
                    .and_then(serde_json::Value::as_str)
                    .ok_or("permission option_id is required")?;
                let option = request.options.iter().find(|option| {
                    option.id == id
                        && match decision {
                            "approved" => {
                                matches!(option.kind.as_str(), "allow_once" | "allow_always")
                            }
                            _ => matches!(option.kind.as_str(), "reject_once" | "reject_always"),
                        }
                });
                OperatorAnswer::Permission {
                    option_id: option
                        .ok_or("offered permission option is missing or invalid")?
                        .id
                        .clone(),
                }
            }
        }
        (OperatorInteractionKind::Question, ActionKind::InputResponse) => {
            match payload
                .get("outcome")
                .and_then(serde_json::Value::as_str)
                .ok_or("question outcome is missing")?
            {
                "answered" => OperatorAnswer::Question {
                    answers: serde_json::from_value::<Vec<OperatorQuestionAnswer>>(
                        payload
                            .get("answers")
                            .cloned()
                            .ok_or("question answers are missing")?,
                    )
                    .map_err(|_| "invalid question answer structure")?,
                },
                "declined" => OperatorAnswer::Decline,
                "cancelled" => OperatorAnswer::Cancel,
                _ => return Err("invalid question outcome".into()),
            }
        }
        (OperatorInteractionKind::PlanApproval, ActionKind::PlanDecision) => {
            match payload
                .get("decision")
                .and_then(serde_json::Value::as_str)
                .ok_or("plan decision is missing")?
            {
                "approved" => OperatorAnswer::Plan { accepted: true },
                "rejected" => OperatorAnswer::Plan { accepted: false },
                "cancelled" => OperatorAnswer::Cancel,
                _ => return Err("invalid plan decision".into()),
            }
        }
        _ => return Err("response kind does not match pending interaction".into()),
    };
    Ok((request.clone(), answer))
}

/// Map rejection reasons to granular HTTP status codes so API consumers can
/// distinguish retryable vs. non-retryable failures without parsing the receipt.
fn dispatch_rejection_status(receipt: &ActionReceipt) -> StatusCode {
    let Some(ref reason) = receipt.reason else {
        return StatusCode::BAD_REQUEST;
    };
    let lower = reason.to_lowercase();
    if lower.contains("permission denied") {
        StatusCode::FORBIDDEN
    } else if lower.contains("duplicate idempotency key") {
        StatusCode::CONFLICT
    } else if lower.contains("not found") {
        StatusCode::NOT_FOUND
    } else if lower.contains("already active")
        || lower.contains("unsafe in state")
        || lower.contains("only valid on")
    {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::BAD_REQUEST
    }
}

async fn control_events(
    State(state): State<GatewayState>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let store = state.store.clone();
    let mut receiver = store.subscribe();
    let initial = store.current().await;
    let stream = stream! {
        let mut last_sent_sequence = initial.sequence;
        if let Some(event) = control_snapshot_event(&initial) {
            yield Ok(event);
        }
        loop {
            match receiver.recv().await {
                Ok(envelope) => {
                    if envelope.sequence <= last_sent_sequence {
                        continue;
                    }
                    last_sent_sequence = envelope.sequence;
                    if let Some(event) = control_snapshot_event(&envelope) {
                        yield Ok(event);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let latest = store.current().await;
                    if latest.sequence > last_sent_sequence {
                        last_sent_sequence = latest.sequence;
                        if let Some(event) = control_snapshot_event(&latest) {
                            yield Ok(event);
                        }
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(CONTROL_PLANE_KEEPALIVE_INTERVAL)
            .text("keepalive"),
    )
}

fn control_snapshot_event(envelope: &SnapshotEnvelope) -> Option<Event> {
    let payload = serde_json::to_string(envelope).ok()?;
    Some(
        Event::default()
            .event("snapshot")
            .id(envelope.sequence.to_string())
            .data(payload),
    )
}

/// SSE journal event stream: `GET /api/v1/events`
///
/// Streams committed journal events as Server-Sent Events. Unlike the old
/// snapshot-based stream, this endpoint delivers individual journal events
/// with stable IDs, monotonic sequence numbers, and typed payloads.
async fn events(
    State(state): State<GatewayState>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let journal = state.journal.clone();
    let stream = stream! {
        // Subscribe first to avoid a race window where events appended between
        // latest_cursor() and subscribe() would be broadcast before the receiver
        // exists and permanently lost.
        let mut receiver = journal.subscribe();
        let mut last_sequence = 0;
        let partition = "events".to_string();

        // Deliver historical events from the backlog before entering the live loop.
        // Query from cursor 0 to get all available events in the journal.
        let mut backlog_cursor = StreamCursor::new(0, &partition);
        let mut backlog_max_sequence: Option<u64> = None;
        loop {
            match journal.query_after(&backlog_cursor, GATEWAY_EVENT_PAGE_LIMIT).await {
                Ok(page) => {
                    for event in &page.events {
                        // Only deliver events that weren't already seen via broadcast.
                        if backlog_max_sequence.is_none_or(|max| event.sequence > max) {
                            match serde_json::to_string(event) {
                                Ok(json) => {
                                    yield Ok(Event::default().event("event").data(json));
                                }
                                Err(e) => {
                                    tracing::warn!(
                                        event_id = %event.event_id,
                                        error = %e,
                                        "Failed to serialize SSE backlog event"
                                    );
                                    let error_json = serialize_stream_error(
                                        &StreamError::server_error(
                                            "Failed to serialize SSE backlog event",
                                        ),
                                    );
                                    yield Ok(Event::default().event("error").data(error_json));
                                }
                            }
                        }
                        backlog_max_sequence = Some(
                            backlog_max_sequence.map_or(event.sequence, |max| max.max(event.sequence))
                        );
                    }
                    if !page.has_more {
                        break;
                    }
                    if let Some(ref next) = page.next_cursor {
                        backlog_cursor = next.clone();
                    } else {
                        break;
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        error = ?e,
                        cursor = backlog_cursor.sequence,
                        "Backlog query failed for SSE stream"
                    );
                    let error_json = serialize_stream_error(&stream_error_from_journal_error(
                        &e,
                        backlog_cursor.sequence,
                    ));
                    yield Ok(Event::default().event("error").data(error_json));
                    break;
                }
            }
        }

        // Update last_sequence to the highest backlog sequence delivered,
        // so the live loop skips events we already sent from the backlog.
        if let Some(max_seq) = backlog_max_sequence {
            last_sequence = last_sequence.max(max_seq);
        }

        // Now listen for live events, skipping anything already delivered from backlog.
        loop {
            match receiver.recv().await {
                Ok(Ok(event)) => {
                    if event.sequence <= last_sequence {
                        continue;
                    }
                    // Skip events from other partitions so terminal frames do
                    // not advance the public control-event stream cursor.
                    if event.kind.default_partition() != partition {
                        continue;
                    }
                    last_sequence = event.sequence;
                    match serde_json::to_string(&event) {
                        Ok(json) => {
                            yield Ok(Event::default().event("event").data(json));
                        }
                        Err(e) => {
                            tracing::warn!(
                                error = %e,
                                sequence = event.sequence,
                                "Failed to serialize SSE journal event"
                            );
                            let error_json = serde_json::to_string(&StreamError::server_error(
                                "Failed to serialize journal event",
                            ))
                            .expect("serialization of derived Serialize type should never fail");
                            yield Ok(Event::default().event("error").data(error_json));
                        }
                    }
                }
                Ok(Err(ref err)) => {
                    let err_json = serde_json::to_string(err).expect("serialization of derived Serialize type should never fail");
                    yield Ok(Event::default().event("error").data(err_json));
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    // Paginate through all lagged events to avoid gaps when
                    // the backlog exceeds a single page limit.
                    let mut recovery_cursor =
                        StreamCursor::new(last_sequence, &partition);
                    loop {
                        match journal
                            .query_after(&recovery_cursor, GATEWAY_EVENT_PAGE_LIMIT)
                            .await
                        {
                            Ok(page) => {
                                for event in &page.events {
                                    if event.sequence > last_sequence {
                                        last_sequence = event.sequence;
                                        match serde_json::to_string(event) {
                                            Ok(json) => {
                                                yield Ok(Event::default().event("event").data(json));
                                            }
                                            Err(e) => {
                                                tracing::warn!(
                                                    event_id = %event.event_id,
                                                    error = %e,
                                                    "Failed to serialize SSE lag recovery event"
                                                );
                                                let error_json = serde_json::to_string(&StreamError::server_error(
                                                    "Failed to serialize lag recovery event",
                                                ))
                                                .expect("serialization of derived Serialize type should never fail");
                                                yield Ok(Event::default().event("error").data(error_json));
                                            }
                                        }
                                    }
                                }
                                if !page.has_more {
                                    break;
                                }
                                if let Some(ref next) = page.next_cursor {
                                    recovery_cursor = next.clone();
                                } else {
                                    break;
                                }
                            }
                            Err(e) => {
                                tracing::warn!(
                                    error = ?e,
                                    cursor = recovery_cursor.sequence,
                                    "Lag recovery failed for SSE stream"
                                );
                                let error_json = serialize_stream_error(&stream_error_from_journal_error(
                                    &e,
                                    recovery_cursor.sequence,
                                ));
                                yield Ok(Event::default().event("error").data(error_json));
                                break;
                            }
                        }
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(GATEWAY_KEEPALIVE_INTERVAL)
            .text("keepalive"),
    )
}

/// Cursor-based event journal query: `GET /api/v1/event-journal?cursor=<sequence>&partition=<name>&limit=<n>`
async fn event_journal_query(
    State(state): State<GatewayState>,
    Query(params): Query<EventJournalQueryParams>,
) -> Result<Json<EventPage>, (StatusCode, Json<JournalError>)> {
    let cursor = StreamCursor::new(params.cursor, &params.partition);
    let limit = params.limit.clamp(1, GATEWAY_EVENT_PAGE_LIMIT);
    match state.journal.query_after(&cursor, limit).await {
        Ok(page) => Ok(Json(page)),
        Err(err) => {
            let status = match &err {
                JournalError::InvalidCursor { .. } => StatusCode::BAD_REQUEST,
                JournalError::PartitionNotFound { .. } => StatusCode::NOT_FOUND,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            Err((status, Json(err)))
        }
    }
}

async fn read_ws_init_message(
    socket: &mut WebSocket,
    connection_id: &str,
) -> Option<(StreamCursor, String)> {
    let init_deadline = tokio::time::Instant::now() + GATEWAY_WS_INIT_TIMEOUT;

    loop {
        let remaining = init_deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            tracing::warn!(
                connection_id = %connection_id,
                "Init message timed out; closing WebSocket connection"
            );
            let _ = send_ws_server_error(
                socket,
                "Init message not received within timeout; connection closed",
            )
            .await;
            return None;
        }

        match tokio::time::timeout(remaining, socket.recv()).await {
            Ok(Some(Ok(msg))) => match msg {
                Message::Text(_) => match parse_init_message(&msg) {
                    Ok(init) => return Some(init),
                    Err(err) => {
                        tracing::warn!(
                            connection_id = %connection_id,
                            error = %err,
                            "Failed to parse init message, closing connection"
                        );
                        let _ = send_ws_server_error(socket, "Failed to parse init message").await;
                        return None;
                    }
                },
                Message::Ping(payload) => {
                    // Keep the connection alive while waiting for the init message.
                    let _ = socket.send(Message::Pong(payload)).await;
                }
                Message::Pong(_) | Message::Binary(_) => {}
                Message::Close(_) => {
                    tracing::info!(
                        connection_id = %connection_id,
                        "Client closed connection before sending init message"
                    );
                    return None;
                }
            },
            Ok(Some(Err(err))) => {
                tracing::warn!(
                    connection_id = %connection_id,
                    error = %err,
                    "WebSocket error during init read, closing connection"
                );
                return None;
            }
            Ok(None) => {
                tracing::info!(
                    connection_id = %connection_id,
                    "Client closed connection before sending init message"
                );
                return None;
            }
            Err(_) => {
                tracing::warn!(
                    connection_id = %connection_id,
                    "Init message timed out; closing WebSocket connection"
                );
                let _ = send_ws_server_error(
                    socket,
                    "Init message not received within timeout; connection closed",
                )
                .await;
                return None;
            }
        }
    }
}

async fn create_ws_event_stream(
    socket: &mut WebSocket,
    broker: &StreamBroker,
    cursor: &StreamCursor,
) -> Option<EventStream> {
    match broker.create_stream(cursor) {
        Ok(stream) => Some(stream),
        Err(err) => {
            let _ = send_ws_stream_error(socket, &err).await;
            None
        }
    }
}

async fn replay_ws_events_from_cursor(
    socket: &mut WebSocket,
    journal: &InMemoryEventJournal,
    mut cursor: StreamCursor,
    replay_kind: WsReplayKind,
) -> Option<u64> {
    let mut last_sequence = cursor.sequence;

    loop {
        match journal.query_after(&cursor, GATEWAY_EVENT_PAGE_LIMIT).await {
            Ok(page) => {
                for event in &page.events {
                    if !send_ws_event(socket, event, replay_kind).await {
                        return None;
                    }
                    last_sequence = event.sequence.max(last_sequence);
                }
                if !page.has_more {
                    return Some(last_sequence);
                }
                if let Some(next) = page.next_cursor {
                    cursor = next;
                } else {
                    return Some(last_sequence);
                }
            }
            Err(journal_err) => {
                let stream_err = stream_error_from_journal_error(&journal_err, cursor.sequence);
                let _ = send_ws_stream_error(socket, &stream_err).await;
                tracing::warn!(
                    error = ?journal_err,
                    cursor_sequence = cursor.sequence,
                    replay_kind = replay_kind.label(),
                    "Journal query failed during WebSocket event replay"
                );
                return None;
            }
        }
    }
}

async fn forward_ws_live_events(
    socket: &mut WebSocket,
    journal: &InMemoryEventJournal,
    event_stream: &mut EventStream,
    partition: &str,
) {
    loop {
        match event_stream.recv().await {
            Some(Ok(event)) => {
                if !send_ws_event(socket, &event, WsReplayKind::Live).await {
                    break;
                }
            }
            Some(Err(err)) => {
                let _ = send_ws_stream_error(socket, &err).await;
                if !err.recoverable {
                    break;
                }

                let lag_cursor = StreamCursor::new(event_stream.last_sequence(), partition);
                let Some(last_sequence) = replay_ws_events_from_cursor(
                    socket,
                    journal,
                    lag_cursor,
                    WsReplayKind::LagRecovery,
                )
                .await
                else {
                    return;
                };
                event_stream.set_last_sequence(last_sequence);
            }
            None => break,
        }
    }
}

/// WebSocket event stream: `WS /api/v1/streams/events`
async fn event_stream_ws(
    State(state): State<GatewayState>,
    upgrade: axum::extract::ws::WebSocketUpgrade,
) -> impl IntoResponse {
    upgrade.on_upgrade(move |socket: WebSocket| {
        let journal = state.journal.clone();
        let broker = state.broker.clone();
        async move {
            let mut socket = socket;
            let connection_id: Arc<str> = Arc::from(format!("ws-{}", uuid::Uuid::new_v4()));
            broker.register_connection(connection_id.clone()).await;
            let _connection_guard =
                BrokerConnectionGuard::new(broker.clone(), connection_id.clone());

            let Some((cursor, partition)) = read_ws_init_message(&mut socket, &connection_id).await
            else {
                broker.unregister_connection(&connection_id).await;
                return;
            };

            let Some(mut event_stream) =
                create_ws_event_stream(&mut socket, &broker, &cursor).await
            else {
                broker.unregister_connection(&connection_id).await;
                return;
            };

            let backlog_cursor = StreamCursor::new(cursor.sequence, &partition);
            let Some(last_backlog_sequence) = replay_ws_events_from_cursor(
                &mut socket,
                &journal,
                backlog_cursor,
                WsReplayKind::Backlog,
            )
            .await
            else {
                broker.unregister_connection(&connection_id).await;
                return;
            };
            event_stream.set_last_sequence(last_backlog_sequence);

            forward_ws_live_events(&mut socket, &journal, &mut event_stream, &partition).await;
            broker.unregister_connection(&connection_id).await;
        }
    })
}

fn parse_init_message(
    msg: &Message,
) -> Result<(StreamCursor, String), Box<dyn std::error::Error + Send + Sync>> {
    let text = msg.to_text().map_err(|e: axum::Error| e.to_string())?;
    #[derive(serde::Deserialize)]
    struct InitMessage {
        #[serde(default)]
        cursor: u64,
        #[serde(default = "default_partition")]
        partition: String,
    }
    let init: InitMessage = serde_json::from_str(text).map_err(|e| e.to_string())?;
    Ok((
        StreamCursor::new(init.cursor, &init.partition),
        init.partition,
    ))
}

/// Query parameters for event journal endpoint.
#[derive(Debug, serde::Deserialize)]
struct EventJournalQueryParams {
    #[serde(default)]
    cursor: u64,
    #[serde(default = "default_partition")]
    partition: String,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_partition() -> String {
    "events".into()
}

fn default_limit() -> usize {
    50
}

// ── Read API helpers ──────────────────────────────────────────────────────────

fn find_issue_snapshot<'a>(
    envelope: &'a SnapshotEnvelope,
    run_id: &'a str,
) -> Option<&'a ControlPlaneIssueSnapshot> {
    envelope.snapshot.issues.iter().find(|issue| {
        issue.identifier.eq_ignore_ascii_case(run_id)
            || issue.conversation_id_suffix.eq_ignore_ascii_case(run_id)
    })
}

/// Resolve `..` and `.` components in a path without touching the filesystem.
///
/// A crafted path like `/tmp/opensymphony/../etc/passwd` becomes `/tmp/etc/passwd`.
fn normalize_path(path: &StdPath) -> PathBuf {
    let mut components: Vec<_> = path.components().collect();
    let is_absolute = components
        .first()
        .is_some_and(|c| matches!(c, std::path::Component::RootDir));

    let mut stack: Vec<_> = Vec::new();
    if is_absolute {
        // Preserve the leading root dir (first component); skip CurDir entries.
        stack.push(components.remove(0));
    }

    for comp in components {
        match &comp {
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                // Pop only if we are not at the root.
                if let Some(last) = stack.last()
                    && matches!(last, std::path::Component::RootDir)
                {
                    continue;
                }
                stack.pop();
            }
            _ => stack.push(comp),
        }
    }
    stack.into_iter().collect()
}

#[derive(Debug, Clone)]
struct WorkspaceRunFileChange {
    path: String,
    query_path: String,
    previous_path: Option<String>,
    status_code: String,
    change_kind: ControlPlaneFileChangeKind,
    lines_added: u32,
    lines_removed: u32,
    snapshot_diff: Option<String>,
}

fn workspace_path_for_issue(
    envelope: &SnapshotEnvelope,
    issue: &ControlPlaneIssueSnapshot,
) -> Option<PathBuf> {
    if issue.workspace_path_suffix.is_empty() || issue.workspace_path_suffix == "-" {
        return None;
    }

    let suffix = StdPath::new(&issue.workspace_path_suffix);
    let mut components = suffix.components();
    if !matches!(components.next(), Some(std::path::Component::Normal(_)))
        || components.next().is_some()
    {
        return None;
    }

    let root = normalize_path(StdPath::new(&envelope.snapshot.daemon.workspace_root));
    if root.as_os_str().is_empty() {
        return None;
    }
    let candidate = normalize_path(&root.join(&issue.workspace_path_suffix));
    candidate.starts_with(&root).then_some(candidate)
}

fn snapshot_fallback_file_changes(
    envelope: &SnapshotEnvelope,
    issue: &ControlPlaneIssueSnapshot,
) -> Vec<WorkspaceRunFileChange> {
    let workspace_root = &envelope.snapshot.daemon.workspace_root;
    issue
        .modified_files
        .iter()
        .map(|fc| {
            let path = sanitize_file_path(workspace_root, &fc.path);
            WorkspaceRunFileChange {
                query_path: path.clone(),
                path,
                previous_path: None,
                status_code: status_code_for_change_kind(fc.change_kind).to_owned(),
                change_kind: fc.change_kind,
                lines_added: fc.lines_added,
                lines_removed: fc.lines_removed,
                snapshot_diff: fc.diff.clone(),
            }
        })
        .collect()
}

fn workspace_pr_url_from_command(workspace_path: &StdPath, program: &str) -> Option<String> {
    command_single_line(
        workspace_path,
        program,
        &["pr", "view", "--json", "url", "--jq", ".url"],
    )
    .ok()
    .filter(|url| !url.is_empty())
}

/// Changed-file listing for one issue plus the comparison base the scan
/// resolved, so callers producing diffs can reuse it instead of re-probing.
struct IssueFileChangeSet {
    comparison_base: Option<WorkspaceComparisonBase>,
    files: Arc<Vec<WorkspaceRunFileChange>>,
}

/// Resolve the changed files for an issue: the git sweep runs on the
/// blocking pool and concurrent requests for the same workspace share one
/// sweep. Falls back to the snapshot's `modified_files` when the workspace
/// cannot be scanned.
async fn issue_file_changes_coalesced(
    scans: &WorkspaceScans,
    envelope: &SnapshotEnvelope,
    issue: &ControlPlaneIssueSnapshot,
) -> IssueFileChangeSet {
    if let Some(workspace_path) = workspace_path_for_issue(envelope, issue) {
        let outcome = scans.scan(workspace_path).await;
        match outcome.files {
            Ok(files) => {
                return IssueFileChangeSet {
                    comparison_base: outcome.comparison_base,
                    files,
                };
            }
            Err(error) => {
                tracing::debug!(
                    %error,
                    run_id = %issue.identifier,
                    "workspace scan unavailable; falling back to snapshot file changes"
                );
            }
        }
    }
    IssueFileChangeSet {
        comparison_base: None,
        files: Arc::new(snapshot_fallback_file_changes(envelope, issue)),
    }
}

#[cfg(test)]
fn build_workspace_run_file_changes(
    workspace_path: &StdPath,
) -> Result<Vec<WorkspaceRunFileChange>, String> {
    let comparison_base = workspace_comparison_base(workspace_path, None)?;
    build_workspace_run_file_changes_with_base(workspace_path, &comparison_base)
}

fn build_workspace_run_file_changes_with_base(
    workspace_path: &StdPath,
    comparison_base: &WorkspaceComparisonBase,
) -> Result<Vec<WorkspaceRunFileChange>, String> {
    let mut files = tracked_workspace_file_changes(workspace_path, comparison_base)?;
    files.extend(untracked_workspace_file_changes(workspace_path)?);
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkspaceComparisonBase {
    merge_base: String,
}

fn workspace_comparison_base(
    workspace_path: &StdPath,
    trusted_target_branch: Option<&Result<String, String>>,
) -> Result<WorkspaceComparisonBase, String> {
    let target_branch = match trusted_target_branch {
        Some(Ok(branch)) => branch.clone(),
        Some(Err(error)) => return Err(error.clone()),
        None => "develop".to_owned(),
    };
    let mut references = vec![format!("origin/{target_branch}"), target_branch];
    if trusted_target_branch.is_none() {
        references.extend([
            // Legacy workspaces without a trusted target may still expose
            // one of these refs.
            "origin/main".to_string(),
            "main".to_string(),
            "origin/master".to_string(),
            "master".to_string(),
            "origin/HEAD".to_string(),
            "HEAD".to_string(),
        ]);
    }
    for reference in references {
        if git_ref_exists(workspace_path, &reference)? {
            return Ok(WorkspaceComparisonBase {
                merge_base: command_single_line(
                    workspace_path,
                    "git",
                    &["merge-base", "HEAD", &reference],
                )?,
            });
        }
    }

    Err("no usable git comparison base found".to_owned())
}

fn tracked_workspace_file_changes(
    workspace_path: &StdPath,
    comparison_base: &WorkspaceComparisonBase,
) -> Result<Vec<WorkspaceRunFileChange>, String> {
    let output = command_output_args(
        workspace_path,
        "git",
        [
            "diff".to_owned(),
            "--name-status".to_owned(),
            "-z".to_owned(),
            "--find-renames".to_owned(),
            comparison_base.merge_base.clone(),
            "--".to_owned(),
        ],
    )?;
    // One batched numstat sweep for the whole tree. Running numstat per file
    // spawns a git subprocess per changed path, which dominates request
    // latency once a workspace accumulates more than a handful of edits.
    let numstat_output = command_output_args(
        workspace_path,
        "git",
        [
            "diff".to_owned(),
            "--numstat".to_owned(),
            "-z".to_owned(),
            "--find-renames".to_owned(),
            comparison_base.merge_base.clone(),
            "--".to_owned(),
        ],
    )?;
    let line_counts = parse_git_numstat_z(&numstat_output);
    let mut fields = output
        .split('\0')
        .filter(|field| !field.is_empty())
        .peekable();
    let mut files = Vec::new();

    while let Some(status_code) = fields.next() {
        if status_code.starts_with('R') || status_code.starts_with('C') {
            let previous_path = fields
                .next()
                .ok_or_else(|| "missing previous path for rename entry".to_owned())?;
            let query_path = fields
                .next()
                .ok_or_else(|| "missing current path for rename entry".to_owned())?;
            let (lines_added, lines_removed) =
                line_counts.get(query_path).copied().unwrap_or((0, 0));
            files.push(WorkspaceRunFileChange {
                path: query_path.to_owned(),
                query_path: query_path.to_owned(),
                previous_path: Some(previous_path.to_owned()),
                status_code: status_code.to_owned(),
                change_kind: change_kind_from_status(status_code),
                lines_added,
                lines_removed,
                snapshot_diff: None,
            });
        } else {
            let query_path = fields
                .next()
                .ok_or_else(|| "missing path for git diff entry".to_owned())?;
            let (lines_added, lines_removed) =
                line_counts.get(query_path).copied().unwrap_or((0, 0));
            files.push(WorkspaceRunFileChange {
                path: query_path.to_owned(),
                query_path: query_path.to_owned(),
                previous_path: None,
                status_code: status_code.to_owned(),
                change_kind: change_kind_from_status(status_code),
                lines_added,
                lines_removed,
                snapshot_diff: None,
            });
        }
    }

    Ok(files)
}

/// Parse `git diff --numstat -z` output into a map from current path to
/// `(lines_added, lines_removed)`.
///
/// Entry formats with `-z`:
/// - regular: `added\tremoved\tpath NUL`
/// - rename/copy: `added\tremoved\t NUL source NUL dest NUL` (empty path
///   field, followed by the two NUL-terminated paths)
///
/// Binary files report `-` for both counts and are recorded as `(0, 0)`.
fn parse_git_numstat_z(output: &str) -> HashMap<String, (u32, u32)> {
    let mut counts = HashMap::new();
    let mut fields = output.split('\0').peekable();
    while let Some(record) = fields.next() {
        if record.is_empty() {
            continue;
        }
        // Three-field split: the path column is the remainder, so file names
        // containing tabs stay intact.
        let mut columns = record.splitn(3, '\t');
        let lines_added = parse_numstat_count(columns.next());
        let lines_removed = parse_numstat_count(columns.next());
        match columns.next() {
            Some(path) if !path.is_empty() => {
                counts.insert(path.to_owned(), (lines_added, lines_removed));
            }
            Some(_) => {
                // Rename/copy: the record's path column is empty and the
                // source/destination paths follow as separate NUL fields.
                let _source = fields.next();
                if let Some(dest) = fields.next().filter(|dest| !dest.is_empty()) {
                    counts.insert(dest.to_owned(), (lines_added, lines_removed));
                }
            }
            None => {}
        }
    }
    counts
}

fn untracked_workspace_file_changes(
    workspace_path: &StdPath,
) -> Result<Vec<WorkspaceRunFileChange>, String> {
    let output = command_output_args(
        workspace_path,
        "git",
        ["ls-files", "--others", "--exclude-standard", "-z"],
    )?;

    let mut files = Vec::new();
    for query_path in output.split('\0').filter(|field| !field.is_empty()) {
        files.push(WorkspaceRunFileChange {
            path: query_path.to_owned(),
            query_path: query_path.to_owned(),
            previous_path: None,
            status_code: "??".to_owned(),
            change_kind: ControlPlaneFileChangeKind::Created,
            lines_added: count_untracked_lines(workspace_path, query_path).unwrap_or(0),
            lines_removed: 0,
            snapshot_diff: None,
        });
    }

    Ok(files)
}

fn parse_numstat_count(field: Option<&str>) -> u32 {
    match field.map(str::trim) {
        Some("-") | None => 0,
        Some(value) => value.parse().unwrap_or(0),
    }
}

fn count_untracked_lines(workspace_path: &StdPath, query_path: &str) -> Option<u32> {
    let bytes = std::fs::read(workspace_path.join(query_path)).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    Some(text.lines().count().min(u32::MAX as usize) as u32)
}

#[cfg(test)]
fn workspace_diff_for_change(
    workspace_path: &StdPath,
    change: &WorkspaceRunFileChange,
) -> Result<String, String> {
    let comparison_base = if change.status_code.starts_with("??") {
        None
    } else {
        Some(workspace_comparison_base(workspace_path, None)?)
    };
    workspace_diff_for_change_with_base(workspace_path, change, comparison_base.as_ref())
}

fn workspace_diff_for_change_with_base(
    workspace_path: &StdPath,
    change: &WorkspaceRunFileChange,
    comparison_base: Option<&WorkspaceComparisonBase>,
) -> Result<String, String> {
    if change.status_code.starts_with("??") {
        untracked_file_unified_diff(workspace_path, &change.query_path)
    } else {
        let comparison_base =
            comparison_base.ok_or_else(|| "missing git comparison base".to_owned())?;
        let mut args = vec![
            "diff".to_owned(),
            "--find-renames".to_owned(),
            comparison_base.merge_base.clone(),
            "--".to_owned(),
        ];
        if let Some(previous_path) = &change.previous_path {
            args.push(previous_path.clone());
        }
        args.push(change.query_path.clone());
        command_output_args(workspace_path, "git", args)
    }
}

fn untracked_file_unified_diff(
    workspace_path: &StdPath,
    query_path: &str,
) -> Result<String, String> {
    let bytes = std::fs::read(workspace_path.join(query_path))
        .map_err(|error| format!("failed to read untracked file {query_path}: {error}"))?;
    let text = if bytes.contains(&0) {
        String::new()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let lines = text.lines().collect::<Vec<_>>();
    let new_start = if lines.is_empty() { 0 } else { 1 };

    let mut diff = String::new();
    diff.push_str(&format!("diff --git a/{query_path} b/{query_path}\n"));
    diff.push_str("new file mode 100644\n");
    diff.push_str("index 0000000..0000000\n");
    diff.push_str("--- /dev/null\n");
    diff.push_str(&format!("+++ b/{query_path}\n"));
    diff.push_str(&format!("@@ -0,0 +{new_start},{} @@\n", lines.len()));
    for line in lines {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
    }
    Ok(diff)
}

async fn workspace_diff_for_change_async(
    workspace_path: PathBuf,
    change: WorkspaceRunFileChange,
    comparison_base: Option<WorkspaceComparisonBase>,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        workspace_diff_for_change_with_base(&workspace_path, &change, comparison_base.as_ref())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn change_kind_from_status(status_code: &str) -> ControlPlaneFileChangeKind {
    if status_code.starts_with('A') || status_code.starts_with("??") {
        ControlPlaneFileChangeKind::Created
    } else if status_code.starts_with('D') {
        ControlPlaneFileChangeKind::Removed
    } else {
        ControlPlaneFileChangeKind::Modified
    }
}

fn status_code_for_change_kind(kind: ControlPlaneFileChangeKind) -> &'static str {
    match kind {
        ControlPlaneFileChangeKind::Created => "A",
        ControlPlaneFileChangeKind::Modified => "M",
        ControlPlaneFileChangeKind::Removed => "D",
    }
}

fn git_ref_exists(workspace_path: &StdPath, reference: &str) -> Result<bool, String> {
    let output = command_output_args_allow_status(
        workspace_path,
        "git",
        ["rev-parse", "--verify", "--quiet", reference],
        &[1],
    )?;
    Ok(!output.trim().is_empty())
}

fn command_single_line(
    workspace_path: &StdPath,
    program: &str,
    args: &[&str],
) -> Result<String, String> {
    command_output_args(workspace_path, program, args.iter().copied())
        .map(|output| single_line(output.trim()))
}

fn command_output_args<I, S>(
    workspace_path: &StdPath,
    program: &str,
    args: I,
) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    command_output_args_allow_status(workspace_path, program, args, &[])
}

fn command_output_args_allow_status<I, S>(
    workspace_path: &StdPath,
    program: &str,
    args: I,
    allowed_status_codes: &[i32],
) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = Command::new(program)
        .args(args)
        .current_dir(workspace_path)
        .output()
        .map_err(|error| error.to_string())?;

    if output.status.success()
        || output
            .status
            .code()
            .is_some_and(|code| allowed_status_codes.contains(&code))
    {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = single_line(stderr.trim());
        if stderr.is_empty() {
            Err(format!("{program} exited with {}", output.status))
        } else {
            Err(stderr)
        }
    }
}

fn single_line(value: impl AsRef<str>) -> String {
    value
        .as_ref()
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_query_file_path(path: &str) -> String {
    normalize_path(StdPath::new(path))
        .to_string_lossy()
        .trim_start_matches('/')
        .to_string()
}

/// Strip the workspace root from a raw absolute path so that the public API
/// never leaks a local filesystem path outside the workspace boundary.
///
/// Normalizes `..` and `.` components in **both** the workspace root and the
/// candidate path before stripping, so that crafted paths such as
/// `/tmp/opensymphony/../etc/passwd` cannot bypass the workspace guard.
pub fn sanitize_file_path(workspace_root: &str, raw_path: &str) -> String {
    let root = normalize_path(StdPath::new(workspace_root));
    let raw = StdPath::new(raw_path);
    let normalized = if raw.is_absolute() {
        normalize_path(raw)
    } else {
        normalize_path(&root.join(raw))
    };

    normalized
        .strip_prefix(&root)
        .map(|rel: &StdPath| rel.to_string_lossy().to_string())
        .unwrap_or_else(|_| {
            // Out-of-workspace path: use the NORMALIZED path to extract the
            // basename, so that crafted paths like `/tmp/opensymphony/..` do
            // not leak traversal components (`..`) into the public API.
            normalized
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default()
        })
}

/// Resolve the requested path and verify it stays inside the assets directory.
fn resolve_safe_asset_path(assets_dir: &str, rest: &str) -> Option<PathBuf> {
    if StdPath::new(rest).is_absolute() {
        return None;
    }

    let base = StdPath::new(assets_dir);
    let candidate = base.join(rest);
    match (candidate.canonicalize(), base.canonicalize()) {
        (Ok(resolved), Ok(base_resolved)) => {
            if resolved == base_resolved || resolved.starts_with(&base_resolved) {
                Some(resolved)
            } else {
                None
            }
        }
        _ => {
            if candidate
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                None
            } else {
                Some(candidate)
            }
        }
    }
}

async fn serve_index_html(assets_dir: &str) -> Option<Response> {
    let index_path = StdPath::new(assets_dir).join("index.html");
    serve_file(&index_path).await.ok()
}

async fn web_asset_handler(
    State(state): State<GatewayState>,
    path: Option<AxumPath<String>>,
) -> Response {
    let Some(assets_dir) = state.web_assets_dir.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let rest = path.map(|p| p.0).unwrap_or_default();
    if rest.is_empty() {
        return serve_index_html(assets_dir)
            .await
            .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
    }

    let Some(safe_path) = resolve_safe_asset_path(assets_dir, &rest) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if safe_path.is_file() {
        return match serve_file(&safe_path).await {
            Ok(resp) => resp,
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
    }

    if !path_has_known_extension(&rest) {
        return serve_index_html(assets_dir)
            .await
            .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
    }

    StatusCode::NOT_FOUND.into_response()
}

const KNOWN_ASSET_MIME_TYPES: &[(&str, &str)] = &[
    ("html", "text/html; charset=utf-8"),
    ("css", "text/css; charset=utf-8"),
    ("js", "application/javascript; charset=utf-8"),
    ("json", "application/json"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("svg", "image/svg+xml"),
    ("ico", "image/x-icon"),
    ("woff", "font/woff"),
    ("woff2", "font/woff2"),
    ("ttf", "font/ttf"),
    ("eot", "application/vnd.ms-fontobject"),
    ("otf", "font/otf"),
    ("map", "application/json"),
    ("txt", "text/plain; charset=utf-8"),
    ("xml", "application/xml"),
    ("webp", "image/webp"),
    ("mp4", "video/mp4"),
    ("webm", "video/webm"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("flac", "audio/flac"),
    ("pdf", "application/pdf"),
    ("zip", "application/zip"),
    ("gz", "application/gzip"),
    ("tar", "application/x-tar"),
    ("bz2", "application/x-bzip2"),
];

fn path_has_known_extension(path: &str) -> bool {
    path.rsplit_once('.')
        .and_then(|(_, ext)| mime_type_for_extension(ext))
        .is_some()
}

async fn serve_file(path: &StdPath) -> Result<Response, std::io::Error> {
    let file = tokio::fs::File::open(path).await?;
    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);
    let content_type = mime_type(path);
    Ok(([(axum::http::header::CONTENT_TYPE, content_type)], body).into_response())
}

fn mime_type(path: &StdPath) -> &'static str {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(mime_type_for_extension)
        .unwrap_or("application/octet-stream")
}

fn mime_type_for_extension(extension: &str) -> Option<&'static str> {
    KNOWN_ASSET_MIME_TYPES
        .iter()
        .find_map(|(known, mime)| known.eq_ignore_ascii_case(extension).then_some(*mime))
}

fn map_file_change_kind(kind: ControlPlaneFileChangeKind) -> FileChangeKind {
    match kind {
        ControlPlaneFileChangeKind::Created => FileChangeKind::Created,
        ControlPlaneFileChangeKind::Modified => FileChangeKind::Modified,
        ControlPlaneFileChangeKind::Removed => FileChangeKind::Removed,
    }
}

// ── Project endpoints ─────────────────────────────────────────────────────────

async fn list_projects(State(store): State<SnapshotStore>) -> Json<ProjectList> {
    let envelope = store.current().await;
    let snapshot = &envelope.snapshot;
    let projects = if snapshot.issues.is_empty() {
        Vec::new()
    } else {
        let running = snapshot
            .issues
            .iter()
            .filter(|i| matches!(i.runtime_state, ControlPlaneIssueRuntimeState::Running))
            .count() as u32;
        let completed = snapshot
            .issues
            .iter()
            .filter(|i| matches!(i.last_outcome, ControlPlaneWorkerOutcome::Completed))
            .count() as u32;
        let failed = snapshot
            .issues
            .iter()
            .filter(|i| matches!(i.last_outcome, ControlPlaneWorkerOutcome::Failed))
            .count() as u32;

        vec![ProjectSummary {
            project_id: "default".into(),
            name: "OpenSymphony".into(),
            milestone_count: 0,
            issue_count: snapshot.issues.len() as u32,
            running_count: running,
            completed_count: completed,
            failed_count: failed,
        }]
    };

    Json(ProjectList {
        schema_version: SchemaVersion::v1(),
        projects,
    })
}

async fn get_project(
    State(store): State<SnapshotStore>,
    AxumPath(project_id): AxumPath<String>,
) -> impl IntoResponse {
    // Only the "default" project is supported; reject unknown project IDs.
    if project_id != "default" {
        return (
            StatusCode::NOT_FOUND,
            Json(ProjectDetail {
                schema_version: SchemaVersion::v1(),
                project_id,
                name: String::new(),
                milestone_count: 0,
                issue_count: 0,
                running_count: 0,
                completed_count: 0,
                failed_count: 0,
                summary: Some("Project not found".into()),
                milestones: Vec::new(),
            }),
        );
    }

    let envelope = store.current().await;
    let snapshot = &envelope.snapshot;
    let issue_count = snapshot.issues.len() as u32;
    let running = snapshot
        .issues
        .iter()
        .filter(|i| matches!(i.runtime_state, ControlPlaneIssueRuntimeState::Running))
        .count() as u32;
    let completed = snapshot
        .issues
        .iter()
        .filter(|i| matches!(i.last_outcome, ControlPlaneWorkerOutcome::Completed))
        .count() as u32;
    let failed = snapshot
        .issues
        .iter()
        .filter(|i| matches!(i.last_outcome, ControlPlaneWorkerOutcome::Failed))
        .count() as u32;

    (
        StatusCode::OK,
        Json(ProjectDetail {
            schema_version: SchemaVersion::v1(),
            project_id,
            name: "OpenSymphony".into(),
            milestone_count: 0,
            issue_count,
            running_count: running,
            completed_count: completed,
            failed_count: failed,
            summary: Some("Current workspace issues".into()),
            milestones: Vec::new(),
        }),
    )
}

// ── Task Graph endpoint ───────────────────────────────────────────────────────

async fn get_task_graph(
    State(state): State<GatewayState>,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    let generated_at = Utc::now();

    // Only the "default" project is supported; reject unknown project IDs.
    if project_id != "default" {
        return (
            StatusCode::NOT_FOUND,
            Json(TaskGraphSnapshot {
                schema_version: SchemaVersion::v1(),
                project_id,
                generated_at,
                nodes: Vec::new(),
                root_ids: Vec::new(),
            }),
        )
            .into_response();
    }

    let envelope = state.store.current().await;
    let snapshot = &envelope.snapshot;
    let identifiers = snapshot
        .issues
        .iter()
        .filter(|issue| {
            issue.project_slug.is_some()
                || !matches!(
                    issue.runtime_state,
                    ControlPlaneIssueRuntimeState::Completed
                )
        })
        .map(|issue| issue.identifier.clone())
        .collect::<Vec<_>>();

    let Some(linear_task_graph) = state.linear_task_graph.as_ref() else {
        // With no Linear client there is nothing to expand and no backlog to
        // discover, so an empty control plane is a valid empty project (200),
        // not a service failure. 503 is reserved for the case where the
        // control plane tracks issues that a missing client cannot resolve.
        let status = if identifiers.is_empty() {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        return (
            status,
            Json(TaskGraphSnapshot {
                schema_version: SchemaVersion::v1(),
                project_id,
                generated_at,
                nodes: Vec::new(),
                root_ids: Vec::new(),
            }),
        )
            .into_response();
    };

    // No early return on empty identifiers when a client exists: even with
    // nothing tracked by the control plane, the project can still have
    // backlog-state issues that the task graph renders in its Backlog pane.
    let linear_issues = match linear_task_graph.task_graph_issues(&identifiers).await {
        Ok(issues) => issues,
        Err(error) => {
            tracing::warn!(error = %error, "failed to load task graph dependencies from Linear");
            return (
                StatusCode::BAD_GATEWAY,
                Json(TaskGraphSnapshot {
                    schema_version: SchemaVersion::v1(),
                    project_id,
                    generated_at,
                    nodes: Vec::new(),
                    root_ids: Vec::new(),
                }),
            )
                .into_response();
        }
    };

    let issue_node_ids = linear_issues
        .iter()
        .map(|issue| issue.identifier.clone())
        .collect::<HashSet<_>>();
    let snapshot_by_identifier = snapshot
        .issues
        .iter()
        .map(|issue| (issue.identifier.as_str(), issue))
        .collect::<HashMap<_, _>>();

    let nodes: Vec<_> = linear_issues
        .into_iter()
        .map(|issue| {
            let snapshot_issue = snapshot_by_identifier
                .get(issue.identifier.as_str())
                .copied();
            // Idle carries no run information (queued work, or a parked
            // issue whose recovered workspace waits for reactivation), so
            // the tracker state decides the category — otherwise an Idle
            // Backlog issue would surface as Todo in the Current pane.
            let state_category = match snapshot_issue.map(|issue| &issue.runtime_state) {
                None | Some(ControlPlaneIssueRuntimeState::Idle) => {
                    map_tracker_state_kind_to_graph_category(&issue.state_kind)
                }
                Some(runtime_state) => map_runtime_state_to_graph_category(runtime_state),
            };
            // Dispatchability drives the queued/eligible overlay. Use the
            // workflow's active-state names — the same authority the scheduler
            // uses — so a parked Idle issue in a non-active state (Backlog,
            // Triage, or a custom state absent from `active_states`) is never
            // shown as queued/eligible, and a genuinely active state that maps
            // to the coarse `todo` category (e.g. "Rework") still is. Fall back
            // to the graph category only when no active states are configured
            // (bare test servers).
            let dispatchable = if state.active_states.is_empty() {
                matches!(
                    state_category,
                    TaskGraphStateCategory::Todo | TaskGraphStateCategory::InProgress
                )
            } else {
                state
                    .active_states
                    .contains(&issue.state.trim().to_ascii_lowercase())
            };
            let runtime_overlay = snapshot_issue
                .map(|snapshot_issue| build_runtime_overlay(snapshot_issue, dispatchable));
            let parent_id = issue
                .parent
                .as_ref()
                .map(|parent| parent.identifier.clone())
                .or_else(|| issue.parent_id.clone())
                .filter(|parent_id| issue_node_ids.contains(parent_id.as_str()));
            let children = issue
                .sub_issues
                .iter()
                .filter(|sub_issue| issue_node_ids.contains(sub_issue.identifier.as_str()))
                .map(|sub_issue| sub_issue.identifier.clone())
                .collect();

            crate::opensymphony_gateway_schema::task_graph::TaskGraphNode {
                schema_version: SchemaVersion::v1(),
                node_id: issue.identifier.clone(),
                kind: crate::opensymphony_gateway_schema::task_graph::TaskGraphNodeKind::Issue,
                identifier: issue.identifier.clone(),
                title: issue.title.clone(),
                state: issue.state.clone(),
                state_category,
                priority: issue.priority,
                project_id: issue.project_id.clone(),
                project_slug: issue.project_slug.clone(),
                project_name: issue.project_name.clone(),
                parent_id,
                children,
                blocked_by: issue
                    .blocked_by
                    .iter()
                    .filter(|blocker| issue_node_ids.contains(blocker.identifier.as_str()))
                    .map(|blocker| blocker.identifier.clone())
                    .collect(),
                url: Some(issue.url.clone()).filter(|url| !url.is_empty()),
                branch_name: snapshot_issue.and_then(|issue| issue.branch_name.clone()),
                labels: issue.labels.clone(),
                created_at: Some(issue.created_at),
                updated_at: Some(issue.updated_at),
                estimate_minutes: None,
                runtime_overlay,
            }
        })
        .collect();

    let node_ids = nodes
        .iter()
        .map(|node| node.node_id.as_str())
        .collect::<HashSet<_>>();
    let root_ids = nodes
        .iter()
        .filter(|node| {
            node.parent_id
                .as_deref()
                .map(|parent_id| !node_ids.contains(parent_id))
                .unwrap_or(true)
        })
        .map(|node| node.node_id.clone())
        .collect();

    (
        StatusCode::OK,
        Json(TaskGraphSnapshot {
            schema_version: SchemaVersion::v1(),
            project_id,
            generated_at,
            nodes,
            root_ids,
        }),
    )
        .into_response()
}

fn map_runtime_state_to_graph_category(
    state: &ControlPlaneIssueRuntimeState,
) -> TaskGraphStateCategory {
    match state {
        ControlPlaneIssueRuntimeState::Idle => TaskGraphStateCategory::Todo,
        ControlPlaneIssueRuntimeState::Running => TaskGraphStateCategory::InProgress,
        ControlPlaneIssueRuntimeState::Paused => TaskGraphStateCategory::InProgress,
        ControlPlaneIssueRuntimeState::RetryQueued => TaskGraphStateCategory::InProgress,
        ControlPlaneIssueRuntimeState::Releasing => TaskGraphStateCategory::InProgress,
        ControlPlaneIssueRuntimeState::Completed => TaskGraphStateCategory::Done,
        // A failed run is not completed work: `done` would banish the issue
        // to the Completed pane's domain (which only merges Completed rows),
        // hiding it from every pane. `todo` keeps it in the Current pane
        // where its run card and evidence stay reachable for retry/triage.
        ControlPlaneIssueRuntimeState::Failed => TaskGraphStateCategory::Todo,
    }
}

fn map_tracker_state_kind_to_graph_category(
    kind: &TrackerIssueStateKind,
) -> TaskGraphStateCategory {
    match kind {
        TrackerIssueStateKind::Backlog => TaskGraphStateCategory::Backlog,
        TrackerIssueStateKind::Unstarted | TrackerIssueStateKind::Triage => {
            TaskGraphStateCategory::Todo
        }
        TrackerIssueStateKind::Started => TaskGraphStateCategory::InProgress,
        TrackerIssueStateKind::Completed => TaskGraphStateCategory::Done,
        TrackerIssueStateKind::Canceled => TaskGraphStateCategory::Canceled,
        TrackerIssueStateKind::Unknown(_) => TaskGraphStateCategory::Todo,
    }
}

fn build_runtime_overlay(
    issue: &ControlPlaneIssueSnapshot,
    dispatchable: bool,
) -> TaskGraphRuntimeOverlay {
    let diff_summary = if issue.modified_files.is_empty() {
        None
    } else {
        let added = issue
            .modified_files
            .iter()
            .filter(|f| f.change_kind == ControlPlaneFileChangeKind::Created)
            .count() as u32;
        let modified = issue
            .modified_files
            .iter()
            .filter(|f| f.change_kind == ControlPlaneFileChangeKind::Modified)
            .count() as u32;
        let removed = issue
            .modified_files
            .iter()
            .filter(|f| f.change_kind == ControlPlaneFileChangeKind::Removed)
            .count() as u32;
        let lines_added: u32 = issue.modified_files.iter().map(|f| f.lines_added).sum();
        let lines_removed: u32 = issue.modified_files.iter().map(|f| f.lines_removed).sum();

        Some(DiffSummary {
            files_added: added,
            files_modified: modified,
            files_removed: removed,
            lines_added,
            lines_removed,
        })
    };

    let outcome = match issue.last_outcome {
        ControlPlaneWorkerOutcome::Unknown => None,
        ControlPlaneWorkerOutcome::Running => Some("running".into()),
        ControlPlaneWorkerOutcome::Continued => Some("continued".into()),
        ControlPlaneWorkerOutcome::Completed => Some("completed".into()),
        ControlPlaneWorkerOutcome::Failed => Some("failed".into()),
        ControlPlaneWorkerOutcome::Canceled => Some("canceled".into()),
    };

    let is_running = matches!(issue.runtime_state, ControlPlaneIssueRuntimeState::Running);
    // An issue is eligible only when it is idle (not yet started), not
    // blocked, and in a dispatchable graph category. Completed and failed
    // issues must not appear eligible, and neither must a parked Idle issue
    // whose tracker state is non-active (e.g. a recovered Backlog
    // workspace) — the scheduler will not dispatch it until the tracker
    // state turns active.
    let is_eligible = dispatchable
        && !issue.blocked
        && matches!(issue.runtime_state, ControlPlaneIssueRuntimeState::Idle);
    // Queued means the issue is actively waiting to be picked up by a worker.
    // Blocked issues must never appear queued, regardless of state:
    // a blocked Idle issue is not schedulable, and a blocked RetryQueued
    // issue is waiting on its blocker to clear before retry.
    let is_queued = dispatchable
        && !issue.blocked
        && (matches!(issue.runtime_state, ControlPlaneIssueRuntimeState::Idle)
            || matches!(
                issue.runtime_state,
                ControlPlaneIssueRuntimeState::RetryQueued
            ));

    let blocker_summary = if issue.blocked {
        hierarchy_blocker_diagnostic(issue)
            .or_else(|| {
                issue
                    .repository_binding
                    .as_ref()
                    .map(repository_binding_diagnostic)
            })
            .or_else(|| Some("Blocked by dependency".into()))
    } else {
        None
    };

    TaskGraphRuntimeOverlay {
        eligible: is_eligible,
        queued: is_queued,
        // active_run_id maps to the gateway run identifier (the Linear issue
        // identifier), which is the key used by the /runs/{run_id} endpoints.
        active_run_id: is_running.then(|| issue.identifier.clone()),
        last_outcome: outcome,
        retry_count: issue.retry_count,
        workspace_id: (!issue.workspace_path_suffix.is_empty())
            .then(|| issue.workspace_path_suffix.clone()),
        harness_type: issue.server_base_url.is_some().then(|| "openhands".into()),
        conversation_id: (!issue.conversation_id_suffix.is_empty())
            .then(|| format!("conv-{}", issue.conversation_id_suffix)),
        last_event_at: (issue.last_event_at.timestamp() != 0).then_some(issue.last_event_at),
        diff_summary,
        validation_status: None,
        blocker_summary,
        dispatch_reason: issue.dispatch_reason.clone(),
    }
}

fn hierarchy_blocker_diagnostic(issue: &ControlPlaneIssueSnapshot) -> Option<String> {
    issue.hierarchy_blocked_reason.as_ref().map(|reason| {
        format!(
            "Hierarchy blocked: {reason} (generation {})",
            issue.hierarchy_generation.unwrap_or_default()
        )
    })
}

fn repository_binding_diagnostic(outcome: &RepositoryBindingOutcome) -> String {
    match outcome {
        RepositoryBindingOutcome::Resolved(_) => "Repository binding resolved".to_owned(),
        RepositoryBindingOutcome::MissingBinding => "Repository binding missing".to_owned(),
        RepositoryBindingOutcome::UnknownAlias(alias) => {
            format!("Unknown repository alias: {alias}")
        }
        RepositoryBindingOutcome::MultipleBindings(aliases) => {
            format!("Multiple repository bindings: {}", aliases.join(", "))
        }
        RepositoryBindingOutcome::RepositoryNotAllowedForProject(repository, project) => {
            format!("Repository {repository} is not allowed for project {project}")
        }
        RepositoryBindingOutcome::ParentBindingNotAllowed => {
            "Parent tasks cannot have repository bindings".to_owned()
        }
        RepositoryBindingOutcome::ProjectOutsideActiveSet(project) => {
            if project.is_empty() {
                "Issue project is outside the active project set".to_owned()
            } else {
                format!("Issue project is outside the active project set: {project}")
            }
        }
    }
}

// ── Run endpoints ─────────────────────────────────────────────────────────────

async fn get_run_detail(
    State(state): State<GatewayState>,
    AxumPath(run_id): AxumPath<String>,
) -> impl IntoResponse {
    let store = &state.store;
    let pr_urls = &state.pr_urls;
    let envelope = store.current().await;
    let issue = match find_issue_snapshot(&envelope, &run_id) {
        Some(issue) => issue,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(RunDetail {
                    harness_capability: None,
                    execution_profile: None,
                    wait: None,
                    issue_usage: None,
                    schema_version: SchemaVersion::v1(),
                    run_id,
                    issue_id: String::new(),
                    issue_identifier: String::new(),
                    worker_id: String::new(),
                    status: RunStatus::Unclaimed,
                    lifecycle_state: RunLifecycleState::Eligible,
                    claimed_at: Utc::now(),
                    started_at: None,
                    finished_at: None,
                    release_reason: None,
                    turn_count: 0,
                    max_turns: 0,
                    retry_attempt: None,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read_tokens: 0,
                    runtime_seconds: 0,
                    conversation_id: None,
                    workspace_id: None,
                    workspace_path: None,
                    branch_name: None,
                    pr_url: None,
                    harness_type: None,
                    codex_thread_id: None,
                    summary: None,
                    blocker: None,
                    hierarchy_generation: None,
                    error: Some("Run not found".into()),
                    allowed_actions: Vec::new(),
                    liveness: None,
                    diagnostics: None,
                    safe_actions: SafeActions::default(),
                    detached: false,
                    cancel_requested: false,
                    cancel_acknowledged: false,
                    cancel_failed: false,
                    cancel_timed_out: false,
                    cancel_reason: None,
                    operator: None,
                }),
            );
        }
    };

    // A parked recovered issue maps to Idle (it never ran) but is only
    // dispatchable once its tracker state is a configured active state. Use
    // the workflow's active states — the scheduler's own authority — so run
    // detail does not advertise a parked Backlog/Triage issue as an eligible,
    // retryable run. Fall back to treating Idle as eligible only when no
    // active states are configured (bare test servers).
    let dispatchable = state.active_states.is_empty()
        || state
            .active_states
            .contains(&issue.tracker_state.trim().to_ascii_lowercase());
    // Retry exhaustion is a distinct lifecycle state even though the control
    // plane keeps it under the Failed runtime bucket. Terminal tracker state
    // remains authoritative and is mapped to Completed by the scheduler.
    let terminal_tracker_state = state
        .terminal_states
        .contains(&issue.tracker_state.trim().to_ascii_lowercase());
    let (status, mut lifecycle_state) = match issue.runtime_state {
        ControlPlaneIssueRuntimeState::Idle if !dispatchable => {
            (RunStatus::Unclaimed, RunLifecycleState::Backlog)
        }
        ControlPlaneIssueRuntimeState::Idle => (RunStatus::Unclaimed, RunLifecycleState::Eligible),
        ControlPlaneIssueRuntimeState::Running => (RunStatus::Running, RunLifecycleState::Running),
        ControlPlaneIssueRuntimeState::Paused => (RunStatus::Paused, RunLifecycleState::Paused),
        ControlPlaneIssueRuntimeState::RetryQueued => {
            (RunStatus::RetryQueued, RunLifecycleState::Queued)
        }
        ControlPlaneIssueRuntimeState::Releasing => {
            (RunStatus::Released, RunLifecycleState::Releasing)
        }
        ControlPlaneIssueRuntimeState::Completed => {
            (RunStatus::Released, RunLifecycleState::Completed)
        }
        ControlPlaneIssueRuntimeState::Failed
            if issue.release_reason == Some(DomainReleaseReason::RetryExhausted)
                && !terminal_tracker_state =>
        {
            (RunStatus::Released, RunLifecycleState::RetryExhausted)
        }
        ControlPlaneIssueRuntimeState::Failed => (RunStatus::Released, RunLifecycleState::Failed),
    };
    if matches!(
        issue
            .operator
            .as_ref()
            .and_then(|operator| operator.cleanup.as_ref())
            .map(|cleanup| cleanup.status.as_str()),
        Some("pending" | "removing" | "retained")
    ) && lifecycle_state == RunLifecycleState::Completed
    {
        lifecycle_state = RunLifecycleState::Releasing;
    }

    // Runtime completion describes the worker execution, not the tracker
    // category. A successful worker can be released as TrackerInactive while
    // its issue remains in a nonterminal tracker state, so only a configured
    // terminal tracker state may override the scheduler's explicit reason.
    let release_reason = if issue.cancel_failed {
        Some(ReleaseReason::CancelFailed)
    } else if terminal_tracker_state
        && matches!(
            issue.release_reason,
            Some(DomainReleaseReason::TrackerInactive | DomainReleaseReason::RetryExhausted)
        )
    {
        Some(ReleaseReason::TrackerTerminal)
    } else if let Some(reason) = issue.release_reason {
        Some(match reason {
            DomainReleaseReason::Completed => ReleaseReason::Completed,
            DomainReleaseReason::TrackerInactive => ReleaseReason::TrackerInactive,
            DomainReleaseReason::TrackerTerminal => ReleaseReason::TrackerTerminal,
            DomainReleaseReason::Cancelled => ReleaseReason::Cancelled,
            DomainReleaseReason::RetryExhausted => ReleaseReason::RetryExhausted,
        })
    } else {
        match issue.last_outcome {
            ControlPlaneWorkerOutcome::Completed => Some(ReleaseReason::Completed),
            ControlPlaneWorkerOutcome::Canceled => Some(ReleaseReason::Cancelled),
            // Preserve the scheduler's explicit release reason rather than
            // inferring exhaustion from the retry counter. A queued retry has
            // a positive counter too, while an exhausted release has no queue
            // entry left to contribute one.
            ControlPlaneWorkerOutcome::Failed => Some(ReleaseReason::TrackerTerminal),
            _ => None,
        }
    };
    // Resolve the run's on-disk workspace path once (root + suffix): the
    // desktop "Workspace" / "Debug" actions need it, and the PR-url lookup
    // reuses it. Leaving it null made both buttons reject with "workspace
    // path unavailable" even when the workspace existed.
    let workspace_path = workspace_path_for_issue(&envelope, issue);
    // `gh pr view` performs a network round trip, so it never runs inline:
    // the cache answers immediately (possibly with `None` on first sight of a
    // workspace) and resolves in the background for the next poll.
    let pr_url = issue.pr_url.clone().or_else(|| {
        workspace_path
            .clone()
            .and_then(|workspace_path| pr_urls.lookup(workspace_path, PR_URL_COMMAND))
    });

    (
        StatusCode::OK,
        Json(RunDetail {
            harness_capability: issue.harness_capability.clone(),
            execution_profile: issue.execution_profile.clone(),
            wait: issue.wait.clone(),
            issue_usage: issue.issue_usage.clone(),
            schema_version: SchemaVersion::v1(),
            run_id: issue.identifier.clone(),
            issue_id: issue.identifier.clone(),
            issue_identifier: issue.identifier.clone(),
            worker_id: "default-worker".into(),
            status,
            lifecycle_state,
            claimed_at: issue.claimed_at.unwrap_or(envelope.published_at),
            started_at: issue.started_at,
            finished_at: issue.finished_at,
            release_reason,
            turn_count: issue.turn_count,
            // 0 means unknown: older snapshots and terminal rows may not have
            // retained the active run's configured max-turn budget.
            max_turns: issue.max_turns,
            retry_attempt: (issue.retry_count > 0).then_some(issue.retry_count),
            input_tokens: issue.input_tokens,
            output_tokens: issue.output_tokens,
            cache_read_tokens: issue.cache_read_tokens,
            runtime_seconds: issue.runtime_seconds,
            // Emit conversation_id whenever a suffix is available regardless of
            // whether a server URL is configured.
            conversation_id: (!issue.conversation_id_suffix.is_empty())
                .then(|| format!("conv-{}", issue.conversation_id_suffix)),
            workspace_id: (!issue.workspace_path_suffix.is_empty())
                .then(|| issue.workspace_path_suffix.clone()),
            // The gateway has no per-request trusted-local authorization
            // boundary, so exact host paths never cross this remote DTO.
            // Local actions resolve the contained path server-side from the
            // sanitized workspace suffix.
            workspace_path: None,
            branch_name: issue.branch_name.clone(),
            pr_url,
            // A Codex run carries a Codex thread id; report the harness so the
            // desktop opens the codex:// deep link instead of the OpenHands
            // workspace-copy fallback.
            harness_type: if issue.transport_target.as_deref() == Some("acp") {
                Some("acp".into())
            } else if issue.codex_thread_id.is_some() {
                Some("codex_app_server".into())
            } else {
                issue.server_base_url.as_ref().map(|_| "openhands".into())
            },
            codex_thread_id: issue.codex_thread_id.clone(),
            summary: None,
            blocker: issue.blocked.then(|| {
                hierarchy_blocker_diagnostic(issue)
                    .or_else(|| {
                        issue
                            .repository_binding
                            .as_ref()
                            .map(repository_binding_diagnostic)
                    })
                    .unwrap_or_else(|| "Blocked by dependency".into())
            }),
            hierarchy_generation: issue.hierarchy_generation,
            error: None,
            allowed_actions: allowed_actions_for_issue(issue, dispatchable),
            liveness: Some(build_liveness(issue)),
            diagnostics: Some(RunDiagnostics {
                harness_scheduler_disagreement: None,
                cancel_requested: issue.cancel_requested,
                cancel_acknowledged: issue.cancel_acknowledged,
                cancel_failed: issue.cancel_failed,
                cancel_timed_out: issue.cancel_timed_out,
                cancel_reason: issue.cancel_reason.clone(),
            }),
            safe_actions: safe_actions_for_issue(issue),
            detached: issue.detached,
            cancel_requested: issue.cancel_requested,
            cancel_acknowledged: issue.cancel_acknowledged,
            cancel_failed: issue.cancel_failed,
            cancel_timed_out: issue.cancel_timed_out,
            cancel_reason: issue.cancel_reason.clone(),
            operator: issue.operator.as_ref().map(map_operator_snapshot),
        }),
    )
}

fn map_operator_snapshot(
    operator: &crate::opensymphony_domain::ControlPlaneOperatorSnapshot,
) -> RunOperatorSnapshot {
    RunOperatorSnapshot {
        routing_mode: operator.routing_mode.clone(),
        active_project_set: operator.active_project_set.clone(),
        linear_project: operator.linear_project.clone(),
        binding_status: operator.binding_status.clone(),
        parent: operator.parent.as_ref().map(|parent| RunParentSnapshot {
            parent_id: parent.parent_id.clone(),
            state: parent.state.clone(),
            hierarchy_generation: parent.hierarchy_generation,
            blocked_reason: parent.blocked_reason.clone(),
            descendant_repositories: parent.descendant_repositories.clone(),
            checkout_handles: parent.checkout_handles.clone(),
        }),
        repository: operator
            .repository
            .as_ref()
            .map(|repository| RunRepositorySnapshot {
                canonical_id: repository.canonical_id.clone(),
                display_alias: repository.display_alias.clone(),
                safe_remote_fingerprint: repository.safe_remote_fingerprint.clone(),
                config_generation: repository.config_generation.clone(),
                inventory_generation: repository.inventory_generation.clone(),
                checkout_generation: repository.checkout_generation.clone(),
                target_branch: repository.target_branch.clone(),
                target_commit: repository.target_commit.clone(),
                instruction_source: repository.instruction_source.clone(),
                instruction_hash: repository.instruction_hash.clone(),
            }),
        leases: operator
            .leases
            .iter()
            .map(|lease| RunLeaseSnapshot {
                owner_id: lease.owner_id.clone(),
                owner_kind: lease.owner_kind.clone(),
                repository_id: lease.repository_id.clone(),
                checkout_generation: lease.checkout_generation.clone(),
            })
            .collect(),
        repairs: operator
            .repairs
            .iter()
            .map(|repair| RunRepairSnapshot {
                id: repair.id.clone(),
                repository_id: repair.repository_id.clone(),
                status: repair.status.clone(),
                pull_request_url: repair.pull_request_url.clone(),
                target_commit: repair.target_commit.clone(),
                instruction_hash: repair.instruction_hash.clone(),
            })
            .collect(),
        memory: operator.memory.as_ref().map(|memory| RunMemorySnapshot {
            scope: memory.scope.clone(),
            source_freshness: memory.source_freshness.clone(),
            degraded: memory.degraded,
            overlay_provenance: memory.overlay_provenance.clone(),
        }),
        containment: operator
            .containment
            .as_ref()
            .map(|containment| RunContainmentSnapshot {
                requested_scope: containment.requested_scope.clone(),
                effective_containment: containment.effective_containment.clone(),
            }),
        provider: operator
            .provider
            .as_ref()
            .map(|provider| RunProviderSnapshot {
                provider: provider.provider.clone(),
                step: provider.step.clone(),
                status: provider.status.clone(),
            }),
        verification: operator
            .verification
            .as_ref()
            .map(|verification| RunVerificationSnapshot {
                attempts: verification.attempts,
                status: verification.status.clone(),
                final_evidence: verification.final_evidence.clone(),
            }),
        cleanup: operator.cleanup.as_ref().map(|cleanup| RunCleanupSnapshot {
            status: cleanup.status.clone(),
            blockers: cleanup.blockers.clone(),
            retry_count: cleanup.retry_count,
        }),
    }
}

#[derive(Debug, serde::Deserialize)]
struct RunEventQuery {
    page_token: Option<String>,
    cursor: Option<String>,
    page_size: Option<usize>,
}

async fn get_run_events(
    State(store): State<SnapshotStore>,
    AxumPath(run_id): AxumPath<String>,
    Query(query): Query<RunEventQuery>,
) -> impl IntoResponse {
    let envelope = store.current().await;
    let all_events: Vec<RunEvent> = match find_issue_snapshot(&envelope, &run_id) {
        Some(issue) => issue
            .recent_events
            .iter()
            .enumerate()
            .map(|(idx, evt)| RunEvent {
                sequence: idx as u64 + 1,
                event_id: evt.event_id.clone(),
                happened_at: evt.happened_at,
                kind: evt.kind.clone(),
                summary: evt.summary.clone(),
                payload: evt.payload.clone(),
                raw_payload: evt.payload.as_ref().map(|payload| {
                    json!({
                        "kind": evt.kind,
                        "summary": evt.summary,
                        "payload": payload,
                    })
                }),
            })
            .collect(),
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(RunEventPage {
                    schema_version: SchemaVersion::v1(),
                    run_id,
                    next_cursor: None,
                    events: Vec::new(),
                }),
            );
        }
    };
    let start_sequence = match query.page_token.as_deref().or(query.cursor.as_deref()) {
        Some(token) => match token.parse::<u64>() {
            Ok(sequence) => sequence.max(1),
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(RunEventPage {
                        schema_version: SchemaVersion::v1(),
                        run_id,
                        next_cursor: None,
                        events: Vec::new(),
                    }),
                );
            }
        },
        None => 1,
    };
    let page_size = query
        .page_size
        .unwrap_or(GATEWAY_EVENT_PAGE_LIMIT)
        .clamp(1, GATEWAY_EVENT_PAGE_LIMIT);
    let start_index = start_sequence.saturating_sub(1) as usize;
    let next_start = start_index.saturating_add(page_size);
    let events: Vec<RunEvent> = all_events
        .iter()
        .skip(start_index)
        .take(page_size)
        .cloned()
        .collect();
    let next_cursor = (next_start < all_events.len()).then(|| PageCursor {
        page_token: (next_start as u64 + 1).to_string(),
        page_size: page_size as u32,
    });

    (
        StatusCode::OK,
        Json(RunEventPage {
            schema_version: SchemaVersion::v1(),
            run_id,
            next_cursor,
            events,
        }),
    )
}

async fn get_run_files(
    State(store): State<SnapshotStore>,
    State(scans): State<WorkspaceScans>,
    AxumPath(run_id): AxumPath<String>,
) -> impl IntoResponse {
    let envelope = store.current().await;
    let files: Vec<ChangedFileEntry> = match find_issue_snapshot(&envelope, &run_id) {
        Some(issue) => issue_file_changes_coalesced(&scans, &envelope, issue)
            .await
            .files
            .iter()
            .map(|fc| ChangedFileEntry {
                path: fc.path.clone(),
                change_kind: map_file_change_kind(fc.change_kind),
                lines_added: fc.lines_added,
                lines_removed: fc.lines_removed,
                size_bytes: None,
            })
            .collect(),
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(RunFilesPage {
                    schema_version: SchemaVersion::v1(),
                    run_id,
                    next_cursor: None,
                    files: Vec::new(),
                }),
            );
        }
    };

    (
        StatusCode::OK,
        Json(RunFilesPage {
            schema_version: SchemaVersion::v1(),
            run_id,
            next_cursor: None,
            files,
        }),
    )
}

async fn get_run_diffs(
    State(store): State<SnapshotStore>,
    State(scans): State<WorkspaceScans>,
    AxumPath(run_id): AxumPath<String>,
    Query(query): Query<RunDiffQuery>,
) -> impl IntoResponse {
    let envelope = store.current().await;
    let issue = match find_issue_snapshot(&envelope, &run_id) {
        Some(issue) => issue,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(FileDiffPage {
                    schema_version: SchemaVersion::v1(),
                    run_id,
                    file_path: String::new(),
                    next_cursor: None,
                    hunks: Vec::new(),
                    total_lines_added: 0,
                    total_lines_removed: 0,
                }),
            );
        }
    };
    let workspace_path = workspace_path_for_issue(&envelope, issue);
    let change_set = issue_file_changes_coalesced(&scans, &envelope, issue).await;
    let requested_path = query.file_path.as_deref().map(normalize_query_file_path);
    let files: Vec<WorkspaceRunFileChange> = match &requested_path {
        Some(path) => change_set
            .files
            .iter()
            .filter(|fc| fc.path == *path || fc.query_path == *path)
            .cloned()
            .collect(),
        None => change_set.files.as_ref().clone(),
    };

    // Reuse the base resolved by the coalesced scan instead of re-probing
    // git references on every diff request.
    let comparison_base = change_set.comparison_base;
    let mut hunks: Vec<DiffHunk> = Vec::new();
    for fc in &files {
        if let Some(path) = &workspace_path
            && let Ok(diff_text) =
                workspace_diff_for_change_async(path.clone(), fc.clone(), comparison_base.clone())
                    .await
        {
            hunks.extend(parse_unified_diff(&fc.path, &diff_text));
            continue;
        }

        if let Some(diff_text) = &fc.snapshot_diff {
            hunks.extend(parse_unified_diff(&fc.path, diff_text));
            continue;
        }

        hunks.extend(build_synthetic_hunks(fc));
    }

    let total_lines_added: u32 = files.iter().map(|f| f.lines_added).sum();
    let total_lines_removed: u32 = files.iter().map(|f| f.lines_removed).sum();

    // When multiple files are present, list all paths so the caller knows the
    // response is an aggregate rather than a single-file diff.
    let file_path = if files.len() == 1 {
        files.first().map(|fc| fc.path.clone())
    } else {
        Some(format!("[{} files]", files.len()))
    };

    (
        StatusCode::OK,
        Json(FileDiffPage {
            schema_version: SchemaVersion::v1(),
            run_id,
            file_path: file_path.unwrap_or_default(),
            next_cursor: None,
            hunks,
            total_lines_added,
            total_lines_removed,
        }),
    )
}

/// Parse a unified diff string into line-level hunks. Handles the standard
/// `@@ -old_start,old_len +new_start,new_len @@` header and ` ` / `+` / `-`
/// prefixed lines. Lines such as `\ No newline at end of file` are ignored.
fn parse_unified_diff(file_path: &str, diff_text: &str) -> Vec<DiffHunk> {
    let mut hunks = Vec::new();
    let mut current_header: Option<String> = None;
    let mut current_start_line = 0u32;
    let mut current_old_count = 0u32;
    let mut current_new_count = 0u32;
    let mut current_lines: Vec<DiffLine> = Vec::new();

    for line in diff_text.lines() {
        if let Some((_old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
            if let Some(header) = current_header.take() {
                hunks.push(DiffHunk {
                    file_path: file_path.to_owned(),
                    header,
                    start_line: current_start_line,
                    old_line_count: current_old_count,
                    new_line_count: current_new_count,
                    lines: current_lines,
                });
            }
            current_header = Some(line.to_owned());
            current_start_line = new_start;
            current_old_count = old_count;
            current_new_count = new_count;
            current_lines = Vec::new();
        } else if current_header.is_some() {
            if line.starts_with("\\ No newline") {
                continue;
            }
            if line.is_empty() {
                current_lines.push(DiffLine::Context {
                    line: String::new(),
                });
                continue;
            }
            let (prefix, content) = line.split_at(1);
            match prefix {
                " " => current_lines.push(DiffLine::Context {
                    line: content.to_owned(),
                }),
                "+" => current_lines.push(DiffLine::Addition {
                    line: content.to_owned(),
                }),
                "-" => current_lines.push(DiffLine::Deletion {
                    line: content.to_owned(),
                }),
                _ => {
                    // Stray lines that do not belong to the hunk are ignored.
                }
            }
        }
    }

    if let Some(header) = current_header.take() {
        hunks.push(DiffHunk {
            file_path: file_path.to_owned(),
            header,
            start_line: current_start_line,
            old_line_count: current_old_count,
            new_line_count: current_new_count,
            lines: current_lines,
        });
    }

    hunks
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let old_range_end = rest.find(" +")?;
    let old_range = &rest[..old_range_end];
    let rest = &rest[old_range_end + " +".len()..];
    let new_range_end = rest.find(" @@")?;
    let new_range = &rest[..new_range_end];
    let (old_start, old_count) = parse_range(old_range)?;
    let (new_start, new_count) = parse_range(new_range)?;
    Some((old_start, old_count, new_start, new_count))
}

fn parse_range(range: &str) -> Option<(u32, u32)> {
    let mut parts = range.split(',');
    let start = parts.next()?.parse::<u32>().ok()?;
    let count = parts
        .next()
        .map(|s| s.parse::<u32>().ok())
        .unwrap_or(Some(1))?;
    Some((start, count))
}

fn build_synthetic_hunks(fc: &WorkspaceRunFileChange) -> Vec<DiffHunk> {
    let old_start = if fc.lines_removed > 0 { 1 } else { 0 };
    let new_start = if fc.lines_added > 0 { 1 } else { 0 };
    vec![DiffHunk {
        file_path: fc.path.clone(),
        header: format!(
            "@@ -{},{} +{},{} @@",
            old_start, fc.lines_removed, new_start, fc.lines_added
        ),
        start_line: if fc.lines_removed > 0 { 1 } else { 0 },
        old_line_count: fc.lines_removed,
        new_line_count: fc.lines_added,
        lines: Vec::new(),
    }]
}

async fn get_run_validation(
    State(store): State<SnapshotStore>,
    State(scans): State<WorkspaceScans>,
    AxumPath(run_id): AxumPath<String>,
) -> impl IntoResponse {
    let envelope = store.current().await;
    let issue = match find_issue_snapshot(&envelope, &run_id) {
        Some(issue) => issue.clone(),
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(RunValidationSummary {
                    schema_version: SchemaVersion::v1(),
                    run_id,
                    generated_at: Utc::now(),
                    overall_status: ValidationStatus::Error,
                    commands: Vec::new(),
                    evidence: Vec::new(),
                }),
            );
        }
    };

    let has_file_changes = !issue_file_changes_coalesced(&scans, &envelope, &issue)
        .await
        .files
        .is_empty();
    let overall_status = validation_status_for_issue(&issue, has_file_changes);

    (
        StatusCode::OK,
        Json(RunValidationSummary {
            schema_version: SchemaVersion::v1(),
            run_id: issue.identifier.clone(),
            generated_at: Utc::now(),
            overall_status,
            commands: Vec::new(),
            evidence: Vec::new(),
        }),
    )
}

fn validation_status_for_issue(
    issue: &ControlPlaneIssueSnapshot,
    has_file_changes: bool,
) -> ValidationStatus {
    use ControlPlaneIssueRuntimeState as State;
    use ControlPlaneWorkerOutcome as Outcome;

    if issue.cancel_failed {
        return ValidationStatus::Error;
    }
    if issue.detached {
        return ValidationStatus::Pending;
    }
    match (issue.runtime_state, issue.last_outcome) {
        (_, Outcome::Completed | Outcome::Failed | Outcome::Canceled) => ValidationStatus::Unknown,
        (State::Running, _) if has_file_changes => ValidationStatus::Running,
        (State::Running, _)
        | (State::Paused, _)
        | (State::RetryQueued, _)
        | (State::Releasing, _) => ValidationStatus::Pending,
        _ if !has_file_changes => ValidationStatus::Skipped,
        _ => ValidationStatus::Pending,
    }
}

async fn get_run_approvals(
    State(store): State<SnapshotStore>,
    AxumPath(run_id): AxumPath<String>,
) -> impl IntoResponse {
    let envelope = store.current().await;
    let issue = match find_issue_snapshot(&envelope, &run_id) {
        Some(issue) => issue,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(ApprovalListPage {
                    run_id,
                    approvals: Vec::new(),
                }),
            );
        }
    };

    (
        StatusCode::OK,
        Json(ApprovalListPage {
            run_id: issue.identifier.clone(),
            approvals: issue
                .operator_interactions
                .iter()
                .filter_map(|request| {
                    use crate::opensymphony_gateway_schema::approval::{
                        ApprovalKind, ApprovalStatus, OperatorInteractionKind,
                    };
                    let kind = match request.kind {
                        OperatorInteractionKind::Permission => ApprovalKind::ToolUse,
                        OperatorInteractionKind::PlanApproval => ApprovalKind::PlanPublish,
                        OperatorInteractionKind::Question => return None,
                    };
                    Some(ApprovalRequest {
                        schema_version: SchemaVersion::v1(),
                        approval_id: request.request_id.clone(),
                        run_id: request.run_id.clone(),
                        issue_id: request.issue_id.clone(),
                        kind,
                        title: request.title.clone(),
                        description: request
                            .plan
                            .clone()
                            .unwrap_or_else(|| "ACP tool permission".into()),
                        proposed_action: None,
                        operator_interaction: Some(request.clone()),
                        actor: None,
                        target_context: None,
                        risk_summary: None,
                        requested_at: request.requested_at,
                        expires_at: Some(request.expires_at),
                        status: ApprovalStatus::Pending,
                        correlation_id: request.request_id.clone(),
                        decided_at: None,
                    })
                })
                .collect(),
        }),
    )
}

async fn get_run_inputs(
    State(store): State<SnapshotStore>,
    AxumPath(run_id): AxumPath<String>,
) -> impl IntoResponse {
    let envelope = store.current().await;
    let Some(issue) = find_issue_snapshot(&envelope, &run_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"run_id":run_id,"inputs":[]})),
        );
    };
    let inputs = issue
        .operator_interactions
        .iter()
        .filter(|request| {
            request.kind
                == crate::opensymphony_gateway_schema::approval::OperatorInteractionKind::Question
        })
        .collect::<Vec<_>>();
    (
        StatusCode::OK,
        Json(serde_json::json!({"run_id":issue.identifier,"inputs":inputs})),
    )
}

async fn get_run_timeline(
    State(state): State<GatewayState>,
    AxumPath(run_id): AxumPath<String>,
) -> impl IntoResponse {
    let records = state.journal.all_events().await;
    let timeline = TimelineBuilder::new(run_id).build(&records);
    (StatusCode::OK, Json(timeline))
}

#[derive(Debug, serde::Deserialize)]
struct RunLogQuery {
    #[serde(default)]
    cursor: Option<u64>,
    #[serde(default = "default_terminal_limit")]
    limit: usize,
}

#[derive(Debug, serde::Deserialize)]
struct RunDiffQuery {
    #[serde(default)]
    file_path: Option<String>,
}

#[derive(Debug, serde::Serialize)]
struct ApprovalListPage {
    run_id: String,
    approvals: Vec<ApprovalRequest>,
}

async fn get_run_logs(
    State(state): State<GatewayState>,
    AxumPath(run_id): AxumPath<String>,
    Query(params): Query<RunLogQuery>,
) -> impl IntoResponse {
    let records = state.journal.all_events().await;
    let cursor = params.cursor.unwrap_or(0);
    let mut entries: Vec<RunLogEntry> = Vec::new();

    for record in records
        .into_iter()
        .filter(|r| belongs_to_run(&run_id, r) && r.kind.is_high_volume())
    {
        if record.sequence < cursor {
            continue;
        }
        let (level, message, session_id, command_id) = match &record.kind {
            EventKind::LogEntry { level } => {
                let payload = record.payload.as_ref();
                let message = payload
                    .and_then(|p| p.get("message").or_else(|| p.get("content")))
                    .and_then(|v| v.as_str())
                    .unwrap_or(&record.summary)
                    .to_string();
                let session_id = payload
                    .and_then(|p| p.get("terminal_session_id"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let command_id = payload
                    .and_then(|p| p.get("command_id"))
                    .or_else(|| {
                        payload
                            .and_then(|p| p.get("association"))
                            .and_then(|a| a.get("command_id"))
                    })
                    .and_then(|v| v.as_str())
                    .map(String::from);
                (level.clone(), message, session_id, command_id)
            }
            EventKind::TerminalFrame { .. } => {
                let payload = record.payload.as_ref();
                let message = payload
                    .and_then(|p| p.get("content"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(&record.summary)
                    .to_string();
                let session_id = payload
                    .and_then(|p| p.get("terminal_session_id").or_else(|| p.get("stream_id")))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let command_id = payload
                    .and_then(|p| p.get("association"))
                    .and_then(|a| a.get("command_id"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let level = payload
                    .and_then(|p| p.get("frame_kind"))
                    .and_then(|v| v.as_str())
                    .map(terminal_frame_kind_to_level)
                    .unwrap_or("stdout")
                    .to_string();
                (level, message, session_id, command_id)
            }
            _ => continue,
        };
        entries.push(RunLogEntry {
            sequence: record.sequence,
            event_id: record.event_id.clone(),
            happened_at: record.happened_at,
            level,
            message,
            terminal_session_id: session_id,
            command_id,
        });
        if entries.len() >= params.limit {
            break;
        }
    }

    let next_cursor = entries.last().map(|e| e.sequence + 1);
    (
        StatusCode::OK,
        Json(RunLogPage {
            schema_version: SchemaVersion::v1(),
            run_id,
            next_cursor,
            entries,
        }),
    )
}

fn terminal_frame_kind_to_level(kind: &str) -> &'static str {
    match kind {
        "stderr" => "stderr",
        "log" => "log",
        "prompt" => "prompt",
        "status" => "status",
        "end_of_stream" => "end_of_stream",
        "stdout" => "stdout",
        _ => "stdout",
    }
}

#[derive(Debug, serde::Deserialize)]
struct TerminalSnapshotQuery {
    #[serde(default)]
    cursor: Option<u64>,
    #[serde(default = "default_terminal_limit")]
    limit: usize,
}

fn default_terminal_limit() -> usize {
    1000
}

fn allowed_actions_for_issue(
    issue: &ControlPlaneIssueSnapshot,
    dispatchable: bool,
) -> Vec<RunAction> {
    let mut allowed = Vec::new();
    use ControlPlaneIssueRuntimeState as State;
    match issue.runtime_state {
        State::Running => {
            allowed.push(RunAction::Cancel);
            allowed.push(RunAction::Pause);
        }
        State::Paused => {
            allowed.push(RunAction::Cancel);
            allowed.push(RunAction::Resume);
        }
        State::Completed | State::Failed => {
            allowed.push(RunAction::Retry);
            allowed.push(RunAction::Rehydrate);
        }
        // Retry re-queues the issue for dispatch, which only makes sense when
        // the scheduler will actually pick it up. A parked issue (Idle but in
        // a non-active tracker state) is not dispatchable, so it gets no retry.
        State::Idle if dispatchable => {
            allowed.push(RunAction::Retry);
        }
        _ => {}
    }
    // Comment and follow-up are meaningful for any run that has not reached a
    // terminal state (completed or failed).
    if !matches!(issue.runtime_state, State::Completed | State::Failed) {
        allowed.push(RunAction::Comment);
        allowed.push(RunAction::CreateFollowup);
    }
    if issue.hierarchy_blocked_reason.as_deref() == Some("HierarchyChanged")
        && issue.hierarchy_generation.is_some()
    {
        allowed.push(RunAction::Replan);
    }
    // OpenWorkspace is available when there is a local workspace path.
    if !issue.workspace_path_suffix.is_empty() {
        allowed.push(RunAction::OpenWorkspace);
    }
    // Debug is available when there is an active harness/agent-server or
    // conversation to inspect.
    if issue.server_base_url.is_some() || !issue.conversation_id_suffix.is_empty() {
        allowed.push(RunAction::Debug);
    }
    // Detach is meaningful when the run is not already detached and the stream
    // is not healthy (stalled, degraded, etc.). This mirrors the safety check in
    // safe_actions_for_issue.
    let stream = build_liveness(issue).stream;
    if !issue.detached && !matches!(stream, RunStreamLiveness::Healthy) {
        allowed.push(RunAction::Detach);
    }
    allowed
}

pub(crate) fn safe_actions_for_issue(issue: &ControlPlaneIssueSnapshot) -> SafeActions {
    use ControlPlaneIssueRuntimeState as State;
    use ControlPlaneWorkerOutcome as Outcome;

    let (retry, cancel, rehydrate) = match issue.runtime_state {
        State::Idle => (false, false, false),
        State::Running => (false, true, false),
        State::Paused => (false, true, false),
        State::RetryQueued => (false, false, false),
        State::Releasing => (false, false, false),
        State::Completed => {
            let safe_rehydrate = matches!(
                issue.last_outcome,
                Outcome::Completed | Outcome::Failed | Outcome::Canceled
            );
            (true, false, safe_rehydrate)
        }
        State::Failed => {
            let safe_rehydrate = matches!(issue.last_outcome, Outcome::Failed | Outcome::Canceled);
            (true, false, safe_rehydrate)
        }
    };

    // Detach is only safe when the run is already in a non-healthy stream state
    // (stalled, degraded, or detached) and not already detached.
    let stream = build_liveness(issue).stream;
    let detach = !matches!(stream, RunStreamLiveness::Healthy) && !issue.detached;
    let replan = issue.hierarchy_blocked_reason.as_deref() == Some("HierarchyChanged")
        && issue.hierarchy_generation.is_some();

    SafeActions {
        retry,
        cancel,
        rehydrate,
        detach,
        replan,
    }
}

fn build_liveness(issue: &ControlPlaneIssueSnapshot) -> RunLivenessEnvelope {
    let phase = match issue.runtime_state {
        ControlPlaneIssueRuntimeState::Running => RunPhase::Active,
        ControlPlaneIssueRuntimeState::Paused => RunPhase::Quiet,
        ControlPlaneIssueRuntimeState::Idle => RunPhase::Quiet,
        ControlPlaneIssueRuntimeState::RetryQueued => RunPhase::RetryQueued,
        ControlPlaneIssueRuntimeState::Releasing => RunPhase::Completed,
        ControlPlaneIssueRuntimeState::Completed => RunPhase::Completed,
        ControlPlaneIssueRuntimeState::Failed => RunPhase::Completed,
    };
    let stream = if issue.detached {
        RunStreamLiveness::Detached
    } else if issue.cancel_failed {
        RunStreamLiveness::Degraded
    } else {
        // Active/quiet/completed phases are healthy by default; any other phase
        // (retry queued, stalled, etc.) lacks a live stream, so report stalled.
        match phase {
            RunPhase::Active | RunPhase::Quiet | RunPhase::Completed => RunStreamLiveness::Healthy,
            _ => RunStreamLiveness::Stalled,
        }
    };
    let latest = if issue.recent_events.is_empty() {
        None
    } else {
        issue.recent_events.last().map(|evt| RunProgress {
            sequence: evt.sequence,
            event_id: evt.event_id.clone(),
            happened_at: evt.happened_at,
            kind: evt.kind.clone(),
            summary: evt.summary.clone(),
        })
    };
    RunLivenessEnvelope {
        phase,
        stream,
        latest_progress: latest,
        harness_acknowledged: issue.cancel_acknowledged,
        cancel_failed: issue.cancel_failed,
        detached: issue.detached,
    }
}

async fn get_terminal_snapshot(
    State(state): State<GatewayState>,
    AxumPath((run_id, stream_id)): AxumPath<(String, String)>,
    Query(params): Query<TerminalSnapshotQuery>,
) -> Result<Json<TerminalSnapshot>, (StatusCode, Json<serde_json::Value>)> {
    let store = state.terminal_log_store.read().await;
    let association = store.association(&stream_id);
    let assoc = association.ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "stream not found",
                "run_id": run_id,
                "stream_id": stream_id,
            })),
        )
    })?;
    if assoc.run_id != run_id {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "stream does not belong to run",
                "run_id": run_id,
                "stream_id": stream_id,
            })),
        ));
    }
    let mut snapshot = store.snapshot(&stream_id, params.cursor, params.limit);
    snapshot.run_id = assoc.run_id.clone();
    Ok(Json(snapshot))
}

#[derive(Debug, serde::Deserialize)]
struct TerminalSearchQuery {
    q: String,
}

async fn search_terminal(
    State(state): State<GatewayState>,
    AxumPath((run_id, stream_id)): AxumPath<(String, String)>,
    Query(params): Query<TerminalSearchQuery>,
) -> Result<Json<TerminalSearchResult>, (StatusCode, Json<serde_json::Value>)> {
    let store = state.terminal_log_store.read().await;
    let assoc = store.association(&stream_id).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "stream not found",
                "run_id": run_id,
                "stream_id": stream_id,
            })),
        )
    })?;
    if assoc.run_id != run_id {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "stream does not belong to run",
                "run_id": run_id,
                "stream_id": stream_id,
            })),
        ));
    }
    let matches = store
        .search(&stream_id, &params.q)
        .into_iter()
        .map(
            |(frame_sequence, frame_timestamp, snippet)| TerminalSearchMatch {
                frame_sequence,
                frame_timestamp,
                snippet,
            },
        )
        .collect();
    Ok(Json(TerminalSearchResult {
        schema_version: SchemaVersion::v1(),
        terminal_session_id: stream_id,
        query: params.q,
        matches,
    }))
}

#[derive(Debug, serde::Deserialize)]
struct TerminalJumpQuery {
    event_id: String,
}

async fn jump_terminal_to_event(
    State(state): State<GatewayState>,
    AxumPath((run_id, stream_id)): AxumPath<(String, String)>,
    Query(params): Query<TerminalJumpQuery>,
) -> Result<Json<TerminalJumpResult>, (StatusCode, Json<serde_json::Value>)> {
    let store = state.terminal_log_store.read().await;
    let assoc = store.association(&stream_id).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "stream not found",
                "run_id": run_id,
                "stream_id": stream_id,
            })),
        )
    })?;
    if assoc.run_id != run_id {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "stream does not belong to run",
                "run_id": run_id,
                "stream_id": stream_id,
            })),
        ));
    }
    let frame_sequence = store.jump_to_event(&stream_id, &params.event_id);
    Ok(Json(TerminalJumpResult {
        schema_version: SchemaVersion::v1(),
        terminal_session_id: stream_id,
        event_id: params.event_id,
        frame_sequence,
        found: frame_sequence.is_some(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opensymphony_gateway_schema::event_journal::{
        EventActor, EventKind, StreamErrorType,
    };
    use crate::opensymphony_memory::MemoryRepositorySource;

    #[tokio::test]
    async fn timed_out_gateway_command_cannot_apply_after_delayed_consume() {
        use crate::opensymphony_gateway_schema::approval::{
            OperatorAnswer, OperatorInteraction, OperatorInteractionKind,
        };

        let now = Utc::now();
        let delivery = OperatorCommandFence::default();
        let (reply, received) = tokio::sync::oneshot::channel();
        let (commands, mut queued) = tokio::sync::mpsc::channel(1);
        assert!(
            commands
                .try_send(OperatorCommand::Response {
                    interaction: OperatorInteraction {
                        request_id: "queued".into(),
                        run_id: "run".into(),
                        issue_id: "issue".into(),
                        issue_identifier: "COE-612".into(),
                        session_id: "session".into(),
                        generation: 1,
                        rpc_id: "1".into(),
                        kind: OperatorInteractionKind::Permission,
                        title: "Permission".into(),
                        options: Vec::new(),
                        questions: Vec::new(),
                        plan: None,
                        requested_at: now,
                        expires_at: now + chrono::Duration::minutes(1),
                    },
                    answer: OperatorAnswer::Cancel,
                    reply,
                    delivery: delivery.clone(),
                })
                .is_ok(),
            "queue before busy scheduler tick"
        );

        assert!(
            await_operator_delivery(received, &delivery, Duration::from_millis(10))
                .await
                .is_err()
        );
        let command = queued.recv().await.expect("delayed command");
        let OperatorCommand::Response {
            delivery, reply, ..
        } = command
        else {
            panic!("response command");
        };
        assert!(!delivery.claim(), "a 503 fences scheduler application");
        assert!(
            reply.send(Ok(())).is_err(),
            "failure receipt already closed"
        );
    }

    #[tokio::test]
    async fn gateway_waits_for_ack_after_scheduler_claims_command() {
        let delivery = OperatorCommandFence::default();
        let (reply, received) = tokio::sync::oneshot::channel();
        assert!(delivery.claim());
        let send = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            reply.send(Ok(())).expect("acknowledge claimed command");
        });
        assert!(
            await_operator_delivery(received, &delivery, Duration::from_millis(1))
                .await
                .expect("claim waits for actual ack")
                .is_ok()
        );
        send.await.expect("ack task");
    }

    #[test]
    fn dropped_gateway_receipt_cancels_unclaimed_command() {
        let receipt_guard = OperatorCommandReceiptGuard(OperatorCommandFence::default());
        let delayed_command = receipt_guard.0.clone();
        drop(receipt_guard);
        assert!(!delayed_command.claim());
    }

    #[test]
    fn completed_tasks_sort_puts_undated_rows_last_in_both_directions() {
        fn row(issue_key: &str, completed_at: Option<&str>) -> MemoryCompletedTask {
            MemoryCompletedTask {
                issue_key: issue_key.to_string(),
                concept_id: String::new(),
                bundle_id: None,
                title: issue_key.to_string(),
                state: None,
                milestone: None,
                url: None,
                completed_at: completed_at.map(|value| {
                    DateTime::parse_from_rfc3339(value)
                        .expect("test timestamp")
                        .with_timezone(&Utc)
                }),
                prs: Vec::new(),
                source: MemoryCompletedTaskSource::Memory,
            }
        }

        let mut rows = vec![
            row("COE-2", None),
            row("COE-100", Some("2026-06-01T00:00:00Z")),
            row("COE-99", Some("2026-06-03T00:00:00Z")),
        ];
        sort_completed_tasks(&mut rows, CompletedTasksSort::CompletedDesc);
        assert_eq!(
            rows.iter()
                .map(|row| row.issue_key.as_str())
                .collect::<Vec<_>>(),
            vec!["COE-99", "COE-100", "COE-2"],
        );
        sort_completed_tasks(&mut rows, CompletedTasksSort::CompletedAsc);
        assert_eq!(
            rows.iter()
                .map(|row| row.issue_key.as_str())
                .collect::<Vec<_>>(),
            vec!["COE-100", "COE-99", "COE-2"],
        );
        // Natural key order: COE-99 before COE-100 despite lexicographic order.
        sort_completed_tasks(&mut rows, CompletedTasksSort::IdAsc);
        assert_eq!(
            rows.iter()
                .map(|row| row.issue_key.as_str())
                .collect::<Vec<_>>(),
            vec!["COE-2", "COE-99", "COE-100"],
        );
    }

    #[tokio::test]
    async fn persisted_graph_reads_do_not_require_ast_enabled() {
        let catalog = tempfile::tempdir().expect("catalog temp dir");
        let repository = tempfile::tempdir().expect("repository temp dir");
        std::fs::write(
            repository.path().join("opensymphony-memory.yaml"),
            "code_intel:\n  enabled: true\n  ast:\n    enabled: false\n",
        )
        .expect("repository config");
        let mut config = MemoryConfig::load(catalog.path(), None).expect("catalog config");
        config.repository_sources.insert(
            "repo-a".to_string(),
            MemoryRepositorySource {
                repository_id: "repo-a".to_string(),
                root: repository.path().to_path_buf(),
                commit_sha: None,
                project_scope_ids: BTreeSet::new(),
                target_branch: None,
            },
        );

        let resolved = code_memory_for_graph_read(&config, "repo-a")
            .await
            .expect("persisted graph reads should remain available");
        assert!(!resolved.code_intel.ast.enabled);
        let live_error = code_memory_for_live_graph_read(&config, "repo-a")
            .await
            .expect_err("live overlays should retain AST gating");
        assert_eq!(live_error.0, StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn unmatched_configured_workspace_has_no_repository_fallback() {
        let catalog = tempfile::tempdir().expect("catalog temp dir");
        let repository = tempfile::tempdir().expect("repository temp dir");
        let workspace = tempfile::tempdir().expect("workspace temp dir");
        let mut config = MemoryConfig::load(catalog.path(), None).expect("catalog config");
        config.repository_sources.insert(
            "repo-a".to_string(),
            MemoryRepositorySource {
                repository_id: "repo-a".to_string(),
                root: repository.path().to_path_buf(),
                commit_sha: None,
                project_scope_ids: BTreeSet::new(),
                target_branch: None,
            },
        );

        assert_eq!(
            code_repo_id_for_workspace(workspace.path(), Some(&config)),
            None
        );
    }

    #[test]
    fn local_clone_origin_matches_registered_repository_root() {
        let catalog = tempfile::tempdir().expect("catalog temp dir");
        let repository = tempfile::tempdir().expect("repository temp dir");
        let workspace = tempfile::tempdir().expect("workspace temp dir");
        run_git(repository.path(), &["init"]);
        run_git(workspace.path(), &["init"]);
        run_git(
            workspace.path(),
            &[
                "remote",
                "add",
                "origin",
                repository.path().to_str().expect("repository path"),
            ],
        );
        let mut config = MemoryConfig::load(catalog.path(), None).expect("catalog config");
        config.repository_sources.insert(
            "repo-a".to_string(),
            MemoryRepositorySource {
                repository_id: "repo-a".to_string(),
                root: repository.path().to_path_buf(),
                commit_sha: None,
                project_scope_ids: BTreeSet::new(),
                target_branch: None,
            },
        );

        assert_eq!(
            code_repo_id_for_workspace(workspace.path(), Some(&config)),
            Some("repo-a".to_string())
        );
    }

    #[test]
    fn equivalent_git_remote_spellings_normalize_to_one_identity() {
        assert_eq!(
            normalize_git_remote("git@github.com:org/repo.git"),
            normalize_git_remote("https://github.com/org/repo.git"),
        );
        assert_eq!(
            normalize_git_remote("ssh://git@github.com:org/repo/"),
            normalize_git_remote("http://github.com/org/repo"),
        );
        assert_eq!(
            normalize_git_remote("ssh://git@github.com/org/repo.git"),
            normalize_git_remote("https://github.com/org/repo"),
        );
        assert_ne!(
            normalize_git_remote("https://github.com/Team/Repo.git"),
            normalize_git_remote("https://github.com/team/repo.git"),
        );
    }

    #[tokio::test]
    async fn unbound_run_validates_requested_repository_against_workspace() {
        let catalog = tempfile::tempdir().expect("catalog temp dir");
        let repository = tempfile::tempdir().expect("repository temp dir");
        let other_repository = tempfile::tempdir().expect("other repository temp dir");
        let mut config = MemoryConfig::load(catalog.path(), None).expect("catalog config");
        for (repository_id, root) in [
            ("repo-a", repository.path()),
            ("repo-b", other_repository.path()),
        ] {
            config.repository_sources.insert(
                repository_id.to_string(),
                MemoryRepositorySource {
                    repository_id: repository_id.to_string(),
                    root: root.to_path_buf(),
                    commit_sha: None,
                    project_scope_ids: BTreeSet::new(),
                    target_branch: None,
                },
            );
        }

        let error = run_repository_id(
            Some("repo-b".to_string()),
            repository.path(),
            Some(&config),
            None,
        )
        .await
        .expect_err("requested repository must match the unbound workspace");
        assert_eq!(error.0, StatusCode::BAD_REQUEST);

        assert_eq!(
            run_repository_id(
                Some("repo-a".to_string()),
                repository.path(),
                Some(&config),
                None,
            )
            .await
            .expect("matching requested repository should resolve"),
            Some("repo-a".to_string())
        );
    }

    #[test]
    fn journal_error_mapping_preserves_invalid_cursor_sequence() {
        let err = JournalError::InvalidCursor {
            reason: "cursor is older than retained events".into(),
        };

        let stream_err = stream_error_from_journal_error(&err, 37);

        assert_eq!(stream_err.error_type, StreamErrorType::CursorNotFound);
        assert!(stream_err.message.contains("37"));
        assert!(stream_err.recoverable);
    }

    #[test]
    fn journal_error_mapping_keeps_backpressure_recoverable() {
        let err = JournalError::Backpressure { capacity: 100 };

        let stream_err = stream_error_from_journal_error(&err, 12);

        assert_eq!(stream_err.error_type, StreamErrorType::Backpressure);
        assert!(stream_err.recoverable);
    }

    #[test]
    fn tracker_state_kind_mapping_uses_stable_linear_kind() {
        assert_eq!(
            map_tracker_state_kind_to_graph_category(&TrackerIssueStateKind::Started),
            TaskGraphStateCategory::InProgress
        );
        assert_eq!(
            map_tracker_state_kind_to_graph_category(&TrackerIssueStateKind::Completed),
            TaskGraphStateCategory::Done
        );
        assert_eq!(
            map_tracker_state_kind_to_graph_category(&TrackerIssueStateKind::Unknown(
                "custom-review".to_owned()
            )),
            TaskGraphStateCategory::Todo
        );
    }

    #[test]
    fn memory_graph_memory_errors_do_not_expose_local_paths() {
        let local_path = PathBuf::from("/tmp/private/index.duckdb");
        let (status, Json(body)) = memory_graph_error(MemoryGraphProjectionError::Memory(
            MemoryError::PathOutsideRepo {
                path: local_path.clone(),
                repo_root: PathBuf::from("/tmp/private/repo"),
            },
        ));

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body["error"]["message"], "memory graph projection failed");
        assert!(!body.to_string().contains("/tmp/private"));

        let (status, Json(body)) = memory_graph_error(MemoryGraphProjectionError::Memory(
            MemoryError::InvalidInput(format!("bad request for {}", local_path.display())),
        ));
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["message"], "invalid memory graph request");
        assert!(!body.to_string().contains("/tmp/private"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_readiness_cache_runs_subprocess_once_within_ttl() {
        use crate::opensymphony_gateway_schema::model_settings::CredentialStatusKind;
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("temp dir should be created");
        let count_file = temp.path().join("count.txt");
        let fake_codex = temp.path().join("codex");
        std::fs::write(
            &fake_codex,
            format!(
                r#"#!/bin/sh
echo run >> '{}'
if [ "$1" = "--version" ]; then
  echo "codex-cli 0.138.0"
  exit 0
fi
if [ "$1" = "app-server" ] && [ "$2" = "--help" ]; then
  echo "Usage: codex app-server"
  exit 0
fi
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  echo "Logged in using ChatGPT"
  exit 0
fi
exit 2
"#,
                count_file.display()
            ),
        )
        .expect("fake codex script should be written");
        let mut permissions = std::fs::metadata(&fake_codex)
            .expect("fake codex metadata should be readable")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&fake_codex, permissions)
            .expect("fake codex script should be executable");

        let cache = CodexReadinessCache::default();
        let command = fake_codex
            .to_str()
            .expect("fake codex path should be utf-8");
        let first = cache.readiness(command).await;
        let second = cache.readiness(command).await;

        assert_eq!(first.subscription_status, CredentialStatusKind::Installed);
        assert_eq!(second, first);
        let runs = std::fs::read_to_string(&count_file).expect("count file should exist");
        assert_eq!(
            runs.lines().count(),
            3,
            "three probes should run only for the first cache miss"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_readiness_concurrent_cache_misses_share_refresh() {
        use crate::opensymphony_gateway_schema::model_settings::CredentialStatusKind;
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("temp dir should be created");
        let count_file = temp.path().join("count.txt");
        let fake_codex = temp.path().join("codex");
        std::fs::write(
            &fake_codex,
            format!(
                r#"#!/bin/sh
sleep 1
echo run >> '{}'
if [ "$1" = "--version" ]; then
  echo "codex-cli 0.138.0"
  exit 0
fi
if [ "$1" = "app-server" ] && [ "$2" = "--help" ]; then
  echo "Usage: codex app-server"
  exit 0
fi
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  echo "Logged in using ChatGPT"
  exit 0
fi
exit 2
"#,
                count_file.display()
            ),
        )
        .expect("fake codex script should be written");
        let mut permissions = std::fs::metadata(&fake_codex)
            .expect("fake codex metadata should be readable")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&fake_codex, permissions)
            .expect("fake codex script should be executable");

        let cache = CodexReadinessCache::default();
        let command = fake_codex
            .to_str()
            .expect("fake codex path should be utf-8");
        let (first, second) = tokio::join!(cache.readiness(command), cache.readiness(command));

        assert_eq!(first.subscription_status, CredentialStatusKind::Installed);
        assert_eq!(second, first);
        let runs = std::fs::read_to_string(&count_file).expect("count file should exist");
        assert_eq!(
            runs.lines().count(),
            3,
            "concurrent cache misses should run one shared set of probes"
        );
    }

    #[tokio::test]
    async fn codex_readiness_refresh_failure_is_not_cached() {
        use crate::opensymphony_gateway_schema::model_settings::CredentialStatusKind;

        let cache = CodexReadinessCache::default();
        let (sender, receiver) = tokio::sync::watch::channel(None);
        drop(sender);
        {
            let mut state = cache.state.lock().await;
            state.in_flight = Some(receiver);
        }

        let readiness = cache.readiness("codex").await;

        assert_eq!(readiness.subscription_status, CredentialStatusKind::Unknown);
        assert_eq!(readiness.checked_by, "codex_readiness_refresh_failed");
        let settings = model_settings_for_llm_api_key_and_codex_readiness(None, readiness.clone());
        assert!(settings.credential_statuses.iter().any(|status| {
            status.credential_reference_id == "credential:codex-cli:chatgpt-login"
                && status.status == CredentialStatusKind::Unknown
                && status.checked_by == "codex_readiness_refresh_failed"
        }));
        let state = cache.state.lock().await;
        assert!(
            state.entry.is_none(),
            "fallback readiness from a failed refresh should not be cached"
        );
        assert!(state.in_flight.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_readiness_probe_timeout_returns_unknown_status() {
        use crate::opensymphony_gateway_schema::model_settings::CredentialStatusKind;
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("temp dir should be created");
        let fake_codex = temp.path().join("codex");
        std::fs::write(
            &fake_codex,
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "codex-cli 0.138.0"
  exit 0
fi
if [ "$1" = "app-server" ] && [ "$2" = "--help" ]; then
  echo "Usage: codex app-server"
  exit 0
fi
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  sleep 30
fi
exit 2
"#,
        )
        .expect("fake codex script should be written");
        let mut permissions = std::fs::metadata(&fake_codex)
            .expect("fake codex metadata should be readable")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&fake_codex, permissions)
            .expect("fake codex script should be executable");

        let command = fake_codex
            .to_str()
            .expect("fake codex path should be utf-8");
        let readiness = tokio::time::timeout(
            Duration::from_secs(20),
            detect_codex_local_readiness(command),
        )
        .await
        .expect("probe timeout should bound a hanging Codex login status command");
        assert_eq!(readiness.cli_status, CredentialStatusKind::Installed);
        assert_eq!(readiness.app_server_status, CredentialStatusKind::Installed);
        assert_eq!(readiness.login_status, CredentialStatusKind::Unknown);
        assert_eq!(readiness.subscription_status, CredentialStatusKind::Unknown);
        assert!(readiness.detail.contains("did not report a recognized"));
    }

    #[test]
    fn serialize_stream_error_matches_flat_error_type_contract() {
        let json = serialize_stream_error(&StreamError::server_error("boom"));
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid json");

        assert_eq!(value["error_type"], "server_error");
        assert_eq!(value["message"], "boom");
        assert_eq!(value["recoverable"], false);
    }

    #[test]
    fn ws_error_frame_prefixes_stream_error_payload() {
        let frame = ws_error_frame(&StreamError::server_error("boom"));
        let payload = frame
            .strip_prefix("__error__ ")
            .expect("frame has error prefix");
        let value: serde_json::Value = serde_json::from_str(payload).expect("valid json");

        assert_eq!(value["error_type"], "server_error");
        assert_eq!(value["message"], "boom");
    }

    #[test]
    fn ws_event_frame_prefixes_event_payload() {
        let event = EventRecord::builder()
            .event_id("evt_ws_frame")
            .sequence(7)
            .actor(EventActor::system("test"))
            .kind(EventKind::RunStarted)
            .summary("frame test")
            .build();

        let frame = ws_event_frame(&event).expect("event serializes");
        let payload = frame
            .strip_prefix("__event__ ")
            .expect("frame has event prefix");
        let value: serde_json::Value = serde_json::from_str(payload).expect("valid json");

        assert_eq!(value["event_id"], "evt_ws_frame");
        assert_eq!(value["sequence"], 7);
    }

    #[test]
    fn web_asset_mime_table_is_the_extension_source_of_truth() {
        let mut seen = BTreeSet::new();

        for (extension, mime) in KNOWN_ASSET_MIME_TYPES {
            assert!(!extension.is_empty(), "extension should not be empty");
            assert_ne!(*mime, "application/octet-stream");
            assert!(seen.insert(*extension), "duplicate extension: {extension}");
            assert!(path_has_known_extension(&format!("asset.{extension}")));
            assert_eq!(
                mime_type(StdPath::new(&format!("asset.{extension}"))),
                *mime
            );
        }

        assert!(path_has_known_extension("asset.MP4"));
        assert_eq!(mime_type(StdPath::new("asset.MP4")), "video/mp4");
        assert!(!path_has_known_extension("route/without-extension"));
        assert!(!path_has_known_extension("asset.unknown"));
        assert_eq!(
            mime_type(StdPath::new("asset.unknown")),
            "application/octet-stream"
        );
    }

    #[test]
    fn allowed_actions_for_running_issue_includes_comment_followup_workspace_and_debug() {
        let issue = test_issue(
            ControlPlaneIssueRuntimeState::Running,
            TestIssueFlags {
                workspace: true,
                harness: true,
                detached: false,
            },
        );
        let actions = allowed_actions_for_issue(&issue, true);
        assert!(actions.contains(&RunAction::Cancel));
        assert!(actions.contains(&RunAction::Pause));
        assert!(actions.contains(&RunAction::Comment));
        assert!(actions.contains(&RunAction::CreateFollowup));
        assert!(actions.contains(&RunAction::OpenWorkspace));
        assert!(actions.contains(&RunAction::Debug));
        assert!(!actions.contains(&RunAction::Retry));
        assert!(!actions.contains(&RunAction::Rehydrate));
        assert!(!actions.contains(&RunAction::Resume));
    }

    #[test]
    fn allowed_actions_for_running_issue_without_workspace_hides_workspace_and_debug() {
        let issue = test_issue(
            ControlPlaneIssueRuntimeState::Running,
            TestIssueFlags {
                workspace: false,
                harness: false,
                detached: false,
            },
        );
        let actions = allowed_actions_for_issue(&issue, true);
        assert!(actions.contains(&RunAction::Comment));
        assert!(actions.contains(&RunAction::CreateFollowup));
        assert!(!actions.contains(&RunAction::OpenWorkspace));
        assert!(!actions.contains(&RunAction::Debug));
    }

    #[test]
    fn allowed_actions_for_terminal_issue_excludes_comment_and_followup() {
        let issue = test_issue(
            ControlPlaneIssueRuntimeState::Completed,
            TestIssueFlags {
                workspace: true,
                harness: true,
                detached: false,
            },
        );
        let actions = allowed_actions_for_issue(&issue, true);
        assert!(actions.contains(&RunAction::Retry));
        assert!(actions.contains(&RunAction::Rehydrate));
        assert!(actions.contains(&RunAction::OpenWorkspace));
        assert!(actions.contains(&RunAction::Debug));
        assert!(!actions.contains(&RunAction::Comment));
        assert!(!actions.contains(&RunAction::CreateFollowup));
        assert!(!actions.contains(&RunAction::Cancel));
        assert!(!actions.contains(&RunAction::Pause));
        assert!(!actions.contains(&RunAction::Resume));
    }

    #[test]
    fn hierarchy_changed_parent_exposes_generation_checked_replan() {
        let mut issue = test_issue(
            ControlPlaneIssueRuntimeState::Idle,
            TestIssueFlags {
                workspace: false,
                harness: false,
                detached: false,
            },
        );
        issue.blocked = true;
        issue.hierarchy_generation = Some(7);
        issue.hierarchy_blocked_reason = Some("HierarchyChanged".to_owned());

        let actions = allowed_actions_for_issue(&issue, true);
        assert!(actions.contains(&RunAction::Replan));
        assert!(safe_actions_for_issue(&issue).replan);
    }

    #[test]
    fn allowed_actions_detach_matches_stream_health() {
        let stalled = test_issue(
            ControlPlaneIssueRuntimeState::RetryQueued,
            TestIssueFlags {
                workspace: false,
                harness: false,
                detached: false,
            },
        );
        assert!(allowed_actions_for_issue(&stalled, true).contains(&RunAction::Detach));

        let healthy = test_issue(
            ControlPlaneIssueRuntimeState::Running,
            TestIssueFlags {
                workspace: false,
                harness: false,
                detached: false,
            },
        );
        assert!(!allowed_actions_for_issue(&healthy, true).contains(&RunAction::Detach));

        let already_detached = test_issue(
            ControlPlaneIssueRuntimeState::Running,
            TestIssueFlags {
                workspace: false,
                harness: false,
                detached: true,
            },
        );
        assert!(!allowed_actions_for_issue(&already_detached, true).contains(&RunAction::Detach));
    }

    #[test]
    fn safe_actions_for_healthy_running_issue_allows_cancel_forbids_detach() {
        let issue = test_issue(
            ControlPlaneIssueRuntimeState::Running,
            TestIssueFlags {
                workspace: false,
                harness: false,
                detached: false,
            },
        );
        let safe = safe_actions_for_issue(&issue);
        assert!(safe.cancel);
        assert!(!safe.retry);
        assert!(!safe.rehydrate);
        assert!(
            !safe.detach,
            "detach must be unsafe on a healthy running issue"
        );
    }

    #[test]
    fn repository_binding_blocker_keeps_typed_diagnostic_in_gateway_overlay() {
        let mut issue = test_issue(
            ControlPlaneIssueRuntimeState::Idle,
            TestIssueFlags::default(),
        );
        issue.blocked = true;
        issue.repository_binding = Some(RepositoryBindingOutcome::MissingBinding);

        let overlay = build_runtime_overlay(&issue, true);
        assert_eq!(
            overlay.blocker_summary.as_deref(),
            Some("Repository binding missing")
        );
    }

    #[test]
    fn safe_actions_for_stalled_issue_allows_detach() {
        let issue = test_issue(
            ControlPlaneIssueRuntimeState::RetryQueued,
            TestIssueFlags {
                workspace: false,
                harness: false,
                detached: false,
            },
        );
        let safe = safe_actions_for_issue(&issue);
        assert!(
            safe.detach,
            "detach must be safe when the stream is stalled"
        );
        assert!(!safe.cancel);
        assert!(!safe.retry);
    }

    #[test]
    fn safe_actions_for_already_detached_issue_forbids_detach() {
        let issue = test_issue(
            ControlPlaneIssueRuntimeState::Running,
            TestIssueFlags {
                workspace: false,
                harness: false,
                detached: true,
            },
        );
        let safe = safe_actions_for_issue(&issue);
        assert!(
            !safe.detach,
            "detach must be unsafe when the issue is already detached"
        );
    }

    #[derive(Default)]
    struct TestIssueFlags {
        workspace: bool,
        harness: bool,
        detached: bool,
    }

    fn test_issue(
        runtime_state: ControlPlaneIssueRuntimeState,
        flags: TestIssueFlags,
    ) -> ControlPlaneIssueSnapshot {
        ControlPlaneIssueSnapshot {
            operator_interactions: Vec::new(),
            harness_capability: None,
            execution_profile: None,
            wait: None,
            issue_usage: None,
            identifier: "COE-414".into(),
            title: "Test issue".into(),
            tracker_state: "in_progress".into(),
            runtime_state,
            last_outcome: ControlPlaneWorkerOutcome::Unknown,
            last_event_at: Utc::now(),
            conversation_id_suffix: if flags.harness {
                "abc".into()
            } else {
                String::new()
            },
            codex_thread_id: None,
            workspace_path_suffix: if flags.workspace {
                "/workspace".into()
            } else {
                String::new()
            },
            branch_name: None,
            pr_url: None,
            project_id: None,
            project_slug: None,
            project_name: None,
            workspace_label: flags.workspace.then(|| "workspace".to_string()),
            retry_count: 0,
            release_reason: None,
            claimed_at: None,
            started_at: None,
            finished_at: None,
            turn_count: 0,
            max_turns: 0,
            runtime_seconds: 0,
            blocked: false,
            hierarchy_generation: None,
            hierarchy_blocked_reason: None,
            dispatch_reason: None,
            repository_binding: None,
            blocked_by: Vec::new(),
            server_base_url: if flags.harness {
                Some("http://localhost:3000".into())
            } else {
                None
            },
            transport_target: None,
            http_auth_mode: None,
            websocket_auth_mode: None,
            websocket_query_param_name: None,
            recent_events: vec![],
            modified_files: vec![],
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            total_tokens: 0,
            detached: flags.detached,
            cancel_requested: false,
            cancel_acknowledged: false,
            cancel_failed: false,
            cancel_timed_out: false,
            cancel_reason: None,
            operator: None,
        }
    }

    // Helpers for validation status tests.
    fn file_change(path: &str) -> ControlPlaneFileChange {
        ControlPlaneFileChange {
            path: path.into(),
            change_kind: ControlPlaneFileChangeKind::Modified,
            lines_added: 1,
            lines_removed: 1,
            diff: None,
        }
    }

    fn issue_with_outcome_and_files(
        runtime_state: ControlPlaneIssueRuntimeState,
        outcome: ControlPlaneWorkerOutcome,
        files: Vec<ControlPlaneFileChange>,
    ) -> ControlPlaneIssueSnapshot {
        let mut issue = test_issue(runtime_state, TestIssueFlags::default());
        issue.last_outcome = outcome;
        issue.modified_files = files;
        issue
    }

    fn validation_status_for_test(issue: &ControlPlaneIssueSnapshot) -> ValidationStatus {
        validation_status_for_issue(issue, !issue.modified_files.is_empty())
    }

    fn run_git(workspace_path: &StdPath, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(workspace_path)
            .env("GIT_AUTHOR_NAME", "OpenSymphony Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "OpenSymphony Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(unix)]
    #[test]
    fn workspace_pr_url_uses_gh_pr_view_output() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("temp dir");
        let workspace = temp.path().join("COE-461");
        std::fs::create_dir(&workspace).expect("create workspace");
        let fake_gh = temp.path().join("gh");
        std::fs::write(
            &fake_gh,
            "#!/bin/sh\nprintf '%s\\n' 'https://github.com/kumanday/OpenSymphony/pull/461'\n",
        )
        .expect("write fake gh");
        let mut perms = std::fs::metadata(&fake_gh)
            .expect("fake gh metadata")
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_gh, perms).expect("chmod fake gh");

        assert_eq!(
            workspace_pr_url_from_command(&workspace, fake_gh.to_str().expect("utf-8 path"))
                .as_deref(),
            Some("https://github.com/kumanday/OpenSymphony/pull/461")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pr_url_cache_resolves_in_background_without_blocking_lookup() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("temp dir");
        let workspace = temp.path().join("COE-461");
        std::fs::create_dir(&workspace).expect("create workspace");
        let fake_gh = temp.path().join("gh");
        std::fs::write(
            &fake_gh,
            "#!/bin/sh\nprintf '%s\\n' 'https://github.com/kumanday/OpenSymphony/pull/461'\n",
        )
        .expect("write fake gh");
        let mut perms = std::fs::metadata(&fake_gh)
            .expect("fake gh metadata")
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_gh, perms).expect("chmod fake gh");
        let fake_gh = fake_gh.to_str().expect("utf-8 path").to_owned();

        let cache = PrUrls::default();
        // First lookup misses: it must return immediately (no URL yet) and
        // kick off the background resolution.
        assert_eq!(cache.lookup(workspace.clone(), fake_gh.clone()), None);

        let resolved = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(url) = cache.lookup(workspace.clone(), fake_gh.clone()) {
                    return url;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("background pr url resolution");
        assert_eq!(
            resolved,
            "https://github.com/kumanday/OpenSymphony/pull/461"
        );
    }

    #[test]
    fn pr_url_misses_expire_sooner_than_hits() {
        let hit = PrUrlCacheEntry {
            resolved_at: Instant::now().checked_sub(Duration::from_secs(30)),
            url: Some("https://github.com/kumanday/OpenSymphony/pull/461".to_owned()),
            in_flight: false,
        };
        let miss = PrUrlCacheEntry {
            resolved_at: Instant::now().checked_sub(Duration::from_secs(30)),
            url: None,
            in_flight: false,
        };
        let recent_miss = PrUrlCacheEntry {
            resolved_at: Some(Instant::now()),
            url: None,
            in_flight: false,
        };
        let unresolved = PrUrlCacheEntry {
            resolved_at: None,
            url: None,
            in_flight: false,
        };

        // A 30s-old hit is still inside the 60s hit TTL; a 30s-old miss is
        // well past the 5s miss TTL and must be retried.
        assert!(pr_url_entry_fresh(&hit));
        assert!(!pr_url_entry_fresh(&miss));
        assert!(pr_url_entry_fresh(&recent_miss));
        assert!(!pr_url_entry_fresh(&unresolved));
    }

    #[test]
    fn parse_git_numstat_z_handles_regular_rename_and_binary_entries() {
        // Regular entry, rename entry (empty path column + two NUL paths),
        // a binary entry reporting `-` counts, and a path containing a tab
        // (legal in git; only the first two columns are numstat fields).
        let output = "3\t1\tsrc/main.rs\0\
                      5\t2\t\0src/old_name.rs\0src/new_name.rs\0\
                      -\t-\tassets/logo.png\0\
                      4\t0\tweird\tname.txt\0";
        let counts = parse_git_numstat_z(output);

        assert_eq!(counts.get("src/main.rs"), Some(&(3, 1)));
        assert_eq!(counts.get("src/new_name.rs"), Some(&(5, 2)));
        assert_eq!(counts.get("assets/logo.png"), Some(&(0, 0)));
        assert_eq!(counts.get("weird\tname.txt"), Some(&(4, 0)));
        assert_eq!(counts.len(), 4);
    }

    #[test]
    fn workspace_run_file_changes_report_batched_counts_for_renames() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let workspace = temp.path();
        std::fs::create_dir_all(workspace.join("src")).expect("create src");
        let body: String = (0..40).map(|i| format!("line {i}\n")).collect();
        std::fs::write(workspace.join("src/original.rs"), &body).expect("write original");

        run_git(workspace, &["init"]);
        run_git(workspace, &["checkout", "-B", "main"]);
        run_git(workspace, &["add", "src/original.rs"]);
        run_git(
            workspace,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "initial",
                "--no-gpg-sign",
            ],
        );

        std::fs::rename(
            workspace.join("src/original.rs"),
            workspace.join("src/renamed.rs"),
        )
        .expect("rename file");
        std::fs::write(workspace.join("src/renamed.rs"), format!("{body}tail\n"))
            .expect("modify renamed file");
        run_git(workspace, &["add", "-A"]);

        let changes = build_workspace_run_file_changes(workspace).expect("build workspace changes");
        let renamed = changes
            .iter()
            .find(|change| change.path == "src/renamed.rs")
            .expect("renamed change");
        assert_eq!(renamed.previous_path.as_deref(), Some("src/original.rs"));
        assert_eq!(renamed.lines_added, 1);
        assert_eq!(renamed.lines_removed, 0);
    }

    #[test]
    fn sanitize_file_path_preserves_workspace_relative_paths() {
        assert_eq!(
            sanitize_file_path("/tmp/opensymphony/workspace", "src/main.rs"),
            "src/main.rs"
        );
    }

    #[test]
    fn workspace_run_file_changes_include_tracked_and_untracked_files() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let workspace = temp.path();
        std::fs::create_dir_all(workspace.join("src")).expect("create src");
        std::fs::write(workspace.join("src/main.rs"), "fn main() {}\n").expect("write main");

        run_git(workspace, &["init"]);
        run_git(workspace, &["checkout", "-B", "main"]);
        run_git(workspace, &["add", "src/main.rs"]);
        run_git(
            workspace,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "initial",
                "--no-gpg-sign",
            ],
        );

        std::fs::write(
            workspace.join("src/main.rs"),
            "fn main() {\n    println!(\"changed\");\n}\n",
        )
        .expect("modify main");
        std::fs::write(workspace.join("src/new.rs"), "pub fn new_file() {}\n").expect("write new");

        let changes = build_workspace_run_file_changes(workspace).expect("build workspace changes");

        let modified = changes
            .iter()
            .find(|change| change.path == "src/main.rs")
            .expect("tracked change");
        assert_eq!(modified.change_kind, ControlPlaneFileChangeKind::Modified);
        assert!(modified.lines_added > 0);

        let created = changes
            .iter()
            .find(|change| change.path == "src/new.rs")
            .expect("untracked change");
        assert_eq!(created.change_kind, ControlPlaneFileChangeKind::Created);
        assert_eq!(created.lines_removed, 0);

        let diff = workspace_diff_for_change(workspace, modified).expect("diff tracked file");
        assert!(diff.contains("println!"));
        let created_diff =
            workspace_diff_for_change(workspace, created).expect("diff untracked file");
        assert!(created_diff.contains("+++ b/src/new.rs"));
        assert!(created_diff.contains("+pub fn new_file() {}"));
    }

    #[test]
    fn workspace_run_file_changes_can_use_head_without_default_branch_ref() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let workspace = temp.path();
        std::fs::create_dir_all(workspace.join("src")).expect("create src");
        std::fs::write(workspace.join("src/main.rs"), "fn main() {}\n").expect("write main");

        run_git(workspace, &["init"]);
        run_git(workspace, &["checkout", "-B", "feature/local"]);
        run_git(workspace, &["add", "src/main.rs"]);
        run_git(
            workspace,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "initial",
                "--no-gpg-sign",
            ],
        );

        std::fs::write(
            workspace.join("src/main.rs"),
            "fn main() {\n    println!(\"changed\");\n}\n",
        )
        .expect("modify main");

        let changes = build_workspace_run_file_changes(workspace).expect("build workspace changes");

        let modified = changes
            .iter()
            .find(|change| change.path == "src/main.rs")
            .expect("tracked change");
        assert_eq!(modified.change_kind, ControlPlaneFileChangeKind::Modified);
        assert!(modified.lines_added > 0);
    }

    #[test]
    fn workspace_comparison_base_uses_trusted_target_branch_over_mutable_workflow() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let workspace = temp.path();
        std::fs::write(workspace.join("WORKFLOW.md"), "Target branch: `develop`\n")
            .expect("write workflow");
        std::fs::write(workspace.join("README.md"), "baseline\n").expect("write baseline");

        run_git(workspace, &["init"]);
        run_git(workspace, &["checkout", "-B", "develop"]);
        run_git(workspace, &["add", "."]);
        run_git(
            workspace,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "baseline",
                "--no-gpg-sign",
            ],
        );
        let develop_revision =
            command_single_line(workspace, "git", &["rev-parse", "HEAD"]).expect("revision");
        run_git(workspace, &["checkout", "-B", "feature/worktree"]);
        std::fs::write(workspace.join("README.md"), "feature\n").expect("write feature");
        run_git(workspace, &["add", "README.md"]);
        run_git(
            workspace,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "feature",
                "--no-gpg-sign",
            ],
        );
        std::fs::write(
            workspace.join("WORKFLOW.md"),
            "Target branch: `feature/worktree`\n",
        )
        .expect("mutate workflow target");

        let untrusted = workspace_comparison_base(workspace, None).expect("workspace target");
        let trusted_target = Ok("develop".to_owned());
        let trusted =
            workspace_comparison_base(workspace, Some(&trusted_target)).expect("configured target");

        let head_revision =
            command_single_line(workspace, "git", &["rev-parse", "HEAD"]).expect("revision");
        assert_eq!(untrusted.merge_base, develop_revision);
        assert_eq!(trusted.merge_base, develop_revision);
        assert_ne!(untrusted.merge_base, head_revision);

        let missing_target = tempfile::tempdir().expect("missing target workspace");
        std::fs::write(missing_target.path().join("README.md"), "feature\n")
            .expect("write missing-target baseline");
        run_git(missing_target.path(), &["init"]);
        run_git(
            missing_target.path(),
            &["checkout", "-B", "feature/worktree"],
        );
        run_git(missing_target.path(), &["add", "."]);
        run_git(
            missing_target.path(),
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "feature",
                "--no-gpg-sign",
            ],
        );
        let missing_target_branch = Ok("develop".to_owned());
        assert!(
            workspace_comparison_base(missing_target.path(), Some(&missing_target_branch)).is_err()
        );
    }

    #[test]
    fn memory_comparison_bases_use_selected_repository_target_branch() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let workspace = temp.path();
        std::fs::write(
            workspace.join("WORKFLOW.md"),
            "Target branch: `feature/worktree`\n",
        )
        .expect("write workflow");
        std::fs::write(workspace.join("README.md"), "baseline\n").expect("write baseline");

        run_git(workspace, &["init"]);
        run_git(workspace, &["checkout", "-B", "develop"]);
        run_git(workspace, &["add", "."]);
        run_git(
            workspace,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "baseline",
                "--no-gpg-sign",
            ],
        );
        let develop_revision =
            command_single_line(workspace, "git", &["rev-parse", "HEAD"]).expect("revision");
        run_git(workspace, &["checkout", "-B", "feature/worktree"]);
        std::fs::write(workspace.join("README.md"), "feature\n").expect("write feature");
        run_git(workspace, &["add", "README.md"]);
        run_git(
            workspace,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "feature",
                "--no-gpg-sign",
            ],
        );

        let mut config = MemoryConfig::load(workspace, None).expect("memory config");
        config.code_index_target_branch = Some("develop".to_owned());
        let comparison_bases = comparison_bases_for_memory_config(&config);
        let resolved = comparison_bases
            .resolve("run", workspace)
            .expect("comparison base");
        assert_eq!(resolved.merge_base, develop_revision);
    }

    #[test]
    fn workspace_diff_for_untracked_file_does_not_require_git_repository() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let workspace = temp.path();
        std::fs::create_dir_all(workspace.join("src")).expect("create src");
        std::fs::write(workspace.join("src/new.rs"), "pub fn new_file() {}\n").expect("write new");
        let change = WorkspaceRunFileChange {
            path: "src/new.rs".to_owned(),
            query_path: "src/new.rs".to_owned(),
            previous_path: None,
            status_code: "??".to_owned(),
            change_kind: ControlPlaneFileChangeKind::Created,
            lines_added: 1,
            lines_removed: 0,
            snapshot_diff: None,
        };

        let diff = workspace_diff_for_change(workspace, &change).expect("diff untracked file");

        assert!(diff.contains("new file mode 100644"));
        assert!(diff.contains("+++ b/src/new.rs"));
        assert!(diff.contains("+pub fn new_file() {}"));
    }

    #[test]
    fn validation_status_cancel_failed_overrides_completed() {
        let mut issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Running,
            ControlPlaneWorkerOutcome::Completed,
            vec![file_change("src/main.rs")],
        );
        issue.cancel_failed = true;
        assert_eq!(validation_status_for_test(&issue), ValidationStatus::Error);
    }

    #[test]
    fn validation_status_detached_is_pending() {
        let mut issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Running,
            ControlPlaneWorkerOutcome::Completed,
            vec![file_change("src/main.rs")],
        );
        issue.detached = true;
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Pending
        );
    }

    #[test]
    fn validation_status_completed_without_checks_is_unknown() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Running,
            ControlPlaneWorkerOutcome::Completed,
            vec![file_change("src/main.rs")],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Unknown
        );
    }

    #[test]
    fn validation_status_failed_without_checks_is_unknown() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Running,
            ControlPlaneWorkerOutcome::Failed,
            vec![file_change("src/main.rs")],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Unknown
        );
    }

    #[test]
    fn validation_status_canceled_without_checks_is_unknown() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Running,
            ControlPlaneWorkerOutcome::Canceled,
            vec![file_change("src/main.rs")],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Unknown
        );
    }

    #[test]
    fn validation_status_running_with_files_is_running() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Running,
            ControlPlaneWorkerOutcome::Unknown,
            vec![file_change("src/main.rs")],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Running
        );
    }

    #[test]
    fn validation_status_running_without_files_is_pending() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Running,
            ControlPlaneWorkerOutcome::Unknown,
            vec![],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Pending
        );
    }

    #[test]
    fn validation_status_paused_is_pending() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Paused,
            ControlPlaneWorkerOutcome::Unknown,
            vec![file_change("src/main.rs")],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Pending
        );
    }

    #[test]
    fn validation_status_retry_queued_is_pending() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::RetryQueued,
            ControlPlaneWorkerOutcome::Unknown,
            vec![file_change("src/main.rs")],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Pending
        );
    }

    #[test]
    fn validation_status_releasing_is_pending() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Releasing,
            ControlPlaneWorkerOutcome::Unknown,
            vec![file_change("src/main.rs")],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Pending
        );
    }

    #[test]
    fn validation_status_no_files_is_skipped() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Idle,
            ControlPlaneWorkerOutcome::Unknown,
            vec![],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Skipped
        );
    }

    #[test]
    fn validation_status_idle_with_files_is_pending() {
        let issue = issue_with_outcome_and_files(
            ControlPlaneIssueRuntimeState::Idle,
            ControlPlaneWorkerOutcome::Unknown,
            vec![file_change("src/main.rs")],
        );
        assert_eq!(
            validation_status_for_test(&issue),
            ValidationStatus::Pending
        );
    }
}
