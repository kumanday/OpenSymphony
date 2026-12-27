use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::PathBuf,
    task::Poll,
    time::Duration,
};

use crate::opensymphony_domain::{
    CanonicalRepositoryId, DurationMs, ExternalEvent, ExternalEventKind, HarnessInterruptCommand,
    HarnessInterruptReason, HarnessInterruptStatus, IssueObservation, IssueWait,
    ParentVerificationEvidence, RepositoryBinding, RepositoryBindingOutcome, RepositoryIdentity,
    RepositoryInventoryEntry, RepositoryRouting, RepositoryRoutingMode, SafeRemoteFingerprint,
    TrackerErrorCategory, TrackerIssueRef, WaitReason, Watch, WorkerDisposition,
};
use crate::opensymphony_gateway_schema::approval::{
    OperatorAnswer, OperatorInteraction, OperatorInteractionKind,
};
use crate::opensymphony_orchestrator::{
    ChildEligibilityEvidence, ConversationId, ConversationMetadata, DispatchPolicy,
    HierarchySnapshot, IssueId, IssueIdentifier, IssueRef, IssueState, IssueStateCategory,
    LeaseKind, LeaseOwner, LeaseRecord, LeaseResource, NormalizedIssue, OperatorResponseDelivery,
    ParentEligibilityEvidence, ParentRepairPolicy, RecoveredRun, RecoveryRecord, ReleaseReason,
    RequiredMergeCommit, RetryAttempt, RetryEntry, RetryExhaustionRecord, RetryPendingRecord,
    RetryReason, RuntimeStreamState, Scheduler, SchedulerConfig, SchedulerStatus, TimestampMs,
    TokenCounters, TrackerBackend, TrackerIssue, TrackerIssueBlocker, TrackerIssueState,
    TrackerIssueStateKind, TrackerIssueStateSnapshot, TrackerIssueSummary, WorkerAbortReason,
    WorkerBackend, WorkerId, WorkerInterruptAcknowledgement, WorkerLaunch, WorkerOutcomeKind,
    WorkerOutcomeRecord, WorkerStartRequest, WorkerUpdate, WorkspaceBackend, WorkspaceKey,
    WorkspaceRecord, decide_issue_route,
};
use crate::opensymphony_workflow::RoutingConfig;
use chrono::{TimeZone, Utc};

fn ts(value: u64) -> TimestampMs {
    TimestampMs::new(value)
}

fn test_repair_policy() -> ParentRepairPolicy {
    ParentRepairPolicy {
        review_profile: "required".to_owned(),
        review_provider: "github".to_owned(),
        review_policy_generation: "policy-1".to_owned(),
        required_checks: true,
        required_review: true,
        merge_method: "squash".to_owned(),
    }
}

fn dt(value: u64) -> chrono::DateTime<Utc> {
    Utc.timestamp_millis_opt(value as i64)
        .single()
        .expect("timestamp should be valid")
}

fn scheduler_config() -> SchedulerConfig {
    SchedulerConfig {
        dispatch: Default::default(),
        poll_interval_ms: 1_000,
        max_concurrent_agents: 2,
        max_turns: 4,
        max_concurrent_agents_by_state: BTreeMap::new(),
        retry_policy: Default::default(),
        max_retry_attempts: None,
        stall_timeout_ms: Some(100),
        active_states: vec!["In Progress".to_string()],
        terminal_states: vec!["Done".to_string(), "Canceled".to_string()],
        tracker_project_id: None,
        tracker_project_slug: None,
        tracker_project_ids: Vec::new(),
        tracker_project_id_slug_fallbacks: Vec::new(),
        tracker_project_slugs: Vec::new(),
        routing: RoutingConfig {
            harness_profile: None,
            harness: "openhands_agent_server".into(),
            model: None,
            model_profile: None,
            harness_env: "OPENSYMPHONY_HARNESS".into(),
            model_env: "OPENSYMPHONY_MODEL".into(),
            model_profile_env: "OPENSYMPHONY_MODEL_PROFILE".into(),
            harness_from_env: false,
            model_from_env: false,
            model_profile_from_env: false,
            service_tier: Default::default(),
            service_tier_source: String::new(),
            dry_run: false,
        },
        repository_routing: None,
        running_state_refresh_interval_ms: 30_000,
    }
}

fn tracker_issue(id: &str, identifier: &str, state: &str, created_at: u64) -> TrackerIssue {
    TrackerIssue {
        id: id.to_string(),
        identifier: identifier.to_string(),
        url: format!("https://linear.app/example/{identifier}"),
        title: format!("Issue {identifier}"),
        description: Some("scheduler test fixture".to_string()),
        priority: Some(1),
        state: state.to_string(),
        state_kind: tracker_issue_state_kind_from_name(state),
        branch_name: None,
        pr_url: None,
        pr_urls: Vec::new(),
        labels: Vec::new(),
        project_id: None,
        project_slug: None,
        project_name: None,
        parent_id: None,
        parent: None,
        project_milestone: None,
        blocked_by: Vec::new(),
        sub_issues: Vec::new(),
        created_at: dt(created_at),
        updated_at: dt(created_at),
    }
}

fn tracker_issue_summary(issue: TrackerIssue) -> TrackerIssueSummary {
    TrackerIssueSummary {
        id: issue.id,
        identifier: issue.identifier,
        url: issue.url,
        title: issue.title,
        priority: issue.priority,
        state: issue.state,
        state_kind: issue.state_kind,
        blocked_by: issue.blocked_by,
        sub_issues: issue.sub_issues,
        created_at: issue.created_at,
        updated_at: issue.updated_at,
    }
}

fn tracker_issue_state_kind_from_name(state: &str) -> TrackerIssueStateKind {
    match state.trim().to_ascii_lowercase().as_str() {
        "backlog" => TrackerIssueStateKind::Backlog,
        "todo" => TrackerIssueStateKind::Unstarted,
        "in progress" | "review" | "human review" | "merging" => TrackerIssueStateKind::Started,
        "done" | "completed" | "closed" => TrackerIssueStateKind::Completed,
        "canceled" | "cancelled" => TrackerIssueStateKind::Canceled,
        other => TrackerIssueStateKind::Unknown(other.to_owned()),
    }
}

fn normalized_issue(id: &str, identifier: &str, state: &str) -> NormalizedIssue {
    NormalizedIssue {
        id: IssueId::new(id).expect("issue id should be valid"),
        identifier: IssueIdentifier::new(identifier).expect("issue identifier should be valid"),
        title: format!("Issue {identifier}"),
        description: None,
        priority: Some(1),
        state: IssueState {
            id: None,
            name: state.to_string(),
            category: if state == "In Progress" {
                IssueStateCategory::Active
            } else if matches!(state, "Done" | "Canceled") {
                IssueStateCategory::Terminal
            } else {
                IssueStateCategory::NonActive
            },
        },
        branch_name: None,
        pr_url: None,
        pr_urls: Vec::new(),
        url: Some(format!("https://linear.app/example/{identifier}")),
        labels: Vec::new(),
        project_id: None,
        project_slug: None,
        project_name: None,
        parent_id: None,
        repository_binding: None,
        blocked_by: Vec::new(),
        sub_issues: vec![IssueRef {
            id: IssueId::new(format!("{id}-child")).expect("child id should be valid"),
            identifier: IssueIdentifier::new(format!("{identifier}-child"))
                .expect("child identifier should be valid"),
            state: "Done".to_string(),
        }],
        created_at: Some(ts(0)),
        updated_at: Some(ts(0)),
    }
}

fn repository_routing() -> RepositoryRouting {
    let identity = |alias: &str| RepositoryIdentity {
        id: CanonicalRepositoryId::new(format!("github:{alias}"))
            .expect("repository id should be valid"),
        safe_remote_fingerprint: SafeRemoteFingerprint::from_remote(
            "github",
            Some(alias),
            "https://github.com/example/repository",
        )
        .expect("fingerprint should be valid"),
    };
    let one = identity("one");
    let two = identity("two");
    let one_id = one.id.clone();
    let two_id = two.id.clone();

    RepositoryRouting {
        mode: RepositoryRoutingMode::ProjectSet,
        inventory: BTreeMap::from([
            (
                "one".to_string(),
                RepositoryInventoryEntry {
                    alias: "one".to_string(),
                    identity: one,
                },
            ),
            (
                "two".to_string(),
                RepositoryInventoryEntry {
                    alias: "two".to_string(),
                    identity: two,
                },
            ),
        ]),
        project_repositories: BTreeMap::from([(
            "project-id".to_string(),
            [one_id, two_id].into_iter().collect(),
        )]),
        active_projects: ["project-id".to_string()].into_iter().collect(),
        legacy_repository: None,
        config_generation: "config-test".to_string(),
        inventory_generation: "inventory-test".to_string(),
    }
}

#[test]
fn selected_route_uses_configured_codex_harness_and_model() {
    let issue = normalized_issue("lin-429", "COE-429", "In Progress");
    let mut config = scheduler_config();
    config.routing.harness = "codex_app_server".into();
    config.routing.model = Some("gpt-5-codex".into());
    config.routing.model_profile = Some("codex-chatgpt-local-keychain".into());
    config.routing.dry_run = true;

    let route = decide_issue_route(&issue, &config).expect("route should resolve");

    assert_eq!(route.harness_kind, "codex_app_server");
    assert_eq!(route.model.as_deref(), Some("gpt-5-codex"));
    assert_eq!(
        route.model_profile.as_deref(),
        Some("codex-chatgpt-local-keychain")
    );
    assert!(route.dry_run);
    assert!(route.reason.contains("workflow routing.harness"));
}

#[test]
fn selected_acp_route_persists_profile_and_model_identity() {
    let issue = normalized_issue("lin-acp", "COE-611", "In Progress");
    let mut config = scheduler_config();
    config.routing.harness = "acp".into();
    config.routing.harness_profile = Some("second".into());
    config.routing.model = Some("agent-model".into());
    let route = decide_issue_route(&issue, &config).expect("ACP route");
    assert_eq!(route.harness_kind, "acp");
    assert_eq!(route.harness_profile.as_deref(), Some("second"));
    assert_eq!(route.model.as_deref(), Some("agent-model"));
    let persisted = serde_json::to_value(&route).expect("route JSON");
    assert_eq!(
        serde_json::from_value::<crate::opensymphony_orchestrator::HarnessRouteDecision>(persisted)
            .expect("persisted route"),
        route
    );
}

#[test]
fn selected_route_rejects_unavailable_harness() {
    let issue = normalized_issue("lin-430", "COE-430", "In Progress");
    let mut config = scheduler_config();
    config.routing.harness = "rust_native".into();

    let error = decide_issue_route(&issue, &config).expect_err("unavailable harness should fail");

    assert!(matches!(
        error,
        crate::opensymphony_orchestrator::SchedulerError::InvalidConfiguration { .. }
    ));
}

#[test]
fn selected_route_records_environment_selection() {
    let issue = normalized_issue("lin-431", "COE-431", "In Progress");
    let mut config = scheduler_config();
    config.routing.harness = "codex_app_server".into();
    config.routing.harness_from_env = true;

    let route = decide_issue_route(&issue, &config).expect("selected route should resolve");

    assert_eq!(route.harness_kind, "codex_app_server");
    assert!(route.user_override);
    assert!(route.reason.contains("OPENSYMPHONY_HARNESS"));
}

fn tracker_state_snapshot(
    id: &str,
    identifier: &str,
    state: &str,
    tracker_type: &str,
    updated_at: u64,
) -> TrackerIssueStateSnapshot {
    TrackerIssueStateSnapshot {
        id: id.to_string(),
        identifier: identifier.to_string(),
        state: TrackerIssueState {
            id: state.to_ascii_lowercase().replace(' ', "-"),
            name: state.to_string(),
            tracker_type: tracker_type.to_string(),
            kind: TrackerIssueStateKind::from_tracker_type(tracker_type),
        },
        project_id: None,
        project_slug: None,
        project_identity_known: false,
        labels: Vec::new(),
        is_parent: false,
        updated_at: dt(updated_at),
    }
}

fn workspace_record(identifier: &str, path: &str) -> WorkspaceRecord {
    WorkspaceRecord {
        path: PathBuf::from(path),
        workspace_key: WorkspaceKey::new(identifier).expect("workspace key should be valid"),
        created_now: false,
        created_at: Some(ts(0)),
        updated_at: Some(ts(0)),
        last_seen_tracker_refresh_at: Some(ts(0)),
    }
}

fn conversation(worker_id: &WorkerId) -> ConversationMetadata {
    ConversationMetadata {
        harness_capability: None,
        execution_profile: None,
        conversation_id: ConversationId::new(format!("conv-{}", worker_id.as_str()))
            .expect("conversation id should be valid"),
        server_base_url: Some("http://127.0.0.1:8000".to_string()),
        transport_target: Some("loopback".to_string()),
        http_auth_mode: Some("none".to_string()),
        websocket_auth_mode: Some("none".to_string()),
        websocket_query_param_name: None,
        fresh_conversation: true,
        runtime_contract_version: Some("openhands-sdk-agent-server-v1".to_string()),
        stream_state: RuntimeStreamState::Ready,
        last_event_id: None,
        last_event_kind: None,
        last_event_at: None,
        last_event_summary: None,
        recent_activity: Vec::new(),
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        total_tokens: 0,
        runtime_seconds: 0,
        next_activity_sequence: 0,
    }
}

fn parent_verification_evidence(
    run_id: &str,
    hierarchy_generation: u64,
    repository_id: CanonicalRepositoryId,
    target_commit: &str,
) -> ParentVerificationEvidence {
    ParentVerificationEvidence {
        schema_version: 1,
        run_id: run_id.to_owned(),
        attempt: 1,
        hierarchy_generation,
        repository_commits: BTreeMap::from([(repository_id, target_commit.to_owned())]),
        command: "cargo test --test integration".to_owned(),
        command_hash: crate::opensymphony_orchestrator::parent_command_identity(
            "cargo test --test integration",
        ),
        root: "parent_root".to_owned(),
        repair_repository_id: None,
    }
}

#[derive(Debug, Clone)]
struct FakeError {
    message: String,
    category: Option<TrackerErrorCategory>,
    retry_after: Option<Duration>,
}

impl FakeError {
    fn new(message: &str) -> Self {
        Self {
            message: message.to_owned(),
            category: None,
            retry_after: None,
        }
    }

    fn rate_limited(retry_after: Duration) -> Self {
        Self {
            message: "rate limited".to_string(),
            category: Some(TrackerErrorCategory::RateLimited),
            retry_after: Some(retry_after),
        }
    }

    fn not_found() -> Self {
        Self {
            message: "issue not found".to_string(),
            category: Some(TrackerErrorCategory::NotFound),
            retry_after: None,
        }
    }
}

impl std::fmt::Display for FakeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for FakeError {}

#[derive(Default)]
struct FakeTracker {
    /// Observations miss events, as when GitHub cannot be read.
    partial_observations: bool,
    active: Vec<TrackerIssue>,
    terminal: Vec<TrackerIssue>,
    states: HashMap<String, TrackerIssueStateSnapshot>,
    detail_issues: Option<Vec<TrackerIssue>>,
    candidate_errors: VecDeque<FakeError>,
    summary_errors: VecDeque<FakeError>,
    terminal_errors: VecDeque<FakeError>,
    detail_errors: VecDeque<FakeError>,
    state_errors: VecDeque<FakeError>,
    active_requests: usize,
    summary_requests: usize,
    terminal_requests: usize,
    detail_requests: Vec<Vec<String>>,
    state_requests: Vec<Vec<String>>,
    parent_evidence: Option<ParentEligibilityEvidence>,
    parent_evidence_errors: VecDeque<FakeError>,
    parent_evidence_requests: usize,
    repair_snapshots: VecDeque<crate::opensymphony_orchestrator::ParentRepairProviderSnapshot>,
    repair_snapshot_errors: VecDeque<FakeError>,
    repair_snapshot_requests: usize,
    repair_pull_request: Option<(String, String)>,
    repair_pull_request_creates: usize,
    repair_review_requests: usize,
    repair_review_budget_exhausted: bool,
    repair_merge_requests: usize,
    external_events: Vec<ExternalEvent>,
    pull_events: HashMap<String, Vec<ExternalEvent>>,
    observe_errors: VecDeque<FakeError>,
    observe_hangs: bool,
    watch: Watch,
    observations: usize,
}

impl TrackerBackend for FakeTracker {
    type Error = FakeError;

    async fn observe_issue(
        &mut self,
        issue: &NormalizedIssue,
    ) -> Result<IssueObservation, Self::Error> {
        self.observations += 1;
        if self.observe_hangs {
            std::future::pending::<()>().await;
        }
        match self.observe_errors.pop_front() {
            Some(error) => Err(error),
            None => Ok(IssueObservation {
                events: self
                    .pull_events
                    .get(issue.id.as_str())
                    .unwrap_or(&self.external_events)
                    .clone(),
                checks: self.watch.clone(),
                reviews: self.watch.clone(),
                partial: self.partial_observations,
                ..Default::default()
            }),
        }
    }

    async fn candidate_issues(&mut self) -> Result<Vec<TrackerIssue>, Self::Error> {
        self.active_requests += 1;
        if let Some(error) = self.candidate_errors.pop_front() {
            return Err(error);
        }
        Ok(self.active.clone())
    }

    async fn candidate_issue_summaries(&mut self) -> Result<Vec<TrackerIssueSummary>, Self::Error> {
        self.summary_requests += 1;
        if let Some(error) = self.summary_errors.pop_front() {
            return Err(error);
        }
        Ok(self
            .active
            .clone()
            .into_iter()
            .map(tracker_issue_summary)
            .collect())
    }

    async fn terminal_issues(&mut self) -> Result<Vec<TrackerIssue>, Self::Error> {
        self.terminal_requests += 1;
        if let Some(error) = self.terminal_errors.pop_front() {
            return Err(error);
        }
        Ok(self.terminal.clone())
    }

    async fn issues_by_identifiers(
        &mut self,
        identifiers: &[String],
    ) -> Result<Vec<TrackerIssue>, Self::Error> {
        self.detail_requests.push(identifiers.to_vec());
        if let Some(error) = self.detail_errors.pop_front() {
            return Err(error);
        }
        let requested = identifiers
            .iter()
            .map(|identifier| identifier.to_ascii_uppercase())
            .collect::<std::collections::HashSet<_>>();
        let source = self.detail_issues.as_ref().unwrap_or(&self.active);
        Ok(source
            .iter()
            .filter(|issue| requested.contains(&issue.identifier.to_ascii_uppercase()))
            .cloned()
            .collect())
    }

    async fn issue_states_by_ids(
        &mut self,
        issue_ids: &[String],
    ) -> Result<Vec<TrackerIssueStateSnapshot>, Self::Error> {
        self.state_requests.push(issue_ids.to_vec());
        if let Some(error) = self.state_errors.pop_front() {
            return Err(error);
        }
        Ok(issue_ids
            .iter()
            .filter_map(|id| self.states.get(id).cloned())
            .collect())
    }

    async fn parent_eligibility(
        &mut self,
        _parent: &TrackerIssue,
        _hierarchy: &HierarchySnapshot,
    ) -> Result<ParentEligibilityEvidence, Self::Error> {
        self.parent_evidence_requests += 1;
        if let Some(error) = self.parent_evidence_errors.pop_front() {
            return Err(error);
        }
        Ok(self
            .parent_evidence
            .clone()
            .unwrap_or_else(|| ParentEligibilityEvidence {
                hierarchy_generation: 0,
                children: Vec::new(),
            }))
    }

    async fn parent_repair_snapshot(
        &mut self,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<crate::opensymphony_orchestrator::ParentRepairProviderSnapshot>, Self::Error>
    {
        self.repair_snapshot_requests += 1;
        if let Some(error) = self.repair_snapshot_errors.pop_front() {
            return Err(error);
        }
        Ok(self.repair_snapshots.pop_front())
    }

    async fn ensure_parent_repair_pull_request(
        &mut self,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<(String, String)>, Self::Error> {
        self.repair_pull_request_creates += 1;
        Ok(self.repair_pull_request.clone())
    }

    async fn request_parent_repair_review(
        &mut self,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<crate::opensymphony_orchestrator::ParentRepairProviderSnapshot>, Self::Error>
    {
        self.repair_review_requests += 1;
        Ok(self.repair_snapshots.pop_front())
    }

    fn parent_repair_review_budget_exhausted(
        &self,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> bool {
        self.repair_review_budget_exhausted
    }

    async fn merge_parent_repair(
        &mut self,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<crate::opensymphony_orchestrator::ParentRepairProviderSnapshot>, Self::Error>
    {
        self.repair_merge_requests += 1;
        Ok(self.repair_snapshots.pop_front())
    }

    fn error_category(error: &Self::Error) -> Option<TrackerErrorCategory> {
        error.category
    }

    fn retry_after(error: &Self::Error) -> Option<Duration> {
        error.retry_after
    }
}

#[derive(Default)]
struct FakeWorkspace {
    recoveries: Vec<RecoveryRecord>,
    retry_exhaustion: Vec<RetryExhaustionRecord>,
    retry_pending_recoveries: Vec<RetryPendingRecord>,
    cleared_retry_exhaustion: Vec<String>,
    ensured: Vec<String>,
    cleaned: Vec<(String, bool)>,
    failed_cleaned: Vec<String>,
    removed: Vec<String>,
    cleanup_results: VecDeque<Result<(), FakeError>>,
    records: HashMap<String, WorkspaceRecord>,
    persisted_retry_counts: Vec<u32>,
    persisted_retry_exhaustions: Vec<u32>,
    persist_retry_exhaustion_results: VecDeque<Result<(), FakeError>>,
    persisted_retry_pending: usize,
    persisted_retry_pending_without_workspace: usize,
    cleared_retry_pending: Vec<String>,
    revoked_issue_resources: Vec<String>,
    clear_retry_pending_results: VecDeque<Result<(), FakeError>>,
    ensure_results: VecDeque<Result<(), FakeError>>,
    persist_retry_pending_results: VecDeque<Result<(), FakeError>>,
    persisted_interrupt_reasons: Vec<HarnessInterruptReason>,
    persist_interrupt_results: VecDeque<Result<(), FakeError>>,
    retain_failed: bool,
    durable_state: Option<serde_json::Value>,
    persisted_durable_states: Vec<serde_json::Value>,
    persist_durable_state_results: VecDeque<Result<(), FakeError>>,
    recovered_run_started_at: BTreeMap<IssueId, TimestampMs>,
    parent_targets: Vec<crate::opensymphony_orchestrator::ParentRepositoryTarget>,
    repair_branch_reconciliations: usize,
    repair_branch_head: Option<String>,
    repair_instruction_hash: Option<String>,
    repair_branch_creates: usize,
    repair_push_reconciliations: usize,
    repair_remote_head: Option<String>,
    repair_has_uncommitted_changes: bool,
    repair_pushes: usize,
    repair_publish_results: VecDeque<Result<Option<String>, FakeError>>,
    repair_push_commit: Option<String>,
    repair_refreshes: usize,
    repair_refresh_commit: Option<String>,
    repair_refresh_instruction_hash: Option<String>,
    repair_refresh_instruction_path: Option<PathBuf>,
    cleanup_target_requests: Vec<LeaseResource>,
    generation_cleanups: Vec<crate::opensymphony_workspace::CleanupTarget>,
    generation_cleanup_steps: Vec<String>,
    lease_resources: HashMap<String, LeaseResource>,
    content: Option<String>,
    /// The issue whose workspace takes long to read.
    slow_fingerprint: Option<&'static str>,
    dispositions: VecDeque<WorkerDisposition>,
}

impl WorkspaceBackend for FakeWorkspace {
    type Error = FakeError;

    fn poll_progress_fingerprint(
        &mut self,
        workspace: &WorkspaceRecord,
        _token: TimestampMs,
    ) -> Poll<Option<String>> {
        if self
            .slow_fingerprint
            .is_some_and(|identifier| workspace.path.ends_with(identifier))
        {
            Poll::Pending
        } else {
            Poll::Ready(self.content.clone())
        }
    }

    async fn take_worker_disposition(
        &mut self,
        _workspace: &WorkspaceRecord,
    ) -> Option<WorkerDisposition> {
        self.dispositions.pop_front()
    }

    async fn ensure_workspace(
        &mut self,
        issue: &NormalizedIssue,
        _observed_at: TimestampMs,
    ) -> Result<WorkspaceRecord, Self::Error> {
        self.ensured.push(issue.identifier.to_string());
        if let Some(result) = self.ensure_results.pop_front() {
            result?;
        }
        let record = self
            .records
            .entry(issue.id.to_string())
            .or_insert_with(|| {
                workspace_record(
                    issue.identifier.as_str(),
                    &format!("/tmp/workspaces/{}", issue.identifier),
                )
            })
            .clone();
        Ok(record)
    }

    async fn recover_workspaces(&mut self) -> Result<Vec<RecoveryRecord>, Self::Error> {
        Ok(self.recoveries.clone())
    }

    async fn workspace_lease_resource(
        &mut self,
        issue: &NormalizedIssue,
        _workspace: &WorkspaceRecord,
    ) -> Result<Option<LeaseResource>, Self::Error> {
        Ok(self.lease_resources.get(issue.id.as_str()).cloned())
    }

    async fn parent_workspace_targets(
        &mut self,
        _issue: &NormalizedIssue,
        _workspace: &WorkspaceRecord,
    ) -> Result<Vec<crate::opensymphony_orchestrator::ParentRepositoryTarget>, Self::Error> {
        Ok(self.parent_targets.clone())
    }

    async fn reconcile_parent_repair_branch(
        &mut self,
        _parent: &NormalizedIssue,
        _workspace: &WorkspaceRecord,
        _target: &crate::opensymphony_orchestrator::ParentRepositoryTarget,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<(Option<String>, String)>, Self::Error> {
        self.repair_branch_reconciliations += 1;
        Ok(self
            .repair_instruction_hash
            .clone()
            .map(|hash| (self.repair_branch_head.clone(), hash)))
    }

    async fn prepare_parent_repair(
        &mut self,
        _parent: &NormalizedIssue,
        _workspace: &WorkspaceRecord,
        _target: &crate::opensymphony_orchestrator::ParentRepositoryTarget,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<String>, Self::Error> {
        self.repair_branch_creates += 1;
        self.repair_branch_head = Some(_repair.target_commit.clone());
        Ok(self.repair_instruction_hash.clone())
    }

    async fn reconcile_parent_repair_push(
        &mut self,
        _parent: &NormalizedIssue,
        _workspace: &WorkspaceRecord,
        _target: &crate::opensymphony_orchestrator::ParentRepositoryTarget,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<(String, Option<String>, bool)>, Self::Error> {
        self.repair_push_reconciliations += 1;
        let local = if self.repair_has_uncommitted_changes {
            self.repair_branch_head.clone()
        } else {
            self.repair_push_commit
                .clone()
                .or_else(|| self.repair_branch_head.clone())
        };
        Ok(local.map(|local| {
            (
                local,
                self.repair_remote_head.clone(),
                self.repair_has_uncommitted_changes,
            )
        }))
    }

    async fn publish_parent_repair(
        &mut self,
        _parent: &NormalizedIssue,
        _workspace: &WorkspaceRecord,
        _target: &crate::opensymphony_orchestrator::ParentRepositoryTarget,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<String>, Self::Error> {
        self.repair_pushes += 1;
        if let Some(result) = self.repair_publish_results.pop_front() {
            return result;
        }
        self.repair_remote_head = self.repair_push_commit.clone();
        self.repair_branch_head = self.repair_push_commit.clone();
        self.repair_has_uncommitted_changes = false;
        Ok(self.repair_push_commit.clone())
    }

    async fn refresh_parent_repair(
        &mut self,
        _parent: &NormalizedIssue,
        _workspace: &WorkspaceRecord,
        _target: &crate::opensymphony_orchestrator::ParentRepositoryTarget,
        _repair: &crate::opensymphony_orchestrator::ParentRepairAttempt,
    ) -> Result<Option<(String, PathBuf, String)>, Self::Error> {
        self.repair_refreshes += 1;
        Ok(self.repair_refresh_commit.clone().and_then(|commit| {
            self.repair_refresh_instruction_hash.clone().map(|hash| {
                (
                    commit,
                    self.repair_refresh_instruction_path
                        .clone()
                        .unwrap_or_else(|| PathBuf::from("AGENTS.md")),
                    hash,
                )
            })
        }))
    }

    async fn recovered_run_started_at(
        &mut self,
    ) -> Result<BTreeMap<IssueId, TimestampMs>, Self::Error> {
        Ok(self.recovered_run_started_at.clone())
    }

    async fn load_orchestrator_state(&mut self) -> Result<Option<serde_json::Value>, Self::Error> {
        Ok(self.durable_state.clone())
    }

    async fn persist_orchestrator_state(
        &mut self,
        state: &serde_json::Value,
    ) -> Result<(), Self::Error> {
        if let Some(result) = self.persist_durable_state_results.pop_front() {
            result?;
        }
        self.durable_state = Some(state.clone());
        self.persisted_durable_states.push(state.clone());
        Ok(())
    }

    async fn recover_retry_exhaustion(
        &mut self,
    ) -> Result<Vec<RetryExhaustionRecord>, Self::Error> {
        Ok(self.retry_exhaustion.clone())
    }

    async fn recover_retry_pending(&mut self) -> Result<Vec<RetryPendingRecord>, Self::Error> {
        Ok(self.retry_pending_recoveries.clone())
    }

    async fn cleanup_workspace(
        &mut self,
        workspace: &WorkspaceRecord,
        terminal: bool,
    ) -> Result<(), Self::Error> {
        self.cleaned
            .push((workspace.workspace_key.to_string(), terminal));
        self.cleanup_results.pop_front().unwrap_or(Ok(()))
    }

    async fn cleanup_target_for_resource(
        &mut self,
        resource: &LeaseResource,
        outcome: crate::opensymphony_workspace::CleanupTerminalOutcome,
    ) -> Result<Option<crate::opensymphony_workspace::CleanupTarget>, Self::Error> {
        self.cleanup_target_requests.push(resource.clone());
        Ok(Some(crate::opensymphony_workspace::CleanupTarget {
            issue_id: resource.issue_id.to_string(),
            identifier: resource.issue_id.to_string(),
            workspace: workspace_record(
                resource.issue_id.as_str(),
                &format!("/tmp/workspaces/{}", resource.issue_id),
            ),
            generation: resource.checkout_generation.clone(),
            outcome,
        }))
    }

    async fn cleanup_generation(
        &mut self,
        target: &crate::opensymphony_workspace::CleanupTarget,
    ) -> Result<(), Self::Error> {
        self.generation_cleanup_steps
            .push(format!("cleanup:{}", target.issue_id));
        self.generation_cleanups.push(target.clone());
        self.cleanup_workspace(&target.workspace, true).await
    }

    async fn prepare_cleanup_generation(
        &mut self,
        target: &crate::opensymphony_workspace::CleanupTarget,
    ) -> Result<(), Self::Error> {
        self.generation_cleanup_steps
            .push(format!("prepare:{}", target.issue_id));
        self.cleanup_results.pop_front().unwrap_or(Ok(()))
    }

    async fn cleanup_failed_workspace(
        &mut self,
        workspace: &WorkspaceRecord,
    ) -> Result<(), Self::Error> {
        self.failed_cleaned
            .push(workspace.workspace_key.to_string());
        self.cleanup_workspace(workspace, true).await
    }

    async fn remove_workspace(&mut self, workspace: &WorkspaceRecord) -> Result<(), Self::Error> {
        self.removed.push(workspace.workspace_key.to_string());
        self.cleanup_workspace(workspace, true).await
    }

    async fn persist_retry_count(
        &mut self,
        _workspace: &WorkspaceRecord,
        normal_retry_count: u32,
    ) -> Result<(), Self::Error> {
        self.persisted_retry_counts.push(normal_retry_count);
        Ok(())
    }

    async fn persist_retry_exhaustion(
        &mut self,
        _issue: &NormalizedIssue,
        normal_retry_count: u32,
    ) -> Result<(), Self::Error> {
        if let Some(result) = self.persist_retry_exhaustion_results.pop_front() {
            result?;
        }
        self.persisted_retry_exhaustions.push(normal_retry_count);
        Ok(())
    }

    async fn persist_retry_pending(
        &mut self,
        _workspace: &WorkspaceRecord,
        _retry: &RetryEntry,
    ) -> Result<(), Self::Error> {
        if let Some(result) = self.persist_retry_pending_results.pop_front() {
            result?;
        }
        self.persisted_retry_pending += 1;
        Ok(())
    }

    async fn persist_retry_pending_without_workspace(
        &mut self,
        _issue: &NormalizedIssue,
        _retry: &RetryEntry,
    ) -> Result<(), Self::Error> {
        self.persisted_retry_pending_without_workspace += 1;
        Ok(())
    }

    async fn clear_retry_pending(&mut self, issue_id: &IssueId) -> Result<(), Self::Error> {
        self.cleared_retry_pending.push(issue_id.to_string());
        self.clear_retry_pending_results
            .pop_front()
            .unwrap_or(Ok(()))
    }

    fn revoke_issue_resources(&mut self, issue_identifier: &str) {
        self.revoked_issue_resources
            .push(issue_identifier.to_owned());
    }

    async fn persist_interrupt_reason(
        &mut self,
        _workspace: &WorkspaceRecord,
        reason: HarnessInterruptReason,
    ) -> Result<(), Self::Error> {
        if let Some(result) = self.persist_interrupt_results.pop_front() {
            result?;
        }
        self.persisted_interrupt_reasons.push(reason);
        Ok(())
    }

    async fn clear_retry_exhaustion(&mut self, identifier: &str) -> Result<(), Self::Error> {
        self.cleared_retry_exhaustion.push(identifier.to_string());
        Ok(())
    }

    fn retain_failed_workspaces(&self) -> bool {
        self.retain_failed
    }
}

#[derive(Default)]
struct FakeWorker {
    launches: Vec<WorkerStartRequest>,
    updates: VecDeque<WorkerUpdate>,
    aborted: Vec<(String, WorkerAbortReason)>,
    abort_results: VecDeque<Result<(), FakeError>>,
    interrupts: Vec<HarnessInterruptCommand>,
    interrupt_results: VecDeque<Result<WorkerInterruptAcknowledgement, FakeError>>,
    launch_results: VecDeque<Result<WorkerLaunch, FakeError>>,
    operator_responses: Vec<(WorkerId, String)>,
    operator_response_results: VecDeque<Result<bool, FakeError>>,
    delayed_operator_receipt: Option<tokio::sync::oneshot::Receiver<Result<bool, String>>>,
}

impl WorkerBackend for FakeWorker {
    type Error = FakeError;

    fn detached_local_run(&self, record: &RecoveryRecord) -> bool {
        record.harness_kind.as_deref() == Some("codex_app_server")
    }

    fn launch_may_have_run(error: &Self::Error) -> bool {
        error.to_string().contains("may have run")
    }

    async fn start_worker(
        &mut self,
        request: WorkerStartRequest,
    ) -> Result<WorkerLaunch, Self::Error> {
        self.launches.push(request.clone());
        match self.launch_results.pop_front() {
            Some(result) => result,
            None => {
                let mut launched = conversation(&request.run.worker_id);
                if let Some(expected) = request.expected_parent_conversation_id.as_deref() {
                    launched.conversation_id = ConversationId::new(expected.to_owned())
                        .expect("expected parent conversation id is valid");
                    launched.fresh_conversation = false;
                }
                Ok(WorkerLaunch {
                    conversation: launched,
                    started_at: None,
                })
            }
        }
    }

    async fn poll_updates(&mut self) -> Result<Vec<WorkerUpdate>, Self::Error> {
        Ok(self.updates.drain(..).collect())
    }

    async fn respond_operator_request(
        &mut self,
        worker_id: &WorkerId,
        request_id: &str,
        _answer: OperatorAnswer,
    ) -> Result<bool, Self::Error> {
        self.operator_responses
            .push((worker_id.clone(), request_id.to_owned()));
        self.operator_response_results
            .pop_front()
            .unwrap_or(Ok(true))
    }

    async fn begin_operator_response(
        &mut self,
        worker_id: &WorkerId,
        request_id: &str,
        answer: OperatorAnswer,
    ) -> Result<OperatorResponseDelivery, Self::Error> {
        let delivered = self
            .respond_operator_request(worker_id, request_id, answer)
            .await?;
        if let Some(receipt) = self.delayed_operator_receipt.take() {
            Ok(OperatorResponseDelivery::new(async move {
                receipt.await.unwrap_or(Ok(false))
            }))
        } else {
            Ok(OperatorResponseDelivery::new(async move { Ok(delivered) }))
        }
    }

    async fn abort_worker(
        &mut self,
        worker_id: &WorkerId,
        reason: WorkerAbortReason,
    ) -> Result<(), Self::Error> {
        self.aborted.push((worker_id.to_string(), reason));
        self.abort_results.pop_front().unwrap_or(Ok(()))
    }

    async fn interrupt_worker(
        &mut self,
        command: HarnessInterruptCommand,
    ) -> Result<WorkerInterruptAcknowledgement, Self::Error> {
        self.interrupts.push(command);
        self.interrupt_results
            .pop_front()
            .unwrap_or(Ok(WorkerInterruptAcknowledgement {
                accepted: true,
                detail: None,
                timed_out: false,
            }))
    }
}

#[tokio::test]
async fn delayed_operator_answer_and_closure_restart_stall_clock() {
    for answer_by_operator in [true, false] {
        let now = Utc::now();
        let start = ts((now.timestamp_millis() - 1_000) as u64);
        let issue_id = IssueId::new("operator-stall").expect("issue id");
        let tracker = FakeTracker {
            active: vec![tracker_issue(
                issue_id.as_str(),
                "COE-612",
                "In Progress",
                0,
            )],
            ..Default::default()
        };
        let mut config = scheduler_config();
        config.routing.harness = "acp".into();
        config.stall_timeout_ms = Some(500);
        let mut scheduler = Scheduler::new(
            tracker,
            FakeWorkspace::default(),
            FakeWorker::default(),
            config,
        );
        scheduler.tick(start).await.expect("dispatch ACP worker");
        let worker_id = scheduler.worker().launches[0].run.worker_id.clone();
        let interaction = OperatorInteraction {
            request_id: format!("request-{answer_by_operator}"),
            run_id: format!("run-{worker_id}"),
            issue_id: issue_id.to_string(),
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
        };
        scheduler
            .worker_mut()
            .updates
            .push_back(WorkerUpdate::OperatorRequest {
                worker_id: worker_id.clone(),
                interaction: interaction.clone(),
            });
        let opened = scheduler
            .drain_worker_updates(ts(now.timestamp_millis() as u64))
            .await
            .expect("accept operator request");
        assert_eq!(opened.operator_interactions.len(), 1);
        let old_deadline = opened.issues[0]
            .runtime
            .stalled_at
            .expect("running stall deadline");
        tokio::time::sleep(Duration::from_millis(550)).await;
        assert!(old_deadline < ts(Utc::now().timestamp_millis() as u64));

        if answer_by_operator {
            scheduler
                .worker_mut()
                .operator_response_results
                .push_back(Err(FakeError {
                    message: "queued ACP answer expired before consumption".into(),
                    category: None,
                    retry_after: None,
                }));
            assert!(
                scheduler
                    .respond_operator_request(&interaction, OperatorAnswer::Cancel)
                    .await
                    .is_err()
            );
            assert_eq!(
                scheduler
                    .snapshot(ts(Utc::now().timestamp_millis() as u64))
                    .operator_interactions
                    .len(),
                1,
                "retryable worker timeout retains the live callback"
            );
            scheduler
                .respond_operator_request(&interaction, OperatorAnswer::Cancel)
                .await
                .expect("deliver operator answer");
            assert_eq!(scheduler.worker().operator_responses.len(), 2);
        } else {
            scheduler
                .worker_mut()
                .updates
                .push_back(WorkerUpdate::OperatorClosed {
                    worker_id,
                    request_id: interaction.request_id,
                });
            scheduler
                .drain_worker_updates(ts(Utc::now().timestamp_millis() as u64))
                .await
                .expect("close operator request");
        }
        let resumed = scheduler.snapshot(ts(Utc::now().timestamp_millis() as u64));
        assert!(resumed.operator_interactions.is_empty());
        assert!(
            resumed.issues[0]
                .runtime
                .stalled_at
                .expect("resumed stall deadline")
                > ts(Utc::now().timestamp_millis() as u64)
        );
        scheduler
            .tick(ts(Utc::now().timestamp_millis() as u64))
            .await
            .expect("resumed scheduler tick");
        assert_eq!(
            scheduler
                .execution(&issue_id)
                .expect("active execution")
                .status(),
            SchedulerStatus::Running
        );
        assert!(scheduler.worker().aborted.is_empty());
    }
}

#[tokio::test]
async fn pending_operator_flush_does_not_block_scheduler_or_duplicate_response() {
    let now = Utc::now();
    let issue_id = IssueId::new("operator-async").expect("issue id");
    let tracker = FakeTracker {
        active: vec![tracker_issue(
            issue_id.as_str(),
            "COE-612",
            "In Progress",
            0,
        )],
        ..Default::default()
    };
    let mut config = scheduler_config();
    config.routing.harness = "acp".into();
    let mut scheduler = Scheduler::new(
        tracker,
        FakeWorkspace::default(),
        FakeWorker::default(),
        config,
    );
    let observed_at = ts(now.timestamp_millis() as u64);
    scheduler
        .tick(observed_at)
        .await
        .expect("dispatch ACP worker");
    let worker_id = scheduler.worker().launches[0].run.worker_id.clone();
    let interaction = OperatorInteraction {
        request_id: "delayed-flush".into(),
        run_id: format!("run-{worker_id}"),
        issue_id: issue_id.to_string(),
        issue_identifier: "COE-612".into(),
        session_id: "session".into(),
        generation: 1,
        rpc_id: "opaque-token".into(),
        kind: OperatorInteractionKind::Permission,
        title: "Permission".into(),
        options: Vec::new(),
        questions: Vec::new(),
        plan: None,
        requested_at: now,
        expires_at: now + chrono::Duration::minutes(1),
    };
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::OperatorRequest {
            worker_id: worker_id.clone(),
            interaction: interaction.clone(),
        });
    scheduler
        .drain_worker_updates(observed_at)
        .await
        .expect("open request");
    let (acknowledge, receipt) = tokio::sync::oneshot::channel();
    scheduler.worker_mut().delayed_operator_receipt = Some(receipt);
    let delivery = scheduler
        .begin_operator_response(&interaction, OperatorAnswer::Cancel)
        .await
        .expect("enqueue response without awaiting flush");
    assert!(
        scheduler
            .begin_operator_response(&interaction, OperatorAnswer::Cancel)
            .await
            .is_err(),
        "in-flight answer excludes duplicates"
    );
    tokio::time::timeout(Duration::from_millis(250), scheduler.tick(observed_at))
        .await
        .expect("tracker tick remains responsive during ACP flush")
        .expect("tracker tick");
    assert_eq!(
        scheduler.snapshot(observed_at).operator_interactions.len(),
        1
    );
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::OperatorClosed {
            worker_id,
            request_id: interaction.request_id.clone(),
        });
    scheduler
        .drain_worker_updates(observed_at)
        .await
        .expect("worker closure");
    acknowledge.send(Ok(true)).expect("flush acknowledgement");
    scheduler
        .complete_operator_response(&interaction, delivery.wait().await)
        .expect("delivered response remains accepted after worker closure");
    assert!(
        scheduler
            .snapshot(observed_at)
            .operator_interactions
            .is_empty()
    );
}

#[tokio::test]
async fn parent_provider_cooldown_stops_later_lookups_in_the_same_dispatch_pass() {
    let mut parent_a = tracker_issue("parent-a", "COE-A", "In Progress", 1);
    parent_a.sub_issues = vec![TrackerIssueRef {
        id: "child".to_owned(),
        identifier: "COE-CHILD".to_owned(),
        title: None,
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let mut parent_b = parent_a.clone();
    parent_b.id = "parent-b".to_owned();
    parent_b.identifier = "COE-B".to_owned();
    let tracker = FakeTracker {
        active: vec![
            tracker_issue("leaf", "COE-LEAF", "In Progress", 0),
            parent_a,
            parent_b,
        ],
        parent_evidence_errors: VecDeque::from([FakeError {
            message: "provider rate limit".to_owned(),
            category: Some(TrackerErrorCategory::RateLimited),
            retry_after: Some(Duration::from_secs(60)),
        }]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        tracker,
        FakeWorkspace::default(),
        FakeWorker::default(),
        scheduler_config(),
    );
    scheduler
        .tick(ts(100))
        .await
        .expect("rate limit should defer parent dispatch");
    assert_eq!(scheduler.tracker().parent_evidence_requests, 1);
    assert_eq!(
        scheduler.worker().launches.len(),
        1,
        "prepared leaf launch must survive"
    );
    scheduler
        .tick(ts(200))
        .await
        .expect("cooldown tick should still run");
    assert_eq!(scheduler.tracker().parent_evidence_requests, 1);
}

async fn launched_parent_scheduler(
    suffix: &str,
) -> (Scheduler<FakeTracker, FakeWorkspace, FakeWorker>, IssueId) {
    launched_parent_scheduler_with_config(suffix, scheduler_config()).await
}

async fn launched_parent_scheduler_with_config(
    suffix: &str,
    config: SchedulerConfig,
) -> (Scheduler<FakeTracker, FakeWorkspace, FakeWorker>, IssueId) {
    launched_parent_scheduler_with_repositories(suffix, config, 1).await
}

async fn launched_parent_scheduler_with_repositories(
    suffix: &str,
    config: SchedulerConfig,
    repository_count: usize,
) -> (Scheduler<FakeTracker, FakeWorkspace, FakeWorker>, IssueId) {
    let parent_id = IssueId::new(format!("parent-{suffix}")).expect("parent id");
    let parent_identifier = format!("COE-PARENT-{suffix}");
    let mut parent = tracker_issue(parent_id.as_str(), &parent_identifier, "In Progress", 0);
    let children = (0..repository_count)
        .map(|index| {
            let key = if repository_count == 1 {
                suffix.to_owned()
            } else {
                format!("{suffix}-{index}")
            };
            let child_id = IssueId::new(format!("child-{key}")).expect("child id");
            let repository_id = CanonicalRepositoryId::new(format!("github:repository:{key}"))
                .expect("repository id");
            let resource = LeaseResource {
                issue_id: child_id.clone(),
                repository_id: repository_id.clone(),
                checkout_generation: format!("checkout-{key}"),
            };
            (key, child_id, repository_id, resource)
        })
        .collect::<Vec<_>>();
    parent.sub_issues = children
        .iter()
        .map(|(key, child_id, _, _)| TrackerIssueRef {
            id: child_id.to_string(),
            identifier: format!("COE-CHILD-{key}"),
            title: Some("Child".to_owned()),
            url: None,
            state: "Done".to_owned(),
            state_kind: TrackerIssueStateKind::Completed,
        })
        .collect();
    let snapshot = HierarchySnapshot::new(&parent);
    let durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
        hierarchy: BTreeMap::from([(parent_id.clone(), snapshot.clone())]),
        leases: children
            .iter()
            .map(|(_, child_id, _, resource)| LeaseRecord {
                kind: LeaseKind::LeafWorker,
                resource: resource.clone(),
                owner: LeaseOwner::leaf_worker(child_id),
                hierarchy_generation: snapshot.generation,
                acquired_at: 1,
                expires_at: None,
                released_at: None,
            })
            .collect(),
        terminal_orchestrator_issues: children
            .iter()
            .map(|(_, child_id, _, _)| child_id.clone())
            .collect(),
        ..Default::default()
    };
    let evidence = ParentEligibilityEvidence {
        hierarchy_generation: snapshot.generation,
        children: children
            .iter()
            .map(
                |(key, child_id, repository_id, resource)| ChildEligibilityEvidence {
                    child_id: child_id.clone(),
                    hierarchy_generation: snapshot.generation,
                    orchestrator_terminal: true,
                    provider_merge_confirmed: true,
                    merge_required: true,
                    merge_result_commit: Some(format!("commit-{key}")),
                    merge_result_commits: Vec::new(),
                    merge_result_commits_by_repository: vec![RequiredMergeCommit {
                        repository_id: Some(repository_id.clone()),
                        commit: format!("commit-{key}"),
                    }],
                    merge_repository_id: Some(repository_id.clone()),
                    merge_repository_ids: vec![repository_id.clone()],
                    provider_evidence_at: None,
                    provider_evidence_by_issue: Vec::new(),
                    resource: Some(resource.clone()),
                    resources: Vec::new(),
                    unresolved_failure: None,
                },
            )
            .collect(),
    };
    let mut scheduler = Scheduler::new(
        FakeTracker {
            active: vec![parent],
            parent_evidence: Some(evidence),
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&durable_state).expect("durable state")),
            parent_targets: children
                .iter()
                .map(|(key, _, repository_id, resource)| {
                    crate::opensymphony_orchestrator::ParentRepositoryTarget {
                        repository_id: repository_id.clone(),
                        checkout_handle: resource.checkout_generation.clone(),
                        relative_path: PathBuf::from(format!("repositories/{key}")),
                        target_branch: "develop".to_owned(),
                        target_commit: format!("commit-{key}"),
                        instruction_path: PathBuf::from("AGENTS.md"),
                        instruction_hash: format!("instruction-{key}"),
                        repair_policy: test_repair_policy(),
                    }
                })
                .collect(),
            ..Default::default()
        },
        FakeWorker::default(),
        config,
    );
    scheduler.tick(ts(100)).await.expect("launch parent");
    assert_eq!(scheduler.worker().launches.len(), 1);
    (scheduler, parent_id)
}

fn repair_provider_snapshot(
    pull_request: bool,
) -> crate::opensymphony_orchestrator::ParentRepairProviderSnapshot {
    crate::opensymphony_orchestrator::ParentRepairProviderSnapshot {
        pull_request_id: pull_request.then(|| "41".to_owned()),
        pull_request_url: pull_request.then(|| "https://github.com/acme/repo/pull/41".to_owned()),
        head_commit: pull_request.then(|| "repair-commit".to_owned()),
        review_head_commit: pull_request.then(|| "repair-commit".to_owned()),
        review_request_cursor: None,
        open: pull_request,
        checks_passed: false,
        checks_failed: false,
        review_approved: false,
        review_rejected: false,
        changes_requested: false,
        review_feedback: Vec::new(),
        mergeable: true,
        merge_conflict: false,
        merged: false,
        merge_result_commit: None,
        target_contains_merge_result: false,
        provider_available: true,
    }
}

fn mark_parent_terminal_for_state_lookup(
    scheduler: &mut Scheduler<FakeTracker, FakeWorkspace, FakeWorker>,
    parent_id: &IssueId,
    suffix: &str,
    updated_at: u64,
) {
    mark_parent_inactive_for_state_lookup(
        scheduler,
        parent_id,
        suffix,
        "Done",
        "completed",
        updated_at,
    );
}

fn mark_parent_inactive_for_state_lookup(
    scheduler: &mut Scheduler<FakeTracker, FakeWorkspace, FakeWorker>,
    parent_id: &IssueId,
    suffix: &str,
    state: &str,
    tracker_type: &str,
    updated_at: u64,
) {
    scheduler.tracker_mut().active.clear();
    scheduler.tracker_mut().terminal.clear();
    scheduler.tracker_mut().states.insert(
        parent_id.to_string(),
        tracker_state_snapshot(
            parent_id.as_str(),
            &format!("COE-PARENT-{suffix}"),
            state,
            tracker_type,
            updated_at,
        ),
    );
}

#[tokio::test]
async fn parent_repair_searches_before_each_side_effect_and_keeps_one_pr() {
    let suffix = "REPAIR-IDEMPOTENT";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-1", ts(110))
        .await
        .expect("begin repair");
    assert_eq!(scheduler.workspace().repair_branch_reconciliations, 1);
    assert_eq!(scheduler.workspace().repair_branch_creates, 1);

    assert_eq!(
        scheduler
            .begin_parent_repair(&parent_id, &repository_id, "defect-1", ts(111))
            .await
            .expect("replay begin"),
        repair_id
    );
    assert_eq!(scheduler.workspace().repair_branch_creates, 1);

    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    let url = scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("publish repair");
    assert_eq!(url, "https://github.com/acme/repo/pull/41");
    assert_eq!(scheduler.workspace().repair_pushes, 1);
    assert_eq!(scheduler.tracker().repair_pull_request_creates, 1);

    scheduler.workspace_mut().repair_remote_head = Some("repair-commit".to_owned());
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(true));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(121))
        .await
        .expect("publish recovery");
    assert_eq!(scheduler.workspace().repair_pushes, 1);
    assert_eq!(scheduler.tracker().repair_pull_request_creates, 1);
}

#[tokio::test]
async fn parent_repair_persists_intent_before_branch_creation() {
    let suffix = "REPAIR-PERSIST-BRANCH";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .push_back(Err(FakeError {
            message: "persist repair intent failed".to_owned(),
            category: None,
            retry_after: None,
        }));
    assert!(
        scheduler
            .begin_parent_repair(&parent_id, &repository_id, "defect-persist", ts(110))
            .await
            .is_err()
    );
    assert_eq!(scheduler.workspace().repair_branch_reconciliations, 0);
    assert_eq!(scheduler.workspace().repair_branch_creates, 0);

    scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-persist", ts(111))
        .await
        .expect("retry after persistence recovery");
    assert_eq!(scheduler.workspace().repair_branch_reconciliations, 1);
    assert_eq!(scheduler.workspace().repair_branch_creates, 1);
}

#[tokio::test]
async fn parent_repair_recovers_a_created_branch_before_repeating_creation() {
    let suffix = "REPAIR-BRANCH-CRASH";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .extend([
            Ok(()),
            Ok(()),
            Ok(()),
            Err(FakeError {
                message: "crash after branch creation".to_owned(),
                category: None,
                retry_after: None,
            }),
        ]);
    assert!(
        scheduler
            .begin_parent_repair(&parent_id, &repository_id, "defect-branch", ts(110))
            .await
            .is_err()
    );
    assert_eq!(scheduler.workspace().repair_branch_creates, 1);
    scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-branch", ts(111))
        .await
        .expect("branch lookup recovers external result");
    assert_eq!(scheduler.workspace().repair_branch_creates, 1);
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let create = state.parent_integrations[&parent_id]
        .repair_attempts
        .first()
        .expect("repair")
        .operations
        .iter()
        .find(|operation| {
            operation.kind
                == crate::opensymphony_orchestrator::ParentProviderOperationKind::CreateBranch
        })
        .expect("create branch operation");
    assert_eq!(
        create
            .receipt
            .as_ref()
            .map(|receipt| receipt.status.as_str()),
        Some("reconciled")
    );
}

#[tokio::test]
async fn parent_repair_recovers_a_pushed_commit_before_repeating_push() {
    let suffix = "REPAIR-PUSH-CRASH";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-push", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .extend([
            Ok(()),
            Ok(()),
            Ok(()),
            Err(FakeError {
                message: "crash after push".to_owned(),
                category: None,
                retry_after: None,
            }),
        ]);
    assert!(
        scheduler
            .publish_parent_repair(&parent_id, &repair_id, ts(120))
            .await
            .is_err()
    );
    assert_eq!(scheduler.workspace().repair_pushes, 1);

    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(121))
        .await
        .expect("push reconciliation");
    assert_eq!(scheduler.workspace().repair_pushes, 1);
}

#[tokio::test]
async fn parent_repair_recovers_a_created_pull_request_before_repeating_creation() {
    let suffix = "REPAIR-PR-CRASH";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-pr", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .extend([
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Err(FakeError {
                message: "crash after pull request creation".to_owned(),
                category: None,
                retry_after: None,
            }),
        ]);
    assert!(
        scheduler
            .publish_parent_repair(&parent_id, &repair_id, ts(120))
            .await
            .is_err()
    );
    assert_eq!(scheduler.tracker().repair_pull_request_creates, 1);

    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(true));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(121))
        .await
        .expect("pull request reconciliation");
    assert_eq!(scheduler.tracker().repair_pull_request_creates, 1);
}

#[tokio::test]
async fn parent_repair_review_merge_and_refresh_follow_durable_policy() {
    let suffix = "REPAIR-MERGE";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-merge", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("publish repair");

    let mut approved = repair_provider_snapshot(true);
    approved.checks_passed = true;
    approved.review_approved = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .extend([repair_provider_snapshot(true), approved.clone()]);
    assert_eq!(
        scheduler
            .request_parent_repair_review(&parent_id, &repair_id, ts(130))
            .await
            .expect("review request"),
        crate::opensymphony_orchestrator::ParentRepairStatus::AwaitingMerge
    );
    assert_eq!(scheduler.tracker().repair_review_requests, 1);

    let mut merged = approved.clone();
    merged.open = false;
    merged.merged = true;
    merged.merge_result_commit = Some("target-after-squash".to_owned());
    merged.target_contains_merge_result = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .extend([approved, merged]);
    assert_eq!(
        scheduler
            .merge_parent_repair(&parent_id, &repair_id, ts(140))
            .await
            .expect("merge repair"),
        crate::opensymphony_orchestrator::ParentRepairStatus::Refreshing
    );
    assert_eq!(scheduler.tracker().repair_merge_requests, 1);
    scheduler.workspace_mut().repair_refresh_commit = Some("target-after-squash".to_owned());
    scheduler.workspace_mut().repair_refresh_instruction_hash =
        Some("instruction-after-squash".to_owned());
    assert_eq!(
        scheduler
            .refresh_parent_repair(&parent_id, &repair_id, ts(150))
            .await
            .expect("refresh repair"),
        "target-after-squash"
    );
    assert_eq!(scheduler.workspace().repair_refreshes, 1);
    let durable: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        durable.parent_integrations[&parent_id]
            .repair(&repair_id)
            .expect("repair")
            .status,
        crate::opensymphony_orchestrator::ParentRepairStatus::Completed
    );
}

#[tokio::test]
async fn scheduler_tick_drives_failed_parent_verification_through_repair_and_back_to_verification()
{
    let suffix = "REPAIR-RUN-LOOP";
    let (mut scheduler, parent_id) =
        launched_parent_scheduler_with_repositories(suffix, scheduler_config(), 3).await;
    assert_eq!(scheduler.workspace().parent_targets.len(), 3);
    let initial_targets = scheduler.workspace().parent_targets.clone();
    let launched: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let controller = &launched.parent_integrations[&parent_id];
    assert_eq!(controller.targets.len(), 3);
    for target in &initial_targets {
        assert_eq!(
            controller.targets[&target.repository_id].target_commit, target.target_commit,
            "the scheduler must preserve each child merge commit at parent launch"
        );
    }
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    let instruction_hash = scheduler.workspace().parent_targets[0]
        .instruction_hash
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(instruction_hash);
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id.clone(), 150);

    scheduler
        .tick(ts(150))
        .await
        .expect("failed verification should prepare and queue the repair implementation");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let repair_id = state.parent_integrations[&parent_id].repair_attempts[0]
        .id
        .clone();
    assert_eq!(
        state.parent_integrations[&parent_id]
            .repair(&repair_id)
            .expect("repair")
            .status,
        crate::opensymphony_orchestrator::ParentRepairStatus::Implementing
    );
    assert_eq!(scheduler.workspace().repair_branch_creates, 1);
    assert_eq!(scheduler.workspace().repair_pushes, 0);
    assert_eq!(scheduler.tracker().repair_pull_request_creates, 0);

    scheduler
        .tick(ts(3_600_150))
        .await
        .expect("the due continuation should launch repair implementation");
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.worker().launches[1]
            .parent_repair
            .as_ref()
            .map(|repair| repair.id.as_str()),
        Some(repair_id.as_str())
    );
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.workspace_mut().repair_has_uncommitted_changes = true;
    scheduler
        .workspace_mut()
        .repair_publish_results
        .push_back(Err(FakeError {
            message: "transient repair push failure token=secret".to_owned(),
            category: None,
            retry_after: None,
        }));
    enqueue_successful_parent_completion(&mut scheduler, suffix, 3_600_200);
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("one repair publication failure must not abort the scheduler tick");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let repair = state.parent_integrations[&parent_id]
        .repair(&repair_id)
        .expect("repair");
    assert_eq!(
        repair.status,
        crate::opensymphony_orchestrator::ParentRepairStatus::Implementing
    );
    assert!(
        repair
            .last_advancement_failure
            .as_ref()
            .is_some_and(|failure| failure.detail.contains("token=[redacted]"))
    );
    scheduler
        .tick(ts(3_600_201))
        .await
        .expect("the next scheduler tick should retry repair publication");
    assert_eq!(scheduler.workspace().repair_pushes, 2);
    assert_eq!(scheduler.tracker().repair_pull_request_creates, 1);

    let mut approved = repair_provider_snapshot(true);
    approved.checks_passed = true;
    approved.review_approved = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(approved.clone());
    scheduler
        .tick(ts(3_600_210))
        .await
        .expect("provider approval should make the repair mergeable");

    let mut merged = approved.clone();
    merged.open = false;
    merged.merged = true;
    merged.merge_result_commit = Some("target-after-squash".to_owned());
    merged.target_contains_merge_result = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .extend([approved, merged]);
    scheduler
        .tick(ts(3_600_220))
        .await
        .expect("eligible repair should merge through the scheduler loop");

    scheduler.workspace_mut().repair_refresh_commit = Some("target-after-squash".to_owned());
    scheduler.workspace_mut().repair_refresh_instruction_hash =
        Some("instruction-after-squash".to_owned());
    scheduler.workspace_mut().repair_refresh_instruction_path = Some(PathBuf::from("AGENTS.md"));
    scheduler.workspace_mut().parent_targets[0].target_commit = "target-after-squash".to_owned();
    scheduler.workspace_mut().parent_targets[0].instruction_hash =
        "instruction-after-squash".to_owned();
    scheduler
        .tick(ts(3_600_230))
        .await
        .expect("post-merge refresh should queue final verification");
    scheduler
        .tick(ts(20_000_000))
        .await
        .expect("the due continuation should launch final verification");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        state.parent_integrations[&parent_id]
            .repair(&repair_id)
            .expect("repair")
            .status,
        crate::opensymphony_orchestrator::ParentRepairStatus::Completed
    );
    assert_eq!(scheduler.workspace().repair_refreshes, 1);
    assert_eq!(
        scheduler.worker().launches.len(),
        3,
        "the scheduler must return to the real parent verification worker path"
    );
    assert_eq!(
        scheduler.worker().launches[2]
            .parent_repair
            .as_ref()
            .map(|repair| repair.id.as_str()),
        None,
        "the post-merge turn is final verification, not repair implementation"
    );
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        20_000_040,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 20_000_050);
    scheduler
        .tick(ts(20_000_050))
        .await
        .expect("refreshed final verification should finish through worker updates");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let controller = &state.parent_integrations[&parent_id];
    assert_eq!(
        controller.attempts.last().map(|attempt| attempt.status),
        Some(crate::opensymphony_orchestrator::ParentAttemptStatus::Passed)
    );
    assert_eq!(controller.repair_attempts.len(), 1);
    assert_eq!(controller.targets.len(), 3);
    for target in &initial_targets[1..] {
        assert_eq!(
            controller.targets[&target.repository_id].target_commit, target.target_commit,
            "repair must not refresh an unaffected repository"
        );
    }
    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(20_000_070))
        .await
        .expect("capture should release all three child generations and the parent");
    let cleaned = &scheduler.workspace().generation_cleanups;
    assert_eq!(cleaned.len(), 4);
    assert_eq!(
        cleaned.last().expect("parent cleanup").issue_id,
        parent_id.as_str()
    );
    for target in &initial_targets {
        assert!(
            scheduler
                .workspace()
                .cleanup_target_requests
                .iter()
                .any(|resource| {
                    resource.repository_id == target.repository_id
                        && resource.checkout_generation == target.checkout_handle
                })
        );
    }
}

#[test]
fn terminal_parent_between_repair_turns_cancels_and_persists_its_controller() {
    // This composed durable-state fixture needs more than the Linux test thread's 2 MiB stack.
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("test runtime")
                .block_on(terminal_parent_cancellation_case());
        })
        .expect("test thread")
        .join()
        .expect("test thread should not panic");
}

async fn terminal_parent_cancellation_case() {
    let suffix = "REPAIR-WAIT-CANCEL";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id, 150);
    scheduler
        .tick(ts(150))
        .await
        .expect("failed verification queues repair implementation");
    scheduler
        .tick(ts(3_600_150))
        .await
        .expect("repair implementation launches");
    enqueue_successful_parent_completion(&mut scheduler, suffix, 3_600_200);
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("repair publication reaches provider wait");

    let before: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert!(matches!(
        before.parent_integrations[&parent_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::AwaitingFixReview { .. }
    ));
    assert!(
        before.parent_integrations[&parent_id]
            .current_attempt_id()
            .is_none(),
        "provider waits have no live harness turn"
    );
    assert!(before.parent_integrations[&parent_id].can_cancel_without_harness());
    let review_requests_before_terminal = scheduler.tracker().repair_review_requests;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(true));

    mark_parent_terminal_for_state_lookup(&mut scheduler, &parent_id, suffix, 7_300_300);
    scheduler
        .tick(ts(7_300_300))
        .await
        .expect("terminal reconciliation cancels the provider-waiting controller");

    let persisted: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("restart should decode the canceled controller");
    assert!(matches!(
        persisted.parent_integrations[&parent_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Canceled { .. }
    ));
    let cancellation = persisted.parent_integrations[&parent_id]
        .transitions
        .last()
        .expect("terminal cancellation transition");
    assert!(cancellation.side_effect_intent.is_none());
    assert!(cancellation.result_receipt.is_none());
    assert_eq!(
        scheduler.execution(&parent_id).expect("parent").status(),
        SchedulerStatus::Released
    );
    assert_eq!(
        scheduler.tracker().repair_review_requests,
        review_requests_before_terminal,
        "fresh terminal state must fence review writes before repair advancement"
    );

    scheduler.workspace_mut().retain_failed = true;
    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(7_300_400))
        .await
        .expect("canceled parent capture should use the cancellation policy");
    let retained: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode retained cleanup policy");
    assert_eq!(
        retained.parent_integrations[&parent_id]
            .subtree_cleanup
            .as_ref()
            .expect("capture acknowledgement")
            .status,
        crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Completed
    );
    assert_eq!(scheduler.workspace().generation_cleanup_steps.len(), 3);

    let mut legacy_retained = retained;
    let controller = legacy_retained
        .parent_integrations
        .get_mut(&parent_id)
        .expect("parent controller");
    controller.state = crate::opensymphony_orchestrator::ParentIntegrationState::Failed {
        reason: "diagnostic failure".to_owned(),
    };
    let cleanup = controller.subtree_cleanup.as_mut().expect("cleanup intent");
    cleanup.outcome = crate::opensymphony_workspace::CleanupTerminalOutcome::Failed;
    cleanup.status = crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Retained;
    cleanup.parent_root.cleanup.outcome =
        crate::opensymphony_workspace::CleanupTerminalOutcome::Failed;
    cleanup.parent_root.prepared_at = None;
    cleanup.parent_root.cleaned_at = None;
    for descendant in &mut cleanup.descendants {
        descendant.cleaned_at = None;
    }
    let mut legacy_pending = legacy_retained.clone();
    legacy_pending
        .parent_integrations
        .get_mut(&parent_id)
        .and_then(|controller| controller.subtree_cleanup.as_mut())
        .expect("cleanup intent")
        .status = crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Pending;
    let mut retained_retry = Scheduler::new(
        FakeTracker::default(),
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&legacy_pending).expect("pending state")),
            retain_failed: true,
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    retained_retry
        .tick(ts(7_300_450))
        .await
        .expect("enabling failed retention must stop an incomplete cleanup");
    let retained_retry_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(
            retained_retry
                .workspace()
                .durable_state
                .clone()
                .expect("state"),
        )
        .expect("retained retry state");
    assert_eq!(
        retained_retry_state.parent_integrations[&parent_id]
            .subtree_cleanup
            .as_ref()
            .expect("cleanup")
            .status,
        crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Retained
    );
    assert!(
        retained_retry
            .workspace()
            .generation_cleanup_steps
            .is_empty()
    );
    let full_refreshes = retained_retry.tracker().active_requests;
    retained_retry
        .tick(ts(7_300_451))
        .await
        .expect("retained failed cleanup should remain idle");
    assert_eq!(
        retained_retry.tracker().active_requests,
        full_refreshes,
        "retained failed cleanup must not force a full tracker refresh every poll"
    );

    let mut reopened_parent = tracker_issue(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "In Progress",
        7_300_460,
    );
    reopened_parent.sub_issues = vec![TrackerIssueRef {
        id: format!("child-{suffix}"),
        identifier: format!("COE-CHILD-{suffix}"),
        title: Some("Child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let mut reopened_retry = Scheduler::new(
        FakeTracker {
            active: vec![reopened_parent],
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&legacy_pending).expect("pending state")),
            retain_failed: true,
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    reopened_retry
        .tick(ts(7_300_460))
        .await
        .expect("live reopen should release the diagnostic retention hold");
    reopened_retry
        .tick(ts(10_900_460))
        .await
        .expect("reopened failed parent should finish prior-generation cleanup");
    assert!(
        !reopened_retry
            .workspace()
            .generation_cleanup_steps
            .is_empty(),
        "active reopen must not oscillate between pending and retained"
    );

    let mut resumed = Scheduler::new(
        FakeTracker::default(),
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&legacy_retained).expect("retained state")),
            retain_failed: false,
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    resumed
        .tick(ts(7_300_500))
        .await
        .expect("disabling failed retention must resume durable cleanup");
    let resumed_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(resumed.workspace().durable_state.clone().expect("state"))
            .expect("resumed state");
    assert_eq!(
        resumed_state.parent_integrations[&parent_id]
            .subtree_cleanup
            .as_ref()
            .expect("cleanup")
            .status,
        crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Completed
    );
}

#[tokio::test]
async fn inactive_parent_fences_a_pending_repair_review_before_reconciliation() {
    let suffix = "REPAIR-INACTIVE-FENCE";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-inactive", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("publish repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(true));

    mark_parent_inactive_for_state_lookup(
        &mut scheduler,
        &parent_id,
        suffix,
        "Human Review",
        "started",
        3_900_300,
    );
    scheduler
        .tick(ts(3_900_300))
        .await
        .expect("inactive parent should be fenced before provider advancement");

    assert_eq!(
        scheduler.tracker().repair_review_requests,
        0,
        "absence from the fresh active set must fence review writes"
    );
}

#[tokio::test]
async fn terminal_parent_during_repair_implementation_cancels_before_publication() {
    let suffix = "REPAIR-TURN-TERMINAL";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id, 150);
    scheduler
        .tick(ts(150))
        .await
        .expect("failed verification queues repair implementation");
    scheduler
        .tick(ts(3_600_150))
        .await
        .expect("repair implementation launches");
    enqueue_successful_parent_completion(&mut scheduler, suffix, 3_600_200);
    mark_parent_terminal_for_state_lookup(&mut scheduler, &parent_id, suffix, 3_600_200);

    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("terminal tracker refresh cancels the completed repair turn");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let controller = &state.parent_integrations[&parent_id];
    assert!(matches!(
        controller.state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Canceled { .. }
    ));
    let repair = controller.repair_attempts.first().expect("repair");
    assert!(!repair.implementation_completed);
    assert_eq!(scheduler.workspace().repair_pushes, 0);
}

#[tokio::test]
async fn terminal_parent_fences_a_pending_repair_push() {
    let suffix = "REPAIR-PUSH-CANCEL";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.workspace_mut().repair_has_uncommitted_changes = true;
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    scheduler
        .workspace_mut()
        .repair_publish_results
        .push_back(Err(FakeError {
            message: "transient repair push failure".to_owned(),
            category: None,
            retry_after: None,
        }));
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id, 150);
    scheduler.tick(ts(150)).await.expect("prepare repair");
    scheduler
        .tick(ts(3_600_150))
        .await
        .expect("launch repair implementation");
    enqueue_successful_parent_completion(&mut scheduler, suffix, 3_600_200);
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("retain completed implementation after push failure");
    let pushes_before_terminal = scheduler.workspace().repair_pushes;
    assert_eq!(pushes_before_terminal, 1);

    mark_parent_terminal_for_state_lookup(&mut scheduler, &parent_id, suffix, 7_300_300);
    scheduler
        .tick(ts(7_300_300))
        .await
        .expect("terminal state fences the pending push");

    assert_eq!(
        scheduler.workspace().repair_pushes,
        pushes_before_terminal,
        "fresh terminal state must fence a repair push before repair advancement"
    );
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let controller = &state.parent_integrations[&parent_id];
    assert!(controller.has_unreconciled_provider_operation());
    assert!(
        !controller.state.terminal(),
        "a parent cannot become cleanup eligible while a provider write is unresolved"
    );
    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(7_300_400))
        .await
        .expect_err("unresolved provider intent must fence capture cleanup");
}

#[tokio::test]
async fn terminal_parent_fences_a_pending_repair_merge() {
    let suffix = "REPAIR-MERGE-CANCEL";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-merge-cancel", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("publish repair");
    let mut approved = repair_provider_snapshot(true);
    approved.checks_passed = true;
    approved.review_approved = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .extend([repair_provider_snapshot(true), approved.clone()]);
    scheduler
        .request_parent_repair_review(&parent_id, &repair_id, ts(130))
        .await
        .expect("advance to merge");
    let merges_before_terminal = scheduler.tracker().repair_merge_requests;
    scheduler.tracker_mut().repair_snapshots.push_back(approved);

    mark_parent_terminal_for_state_lookup(&mut scheduler, &parent_id, suffix, 3_900_300);
    scheduler
        .tick(ts(3_900_300))
        .await
        .expect("terminal state fences the pending merge");

    assert_eq!(
        scheduler.tracker().repair_merge_requests,
        merges_before_terminal,
        "fresh terminal state must fence a merge before repair advancement"
    );
}

#[tokio::test]
async fn parent_repair_without_a_commit_requeues_implementation() {
    let suffix = "REPAIR-NO-COMMIT";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id, 150);

    scheduler
        .tick(ts(150))
        .await
        .expect("failed verification should queue repair implementation");
    scheduler
        .tick(ts(3_600_150))
        .await
        .expect("repair implementation should launch");
    enqueue_successful_parent_completion(&mut scheduler, suffix, 3_600_200);
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("a no-commit repair should remain actionable");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let repair = state.parent_integrations[&parent_id]
        .repair_attempts
        .first()
        .expect("repair");
    assert_eq!(
        repair.status,
        crate::opensymphony_orchestrator::ParentRepairStatus::Implementing
    );
    assert!(!repair.implementation_completed);
    assert_eq!(scheduler.workspace().repair_pushes, 0);

    scheduler
        .tick(ts(3_600_201))
        .await
        .expect("the actionable repair should queue another continuation");
    assert_eq!(
        scheduler.execution(&parent_id).expect("parent").status(),
        SchedulerStatus::RetryQueued
    );
    scheduler
        .tick(ts(7_200_201))
        .await
        .expect("the due repair continuation should relaunch");
    assert_eq!(scheduler.worker().launches.len(), 3);
    assert!(scheduler.worker().launches[2].parent_repair.is_some());
}

#[tokio::test]
async fn unobserved_failed_command_cannot_authorize_parent_repair() {
    let suffix = "REPAIR-UNOBSERVED-COMMAND";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let run = scheduler.worker().launches[0].run.clone();
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let controller = &state.parent_integrations[&parent_id];
    let mut evidence = parent_verification_evidence(
        run.worker_id.as_str(),
        controller.hierarchy_generation,
        repository_id.clone(),
        &controller.targets[&repository_id].target_commit,
    );
    evidence.repair_repository_id = Some(repository_id);
    let mut outcome = WorkerOutcomeRecord::from_run(
        &run,
        WorkerOutcomeKind::Failed,
        ts(150),
        Some("worker supplied an unobserved repair receipt".to_owned()),
        Some("integration failed".to_owned()),
    );
    outcome.parent_verification = Some(evidence);
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: run.worker_id,
            outcome,
        });

    scheduler
        .tick(ts(150))
        .await
        .expect("invalid repair evidence should fall back to the normal retry path");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert!(
        state.parent_integrations[&parent_id]
            .repair_attempts
            .is_empty()
    );
    assert_eq!(scheduler.workspace().repair_branch_creates, 0);
}

#[tokio::test]
async fn parent_repair_implementation_honors_the_scheduler_retry_limit() {
    let suffix = "REPAIR-RETRY-LIMIT";
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(0);
    let (mut scheduler, parent_id) = launched_parent_scheduler_with_config(suffix, config).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id, 150);

    scheduler
        .tick(ts(150))
        .await
        .expect("repair retry exhaustion should be durable");
    assert!(matches!(
        scheduler.execution(&parent_id).expect("parent").state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
    assert_eq!(scheduler.worker().launches.len(), 1);
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("an exhausted repair must remain parked");
    assert_eq!(scheduler.worker().launches.len(), 1);
}

#[tokio::test]
async fn an_unfinished_repair_run_leaves_no_wait_behind() {
    let suffix = "REPAIR-WAIT";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id, 150);
    // Consumed when the verification run that asked for the repair settles.
    for _ in 0..4 {
        scheduler
            .workspace_mut()
            .dispositions
            .push_back(waiting_for(WaitReason::Checks));
    }
    scheduler.tick(ts(150)).await.expect("repair request");
    let mut now = 150;
    while scheduler.worker().launches.len() < 2 && now < 10_000_000 {
        now += 60_000;
        scheduler.tick(ts(now)).await.expect("repair launch");
    }
    let run = scheduler.worker().launches[1].run.clone();
    assert!(scheduler.worker().launches[1].parent_repair.is_some());
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &run,
                WorkerOutcomeKind::Succeeded,
                ts(now + 1),
                None,
                None,
            )
            .with_harness_stopped(),
        });
    scheduler
        .drain_worker_updates(ts(now + 1))
        .await
        .expect("unfinished repair");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert!(state.dispatch.contains_key(&parent_id));
    assert_eq!(state.dispatch[&parent_id].wait, None);
}

/// Finish every repair run without completing it, for a simulated day.
async fn runs_of_an_unfinishable_repair(
    suffix: &str,
    dispatch: DispatchPolicy,
    content: Option<&str>,
) -> (usize, WaitReason) {
    let mut config = scheduler_config();
    config.dispatch = dispatch;
    config.stall_timeout_ms = None;
    let (mut scheduler, parent_id) = launched_parent_scheduler_with_config(suffix, config).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().content = content.map(str::to_owned);
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id, 150);
    scheduler.tick(ts(150)).await.expect("repair request");
    let mut now = 150;
    let mut finished = 1;
    for _ in 0..24 * 60 {
        now += 60_000;
        let runs = scheduler.worker().launches[finished..]
            .iter()
            .map(|launch| launch.run.clone())
            .collect::<Vec<_>>();
        finished += runs.len();
        for run in runs {
            // Repeated by every run: a credential is missing.
            let workspace = scheduler.workspace_mut();
            workspace.dispositions.clear();
            workspace
                .dispositions
                .push_back(waiting_for(WaitReason::ExternalDependency));
            let outcome = WorkerOutcomeRecord::from_run(
                &run,
                WorkerOutcomeKind::Succeeded,
                ts(now),
                None,
                None,
            );
            scheduler
                .worker_mut()
                .updates
                .push_back(WorkerUpdate::Finished {
                    worker_id: run.worker_id.clone(),
                    outcome: outcome.with_harness_stopped(),
                });
        }
        scheduler.tick(ts(now)).await.expect("tick");
    }
    assert!(scheduler.worker().launches[1].parent_repair.is_some());
    let snapshot = scheduler.snapshot(ts(now));
    let parent = snapshot
        .issues
        .iter()
        .find(|issue| issue.issue.id == parent_id)
        .expect("parent");
    let wait = parent.wait.as_ref().expect("the repair is parked");
    (scheduler.worker().launches.len() - 1, wait.reason)
}

#[tokio::test]
async fn an_unfinishable_repair_stops_at_the_limits() {
    let policy = DispatchPolicy::default;
    // The first run is compared with an unreadable workspace.
    assert_eq!(
        runs_of_an_unfinishable_repair("REPAIR-IDLE", policy(), Some("same")).await,
        (4, WaitReason::NoProgress)
    );
    assert_eq!(
        runs_of_an_unfinishable_repair("REPAIR-UNREADABLE", policy(), None).await,
        (10, WaitReason::NoProgress)
    );
    let budget = DispatchPolicy {
        max_runs_per_issue: Some(3),
        ..policy()
    };
    // The verification run that asked for the repair counts too.
    assert_eq!(
        runs_of_an_unfinishable_repair("REPAIR-BUDGET", budget, None).await,
        (2, WaitReason::BudgetExhausted)
    );
}

#[tokio::test]
async fn hierarchy_supersession_fences_pending_parent_repair_provider_writes() {
    let suffix = "REPAIR-HIERARCHY-FENCE";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-fenced", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("publish repair");

    scheduler.tracker_mut().active[0]
        .sub_issues
        .push(TrackerIssueRef {
            id: "replacement-repair-fence".to_owned(),
            identifier: "COE-REPLACEMENT-REPAIR-FENCE".to_owned(),
            title: Some("Replacement child".to_owned()),
            url: None,
            state: "Done".to_owned(),
            state_kind: TrackerIssueStateKind::Completed,
        });
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(true));
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("hierarchy supersession should fence repair writes");

    assert_eq!(scheduler.tracker().repair_review_requests, 0);
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        state.hierarchy[&parent_id].blocked_reason,
        Some(crate::opensymphony_orchestrator::HierarchyBlockedReason::HierarchyChanged)
    );
    assert!(state.parent_integrations[&parent_id].state.terminal());
}

#[tokio::test]
async fn parent_repair_provider_rate_limit_honors_retry_after() {
    let suffix = "REPAIR-PROVIDER-COOLDOWN";
    let (mut scheduler, _parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    enqueue_failed_parent_repair_request(&mut scheduler, repository_id, 150);
    scheduler
        .tick(ts(150))
        .await
        .expect("failed verification should queue repair implementation");
    scheduler
        .tick(ts(3_600_150))
        .await
        .expect("repair implementation should launch");
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.workspace_mut().repair_has_uncommitted_changes = true;
    enqueue_successful_parent_completion(&mut scheduler, suffix, 3_600_200);
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("successful repair implementation should publish");
    let prior_requests = scheduler.tracker().repair_snapshot_requests;
    scheduler
        .tracker_mut()
        .repair_snapshot_errors
        .push_back(FakeError::rate_limited(Duration::from_secs(60)));

    scheduler
        .tick(ts(3_600_201))
        .await
        .expect("provider rate limit should preserve the repair for retry");
    assert_eq!(
        scheduler.tracker().repair_snapshot_requests,
        prior_requests + 1
    );
    scheduler
        .tick(ts(3_600_300))
        .await
        .expect("cooldown tick should not repeat provider lookup");
    assert_eq!(
        scheduler.tracker().repair_snapshot_requests,
        prior_requests + 1
    );
}

#[tokio::test]
async fn parent_repair_revalidates_provider_policy_immediately_before_merge() {
    let suffix = "REPAIR-PREMERGE";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-premerge", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("publish repair");
    let mut approved = repair_provider_snapshot(true);
    approved.checks_passed = true;
    approved.review_approved = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .extend([repair_provider_snapshot(true), approved]);
    scheduler
        .request_parent_repair_review(&parent_id, &repair_id, ts(130))
        .await
        .expect("review approval");

    let mut approval_dismissed = repair_provider_snapshot(true);
    approval_dismissed.checks_passed = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(approval_dismissed);
    assert_eq!(
        scheduler
            .merge_parent_repair(&parent_id, &repair_id, ts(140))
            .await
            .expect("fresh policy snapshot"),
        crate::opensymphony_orchestrator::ParentRepairStatus::AwaitingReview
    );
    assert_eq!(scheduler.tracker().repair_merge_requests, 0);
}

#[tokio::test]
async fn exhausted_parent_review_budget_blocks_without_recording_a_noop_request() {
    let suffix = "REPAIR-REVIEW-BUDGET";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-budget", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("publish repair");
    scheduler.tracker_mut().repair_review_budget_exhausted = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(true));

    assert_eq!(
        scheduler
            .request_parent_repair_review(&parent_id, &repair_id, ts(130))
            .await
            .expect("review ceiling should become durable operator state"),
        crate::opensymphony_orchestrator::ParentRepairStatus::ReviewBudgetExhausted
    );
    assert_eq!(scheduler.tracker().repair_review_requests, 0);
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let controller = &state.parent_integrations[&parent_id];
    assert_eq!(
        controller.repair(&repair_id).expect("repair").status,
        crate::opensymphony_orchestrator::ParentRepairStatus::ReviewBudgetExhausted
    );
    assert!(matches!(
        controller.state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Blocked { ref reason }
            if reason.contains("exact-commit local review")
    ));
    assert!(
        !controller
            .repair(&repair_id)
            .expect("repair")
            .operations
            .iter()
            .any(|operation| {
                operation.kind
                    == crate::opensymphony_orchestrator::ParentProviderOperationKind::RequestReview
            })
    );

    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(true));
    scheduler
        .reconcile_parent_repair(&parent_id, &repair_id, ts(131))
        .await
        .expect("provider reconciliation should preserve the explicit review ceiling");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        state.parent_integrations[&parent_id]
            .repair(&repair_id)
            .expect("repair")
            .status,
        crate::opensymphony_orchestrator::ParentRepairStatus::ReviewBudgetExhausted
    );
}

#[tokio::test]
async fn requested_change_publication_pushes_the_new_local_head_to_the_same_pull_request() {
    let suffix = "REPAIR-REQUESTED-CHANGE-PUSH";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit-1".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-review", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("first publication");

    let mut changes = repair_provider_snapshot(true);
    changes.head_commit = Some("repair-commit-1".to_owned());
    changes.review_head_commit = Some("repair-commit-1".to_owned());
    changes.changes_requested = true;
    scheduler.tracker_mut().repair_snapshots.push_back(changes);
    scheduler
        .reconcile_parent_repair(&parent_id, &repair_id, ts(130))
        .await
        .expect("requested changes");
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit-2".to_owned());
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(true));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(140))
        .await
        .expect("updated publication");

    assert_eq!(scheduler.workspace().repair_pushes, 2);
    assert_eq!(scheduler.tracker().repair_pull_request_creates, 1);
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        state.parent_integrations[&parent_id]
            .repair(&repair_id)
            .expect("repair")
            .pushed_commit
            .as_deref(),
        Some("repair-commit-2")
    );
}

#[tokio::test]
async fn parent_repair_recovers_review_and_merge_results_without_duplicate_writes() {
    let suffix = "REPAIR-REVIEW-MERGE-CRASH";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let repository_id = scheduler.workspace().parent_targets[0]
        .repository_id
        .clone();
    scheduler.workspace_mut().repair_instruction_hash = Some(format!("instruction-{suffix}"));
    scheduler.workspace_mut().repair_push_commit = Some("repair-commit".to_owned());
    scheduler.tracker_mut().repair_pull_request = Some((
        "41".to_owned(),
        "https://github.com/acme/repo/pull/41".to_owned(),
    ));
    let repair_id = scheduler
        .begin_parent_repair(&parent_id, &repository_id, "defect-crash", ts(110))
        .await
        .expect("begin repair");
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(repair_provider_snapshot(false));
    scheduler
        .publish_parent_repair(&parent_id, &repair_id, ts(120))
        .await
        .expect("publish repair");

    let mut approved = repair_provider_snapshot(true);
    approved.checks_passed = true;
    approved.review_approved = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .extend([repair_provider_snapshot(true), approved.clone()]);
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .extend([
            Ok(()),
            Ok(()),
            Ok(()),
            Err(FakeError {
                message: "crash after review request".to_owned(),
                category: None,
                retry_after: None,
            }),
        ]);
    assert!(
        scheduler
            .request_parent_repair_review(&parent_id, &repair_id, ts(130))
            .await
            .is_err()
    );
    assert_eq!(scheduler.tracker().repair_review_requests, 1);
    scheduler
        .tracker_mut()
        .repair_snapshots
        .push_back(approved.clone());
    assert_eq!(
        scheduler
            .request_parent_repair_review(&parent_id, &repair_id, ts(131))
            .await
            .expect("review reconciliation"),
        crate::opensymphony_orchestrator::ParentRepairStatus::AwaitingMerge
    );
    assert_eq!(scheduler.tracker().repair_review_requests, 1);

    let mut merged = approved.clone();
    merged.open = false;
    merged.merged = true;
    merged.merge_result_commit = Some("target-after-rebase".to_owned());
    merged.target_contains_merge_result = true;
    scheduler
        .tracker_mut()
        .repair_snapshots
        .extend([approved, merged.clone()]);
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .extend([
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Err(FakeError {
                message: "crash after merge".to_owned(),
                category: None,
                retry_after: None,
            }),
        ]);
    assert!(
        scheduler
            .merge_parent_repair(&parent_id, &repair_id, ts(140))
            .await
            .is_err()
    );
    assert_eq!(scheduler.tracker().repair_merge_requests, 1);
    scheduler.tracker_mut().repair_snapshots.push_back(merged);
    assert_eq!(
        scheduler
            .merge_parent_repair(&parent_id, &repair_id, ts(141))
            .await
            .expect("merge reconciliation"),
        crate::opensymphony_orchestrator::ParentRepairStatus::Refreshing
    );
    assert_eq!(scheduler.tracker().repair_merge_requests, 1);
}

fn enqueue_successful_parent_completion(
    scheduler: &mut Scheduler<FakeTracker, FakeWorkspace, FakeWorker>,
    _suffix: &str,
    finished_at: u64,
) {
    let run = scheduler
        .worker()
        .launches
        .last()
        .expect("parent launch")
        .run
        .clone();
    let command = "cargo test --test integration";
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: run.worker_id.clone(),
            observed_at: ts(finished_at - 20),
            event_id: Some("command-final".to_owned()),
            event_kind: Some("codex.item/started".to_owned()),
            summary: Some("final verification started".to_owned()),
            payload: Some(serde_json::json!({
                "params": {"item": {
                    "id": "command-final",
                    "type": "commandExecution",
                    "command": command
                }}
            })),
        });
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: run.worker_id.clone(),
            observed_at: ts(finished_at - 10),
            event_id: Some("command-final".to_owned()),
            event_kind: Some("codex.item/completed".to_owned()),
            summary: Some("final verification passed".to_owned()),
            payload: Some(serde_json::json!({
                "params": {"item": {
                    "id": "command-final",
                    "type": "commandExecution",
                    "command": command,
                    "exitCode": 0,
                    "aggregatedOutput": "integration passed"
                }}
            })),
        });
    let mut outcome = WorkerOutcomeRecord::from_run(
        &run,
        WorkerOutcomeKind::Succeeded,
        ts(finished_at),
        Some("parent integration verified".to_owned()),
        None,
    )
    .with_harness_stopped();
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let hierarchy_generation = state
        .parent_integrations
        .get(&run.issue_id)
        .expect("parent controller")
        .hierarchy_generation;
    let repository_id = state.parent_integrations[&run.issue_id]
        .targets
        .keys()
        .next()
        .expect("parent target")
        .clone();
    let target_commit = state.parent_integrations[&run.issue_id].targets[&repository_id]
        .target_commit
        .clone();
    let mut evidence = parent_verification_evidence(
        run.worker_id.as_str(),
        hierarchy_generation,
        repository_id,
        &target_commit,
    );
    evidence.repository_commits = state.parent_integrations[&run.issue_id]
        .targets
        .iter()
        .map(|(repository_id, target)| (repository_id.clone(), target.target_commit.clone()))
        .collect();
    outcome.parent_verification = Some(evidence);
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: run.worker_id,
            outcome,
        });
}

fn enqueue_failed_parent_repair_request(
    scheduler: &mut Scheduler<FakeTracker, FakeWorkspace, FakeWorker>,
    repository_id: CanonicalRepositoryId,
    finished_at: u64,
) {
    let run = scheduler.worker().launches[0].run.clone();
    let command = "cargo test --test integration";
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: run.worker_id.clone(),
            observed_at: ts(finished_at - 20),
            event_id: Some("command-final".to_owned()),
            event_kind: Some("codex.item/started".to_owned()),
            summary: Some("final verification started".to_owned()),
            payload: Some(serde_json::json!({
                "params": {"item": {
                    "id": "command-final",
                    "type": "commandExecution",
                    "command": command
                }}
            })),
        });
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: run.worker_id.clone(),
            observed_at: ts(finished_at - 10),
            event_id: Some("command-final".to_owned()),
            event_kind: Some("codex.item/completed".to_owned()),
            summary: Some("final verification failed".to_owned()),
            payload: Some(serde_json::json!({
                "params": {"item": {
                    "id": "command-final",
                    "type": "commandExecution",
                    "command": command,
                    "exitCode": 1,
                    "aggregatedOutput": "integration failed"
                }}
            })),
        });
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let hierarchy_generation = state.parent_integrations[&run.issue_id].hierarchy_generation;
    let target_commit = state.parent_integrations[&run.issue_id].targets[&repository_id]
        .target_commit
        .clone();
    let mut evidence = parent_verification_evidence(
        run.worker_id.as_str(),
        hierarchy_generation,
        repository_id.clone(),
        &target_commit,
    );
    evidence.repository_commits = state.parent_integrations[&run.issue_id]
        .targets
        .iter()
        .map(|(repository_id, target)| (repository_id.clone(), target.target_commit.clone()))
        .collect();
    evidence.repair_repository_id = Some(repository_id);
    let mut outcome = WorkerOutcomeRecord::from_run(
        &run,
        WorkerOutcomeKind::Failed,
        ts(finished_at),
        Some("parent integration failed and isolated one repair".to_owned()),
        Some("integration failed".to_owned()),
    )
    .with_harness_stopped();
    outcome.parent_verification = Some(evidence);
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: run.worker_id,
            outcome,
        });
}

#[tokio::test]
async fn parent_runtime_command_event_is_persisted_before_worker_completion() {
    let (mut scheduler, parent_id) = launched_parent_scheduler("EVENT-PERSIST").await;
    let worker_id = scheduler.worker().launches[0].run.worker_id.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id,
            observed_at: ts(120),
            event_id: Some("command-persist".to_owned()),
            event_kind: Some("codex.item/started".to_owned()),
            summary: Some("verification started".to_owned()),
            payload: Some(serde_json::json!({
                "params": {
                    "startedAtMs": 120,
                    "item": {
                        "id": "command-persist",
                        "type": "commandExecution",
                        "command": "cargo test --test integration"
                    }
                }
            })),
        });

    scheduler
        .tick(ts(120))
        .await
        .expect("runtime event should persist independently");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    let attempt = state.parent_integrations[&parent_id]
        .attempts
        .last()
        .expect("parent attempt");
    assert_eq!(attempt.commands.len(), 1, "{attempt:?}");
    assert_eq!(attempt.commands[0].command_id, "command-persist");
    assert!(attempt.finished_at.is_none());
}

#[tokio::test]
async fn dry_run_parent_preview_does_not_bind_its_conversation() {
    let mut config = scheduler_config();
    config.routing.dry_run = true;
    let (mut scheduler, parent_id) = launched_parent_scheduler_with_config("DRY-RUN", config).await;

    assert_eq!(scheduler.worker().launches.len(), 1);
    assert!(scheduler.worker().launches[0].route.dry_run);
    assert!(
        scheduler.worker().launches[0]
            .expected_parent_conversation_id
            .is_none()
    );
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    let controller = &state.parent_integrations[&parent_id];
    assert!(controller.conversation_id.is_none());
    assert!(controller.attempts.is_empty());

    let preview_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: preview_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &preview_run,
                WorkerOutcomeKind::Succeeded,
                ts(120),
                Some("routing preview completed".to_owned()),
                None,
            ),
        });
    scheduler
        .tick(ts(120))
        .await
        .expect("dry-run completion must stay outside the parent controller");

    let execution = scheduler
        .execution(&parent_id)
        .expect("preview execution remains observable");
    assert_eq!(execution.status(), SchedulerStatus::Released);
    assert!(execution.retry().is_none());
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    let controller = &state.parent_integrations[&parent_id];
    assert!(controller.attempts.is_empty());
    assert!(!matches!(
        controller.state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Failed { .. }
    ));
}

#[tokio::test]
async fn completed_parent_stays_materialized_across_later_capture_retries() {
    let suffix = "CAPTURE-WINDOW";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let launch = scheduler.worker().launches[0].clone();
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        140,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);

    scheduler
        .tick(ts(150))
        .await
        .expect("terminal parent outcome should complete");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        state.parent_integrations[&parent_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Completed
    );
    assert!(
        scheduler.workspace().cleaned.is_empty(),
        "the run loop must be able to load completed bindings after this tick"
    );
    assert!(state.leases.iter().any(LeaseRecord::active));

    scheduler.tracker_mut().active.clear();
    let mut terminal_parent = tracker_issue(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        0,
    );
    terminal_parent.sub_issues = vec![TrackerIssueRef {
        id: format!("child-{suffix}"),
        identifier: format!("COE-CHILD-{suffix}"),
        title: Some("Child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    scheduler.tracker_mut().terminal = vec![terminal_parent.clone()];
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("later reconciliation should retain the capturable parent");
    assert!(
        scheduler.workspace().cleaned.is_empty(),
        "OSYM-893 owns durable parent cleanup after capture acknowledgement"
    );
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert!(
        state.leases.iter().any(LeaseRecord::active),
        "OSYM-893 owns ordered lease release after capture acknowledgement"
    );

    let mut restarted = Scheduler::new(
        FakeTracker {
            terminal: vec![terminal_parent],
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&state).expect("persisted state")),
            recoveries: vec![RecoveryRecord {
                issue: normalized_issue(
                    parent_id.as_str(),
                    &format!("COE-PARENT-{suffix}"),
                    "Done",
                ),
                workspace: workspace_record(
                    &format!("COE-PARENT-{suffix}"),
                    &format!("/tmp/recovered/COE-PARENT-{suffix}"),
                ),
                successful_run: true,
                cancelled_run: false,
                completed_run: true,
                had_in_flight_run: true,
                pending_retry: false,
                normal_retry_count: 0,
                retry_scheduled_at: None,
                retry_due_at: None,
                retry_reason: None,
                retry_error: None,
                harness_kind: Some(launch.route.harness_kind.clone()),
                interrupt_reason: None,
                recovered_run: Some(RecoveredRun {
                    worker_id: launch.run.worker_id.clone(),
                    conversation: conversation(&launch.run.worker_id),
                    normal_retry_count: 0,
                    repository_binding: launch.run.repository_binding.clone(),
                }),
            }],
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    restarted
        .bootstrap(ts(3_600_300))
        .await
        .expect("restart should preserve completed parent evidence");
    assert!(
        restarted.workspace().cleaned.is_empty(),
        "restart recovery must retain the parent root for another capture attempt"
    );
    let restarted_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(
            restarted
                .workspace()
                .durable_state
                .clone()
                .expect("restarted state"),
        )
        .expect("decode restarted state");
    assert!(
        restarted_state.leases.iter().any(LeaseRecord::active),
        "restart must retain the leases that protect parent evidence"
    );

    restarted
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(3_600_310))
        .await
        .expect("a recovered completed parent must remain capture eligible");
    let captured_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(
            restarted
                .workspace()
                .durable_state
                .clone()
                .expect("captured state"),
        )
        .expect("decode captured state");
    assert!(captured_state.leases.iter().all(|lease| !lease.active()));
    assert_eq!(restarted.workspace().generation_cleanups.len(), 2);
}

#[tokio::test]
async fn captured_parent_releases_owned_leases_and_cleans_descendants_before_root_once() {
    let suffix = "CAPTURE-CLEANUP";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        140,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);
    scheduler.tick(ts(150)).await.expect("complete parent");

    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(160))
        .await
        .expect("capture acknowledgement should drive cleanup");

    let cleaned = &scheduler.workspace().generation_cleanups;
    assert_eq!(cleaned.len(), 2);
    assert_eq!(cleaned[0].issue_id, format!("child-{suffix}"));
    assert_eq!(cleaned[1].issue_id, parent_id.to_string());
    assert_eq!(
        scheduler.workspace().cleanup_target_requests,
        vec![LeaseResource {
            issue_id: IssueId::new(format!("child-{suffix}")).expect("child id"),
            repository_id: CanonicalRepositoryId::new(format!("github:repository:{suffix}"))
                .expect("repository id"),
            checkout_generation: format!("checkout-{suffix}"),
        }],
        "cleanup must resolve the exact retained generation through the workspace backend"
    );
    assert_eq!(
        scheduler.workspace().generation_cleanup_steps,
        vec![
            format!("prepare:{parent_id}"),
            format!("cleanup:child-{suffix}"),
            format!("cleanup:{parent_id}"),
        ],
        "parent integration worktrees must be detached before source generations"
    );
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    assert!(state.leases.iter().all(|lease| !lease.active()));
    let cleanup = state.parent_integrations[&parent_id]
        .subtree_cleanup
        .as_ref()
        .expect("cleanup intent");
    assert_eq!(
        cleanup.status,
        crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Completed
    );
    assert_eq!(cleanup.capture_acknowledged_at, ts(160));
    assert_eq!(
        scheduler.completed_subtree_cleanup_identifiers(),
        [format!("COE-PARENT-{suffix}")].into_iter().collect(),
        "completed cleanup remains the durable restart marker for automatic capture"
    );

    scheduler.tick(ts(170)).await.expect("repeat cleanup tick");
    assert_eq!(
        scheduler.workspace().generation_cleanups.len(),
        2,
        "completed cleanup receipts must make retries no-ops"
    );
}

#[tokio::test]
async fn capture_acknowledgement_rolls_back_cleanup_intent_when_persistence_fails() {
    let suffix = "CAPTURE-ACK-ROLLBACK";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        140,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);
    scheduler.tick(ts(150)).await.expect("complete parent");
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .push_back(Err(FakeError {
            message: "capture acknowledgement persistence failed".to_owned(),
            category: None,
            retry_after: None,
        }));

    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(160))
        .await
        .expect_err("capture acknowledgement must fail closed");

    assert!(scheduler.workspace().generation_cleanup_steps.is_empty());
    assert_eq!(scheduler.workspace().cleanup_target_requests.len(), 1);
    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(170))
        .await
        .expect("capture acknowledgement should be retryable");
    assert_eq!(
        scheduler.workspace().cleanup_target_requests.len(),
        2,
        "retry must reconstruct the cleanup intent after rollback"
    );
    assert_eq!(scheduler.workspace().generation_cleanups.len(), 2);
}

#[tokio::test]
async fn subtree_cleanup_rolls_back_unpersisted_lease_release() {
    let suffix = "CAPTURE-LEASE-ROLLBACK";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        140,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);
    scheduler.tick(ts(150)).await.expect("complete parent");
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .extend([
            Ok(()),
            Ok(()),
            Err(FakeError {
                message: "lease release persistence failed".to_owned(),
                category: None,
                retry_after: None,
            }),
        ]);

    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(160))
        .await
        .expect_err("unpersisted lease release must stop cleanup");
    assert!(scheduler.workspace().generation_cleanups.is_empty());

    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .push_back(Err(FakeError {
            message: "lease release retry persistence failed".to_owned(),
            category: None,
            retry_after: None,
        }));
    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(170))
        .await
        .expect_err("rolled-back lease release must retry durable persistence");
    assert!(scheduler.workspace().generation_cleanups.is_empty());

    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(180))
        .await
        .expect("persisted lease release should allow cleanup");
    assert_eq!(scheduler.workspace().generation_cleanups.len(), 2);
}

#[tokio::test]
async fn subtree_cleanup_rolls_back_unpersisted_completion_receipt() {
    let suffix = "CAPTURE-COMPLETION-ROLLBACK";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        140,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);
    scheduler.tick(ts(150)).await.expect("complete parent");
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .extend([
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Ok(()),
            Err(FakeError {
                message: "completion receipt persistence failed".to_owned(),
                category: None,
                retry_after: None,
            }),
        ]);

    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(160))
        .await
        .expect_err("unpersisted completion must remain retryable");
    assert!(scheduler.completed_subtree_cleanup_identifiers().is_empty());
    assert_eq!(scheduler.workspace().generation_cleanups.len(), 2);
    assert!(
        scheduler
            .execution(&parent_id)
            .expect("parent execution")
            .workspace()
            .is_some(),
        "the in-memory parent binding must roll back with its completion receipt"
    );

    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(170))
        .await
        .expect("the matching deletion tombstone should complete the retry");
    assert_eq!(
        scheduler.completed_subtree_cleanup_identifiers(),
        [format!("COE-PARENT-{suffix}")].into_iter().collect()
    );
    assert_eq!(scheduler.workspace().generation_cleanups.len(), 3);
}

#[tokio::test]
async fn failed_subtree_cleanup_retries_only_incomplete_receipts() {
    let suffix = "CAPTURE-CLEANUP-RETRY";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        140,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);
    scheduler.tick(ts(150)).await.expect("complete parent");
    scheduler.workspace_mut().cleanup_results = VecDeque::from([
        Ok(()),
        Err(FakeError {
            message: "permission denied".to_owned(),
            category: None,
            retry_after: None,
        }),
        Ok(()),
        Ok(()),
    ]);

    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(160))
        .await
        .expect("cleanup failures are durable retry state");
    let failed_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    let failed = failed_state.parent_integrations[&parent_id]
        .subtree_cleanup
        .as_ref()
        .expect("cleanup intent");
    assert_eq!(failed.retry_count, 1);
    assert_eq!(failed.last_error.as_deref(), Some("permission denied"));
    assert!(failed.parent_root.prepared_at.is_some());
    assert!(failed.descendants[0].cleaned_at.is_none());

    let child_id = IssueId::new(format!("child-{suffix}")).expect("child id");
    let resource = failed.descendants[0]
        .resource
        .clone()
        .expect("descendant resource");
    let mut child = normalized_issue(child_id.as_str(), &format!("COE-CHILD-{suffix}"), "Done");
    child.parent_id = Some(parent_id.clone());
    child.sub_issues.clear();
    let child_workspace = workspace_record(
        &format!("COE-CHILD-{suffix}"),
        &format!("/tmp/workspaces/COE-CHILD-{suffix}"),
    );
    let mut terminal_parent = tracker_issue(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        0,
    );
    terminal_parent.sub_issues = vec![TrackerIssueRef {
        id: child_id.to_string(),
        identifier: format!("COE-CHILD-{suffix}"),
        title: Some("Child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let terminal_child =
        tracker_issue(child_id.as_str(), &format!("COE-CHILD-{suffix}"), "Done", 0);
    let mut restarted = Scheduler::new(
        FakeTracker {
            terminal: vec![terminal_parent, terminal_child],
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&failed_state).expect("pending cleanup")),
            recoveries: vec![RecoveryRecord {
                issue: child,
                workspace: child_workspace,
                successful_run: true,
                cancelled_run: false,
                completed_run: true,
                had_in_flight_run: false,
                pending_retry: false,
                normal_retry_count: 0,
                retry_scheduled_at: None,
                retry_due_at: None,
                retry_reason: None,
                retry_error: None,
                harness_kind: None,
                interrupt_reason: None,
                recovered_run: None,
            }],
            lease_resources: HashMap::from([(child_id.to_string(), resource)]),
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    restarted
        .bootstrap(ts(165))
        .await
        .expect("restart should preserve cleanup ownership");
    let bootstrap_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(
            restarted
                .workspace()
                .durable_state
                .clone()
                .expect("bootstrap state"),
        )
        .expect("bootstrap state");
    assert!(bootstrap_state.leases.iter().all(|lease| !lease.active()));
    assert!(
        restarted.workspace().cleaned.is_empty(),
        "generic recovery must not delete a generation owned by subtree cleanup"
    );
    restarted.tick(ts(170)).await.expect("retry cleanup");
    let restarted_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(restarted.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    assert_eq!(
        restarted_state.parent_integrations[&parent_id]
            .subtree_cleanup
            .as_ref()
            .expect("cleanup intent")
            .status,
        crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Completed
    );

    let mut active_state = failed_state.clone();
    active_state
        .parent_integrations
        .get_mut(&parent_id)
        .and_then(|controller| controller.subtree_cleanup.as_mut())
        .expect("pending cleanup")
        .descendants[0]
        .cleanup
        .workspace = workspace_record(
        &format!("COE-CHILD-{suffix}"),
        &format!("/tmp/workspaces/COE-CHILD-{suffix}"),
    );
    let active_workspace = active_state.parent_integrations[&parent_id]
        .subtree_cleanup
        .as_ref()
        .expect("pending cleanup")
        .descendants[0]
        .cleanup
        .workspace
        .clone();
    let mut active_retry = Scheduler::new(
        FakeTracker {
            active: vec![tracker_issue(
                child_id.as_str(),
                &format!("COE-CHILD-{suffix}"),
                "In Progress",
                165,
            )],
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&active_state).expect("pending state")),
            records: HashMap::from([(child_id.to_string(), active_workspace)]),
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    active_retry
        .tick(ts(165))
        .await
        .expect("fresh tracker state must fence cleanup before child reactivation");
    assert_eq!(
        active_retry
            .execution(&child_id)
            .expect("active child")
            .status(),
        SchedulerStatus::Running
    );
    let cleanup_steps_before_active_fence =
        active_retry.workspace().generation_cleanup_steps.clone();
    assert!(
        cleanup_steps_before_active_fence.is_empty(),
        "cleanup must not run before the tick observes and dispatches the reopened child"
    );
    active_retry
        .tick(ts(170))
        .await
        .expect("active child must fence the pending cleanup retry");
    assert_eq!(
        active_retry.workspace().generation_cleanup_steps,
        cleanup_steps_before_active_fence,
        "cleanup must not delete a workspace under a claimed or running child"
    );

    let retry_run = active_retry.worker().launches[0].run.clone();
    active_retry
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: retry_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &retry_run,
                WorkerOutcomeKind::Failed,
                ts(175),
                None,
                Some("retryable descendant failure".to_owned()),
            ),
        });
    active_retry
        .tick(ts(175))
        .await
        .expect("the failed descendant should queue a continuation");
    assert_eq!(
        active_retry
            .execution(&child_id)
            .expect("retrying child")
            .status(),
        SchedulerStatus::RetryQueued
    );
    active_retry
        .tick(ts(180))
        .await
        .expect("retry-queued child must fence old-generation cleanup");
    assert_eq!(
        active_retry.workspace().generation_cleanup_steps,
        cleanup_steps_before_active_fence,
        "cleanup must retain a workspace queued for continuation"
    );

    scheduler.tick(ts(170)).await.expect("retry cleanup");
    let recovered_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    let recovered = recovered_state.parent_integrations[&parent_id]
        .subtree_cleanup
        .as_ref()
        .expect("cleanup intent");
    assert_eq!(
        recovered.status,
        crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Completed
    );
    assert_eq!(
        scheduler.workspace().generation_cleanup_steps,
        vec![
            format!("prepare:{parent_id}"),
            format!("cleanup:child-{suffix}"),
            format!("cleanup:child-{suffix}"),
            format!("cleanup:{parent_id}"),
        ],
        "the durable parent preparation receipt must not be repeated"
    );
}

#[tokio::test]
async fn reopened_parent_waits_for_pending_subtree_cleanup_before_replanning() {
    let suffix = "CAPTURE-REOPEN-CLEANUP";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let child_id = IssueId::new(format!("child-{suffix}")).expect("child id");
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        140,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);
    scheduler.tick(ts(150)).await.expect("complete parent");
    scheduler.workspace_mut().cleanup_results = VecDeque::from([
        Ok(()),
        Err(FakeError {
            message: "diagnostic hold".to_owned(),
            category: None,
            retry_after: None,
        }),
    ]);
    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(160))
        .await
        .expect("cleanup failure is retryable");

    let mut reopened = tracker_issue(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "In Progress",
        3_600_170,
    );
    reopened.sub_issues = vec![TrackerIssueRef {
        id: child_id.to_string(),
        identifier: format!("COE-CHILD-{suffix}"),
        title: Some("Child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    scheduler.tracker_mut().active = vec![reopened];
    scheduler.tracker_mut().states.clear();
    scheduler
        .workspace_mut()
        .cleanup_results
        .push_back(Err(FakeError {
            message: "diagnostic hold remains".to_owned(),
            category: None,
            retry_after: None,
        }));

    scheduler
        .tick(ts(3_600_170))
        .await
        .expect("reopen must leave the old controller intact while cleanup is blocked");
    let blocked: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("blocked state");
    let blocked_controller = &blocked.parent_integrations[&parent_id];
    assert!(matches!(
        blocked_controller.state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Completed
    ));
    assert_eq!(
        blocked_controller
            .subtree_cleanup
            .as_ref()
            .expect("old cleanup intent")
            .status,
        crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Pending
    );
    assert_eq!(scheduler.worker().launches.len(), 1);

    scheduler
        .tick(ts(7_200_170))
        .await
        .expect("reopen may replan after the prior subtree is removed");
    let replanned: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("replanned state");
    assert!(
        replanned.parent_integrations[&parent_id]
            .subtree_cleanup
            .is_none(),
        "the new controller is installed only after the prior cleanup completes"
    );
    assert_ne!(
        replanned.parent_integrations[&parent_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Completed
    );
}

#[tokio::test]
async fn passed_parent_survives_tracker_refresh_failure_until_terminal_reconciliation() {
    let suffix = "PASSED-REFRESH";
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(0);
    let (mut scheduler, parent_id) =
        launched_parent_scheduler_with_config(suffix, config.clone()).await;
    scheduler.tracker_mut().state_errors.push_back(FakeError {
        message: "temporary tracker refresh failure".to_owned(),
        category: None,
        retry_after: None,
    });
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);

    scheduler
        .tick(ts(150))
        .await
        .expect("verified outcome should remain durable despite tracker refresh failure");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        state.parent_integrations[&parent_id].attempts[0].status,
        crate::opensymphony_orchestrator::ParentAttemptStatus::Passed
    );
    assert!(
        state.parent_integrations[&parent_id]
            .current_attempt_id()
            .is_none(),
        "a passed attempt must not be converted into a retrying attempt"
    );
    assert!(matches!(
        scheduler
            .execution(&parent_id)
            .expect("passed parent execution remains observable")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::Completed,
            ..
        }
    ));
    let launch_count = scheduler.worker().launches.len();
    scheduler
        .tick(ts(1_200))
        .await
        .expect("active refresh should keep the passed parent parked");
    assert_eq!(
        scheduler.worker().launches.len(),
        launch_count,
        "tracker confirmation must not start another parent attempt"
    );

    let recovered_issue = scheduler
        .execution(&parent_id)
        .expect("passed parent execution")
        .issue()
        .clone();
    let recovered_workspace = scheduler
        .execution(&parent_id)
        .and_then(|execution| execution.workspace())
        .cloned()
        .expect("passed parent workspace");
    let mut durable_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(
            scheduler
                .workspace()
                .durable_state
                .clone()
                .expect("passed controller state"),
        )
        .expect("decode passed controller state");
    durable_state.leases.clear();
    let active_parent = scheduler.tracker().active[0].clone();
    let mut scheduler = Scheduler::new(
        FakeTracker {
            active: vec![active_parent],
            ..Default::default()
        },
        FakeWorkspace {
            recoveries: vec![RecoveryRecord {
                issue: recovered_issue,
                workspace: recovered_workspace,
                successful_run: true,
                cancelled_run: false,
                completed_run: true,
                had_in_flight_run: false,
                pending_retry: false,
                normal_retry_count: 0,
                retry_scheduled_at: None,
                retry_due_at: None,
                retry_reason: None,
                retry_error: None,
                harness_kind: None,
                interrupt_reason: None,
                recovered_run: None,
            }],
            durable_state: Some(serde_json::to_value(durable_state).expect("passed state")),
            ..Default::default()
        },
        FakeWorker::default(),
        config,
    );
    scheduler
        .tick(ts(1_300))
        .await
        .expect("restart should preserve tracker-confirmation wait");
    assert!(scheduler.worker().launches.is_empty());
    assert!(matches!(
        scheduler
            .execution(&parent_id)
            .expect("recovered passed parent")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::Completed,
            ..
        }
    ));

    scheduler.tracker_mut().active.clear();
    let mut terminal_parent = tracker_issue(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        0,
    );
    terminal_parent.sub_issues = vec![TrackerIssueRef {
        id: format!("child-{suffix}"),
        identifier: format!("COE-CHILD-{suffix}"),
        title: Some("Child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    scheduler.tracker_mut().terminal = vec![terminal_parent];
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("later terminal refresh should complete the preserved attempt");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        state.parent_integrations[&parent_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Completed
    );
}

#[tokio::test]
async fn stale_completed_parent_does_not_release_changed_hierarchy() {
    let suffix = "STALE-COMPLETED";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        140,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);
    scheduler
        .tick(ts(150))
        .await
        .expect("terminal parent outcome should complete");

    let mut changed_parent = tracker_issue(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        0,
    );
    changed_parent.sub_issues = vec![TrackerIssueRef {
        id: format!("replacement-child-{suffix}"),
        identifier: format!("COE-REPLACEMENT-{suffix}"),
        title: Some("Replacement child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    scheduler.tracker_mut().terminal = vec![changed_parent];
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("changed terminal hierarchy should remain fenced");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(state.hierarchy[&parent_id].generation, 2);
    assert_eq!(
        state.hierarchy[&parent_id].blocked_reason,
        Some(crate::opensymphony_orchestrator::HierarchyBlockedReason::HierarchyChanged)
    );
    assert!(
        state.leases.iter().any(LeaseRecord::active),
        "a completed controller from the prior generation must not release current leases"
    );
    assert!(scheduler.workspace().cleaned.is_empty());
    assert!(!state.terminal_orchestrator_issues.contains(&parent_id));

    scheduler
        .workspace_mut()
        .cleanup_results
        .push_back(Err(FakeError {
            message: "cleanup remains retryable".to_owned(),
            category: None,
            retry_after: None,
        }));
    scheduler
        .acknowledge_terminal_capture(&[format!("COE-PARENT-{suffix}")], ts(3_600_210))
        .await
        .expect("capture should retain the completed controller generation");
    assert_eq!(
        scheduler.workspace().cleanup_target_requests,
        vec![LeaseResource {
            issue_id: IssueId::new(format!("child-{suffix}")).expect("child id"),
            repository_id: CanonicalRepositoryId::new(format!("github:repository:{suffix}"))
                .expect("repository id"),
            checkout_generation: format!("checkout-{suffix}"),
        }],
        "capture must select the completed controller's leased generation after scope changes"
    );
    let error = scheduler
        .replan_parent(&parent_id, ts(3_600_220))
        .await
        .expect_err("operator replan must preserve incomplete cleanup state");
    assert!(error.to_string().contains("subtree cleanup is incomplete"));
    let preserved: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(preserved.hierarchy[&parent_id].generation, 2);
    assert_eq!(
        preserved.parent_integrations[&parent_id].hierarchy_generation,
        1
    );
    assert_eq!(
        preserved.parent_integrations[&parent_id]
            .subtree_cleanup
            .as_ref()
            .expect("cleanup intent")
            .status,
        crate::opensymphony_orchestrator::ParentSubtreeCleanupStatus::Pending
    );
}

#[tokio::test]
async fn accepted_hierarchy_change_reopens_a_completed_parent_execution() {
    let suffix = "COMPLETED-REPLAN";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    enqueue_successful_parent_completion(&mut scheduler, suffix, 150);
    scheduler
        .tick(ts(150))
        .await
        .expect("parent integration should complete");
    assert!(matches!(
        scheduler.execution(&parent_id).expect("parent").state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::Completed,
            ..
        }
    ));

    let replacement_id = IssueId::new("replacement-completed-replan").expect("replacement id");
    let mut changed_parent = tracker_issue(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "In Progress",
        0,
    );
    changed_parent.sub_issues = vec![TrackerIssueRef {
        id: replacement_id.to_string(),
        identifier: "COE-REPLACEMENT-COMPLETED-REPLAN".to_owned(),
        title: Some("Replacement child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    scheduler.tracker_mut().active = vec![changed_parent];
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("changed frozen hierarchy should be blocked");
    let blocked_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    assert_eq!(
        blocked_state.hierarchy[&parent_id].blocked_reason,
        Some(crate::opensymphony_orchestrator::HierarchyBlockedReason::HierarchyChanged)
    );
    scheduler
        .replan_parent(&parent_id, ts(3_600_210))
        .await
        .expect("replan")
        .then_some(())
        .expect("changed hierarchy should be accepted");
    let replanned_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    assert!(
        replanned_state.hierarchy[&parent_id]
            .blocked_reason
            .is_none()
    );
    assert_ne!(
        replanned_state.parent_integrations[&parent_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Completed
    );
    assert_eq!(
        replanned_state.parent_integrations[&parent_id].hierarchy_generation,
        replanned_state.hierarchy[&parent_id].generation
    );
    assert_eq!(
        scheduler.execution(&parent_id).expect("parent").status(),
        SchedulerStatus::Unclaimed
    );
}

#[tokio::test]
async fn parent_release_restores_execution_and_controller_when_persistence_fails() {
    let suffix = "RELEASE-ROLLBACK";
    let (mut scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let before: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    let mut terminal = tracker_state_snapshot(
        parent_id.as_str(),
        &format!("COE-PARENT-{suffix}"),
        "Done",
        "completed",
        200,
    );
    terminal.is_parent = true;
    scheduler.tracker_mut().active.clear();
    scheduler
        .tracker_mut()
        .states
        .insert(parent_id.to_string(), terminal);
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .push_back(Err(FakeError {
            message: "injected release persistence failure".to_owned(),
            category: None,
            retry_after: None,
        }));

    scheduler
        .tick(ts(60_200))
        .await
        .expect_err("release must surface the durable controller write failure");

    assert_eq!(
        scheduler
            .execution(&parent_id)
            .expect("execution must be restored")
            .status(),
        SchedulerStatus::Running
    );
    let after: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("durable state");
    assert_eq!(
        after.parent_integrations[&parent_id],
        before.parent_integrations[&parent_id]
    );
    assert!(scheduler.workspace().cleaned.is_empty());
}

#[tokio::test]
async fn recovery_selects_only_the_controller_parent_generation() {
    let suffix = "RECOVERY-PARENT-GENERATION";
    let (scheduler, parent_id) = launched_parent_scheduler(suffix).await;
    let active_parent = scheduler.tracker().active[0].clone();
    let parent_targets = scheduler.workspace().parent_targets.clone();
    let durable_state = scheduler
        .workspace()
        .durable_state
        .clone()
        .expect("durable state");
    let generation = serde_json::from_value::<
        crate::opensymphony_orchestrator::DurableOrchestratorState,
    >(durable_state.clone())
    .expect("decode durable state")
    .parent_integrations[&parent_id]
        .hierarchy_generation;
    let recovery = |generation: u64| RecoveryRecord {
        issue: normalized_issue(
            parent_id.as_str(),
            &format!("COE-PARENT-{suffix}"),
            "In Progress",
        ),
        workspace: workspace_record(
            &format!("COE-PARENT-{suffix}"),
            &format!("/tmp/workspaces/parents/COE-PARENT-{suffix}/{generation}"),
        ),
        successful_run: false,
        cancelled_run: false,
        completed_run: false,
        had_in_flight_run: false,
        pending_retry: false,
        normal_retry_count: 0,
        retry_scheduled_at: None,
        retry_due_at: None,
        retry_reason: None,
        retry_error: None,
        harness_kind: None,
        interrupt_reason: None,
        recovered_run: None,
    };
    let current_path = recovery(generation).workspace.path;
    let recoveries = vec![recovery(generation), recovery(generation + 1)];
    let mut restarted = Scheduler::new(
        FakeTracker {
            active: vec![active_parent],
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(durable_state),
            recoveries,
            parent_targets,
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );

    restarted
        .tick(ts(200))
        .await
        .expect("scheduler recovery should select the durable controller generation");

    assert_eq!(
        restarted
            .execution(&parent_id)
            .and_then(|execution| execution.workspace())
            .map(|workspace| workspace.path.clone()),
        Some(current_path),
        "a newer unrelated parent root must not overwrite the controller's exact generation"
    );
}

#[tokio::test]
async fn legacy_in_flight_parent_migrates_controller_before_reattachment() {
    let (scheduler, parent_id) = launched_parent_scheduler("LEGACY-MIGRATION").await;
    let launch = scheduler.worker().launches[0].clone();
    let conversation = scheduler
        .execution(&parent_id)
        .and_then(|execution| execution.conversation())
        .cloned()
        .expect("parent conversation");
    let active = scheduler.tracker().active.clone();
    let parent_evidence = scheduler.tracker().parent_evidence.clone();
    let parent_targets = scheduler.workspace().parent_targets.clone();
    let mut durable_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    durable_state.parent_integrations.remove(&parent_id);

    let recovery = RecoveryRecord {
        issue: launch.issue.clone(),
        workspace: launch.workspace.clone(),
        successful_run: false,
        cancelled_run: false,
        completed_run: false,
        had_in_flight_run: true,
        pending_retry: false,
        normal_retry_count: 0,
        retry_scheduled_at: None,
        retry_due_at: None,
        retry_reason: None,
        retry_error: None,
        harness_kind: Some(launch.route.harness_kind.clone()),
        interrupt_reason: None,
        recovered_run: Some(RecoveredRun {
            worker_id: launch.run.worker_id.clone(),
            conversation: conversation.clone(),
            normal_retry_count: 0,
            repository_binding: launch.run.repository_binding.clone(),
        }),
    };
    let mut restarted = Scheduler::new(
        FakeTracker {
            active,
            parent_evidence,
            ..Default::default()
        },
        FakeWorkspace {
            recoveries: vec![recovery],
            durable_state: Some(serde_json::to_value(durable_state).expect("legacy state")),
            recovered_run_started_at: BTreeMap::from([(parent_id.clone(), ts(100))]),
            parent_targets,
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );

    restarted
        .tick(ts(200))
        .await
        .expect("legacy parent should migrate before reattachment");
    assert_eq!(restarted.worker().launches.len(), 1);
    assert_eq!(
        restarted.worker().launches[0]
            .expected_parent_conversation_id
            .as_deref(),
        Some(conversation.conversation_id.as_str())
    );
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(restarted.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    let controller = &state.parent_integrations[&parent_id];
    assert_eq!(
        controller.conversation_id.as_deref(),
        Some(conversation.conversation_id.as_str())
    );
    assert_eq!(controller.attempts.len(), 1);
}

#[tokio::test]
async fn recovered_parent_is_stopped_and_reinserted_when_attachment_persistence_fails() {
    let (scheduler, parent_id) = launched_parent_scheduler("RECOVERY-PERSIST-FAILURE").await;
    let launch = scheduler.worker().launches[0].clone();
    let conversation = scheduler
        .execution(&parent_id)
        .and_then(|execution| execution.conversation())
        .cloned()
        .expect("parent conversation");
    let recovery = RecoveryRecord {
        issue: launch.issue.clone(),
        workspace: launch.workspace.clone(),
        successful_run: false,
        cancelled_run: false,
        completed_run: false,
        had_in_flight_run: true,
        pending_retry: false,
        normal_retry_count: 0,
        retry_scheduled_at: None,
        retry_due_at: None,
        retry_reason: None,
        retry_error: None,
        harness_kind: Some(launch.route.harness_kind.clone()),
        interrupt_reason: None,
        recovered_run: Some(RecoveredRun {
            worker_id: launch.run.worker_id.clone(),
            conversation,
            normal_retry_count: 0,
            repository_binding: launch.run.repository_binding.clone(),
        }),
    };
    let mut restarted = Scheduler::new(
        FakeTracker {
            active: scheduler.tracker().active.clone(),
            parent_evidence: scheduler.tracker().parent_evidence.clone(),
            ..Default::default()
        },
        FakeWorkspace {
            recoveries: vec![recovery],
            durable_state: scheduler.workspace().durable_state.clone(),
            persist_durable_state_results: VecDeque::from([
                Ok(()),
                Ok(()),
                Ok(()),
                // Saving the launch before the worker is reattached.
                Ok(()),
                Err(FakeError {
                    message: "recovered attachment persistence failed".to_owned(),
                    category: None,
                    retry_after: None,
                }),
            ]),
            recovered_run_started_at: BTreeMap::from([(parent_id.clone(), ts(100))]),
            parent_targets: scheduler.workspace().parent_targets.clone(),
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );

    let error = restarted
        .tick(ts(200))
        .await
        .expect_err("failed recovered attachment persistence must surface");

    assert_eq!(restarted.worker().launches.len(), 1, "{error:?}");
    assert_eq!(restarted.worker().interrupts.len(), 1, "{error:?}");
    assert_eq!(restarted.worker().aborted.len(), 1);
    let execution = restarted
        .execution(&parent_id)
        .expect("the recovered execution must remain registered");
    assert!(matches!(
        execution.state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::TrackerInactive,
            ..
        }
    ));
    assert_eq!(
        execution
            .last_worker_outcome()
            .and_then(|outcome| outcome.error.as_deref()),
        Some("workspace backend failed: recovered attachment persistence failed")
    );
}

#[tokio::test]
async fn eligible_parent_dispatches_once_from_durable_claim_after_restart() {
    let child_id = IssueId::new("child-1").expect("child id should be valid");
    let child_identifier = IssueIdentifier::new("COE-1-child").expect("child identifier");
    let parent_id = IssueId::new("parent-1").expect("parent id should be valid");
    let mut parent = tracker_issue("parent-1", "COE-1", "In Progress", 0);
    parent.sub_issues = vec![TrackerIssueRef {
        id: child_id.to_string(),
        identifier: child_identifier.to_string(),
        title: Some("Child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let snapshot = HierarchySnapshot::new(&parent);
    let resource = LeaseResource {
        issue_id: child_id.clone(),
        repository_id: CanonicalRepositoryId::new("github:repo").expect("repository id"),
        checkout_generation: "checkout-1".to_owned(),
    };
    let mut durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
        hierarchy: BTreeMap::from([(parent_id.clone(), snapshot.clone())]),
        leases: vec![LeaseRecord {
            kind: LeaseKind::LeafWorker,
            resource: resource.clone(),
            owner: LeaseOwner::leaf_worker(&child_id),
            hierarchy_generation: snapshot.generation,
            acquired_at: 1,
            expires_at: None,
            released_at: None,
        }],
        ..Default::default()
    };
    let evidence = ParentEligibilityEvidence {
        hierarchy_generation: snapshot.generation,
        children: vec![ChildEligibilityEvidence {
            child_id: child_id.clone(),
            hierarchy_generation: snapshot.generation,
            orchestrator_terminal: true,
            provider_merge_confirmed: true,
            merge_required: true,
            merge_result_commit: Some("merge-commit".to_owned()),
            merge_result_commits: Vec::new(),
            merge_result_commits_by_repository: vec![RequiredMergeCommit {
                repository_id: Some(resource.repository_id.clone()),
                commit: "merge-commit".to_owned(),
            }],
            merge_repository_id: Some(resource.repository_id.clone()),
            merge_repository_ids: vec![resource.repository_id.clone()],
            provider_evidence_at: None,
            provider_evidence_by_issue: Vec::new(),
            resource: Some(resource.clone()),
            resources: Vec::new(),
            unresolved_failure: None,
        }],
    };
    // Provider terminal flags cannot substitute for scheduler-owned outcomes,
    // including when a canceled child no longer requires merge evidence.
    for merge_required in [true, false] {
        let mut forged_evidence = evidence.clone();
        forged_evidence.children[0].merge_required = merge_required;
        if !merge_required {
            let child = &mut forged_evidence.children[0];
            child.merge_result_commit = None;
            child.merge_result_commits_by_repository.clear();
            child.merge_repository_id = None;
            child.merge_repository_ids.clear();
            child.resource = None;
        }
        let mut scheduler = Scheduler::new(
            FakeTracker {
                active: vec![parent.clone()],
                parent_evidence: Some(forged_evidence),
                ..Default::default()
            },
            FakeWorkspace {
                durable_state: Some(
                    serde_json::to_value(&durable_state).expect("state should encode"),
                ),
                ..Default::default()
            },
            FakeWorker::default(),
            scheduler_config(),
        );
        scheduler.tick(ts(100)).await.expect("parent should defer");
        assert!(
            scheduler.worker().launches.is_empty(),
            "provider supplied terminal authority"
        );
    }
    durable_state
        .terminal_orchestrator_issues
        .insert(child_id.clone());
    // An old success receipt must not admit the parent while a reopened child
    // is unclaimed or already prepared in the same launch batch.
    for child_first in [true, false] {
        let mut reopened_child = tracker_issue("child-1", "COE-1-child", "In Progress", 0);
        reopened_child.parent_id = Some(parent_id.to_string());
        reopened_child.priority = Some(if child_first { 0 } else { 2 });
        let mut scheduler = Scheduler::new(
            FakeTracker {
                active: vec![parent.clone(), reopened_child],
                parent_evidence: Some(evidence.clone()),
                ..Default::default()
            },
            FakeWorkspace {
                durable_state: Some(serde_json::to_value(&durable_state).expect("state")),
                ..Default::default()
            },
            FakeWorker::default(),
            scheduler_config(),
        );
        scheduler
            .tick(ts(100))
            .await
            .expect("reopened child dispatch");
        assert_eq!(
            scheduler.worker().launches.len(),
            1,
            "old receipt admitted parent beside reopened child"
        );
        assert_eq!(scheduler.worker().launches[0].issue.id, child_id);
        let persisted: crate::opensymphony_orchestrator::DurableOrchestratorState =
            serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
                .expect("durable state");
        assert!(!persisted.terminal_orchestrator_issues.contains(&child_id));
    }
    let mut evidence = evidence;
    evidence.children[0].orchestrator_terminal = false;
    let tracker = FakeTracker {
        active: vec![parent.clone()],
        parent_evidence: Some(evidence.clone()),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        durable_state: Some(serde_json::to_value(&durable_state).expect("state should encode")),
        parent_targets: vec![crate::opensymphony_orchestrator::ParentRepositoryTarget {
            repository_id: resource.repository_id.clone(),
            checkout_handle: "checkout-repo".to_owned(),
            relative_path: PathBuf::from("repositories/repo"),
            target_branch: "develop".to_owned(),
            target_commit: "merge-commit".to_owned(),
            instruction_path: PathBuf::from("AGENTS.md"),
            instruction_hash: "instruction-repo".to_owned(),
            repair_policy: test_repair_policy(),
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    // A parent waits for its baseline too, and starts as soon as it is read.
    scheduler.workspace_mut().slow_fingerprint = Some("COE-1");
    for now in [50, 60] {
        scheduler.tick(ts(now)).await.expect("parent should wait");
        assert!(scheduler.worker().launches.is_empty());
    }
    scheduler.workspace_mut().slow_fingerprint = None;
    scheduler
        .drain_worker_updates(ts(70))
        .await
        .expect("baseline should settle");

    scheduler
        .tick(ts(100))
        .await
        .expect("eligible parent should dispatch");
    assert_eq!(scheduler.worker().launches.len(), 1);
    let parent_run = scheduler.worker().launches[0].run.clone();
    let persisted_after_launch: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(
            scheduler
                .workspace()
                .durable_state
                .clone()
                .expect("parent attempt state"),
        )
        .expect("parent attempt state should decode");
    assert_eq!(
        persisted_after_launch.parent_integrations[&parent_id].current_attempt_id(),
        Some("parent-attempt-1")
    );
    assert!(scheduler.workspace().persisted_durable_states.iter().any(|state| {
        serde_json::from_value::<crate::opensymphony_orchestrator::DurableOrchestratorState>(
            state.clone(),
        )
        .ok()
        .and_then(|state| {
            state
                .parent_integrations
                .get(&parent_id)?
                .attempts
                .first()
                .cloned()
        })
        .is_some_and(|attempt| attempt.conversation_id.is_none())
    }), "attempt intent must be durable before the worker launch receipt attaches a conversation");
    assert!(scheduler.workspace().persisted_durable_states.iter().any(|state| {
        serde_json::from_value::<crate::opensymphony_orchestrator::DurableOrchestratorState>(
            state.clone(),
        )
        .ok()
        .and_then(|state| state.hierarchy.get(&parent_id).cloned())
        .is_some_and(|snapshot| {
            snapshot.dispatch_intended()
                && snapshot.dispatch_required_merge_commits
                    == vec![RequiredMergeCommit {
                        repository_id: Some(resource.repository_id.clone()),
                        commit: "merge-commit".to_owned(),
                    }]
        })
    }));
    durable_state = serde_json::from_value(
        scheduler
            .workspace()
            .durable_state
            .clone()
            .expect("dispatch should persist durable state"),
    )
    .expect("durable state should decode");
    assert!(durable_state.hierarchy[&parent_id].dispatch_claimed());
    assert!(
        durable_state
            .leases
            .iter()
            .any(|lease| { lease.kind == LeaseKind::AncestorIntegration && lease.active() })
    );
    assert!(
        durable_state
            .leases
            .iter()
            .any(|lease| { lease.kind == LeaseKind::LeafWorker && lease.released_at.is_some() })
    );

    let mut failed_outcome = WorkerOutcomeRecord::from_run(
        &parent_run,
        WorkerOutcomeKind::Succeeded,
        ts(150),
        Some("worker claimed success despite failed verification".to_owned()),
        None,
    )
    .with_harness_stopped();
    failed_outcome.parent_verification = Some(parent_verification_evidence(
        parent_run.worker_id.as_str(),
        snapshot.generation,
        resource.repository_id.clone(),
        "merge-commit",
    ));
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: parent_run.worker_id.clone(),
            observed_at: ts(120),
            event_id: Some("command-final".to_owned()),
            event_kind: Some("codex.item/started".to_owned()),
            summary: Some("final verification started".to_owned()),
            payload: Some(serde_json::json!({
                "params": {
                    "startedAtMs": 120,
                    "item": {
                        "id": "command-final",
                        "type": "commandExecution",
                        "command": "cargo test --test integration"
                    }
                }
            })),
        });
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: parent_run.worker_id.clone(),
            observed_at: ts(140),
            event_id: Some("command-final".to_owned()),
            event_kind: Some("codex.item/completed".to_owned()),
            summary: Some("final verification failed".to_owned()),
            payload: Some(serde_json::json!({
                "params": {
                    "completedAtMs": 140,
                    "item": {
                        "id": "command-final",
                        "type": "commandExecution",
                        "command": "cargo test --test integration",
                        "exitCode": 1,
                        "aggregatedOutput": "integration test failed token=secret"
                    }
                }
            })),
        });
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: parent_run.worker_id.clone(),
            outcome: failed_outcome,
        });
    scheduler
        .workspace_mut()
        .persist_durable_state_results
        .push_back(Err(FakeError {
            message: "injected parent outcome persistence failure".to_owned(),
            category: None,
            retry_after: None,
        }));
    scheduler
        .tick(ts(150))
        .await
        .expect_err("parent outcome persistence failure must remain retryable");
    let durable_after_failed_write: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(
            scheduler
                .workspace()
                .durable_state
                .clone()
                .expect("pre-outcome controller remains durable"),
        )
        .expect("durable controller should decode");
    assert_eq!(
        durable_after_failed_write.parent_integrations[&parent_id].current_attempt_id(),
        Some("parent-attempt-1"),
        "failed persistence must retain the durable running attempt"
    );
    scheduler
        .tick(ts(151))
        .await
        .expect("pending parent outcome should persist on retry");
    durable_state = serde_json::from_value(
        scheduler
            .workspace()
            .durable_state
            .clone()
            .expect("parent outcome state"),
    )
    .expect("parent outcome state should decode");
    let controller = &durable_state.parent_integrations[&parent_id];
    assert_eq!(
        controller.attempts[0].status,
        crate::opensymphony_orchestrator::ParentAttemptStatus::Failed
    );
    assert_eq!(
        scheduler
            .executions()
            .get(&parent_id)
            .and_then(|execution| execution.retry())
            .and_then(|retry| retry.error.as_deref()),
        Some("parent success lacked matching orchestrator-owned command evidence"),
        "untrusted worker success is downgraded before scheduler retry classification"
    );
    assert_eq!(
        controller.state,
        crate::opensymphony_orchestrator::ParentIntegrationState::RefreshingRepositories
    );

    let tracker = FakeTracker {
        active: vec![parent],
        parent_evidence: Some(evidence),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        durable_state: Some(serde_json::to_value(&durable_state).expect("state should encode")),
        ..Default::default()
    };
    let mut restarted = Scheduler::new(
        tracker,
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );
    restarted
        .tick(ts(200))
        .await
        .expect("restart should respect the durable dispatch claim");
    assert!(restarted.worker().launches.is_empty());
}

#[tokio::test]
async fn failed_parent_turn_without_terminal_status_retains_conversation() {
    let (mut scheduler, parent_id) = launched_parent_scheduler("FAILED-NO-COMMAND").await;
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(150),
                Some("runner failed before the first command".to_owned()),
                None,
            ),
        });
    scheduler.tick(ts(150)).await.expect("record failed turn");

    let retry_due_at = scheduler.executions()[&parent_id]
        .retry()
        .expect("retry")
        .due_at;
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    let controller = &state.parent_integrations[&parent_id];
    assert_eq!(
        controller.attempts[0]
            .cleanup
            .as_ref()
            .map(|cleanup| cleanup.status),
        Some(crate::opensymphony_orchestrator::ParentCleanupStatus::Pending)
    );
    assert!(controller.attempts[0].harness_stopped_at.is_none());
    assert!(!controller.can_cancel_without_harness());
    assert_eq!(
        controller.state,
        crate::opensymphony_orchestrator::ParentIntegrationState::RefreshingRepositories
    );

    scheduler.tracker_mut().active.clear();
    scheduler.tracker_mut().terminal = vec![tracker_issue(
        parent_id.as_str(),
        "COE-PARENT-FAILED-NO-COMMAND",
        "Done",
        0,
    )];
    let retry_dispatch_at = retry_due_at.max(ts(3_600_100));
    scheduler
        .tick(retry_dispatch_at)
        .await
        .expect("terminal reconciliation retains an unacknowledged remote turn");
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert!(scheduler.execution(&parent_id).is_some());
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    assert_eq!(
        state.parent_integrations[&parent_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::RefreshingRepositories
    );
}

#[tokio::test]
async fn parent_outcomes_without_terminal_evidence_retain_ownership_without_rerunning() {
    for outcome_kind in [
        WorkerOutcomeKind::Failed,
        WorkerOutcomeKind::TimedOut,
        WorkerOutcomeKind::Stalled,
        WorkerOutcomeKind::Detached,
        WorkerOutcomeKind::CancelFailed,
    ] {
        let suffix = format!("INDETERMINATE-{outcome_kind:?}");
        let mut config = scheduler_config();
        config.max_retry_attempts = Some(0);
        let (mut scheduler, parent_id) =
            launched_parent_scheduler_with_config(&suffix, config).await;
        let first_run = scheduler.worker().launches[0].run.clone();
        scheduler
            .worker_mut()
            .updates
            .push_back(WorkerUpdate::Finished {
                worker_id: first_run.worker_id.clone(),
                outcome: WorkerOutcomeRecord::from_run(
                    &first_run,
                    outcome_kind,
                    ts(150),
                    Some("transport ended without terminal runtime evidence".to_owned()),
                    None,
                ),
            });

        scheduler.tick(ts(150)).await.expect("record outcome");
        let retry_due_at = scheduler.executions()[&parent_id]
            .retry()
            .expect("retained reconciliation retry")
            .due_at;
        let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
            serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
                .expect("decode state");
        let controller = &state.parent_integrations[&parent_id];
        assert!(controller.has_unreconciled_harness());
        assert_eq!(
            controller.state,
            crate::opensymphony_orchestrator::ParentIntegrationState::RefreshingRepositories
        );

        scheduler
            .tick(retry_due_at.max(ts(3_600_100)))
            .await
            .expect("unreconciled harness should remain fenced");
        assert_eq!(
            scheduler.worker().launches.len(),
            1,
            "an indeterminate conversation must not be duplicated"
        );
        assert!(scheduler.execution(&parent_id).is_some());
    }
}

#[tokio::test]
async fn active_parent_cancellation_is_retryable_on_the_same_conversation() {
    let (mut scheduler, parent_id) = launched_parent_scheduler("CANCELLED").await;
    let first_run = scheduler.worker().launches[0].run.clone();
    let conversation = scheduler
        .execution(&parent_id)
        .and_then(|execution| execution.conversation())
        .cloned()
        .expect("parent conversation");
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Cancelled,
                ts(150),
                Some("runtime cancelled the active turn".to_owned()),
                None,
            )
            .with_harness_stopped(),
        });
    scheduler.tick(ts(150)).await.expect("record cancellation");

    let retry = scheduler.executions()[&parent_id]
        .retry()
        .cloned()
        .expect("cancelled turn retry");
    assert_eq!(retry.reason, RetryReason::Cancelled);
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    assert_eq!(
        state.parent_integrations[&parent_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::RefreshingRepositories
    );

    let retry_dispatch_at = retry.due_at.max(ts(3_600_100));
    scheduler
        .worker_mut()
        .launch_results
        .push_back(Ok(WorkerLaunch {
            conversation: conversation.clone(),
            started_at: Some(retry_dispatch_at),
        }));
    scheduler
        .tick(retry_dispatch_at)
        .await
        .expect("retry cancelled parent turn");
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.worker().launches[1]
            .expected_parent_conversation_id
            .as_deref(),
        Some(conversation.conversation_id.as_str()),
        "the backend must reject a missing or different manifest before retry launch"
    );
}

#[tokio::test]
async fn reopened_completed_parent_resets_controller_without_scope_change() {
    let parent_id = IssueId::new("reopened-parent").expect("parent id");
    let child_id = IssueId::new("reopened-child").expect("child id");
    let mut parent = tracker_issue("reopened-parent", "COE-REOPENED", "In Progress", 0);
    parent.sub_issues = vec![TrackerIssueRef {
        id: child_id.to_string(),
        identifier: "COE-REOPENED-CHILD".to_owned(),
        title: None,
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let mut snapshot = HierarchySnapshot::new(&parent);
    snapshot.freeze().expect("freeze hierarchy");
    snapshot.mark_dispatched();
    let mut completed = crate::opensymphony_orchestrator::ParentIntegrationController::new(
        parent_id.clone(),
        snapshot.generation,
    )
    .expect("controller");
    completed.state = crate::opensymphony_orchestrator::ParentIntegrationState::Completed;
    completed.conversation_id = Some("old-parent-conversation".to_owned());
    let durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
        hierarchy: BTreeMap::from([(parent_id.clone(), snapshot)]),
        parent_integrations: BTreeMap::from([(parent_id.clone(), completed)]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        FakeTracker {
            active: vec![parent],
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&durable_state).expect("state")),
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    scheduler
        .tick(ts(100))
        .await
        .expect("reconcile reopened parent");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    let controller = &state.parent_integrations[&parent_id];
    assert_eq!(
        controller.state,
        crate::opensymphony_orchestrator::ParentIntegrationState::WaitingForChildren
    );
    assert!(controller.conversation_id.is_none());
    assert_eq!(controller.hierarchy_generation, 1);
}

#[tokio::test]
async fn hierarchy_reconciliation_preserves_reparented_leases_and_releases_terminal_roots() {
    let child_id = IssueId::new("child").expect("child");
    let mut old_parent = tracker_issue("old-parent", "COE-OLD", "In Progress", 0);
    old_parent.sub_issues = vec![TrackerIssueRef {
        id: child_id.to_string(),
        identifier: "COE-CHILD".to_owned(),
        title: None,
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    for reparented in [true, false] {
        let durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
            hierarchy: BTreeMap::from([(
                IssueId::new("old-parent").expect("parent"),
                HierarchySnapshot::new(&old_parent),
            )]),
            leases: vec![LeaseRecord {
                kind: LeaseKind::LeafWorker,
                resource: LeaseResource {
                    issue_id: child_id.clone(),
                    repository_id: CanonicalRepositoryId::new("github:repo").expect("repo"),
                    checkout_generation: "checkout-1".to_owned(),
                },
                owner: LeaseOwner::leaf_worker(&child_id),
                hierarchy_generation: 1,
                acquired_at: 1,
                expires_at: None,
                released_at: None,
            }],
            ..Default::default()
        };
        let mut tracker = FakeTracker::default();
        if reparented {
            let mut current_parent = old_parent.clone();
            current_parent.sub_issues.clear();
            let mut child = tracker_issue("child", "COE-CHILD", "Done", 0);
            child.parent_id = Some("new-parent".to_owned());
            tracker.active = vec![current_parent];
            tracker.terminal = vec![child];
        } else {
            let mut terminal_parent = old_parent.clone();
            terminal_parent.state = "Canceled".to_owned();
            terminal_parent.state_kind = TrackerIssueStateKind::Canceled;
            tracker.terminal = vec![terminal_parent];
            // A new active hierarchy must not short-circuit terminal reconciliation.
            let mut active_parent = tracker_issue("active-parent", "COE-ACTIVE", "In Progress", 0);
            active_parent.sub_issues = vec![TrackerIssueRef {
                id: "unrelated".to_owned(),
                identifier: "COE-UNRELATED".to_owned(),
                title: None,
                url: None,
                state: "In Progress".to_owned(),
                state_kind: TrackerIssueStateKind::Started,
            }];
            tracker.active = vec![active_parent];
        }
        let mut scheduler = Scheduler::new(
            tracker,
            FakeWorkspace {
                durable_state: Some(serde_json::to_value(&durable_state).expect("state")),
                ..Default::default()
            },
            FakeWorker::default(),
            scheduler_config(),
        );
        scheduler.tick(ts(100)).await.expect("reconcile hierarchy");
        let persisted: crate::opensymphony_orchestrator::DurableOrchestratorState =
            serde_json::from_value(
                scheduler
                    .workspace()
                    .durable_state
                    .clone()
                    .expect("persisted state"),
            )
            .expect("state");
        assert_eq!(
            persisted.leases.iter().any(LeaseRecord::active),
            reparented,
            "reparented={reparented}"
        );
    }
}

#[tokio::test]
async fn partial_hierarchy_refresh_defers_removal_until_full_reachability_is_known() {
    let child_id = IssueId::new("moved-child").expect("child");
    let parent_id = IssueId::new("old-parent").expect("parent");
    let mut parent = tracker_issue("old-parent", "COE-OLD", "In Progress", 0);
    parent.sub_issues = vec![TrackerIssueRef {
        id: child_id.to_string(),
        identifier: "COE-CHILD".to_owned(),
        title: None,
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
        hierarchy: BTreeMap::from([(parent_id.clone(), HierarchySnapshot::new(&parent))]),
        leases: vec![LeaseRecord {
            kind: LeaseKind::LeafWorker,
            resource: LeaseResource {
                issue_id: child_id.clone(),
                repository_id: CanonicalRepositoryId::new("github:repo").expect("repo"),
                checkout_generation: "checkout-1".to_owned(),
            },
            owner: LeaseOwner::leaf_worker(&child_id),
            hierarchy_generation: 1,
            acquired_at: 1,
            expires_at: None,
            released_at: None,
        }],
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        FakeTracker {
            active: vec![parent.clone()],
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(serde_json::to_value(&durable_state).expect("state")),
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    scheduler
        .tick(ts(100))
        .await
        .expect("initial full observation");
    parent.sub_issues.clear();
    scheduler.tracker_mut().active = vec![parent];
    let mut child = tracker_issue("moved-child", "COE-CHILD", "Done", 0);
    child.parent_id = Some("new-parent".to_owned());
    scheduler.tracker_mut().terminal = vec![child];
    scheduler.tick(ts(60_100)).await.expect("summary discovery");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode");
    assert!(
        state.leases.iter().any(LeaseRecord::active),
        "partial observation released a reparented lease"
    );
    assert_eq!(
        state.hierarchy[&parent_id].generation, 1,
        "partial scope must remain available for full reconciliation"
    );
    scheduler
        .tick(ts(60_200))
        .await
        .expect("prompt full refresh");
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode");
    assert!(state.leases.iter().any(LeaseRecord::active));
    assert!(
        state
            .hierarchy
            .get(&parent_id)
            .is_none_or(|snapshot| snapshot.required_child_edges.is_empty())
    );
    assert_eq!(scheduler.tracker().active_requests, 2);
}

#[tokio::test]
async fn recovered_run_boundary_survives_initial_state_persistence() {
    let issue_id = IssueId::new("recovered-boundary").expect("issue id should be valid");
    let run_started_at = ts(50);
    let recovered_workspace = workspace_record("COE-BOUNDARY", "/tmp/recovered/COE-BOUNDARY");
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("recovered-boundary", "COE-BOUNDARY", "In Progress"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        recovered_run_started_at: BTreeMap::from([(issue_id.clone(), run_started_at)]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        FakeTracker {
            active: vec![tracker_issue(
                "recovered-boundary",
                "COE-BOUNDARY",
                "In Progress",
                0,
            )],
            ..Default::default()
        },
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    scheduler
        .bootstrap(ts(100))
        .await
        .expect("recovery bootstrap should persist the recovered boundary");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState = serde_json::from_value(
        scheduler
            .workspace()
            .durable_state
            .clone()
            .expect("bootstrap should persist durable state"),
    )
    .expect("durable state should decode");
    assert_eq!(
        state.run_started_at_by_issue.get(&issue_id),
        Some(&run_started_at)
    );
}

#[tokio::test]
async fn terminal_recovery_prunes_run_boundary_after_cleanup() {
    let issue_id = IssueId::new("terminal-recovery").expect("issue id should be valid");
    let recovered_workspace = workspace_record("COE-TERMINAL", "/tmp/recovered/COE-TERMINAL");
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("terminal-recovery", "COE-TERMINAL", "Done"),
            workspace: recovered_workspace,
            successful_run: true,
            cancelled_run: false,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        recovered_run_started_at: BTreeMap::from([(issue_id.clone(), ts(50))]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        FakeTracker {
            terminal: vec![tracker_issue(
                "terminal-recovery",
                "COE-TERMINAL",
                "Done",
                0,
            )],
            ..Default::default()
        },
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    scheduler
        .bootstrap(ts(100))
        .await
        .expect("terminal recovery should complete cleanup");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState = serde_json::from_value(
        scheduler
            .workspace()
            .durable_state
            .clone()
            .expect("cleanup should persist pruned durable state"),
    )
    .expect("durable state should decode");
    assert!(!state.run_started_at_by_issue.contains_key(&issue_id));
}

#[tokio::test]
async fn terminal_recovery_does_not_trust_success_before_parent_controller_finalization() {
    let issue_id = IssueId::new("terminal-parent-recovery").expect("issue id");
    let recovered_worker_id = WorkerId::new("worker-terminal-parent-recovery").expect("worker id");
    let repository_id = CanonicalRepositoryId::new("github:parent-recovery").expect("repo");
    let child_id = IssueId::new("terminal-parent-child").expect("child id");
    let mut terminal_parent =
        tracker_issue("terminal-parent-recovery", "COE-PARENT-TERMINAL", "Done", 0);
    terminal_parent.sub_issues = vec![TrackerIssueRef {
        id: child_id.to_string(),
        identifier: "COE-PARENT-CHILD".to_owned(),
        title: None,
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let mut hierarchy = HierarchySnapshot::new(&terminal_parent);
    hierarchy.mark_dispatched();
    let recovered_workspace =
        workspace_record("COE-PARENT-TERMINAL", "/tmp/recovered/COE-PARENT-TERMINAL");
    let mut controller =
        crate::opensymphony_orchestrator::ParentIntegrationController::new(issue_id.clone(), 1)
            .expect("controller");
    controller
        .admit("hierarchy:1", ts(1))
        .expect("admit parent");
    controller
        .record_workspace_prepared(
            [crate::opensymphony_orchestrator::ParentRepositoryTarget {
                repository_id: repository_id.clone(),
                checkout_handle: "checkout-parent".to_owned(),
                relative_path: PathBuf::from("repositories/parent"),
                target_branch: "develop".to_owned(),
                target_commit: "target-parent".to_owned(),
                instruction_path: PathBuf::from("AGENTS.md"),
                instruction_hash: "instruction-parent".to_owned(),
                repair_policy: test_repair_policy(),
            }],
            "targets:1",
            ts(2),
        )
        .expect("prepare parent");
    let attempt = controller
        .start_attempt(
            "parent integration",
            "attempt:1",
            crate::opensymphony_orchestrator::ParentAttemptRoot::ParentRoot,
            "conversation-parent",
            100,
            "targets:1",
            ts(3),
        )
        .expect("attempt");
    controller
        .finish_attempt(
            &attempt,
            crate::opensymphony_orchestrator::ParentAttemptStatus::Passed,
            Some(0),
            crate::opensymphony_orchestrator::ParentCleanupReceipt {
                status: crate::opensymphony_orchestrator::ParentCleanupStatus::Succeeded,
                occurred_at: ts(4),
                detail: None,
            },
            ts(4),
        )
        .expect("attempt receipt");
    assert_ne!(
        controller.state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Completed
    );
    let durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
        hierarchy: BTreeMap::from([(issue_id.clone(), hierarchy)]),
        leases: vec![LeaseRecord {
            kind: LeaseKind::AncestorIntegration,
            resource: LeaseResource {
                issue_id: child_id,
                repository_id,
                checkout_generation: "checkout-parent".to_owned(),
            },
            owner: LeaseOwner::ancestor(&issue_id),
            hierarchy_generation: 1,
            acquired_at: 1,
            expires_at: None,
            released_at: None,
        }],
        parent_integrations: BTreeMap::from([(issue_id.clone(), controller)]),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        durable_state: Some(serde_json::to_value(&durable_state).expect("state")),
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("terminal-parent-recovery", "COE-PARENT-TERMINAL", "Done"),
            workspace: recovered_workspace,
            successful_run: true,
            cancelled_run: false,
            completed_run: true,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 18,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 18,
                repository_binding: None,
            }),
        }],
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        FakeTracker {
            terminal: vec![terminal_parent.clone()],
            ..Default::default()
        },
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    scheduler.bootstrap(ts(100)).await.expect("recovery");

    let state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("decode state");
    assert!(!state.terminal_orchestrator_issues.contains(&issue_id));
    assert!(state.leases.iter().any(LeaseRecord::active));
    assert!(
        state.parent_integrations.contains_key(&issue_id),
        "unfinalized controller was discarded: {state:?}"
    );
    assert_ne!(
        state.parent_integrations[&issue_id].state,
        crate::opensymphony_orchestrator::ParentIntegrationState::Completed
    );
    assert!(
        scheduler.workspace().cleaned.is_empty(),
        "unfinalized parent workspace was cleaned: {:?}",
        scheduler.workspace().cleaned
    );
    assert_eq!(
        scheduler.executions()[&issue_id].status(),
        SchedulerStatus::Released
    );

    let mut missing_controller_state = state;
    missing_controller_state.parent_integrations.clear();
    let mut missing_controller_scheduler = Scheduler::new(
        FakeTracker {
            terminal: vec![terminal_parent],
            ..Default::default()
        },
        FakeWorkspace {
            durable_state: Some(
                serde_json::to_value(&missing_controller_state).expect("missing-controller state"),
            ),
            recoveries: vec![RecoveryRecord {
                issue: normalized_issue("terminal-parent-recovery", "COE-PARENT-TERMINAL", "Done"),
                workspace: workspace_record(
                    "COE-PARENT-TERMINAL",
                    "/tmp/recovered/COE-PARENT-TERMINAL",
                ),
                successful_run: true,
                cancelled_run: false,
                completed_run: true,
                had_in_flight_run: false,
                pending_retry: false,
                normal_retry_count: 0,
                retry_scheduled_at: None,
                retry_due_at: None,
                retry_reason: None,
                retry_error: None,
                harness_kind: None,
                interrupt_reason: None,
                recovered_run: None,
            }],
            ..Default::default()
        },
        FakeWorker::default(),
        scheduler_config(),
    );
    missing_controller_scheduler
        .bootstrap(ts(101))
        .await
        .expect("missing parent controller remains fenced");
    let missing_controller_state: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(
            missing_controller_scheduler
                .workspace()
                .durable_state
                .clone()
                .expect("missing-controller durable state"),
        )
        .expect("decode missing-controller state");
    assert!(
        !missing_controller_state
            .terminal_orchestrator_issues
            .contains(&issue_id)
    );
    assert!(
        missing_controller_state
            .leases
            .iter()
            .any(LeaseRecord::active)
    );
    assert!(missing_controller_scheduler.workspace().cleaned.is_empty());
}

#[tokio::test]
async fn active_ancestor_fence_is_checked_before_nested_parent_eligibility() {
    let root_id = IssueId::new("root-fence").expect("root id");
    let nested_id = IssueId::new("nested-fence").expect("nested id");
    let canceled_child_id = IssueId::new("canceled-fence").expect("child id");
    let mut root = tracker_issue("root-fence", "COE-FENCE-ROOT", "In Progress", 0);
    root.sub_issues = vec![TrackerIssueRef {
        id: nested_id.to_string(),
        identifier: "COE-FENCE-NESTED".to_owned(),
        title: Some("Nested parent".to_owned()),
        url: None,
        state: "In Progress".to_owned(),
        state_kind: TrackerIssueStateKind::Started,
    }];
    let mut nested = tracker_issue("nested-fence", "COE-FENCE-NESTED", "In Progress", 1);
    nested.parent_id = Some(root_id.to_string());
    nested.sub_issues = vec![TrackerIssueRef {
        id: canceled_child_id.to_string(),
        identifier: "COE-FENCE-CANCELED".to_owned(),
        title: Some("Canceled child".to_owned()),
        url: None,
        state: "Canceled".to_owned(),
        state_kind: TrackerIssueStateKind::Canceled,
    }];

    let mut root_snapshot = HierarchySnapshot::new(&root);
    root_snapshot.mark_dispatched();
    let nested_snapshot = HierarchySnapshot::new(&nested);
    let resource = LeaseResource {
        issue_id: nested_id.clone(),
        repository_id: CanonicalRepositoryId::new("github:fence-repo").expect("repository id"),
        checkout_generation: "checkout-fence".to_owned(),
    };
    let durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
        hierarchy: BTreeMap::from([
            (root_id.clone(), root_snapshot),
            (nested_id.clone(), nested_snapshot.clone()),
        ]),
        leases: vec![LeaseRecord {
            kind: LeaseKind::AncestorIntegration,
            resource,
            owner: LeaseOwner::ancestor(&root_id),
            hierarchy_generation: 1,
            acquired_at: 1,
            expires_at: None,
            released_at: None,
        }],
        ..Default::default()
    };
    let tracker = FakeTracker {
        active: vec![root, nested],
        parent_evidence: Some(ParentEligibilityEvidence {
            hierarchy_generation: nested_snapshot.generation,
            children: Vec::new(),
        }),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        durable_state: Some(serde_json::to_value(&durable_state).expect("state should encode")),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        tracker,
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    scheduler
        .tick(ts(100))
        .await
        .expect("ancestor fence should defer nested parent");

    assert!(scheduler.worker().launches.is_empty());
    let persisted =
        serde_json::from_value::<crate::opensymphony_orchestrator::DurableOrchestratorState>(
            scheduler
                .workspace()
                .durable_state
                .clone()
                .expect("state should remain durable"),
        )
        .expect("state should decode");
    assert!(!persisted.hierarchy[&nested_id].dispatch_intended());
    assert!(
        !persisted
            .leases
            .iter()
            .any(|lease| { lease.active() && lease.owner == LeaseOwner::ancestor(&nested_id) })
    );
}

#[tokio::test]
async fn replan_parent_clears_durable_hierarchy_changed_block_without_releasing_leases() {
    let parent_id = IssueId::new("parent-replan").expect("parent id");
    let mut parent = tracker_issue("parent-replan", "COE-REPLAN", "In Progress", 0);
    parent.sub_issues = vec![TrackerIssueRef {
        id: "child-a".to_owned(),
        identifier: "COE-CHILD".to_owned(),
        title: Some("Child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let mut snapshot = HierarchySnapshot::new(&parent);
    snapshot.freeze().expect("snapshot should freeze");
    snapshot.reconcile(&[TrackerIssueRef {
        id: "child-b".to_owned(),
        identifier: "COE-CHILD-2".to_owned(),
        title: Some("Replacement child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    }]);
    let retained_lease = LeaseRecord {
        kind: LeaseKind::AncestorIntegration,
        resource: LeaseResource {
            issue_id: IssueId::new("child-a").expect("child id"),
            repository_id: CanonicalRepositoryId::new("github:repo").expect("repository id"),
            checkout_generation: "checkout-1".to_owned(),
        },
        owner: LeaseOwner::ancestor(&parent_id),
        hierarchy_generation: 2,
        acquired_at: 1,
        expires_at: None,
        released_at: None,
    };
    let durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
        hierarchy: BTreeMap::from([(parent_id.clone(), snapshot)]),
        leases: vec![retained_lease.clone()],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        durable_state: Some(serde_json::to_value(&durable_state).expect("state should encode")),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        FakeTracker::default(),
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    assert!(
        scheduler
            .replan_parent(&parent_id, ts(100))
            .await
            .expect("replan should persist")
    );
    let state: crate::opensymphony_orchestrator::DurableOrchestratorState = serde_json::from_value(
        scheduler
            .workspace()
            .durable_state
            .clone()
            .expect("replanned state should persist"),
    )
    .expect("state should decode");
    assert_eq!(state.hierarchy[&parent_id].generation, 2);
    assert!(!state.hierarchy[&parent_id].frozen);
    assert!(state.hierarchy[&parent_id].blocked_reason.is_none());
    assert_eq!(state.leases, vec![retained_lease]);
}

#[tokio::test]
async fn replan_parent_target_preserves_tracker_failures_for_retry() {
    let tracker = FakeTracker {
        detail_errors: VecDeque::from([FakeError::rate_limited(Duration::from_secs(5))]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        tracker,
        FakeWorkspace::default(),
        FakeWorker::default(),
        scheduler_config(),
    );

    let result = scheduler
        .replan_parent_target("COE-REPLAN", 1, ts(100))
        .await;
    assert!(matches!(
        result,
        Err(crate::opensymphony_orchestrator::SchedulerError::Tracker { detail })
            if detail == "rate limited"
    ));
}

#[tokio::test]
async fn replan_parent_target_restores_hierarchy_when_persistence_fails() {
    let parent_id = IssueId::new("parent-replan").expect("parent id");
    let child_a = TrackerIssueRef {
        id: "child-a".to_owned(),
        identifier: "COE-CHILD".to_owned(),
        title: Some("Child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    };
    let child_b = TrackerIssueRef {
        id: "child-b".to_owned(),
        identifier: "COE-CHILD-2".to_owned(),
        title: Some("Replacement child".to_owned()),
        url: None,
        state: "Done".to_owned(),
        state_kind: TrackerIssueStateKind::Completed,
    };
    let mut durable_parent = tracker_issue("parent-replan", "COE-REPLAN", "In Progress", 0);
    durable_parent.sub_issues = vec![child_a.clone()];
    let mut snapshot = HierarchySnapshot::new(&durable_parent);
    snapshot.freeze().expect("snapshot should freeze");
    snapshot.reconcile(std::slice::from_ref(&child_b));
    let durable_state = crate::opensymphony_orchestrator::DurableOrchestratorState {
        hierarchy: BTreeMap::from([(parent_id, snapshot)]),
        leases: vec![LeaseRecord {
            kind: LeaseKind::LeafWorker,
            resource: LeaseResource {
                issue_id: IssueId::new("child-b").expect("child b"),
                repository_id: CanonicalRepositoryId::new("github:repo").expect("repo"),
                checkout_generation: "checkout-1".to_owned(),
            },
            owner: LeaseOwner::leaf_worker(&IssueId::new("child-b").expect("child b")),
            hierarchy_generation: 2,
            acquired_at: 1,
            expires_at: None,
            released_at: None,
        }],
        ..Default::default()
    };
    let current_parent = durable_parent;
    let mut moved_child = tracker_issue("child-b", "COE-CHILD-2", "Done", 0);
    moved_child.parent_id = Some("new-parent".to_owned());
    let tracker = FakeTracker {
        terminal: vec![moved_child],
        detail_issues: Some(vec![current_parent]),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        durable_state: Some(serde_json::to_value(&durable_state).expect("state should encode")),
        persist_durable_state_results: VecDeque::from([Err(FakeError {
            message: "hierarchy state write failed".to_owned(),
            category: None,
            retry_after: None,
        })]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        tracker,
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    scheduler
        .tracker_mut()
        .candidate_errors
        .push_back(FakeError::rate_limited(Duration::from_secs(1)));
    assert!(
        matches!(
            scheduler
                .replan_parent_target("COE-REPLAN", 2, ts(99))
                .await,
            Err(crate::opensymphony_orchestrator::SchedulerError::Tracker { .. })
        ),
        "transient refresh failures must retain the action for retry"
    );
    assert!(scheduler.workspace().persisted_durable_states.is_empty());

    let result = scheduler
        .replan_parent_target("COE-REPLAN", 2, ts(100))
        .await;
    assert!(matches!(
        result,
        Err(crate::opensymphony_orchestrator::SchedulerError::Workspace { detail })
            if detail == "hierarchy state write failed"
    ));
    assert_eq!(scheduler.workspace().persisted_durable_states.len(), 0);

    assert!(
        !scheduler
            .replan_parent_target("COE-REPLAN", 3, ts(101))
            .await
            .expect("retry should reject the unpersisted generation")
    );
    assert_eq!(scheduler.workspace().persisted_durable_states.len(), 0);
    assert!(
        !scheduler
            .replan_parent_target("COE-REPLAN", 2, ts(102))
            .await
            .expect("changed scope rejects stale replan")
    );
    let persisted: crate::opensymphony_orchestrator::DurableOrchestratorState =
        serde_json::from_value(scheduler.workspace().durable_state.clone().expect("state"))
            .expect("state");
    assert!(
        persisted.leases.iter().any(LeaseRecord::active),
        "rejected replan released a reparented lease"
    );
}

#[tokio::test]
async fn replan_parent_target_rejects_a_disappeared_issue_without_aborting_dispatch() {
    let tracker = FakeTracker {
        detail_errors: VecDeque::from([FakeError::not_found()]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        tracker,
        FakeWorkspace::default(),
        FakeWorker::default(),
        scheduler_config(),
    );

    assert!(
        !scheduler
            .replan_parent_target("COE-MISSING", 1, ts(100))
            .await
            .expect("missing replan targets are recorded as rejected outcomes")
    );
}

#[tokio::test]
async fn launch_failure_persists_retry_metadata_before_returning_error() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-267", "COE-267", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        persist_retry_pending_results: VecDeque::from([Err(FakeError {
            message: "launch retry marker write failed".to_string(),
            category: None,
            retry_after: None,
        })]),
        ..Default::default()
    };
    let worker = FakeWorker {
        launch_results: VecDeque::from([Err(FakeError {
            message: "worker launch failed".to_string(),
            category: None,
            retry_after: None,
        })]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    assert!(scheduler.tick(ts(100)).await.is_err());
    let issue_id = IssueId::new("lin-267").expect("issue id should be valid");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("launch failure retry should remain tracked")
            .status(),
        SchedulerStatus::RetryQueued
    );
    assert_eq!(scheduler.workspace().persisted_retry_pending, 0);

    scheduler
        .tick(ts(200))
        .await
        .expect("launch retry marker should be retried");
    assert_eq!(scheduler.workspace().persisted_retry_pending, 1);
}

#[tokio::test]
async fn rate_limit_cooldown_skips_linear_reads_but_keeps_worker_updates_flowing() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-500", "COE-500", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should dispatch");

    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .tracker_mut()
        .state_errors
        .push_back(FakeError::rate_limited(Duration::from_secs(60)));
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::TokenUsageUpdate {
            worker_id: first_run.worker_id.clone(),
            input_tokens: 10,
            output_tokens: 20,
            cache_read_tokens: 5,
            total_tokens: 35,
        });

    let blocked_snapshot = scheduler
        .tick(ts(30_100))
        .await
        .expect("rate-limited state refresh should not fail the tick");

    assert_eq!(
        blocked_snapshot.daemon.health,
        crate::opensymphony_domain::HealthStatus::Degraded
    );
    assert_eq!(scheduler.tracker().state_requests.len(), 1);
    let execution = scheduler
        .execution(&IssueId::new("lin-500").expect("issue id should be valid"))
        .expect("execution should still exist");
    assert_eq!(
        execution
            .conversation()
            .expect("conversation metadata should exist")
            .total_tokens,
        35
    );

    let active_requests = scheduler.tracker().active_requests;
    let summary_requests = scheduler.tracker().summary_requests;
    let terminal_requests = scheduler.tracker().terminal_requests;
    let detail_requests = scheduler.tracker().detail_requests.len();
    let state_requests = scheduler.tracker().state_requests.len();

    let still_blocked = scheduler
        .tick(ts(35_100))
        .await
        .expect("cooldown should skip Linear reads");

    assert_eq!(
        still_blocked.daemon.health,
        crate::opensymphony_domain::HealthStatus::Degraded
    );
    assert_eq!(scheduler.tracker().active_requests, active_requests);
    assert_eq!(scheduler.tracker().summary_requests, summary_requests);
    assert_eq!(scheduler.tracker().terminal_requests, terminal_requests);
    assert_eq!(scheduler.tracker().detail_requests.len(), detail_requests);
    assert_eq!(scheduler.tracker().state_requests.len(), state_requests);
}

#[tokio::test]
async fn rate_limited_running_state_read_retries_after_cooldown() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-505", "COE-505", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should dispatch");
    scheduler
        .tracker_mut()
        .state_errors
        .push_back(FakeError::rate_limited(Duration::from_secs(1)));

    scheduler
        .tick(ts(30_100))
        .await
        .expect("rate-limited state refresh should not fail the tick");
    assert_eq!(scheduler.tracker().state_requests.len(), 1);

    scheduler
        .tick(ts(31_100))
        .await
        .expect("state refresh should retry immediately after cooldown");
    assert_eq!(scheduler.tracker().state_requests.len(), 2);
}

#[tokio::test]
async fn rate_limited_terminal_read_retries_after_cooldown() {
    let tracker = FakeTracker::default();
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should succeed");
    scheduler
        .tracker_mut()
        .terminal_errors
        .push_back(FakeError::rate_limited(Duration::from_secs(1)));

    scheduler
        .tick(ts(300_100))
        .await
        .expect("rate-limited terminal refresh should not fail the tick");
    assert_eq!(scheduler.tracker().terminal_requests, 2);

    scheduler
        .tick(ts(301_100))
        .await
        .expect("terminal refresh should retry immediately after cooldown");
    assert_eq!(scheduler.tracker().terminal_requests, 3);
}

#[tokio::test]
async fn rate_limited_dispatch_discovery_retries_after_cooldown() {
    let tracker = FakeTracker::default();
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should succeed");
    scheduler
        .tracker_mut()
        .summary_errors
        .push_back(FakeError::rate_limited(Duration::from_secs(1)));

    scheduler
        .tick(ts(60_100))
        .await
        .expect("rate-limited dispatch discovery should not fail the tick");
    assert_eq!(scheduler.tracker().summary_requests, 1);

    scheduler
        .tick(ts(61_100))
        .await
        .expect("dispatch discovery should retry immediately after cooldown");
    assert_eq!(scheduler.tracker().summary_requests, 2);
}

#[tokio::test]
async fn dispatch_discovery_uses_sixty_second_cadence_and_selected_detail_reads() {
    let tracker = FakeTracker::default();
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    config.max_concurrent_agents = 2;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should succeed");

    assert_eq!(scheduler.tracker().active_requests, 1);
    assert_eq!(scheduler.tracker().summary_requests, 0);
    assert!(scheduler.tracker().detail_requests.is_empty());

    scheduler.tracker_mut().active = vec![
        tracker_issue("lin-501", "COE-501", "In Progress", 0),
        tracker_issue("lin-502", "COE-502", "In Progress", 1),
    ];

    scheduler
        .tick(ts(5_100))
        .await
        .expect("five-second tick should avoid Linear discovery");
    assert_eq!(scheduler.tracker().summary_requests, 0);
    assert!(scheduler.tracker().detail_requests.is_empty());
    assert!(scheduler.worker().launches.is_empty());

    scheduler
        .tick(ts(60_100))
        .await
        .expect("sixty-second dispatch discovery should run");

    assert_eq!(scheduler.tracker().summary_requests, 1);
    assert_eq!(
        scheduler.tracker().detail_requests,
        vec![vec!["COE-501".to_string(), "COE-502".to_string()]]
    );
    assert_eq!(scheduler.worker().launches.len(), 2);

    scheduler
        .tick(ts(65_100))
        .await
        .expect("next five-second tick should avoid another discovery");
    assert_eq!(scheduler.tracker().summary_requests, 1);

    scheduler
        .tick(ts(3_600_100))
        .await
        .expect("hourly full detail refresh should run");
    assert_eq!(scheduler.tracker().active_requests, 2);
}

#[tokio::test]
async fn dispatch_discovery_skips_blocked_bindings_when_filling_capacity() {
    let tracker = FakeTracker::default();
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_concurrent_agents = 1;
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should succeed");

    let mut blocked = tracker_issue(
        "lin-repo-discovery-blocked",
        "COE-548-BLOCKED",
        "In Progress",
        0,
    );
    blocked.priority = Some(1);
    blocked.project_id = Some("project-id".to_string());
    blocked.labels = vec!["repo:missing".to_string()];
    let mut valid = tracker_issue(
        "lin-repo-discovery-valid",
        "COE-548-VALID",
        "In Progress",
        1,
    );
    valid.priority = Some(2);
    valid.project_id = Some("project-id".to_string());
    valid.labels = vec!["repo:one".to_string()];
    scheduler.tracker_mut().active = vec![blocked, valid];

    scheduler
        .tick(ts(60_100))
        .await
        .expect("blocked discovery candidate should not consume capacity");

    assert_eq!(
        scheduler.tracker().detail_requests,
        vec![
            vec!["COE-548-BLOCKED".to_string()],
            vec!["COE-548-VALID".to_string()],
        ]
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.worker().launches[0].issue.identifier.as_str(),
        "COE-548-VALID"
    );
}

#[tokio::test]
async fn running_state_polling_uses_lightweight_state_refresh_interval() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-502", "COE-502", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    config.active_states.push("Human Review".to_string());
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should dispatch");
    scheduler.tracker_mut().states.insert(
        "lin-502".to_string(),
        tracker_state_snapshot("lin-502", "COE-502", "Human Review", "started", 30_000),
    );

    scheduler
        .tick(ts(5_100))
        .await
        .expect("five-second tick should avoid state refresh");
    assert!(scheduler.tracker().state_requests.is_empty());

    scheduler
        .tick(ts(30_100))
        .await
        .expect("thirty-second tick should refresh running state");

    assert_eq!(scheduler.tracker().active_requests, 1);
    assert_eq!(scheduler.tracker().terminal_requests, 1);
    assert_eq!(scheduler.tracker().summary_requests, 0);
    assert_eq!(
        scheduler.tracker().state_requests,
        vec![vec!["lin-502".to_string()]]
    );
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-502").expect("issue id should be valid"))
            .expect("execution should exist")
            .issue()
            .state
            .name,
        "Human Review"
    );
}

#[tokio::test]
async fn running_state_polling_reconciles_repository_binding_changes() {
    let mut issue = tracker_issue("lin-repo-poll", "COE-548-POLL", "In Progress", 0);
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial binding should launch");
    let old_binding = scheduler.worker().launches[0]
        .run
        .repository_binding
        .clone()
        .expect("initial run should carry its binding");
    let mut refreshed = tracker_state_snapshot(
        "lin-repo-poll",
        "COE-548-POLL",
        "In Progress",
        "started",
        30_000,
    );
    refreshed.labels = vec!["repo:two".to_string()];
    scheduler
        .tracker_mut()
        .states
        .insert("lin-repo-poll".to_string(), refreshed);

    scheduler
        .tick(ts(30_100))
        .await
        .expect("frequent running refresh should reconcile binding changes");

    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.worker().aborted[0].1,
        WorkerAbortReason::BindingSuperseded
    );
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_ne!(
        scheduler.worker().launches[1]
            .run
            .repository_binding
            .as_ref()
            .expect("replacement run should carry its binding")
            .repository
            .id,
        old_binding.repository.id
    );
}

#[tokio::test]
async fn operator_cancel_interrupts_active_worker_once() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-493", "COE-493", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: true,
            detail: Some("operator cancel acknowledged".to_string()),
            timed_out: false,
        }));
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should dispatch active worker");

    assert!(
        scheduler
            .interrupt_operator_cancel("COE-493", ts(200))
            .await
            .expect("operator cancel should be handled")
    );

    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert_eq!(
        scheduler.worker().interrupts[0].reason,
        HarnessInterruptReason::OperatorCancel
    );
    let execution = scheduler
        .execution(&IssueId::new("lin-493").expect("issue id should be valid"))
        .expect("execution should still be tracked");
    let interrupt = execution.interrupt().expect("interrupt should be recorded");
    assert_eq!(interrupt.status, HarnessInterruptStatus::Acknowledged);
    assert_eq!(
        interrupt.command.reason,
        HarnessInterruptReason::OperatorCancel
    );
    assert!(
        execution
            .conversation()
            .expect("conversation should remain attached")
            .recent_activity
            .iter()
            .any(|event| event.summary.contains("operator_cancel"))
    );
    let activity_ids: Vec<_> = execution
        .conversation()
        .expect("conversation should remain attached")
        .recent_activity
        .iter()
        .map(|event| event.event_id.as_str())
        .collect();
    assert!(
        activity_ids
            .iter()
            .any(|event_id| event_id.starts_with("operator_cancel-interrupt-acknowledged-")),
        "operator cancel acknowledgement should use a reason-specific event id; activity IDs: {activity_ids:?}"
    );

    scheduler
        .interrupt_operator_cancel("COE-493", ts(300))
        .await
        .expect("repeated operator cancel should be idempotent");
    assert_eq!(scheduler.worker().interrupts.len(), 1);
}

#[tokio::test]
async fn acknowledged_operator_cancel_releases_without_retrying_cancelled_run() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-505", "COE-505", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: true,
            detail: Some("operator cancel acknowledged".to_string()),
            timed_out: false,
        }));
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should dispatch active worker");
    let first_run = scheduler.worker().launches[0].run.clone();

    assert!(
        scheduler
            .interrupt_operator_cancel("COE-505", ts(200))
            .await
            .expect("operator cancel should be handled")
    );
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Cancelled,
                ts(300),
                Some("Codex turn interrupted by operator cancel".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(300))
        .await
        .expect("cancelled worker should release without retry");
    let execution = scheduler
        .execution(&IssueId::new("lin-505").expect("issue id should be valid"))
        .expect("execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::Released);
    assert!(execution.retry().is_none());
    match execution.state() {
        crate::opensymphony_orchestrator::SchedulerState::Released { reason, .. } => {
            assert_eq!(*reason, ReleaseReason::Cancelled);
        }
        other => panic!("expected released state, got {other:?}"),
    }

    scheduler
        .tick(ts(1_300))
        .await
        .expect("active tracker refresh should not restart an operator-cancelled run");
    assert_eq!(scheduler.worker().launches.len(), 1);
}

#[tokio::test]
async fn acknowledged_operator_cancel_releases_without_retrying_completed_run() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-506", "COE-506", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: true,
            detail: Some("operator cancel acknowledged".to_string()),
            timed_out: false,
        }));
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should dispatch active worker");
    let first_run = scheduler.worker().launches[0].run.clone();

    assert!(
        scheduler
            .interrupt_operator_cancel("COE-506", ts(200))
            .await
            .expect("operator cancel should be handled")
    );
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Succeeded,
                ts(300),
                Some("Codex turn completed after operator cancel acknowledgement".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(300))
        .await
        .expect("completed worker after acknowledged cancel should release without retry");
    let execution = scheduler
        .execution(&IssueId::new("lin-506").expect("issue id should be valid"))
        .expect("execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::Released);
    assert!(execution.retry().is_none());
    match execution.state() {
        crate::opensymphony_orchestrator::SchedulerState::Released { reason, .. } => {
            assert_eq!(*reason, ReleaseReason::Cancelled);
        }
        other => panic!("expected released state, got {other:?}"),
    }

    scheduler
        .tick(ts(1_300))
        .await
        .expect("active tracker refresh should not restart an operator-cancelled run");
    assert_eq!(scheduler.worker().launches.len(), 1);
}

#[tokio::test]
async fn timed_out_operator_cancel_releases_late_cancelled_run_without_retry() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-507", "COE-507", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: false,
            detail: Some("operator cancel acknowledgement timed out".to_string()),
            timed_out: true,
        }));
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should dispatch active worker");
    let first_run = scheduler.worker().launches[0].run.clone();

    assert!(
        scheduler
            .interrupt_operator_cancel("COE-507", ts(200))
            .await
            .expect("operator cancel should be handled")
    );
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-507").expect("issue id should be valid"))
            .expect("execution should remain tracked")
            .interrupt()
            .expect("interrupt should be recorded")
            .status,
        HarnessInterruptStatus::TimedOut
    );

    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Cancelled,
                ts(300),
                Some("worker stopped after operator cancel".to_string()),
                None,
            ),
        });
    scheduler
        .tick(ts(300))
        .await
        .expect("late cancellation should release without retry");

    let execution = scheduler
        .execution(&IssueId::new("lin-507").expect("issue id should be valid"))
        .expect("execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::Released);
    assert!(execution.retry().is_none());
    match execution.state() {
        crate::opensymphony_orchestrator::SchedulerState::Released { reason, .. } => {
            assert_eq!(*reason, ReleaseReason::Cancelled);
        }
        other => panic!("expected released state, got {other:?}"),
    }
}

#[tokio::test]
async fn merging_supersedes_human_review_polling_once_and_continues_same_issue() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-492", "COE-492", "Human Review", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker {
        interrupt_results: VecDeque::from([
            Ok(WorkerInterruptAcknowledgement {
                accepted: false,
                detail: Some("first interrupt attempt failed".to_string()),
                timed_out: false,
            }),
            Ok(WorkerInterruptAcknowledgement {
                accepted: true,
                detail: None,
                timed_out: false,
            }),
        ]),
        ..Default::default()
    };
    let mut config = scheduler_config();
    config.dispatch.waiting_states.clear();
    config.stall_timeout_ms = None;
    config.active_states.push("Human Review".to_string());
    config.active_states.push("Merging".to_string());
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should dispatch Human Review polling");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler.tracker_mut().states.insert(
        "lin-492".to_string(),
        tracker_state_snapshot("lin-492", "COE-492", "Merging", "started", 30_000),
    );

    scheduler
        .tick(ts(30_100))
        .await
        .expect("Merging state refresh should interrupt Human Review polling");

    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert_eq!(
        scheduler.worker().interrupts[0].reason,
        HarnessInterruptReason::TrackerMergingSupersedesHumanReview
    );
    let execution = scheduler
        .execution(&IssueId::new("lin-492").expect("issue id should be valid"))
        .expect("execution should still be active");
    assert_eq!(execution.issue().state.name, "Merging");
    let interrupt = execution.interrupt().expect("interrupt should be recorded");
    assert_eq!(interrupt.status, HarnessInterruptStatus::Failed);
    assert_eq!(
        interrupt.command.reason,
        HarnessInterruptReason::TrackerMergingSupersedesHumanReview
    );
    assert!(
        execution
            .conversation()
            .expect("conversation should remain attached")
            .recent_activity
            .iter()
            .any(|event| event
                .summary
                .contains("tracker_merging_supersedes_human_review"))
    );
    assert_eq!(
        execution
            .conversation()
            .expect("conversation should remain attached")
            .recent_activity
            .iter()
            .filter(|event| event.kind == "scheduler.interrupt_requested")
            .count(),
        1
    );

    scheduler
        .tick(ts(60_100))
        .await
        .expect("failed Merging interrupt should be retried");
    assert_eq!(scheduler.worker().interrupts.len(), 2);
    assert_eq!(scheduler.worker().launches.len(), 1);
    let execution = scheduler
        .execution(&IssueId::new("lin-492").expect("issue id should be valid"))
        .expect("execution should still be active");
    assert_eq!(
        execution
            .interrupt()
            .expect("interrupt should remain recorded")
            .status,
        HarnessInterruptStatus::Acknowledged
    );
    assert_eq!(
        execution
            .conversation()
            .expect("conversation should remain attached")
            .recent_activity
            .iter()
            .filter(|event| event.kind == "scheduler.interrupt_requested")
            .count(),
        2
    );

    scheduler
        .tick(ts(90_100))
        .await
        .expect("acknowledged Merging interrupt should stay idempotent");
    assert_eq!(scheduler.worker().interrupts.len(), 2);

    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Cancelled,
                ts(60_200),
                Some("Human Review polling interrupted by Merging".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(60_200))
        .await
        .expect("interrupted worker should queue same-issue continuation");
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-492").expect("issue id should be valid"))
            .expect("execution should remain tracked")
            .status(),
        SchedulerStatus::RetryQueued
    );

    scheduler
        .tick(ts(61_300))
        .await
        .expect("same issue should continue after interrupt handling");

    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.worker().launches[1].issue.identifier.as_str(),
        "COE-492"
    );
    assert_eq!(
        scheduler.worker().launches[1].issue.state.name.as_str(),
        "Merging"
    );
}

#[tokio::test]
async fn recovered_human_review_run_uses_restored_harness_kind_for_merging_interrupt() {
    let recovered_worker_id =
        WorkerId::new("worker-recovered-codex").expect("worker id should be valid");
    let recovered_workspace = workspace_record("COE-492", "/tmp/recovered/COE-492");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-492", "COE-492", "Human Review", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-492", "COE-492", "Human Review"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("codex_app_server".to_string()),
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 0,
                repository_binding: None,
            }),
        }],
        records: HashMap::from([("lin-492".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    config.active_states.push("Human Review".to_string());
    config.active_states.push("Merging".to_string());
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup recovery should restore active Human Review worker");
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-492").expect("issue id should be valid"))
            .expect("recovered execution should exist")
            .status(),
        SchedulerStatus::Running
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.worker().launches[0].run.worker_id,
        recovered_worker_id
    );
    assert_eq!(
        scheduler.worker().launches[0].route.harness_kind,
        "codex_app_server"
    );
    assert!(
        scheduler.worker().launches[0].memory_grant_registry_recovered,
        "reattached workers must rotate process-local memory grants"
    );

    scheduler.tracker_mut().states.insert(
        "lin-492".to_string(),
        tracker_state_snapshot("lin-492", "COE-492", "Merging", "started", 30_000),
    );
    scheduler
        .tick(ts(30_100))
        .await
        .expect("Merging state refresh should interrupt recovered Human Review polling");

    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert_eq!(
        scheduler.worker().interrupts[0].harness_kind,
        "codex_app_server"
    );
    assert_eq!(
        scheduler.worker().interrupts[0].reason,
        HarnessInterruptReason::TrackerMergingSupersedesHumanReview
    );
    assert_eq!(
        scheduler.worker().interrupts[0].conversation_id,
        conversation(&recovered_worker_id).conversation_id
    );
}

#[tokio::test]
async fn recovered_retry_run_restores_retry_state_before_launch() {
    let recovered_worker_id =
        WorkerId::new("worker-recovered-retry").expect("recovered worker id should be valid");
    let recovered_workspace = workspace_record("COE-494", "/tmp/recovered/COE-494");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-494", "COE-494", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-494", "COE-494", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 1,
                repository_binding: None,
            }),
        }],
        records: HashMap::from([("lin-494".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("startup recovery should launch the recovered retry");

    let execution = scheduler
        .execution(&IssueId::new("lin-494").expect("issue id should be valid"))
        .expect("recovered execution should exist");
    let run = execution
        .current_run()
        .expect("recovered execution should have a running attempt");
    assert_eq!(execution.status(), SchedulerStatus::Running);
    assert_eq!(run.attempt.map(|attempt| attempt.get()), Some(1));
    assert_eq!(run.normal_retry_count, 1);
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(scheduler.worker().launches[0].run.attempt, run.attempt);
}

#[tokio::test]
async fn dispatch_discovery_skips_candidates_missing_or_inactive_after_detail_refresh() {
    let tracker = FakeTracker::default();
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup full refresh should succeed");

    scheduler.tracker_mut().active = vec![tracker_issue("lin-503", "COE-503", "In Progress", 0)];
    scheduler.tracker_mut().detail_issues = Some(Vec::new());

    scheduler
        .tick(ts(60_100))
        .await
        .expect("missing detail should skip stale summary candidate");

    assert_eq!(
        scheduler.tracker().detail_requests,
        vec![vec!["COE-503".to_string()]]
    );
    assert!(scheduler.worker().launches.is_empty());

    scheduler.tracker_mut().detail_issues =
        Some(vec![tracker_issue("lin-503", "COE-503", "Todo", 0)]);

    scheduler
        .tick(ts(120_100))
        .await
        .expect("inactive detail should skip stale summary candidate");

    assert_eq!(scheduler.tracker().detail_requests.len(), 2);
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn successful_worker_exit_queues_continuation_retry_for_active_issue() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-268", "COE-268", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should succeed");

    let issue_id = IssueId::new("lin-268").expect("issue id should be valid");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("execution should exist")
            .status(),
        SchedulerStatus::Running
    );
    assert_eq!(scheduler.worker().launches.len(), 1);

    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Succeeded,
                ts(200),
                Some("worker exited cleanly".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("second tick should succeed");

    let execution = scheduler
        .execution(&issue_id)
        .expect("execution should still exist");
    assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
    let retry = execution.retry().expect("retry metadata should exist");
    assert_eq!(retry.reason, RetryReason::Continuation);
    assert_eq!(retry.due_at, ts(1_200));
    assert!(scheduler.workspace().persisted_retry_counts.is_empty());
    assert_eq!(scheduler.workspace().persisted_retry_pending, 1);

    scheduler
        .tick(ts(1_300))
        .await
        .expect("third tick should redispatch the issue");

    let execution = scheduler
        .execution(&issue_id)
        .expect("execution should still exist");
    assert_eq!(execution.status(), SchedulerStatus::Running);
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(scheduler.workspace().persisted_retry_counts, vec![1]);
    let second_run = &scheduler.worker().launches[1].run;
    assert_eq!(
        second_run
            .attempt
            .expect("retry run should carry a retry attempt")
            .get(),
        1
    );
    assert_eq!(second_run.normal_retry_count, 1);
}

#[tokio::test]
async fn retry_limit_parks_successful_continuation_while_tracker_is_active() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-269", "COE-269", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        retain_failed: true,
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial dispatch should succeed");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Succeeded,
                ts(200),
                Some("first continuation should queue".to_owned()),
                None,
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("first successful run should queue continuation");
    scheduler
        .tick(ts(1_300))
        .await
        .expect("continuation should dispatch once");

    let second_run = scheduler.worker().launches[1].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: second_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &second_run,
                WorkerOutcomeKind::Succeeded,
                ts(1_400),
                Some("successful final continuation should remain successful".to_owned()),
                None,
            ),
        });
    scheduler
        .tick(ts(1_400))
        .await
        .expect("successful final continuation should release as retry exhausted");

    let issue_id = IssueId::new("lin-269").expect("issue id should be valid");
    assert!(matches!(
        scheduler
            .execution(&issue_id)
            .expect("released execution should remain recorded")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
    scheduler
        .tick(ts(61_400))
        .await
        .expect("retry-exhausted continuation should remain parked");
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert!(scheduler.workspace().cleaned.is_empty());
    assert_eq!(scheduler.workspace().persisted_retry_exhaustions, vec![1]);
}

#[tokio::test]
async fn worker_finish_rechecks_tracker_state_before_continuation_retry() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-492", "COE-492", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should dispatch");

    scheduler.tracker_mut().states.insert(
        "lin-492".to_string(),
        tracker_state_snapshot("lin-492", "COE-492", "Done", "completed", 200),
    );
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Succeeded,
                ts(200),
                Some("worker exited cleanly".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("finish tick should release terminal issue");

    let issue_id = IssueId::new("lin-492").expect("issue id should be valid");
    let execution = scheduler
        .execution(&issue_id)
        .expect("execution should still exist");
    assert_eq!(execution.status(), SchedulerStatus::Released);
    assert!(execution.retry().is_none());
    match execution.state() {
        crate::opensymphony_orchestrator::SchedulerState::Released { reason, .. } => {
            assert_eq!(*reason, ReleaseReason::TrackerTerminal);
        }
        other => panic!("expected released state, got {other:?}"),
    }
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.workspace().cleaned,
        vec![("COE-492".to_string(), true)]
    );
    assert_eq!(
        scheduler.tracker().state_requests,
        vec![vec!["lin-492".to_string()]]
    );
}

#[tokio::test]
async fn retry_state_survives_a_failed_manifest_persistence() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-269", "COE-269", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler.tick(ts(100)).await.expect("initial dispatch");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .workspace_mut()
        .persist_retry_pending_results
        .push_back(Err(FakeError {
            message: "manifest write failed".to_string(),
            category: None,
            retry_after: None,
        }));
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("worker failed".to_string()),
                None,
            ),
        });

    assert!(
        scheduler.tick(ts(200)).await.is_err(),
        "manifest persistence failure should be surfaced"
    );
    let issue_id = IssueId::new("lin-269").expect("issue id should be valid");
    let execution = scheduler
        .execution(&issue_id)
        .expect("execution should remain");
    assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
    assert_eq!(
        execution
            .retry()
            .expect("retry state should remain in memory")
            .normal_retry_count,
        1
    );

    scheduler
        .tick(ts(300))
        .await
        .expect("the next tick should retry persistence");
    assert_eq!(scheduler.workspace().persisted_retry_pending, 1);
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("execution should remain queued")
            .status(),
        SchedulerStatus::RetryQueued
    );
}

#[tokio::test]
async fn exhaustion_persistence_failure_keeps_released_execution_tracked() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-270", "COE-270", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        persist_retry_exhaustion_results: VecDeque::from([Err(FakeError {
            message: "exhaustion marker write failed".to_string(),
            category: None,
            retry_after: None,
        })]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(0);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler.tick(ts(100)).await.expect("initial dispatch");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("worker failed".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("released execution should survive deferred marker persistence");
    let issue_id = IssueId::new("lin-270").expect("issue id should be valid");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("exhausted execution should remain tracked")
            .status(),
        SchedulerStatus::Released
    );
    assert!(scheduler.workspace().persisted_retry_exhaustions.is_empty());
    assert!(
        scheduler.workspace().failed_cleaned.is_empty(),
        "workspace cleanup must wait for durable retry exhaustion"
    );

    scheduler
        .tick(ts(300))
        .await
        .expect("deferred exhaustion marker should retry");
    assert_eq!(scheduler.workspace().persisted_retry_exhaustions, vec![0]);
    assert_eq!(
        scheduler.workspace().failed_cleaned,
        vec!["COE-270".to_string()]
    );
}

#[tokio::test]
async fn worker_updates_after_persistence_failure_are_not_dropped() {
    let tracker = FakeTracker {
        active: vec![
            tracker_issue("lin-271-a", "COE-271-A", "In Progress", 0),
            tracker_issue("lin-271-b", "COE-271-B", "In Progress", 1),
        ],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        persist_retry_pending_results: VecDeque::from([Err(FakeError {
            message: "first pending marker write failed".to_string(),
            category: None,
            retry_after: None,
        })]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler.tick(ts(100)).await.expect("initial dispatch");
    let first_run = scheduler.worker().launches[0].run.clone();
    let second_run = scheduler.worker().launches[1].run.clone();
    scheduler.worker_mut().updates.extend([
        WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("first worker failed".to_string()),
                None,
            ),
        },
        WorkerUpdate::Finished {
            worker_id: second_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &second_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("second worker failed".to_string()),
                None,
            ),
        },
    ]);

    assert!(scheduler.tick(ts(200)).await.is_err());
    for issue_id in ["lin-271-a", "lin-271-b"] {
        assert_eq!(
            scheduler
                .execution(&IssueId::new(issue_id).expect("issue id should be valid"))
                .expect("both finished executions should remain tracked")
                .status(),
            SchedulerStatus::RetryQueued
        );
    }
    assert_eq!(scheduler.workspace().persisted_retry_pending, 1);

    scheduler
        .tick(ts(300))
        .await
        .expect("the deferred first marker should retry");
    assert_eq!(scheduler.workspace().persisted_retry_pending, 2);
}

#[tokio::test]
async fn terminal_cleanup_failure_after_worker_finish_keeps_execution_for_retry() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-541", "COE-541", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        cleanup_results: VecDeque::from([
            Err(FakeError {
                message: "Codex archive failed".to_string(),
                category: None,
                retry_after: None,
            }),
            Err(FakeError {
                message: "Codex archive still unavailable".to_string(),
                category: None,
                retry_after: None,
            }),
        ]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should dispatch");
    scheduler.tracker_mut().states.insert(
        "lin-541".to_string(),
        tracker_state_snapshot("lin-541", "COE-541", "Done", "completed", 200),
    );
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Succeeded,
                ts(200),
                Some("worker exited cleanly".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("archive failure should not drop the released execution");
    let issue_id = IssueId::new("lin-541").expect("issue id should be valid");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("execution should remain tracked")
            .status(),
        SchedulerStatus::Released
    );

    scheduler.tracker_mut().active.clear();
    scheduler.tracker_mut().terminal = vec![tracker_issue("lin-541", "COE-541", "Done", 0)];
    scheduler
        .tick(ts(300_200))
        .await
        .expect("terminal reconciliation cleanup failure should be non-fatal");
    assert_eq!(
        scheduler.workspace().cleaned,
        vec![("COE-541".to_string(), true), ("COE-541".to_string(), true),]
    );

    scheduler
        .tick(ts(600_300))
        .await
        .expect("terminal reconciliation should retry cleanup again");
    assert_eq!(
        scheduler.workspace().cleaned,
        vec![
            ("COE-541".to_string(), true),
            ("COE-541".to_string(), true),
            ("COE-541".to_string(), true),
        ]
    );
}

#[tokio::test]
async fn retry_exhausted_cleanup_policy_survives_terminal_transition() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-542", "COE-542", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        cleanup_results: VecDeque::from([Ok(())]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler.tick(ts(100)).await.expect("initial dispatch");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Succeeded,
                ts(200),
                Some("queue continuation".to_string()),
                None,
            ),
        });
    scheduler.tick(ts(200)).await.expect("queue continuation");
    scheduler
        .tick(ts(1_300))
        .await
        .expect("dispatch continuation");

    let second_run = scheduler.worker().launches[1].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: second_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &second_run,
                WorkerOutcomeKind::Succeeded,
                ts(1_400),
                Some("successful final run should not exhaust retry budget".to_string()),
                None,
            ),
        });
    scheduler
        .tick(ts(1_400))
        .await
        .expect("successful final run should park as retry exhausted");

    scheduler.tracker_mut().active.clear();
    scheduler.tracker_mut().terminal = vec![tracker_issue("lin-542", "COE-542", "Done", 0)];
    scheduler
        .tick(ts(300_200))
        .await
        .expect("terminal transition should reconcile cleanup");

    assert_eq!(
        scheduler.workspace().failed_cleaned,
        vec!["COE-542".to_string()]
    );
    assert_eq!(
        scheduler.workspace().cleaned,
        vec![("COE-542".to_string(), true)]
    );
    assert_eq!(scheduler.workspace().persisted_retry_exhaustions, vec![1]);
    assert_eq!(
        scheduler.workspace().revoked_issue_resources,
        vec!["COE-542".to_string(), "COE-542".to_string()]
    );
    assert_eq!(
        scheduler.workspace().cleared_retry_exhaustion,
        vec!["COE-542".to_string()]
    );
    assert!(matches!(
        scheduler
            .execution(&IssueId::new("lin-542").expect("issue id should be valid"))
            .expect("execution should remain recorded")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::TrackerTerminal,
            ..
        }
    ));
    assert!(
        scheduler
            .execution(&IssueId::new("lin-542").expect("issue id should be valid"))
            .expect("execution should remain recorded")
            .workspace()
            .is_none()
    );

    scheduler
        .tick(ts(600_300))
        .await
        .expect("terminal reconciliation should remain idempotent");
    assert_eq!(
        scheduler.workspace().cleared_retry_exhaustion,
        vec!["COE-542".to_string()]
    );
    assert!(matches!(
        scheduler
            .execution(&IssueId::new("lin-542").expect("issue id should be valid"))
            .expect("execution should remain recorded")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::TrackerTerminal,
            ..
        }
    ));
}

#[tokio::test]
async fn failures_schedule_exponential_backoff() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-269", "COE-269", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should succeed");

    let issue_id = IssueId::new("lin-269").expect("issue id should be valid");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("worker failed".to_string()),
                Some("boom".to_string()),
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("failure tick should succeed");

    let retry = scheduler
        .execution(&issue_id)
        .expect("execution should exist")
        .retry()
        .expect("retry should exist")
        .clone();
    assert_eq!(retry.reason, RetryReason::Failure);
    assert_eq!(retry.due_at, ts(10_200));

    scheduler
        .tick(ts(10_200))
        .await
        .expect("first retry dispatch should succeed");

    let second_run = scheduler.worker().launches[1].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: second_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &second_run,
                WorkerOutcomeKind::Failed,
                ts(10_400),
                Some("worker failed again".to_string()),
                Some("still broken".to_string()),
            ),
        });

    scheduler
        .tick(ts(10_400))
        .await
        .expect("second failure tick should succeed");

    let retry = scheduler
        .execution(&issue_id)
        .expect("execution should exist")
        .retry()
        .expect("retry should exist")
        .clone();
    assert_eq!(
        retry.attempt.get(),
        2,
        "second retry should increment the retry attempt"
    );
    assert_eq!(retry.due_at, ts(30_400));
}

#[tokio::test]
async fn blocked_binding_preserves_a_due_retry_execution() {
    let mut issue = tracker_issue("lin-repo-retry", "COE-548-RETRY", "In Progress", 0);
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial repository-bound run should launch");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("worker failed".to_string()),
                Some("retry".to_string()),
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("failure should queue retry");
    let retry_before_block = scheduler
        .execution(&IssueId::new("lin-repo-retry").expect("issue id should be valid"))
        .expect("execution should remain tracked")
        .retry()
        .expect("retry should exist")
        .clone();

    scheduler.tracker_mut().active[0].labels = vec!["repo:missing".to_string()];
    scheduler
        .tick(ts(3_600_100))
        .await
        .expect("blocked retry should remain owned");

    let execution = scheduler
        .execution(&IssueId::new("lin-repo-retry").expect("issue id should be valid"))
        .expect("execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
    assert_eq!(execution.retry(), Some(&retry_before_block));
    assert_eq!(
        scheduler
            .workspace()
            .persisted_retry_pending_without_workspace,
        1
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
}

#[tokio::test]
async fn queued_repository_binding_change_rematerializes_before_retry() {
    let mut issue = tracker_issue(
        "lin-repo-retry-rebind",
        "COE-548-RETRY-REBIND",
        "In Progress",
        0,
    );
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial repository-bound run should launch");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("worker failed".to_string()),
                Some("retry".to_string()),
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("failure should queue retry");
    let retry_before_rebind = scheduler
        .execution(&IssueId::new("lin-repo-retry-rebind").expect("issue id should be valid"))
        .expect("execution should remain tracked")
        .retry()
        .expect("retry should exist")
        .clone();

    scheduler.tracker_mut().active[0].labels = vec!["repo:two".to_string()];
    scheduler
        .tick(ts(3_600_100))
        .await
        .expect("binding change should rematerialize the queued retry");

    let execution = scheduler
        .execution(&IssueId::new("lin-repo-retry-rebind").expect("issue id should be valid"))
        .expect("replacement execution should remain tracked");
    assert_eq!(scheduler.workspace().removed, vec!["COE-548-RETRY-REBIND"]);
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(execution.status(), SchedulerStatus::Running);
    assert_eq!(
        execution
            .current_run()
            .expect("replacement run should exist")
            .normal_retry_count,
        retry_before_rebind.normal_retry_count
    );
    assert_eq!(
        execution
            .current_run()
            .and_then(|run| run.repository_binding.as_ref())
            .map(|binding| binding.alias.as_str()),
        Some("two")
    );
    assert_eq!(scheduler.workspace().persisted_retry_pending, 2);
    assert_eq!(
        scheduler.workspace().cleared_retry_pending,
        vec![
            "lin-repo-retry-rebind".to_string(),
            "lin-repo-retry-rebind".to_string(),
            "lin-repo-retry-rebind".to_string(),
            "lin-repo-retry-rebind".to_string()
        ]
    );
}

#[tokio::test]
async fn queued_rebind_keeps_retry_when_replacement_workspace_materialization_fails() {
    let mut issue = tracker_issue(
        "lin-repo-retry-ensure-failure",
        "COE-548-RETRY-ENSURE-FAILURE",
        "In Progress",
        0,
    );
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial repository-bound run should launch");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("worker failed".to_string()),
                Some("retry".to_string()),
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("failure should queue retry");
    let retry_before_rebind = scheduler
        .execution(&IssueId::new("lin-repo-retry-ensure-failure").expect("valid issue id"))
        .expect("execution should remain tracked")
        .retry()
        .expect("retry should exist")
        .clone();

    scheduler
        .workspace_mut()
        .ensure_results
        .push_back(Err(FakeError {
            message: "replacement workspace unavailable".to_string(),
            category: None,
            retry_after: None,
        }));
    scheduler.tracker_mut().active[0].labels = vec!["repo:two".to_string()];
    assert!(scheduler.tick(ts(3_600_100)).await.is_err());

    let execution = scheduler
        .execution(&IssueId::new("lin-repo-retry-ensure-failure").expect("valid issue id"))
        .expect("replacement execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
    assert_eq!(execution.retry(), Some(&retry_before_rebind));
    assert!(execution.workspace().is_none());
    assert_eq!(
        scheduler.workspace().removed,
        vec!["COE-548-RETRY-ENSURE-FAILURE"]
    );
    assert_eq!(
        scheduler
            .workspace()
            .persisted_retry_pending_without_workspace,
        1
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
}

#[tokio::test]
async fn queued_binding_change_reconciles_before_retry_is_due() {
    let mut issue = tracker_issue(
        "lin-repo-retry-poll",
        "COE-548-RETRY-POLL",
        "In Progress",
        0,
    );
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.retry_policy.failure_base_delay_ms = DurationMs::new(120_000);
    config.retry_policy.max_backoff_ms = DurationMs::new(120_000);
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial repository-bound run should launch");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("worker failed".to_string()),
                Some("retry".to_string()),
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("failure should queue retry");
    let retry = scheduler
        .execution(&IssueId::new("lin-repo-retry-poll").expect("valid issue id"))
        .expect("execution should remain tracked")
        .retry()
        .expect("retry should exist")
        .clone();
    assert!(retry.due_at > ts(30_100));

    let mut refreshed = tracker_state_snapshot(
        "lin-repo-retry-poll",
        "COE-548-RETRY-POLL",
        "In Progress",
        "started",
        30_000,
    );
    refreshed.labels = vec!["repo:two".to_string()];
    scheduler
        .tracker_mut()
        .states
        .insert("lin-repo-retry-poll".to_string(), refreshed);
    scheduler
        .tick(ts(30_100))
        .await
        .expect("queued binding should reconcile on the frequent refresh");

    let execution = scheduler
        .execution(&IssueId::new("lin-repo-retry-poll").expect("valid issue id"))
        .expect("execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
    assert_eq!(execution.retry(), Some(&retry));
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(scheduler.workspace().removed, vec!["COE-548-RETRY-POLL"]);
    assert_eq!(
        execution
            .issue()
            .repository_binding
            .as_ref()
            .and_then(RepositoryBindingOutcome::resolved_binding)
            .map(|binding| binding.alias.as_str()),
        Some("two")
    );

    scheduler
        .tick(ts(60_100))
        .await
        .expect("running retry reconciliation must not starve discovery");
    assert_eq!(scheduler.tracker().summary_requests, 1);
}

#[tokio::test]
async fn same_repository_recovery_supersedes_stale_binding_generations() {
    let recovered_worker_id =
        WorkerId::new("worker-same-repository-generation").expect("worker id should be valid");
    let recovered_workspace = workspace_record(
        "COE-548-SAME-REPOSITORY-GENERATION",
        "/tmp/recovered/COE-548-SAME-REPOSITORY-GENERATION",
    );
    let mut persisted_binding = match repository_routing().resolve(
        &["repo:one".to_string()],
        Some("project-id"),
        None,
        false,
    ) {
        RepositoryBindingOutcome::Resolved(binding) => binding,
        outcome => panic!("expected persisted binding, got {outcome:?}"),
    };
    persisted_binding.config_generation = "config-before-restart".to_string();
    persisted_binding.inventory_generation = "inventory-before-restart".to_string();
    let tracker = FakeTracker {
        active: vec![{
            let mut issue = tracker_issue(
                "lin-same-repository-generation",
                "COE-548-SAME-REPOSITORY-GENERATION",
                "In Progress",
                0,
            );
            issue.project_id = Some("project-id".to_string());
            issue.labels = vec!["repo:one".to_string()];
            issue
        }],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue(
                "lin-same-repository-generation",
                "COE-548-SAME-REPOSITORY-GENERATION",
                "In Progress",
            ),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 0,
                repository_binding: Some(persisted_binding.clone()),
            }),
        }],
        records: HashMap::from([(
            "lin-same-repository-generation".to_string(),
            recovered_workspace,
        )]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("same-repository recovery should reuse the persisted run");

    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    let run = &scheduler.worker().launches[0].run;
    assert_eq!(
        run.repository_binding
            .as_ref()
            .map(|binding| binding.config_generation.as_str()),
        Some("config-before-restart")
    );
    assert_eq!(
        run.repository_binding
            .as_ref()
            .map(|binding| binding.inventory_generation.as_str()),
        Some("inventory-before-restart")
    );
    assert_eq!(
        scheduler.worker().launches[1]
            .run
            .repository_binding
            .as_ref()
            .map(|binding| binding.config_generation.as_str()),
        Some("config-test")
    );
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-same-repository-generation").expect("issue id"))
            .expect("recovered execution should remain tracked")
            .issue()
            .repository_binding
            .as_ref()
            .and_then(RepositoryBindingOutcome::resolved_binding)
            .map(|binding| binding.config_generation.as_str()),
        Some("config-test")
    );
}

#[tokio::test]
async fn bounded_dispatch_detail_rejects_issues_outside_configured_project() {
    let mut issue = tracker_issue("lin-project-move", "COE-548-PROJECT-MOVE", "Todo", 0);
    issue.project_slug = Some("configured-project".to_string());
    issue.blocked_by = vec![TrackerIssueBlocker {
        id: "lin-blocker".to_string(),
        identifier: "COE-548-BLOCKER".to_string(),
        title: "Blocking issue".to_string(),
        state: TrackerIssueState {
            id: "in-progress".to_string(),
            name: "In Progress".to_string(),
            tracker_type: "started".to_string(),
            kind: TrackerIssueStateKind::Started,
        },
    }];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.tracker_project_id = Some("stale-project-id".to_string());
    config.tracker_project_slug = Some("configured-project".to_string());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial full refresh should complete");
    scheduler.tracker_mut().active[0].blocked_by.clear();
    scheduler.tracker_mut().active[0].state = "In Progress".to_string();
    scheduler.tracker_mut().active[0].state_kind = TrackerIssueStateKind::Started;
    scheduler.tracker_mut().active[0].project_slug = Some("other-project".to_string());

    scheduler
        .tick(ts(60_100))
        .await
        .expect("out-of-project detail should be skipped");

    assert_eq!(
        scheduler.tracker().detail_requests,
        vec![vec!["COE-548-PROJECT-MOVE".to_string()]]
    );
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn conflicting_scalar_and_vector_project_slugs_fail_closed() {
    let mut issue = tracker_issue(
        "lin-project-slug-conflict",
        "COE-548-SLUG-CONFLICT",
        "Todo",
        0,
    );
    issue.project_slug = Some("configured-project".to_string());
    issue.blocked_by = vec![TrackerIssueBlocker {
        id: "lin-blocker".to_string(),
        identifier: "COE-548-BLOCKER".to_string(),
        title: "Blocking issue".to_string(),
        state: TrackerIssueState {
            id: "in-progress".to_string(),
            name: "In Progress".to_string(),
            tracker_type: "started".to_string(),
            kind: TrackerIssueStateKind::Started,
        },
    }];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.tracker_project_slug = Some("configured-project".to_string());
    config.tracker_project_slugs = vec!["other-project".to_string()];
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("conflicting project scope should be ignored");

    assert!(scheduler.tracker().detail_requests.is_empty());
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn project_scope_drift_supersedes_the_run_without_removing_the_checkout() {
    let mut issue = tracker_issue(
        "lin-project-scope",
        "COE-548-PROJECT-SCOPE",
        "In Progress",
        0,
    );
    issue.project_id = Some("project-id".to_string());
    issue.project_slug = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    issue.sub_issues.clear();
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut routing = repository_routing();
    let repository_id = routing
        .inventory
        .get("one")
        .expect("repository one should exist")
        .identity
        .id
        .clone();
    routing.project_repositories.insert(
        "project-two".to_string(),
        [repository_id].into_iter().collect(),
    );
    routing.active_projects.insert("project-two".to_string());
    let mut config = scheduler_config();
    config.tracker_project_id = Some("project-id".to_string());
    config.tracker_project_slug = Some("project-id".to_string());
    config.tracker_project_ids = vec!["project-id".to_string(), "project-two".to_string()];
    config.tracker_project_slugs = vec!["project-id".to_string(), "project-two".to_string()];
    config.repository_routing = Some(routing);
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler.tick(ts(100)).await.expect("initial dispatch");
    scheduler.tracker_mut().active[0].project_id = Some("project-two".to_string());
    scheduler.tracker_mut().active[0].project_slug = Some("project-two".to_string());

    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Succeeded,
                ts(200),
                Some("worker finished before project drift".to_owned()),
                None,
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("finished worker should queue a continuation retry");
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-project-scope").expect("valid issue id"))
            .expect("execution should remain tracked")
            .status(),
        SchedulerStatus::RetryQueued
    );

    scheduler
        .tick(ts(3_600_100))
        .await
        .expect("project-only drift should supersede the idle retry");

    assert_eq!(scheduler.worker().launches.len(), 2);
    assert!(scheduler.worker().aborted.is_empty());
    assert!(scheduler.workspace().removed.is_empty());
    assert_eq!(
        scheduler.workspace().revoked_issue_resources,
        vec!["COE-548-PROJECT-SCOPE".to_string()]
    );

    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("replacement should keep using the retained checkout");
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert!(scheduler.workspace().removed.is_empty());
    assert!(
        scheduler
            .execution(&IssueId::new("lin-project-scope").expect("issue id"))
            .expect("replacement execution should remain tracked")
            .workspace()
            .is_some()
    );
}

#[tokio::test]
async fn tracker_inactive_failed_execution_reopens_after_reactivation() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-271", "COE-271", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("initial dispatch should succeed");
    let run = scheduler.worker().launches[0].run.clone();
    scheduler.tracker_mut().states.insert(
        "lin-271".to_owned(),
        tracker_state_snapshot("lin-271", "COE-271", "Backlog", "backlog", 200),
    );
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("failed while tracker was inactive".to_owned()),
                Some("boom".to_owned()),
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("inactive failure should release the execution");

    let issue_id = IssueId::new("lin-271").expect("issue id should be valid");
    assert!(matches!(
        scheduler
            .execution(&issue_id)
            .expect("execution should remain")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::TrackerInactive,
            ..
        }
    ));

    scheduler.tracker_mut().active = vec![tracker_issue("lin-271", "COE-271", "In Progress", 0)];
    scheduler.tracker_mut().states.insert(
        "lin-271".to_owned(),
        tracker_state_snapshot("lin-271", "COE-271", "In Progress", "started", 60_200),
    );
    scheduler
        .tick(ts(60_200))
        .await
        .expect("reactivated failed execution should dispatch");
    assert_eq!(scheduler.worker().launches.len(), 2);
}

#[tokio::test]
async fn retry_limit_counts_failures_and_prevents_redispatch() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-270", "COE-270", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        cleanup_results: VecDeque::from([
            Err(FakeError {
                message: "archive unavailable".to_string(),
                category: None,
                retry_after: None,
            }),
            Ok(()),
        ]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial dispatch should succeed");
    let issue_id = IssueId::new("lin-270").expect("issue id should be valid");
    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("first failure".to_owned()),
                Some("boom".to_owned()),
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("first failure should queue retry");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("execution should exist")
            .retry()
            .expect("retry should be queued")
            .normal_retry_count,
        1
    );

    scheduler
        .tick(ts(10_200))
        .await
        .expect("retry dispatch should succeed");
    let second_run = scheduler.worker().launches[1].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: second_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &second_run,
                WorkerOutcomeKind::Failed,
                ts(10_400),
                Some("second failure".to_owned()),
                Some("still broken".to_owned()),
            ),
        });
    scheduler
        .tick(ts(10_400))
        .await
        .expect("retry exhaustion should release the execution");

    let released = scheduler
        .execution(&issue_id)
        .expect("released execution should remain recorded");
    assert_eq!(released.status(), SchedulerStatus::Released);
    assert!(matches!(
        released.state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
    assert_eq!(
        scheduler.workspace().cleaned,
        vec![("COE-270".to_string(), true)]
    );

    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("full reconciliation should retry exhausted cleanup");
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.workspace().cleaned,
        vec![("COE-270".to_string(), true), ("COE-270".to_string(), true),]
    );
}

#[tokio::test]
async fn per_state_capacity_releases_slot_after_worker_finishes() {
    let tracker = FakeTracker {
        active: vec![
            tracker_issue("lin-275", "COE-275", "In Progress", 0),
            tracker_issue("lin-276", "COE-276", "In Progress", 1),
        ],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config
        .max_concurrent_agents_by_state
        .insert("In Progress".to_string(), 1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should dispatch the first issue");

    let first_run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: first_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &first_run,
                WorkerOutcomeKind::Succeeded,
                ts(200),
                Some("worker exited cleanly".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("finish tick should free the state slot for the next issue");

    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.worker().launches[1].issue.identifier.as_str(),
        "COE-276"
    );
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-275").expect("issue id should be valid"))
            .expect("finished issue should still exist")
            .status(),
        SchedulerStatus::RetryQueued
    );
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-276").expect("issue id should be valid"))
            .expect("second issue should be running")
            .status(),
        SchedulerStatus::Running
    );
}

#[tokio::test]
async fn terminal_reconciliation_aborts_running_worker_and_cleans_up_workspace() {
    let issue = tracker_issue("lin-270", "COE-270", "In Progress", 0);
    let tracker = FakeTracker {
        active: vec![
            issue.clone(),
            tracker_issue("lin-270-b", "COE-270-B", "In Progress", 1),
        ],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config
        .max_concurrent_agents_by_state
        .insert("In Progress".to_string(), 1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should succeed");

    scheduler.tracker_mut().active =
        vec![tracker_issue("lin-270-b", "COE-270-B", "In Progress", 1)];
    scheduler.tracker_mut().terminal = vec![tracker_issue("lin-270", "COE-270", "Done", 0)];

    scheduler
        .tick(ts(300_200))
        .await
        .expect("terminal reconciliation should succeed");

    let issue_id = IssueId::new("lin-270").expect("issue id should be valid");
    let execution = scheduler
        .execution(&issue_id)
        .expect("released execution should still exist");
    assert_eq!(execution.status(), SchedulerStatus::Released);
    match execution.state() {
        crate::opensymphony_orchestrator::SchedulerState::Released { reason, .. } => {
            assert_eq!(*reason, ReleaseReason::TrackerTerminal);
        }
        other => panic!("expected released state, got {other:?}"),
    }
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.worker().aborted[0].1,
        WorkerAbortReason::TrackerTerminal
    );
    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert_eq!(
        scheduler.worker().interrupts[0].reason,
        HarnessInterruptReason::SchedulerAbort
    );
    assert_eq!(
        scheduler.workspace().cleaned,
        vec![("COE-270".to_string(), true)]
    );
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.worker().launches[1].issue.identifier.as_str(),
        "COE-270-B"
    );
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-270-b").expect("issue id should be valid"))
            .expect("replacement issue should be running")
            .status(),
        SchedulerStatus::Running
    );
}

#[tokio::test]
async fn failed_terminal_interrupt_is_retried_before_cleanup() {
    let issue = tracker_issue("lin-271", "COE-271", "In Progress", 0);
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: false,
            detail: Some("remote stop was temporarily unavailable".to_string()),
            timed_out: false,
        }));
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: true,
            detail: Some("remote stop acknowledged".to_string()),
            timed_out: false,
        }));
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial dispatch should succeed");
    scheduler.tracker_mut().active.clear();
    scheduler.tracker_mut().terminal = vec![tracker_issue("lin-271", "COE-271", "Done", 0)];

    scheduler
        .tick(ts(300_200))
        .await
        .expect("first terminal reconciliation should retain the run");
    let issue_id = IssueId::new("lin-271").expect("issue id should be valid");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("run should remain tracked")
            .status(),
        SchedulerStatus::Running
    );
    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert!(scheduler.worker().aborted.is_empty());
    assert!(scheduler.workspace().cleaned.is_empty());
    assert!(scheduler.workspace().revoked_issue_resources.is_empty());

    scheduler
        .tick(ts(600_400))
        .await
        .expect("second terminal reconciliation should retry the stop");
    assert_eq!(scheduler.worker().interrupts.len(), 2);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.workspace().cleaned,
        vec![("COE-271".to_string(), true)]
    );
    assert_eq!(
        scheduler.workspace().revoked_issue_resources,
        vec!["COE-271".to_string()]
    );
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("released run should remain tracked")
            .status(),
        SchedulerStatus::Released
    );
}

#[tokio::test]
async fn interrupt_persistence_failure_keeps_terminal_run_tracked() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-272", "COE-272", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        persist_interrupt_results: VecDeque::from([Err(FakeError {
            message: "run manifest is unwritable".to_string(),
            category: None,
            retry_after: None,
        })]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        tracker,
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    scheduler
        .tick(ts(100))
        .await
        .expect("initial dispatch should succeed");
    scheduler.tracker_mut().active.clear();
    scheduler.tracker_mut().terminal = vec![tracker_issue("lin-272", "COE-272", "Done", 0)];

    assert!(scheduler.tick(ts(300_200)).await.is_err());
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-272").expect("issue id should be valid"))
            .expect("execution should be reinserted after persistence failure")
            .status(),
        SchedulerStatus::Running
    );
}

#[tokio::test]
async fn failed_nonterminal_interrupt_keeps_execution_owned_until_acknowledged() {
    let issue = tracker_issue("lin-272", "COE-272", "In Progress", 0);
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: false,
            detail: Some("remote stop was temporarily unavailable".to_string()),
            timed_out: false,
        }));
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: true,
            detail: Some("remote stop acknowledged".to_string()),
            timed_out: false,
        }));
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial dispatch should succeed");
    scheduler.tracker_mut().active.clear();
    scheduler.tracker_mut().states.insert(
        "lin-272".to_string(),
        tracker_state_snapshot("lin-272", "COE-272", "Todo", "unstarted", 200),
    );

    scheduler
        .tick(ts(30_200))
        .await
        .expect("first inactive reconciliation should retain the run");
    let issue_id = IssueId::new("lin-272").expect("issue id should be valid");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("run should remain tracked")
            .status(),
        SchedulerStatus::Running
    );
    assert!(scheduler.worker().aborted.is_empty());
    assert!(scheduler.workspace().revoked_issue_resources.is_empty());

    scheduler
        .tick(ts(60_400))
        .await
        .expect("second inactive reconciliation should retry the stop");
    assert_eq!(scheduler.worker().interrupts.len(), 2);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.workspace().revoked_issue_resources,
        vec!["COE-272".to_string()]
    );
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("released run should remain tracked")
            .status(),
        SchedulerStatus::Released
    );
}

#[tokio::test]
async fn failed_stall_interrupt_remains_running_until_stop_is_acknowledged() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-275", "COE-275", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: false,
            detail: Some("remote stop was temporarily unavailable".to_string()),
            timed_out: false,
        }));
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: true,
            detail: Some("remote stop acknowledged".to_string()),
            timed_out: false,
        }));
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("initial dispatch should succeed");
    scheduler
        .tick(ts(250))
        .await
        .expect("first stalled stop attempt should be retained");

    let issue_id = IssueId::new("lin-275").expect("issue id should be valid");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("failed stalled execution should remain tracked")
            .status(),
        SchedulerStatus::Running
    );
    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert!(scheduler.worker().aborted.is_empty());

    scheduler
        .tick(ts(350))
        .await
        .expect("second stalled stop attempt should succeed");
    assert_eq!(scheduler.worker().interrupts.len(), 2);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("stalled retry should remain tracked")
            .status(),
        SchedulerStatus::RetryQueued
    );
}

#[tokio::test]
async fn timed_out_stall_interrupt_is_recorded_as_timed_out() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-276", "COE-276", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: false,
            detail: Some("remote stop acknowledgement timed out".to_string()),
            timed_out: true,
        }));
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: true,
            detail: Some("remote stop acknowledged".to_string()),
            timed_out: false,
        }));
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("initial dispatch should succeed");
    scheduler
        .tick(ts(250))
        .await
        .expect("timed-out stalled stop attempt should be retained");

    let issue_id = IssueId::new("lin-276").expect("issue id should be valid");
    let execution = scheduler
        .execution(&issue_id)
        .expect("timed-out execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::Running);
    assert_eq!(
        execution
            .interrupt()
            .expect("interrupt should be recorded")
            .status,
        HarnessInterruptStatus::TimedOut
    );
    assert!(scheduler.worker().aborted.is_empty());

    scheduler
        .tick(ts(350))
        .await
        .expect("acknowledged retry stop attempt should release the worker");
    assert_eq!(scheduler.worker().aborted.len(), 1);
}

#[tokio::test]
async fn runtime_events_extend_stall_deadlines_before_retrying_a_stalled_worker() {
    let tracker = FakeTracker {
        active: vec![
            tracker_issue("lin-271", "COE-271", "In Progress", 0),
            tracker_issue("lin-271-b", "COE-271-B", "In Progress", 1),
        ],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config
        .max_concurrent_agents_by_state
        .insert("In Progress".to_string(), 1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(0))
        .await
        .expect("first tick should succeed");

    let running = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: running.worker_id.clone(),
            observed_at: ts(50),
            event_id: Some("evt-1".to_string()),
            event_kind: Some("conversation_state_update".to_string()),
            summary: Some("agent still making progress".to_string()),
            payload: None,
        });

    scheduler
        .tick(ts(50))
        .await
        .expect("runtime event tick should succeed");
    let snapshot = scheduler.snapshot(ts(50));
    assert_eq!(snapshot.issues[0].runtime.stalled_at, Some(ts(150)));

    scheduler
        .tick(ts(120))
        .await
        .expect("pre-stall tick should succeed");
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-271").expect("issue id should be valid"))
            .expect("execution should exist")
            .status(),
        SchedulerStatus::Running
    );

    scheduler
        .tick(ts(160))
        .await
        .expect("stall tick should succeed");

    let execution = scheduler
        .execution(&IssueId::new("lin-271").expect("issue id should be valid"))
        .expect("execution should still exist");
    assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(scheduler.worker().aborted[0].1, WorkerAbortReason::Stalled);
    assert_eq!(
        execution.retry().expect("retry should exist").reason,
        RetryReason::Stalled
    );
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.worker().launches[1].issue.identifier.as_str(),
        "COE-271-B"
    );
}

#[tokio::test]
async fn recovery_reuses_manifest_workspace_for_active_issue_dispatch() {
    let recovered_workspace = workspace_record("COE-272", "/tmp/recovered/COE-272");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-272", "COE-272", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-272", "COE-272", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: None,
        }],
        records: HashMap::from([("lin-272".to_string(), recovered_workspace.clone())]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("recovery tick should succeed");

    let issue_id = IssueId::new("lin-272").expect("issue id should be valid");
    let execution = scheduler
        .execution(&issue_id)
        .expect("execution should exist after recovery");
    assert_eq!(execution.status(), SchedulerStatus::Running);
    assert_eq!(
        execution
            .workspace()
            .expect("workspace should be attached")
            .path,
        recovered_workspace.path
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.worker().launches[0].workspace.path,
        recovered_workspace.path
    );
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .and_then(|execution| execution.current_run())
            .map(|run| run.normal_retry_count),
        Some(1)
    );
    assert!(scheduler.workspace().cleaned.is_empty());
}

#[tokio::test]
async fn recovery_keeps_an_active_cancelled_run_released() {
    let recovered_workspace =
        workspace_record("COE-272-CANCELLED", "/tmp/recovered/COE-272-CANCELLED");
    let tracker = FakeTracker {
        active: vec![tracker_issue(
            "lin-272-cancelled",
            "COE-272-CANCELLED",
            "In Progress",
            0,
        )],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-272-cancelled", "COE-272-CANCELLED", "In Progress"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: true,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("cancelled recovery should succeed");

    let issue_id = IssueId::new("lin-272-cancelled").expect("issue id should be valid");
    assert!(scheduler.worker().launches.is_empty());
    assert!(matches!(
        scheduler
            .execution(&issue_id)
            .expect("execution should remain visible")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::Cancelled,
            ..
        }
    ));
}

#[tokio::test]
async fn recovery_requeues_cancelled_merging_interrupt() {
    let recovered_workspace = workspace_record("COE-272-MERGING", "/tmp/recovered/COE-272-MERGING");
    let tracker = FakeTracker {
        active: vec![tracker_issue(
            "lin-272-merging",
            "COE-272-MERGING",
            "Merging",
            0,
        )],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-272-merging", "COE-272-MERGING", "Merging"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: true,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: Some(HarnessInterruptReason::TrackerMergingSupersedesHumanReview),
            recovered_run: None,
        }],
        records: HashMap::from([("lin-272-merging".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.active_states.push("Merging".to_string());
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("merging cancellation recovery should succeed");

    let issue_id = IssueId::new("lin-272-merging").expect("issue id should be valid");
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .and_then(|execution| execution.current_run())
            .map(|run| run.normal_retry_count),
        Some(1)
    );
}

#[tokio::test]
async fn recovery_parks_cancelled_merging_interrupt_with_consumed_count() {
    let recovered_workspace = workspace_record(
        "COE-272-MERGING-EXHAUSTED",
        "/tmp/recovered/COE-272-MERGING-EXHAUSTED",
    );
    let tracker = FakeTracker {
        active: vec![tracker_issue(
            "lin-272-merging-exhausted",
            "COE-272-MERGING-EXHAUSTED",
            "Merging",
            0,
        )],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue(
                "lin-272-merging-exhausted",
                "COE-272-MERGING-EXHAUSTED",
                "Merging",
            ),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: true,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: Some(HarnessInterruptReason::TrackerMergingSupersedesHumanReview),
            recovered_run: None,
        }],
        records: HashMap::from([("lin-272-merging-exhausted".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.active_states.push("Merging".to_string());
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("exhausted merging cancellation recovery should succeed");

    assert!(scheduler.worker().launches.is_empty());
    assert_eq!(scheduler.workspace().persisted_retry_exhaustions, vec![1]);
}

#[tokio::test]
async fn pre_conversation_recovery_honors_retry_limit() {
    let recovered_workspace = workspace_record("COE-273", "/tmp/recovered/COE-273");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-273", "COE-273", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-273", "COE-273", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: None,
        }],
        records: HashMap::from([("lin-273".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("pre-conversation recovery should succeed");

    let issue_id = IssueId::new("lin-273").expect("issue id should be valid");
    assert_eq!(
        scheduler
            .execution(&issue_id)
            .expect("recovered execution should remain visible")
            .status(),
        SchedulerStatus::Released
    );
    assert_eq!(scheduler.worker().launches.len(), 0);
}

#[tokio::test]
async fn recovery_advances_consumed_retry_budget_before_dispatch() {
    let recovered_workspace = workspace_record("COE-274", "/tmp/recovered/COE-274");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-274", "COE-274", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-274", "COE-274", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        records: HashMap::from([("lin-274".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("recovery should restore the retry budget");

    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.worker().launches[0]
            .run
            .attempt
            .map(|attempt| attempt.get()),
        Some(2)
    );
    assert_eq!(scheduler.worker().launches[0].run.normal_retry_count, 2);
}

#[tokio::test]
async fn recovery_queues_an_active_successful_run_for_continuation() {
    let recovered_workspace = workspace_record("COE-278", "/tmp/recovered/COE-278");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-278", "COE-278", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-278", "COE-278", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: true,
            cancelled_run: false,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        records: HashMap::from([("lin-278".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("completed initial recovery should succeed");

    let execution = scheduler
        .execution(&IssueId::new("lin-278").expect("issue id should be valid"))
        .expect("recovered execution should remain visible");
    assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
    assert_eq!(
        execution
            .retry()
            .expect("continuation retry should exist")
            .reason,
        RetryReason::Continuation
    );
    assert_eq!(
        execution
            .retry()
            .expect("continuation retry should exist")
            .due_at,
        ts(1_100)
    );
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn recovery_releases_an_active_successful_run_when_retry_limit_reached() {
    let recovered_workspace = workspace_record("COE-279", "/tmp/recovered/COE-279");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-279", "COE-279", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-279", "COE-279", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: true,
            cancelled_run: false,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        records: HashMap::from([("lin-279".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(0);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("active successful recovery should be parked when exhausted");

    assert!(matches!(
        scheduler
            .execution(&IssueId::new("lin-279").expect("issue id should be valid"))
            .expect("recovered execution should remain visible")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn recovery_merges_successful_run_with_pending_retry_exhaustion() {
    let recovered_workspace = workspace_record("COE-281", "/tmp/recovered/COE-281");
    let issue = normalized_issue("lin-281", "COE-281", "In Progress");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-281", "COE-281", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: issue.clone(),
            workspace: recovered_workspace,
            successful_run: true,
            cancelled_run: false,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        retry_exhaustion: vec![RetryExhaustionRecord {
            issue,
            normal_retry_count: 1,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(2);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("successful recovery should merge with pending exhaustion");

    let execution = scheduler
        .execution(&IssueId::new("lin-281").expect("issue id should be valid"))
        .expect("merged execution should remain visible");
    assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
    assert_eq!(
        execution
            .retry()
            .expect("continuation retry")
            .normal_retry_count,
        2
    );
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn recovery_keeps_successful_run_with_active_tracker_and_exhausted_marker_parked() {
    let recovered_workspace = workspace_record("COE-282", "/tmp/recovered/COE-282");
    let issue = normalized_issue("lin-282", "COE-282", "In Progress");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-282", "COE-282", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: issue.clone(),
            workspace: recovered_workspace,
            successful_run: true,
            cancelled_run: false,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        retry_exhaustion: vec![RetryExhaustionRecord {
            issue,
            normal_retry_count: 1,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("successful exhausted recovery should remain parked");

    let execution = scheduler
        .execution(&IssueId::new("lin-282").expect("issue id should be valid"))
        .expect("completed execution should remain visible");
    assert!(matches!(
        execution.state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
    assert!(scheduler.workspace().cleared_retry_exhaustion.is_empty());
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn recovery_dispatches_persisted_pending_retry_before_limit() {
    let recovered_workspace = workspace_record("COE-276", "/tmp/recovered/COE-276");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-276", "COE-276", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-276", "COE-276", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: true,
            normal_retry_count: 0,
            retry_scheduled_at: Some(ts(250)),
            retry_due_at: Some(ts(1_200)),
            retry_reason: Some(RetryReason::Continuation),
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        records: HashMap::from([("lin-276".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("pending retry recovery should restore schedule");

    assert!(scheduler.worker().launches.is_empty());

    scheduler
        .tick(ts(1_300))
        .await
        .expect("pending retry should dispatch after its restored deadline");

    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(scheduler.worker().launches[0].run.normal_retry_count, 1);
}

#[tokio::test]
async fn recovery_parks_pending_retry_when_current_limit_is_lowered() {
    let recovered_workspace = workspace_record("COE-277", "/tmp/recovered/COE-277");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-277", "COE-277", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-277", "COE-277", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: true,
            normal_retry_count: 1,
            retry_scheduled_at: Some(ts(250)),
            retry_due_at: Some(ts(1_200)),
            retry_reason: Some(RetryReason::Failure),
            retry_error: Some("redacted failure".to_string()),
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        records: HashMap::from([("lin-277".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("lowered retry limit should be reconciled");

    let execution = scheduler
        .execution(&IssueId::new("lin-277").expect("issue id should be valid"))
        .expect("execution should remain recorded");
    assert!(matches!(
        execution.state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
    assert_eq!(scheduler.workspace().persisted_retry_exhaustions, vec![1]);
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn terminal_retry_marker_is_cleared_when_tracker_state_is_terminal() {
    let tracker = FakeTracker {
        terminal: vec![tracker_issue("lin-275", "COE-275", "Done", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        retry_exhaustion: vec![RetryExhaustionRecord {
            issue: normalized_issue("lin-275", "COE-275", "Done"),
            normal_retry_count: 2,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("terminal retry marker recovery should succeed");

    assert_eq!(
        scheduler.workspace().cleared_retry_exhaustion,
        vec!["COE-275".to_string()]
    );
}

#[tokio::test]
async fn retry_exhaustion_stays_parked_while_tracker_issue_is_inactive() {
    let tracker = FakeTracker {
        states: HashMap::from([(
            "lin-277-exhausted".to_string(),
            tracker_state_snapshot(
                "lin-277-exhausted",
                "COE-277-EXHAUSTED",
                "Backlog",
                "backlog",
                0,
            ),
        )]),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        retry_exhaustion: vec![RetryExhaustionRecord {
            issue: normalized_issue("lin-277-exhausted", "COE-277-EXHAUSTED", "Backlog"),
            normal_retry_count: 1,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("inactive exhaustion recovery should succeed");
    let issue_id = IssueId::new("lin-277-exhausted").expect("issue id should be valid");
    let parked = scheduler
        .execution(&issue_id)
        .expect("exhausted issue should remain tracked");
    assert!(matches!(
        parked.state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));

    scheduler.tracker_mut().active = vec![tracker_issue(
        "lin-277-exhausted",
        "COE-277-EXHAUSTED",
        "In Progress",
        0,
    )];
    scheduler
        .tick(ts(60_200))
        .await
        .expect("reactivation should not bypass exhaustion");
    assert!(scheduler.worker().launches.is_empty());
    assert!(matches!(
        scheduler
            .execution(&issue_id)
            .expect("exhausted issue should remain tracked")
            .state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
}

#[tokio::test]
async fn inactive_retry_exhaustion_retries_failed_workspace_cleanup() {
    let recovered_workspace =
        workspace_record("COE-278-EXHAUSTED", "/tmp/recovered/COE-278-EXHAUSTED");
    let tracker = FakeTracker {
        states: HashMap::from([(
            "lin-278-exhausted".to_string(),
            tracker_state_snapshot(
                "lin-278-exhausted",
                "COE-278-EXHAUSTED",
                "Backlog",
                "backlog",
                0,
            ),
        )]),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-278-exhausted", "COE-278-EXHAUSTED", "Backlog"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        cleanup_results: VecDeque::from([
            Err(FakeError {
                message: "cleanup temporarily unavailable".to_string(),
                category: None,
                retry_after: None,
            }),
            Ok(()),
        ]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial inactive exhaustion recovery should succeed");
    scheduler
        .tick(ts(3_600_100))
        .await
        .expect("inactive exhaustion cleanup retry should succeed");

    assert_eq!(
        scheduler.workspace().failed_cleaned,
        vec![
            "COE-278-EXHAUSTED".to_string(),
            "COE-278-EXHAUSTED".to_string()
        ]
    );
    let issue_id = IssueId::new("lin-278-exhausted").expect("issue id should be valid");
    let parked = scheduler
        .execution(&issue_id)
        .expect("exhausted issue should remain tracked");
    assert!(matches!(
        parked.state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
}

#[tokio::test]
async fn recovery_restores_exhausted_retry_count_without_dispatching() {
    let recovered_workspace = workspace_record("COE-273", "/tmp/recovered/COE-273");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-273", "COE-273", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-273", "COE-273", "In Progress"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("recovery should preserve retry exhaustion");

    let execution = scheduler
        .execution(&IssueId::new("lin-273").expect("issue id should be valid"))
        .expect("recovered execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::Released);
    assert_eq!(execution.retry_count_override(), Some(1));
    assert!(matches!(
        execution.state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn recovery_reopens_exhausted_execution_after_retry_limit_increase() {
    let recovered_workspace = workspace_record("COE-279", "/tmp/workspaces/COE-279");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-279", "COE-279", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        retain_failed: true,
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-279", "COE-279", "In Progress"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: false,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        retry_exhaustion: vec![RetryExhaustionRecord {
            issue: normalized_issue("lin-279", "COE-279", "In Progress"),
            normal_retry_count: 1,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(2);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("raising the retry limit should reopen the recovered execution");

    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(scheduler.worker().launches[0].run.normal_retry_count, 2);

    let run = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &run,
                WorkerOutcomeKind::Failed,
                ts(200),
                Some("the reopened final retry failed".to_owned()),
                None,
            ),
        });
    scheduler
        .tick(ts(200))
        .await
        .expect("the reopened retry should exhaust the raised limit");

    let execution = scheduler
        .execution(&IssueId::new("lin-279").expect("issue id should be valid"))
        .expect("exhausted execution should remain tracked");
    assert_eq!(execution.retry_count_override(), Some(2));
    assert!(matches!(
        execution.state(),
        crate::opensymphony_orchestrator::SchedulerState::Released {
            reason: ReleaseReason::RetryExhausted,
            ..
        }
    ));
}

#[tokio::test]
async fn recovery_reopens_marker_only_exhaustion_with_consumed_retry_count() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-280", "COE-280", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        retain_failed: false,
        retry_exhaustion: vec![RetryExhaustionRecord {
            issue: normalized_issue("lin-280", "COE-280", "In Progress"),
            normal_retry_count: 1,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(2);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("marker-only exhaustion should reopen as a retry");

    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(scheduler.worker().launches[0].run.normal_retry_count, 2);
}

#[tokio::test]
async fn terminal_recovery_honors_failed_workspace_retention() {
    let recovered_workspace = workspace_record("COE-274", "/tmp/recovered/COE-274");
    let tracker = FakeTracker {
        terminal: vec![tracker_issue("lin-274", "COE-274", "Done", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        retain_failed: true,
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-274", "COE-274", "In Progress"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("terminal recovery should succeed");

    assert!(scheduler.workspace().cleaned.is_empty());
}

#[tokio::test]
async fn terminal_recovery_preserves_cancelled_workspace_policy() {
    let recovered_workspace = workspace_record("COE-275", "/tmp/recovered/COE-275");
    let tracker = FakeTracker {
        terminal: vec![tracker_issue("lin-275", "COE-275", "Done", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-275", "COE-275", "In Progress"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: true,
            completed_run: true,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 1,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_retry_attempts = Some(1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("cancelled terminal recovery should succeed");

    assert_eq!(
        scheduler.workspace().cleaned,
        vec![("COE-275".to_string(), true)]
    );
    assert!(scheduler.workspace().failed_cleaned.is_empty());
}

#[tokio::test]
async fn parked_recovered_issue_redispatches_when_tracker_reactivates() {
    // A leftover workspace for a non-active (Backlog) issue is recovered and
    // parked at startup. When the issue later moves back into an active
    // state, the 60s dispatch discovery must reopen the released execution
    // and dispatch it instead of waiting for the hourly full detail refresh.
    let recovered_workspace = workspace_record("COE-532", "/tmp/recovered/COE-532");
    let tracker = FakeTracker {
        states: HashMap::from([(
            "lin-532".to_string(),
            tracker_state_snapshot("lin-532", "COE-532", "Backlog", "backlog", 0),
        )]),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-532", "COE-532", "Backlog"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        records: HashMap::from([("lin-532".to_string(), recovered_workspace.clone())]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config());

    scheduler
        .tick(ts(100))
        .await
        .expect("recovery tick should succeed");

    let issue_id = IssueId::new("lin-532").expect("issue id should be valid");
    let parked = scheduler
        .execution(&issue_id)
        .expect("recovered issue should be parked");
    assert_eq!(parked.status(), SchedulerStatus::Released);
    match parked.state() {
        crate::opensymphony_orchestrator::SchedulerState::Released { reason, .. } => {
            assert_eq!(*reason, ReleaseReason::TrackerInactive);
        }
        other => panic!("expected released state, got {other:?}"),
    }
    assert!(scheduler.worker().launches.is_empty());

    scheduler.tracker_mut().active = vec![tracker_issue("lin-532", "COE-532", "In Progress", 0)];

    scheduler
        .tick(ts(60_200))
        .await
        .expect("dispatch discovery should reopen and dispatch the issue");

    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.worker().launches[0].issue.identifier.as_str(),
        "COE-532"
    );
    assert_eq!(
        scheduler.worker().launches[0].workspace.path,
        recovered_workspace.path
    );
    let running = scheduler
        .execution(&issue_id)
        .expect("dispatched issue should have an execution");
    assert_eq!(running.status(), SchedulerStatus::Running);
}

#[tokio::test]
async fn tracker_inactive_release_frees_the_per_state_slot() {
    let tracker = FakeTracker {
        active: vec![
            tracker_issue("lin-277", "COE-277", "In Progress", 0),
            tracker_issue("lin-278", "COE-278", "In Progress", 1),
        ],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config
        .max_concurrent_agents_by_state
        .insert("In Progress".to_string(), 1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should dispatch the first issue");

    scheduler.tracker_mut().active = vec![tracker_issue("lin-278", "COE-278", "In Progress", 1)];
    scheduler.tracker_mut().states.insert(
        "lin-277".to_string(),
        tracker_state_snapshot("lin-277", "COE-277", "Todo", "unstarted", 200),
    );

    scheduler
        .tick(ts(30_200))
        .await
        .expect("inactive reconciliation should release the running issue");

    let released = scheduler
        .execution(&IssueId::new("lin-277").expect("issue id should be valid"))
        .expect("released issue should still exist");
    assert_eq!(released.status(), SchedulerStatus::Released);
    match released.state() {
        crate::opensymphony_orchestrator::SchedulerState::Released { reason, .. } => {
            assert_eq!(*reason, ReleaseReason::TrackerInactive);
        }
        other => panic!("expected released state, got {other:?}"),
    }
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.worker().aborted[0].1,
        WorkerAbortReason::TrackerInactive
    );

    scheduler
        .tick(ts(60_200))
        .await
        .expect("dispatch discovery should replace the released issue");
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.worker().launches[1].issue.identifier.as_str(),
        "COE-278"
    );
}

#[tokio::test]
async fn running_count_follows_active_state_reconciliation() {
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-280", "COE-280", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_concurrent_agents = 3;
    config.stall_timeout_ms = None;
    config.active_states.push("Code Review".to_string());
    config
        .max_concurrent_agents_by_state
        .insert("In Progress".to_string(), 1);
    config
        .max_concurrent_agents_by_state
        .insert("Code Review".to_string(), 1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should dispatch the initial issue");

    scheduler.tracker_mut().active = vec![
        tracker_issue("lin-280", "COE-280", "Code Review", 0),
        tracker_issue("lin-281", "COE-281", "In Progress", 1),
        tracker_issue("lin-282", "COE-282", "Code Review", 2),
    ];
    scheduler.tracker_mut().states.insert(
        "lin-280".to_string(),
        tracker_state_snapshot("lin-280", "COE-280", "Code Review", "started", 200),
    );

    scheduler
        .tick(ts(30_200))
        .await
        .expect("running-state refresh should update running counts");

    scheduler
        .tick(ts(60_200))
        .await
        .expect("running-state refresh should run before dispatch discovery");

    scheduler
        .tick(ts(65_200))
        .await
        .expect("dispatch discovery should use the updated running counts");

    let refreshed = scheduler
        .execution(&IssueId::new("lin-280").expect("issue id should be valid"))
        .expect("original issue should still be running");
    assert_eq!(refreshed.status(), SchedulerStatus::Running);
    assert_eq!(refreshed.issue().state.name, "Code Review");
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler.worker().launches[1].issue.identifier.as_str(),
        "COE-281"
    );
    assert!(
        scheduler
            .execution(&IssueId::new("lin-282").expect("issue id should be valid"))
            .is_none()
    );
}

#[tokio::test]
async fn recovered_in_flight_run_restores_persisted_interrupt_intent() {
    let recovered_worker_id =
        WorkerId::new("worker-recovered-cancel").expect("worker id should be valid");
    let recovered_workspace = workspace_record("COE-493", "/tmp/recovered/COE-493");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-493", "COE-493", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-493", "COE-493", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: Some(HarnessInterruptReason::OperatorCancel),
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 0,
                repository_binding: None,
            }),
        }],
        records: HashMap::from([("lin-493".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("startup recovery should restore the active run");
    let execution = scheduler
        .execution(&IssueId::new("lin-493").expect("issue id should be valid"))
        .expect("recovered execution should exist");
    let interrupt = execution
        .interrupt()
        .expect("persisted interrupt intent should be restored");
    assert_eq!(
        interrupt.command.reason,
        HarnessInterruptReason::OperatorCancel
    );
    assert_eq!(
        interrupt.command.expected_next_state,
        crate::opensymphony_domain::HarnessInterruptExpectedNextState::Paused
    );
    assert_eq!(interrupt.status, HarnessInterruptStatus::Acknowledged);
    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert_eq!(
        scheduler.worker().interrupts[0].reason,
        HarnessInterruptReason::OperatorCancel
    );
}

#[tokio::test]
async fn terminal_detached_stdio_retry_preserves_workspace_without_consuming_capacity() {
    let recovered_workspace = workspace_record("COE-283-A", "/tmp/recovered/COE-283-A");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-283-b", "COE-283-B", "In Progress", 1)],
        terminal: vec![tracker_issue("lin-283-a", "COE-283-A", "Done", 0)],
        ..Default::default()
    };
    let id = WorkerId::new("old-worker").expect("valid id");
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-283-a", "COE-283-A", "In Progress"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 18,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("codex_app_server".to_string()),
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                conversation: conversation(&id),
                worker_id: id,
                normal_retry_count: 18,
                repository_binding: None,
            }),
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.max_concurrent_agents = 1;
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);
    // A fresh scan after bootstrap could mistake this process's own live
    // workspace for another interrupted run.
    scheduler.bootstrap(ts(100)).await.expect("bootstrap");
    scheduler.workspace_mut().recoveries.clear();
    for now in [100, 30_101, 3_600_101] {
        scheduler.tick(ts(now)).await.expect("reconcile");
        assert!(
            scheduler
                .execution(&IssueId::new("lin-283-a").expect("valid id"))
                .is_none()
        );
        assert!(scheduler.worker().interrupts.is_empty());
        assert!(scheduler.worker().aborted.is_empty());
        assert!(scheduler.workspace().cleaned.is_empty());
        assert!(scheduler.workspace().removed.is_empty());
        assert_eq!(scheduler.worker().launches.len(), 1);
        assert_eq!(
            scheduler.worker().launches[0].issue.identifier.as_str(),
            "COE-283-B"
        );
    }

    scheduler.tracker_mut().terminal.clear();
    scheduler
        .tracker_mut()
        .active
        .push(tracker_issue("lin-283-a", "COE-283-A", "In Progress", 0));
    scheduler.bootstrap(ts(3_700_101)).await.expect("reopen");
    let resumed = scheduler
        .worker()
        .launches
        .last()
        .expect("recovered launch");
    assert_eq!(resumed.run.worker_id.as_str(), "old-worker");
    assert_eq!(resumed.run.normal_retry_count, 18);
    assert_eq!(resumed.route.harness_kind, "codex_app_server");
}

#[tokio::test]
async fn recovery_does_not_count_released_issues_as_running_capacity() {
    let recovered_workspace = workspace_record("COE-283-A", "/tmp/recovered/COE-283-A");
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-283-b", "COE-283-B", "In Progress", 1)],
        states: HashMap::from([(
            "lin-283-a".to_string(),
            tracker_state_snapshot("lin-283-a", "COE-283-A", "Todo", "unstarted", 100),
        )]),
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-283-a", "COE-283-A", "In Progress"),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: None,
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config
        .max_concurrent_agents_by_state
        .insert("In Progress".to_string(), 1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("recovery tick should not reserve running capacity for released issues");

    let recovered = scheduler
        .execution(&IssueId::new("lin-283-a").expect("issue id should be valid"))
        .expect("recovered issue should still exist");
    assert_eq!(recovered.status(), SchedulerStatus::Released);
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.worker().launches[0].issue.identifier.as_str(),
        "COE-283-B"
    );
}

#[tokio::test]
async fn per_state_capacity_limits_dispatches_even_when_multiple_issues_are_ready() {
    let tracker = FakeTracker {
        active: vec![
            tracker_issue("lin-273", "COE-273", "In Progress", 0),
            tracker_issue("lin-274", "COE-274", "In Progress", 1),
        ],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config
        .max_concurrent_agents_by_state
        .insert("In Progress".to_string(), 1);
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler.tick(ts(100)).await.expect("tick should succeed");

    assert_eq!(scheduler.worker().launches.len(), 1);
    let running = scheduler
        .executions()
        .values()
        .filter(|execution| execution.status() == SchedulerStatus::Running)
        .count();
    let unclaimed = scheduler
        .executions()
        .values()
        .filter(|execution| execution.status() == SchedulerStatus::Unclaimed)
        .count();
    assert_eq!(running, 1);
    let snapshot = scheduler.snapshot(ts(101));
    assert_eq!(
        snapshot.dispatch_reasons.get("lin-274").map(String::as_str),
        Some("State capacity full (1/1)")
    );
    assert_eq!(unclaimed, 1);
}

#[tokio::test]
async fn detached_outcome_does_not_schedule_retry() {
    // When a worker reports a Detached outcome (stop/cancel failed or unsupported),
    // the scheduler should NOT schedule a retry to avoid duplicating still-active work.
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-300", "COE-300", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None; // Disable stall timeout to isolate the test
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should dispatch");

    let issue_id = IssueId::new("lin-300").expect("issue id should be valid");
    assert_eq!(
        scheduler.worker().launches.len(),
        1,
        "should have one launch"
    );

    let running = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: running.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &running,
                WorkerOutcomeKind::Detached,
                ts(200),
                Some("underlying run could not be stopped".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("detached outcome tick should succeed");

    let execution = scheduler
        .execution(&issue_id)
        .expect("execution should still exist");

    // Should be Released, not RetryQueued or Running
    assert_eq!(
        execution.status(),
        SchedulerStatus::Released,
        "detached outcome should release the execution"
    );
    match execution.state() {
        crate::opensymphony_orchestrator::SchedulerState::Released { reason, .. } => {
            assert_eq!(*reason, ReleaseReason::TrackerInactive);
        }
        other => panic!("expected released state, got {other:?}"),
    }

    // No retry should be scheduled
    assert!(execution.retry().is_none());
    // No new launches should have occurred
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.workspace().revoked_issue_resources,
        vec!["COE-300".to_string()]
    );
}

#[tokio::test]
async fn cancel_failed_outcome_does_not_schedule_retry() {
    // When a worker reports a CancelFailed outcome (cancel/stop was attempted but refused),
    // the scheduler should NOT schedule a retry to avoid duplicating still-active work.
    let tracker = FakeTracker {
        active: vec![tracker_issue("lin-301", "COE-301", "In Progress", 0)],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.stall_timeout_ms = None; // Disable stall timeout to isolate the test
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("first tick should dispatch");

    let issue_id = IssueId::new("lin-301").expect("issue id should be valid");
    let running = scheduler.worker().launches[0].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: running.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &running,
                WorkerOutcomeKind::CancelFailed,
                ts(200),
                Some("cancel/stop was refused by runtime".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("cancel-failed outcome tick should succeed");

    let execution = scheduler
        .execution(&issue_id)
        .expect("execution should still exist");

    // Should be Released, not RetryQueued
    assert_eq!(execution.status(), SchedulerStatus::Released);
    // No retry should be scheduled
    assert!(execution.retry().is_none());
    // No new launches should have occurred
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.workspace().revoked_issue_resources,
        vec!["COE-301".to_string()]
    );
}

#[tokio::test]
async fn repository_binding_outcome_blocks_before_workspace_creation() {
    let mut issue = tracker_issue("lin-repo-missing", "COE-548-MISSING", "In Progress", 0);
    issue.project_id = Some("project-id".to_string());
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("missing binding should be a durable blocked candidate");

    let issue_id = IssueId::new("lin-repo-missing").expect("issue id should be valid");
    let execution = scheduler
        .execution(&issue_id)
        .expect("blocked issue should remain observable");
    assert!(matches!(
        execution.issue().repository_binding,
        Some(RepositoryBindingOutcome::MissingBinding)
    ));
    assert!(scheduler.workspace().ensured.is_empty());
    assert!(scheduler.worker().launches.is_empty());
}

#[tokio::test]
async fn unlabeled_parent_remains_repository_neutral() {
    let mut issue = tracker_issue("lin-repo-parent", "COE-548-PARENT", "In Progress", 0);
    issue.project_id = Some("project-id".to_string());
    issue.sub_issues = vec![TrackerIssueRef {
        id: "lin-repo-parent-child".to_string(),
        identifier: "COE-548-CHILD".to_string(),
        title: Some("Child".to_string()),
        url: Some("https://linear.app/trilogy-ai-coe/issue/COE-548-CHILD".to_string()),
        state: "Done".to_string(),
        state_kind: TrackerIssueStateKind::Completed,
    }];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("unlabeled parent should be observable without a binding failure");

    let execution = scheduler
        .execution(&IssueId::new("lin-repo-parent").expect("issue id should be valid"))
        .expect("parent execution should remain observable");
    assert_eq!(execution.issue().repository_binding, None);
}

#[tokio::test]
async fn newly_parented_running_issue_is_superseded_without_relaunch() {
    let mut issue = tracker_issue(
        "lin-repo-parent-refresh",
        "COE-548-PARENT-REFRESH",
        "In Progress",
        0,
    );
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial repository-bound run should launch");

    let mut refreshed = tracker_state_snapshot(
        "lin-repo-parent-refresh",
        "COE-548-PARENT-REFRESH",
        "In Progress",
        "started",
        30_000,
    );
    refreshed.is_parent = true;
    scheduler
        .tracker_mut()
        .states
        .insert("lin-repo-parent-refresh".to_string(), refreshed);

    scheduler
        .tick(ts(30_100))
        .await
        .expect("running parenthood change should reconcile");

    let execution = scheduler
        .execution(&IssueId::new("lin-repo-parent-refresh").expect("issue id should be valid"))
        .expect("replacement execution should remain observable");
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.workspace().removed,
        vec!["COE-548-PARENT-REFRESH"]
    );
    assert_eq!(execution.status(), SchedulerStatus::Unclaimed);
    assert!(execution.workspace().is_none());
    assert_eq!(execution.issue().repository_binding, None);
}

#[tokio::test]
async fn newly_parented_legacy_issue_is_neutralized_before_default_routing() {
    let mut issue = tracker_issue(
        "lin-repo-legacy-parent-refresh",
        "COE-548-LEGACY-PARENT-REFRESH",
        "In Progress",
        0,
    );
    issue.project_id = Some("project-id".to_string());
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let routing = repository_routing();
    let mut config = scheduler_config();
    config.repository_routing = Some(RepositoryRouting {
        mode: RepositoryRoutingMode::LegacySingle,
        legacy_repository: Some("one".to_string()),
        ..routing
    });
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("legacy issue should initially use its configured default");
    assert_eq!(scheduler.worker().launches.len(), 1);

    let mut refreshed = tracker_state_snapshot(
        "lin-repo-legacy-parent-refresh",
        "COE-548-LEGACY-PARENT-REFRESH",
        "In Progress",
        "started",
        30_000,
    );
    refreshed.is_parent = true;
    scheduler
        .tracker_mut()
        .states
        .insert("lin-repo-legacy-parent-refresh".to_string(), refreshed);

    scheduler
        .tick(ts(30_100))
        .await
        .expect("legacy parenthood change should reconcile");

    let execution = scheduler
        .execution(
            &IssueId::new("lin-repo-legacy-parent-refresh").expect("issue id should be valid"),
        )
        .expect("neutralized parent should remain observable");
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.workspace().removed,
        vec!["COE-548-LEGACY-PARENT-REFRESH".to_string()]
    );
    assert_eq!(execution.status(), SchedulerStatus::Unclaimed);
    assert!(execution.workspace().is_none());
    assert_eq!(execution.issue().repository_binding, None);
}

#[tokio::test]
async fn binding_supersession_restores_execution_when_abort_fails() {
    let mut issue = tracker_issue("lin-repo-abort", "COE-548-ABORT", "In Progress", 0);
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker {
        abort_results: VecDeque::from([Err(FakeError {
            message: "abort failed".to_string(),
            category: None,
            retry_after: None,
        })]),
        ..Default::default()
    };
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("initial repository-bound run should launch");
    let old_worker_id = scheduler.worker().launches[0].run.worker_id.clone();
    scheduler.tracker_mut().active[0].labels = vec!["repo:two".to_string()];
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: old_worker_id,
            observed_at: ts(3_600_050),
            event_id: Some("abort-failure-late-event".to_string()),
            event_kind: Some("runtime_event".to_string()),
            summary: Some("metadata must remain until local abort succeeds".to_string()),
            payload: None,
        });

    assert!(scheduler.tick(ts(3_600_100)).await.is_err());
    let issue_id = IssueId::new("lin-repo-abort").expect("issue id should be valid");
    let execution = scheduler
        .execution(&issue_id)
        .expect("old execution must remain tracked after abort failure");
    assert_eq!(execution.status(), SchedulerStatus::Running);
    assert_eq!(
        execution
            .conversation()
            .and_then(|conversation| conversation.last_event_id.as_deref()),
        Some("abort-failure-late-event")
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(scheduler.worker().aborted.len(), 1);
}

#[tokio::test]
async fn recovery_fences_persisted_binding_before_superseding_it() {
    let recovered_worker_id =
        WorkerId::new("worker-recovered-binding").expect("worker id should be valid");
    let recovered_workspace =
        workspace_record("COE-548-RECOVERY", "/tmp/recovered/COE-548-RECOVERY");
    let old_binding = match repository_routing().resolve(
        &["repo:two".to_string()],
        Some("project-id"),
        None,
        false,
    ) {
        RepositoryBindingOutcome::Resolved(binding) => binding,
        outcome => panic!("expected persisted binding, got {outcome:?}"),
    };
    let tracker = FakeTracker {
        active: vec![{
            let mut issue =
                tracker_issue("lin-repo-recovery", "COE-548-RECOVERY", "In Progress", 0);
            issue.project_id = Some("project-id".to_string());
            issue.labels = vec!["repo:one".to_string()];
            issue
        }],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue("lin-repo-recovery", "COE-548-RECOVERY", "In Progress"),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 0,
                repository_binding: Some(old_binding),
            }),
        }],
        records: HashMap::from([("lin-repo-recovery".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("binding-drift recovery should reattach then supersede");

    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.worker().aborted[0].1,
        WorkerAbortReason::BindingSuperseded
    );
    let execution = scheduler
        .execution(&IssueId::new("lin-repo-recovery").expect("issue id should be valid"))
        .expect("replacement execution should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::Running);
    assert_eq!(
        execution
            .current_run()
            .expect("replacement run should be active")
            .repository_binding
            .as_ref()
            .map(|binding: &RepositoryBinding| binding.alias.as_str()),
        Some("one")
    );
}

#[tokio::test]
async fn legacy_recovery_backfills_binding_before_drift_comparison() {
    let recovered_worker_id =
        WorkerId::new("worker-legacy-recovery").expect("worker id should be valid");
    let recovered_workspace = workspace_record(
        "COE-548-LEGACY-RECOVERY",
        "/tmp/recovered/COE-548-LEGACY-RECOVERY",
    );
    let historical_binding = RepositoryBinding {
        alias: "one".to_string(),
        repository: RepositoryIdentity {
            id: CanonicalRepositoryId::new("github:one").expect("repository id should be valid"),
            safe_remote_fingerprint: SafeRemoteFingerprint::from_remote(
                "github",
                Some("one"),
                "https://github.com/example/repository",
            )
            .expect("fingerprint should be valid"),
        },
        config_generation: "config-test".to_string(),
        inventory_generation: "inventory-test".to_string(),
    };
    let mut recovered_issue = normalized_issue(
        "lin-legacy-recovery",
        "COE-548-LEGACY-RECOVERY",
        "In Progress",
    );
    recovered_issue.repository_binding = Some(RepositoryBindingOutcome::Resolved(
        historical_binding.clone(),
    ));
    let tracker = FakeTracker {
        active: vec![tracker_issue(
            "lin-legacy-recovery",
            "COE-548-LEGACY-RECOVERY",
            "In Progress",
            0,
        )],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: recovered_issue,
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 0,
                repository_binding: Some(historical_binding),
            }),
        }],
        records: HashMap::from([("lin-legacy-recovery".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    let routing = repository_routing();
    config.repository_routing = Some(RepositoryRouting {
        mode: RepositoryRoutingMode::LegacySingle,
        legacy_repository: Some("one".to_string()),
        ..routing
    });
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("legacy recovery should reattach without binding drift");

    assert_eq!(scheduler.worker().launches.len(), 1);
    assert!(scheduler.worker().aborted.is_empty());
    let execution = scheduler
        .execution(&IssueId::new("lin-legacy-recovery").expect("issue id should be valid"))
        .expect("recovered execution should remain tracked");
    assert_eq!(
        execution
            .current_run()
            .and_then(|run| run.repository_binding.as_ref())
            .map(|binding| binding.alias.as_str()),
        Some("one")
    );
}

#[tokio::test]
async fn externally_persisted_retry_rehydrates_without_a_workspace() {
    let mut tracker_issue = tracker_issue(
        "lin-retry-external",
        "COE-548-RETRY-EXTERNAL",
        "In Progress",
        0,
    );
    tracker_issue.project_id = Some("project-id".to_string());
    tracker_issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![tracker_issue],
        ..Default::default()
    };
    let routing = repository_routing();
    let binding = match routing.resolve(&["repo:one".to_string()], Some("project-id"), None, false)
    {
        RepositoryBindingOutcome::Resolved(binding) => binding,
        outcome => panic!("expected retry binding, got {outcome:?}"),
    };
    let mut pending_issue = normalized_issue(
        "lin-retry-external",
        "COE-548-RETRY-EXTERNAL",
        "In Progress",
    );
    pending_issue.project_id = Some("project-id".to_string());
    pending_issue.repository_binding = Some(RepositoryBindingOutcome::Resolved(binding));
    let workspace = FakeWorkspace {
        retry_pending_recoveries: vec![RetryPendingRecord {
            issue: pending_issue.clone(),
            retry: RetryEntry {
                issue_id: pending_issue.id.clone(),
                identifier: pending_issue.identifier.clone(),
                attempt: RetryAttempt::new(1).expect("retry attempt should be valid"),
                normal_retry_count: 1,
                scheduled_at: ts(50),
                due_at: ts(100),
                reason: RetryReason::Failure,
                error: Some("persisted outside the old workspace".to_string()),
            },
        }],
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(routing);
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("external retry state should rehydrate and dispatch");

    assert_eq!(
        scheduler.workspace().ensured,
        vec!["COE-548-RETRY-EXTERNAL"]
    );
    assert_eq!(
        scheduler.workspace().cleared_retry_pending,
        vec!["lin-retry-external".to_string()]
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(scheduler.worker().launches[0].run.normal_retry_count, 1);
}

#[tokio::test]
async fn external_retry_marker_merges_into_metadata_only_workspace_recovery() {
    let issue_id = IssueId::new("lin-retry-workspace").expect("issue id should be valid");
    let recovered_workspace = workspace_record(
        "COE-548-RETRY-WORKSPACE",
        "/tmp/recovered/COE-548-RETRY-WORKSPACE",
    );
    let pending_issue =
        normalized_issue(issue_id.as_str(), "COE-548-RETRY-WORKSPACE", "In Progress");
    let tracker = FakeTracker {
        active: vec![tracker_issue(
            issue_id.as_str(),
            "COE-548-RETRY-WORKSPACE",
            "In Progress",
            0,
        )],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: pending_issue.clone(),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        retry_pending_recoveries: vec![RetryPendingRecord {
            issue: pending_issue.clone(),
            retry: RetryEntry {
                issue_id: issue_id.clone(),
                identifier: pending_issue.identifier.clone(),
                attempt: RetryAttempt::new(2).expect("retry attempt should be valid"),
                normal_retry_count: 2,
                scheduled_at: ts(50),
                due_at: ts(100),
                reason: RetryReason::Failure,
                error: Some("replacement workspace was prepared".to_string()),
            },
        }],
        records: HashMap::from([(issue_id.to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        tracker,
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    scheduler
        .tick(ts(100))
        .await
        .expect("metadata-only retry recovery should dispatch");

    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(scheduler.worker().launches[0].run.normal_retry_count, 2);
    assert_eq!(scheduler.workspace().persisted_retry_counts, vec![2]);
    assert_eq!(
        scheduler.workspace().cleared_retry_pending,
        vec![issue_id.to_string()]
    );
}

#[tokio::test]
async fn metadata_only_retry_recovery_rematerializes_after_binding_drift() {
    let issue_id = IssueId::new("lin-retry-drift").expect("issue id should be valid");
    let recovered_workspace =
        workspace_record("COE-548-RETRY-DRIFT", "/tmp/recovered/COE-548-RETRY-DRIFT");
    let routing = repository_routing();
    let old_binding =
        match routing.resolve(&["repo:one".to_string()], Some("project-id"), None, false) {
            RepositoryBindingOutcome::Resolved(binding) => binding,
            outcome => panic!("expected old retry binding, got {outcome:?}"),
        };
    let pending_issue = {
        let mut issue = normalized_issue(issue_id.as_str(), "COE-548-RETRY-DRIFT", "In Progress");
        issue.project_id = Some("project-id".to_string());
        issue.repository_binding = Some(RepositoryBindingOutcome::Resolved(old_binding));
        issue
    };
    let mut tracker_issue =
        tracker_issue(issue_id.as_str(), "COE-548-RETRY-DRIFT", "In Progress", 0);
    tracker_issue.project_id = Some("project-id".to_string());
    tracker_issue.labels = vec!["repo:two".to_string()];
    let tracker = FakeTracker {
        active: vec![tracker_issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: pending_issue.clone(),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: false,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: None,
            interrupt_reason: None,
            recovered_run: None,
        }],
        retry_pending_recoveries: vec![RetryPendingRecord {
            issue: pending_issue.clone(),
            retry: RetryEntry {
                issue_id: issue_id.clone(),
                identifier: pending_issue.identifier.clone(),
                attempt: RetryAttempt::new(1).expect("retry attempt should be valid"),
                normal_retry_count: 1,
                scheduled_at: ts(50),
                due_at: ts(100),
                reason: RetryReason::Failure,
                error: Some("binding changed before start_run".to_string()),
            },
        }],
        records: HashMap::from([(issue_id.to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let mut config = scheduler_config();
    config.repository_routing = Some(routing);
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, FakeWorker::default(), config);

    scheduler
        .tick(ts(100))
        .await
        .expect("binding-drift retry recovery should rematerialize safely");

    assert_eq!(
        scheduler.workspace().removed,
        vec!["COE-548-RETRY-DRIFT".to_string()]
    );
    assert_eq!(
        scheduler.workspace().ensured,
        vec!["COE-548-RETRY-DRIFT".to_string()]
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_eq!(
        scheduler.worker().launches[0]
            .run
            .repository_binding
            .as_ref()
            .map(|binding| binding.alias.as_str()),
        Some("two")
    );
}

#[tokio::test]
async fn external_retry_marker_is_cleared_without_live_tracker_proof() {
    let issue = normalized_issue("lin-retry-stale", "COE-548-RETRY-STALE", "In Progress");
    let workspace = FakeWorkspace {
        retry_pending_recoveries: vec![RetryPendingRecord {
            issue: issue.clone(),
            retry: RetryEntry {
                issue_id: issue.id.clone(),
                identifier: issue.identifier.clone(),
                attempt: RetryAttempt::new(1).expect("retry attempt should be valid"),
                normal_retry_count: 1,
                scheduled_at: ts(50),
                due_at: ts(100),
                reason: RetryReason::Failure,
                error: None,
            },
        }],
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        FakeTracker::default(),
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    scheduler
        .tick(ts(100))
        .await
        .expect("stale external retry should be parked");

    assert!(scheduler.execution(&issue.id).is_none());
    assert!(scheduler.worker().launches.is_empty());
    assert_eq!(
        scheduler.workspace().cleared_retry_pending,
        vec![issue.id.to_string()]
    );
}

#[tokio::test]
async fn dispatch_adopts_all_workers_before_returning_clear_error() {
    let tracker = FakeTracker {
        active: vec![
            tracker_issue("lin-first", "COE-548-FIRST", "In Progress", 0),
            tracker_issue("lin-second", "COE-548-SECOND", "In Progress", 0),
        ],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        clear_retry_pending_results: VecDeque::from([
            Err(FakeError {
                message: "first retry marker clear failed".to_string(),
                category: None,
                retry_after: None,
            }),
            Ok(()),
        ]),
        ..Default::default()
    };
    let mut scheduler = Scheduler::new(
        tracker,
        workspace,
        FakeWorker::default(),
        scheduler_config(),
    );

    assert!(scheduler.tick(ts(100)).await.is_err());
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-first").expect("issue id should be valid"))
            .expect("first execution should be retained")
            .status(),
        SchedulerStatus::Running
    );
    let second_run = scheduler.worker().launches[1].run.clone();
    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::Finished {
            worker_id: second_run.worker_id.clone(),
            outcome: WorkerOutcomeRecord::from_run(
                &second_run,
                WorkerOutcomeKind::Succeeded,
                ts(200),
                Some("second worker completed".to_string()),
                None,
            ),
        });

    scheduler
        .tick(ts(200))
        .await
        .expect("adopted second worker should process its event");
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-second").expect("issue id should be valid"))
            .expect("second execution should be retained")
            .status(),
        SchedulerStatus::RetryQueued
    );
}

#[tokio::test]
async fn legacy_recovery_rematerializes_without_persisted_binding_proof() {
    let recovered_worker_id =
        WorkerId::new("worker-unproven-legacy-recovery").expect("worker id should be valid");
    let recovered_workspace = workspace_record(
        "COE-548-LEGACY-UNPROVEN",
        "/tmp/recovered/COE-548-LEGACY-UNPROVEN",
    );
    let tracker = FakeTracker {
        active: vec![{
            let mut issue = tracker_issue(
                "lin-legacy-unproven",
                "COE-548-LEGACY-UNPROVEN",
                "In Progress",
                0,
            );
            issue.project_id = Some("project-id".to_string());
            issue
        }],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue(
                "lin-legacy-unproven",
                "COE-548-LEGACY-UNPROVEN",
                "In Progress",
            ),
            workspace: recovered_workspace.clone(),
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 0,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 0,
                repository_binding: None,
            }),
        }],
        records: HashMap::from([("lin-legacy-unproven".to_string(), recovered_workspace)]),
        ..Default::default()
    };
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    let routing = repository_routing();
    config.repository_routing = Some(RepositoryRouting {
        mode: RepositoryRoutingMode::LegacySingle,
        legacy_repository: Some("one".to_string()),
        ..routing
    });
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("unproven legacy recovery should rematerialize safely");

    assert_eq!(
        scheduler.workspace().removed,
        vec!["COE-548-LEGACY-UNPROVEN"]
    );
    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.worker().aborted[0].1,
        WorkerAbortReason::BindingSuperseded
    );
    assert_eq!(scheduler.worker().launches.len(), 1);
    assert_ne!(
        scheduler.worker().launches[0].run.worker_id,
        recovered_worker_id
    );
}

#[tokio::test]
async fn unproven_recovery_keeps_workspace_and_worker_until_stop_acknowledges() {
    let recovered_worker_id =
        WorkerId::new("worker-unproven-stop-pending").expect("worker id should be valid");
    let recovered_workspace = workspace_record(
        "COE-548-LEGACY-STOP-PENDING",
        "/tmp/recovered/COE-548-LEGACY-STOP-PENDING",
    );
    let tracker = FakeTracker {
        active: vec![{
            let mut issue = tracker_issue(
                "lin-legacy-stop-pending",
                "COE-548-LEGACY-STOP-PENDING",
                "In Progress",
                0,
            );
            issue.project_id = Some("project-id".to_string());
            issue
        }],
        ..Default::default()
    };
    let workspace = FakeWorkspace {
        recoveries: vec![RecoveryRecord {
            issue: normalized_issue(
                "lin-legacy-stop-pending",
                "COE-548-LEGACY-STOP-PENDING",
                "In Progress",
            ),
            workspace: recovered_workspace,
            successful_run: false,
            cancelled_run: false,
            completed_run: false,
            had_in_flight_run: true,
            pending_retry: false,
            normal_retry_count: 18,
            retry_scheduled_at: None,
            retry_due_at: None,
            retry_reason: None,
            retry_error: None,
            harness_kind: Some("openhands_agent_server".to_string()),
            interrupt_reason: None,
            recovered_run: Some(RecoveredRun {
                worker_id: recovered_worker_id.clone(),
                conversation: conversation(&recovered_worker_id),
                normal_retry_count: 18,
                repository_binding: None,
            }),
        }],
        ..Default::default()
    };
    let mut worker = FakeWorker::default();
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: false,
            detail: Some("stop still pending".to_string()),
            timed_out: false,
        }));
    worker
        .interrupt_results
        .push_back(Ok(WorkerInterruptAcknowledgement {
            accepted: false,
            detail: Some("stop still pending".to_string()),
            timed_out: false,
        }));
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("failed stop should retain the old generation");

    assert!(scheduler.workspace().removed.is_empty());
    assert!(scheduler.worker().launches.is_empty());
    assert_eq!(scheduler.worker().interrupts.len(), 2);
    assert_eq!(scheduler.worker().aborted.len(), 0);
    let execution = scheduler
        .execution(&IssueId::new("lin-legacy-stop-pending").expect("issue id"))
        .expect("old generation should remain tracked");
    assert_eq!(execution.status(), SchedulerStatus::Running);
    let run = execution.current_run().expect("pending stop retains retry");
    assert_eq!(run.attempt.map(|attempt| attempt.get()), Some(18));
    assert_eq!(run.normal_retry_count, 18);
}

#[tokio::test]
async fn alias_only_binding_mutation_supersedes_running_generation() {
    let mut issue = tracker_issue("lin-repo-alias", "COE-548-ALIAS", "In Progress", 0);
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut routing = repository_routing();
    let identity = routing
        .inventory
        .get("one")
        .expect("repository one should exist")
        .identity
        .clone();
    routing.inventory.insert(
        "alias".to_string(),
        RepositoryInventoryEntry {
            alias: "alias".to_string(),
            identity: identity.clone(),
        },
    );
    let mut config = scheduler_config();
    config.repository_routing = Some(routing);
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler.tick(ts(100)).await.expect("initial dispatch");
    scheduler.tracker_mut().active[0].labels = vec!["repo:alias".to_string()];
    scheduler
        .tick(ts(3_600_100))
        .await
        .expect("alias-only binding refresh should supersede the run");

    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler
            .execution(&IssueId::new("lin-repo-alias").expect("issue id should be valid"))
            .expect("execution should remain tracked")
            .issue()
            .repository_binding
            .as_ref()
            .and_then(RepositoryBindingOutcome::resolved_binding)
            .map(|binding| binding.alias.as_str()),
        Some("alias")
    );
}

#[tokio::test]
async fn claimed_repository_binding_is_immutable_and_stale_events_are_ignored() {
    let mut issue = tracker_issue("lin-repo-change", "COE-548-CHANGE", "In Progress", 0);
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.repository_routing = Some(repository_routing());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("valid repository binding should launch");
    let old_run = scheduler.worker().launches[0].run.clone();
    let old_binding = old_run
        .repository_binding
        .clone()
        .expect("claim should persist repository binding");

    scheduler.tracker_mut().active[0].labels = vec!["repo:two".to_string()];
    scheduler
        .tick(ts(3_600_100))
        .await
        .expect("binding mutation should supersede the old generation");

    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.worker().aborted[0].1,
        WorkerAbortReason::BindingSuperseded
    );
    assert_ne!(
        scheduler.worker().launches[1]
            .run
            .repository_binding
            .as_ref()
            .expect("replacement claim should persist binding")
            .repository
            .id,
        old_binding.repository.id
    );
    assert_eq!(scheduler.workspace().removed, vec!["COE-548-CHANGE"]);

    scheduler
        .worker_mut()
        .updates
        .push_back(WorkerUpdate::RuntimeEvent {
            worker_id: old_run.worker_id,
            observed_at: ts(3_600_200),
            event_id: Some("late-old-generation-event".to_string()),
            event_kind: Some("late_event".to_string()),
            summary: Some("must be ignored".to_string()),
            payload: None,
        });
    scheduler
        .tick(ts(3_600_200))
        .await
        .expect("late old-generation events should be ignored");

    let issue_id = IssueId::new("lin-repo-change").expect("issue id should be valid");
    let replacement = scheduler
        .execution(&issue_id)
        .expect("replacement execution should remain tracked");
    assert_eq!(
        replacement
            .conversation()
            .expect("replacement conversation should exist")
            .last_event_id,
        None
    );
}

#[tokio::test]
async fn binding_supersession_precedes_simultaneous_merging_transition() {
    let mut issue = tracker_issue("lin-repo-merging", "COE-548-MERGING", "Human Review", 0);
    issue.project_id = Some("project-id".to_string());
    issue.labels = vec!["repo:one".to_string()];
    let tracker = FakeTracker {
        active: vec![issue],
        ..Default::default()
    };
    let workspace = FakeWorkspace::default();
    let worker = FakeWorker::default();
    let mut config = scheduler_config();
    config.dispatch.waiting_states.clear();
    config.repository_routing = Some(repository_routing());
    config.active_states.push("Human Review".to_string());
    config.active_states.push("Merging".to_string());
    config.stall_timeout_ms = None;
    let mut scheduler = Scheduler::new(tracker, workspace, worker, config);

    scheduler
        .tick(ts(100))
        .await
        .expect("Human Review worker should launch");
    scheduler.tracker_mut().active[0].state = "Merging".to_string();
    scheduler.tracker_mut().active[0].labels = vec!["repo:two".to_string()];

    scheduler
        .tick(ts(3_600_100))
        .await
        .expect("binding supersession should handle simultaneous Merging");

    assert_eq!(scheduler.worker().aborted.len(), 1);
    assert_eq!(
        scheduler.worker().aborted[0].1,
        WorkerAbortReason::BindingSuperseded
    );
    assert_eq!(scheduler.worker().interrupts.len(), 1);
    assert_eq!(
        scheduler.worker().interrupts[0].reason,
        HarnessInterruptReason::SchedulerAbort
    );
    assert_eq!(scheduler.worker().launches.len(), 2);
    assert_eq!(scheduler.worker().launches[1].issue.state.name, "Merging");
}

/// One issue driven through ticks. Each launched worker finishes on the next
/// tick; `work` makes that run change something.
struct WaitSim {
    scheduler: Scheduler<FakeTracker, FakeWorkspace, FakeWorker>,
    config: SchedulerConfig,
    now: u64,
    finished: usize,
    earlier_launches: usize,
    revision: u64,
    work: bool,
    then_wait: Option<WorkerDisposition>,
    outcome: WorkerOutcomeKind,
    tokens_per_run: u64,
    /// Providers report cumulative totals per conversation.
    conversation_tokens: BTreeMap<WorkerId, u64>,
}

const POLL_MS: u64 = 5_000;
const MINUTE_MS: u64 = 60_000;

impl WaitSim {
    fn new(state: &str) -> Self {
        Self::with_policy(state, DispatchPolicy::default())
    }

    fn with_policy(state: &str, dispatch: DispatchPolicy) -> Self {
        let mut config = scheduler_config();
        config.active_states = vec!["In Progress".to_owned(), "Human Review".to_owned()];
        config.dispatch = dispatch;
        config.stall_timeout_ms = None;
        let mut sim = Self {
            scheduler: Scheduler::new(
                FakeTracker::default(),
                FakeWorkspace {
                    content: Some("0".to_owned()),
                    ..Default::default()
                },
                FakeWorker::default(),
                config.clone(),
            ),
            config,
            now: 1_000,
            finished: 0,
            earlier_launches: 0,
            revision: 0,
            work: false,
            then_wait: None,
            outcome: WorkerOutcomeKind::Succeeded,
            tokens_per_run: 0,
            conversation_tokens: BTreeMap::new(),
        };
        sim.set_state(state);
        sim
    }

    fn set_state(&mut self, state: &str) {
        let terminal = state == "Done";
        let kind = if terminal { "completed" } else { "started" };
        let snapshot = tracker_state_snapshot("lin-30", "COE-30", state, kind, self.now);
        let issue = tracker_issue("lin-30", "COE-30", state, 0);
        let tracker = self.scheduler.tracker_mut();
        tracker.states.insert("lin-30".to_owned(), snapshot);
        tracker.active = Vec::new();
        tracker.terminal = Vec::new();
        if terminal {
            tracker.terminal.push(issue);
        } else {
            tracker.active.push(issue);
        }
    }

    fn event(&mut self, id: &str, kind: ExternalEventKind) {
        let event = ExternalEvent {
            id: id.to_owned(),
            kind,
            at: Some(ts(self.now)),
            worker_identity: false,
        };
        self.scheduler.tracker_mut().external_events.push(event);
    }

    async fn poll(&mut self) {
        self.now += POLL_MS;
        self.finish_runs();
        self.scheduler.tick(ts(self.now)).await.expect("tick");
    }

    fn finish_runs(&mut self) {
        let runs = self.scheduler.worker().launches[self.finished..]
            .iter()
            .map(|launch| launch.run.clone())
            .collect::<Vec<_>>();
        self.finished += runs.len();
        for run in runs {
            if std::mem::take(&mut self.work) {
                self.revision += 1;
                let workspace = self.scheduler.workspace_mut();
                workspace.content = Some(self.revision.to_string());
                workspace.dispositions.extend(self.then_wait.take());
            }
            let updates = &mut self.scheduler.worker_mut().updates;
            if self.tokens_per_run > 0 {
                let total = self
                    .conversation_tokens
                    .entry(run.worker_id.clone())
                    .or_default();
                *total += self.tokens_per_run;
                updates.push_back(WorkerUpdate::TokenUsageUpdate {
                    worker_id: run.worker_id.clone(),
                    input_tokens: *total,
                    output_tokens: 0,
                    cache_read_tokens: 0,
                    total_tokens: *total,
                });
            }
            updates.push_back(WorkerUpdate::Finished {
                worker_id: run.worker_id.clone(),
                outcome: WorkerOutcomeRecord::from_run(
                    &run,
                    self.outcome,
                    ts(self.now),
                    None,
                    None,
                ),
            });
        }
    }

    async fn run_minutes(&mut self, minutes: u64) {
        for _ in 0..minutes * MINUTE_MS / POLL_MS {
            self.poll().await;
        }
    }

    /// Replace the process, keeping only what was written to disk.
    fn restart(&mut self, stale_continuation: bool) {
        self.earlier_launches += self.scheduler.worker().launches.len();
        self.finished = 0;
        let old_tracker = std::mem::take(self.scheduler.tracker_mut());
        let mut workspace = FakeWorkspace {
            durable_state: self.scheduler.workspace().durable_state.clone(),
            content: self.scheduler.workspace().content.clone(),
            ..Default::default()
        };
        if stale_continuation {
            let issue = normalized_issue("lin-30", "COE-30", &old_tracker.active[0].state);
            workspace.retry_pending_recoveries.push(RetryPendingRecord {
                retry: RetryEntry {
                    issue_id: issue.id.clone(),
                    identifier: issue.identifier.clone(),
                    attempt: RetryAttempt::new(4_671).expect("attempt"),
                    normal_retry_count: 4_671,
                    scheduled_at: ts(self.now - 1_000),
                    due_at: ts(self.now),
                    reason: RetryReason::Continuation,
                    error: None,
                },
                issue,
            });
        }
        self.scheduler = Scheduler::new(
            old_tracker,
            workspace,
            FakeWorker::default(),
            self.config.clone(),
        );
    }

    fn launches(&self) -> usize {
        self.earlier_launches + self.scheduler.worker().launches.len()
    }

    fn wait(&self) -> Option<IssueWait> {
        self.scheduler.snapshot(ts(self.now)).issues[0].wait.clone()
    }

    fn wait_reason(&self) -> Option<WaitReason> {
        self.wait().map(|wait| wait.reason)
    }
}

fn waiting_for(reason: WaitReason) -> WorkerDisposition {
    WorkerDisposition {
        waiting_for: reason,
        detail: "external change required".to_owned(),
        wake_at: None,
    }
}

/// The dispatch rules of 4.2.3: every active issue continues forever.
fn unbounded_dispatch() -> DispatchPolicy {
    DispatchPolicy {
        waiting_states: Default::default(),
        max_no_progress_continuations: u32::MAX,
        max_consecutive_failures: u32::MAX,
        ..DispatchPolicy::default()
    }
}

/// An issue that ran once and reported the given wait.
async fn parked_after_one_run(reason: WaitReason) -> WaitSim {
    let mut sim = WaitSim::new("In Progress");
    sim.work = true;
    sim.then_wait = Some(waiting_for(reason));
    sim.run_minutes(5).await;
    assert_eq!(sim.launches(), 1);
    assert_eq!(sim.wait_reason(), Some(reason));
    sim
}

#[tokio::test]
async fn unchanged_human_review_never_dispatches_a_model_worker() {
    let mut sim = WaitSim::new("Human Review");
    // 10,000 polls at the pilot's 5-second interval cover almost 14 hours.
    for _ in 0..10_000 {
        sim.poll().await;
    }
    assert_eq!(sim.launches(), 0);
    assert_eq!(sim.wait_reason(), Some(WaitReason::Human));
    let snapshot = sim.scheduler.snapshot(ts(sim.now));
    assert_eq!(snapshot.daemon.retry_queue_count, 0);
    // At most one observation a minute, however often the scheduler ticks.
    assert!(sim.scheduler.tracker().observations <= 10_000 / 12 + 1);
}

#[tokio::test]
async fn new_feedback_earns_exactly_one_continuation() {
    let mut sim = WaitSim::new("Human Review");
    sim.run_minutes(10).await;
    sim.event("comment:1", ExternalEventKind::HumanFeedback);
    sim.run_minutes(30).await;
    assert_eq!(sim.launches(), 1);

    // Duplicate delivery and a bot's comment change nothing.
    let events = &mut sim.scheduler.tracker_mut().external_events;
    events.push(events[0].clone());
    sim.event("comment:bot", ExternalEventKind::BotComment);
    sim.run_minutes(30).await;
    assert_eq!(sim.launches(), 1);

    sim.event("comment:1:edited", ExternalEventKind::HumanFeedback);
    sim.run_minutes(30).await;
    assert_eq!(sim.launches(), 2);
}

#[tokio::test]
async fn feedback_before_the_first_sighting_is_not_new() {
    let mut sim = WaitSim::new("Human Review");
    sim.now = 1;
    sim.event("comment:old", ExternalEventKind::HumanFeedback);
    sim.now = MINUTE_MS;
    sim.run_minutes(30).await;
    assert_eq!(sim.launches(), 0);
}

#[tokio::test]
async fn a_workers_own_comment_does_not_wake_its_issue() {
    let mut sim = WaitSim::new("In Progress");
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::Human));
    sim.poll().await;
    sim.event("comment:own", ExternalEventKind::HumanFeedback);
    sim.scheduler.tracker_mut().external_events[0].worker_identity = true;
    sim.run_minutes(30).await;
    assert_eq!(sim.launches(), 1);

    // The same identity commenting later is a person sharing the account.
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::Human));
    sim.event("comment:later", ExternalEventKind::HumanFeedback);
    sim.scheduler.tracker_mut().external_events[1].worker_identity = true;
    sim.run_minutes(30).await;
    assert_eq!(sim.launches(), 2);
}

#[tokio::test]
async fn reported_waits_hold_until_the_matching_change() {
    for (reason, irrelevant, relevant) in [
        (
            WaitReason::Checks,
            ExternalEventKind::BotComment,
            ExternalEventKind::ChecksPassed,
        ),
        (
            WaitReason::Checks,
            ExternalEventKind::BotComment,
            ExternalEventKind::ChecksFailed,
        ),
        (
            WaitReason::Human,
            ExternalEventKind::ChecksPassed,
            ExternalEventKind::ReviewFinding,
        ),
        (
            WaitReason::ExternalDependency,
            ExternalEventKind::BotComment,
            ExternalEventKind::HumanFeedback,
        ),
    ] {
        let mut sim = parked_after_one_run(reason).await;
        sim.run_minutes(12 * 60).await;
        sim.event("irrelevant", irrelevant);
        sim.run_minutes(30).await;
        assert_eq!(sim.launches(), 1, "{reason:?} ignores {irrelevant:?}");
        sim.event("relevant", relevant);
        sim.then_wait = Some(waiting_for(reason));
        sim.work = true;
        sim.run_minutes(30).await;
        assert_eq!(sim.launches(), 2, "{reason:?} wakes on {relevant:?}");
    }
}

/// The scheduler may still hold the old state when the run ends.
#[tokio::test]
async fn moving_to_human_review_during_a_run_ends_inference() {
    let mut sim = WaitSim::new("In Progress");
    sim.work = true;
    sim.poll().await;
    sim.set_state("Human Review");
    sim.run_minutes(12 * 60).await;
    assert_eq!(sim.launches(), 1);
    assert_eq!(sim.wait_reason(), Some(WaitReason::Human));
}

#[tokio::test]
async fn wait_reasons_are_visible() {
    let sim = parked_after_one_run(WaitReason::ExternalDependency).await;
    let snapshot = sim.scheduler.snapshot(ts(sim.now));
    assert_eq!(
        snapshot
            .dispatch_reasons
            .values()
            .next()
            .map(String::as_str),
        Some("Waiting for an external dependency: external change required")
    );
}

#[tokio::test]
async fn scheduled_waits_start_at_their_time_and_survive_restart() {
    let mut sim = WaitSim::new("In Progress");
    sim.work = true;
    sim.then_wait = Some(WorkerDisposition {
        wake_at: Some(ts(60 * MINUTE_MS)),
        ..waiting_for(WaitReason::ScheduledTime)
    });
    sim.run_minutes(30).await;
    sim.restart(true);
    sim.run_minutes(29).await;
    assert_eq!(sim.launches(), 1);
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::Human));
    sim.run_minutes(10).await;
    assert_eq!(sim.launches(), 2);
}

/// Every run reports the same kind of wait again and changes nothing.
async fn poll_with_repeated_waits(
    sim: &mut WaitSim,
    minutes: u64,
    report: impl Fn(u64) -> WorkerDisposition,
) {
    for _ in 0..minutes {
        sim.now += MINUTE_MS;
        let runs = sim.scheduler.worker().launches.len();
        if runs > sim.finished {
            sim.finish_runs();
            let workspace = sim.scheduler.workspace_mut();
            workspace.dispositions.clear();
            workspace.dispositions.push_back(report(sim.now));
        }
        sim.scheduler.tick(ts(sim.now)).await.expect("tick");
    }
}

#[tokio::test]
async fn short_wake_times_cannot_be_used_to_poll() {
    let mut sim = WaitSim::new("In Progress");
    poll_with_repeated_waits(&mut sim, 12 * 60, |now| WorkerDisposition {
        wake_at: Some(ts(now + MINUTE_MS)),
        ..waiting_for(WaitReason::ScheduledTime)
    })
    .await;
    assert_eq!(sim.launches(), 3);
    let wait = sim.wait().expect("parked");
    assert_eq!(wait.reason, WaitReason::NoProgress);
    assert!(wait.detail.contains("external change required"));

    // A person's answer starts the count again.
    sim.event("comment:1", ExternalEventKind::HumanFeedback);
    poll_with_repeated_waits(&mut sim, 60, |_| waiting_for(WaitReason::Human)).await;
    assert_eq!(sim.launches(), 4);
    assert_eq!(sim.wait_reason(), Some(WaitReason::Human));
}

#[tokio::test]
async fn a_bot_that_answers_every_request_cannot_keep_an_issue_running() {
    let mut sim = WaitSim::new("In Progress");
    for minute in 0..12 * 60 {
        sim.event(&format!("bot:{minute}"), ExternalEventKind::BotComment);
        poll_with_repeated_waits(&mut sim, 1, |_| waiting_for(WaitReason::Review)).await;
    }
    assert_eq!(sim.launches(), 3);
    assert_eq!(sim.wait_reason(), Some(WaitReason::NoProgress));
}

#[tokio::test]
async fn a_wait_nobody_can_watch_is_rechecked_a_few_times() {
    let unwatchable = || Watch::Unwatchable("no pull request is linked".to_owned());
    let mut sim = WaitSim::new("In Progress");
    sim.scheduler.tracker_mut().watch = unwatchable();
    poll_with_repeated_waits(&mut sim, 25, |_| waiting_for(WaitReason::Checks)).await;
    assert_eq!(sim.launches(), 1);
    let wait = sim.wait().expect("parked");
    assert_eq!(wait.reason, WaitReason::Checks);
    assert!(wait.wake_at.is_some());
    assert!(wait.detail.contains("no pull request is linked"));

    // Linking the pull request makes the timer unnecessary.
    sim.scheduler.tracker_mut().watch = Watch::Watched;
    sim.run_minutes(3).await;
    let watched = sim.wait().expect("parked");
    assert_eq!(watched.wake_at, None);
    assert_eq!(watched.detail, "external change required");
    sim.run_minutes(12 * 60).await;
    assert_eq!(sim.launches(), 1);

    // An unreachable provider changes nothing.
    sim.scheduler.tracker_mut().watch = Watch::Unknown;
    sim.run_minutes(60).await;
    assert_eq!(sim.wait(), Some(watched));

    sim.scheduler.tracker_mut().watch = unwatchable();
    poll_with_repeated_waits(&mut sim, 24 * 60, |_| waiting_for(WaitReason::Checks)).await;
    assert_eq!(sim.launches(), 3);
    assert_eq!(sim.wait_reason(), Some(WaitReason::NoProgress));
}

#[tokio::test]
async fn leaving_the_active_states_and_returning_resumes_a_parked_issue() {
    for restarted in [false, true] {
        let mut sim = parked_after_one_run(WaitReason::ExternalDependency).await;
        let snapshot = tracker_state_snapshot("lin-30", "COE-30", "Backlog", "backlog", sim.now);
        let tracker = sim.scheduler.tracker_mut();
        tracker.active.clear();
        tracker.states.insert("lin-30".to_owned(), snapshot);
        if restarted {
            sim.restart(false);
        }
        sim.run_minutes(10).await;
        assert_eq!(sim.launches(), 1);
        sim.set_state("In Progress");
        sim.work = true;
        sim.then_wait = Some(waiting_for(WaitReason::Human));
        sim.run_minutes(30).await;
        assert_eq!(sim.launches(), 2, "restarted: {restarted}");
        let usage = sim.scheduler.snapshot(ts(sim.now)).issues[0].usage.clone();
        assert_eq!(usage.expect("usage").model_runs, 2, "totals are kept");
    }
}

/// A slow fingerprint delays its own issue only, also across a restart.
#[tokio::test]
async fn a_run_settles_when_its_fingerprint_arrives() {
    for restarted in [false, true] {
        let mut sim = WaitSim::new("In Progress");
        sim.work = true;
        sim.then_wait = Some(waiting_for(WaitReason::Human));
        sim.poll().await;
        sim.scheduler.workspace_mut().slow_fingerprint = Some("COE-30");
        sim.run_minutes(5).await;
        assert_eq!(
            sim.launches(),
            1,
            "no run starts before the last one settles"
        );
        assert_eq!(sim.wait_reason(), None);
        if restarted {
            sim.restart(true);
        }
        sim.scheduler.workspace_mut().slow_fingerprint = None;
        sim.run_minutes(30).await;
        assert_eq!(sim.launches(), 1, "restarted: {restarted}");
        assert_eq!(sim.wait_reason(), Some(WaitReason::Human));
    }
}

/// Otherwise the baseline could include the first run's own edits, and
/// productive work would count as no progress.
#[tokio::test]
async fn the_first_run_starts_after_its_baseline_was_read() {
    for content in [Some("0"), None] {
        let mut sim = WaitSim::with_policy(
            "In Progress",
            DispatchPolicy {
                max_no_progress_continuations: 1,
                ..DispatchPolicy::default()
            },
        );
        let other = tracker_issue("lin-31", "COE-31", "In Progress", 1);
        sim.scheduler.tracker_mut().active.push(other);
        sim.scheduler.workspace_mut().slow_fingerprint = Some("COE-30");
        sim.now += POLL_MS;
        sim.scheduler.tick(ts(sim.now)).await.expect("tick");
        let launched = |sim: &WaitSim| {
            let launches = sim.scheduler.worker().launches.iter();
            launches
                .map(|launch| launch.issue.identifier.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(launched(&sim), ["COE-31"], "only the slow issue waits");
        for _ in 0..3 {
            sim.now += POLL_MS;
            sim.scheduler.tick(ts(sim.now)).await.expect("tick");
        }
        assert_eq!(launched(&sim), ["COE-31"]);

        // The first run also starts if the workspace cannot be compared.
        let workspace = sim.scheduler.workspace_mut();
        workspace.slow_fingerprint = None;
        workspace.content = content.map(str::to_owned);
        sim.now += POLL_MS;
        sim.scheduler.tick(ts(sim.now)).await.expect("tick");
        assert_eq!(launched(&sim), ["COE-31", "COE-30"]);

        sim.scheduler.tracker_mut().active.pop();
        sim.finished = 1;
        sim.work = true;
        sim.poll().await;
        assert_eq!(sim.wait_reason(), None, "the first run made progress");
    }
}

#[tokio::test]
async fn waits_survive_restart_and_feedback_during_shutdown_runs_once() {
    let mut sim = parked_after_one_run(WaitReason::Human).await;
    sim.restart(true);
    sim.run_minutes(60).await;
    assert_eq!(sim.launches(), 1);
    assert_eq!(sim.wait_reason(), Some(WaitReason::Human));

    sim.event("comment:while-stopped", ExternalEventKind::HumanFeedback);
    sim.now += 60 * MINUTE_MS;
    sim.restart(true);
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::Human));
    sim.run_minutes(30).await;
    sim.restart(false);
    sim.run_minutes(30).await;
    assert_eq!(sim.launches(), 2);
}

#[tokio::test]
async fn runs_without_progress_stop_at_the_limit() {
    let mut sim = WaitSim::new("In Progress");
    sim.run_minutes(12 * 60).await;
    assert_eq!(sim.launches(), 3);
    assert_eq!(sim.wait_reason(), Some(WaitReason::NoProgress));
}

/// An unreadable workspace proves neither progress nor its absence.
#[tokio::test]
async fn runs_that_cannot_be_checked_get_a_longer_limit() {
    let mut sim = WaitSim::new("In Progress");
    sim.scheduler.workspace_mut().content = None;
    sim.run_minutes(12 * 60).await;
    let limit = sim.config.dispatch.max_consecutive_failures as usize;
    assert_eq!(sim.launches(), limit);
    assert_eq!(sim.wait_reason(), Some(WaitReason::NoProgress));
}

#[tokio::test]
async fn stalled_runs_stop_at_the_failure_limit() {
    let mut sim = WaitSim::new("In Progress");
    sim.config.stall_timeout_ms = Some(MINUTE_MS);
    sim.restart(false);
    // The workers never report anything.
    for _ in 0..24 * 60 {
        sim.now += MINUTE_MS;
        sim.scheduler.tick(ts(sim.now)).await.expect("tick");
    }
    let limit = sim.config.dispatch.max_consecutive_failures as usize;
    assert_eq!(sim.launches(), limit);
    assert_eq!(sim.scheduler.worker().aborted.len(), limit);
    assert_eq!(sim.wait_reason(), Some(WaitReason::RepeatedFailures));
}

/// Only launches that may have reached the model count as runs.
#[tokio::test]
async fn launches_that_may_have_run_count_toward_the_failure_limit() {
    for (message, limited) in [("may have run", true), ("no binary", false)] {
        let mut sim = WaitSim::new("In Progress");
        for _ in 0..40 {
            sim.scheduler
                .worker_mut()
                .launch_results
                .push_back(Err(FakeError::new(message)));
        }
        for _ in 0..24 * 60 {
            sim.now += MINUTE_MS;
            sim.scheduler.tick(ts(sim.now)).await.expect("tick");
        }
        let limit = sim.config.dispatch.max_consecutive_failures as usize;
        let usage = sim.scheduler.snapshot(ts(sim.now)).issues[0].usage.clone();
        let runs = usage.map_or(0, |usage| usage.model_runs);
        if limited {
            assert_eq!((sim.launches(), runs), (limit, limit as u64));
            assert_eq!(sim.wait_reason(), Some(WaitReason::RepeatedFailures));
        } else {
            assert_eq!(sim.launches(), 41);
            assert_eq!(runs, 1, "only the launch that worked");
        }
    }
}

#[tokio::test]
async fn an_elapsed_wake_time_is_due_but_still_needs_progress() {
    let elapsed = || WorkerDisposition {
        wake_at: Some(ts(1)),
        ..waiting_for(WaitReason::ScheduledTime)
    };
    let mut sim = WaitSim::new("In Progress");
    sim.work = true;
    sim.then_wait = Some(elapsed());
    sim.run_minutes(1).await;
    assert!(sim.launches() > 1);

    let mut sim = WaitSim::new("In Progress");
    for _ in 0..12 * 60 {
        // Reported by every run, none of which changes anything.
        let dispositions = &mut sim.scheduler.workspace_mut().dispositions;
        dispositions.clear();
        sim.now += MINUTE_MS;
        sim.finish_runs();
        sim.scheduler
            .workspace_mut()
            .dispositions
            .push_back(elapsed());
        sim.scheduler.tick(ts(sim.now)).await.expect("tick");
    }
    assert_eq!(sim.launches(), 3);
    assert_eq!(sim.wait_reason(), Some(WaitReason::NoProgress));
}

#[tokio::test]
async fn a_report_left_by_an_earlier_run_is_discarded_at_launch() {
    let mut sim = WaitSim::new("In Progress");
    sim.scheduler
        .workspace_mut()
        .dispositions
        .push_back(waiting_for(WaitReason::Human));
    for _ in 0..20 {
        sim.work = true;
        sim.poll().await;
    }
    assert!(sim.launches() > 5);
    assert_eq!(sim.wait(), None);
}

/// The worker moved the issue, but Linear could not be read at run end.
#[tokio::test]
async fn a_wait_adopts_the_first_state_confirmed_after_the_run() {
    let mut sim = WaitSim::new("In Progress");
    sim.config.active_states.push("Merging".to_owned());
    sim.restart(false);
    sim.poll().await;
    assert_eq!(sim.launches(), 1);
    sim.set_state("Merging");
    sim.scheduler
        .tracker_mut()
        .state_errors
        .push_back(FakeError::new("offline"));
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::ExternalDependency));
    sim.run_minutes(60).await;
    assert_eq!(sim.launches(), 1);
    assert_eq!(sim.wait().expect("wait").tracker_state, "merging");

    sim.set_state("In Progress");
    sim.run_minutes(5).await;
    assert!(sim.launches() > 1, "a later move still ends the wait");
}

/// A provider outage hides events without undoing them.
#[tokio::test]
async fn an_event_that_was_hidden_by_an_outage_is_not_new() {
    let mut sim = parked_after_one_run(WaitReason::Human).await;
    // The provider's clock runs ahead, so only the ID shows it was handled.
    sim.event("comment", ExternalEventKind::HumanFeedback);
    sim.scheduler.tracker_mut().external_events[0].at = Some(ts(sim.now + 60 * MINUTE_MS));
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::Human));
    sim.run_minutes(5).await;
    let launches = sim.launches();
    assert_eq!(sim.wait_reason(), Some(WaitReason::Human));

    let hidden = std::mem::take(&mut sim.scheduler.tracker_mut().external_events);
    sim.scheduler.tracker_mut().partial_observations = true;
    sim.run_minutes(5).await;
    let tracker = sim.scheduler.tracker_mut();
    tracker.external_events = hidden;
    tracker.partial_observations = false;
    sim.run_minutes(5).await;
    assert_eq!(
        sim.launches(),
        launches,
        "the comment already earned its run"
    );
}

#[tokio::test]
async fn helper_threads_count_toward_the_token_limit() {
    let policy = DispatchPolicy {
        max_tokens_per_issue: Some(1_000),
        ..DispatchPolicy::default()
    };
    let mut sim = WaitSim::with_policy("In Progress", policy);
    sim.tokens_per_run = 100;
    sim.now += MINUTE_MS;
    sim.scheduler.tick(ts(sim.now)).await.expect("launch");
    let worker_id = sim.scheduler.worker().launches[0].run.worker_id.clone();
    let counters = |total| TokenCounters {
        input: total,
        total,
        ..TokenCounters::default()
    };
    // The first helper was forked from a thread that had used 5,000 tokens.
    for (thread, total, last) in [
        ("forked", 5_300, Some(300)),
        ("forked", 5_500, Some(200)),
        ("fresh", 450, None),
    ] {
        let update = WorkerUpdate::HelperTokenUsageUpdate {
            worker_id: worker_id.clone(),
            thread_id: ConversationId::new(thread).expect("thread id"),
            total: counters(total),
            last: last.map(counters),
        };
        sim.scheduler.worker_mut().updates.push_back(update);
    }
    sim.work = true;
    sim.run_minutes(10).await;
    let usage = sim.scheduler.snapshot(ts(sim.now)).issues[0].usage.clone();
    assert_eq!(usage.expect("usage").total_tokens, 1_050);
    assert_eq!(sim.launches(), 1);
    assert_eq!(sim.wait_reason(), Some(WaitReason::BudgetExhausted));
}

/// The process dies after a launch was announced and before its result was
/// saved, every time.
#[tokio::test]
async fn a_crash_during_every_launch_stops_at_the_limits() {
    for (max_runs, reason) in [
        (Some(3), WaitReason::BudgetExhausted),
        (None, WaitReason::RepeatedFailures),
    ] {
        let mut sim = WaitSim::with_policy(
            "In Progress",
            DispatchPolicy {
                max_runs_per_issue: max_runs,
                ..DispatchPolicy::default()
            },
        );
        sim.now += MINUTE_MS;
        sim.scheduler.tick(ts(sim.now)).await.expect("launch");
        for _ in 0..30 {
            // The state saved just before the launch is all that is left.
            let saved = sim
                .scheduler
                .workspace()
                .persisted_durable_states
                .iter()
                .rev()
                .find(|state| state["dispatch"]["lin-30"]["launching"] == true)
                .cloned();
            let Some(saved) = saved else {
                break;
            };
            sim.scheduler.workspace_mut().durable_state = Some(saved);
            sim.restart(false);
            let worker_id = WorkerId::new("worker-crashed").expect("worker id");
            let workspace = workspace_record("COE-30", "/tmp/crashed/COE-30");
            let backend = sim.scheduler.workspace_mut();
            backend
                .records
                .insert("lin-30".to_owned(), workspace.clone());
            backend.recoveries.push(RecoveryRecord {
                issue: normalized_issue("lin-30", "COE-30", "In Progress"),
                workspace,
                successful_run: false,
                cancelled_run: false,
                completed_run: false,
                had_in_flight_run: true,
                pending_retry: false,
                normal_retry_count: 0,
                retry_scheduled_at: None,
                retry_due_at: None,
                retry_reason: None,
                retry_error: None,
                harness_kind: Some("openhands_agent_server".to_owned()),
                interrupt_reason: None,
                recovered_run: Some(RecoveredRun {
                    conversation: conversation(&worker_id),
                    worker_id,
                    normal_retry_count: 0,
                    repository_binding: None,
                }),
            });
            sim.now += MINUTE_MS;
            sim.scheduler.tick(ts(sim.now)).await.expect("restart");
        }
        let limit = max_runs.unwrap_or(sim.config.dispatch.max_consecutive_failures.into());
        assert_eq!(sim.launches() as u64, limit);
        assert_eq!(sim.wait_reason(), Some(reason));
        let usage = sim.scheduler.snapshot(ts(sim.now)).issues[0].usage.clone();
        assert_eq!(usage.expect("usage").model_runs, limit);
    }
}

fn recovered_record(worker_id: Option<&WorkerId>, successful_run: bool) -> RecoveryRecord {
    RecoveryRecord {
        issue: normalized_issue("lin-30", "COE-30", "In Progress"),
        workspace: workspace_record("COE-30", "/tmp/recovered/COE-30"),
        successful_run,
        cancelled_run: false,
        completed_run: worker_id.is_none(),
        had_in_flight_run: worker_id.is_some(),
        pending_retry: false,
        normal_retry_count: 0,
        retry_scheduled_at: None,
        retry_due_at: None,
        retry_reason: None,
        retry_error: None,
        harness_kind: Some("openhands_agent_server".to_owned()),
        interrupt_reason: None,
        recovered_run: worker_id.map(|worker_id| RecoveredRun {
            conversation: conversation(worker_id),
            worker_id: worker_id.clone(),
            normal_retry_count: 0,
            repository_binding: None,
        }),
    }
}

/// The worker finished, but OpenSymphony stopped before it noticed. The launch
/// result was saved in one case and not in the other.
#[tokio::test]
async fn a_run_that_finished_unnoticed_is_recorded_after_a_restart() {
    for launching in [false, true] {
        for successful in [true, false] {
            let mut sim = WaitSim::new("In Progress");
            sim.now += MINUTE_MS;
            sim.scheduler.tick(ts(sim.now)).await.expect("launch");
            assert_eq!(sim.launches(), 1);
            let saved = sim
                .scheduler
                .workspace()
                .persisted_durable_states
                .iter()
                .rev()
                .find(|state| state["dispatch"]["lin-30"]["launching"] == launching)
                .cloned();
            sim.scheduler.workspace_mut().durable_state = Some(saved.expect("saved state"));
            sim.restart(false);
            let record = recovered_record(None, successful);
            let workspace = sim.scheduler.workspace_mut();
            workspace
                .records
                .insert("lin-30".to_owned(), record.workspace.clone());
            workspace.recoveries.push(record);
            workspace
                .dispositions
                .push_back(waiting_for(WaitReason::Human));
            sim.now += MINUTE_MS;
            sim.scheduler.tick(ts(sim.now)).await.expect("restart");
            let state = sim.scheduler.workspace().durable_state.clone();
            let ledger = state.expect("state")["dispatch"]["lin-30"].clone();
            // The retry of a failed run is due at once.
            assert_eq!(
                ledger["usage"]["model_runs"],
                if successful { 1 } else { 2 }
            );
            if successful {
                assert_eq!(sim.wait_reason(), Some(WaitReason::Human));
                sim.run_minutes(5).await;
                assert_eq!(sim.launches(), 1);
            } else {
                assert_eq!(ledger["failed_runs"], 1);
            }
        }
    }
}

/// The turn of a run that may not resume could still be using tokens.
#[tokio::test]
async fn a_run_that_may_not_resume_is_stopped_after_a_restart() {
    for confirmed in [true, false] {
        let mut sim = WaitSim::with_policy(
            "In Progress",
            DispatchPolicy {
                max_runs_per_issue: Some(1),
                ..DispatchPolicy::default()
            },
        );
        sim.now += MINUTE_MS;
        sim.scheduler.tick(ts(sim.now)).await.expect("launch");
        let saved = sim
            .scheduler
            .workspace()
            .persisted_durable_states
            .iter()
            .find(|state| state["dispatch"]["lin-30"]["launching"] == true)
            .cloned();
        sim.scheduler.workspace_mut().durable_state = Some(saved.expect("saved launch"));
        sim.config.stall_timeout_ms = Some(MINUTE_MS);
        sim.restart(false);
        let worker_id = WorkerId::new("worker-live").expect("worker id");
        let record = recovered_record(Some(&worker_id), false);
        let workspace = sim.scheduler.workspace_mut();
        workspace
            .records
            .insert("lin-30".to_owned(), record.workspace.clone());
        workspace.recoveries.push(record);
        if !confirmed {
            sim.scheduler.worker_mut().interrupt_results.push_back(Ok(
                WorkerInterruptAcknowledgement {
                    accepted: false,
                    detail: None,
                    timed_out: false,
                },
            ));
        }
        sim.now += MINUTE_MS;
        sim.scheduler.tick(ts(sim.now)).await.expect("restart");
        assert!(!sim.scheduler.worker().interrupts.is_empty());
        assert_eq!(sim.wait_reason(), Some(WaitReason::BudgetExhausted));
        let status = |sim: &WaitSim| {
            let issue_id = IssueId::new("lin-30").expect("issue id");
            sim.scheduler
                .execution(&issue_id)
                .expect("tracked")
                .status()
        };
        if !confirmed {
            assert_eq!(status(&sim), SchedulerStatus::Running);
            sim.now += 2 * MINUTE_MS;
            sim.scheduler.tick(ts(sim.now)).await.expect("stop again");
        }
        assert_ne!(status(&sim), SchedulerStatus::Running);
        assert_eq!(sim.scheduler.worker().aborted.len(), 1);
        sim.run_minutes(5).await;
        assert_eq!(sim.launches(), 1);
    }
}

/// Saving the state fails once, at every point of a pass over two issues.
#[tokio::test]
async fn a_failed_save_never_charges_a_run_that_did_not_start() {
    for failing_save in 0..8 {
        let mut sim = WaitSim::new("In Progress");
        sim.scheduler.tracker_mut().active.push(tracker_issue(
            "lin-31",
            "COE-31",
            "In Progress",
            1,
        ));
        let snapshot = tracker_state_snapshot("lin-31", "COE-31", "In Progress", "started", 0);
        sim.scheduler
            .tracker_mut()
            .states
            .insert("lin-31".to_owned(), snapshot);
        sim.scheduler.workspace_mut().persist_durable_state_results = (0..failing_save)
            .map(|_| Ok(()))
            .chain([Err(FakeError::new("disk full"))])
            .collect();
        for _ in 0..3 {
            sim.now += MINUTE_MS;
            let _ = sim.scheduler.tick(ts(sim.now)).await;
        }
        assert_eq!(sim.launches(), 2, "failing save {failing_save}");
        for issue in sim.scheduler.snapshot(ts(sim.now)).issues {
            let usage = issue.usage.expect("usage");
            assert_eq!(usage.model_runs, 1, "failing save {failing_save}");
        }
    }
}

#[tokio::test]
async fn a_launch_that_cannot_be_saved_does_not_start() {
    let mut sim = WaitSim::new("In Progress");
    sim.scheduler.workspace_mut().persist_durable_state_results =
        (0..20).map(|_| Err(FakeError::new("disk full"))).collect();
    sim.now += MINUTE_MS;
    let _ = sim.scheduler.tick(ts(sim.now)).await;
    assert_eq!(sim.launches(), 0);
    sim.scheduler
        .workspace_mut()
        .persist_durable_state_results
        .clear();
    sim.now += MINUTE_MS;
    sim.scheduler.tick(ts(sim.now)).await.expect("tick");
    assert_eq!(sim.launches(), 1);
    let usage = sim.scheduler.snapshot(ts(sim.now)).issues[0].usage.clone();
    assert_eq!(usage.expect("usage").model_runs, 1);
}

#[tokio::test]
async fn usage_from_before_tracking_is_not_charged() {
    // Totals known at launch, and unknown until the first report.
    for (known, runs, charged) in [(10_000, 1, 400), (0, 1, 0), (0, 2, 400)] {
        let mut sim = WaitSim::new("In Progress");
        sim.tokens_per_run = 400;
        let worker_id = WorkerId::new("resumed").expect("worker id");
        for _ in 0..runs {
            let mut resumed = conversation(&worker_id);
            resumed.fresh_conversation = false;
            resumed.input_tokens = known;
            resumed.total_tokens = known;
            sim.scheduler
                .worker_mut()
                .launch_results
                .push_back(Ok(WorkerLaunch {
                    conversation: resumed,
                    started_at: None,
                }));
        }
        let mut total = 10_000;
        for run in 0..runs {
            sim.now += MINUTE_MS;
            sim.scheduler.tick(ts(sim.now)).await.expect("launch");
            assert_eq!(sim.launches(), run + 1);
            total += 400;
            let launched = sim.scheduler.worker().launches[run].run.clone();
            sim.conversation_tokens
                .insert(launched.worker_id.clone(), total - 400);
            sim.work = true;
            if run + 1 == runs {
                sim.then_wait = Some(waiting_for(WaitReason::Human));
            }
            sim.finish_runs();
            sim.scheduler
                .drain_worker_updates(ts(sim.now))
                .await
                .expect("finish");
        }
        let usage = sim.scheduler.snapshot(ts(sim.now)).issues[0].usage.clone();
        assert_eq!(usage.expect("usage").total_tokens, charged);
    }
}

#[tokio::test(start_paused = true)]
async fn an_unresponsive_provider_holds_up_one_tick_a_minute() {
    let mut sim = WaitSim::new("Human Review");
    sim.poll().await;
    sim.scheduler.tracker_mut().observe_hangs = true;
    let started = tokio::time::Instant::now();
    sim.run_minutes(10).await;
    let observations = sim.scheduler.tracker().observations as u64;
    assert!((5..=11).contains(&observations), "{observations}");
    assert!(started.elapsed() <= Duration::from_secs(10 * observations + 1));
}

#[tokio::test]
async fn productive_runs_keep_continuing() {
    let mut sim = WaitSim::new("In Progress");
    for _ in 0..200 {
        sim.work = true;
        sim.poll().await;
    }
    assert!(sim.launches() > 90, "{} launches", sim.launches());
    assert_eq!(sim.wait(), None);
}

#[tokio::test]
async fn parked_issues_leave_every_slot_free() {
    let mut sim = parked_after_one_run(WaitReason::Human).await;
    let capacity = sim.config.max_concurrent_agents as usize;
    for index in 0..capacity {
        let (id, identifier) = (format!("lin-{index}"), format!("NEW-{index}"));
        sim.scheduler.tracker_mut().states.insert(
            id.clone(),
            tracker_state_snapshot(&id, &identifier, "In Progress", "started", 0),
        );
        sim.scheduler
            .tracker_mut()
            .active
            .push(tracker_issue(&id, &identifier, "In Progress", 0));
    }
    for _ in 0..24 {
        sim.now += POLL_MS;
        sim.scheduler.tick(ts(sim.now)).await.expect("tick");
    }
    assert_eq!(sim.launches(), 1 + capacity);
}

#[tokio::test]
async fn an_unreachable_provider_never_causes_inference() {
    let mut sim = parked_after_one_run(WaitReason::Human).await;
    sim.event("comment", ExternalEventKind::HumanFeedback);
    sim.scheduler.tracker_mut().observe_errors = (0..5)
        .map(|_| FakeError {
            message: "unreachable".to_owned(),
            category: None,
            retry_after: None,
        })
        .collect();
    sim.run_minutes(5).await;
    assert_eq!(sim.launches(), 1);
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::Human));
    sim.run_minutes(5).await;
    assert_eq!(sim.launches(), 2);
}

#[tokio::test]
async fn continuations_wait_while_the_tracker_is_unreachable() {
    let mut sim = WaitSim::new("In Progress");
    sim.work = true;
    sim.poll().await;
    assert_eq!(sim.launches(), 1);
    let errors = || {
        (0..500)
            .map(|_| FakeError {
                message: "unreachable".to_owned(),
                category: Some(TrackerErrorCategory::Transport),
                retry_after: None,
            })
            .collect::<VecDeque<_>>()
    };
    let tracker = sim.scheduler.tracker_mut();
    tracker.candidate_errors = errors();
    tracker.summary_errors = errors();
    tracker.detail_errors = errors();
    tracker.state_errors = errors();
    tracker.terminal_errors = errors();
    for _ in 0..60 {
        sim.work = true;
        sim.now += POLL_MS;
        sim.finish_runs();
        // The tick itself may report the outage.
        let _ = sim.scheduler.tick(ts(sim.now)).await;
    }
    assert_eq!(sim.launches(), 1);

    let tracker = sim.scheduler.tracker_mut();
    tracker.candidate_errors.clear();
    tracker.summary_errors.clear();
    tracker.detail_errors.clear();
    tracker.state_errors.clear();
    tracker.terminal_errors.clear();
    sim.run_minutes(10).await;
    assert!(sim.launches() > 1);
}

#[tokio::test]
async fn a_tracker_transition_ends_the_wait_and_completion_releases_it() {
    let mut sim = WaitSim::new("Human Review");
    sim.run_minutes(10).await;
    sim.set_state("In Progress");
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::Review));
    sim.run_minutes(10).await;
    assert_eq!(sim.launches(), 1);

    sim.set_state("Done");
    sim.run_minutes(10).await;
    assert_eq!(sim.launches(), 1);
    let state = sim.scheduler.workspace().durable_state.clone();
    assert_eq!(
        state.expect("durable state")["dispatch"],
        serde_json::json!({})
    );
}

#[tokio::test]
async fn an_issue_completed_while_stopped_reopens_with_fresh_totals() {
    let mut sim = WaitSim::new("In Progress");
    sim.work = true;
    sim.run_minutes(5).await;
    let issue_id = normalized_issue("lin-30", "COE-30", "Done").id;
    let has_ledger = |sim: &WaitSim| {
        sim.scheduler
            .workspace()
            .durable_state
            .as_ref()
            .is_some_and(|state| state["dispatch"].get(issue_id.as_str()).is_some())
    };
    assert!(has_ledger(&sim));

    sim.restart(false);
    sim.set_state("Done");
    sim.run_minutes(10).await;
    assert!(!has_ledger(&sim));
}

#[tokio::test]
async fn an_issue_edit_right_after_a_run_wakes_it_once() {
    let mut sim = WaitSim::new("Human Review");
    sim.poll().await;
    sim.now += 1_000;
    sim.event("comment", ExternalEventKind::HumanFeedback);
    for _ in 0..100 {
        if sim.launches() > 0 {
            break;
        }
        sim.poll().await;
    }
    assert_eq!(sim.launches(), 1);
    // The run ends on the next poll; the edit lands before any observation.
    sim.poll().await;
    sim.now += 1_000;
    sim.event("edit", ExternalEventKind::IssueContent);
    sim.run_minutes(60).await;
    assert_eq!(sim.launches(), 2);
}

#[tokio::test]
async fn a_spent_budget_suspends_until_the_limit_is_raised() {
    let policy = DispatchPolicy {
        max_tokens_per_issue: Some(1_000),
        ..DispatchPolicy::default()
    };
    let mut sim = WaitSim::with_policy("In Progress", policy);
    sim.tokens_per_run = 400;
    for _ in 0..200 {
        sim.work = true;
        sim.poll().await;
    }
    // Checked between runs, so the last run may cross the limit.
    assert_eq!(sim.launches(), 3);
    assert_eq!(sim.wait_reason(), Some(WaitReason::BudgetExhausted));

    sim.event("comment", ExternalEventKind::HumanFeedback);
    sim.set_state("Human Review");
    sim.run_minutes(10).await;
    sim.set_state("In Progress");
    sim.restart(true);
    sim.run_minutes(10).await;
    assert_eq!(sim.launches(), 3, "feedback and restarts do not add budget");

    sim.config.dispatch.max_tokens_per_issue = Some(1_300);
    sim.restart(false);
    sim.work = true;
    sim.run_minutes(10).await;
    assert_eq!(sim.launches(), 4);
    let usage = sim.scheduler.snapshot(ts(sim.now)).issues[0].usage.clone();
    let usage = usage.expect("usage");
    assert_eq!((usage.model_runs, usage.total_tokens), (4, 1_600));
}

#[derive(serde::Deserialize)]
struct Incident {
    tokens_per_run: u64,
    end_minute: u64,
    steps: Vec<IncidentStep>,
}

#[derive(serde::Deserialize)]
#[serde(default)]
#[derive(Default)]
struct IncidentStep {
    minute: u64,
    state: Option<String>,
    event: Option<String>,
    work: bool,
    then_wait: Option<String>,
    restart: bool,
    stale_continuation: bool,
}

async fn replay_incident(policy: DispatchPolicy, workers_report_waits: bool) -> (usize, usize) {
    let incident: Incident =
        serde_json::from_str(include_str!("fixtures/waiting-incident.json")).expect("fixture");
    let mut sim = WaitSim::with_policy("In Progress", policy);
    sim.tokens_per_run = incident.tokens_per_run;
    let mut useful = 0;
    for (index, step) in incident.steps.iter().enumerate() {
        if step.restart {
            sim.restart(step.stale_continuation);
        }
        if let Some(state) = step.state.as_deref() {
            sim.set_state(state);
        }
        if let Some(event) = step.event.as_deref() {
            let kind = match event {
                "human_feedback" => ExternalEventKind::HumanFeedback,
                "checks_passed" => ExternalEventKind::ChecksPassed,
                "review_finding" => ExternalEventKind::ReviewFinding,
                other => panic!("unknown event {other}"),
            };
            sim.event(&format!("event:{index}"), kind);
        }
        if step.work {
            useful += 1;
            sim.work = true;
            sim.then_wait = step
                .then_wait
                .as_deref()
                .filter(|_| workers_report_waits)
                .map(|wait| match wait {
                    "external" => waiting_for(WaitReason::ExternalDependency),
                    "checks" => waiting_for(WaitReason::Checks),
                    "review" => waiting_for(WaitReason::Review),
                    other => panic!("unknown wait {other}"),
                });
        }
        let next = incident
            .steps
            .get(index + 1)
            .map_or(incident.end_minute, |next| next.minute);
        sim.run_minutes(next - step.minute).await;
        if workers_report_waits {
            assert!(!sim.work, "work at minute {} was missed", step.minute);
        }
    }
    let launches = sim.launches();
    println!(
        "useful runs {useful}, model runs {launches}, tokens {}",
        launches as u64 * incident.tokens_per_run
    );
    (useful, launches)
}

#[tokio::test]
async fn incident_replay_runs_only_when_there_is_work() {
    let (useful, before) = replay_incident(unbounded_dispatch(), false).await;
    let (_, after) = replay_incident(DispatchPolicy::default(), true).await;
    // A worker that ignores the contract is still bounded by the breaker.
    let (_, without_reports) = replay_incident(DispatchPolicy::default(), false).await;
    assert!(before > 900, "{before} runs under the 4.2.3 rules");
    assert!(after <= useful + 3, "{after} runs for {useful} useful ones");
    assert!(without_reports <= useful * 4, "{without_reports} runs");
}

fn conflict_event(head: &str) -> ExternalEvent {
    ExternalEvent {
        id: format!("github.com/acme/app#7 at head {head} targeting develop"),
        kind: ExternalEventKind::PullRequestConflicting,
        at: None,
        worker_identity: false,
    }
}

#[tokio::test]
async fn conflict_survives_provider_outage_restart_unknown_and_unchanged_replays() {
    for reason in [WaitReason::Checks, WaitReason::Review, WaitReason::Merge] {
        let mut sim = WaitSim::new("In Progress");
        sim.tokens_per_run = 100;
        sim.work = true;
        sim.then_wait = Some(waiting_for(reason));
        sim.scheduler.tracker_mut().partial_observations = true;
        sim.run_minutes(90).await;
        assert_eq!(sim.launches(), 1);
        sim.restart(false);
        sim.scheduler
            .tracker_mut()
            .external_events
            .push(conflict_event("abc"));
        sim.scheduler.tracker_mut().partial_observations = reason == WaitReason::Review;
        sim.work = true;
        sim.then_wait = Some(waiting_for(reason));
        sim.run_minutes(5).await;
        assert_eq!(sim.launches(), 2);
        assert_eq!(
            sim.scheduler.worker().launches[0].merge_conflict.as_deref(),
            Some(conflict_event("abc").id.as_str())
        );
        sim.restart(false);
        sim.scheduler.tracker_mut().partial_observations = false;
        sim.scheduler.tracker_mut().external_events.clear();
        sim.run_minutes(5).await;
        sim.scheduler
            .tracker_mut()
            .external_events
            .push(conflict_event("abc"));
        sim.run_minutes(90).await;
        assert_eq!(sim.launches(), 2);
        assert_eq!(sim.wait_reason(), Some(reason));
        sim.scheduler.tracker_mut().external_events = vec![conflict_event("def")];
        sim.work = true;
        sim.then_wait = Some(waiting_for(WaitReason::Checks));
        sim.run_minutes(5).await;
        assert_eq!(sim.launches(), 3);
        sim.restart(false);
        sim.run_minutes(5).await;
        let snapshot = sim.scheduler.snapshot(ts(sim.now));
        let usage = snapshot.issues[0].usage.as_ref().expect("usage");
        assert_eq!(usage.model_runs, 3);
        assert_eq!(usage.total_tokens, 300);
    }
}

#[tokio::test]
async fn conflicts_respect_holds_wait_mapping_and_budgets() {
    for reason in [
        WaitReason::ExternalDependency,
        WaitReason::Human,
        WaitReason::NoProgress,
        WaitReason::RepeatedFailures,
        WaitReason::ScheduledTime,
    ] {
        let mut sim = parked_after_one_run(reason).await;
        sim.scheduler
            .tracker_mut()
            .external_events
            .push(conflict_event("abc"));
        sim.run_minutes(30).await;
        assert_eq!(sim.launches(), 1, "{reason:?}");
    }
    let mut sim = WaitSim::new("Human Review");
    sim.scheduler
        .tracker_mut()
        .external_events
        .push(conflict_event("abc"));
    sim.run_minutes(30).await;
    assert_eq!(sim.launches(), 0);
    let mut sim = WaitSim::with_policy(
        "In Progress",
        DispatchPolicy {
            max_runs_per_issue: Some(1),
            ..Default::default()
        },
    );
    sim.work = true;
    sim.then_wait = Some(waiting_for(WaitReason::Checks));
    sim.run_minutes(5).await;
    sim.scheduler
        .tracker_mut()
        .external_events
        .push(conflict_event("abc"));
    sim.run_minutes(5).await;
    assert_eq!(sim.wait_reason(), Some(WaitReason::BudgetExhausted));
    assert_eq!(sim.launches(), 1);
}

#[tokio::test]
async fn merge_wait_ignores_green_and_wakes_on_failure_feedback_or_closure() {
    for kind in [
        ExternalEventKind::ChecksFailed,
        ExternalEventKind::ReviewFinding,
        ExternalEventKind::HumanFeedback,
        ExternalEventKind::PullRequestClosed,
        ExternalEventKind::PullRequestMerged,
    ] {
        let mut sim = parked_after_one_run(WaitReason::Merge).await;
        sim.event("green", ExternalEventKind::ChecksPassed);
        sim.run_minutes(5).await;
        assert_eq!(sim.launches(), 1);
        sim.event("change", kind);
        sim.restart(false);
        sim.work = true;
        sim.then_wait = Some(waiting_for(WaitReason::Merge));
        sim.run_minutes(5).await;
        sim.restart(false);
        sim.run_minutes(5).await;
        assert_eq!(sim.launches(), 2, "{kind:?}");
    }
}

/// Git supplies the conflicts. The fake workers integrate each branch, and
/// the fake review gate accepts only evidence for the pushed commit.
#[tokio::test]
async fn sibling_merges_rework_each_conflicting_head_once_within_capacity() {
    let root = tempfile::tempdir().expect("repository");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .env("LC_ALL", "C")
            .current_dir(root.path())
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success() || (args[0] == "merge-tree" && out.status.code() == Some(1)),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .expect("output")
            .trim()
            .to_owned()
    };
    let commit = |file: &str| {
        std::fs::write(root.path().join("shared"), file).expect("write");
        git(&["add", "shared"]);
        git(&["commit", "-qm", file]);
        git(&["rev-parse", "HEAD"])
    };
    git(&["init", "-q", "-b", "develop"]);
    let base = commit("base");
    let mut sim = WaitSim::new("In Progress");
    let mut heads = BTreeMap::new();
    let mut approved = BTreeMap::new();
    let mut passed = BTreeMap::new();
    for n in 30..34 {
        let id = format!("lin-{n}");
        let key = format!("COE-{n}");
        git(&["checkout", "-qb", &id, &base]);
        let head = commit(&id);
        heads.insert(id.clone(), head.clone());
        passed.insert(id.clone(), head.clone());
        approved.insert(id.clone(), head);
        if n != 30 {
            let tracker = sim.scheduler.tracker_mut();
            tracker
                .active
                .push(tracker_issue(&id, &key, "In Progress", 0));
            tracker.states.insert(
                id.clone(),
                tracker_state_snapshot(&id, &key, "In Progress", "started", 0),
            );
        }
    }
    git(&["checkout", "-q", "develop"]);
    let mut integrated = String::new();
    let mut repairs = 0;
    let mut max_running = 0;
    for _ in 0..160 {
        sim.now += POLL_MS;
        let launched = sim.scheduler.worker().launches[sim.finished..].to_vec();
        max_running = max_running.max(launched.len());
        assert!(launched.len() <= 2);
        sim.finish_runs();
        for request in launched {
            let id = request.issue.id.as_str();
            if let Some(context) = request.merge_conflict {
                assert!(context.contains(&heads[id]));
                let previous = approved.remove(id).expect("old approval");
                assert_eq!(passed.remove(id).as_ref(), Some(&previous));
                git(&["checkout", "-q", id]);
                git(&["reset", "--soft", "develop"]);
                let head = commit(&format!("{integrated} {id}"));
                assert_ne!(previous, head);
                heads.insert(id.to_owned(), head.clone());
                git(&["checkout", "-q", "develop"]);
                repairs += 1;
                // Simulate publishing a replacement head. The gate waits
                // for independent check and review passes on later ticks.
                git(&["update-ref", &format!("refs/remotes/origin/{id}"), &head]);
                assert!(!approved.contains_key(id) && !passed.contains_key(id));
            }
            let workspace = sim.scheduler.workspace_mut();
            workspace.content = Some(heads[id].clone());
            workspace
                .dispositions
                .push_back(waiting_for(WaitReason::Merge));
        }
        sim.scheduler.tick(ts(sim.now)).await.expect("scheduler");
        let snapshot = sim.scheduler.snapshot(ts(sim.now));
        if heads.is_empty() {
            break;
        }
        if !heads.keys().all(|id| {
            snapshot.issues.iter().any(|i| {
                i.issue.id.as_str() == id
                    && i.wait
                        .as_ref()
                        .is_some_and(|w| w.reason == WaitReason::Merge)
            })
        }) {
            continue;
        }
        let mut pending = false;
        for (id, head) in &heads {
            if !passed.contains_key(id) {
                let pushed = git(&["rev-parse", &format!("refs/remotes/origin/{id}")]);
                assert_eq!(&pushed, head);
                git(&["diff", "--check", "develop", &pushed]);
                passed.insert(id.clone(), pushed);
                pending = true;
            } else if !approved.contains_key(id) {
                let content = git(&["show", &format!("{head}:shared")]);
                assert_eq!(content, format!("{integrated} {id}"));
                approved.insert(id.clone(), head.clone());
                pending = true;
            }
        }
        if pending {
            continue;
        }
        let mut conflicts = false;
        for (id, head) in &heads {
            let result = git(&["merge-tree", "--write-tree", "develop", id]);
            let events = sim
                .scheduler
                .tracker_mut()
                .pull_events
                .entry(id.clone())
                .or_default();
            events.clear();
            if result.contains("CONFLICT") {
                conflicts = true;
                events.push(conflict_event(head));
            }
        }
        if conflicts {
            continue;
        }
        let (id, head) = heads.pop_first().expect("sibling");
        assert_eq!(passed.remove(&id).as_ref(), Some(&head));
        assert_eq!(approved.remove(&id), Some(head));
        git(&["merge", "--ff-only", &id]);
        integrated = git(&["show", "develop:shared"]);
        let tracker = sim.scheduler.tracker_mut();
        let index = tracker
            .active
            .iter()
            .position(|i| i.id == id)
            .expect("active");
        let issue = tracker.active.remove(index);
        tracker.states.insert(
            id.clone(),
            tracker_state_snapshot(&id, &issue.identifier, "Done", "completed", sim.now),
        );
        tracker
            .terminal
            .push(tracker_issue(&id, &issue.identifier, "Done", 0));
    }
    assert_eq!(max_running, 2);
    assert!(heads.is_empty());
    assert_eq!(integrated, "lin-30 lin-31 lin-32 lin-33");
    assert_eq!(repairs, 6);
    assert_eq!(sim.launches(), 10);
}

#[test]
fn conflict_context_and_consumption_survive_each_dispatch_boundary() {
    use crate::opensymphony_orchestrator::IssueDispatchLedger;
    fn restart(ledger: &IssueDispatchLedger) -> IssueDispatchLedger {
        serde_json::from_value(serde_json::to_value(ledger).expect("persist")).expect("restore")
    }
    let policy = DispatchPolicy::default();
    let state = "in progress";
    let mut ledger = IssueDispatchLedger::new(ts(1));
    ledger.wait = Some(IssueWait {
        reason: WaitReason::Merge,
        detail: String::new(),
        since: ts(2),
        tracker_state: state.into(),
        wake_at: None,
    });
    let mut observation = IssueObservation {
        events: vec![conflict_event("abc")],
        held: true,
        ..Default::default()
    };
    let mut ledger = restart(&ledger);
    assert!(!ledger.observe(&observation, ts(3)));
    observation.held = false;
    assert!(ledger.observe(&observation, ts(4)));
    let mut ledger = restart(&ledger);
    assert!(ledger.admit(state, ts(5), &policy));
    ledger.launch_begins();
    let mut ledger = restart(&ledger);
    assert!(ledger.is_launching());
    ledger.run_started(ts(6));
    let mut ledger = restart(&ledger);
    assert_eq!(
        ledger.pending_conflict.as_deref(),
        Some(observation.events[0].id.as_str())
    );
    assert!(ledger.has_unrecorded_run());
    ledger.expect_settlement(
        WorkerOutcomeKind::Succeeded,
        Some(waiting_for(WaitReason::Checks)),
        state.into(),
        false,
        false,
        ts(7),
    );
    let mut ledger = restart(&ledger);
    ledger.settle(Some("updated".into()), &policy);
    let mut ledger = restart(&ledger);
    assert_eq!(ledger.usage.model_runs, 1);
    assert!(ledger.pending_conflict.is_none());
    assert!(!ledger.observe(&observation, ts(8)));
    assert_eq!(ledger.wait.expect("renewed CI").reason, WaitReason::Checks);
}
