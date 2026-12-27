mod control_plane;
mod harness;
mod identifiers;
mod issue;
mod journal;
mod repository;
mod runtime;
mod service_tier;
mod snapshot;
mod state_machine;
mod terminal_log;
mod time;
mod timeline;
mod tracker;
mod waiting;

pub const CRATE_NAME: &str = "opensymphony-domain";

pub use control_plane::{
    ControlPlaneAgentServerStatus, ControlPlaneCleanupSnapshot, ControlPlaneContainmentSnapshot,
    ControlPlaneConversationEvent, ControlPlaneDaemonSnapshot, ControlPlaneDaemonState,
    ControlPlaneDaemonStatus, ControlPlaneFileChange, ControlPlaneFileChangeKind,
    ControlPlaneIssueRuntimeState, ControlPlaneIssueSnapshot, ControlPlaneLeaseSnapshot,
    ControlPlaneMemoryServerStatus, ControlPlaneMemorySnapshot, ControlPlaneMetricsSnapshot,
    ControlPlaneOperatorSnapshot, ControlPlaneParentSnapshot, ControlPlaneProviderSnapshot,
    ControlPlaneRecentEvent, ControlPlaneRecentEventKind, ControlPlaneRepairSnapshot,
    ControlPlaneRepositorySnapshot, ControlPlaneVerificationSnapshot, ControlPlaneWorkerOutcome,
    SnapshotEnvelope,
};
pub use harness::HarnessAdapter;
pub use identifiers::{
    ConversationId, IdentifierError, IssueId, IssueIdentifier, TrackerStateId, WorkerId,
    WorkspaceKey,
};
pub use issue::{BlockerRef, IssueRef, IssueState, IssueStateCategory, NormalizedIssue};
pub use journal::{EventJournalBackend, EventStream, InMemoryEventJournal, StreamBroker};
pub use repository::{
    CanonicalRepositoryId, RepositoryBinding, RepositoryBindingOutcome, RepositoryIdentity,
    RepositoryIdentityError, RepositoryInventoryEntry, RepositoryRouting, RepositoryRoutingMode,
    SafeRemoteFingerprint, managed_repository_aliases,
};
pub use runtime::{
    ConversationActivityEvent, ConversationMetadata, DetachMetadata, DetachReason,
    HarnessInterruptCommand, HarnessInterruptExpectedNextState, HarnessInterruptReason,
    HarnessInterruptState, HarnessInterruptStatus, HistorySyncStatus, LivenessState,
    ParentVerificationEvidence, ReconnectStatus, ReleaseReason, RetryAttempt,
    RetryCalculationError, RetryEntry, RetryPolicy, RetryReason, RunAttempt, RuntimeLivenessPhase,
    RuntimeProgressSnapshot, RuntimeStreamState, StallMetadata, StreamHealth, WorkerOutcomeKind,
    WorkerOutcomeRecord, WorkspaceRecord,
};
pub use service_tier::{ExecutionProfile, ServiceTier};
pub use snapshot::{
    ComponentHealthSnapshot, DaemonSnapshot, HealthStatus, HierarchyStateSnapshot, IssueSnapshot,
    OrchestratorSnapshot, RetrySnapshot, RuntimeStateSnapshot, RuntimeUsageTotals,
    WorkerAttemptSnapshot,
};
pub use state_machine::{
    IssueExecution, SchedulerState, SchedulerStatus, StateTransitionError, TransitionAction,
};
pub use terminal_log::TerminalLogStore;
pub use time::{DurationMs, TimestampMs};
pub use timeline::{TimelineBuilder, belongs_to_run, payload_run_id};
pub use tracker::{
    TrackerErrorCategory, TrackerIssue, TrackerIssueBlocker, TrackerIssueRef, TrackerIssueState,
    TrackerIssueStateKind, TrackerIssueStateSnapshot, TrackerIssueSummary, TrackerProjectMilestone,
};
pub use waiting::{
    ExternalEvent, ExternalEventKind, IssueObservation, IssueUsage, IssueWait, ProviderObservation,
    WaitReason, Watch, WorkerDisposition,
};

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    use serde_json::json;

    use super::{
        ComponentHealthSnapshot, ConversationMetadata, HarnessInterruptExpectedNextState,
        HarnessInterruptReason, HarnessInterruptStatus, HealthStatus, IssueExecution, IssueId,
        IssueIdentifier, IssueRef, IssueSnapshot, IssueState, IssueStateCategory, NormalizedIssue,
        OrchestratorSnapshot, ReleaseReason, RetryAttempt, RetryEntry, RetryPolicy, RetryReason,
        RunAttempt, RuntimeStreamState, RuntimeUsageTotals, SchedulerStatus, StateTransitionError,
        TimestampMs, WorkerId, WorkerOutcomeKind, WorkerOutcomeRecord, WorkspaceKey,
        WorkspaceRecord,
    };

    fn must<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{error}"),
        }
    }

    fn must_some<T>(value: Option<T>, message: &str) -> T {
        match value {
            Some(value) => value,
            None => panic!("{message}"),
        }
    }

    fn ts(value: u64) -> TimestampMs {
        TimestampMs::new(value)
    }

    fn unique_temp_path(prefix: &str) -> PathBuf {
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();

        std::env::temp_dir().join(format!(
            "opensymphony-domain-{prefix}-{}-{unique_suffix}",
            std::process::id()
        ))
    }

    struct TempPathGuard(PathBuf);

    impl TempPathGuard {
        fn new(path: PathBuf) -> Self {
            Self(path)
        }
    }

    impl Drop for TempPathGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample_issue() -> NormalizedIssue {
        NormalizedIssue {
            id: must(IssueId::new("lin_260")),
            identifier: must(IssueIdentifier::new("COE-260")),
            title: "Domain model and orchestrator state machine".to_owned(),
            description: Some("Define the shared orchestration model.".to_owned()),
            priority: Some(1),
            state: IssueState {
                id: None,
                name: "In Progress".to_owned(),
                category: IssueStateCategory::Active,
            },
            branch_name: Some(
                "leonardogonzalez/coe-260-domain-model-and-orchestrator-state-machine".to_owned(),
            ),
            pr_url: None,
            pr_urls: Vec::new(),
            url: Some(
                "https://linear.app/trilogy-ai-coe/issue/COE-260/domain-model-and-orchestrator-state-machine"
                    .to_owned(),
            ),
            labels: vec!["foundation".to_owned(), "contracts".to_owned()],
            project_id: None,
            project_slug: None,
            project_name: None,
            parent_id: None,
            repository_binding: None,
            blocked_by: Vec::new(),
            sub_issues: vec![IssueRef {
                id: must(IssueId::new("lin_261")),
                identifier: must(IssueIdentifier::new("COE-261")),
                state: "Done".to_owned(),
            }],
            created_at: Some(ts(10)),
            updated_at: Some(ts(20)),
        }
    }

    fn sample_workspace() -> WorkspaceRecord {
        WorkspaceRecord {
            path: PathBuf::from("/tmp/workspaces/COE-260"),
            workspace_key: must(WorkspaceKey::new("COE-260")),
            created_now: false,
            created_at: Some(ts(11)),
            updated_at: Some(ts(21)),
            last_seen_tracker_refresh_at: Some(ts(22)),
        }
    }

    fn sample_run(
        issue: &NormalizedIssue,
        workspace: &WorkspaceRecord,
        attempt: Option<RetryAttempt>,
        claimed_at: TimestampMs,
    ) -> RunAttempt {
        RunAttempt::new(
            must(WorkerId::new("worker-1")),
            issue.id.clone(),
            issue.identifier.clone(),
            workspace.path.clone(),
            claimed_at,
            attempt,
            8,
        )
    }

    fn sample_conversation(fresh_conversation: bool) -> ConversationMetadata {
        ConversationMetadata {
            harness_capability: None,
            execution_profile: None,
            conversation_id: must(super::ConversationId::new("conv_260")),
            server_base_url: Some("http://127.0.0.1:3000".to_owned()),
            transport_target: Some("loopback".to_owned()),
            http_auth_mode: Some("none".to_owned()),
            websocket_auth_mode: Some("none".to_owned()),
            websocket_query_param_name: None,
            fresh_conversation,
            runtime_contract_version: Some("openhands-sdk-agent-server-v1".to_owned()),
            stream_state: RuntimeStreamState::Ready,
            last_event_id: None,
            last_event_kind: None,
            last_event_at: None,
            last_event_summary: None,
            recent_activity: Vec::new(),
            input_tokens: 1024,
            output_tokens: 512,
            cache_read_tokens: 256,
            total_tokens: 1536,
            runtime_seconds: 0,
            next_activity_sequence: 0,
        }
    }

    fn running_execution() -> IssueExecution {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let run = sample_run(&issue, &workspace, None, ts(40));
        let mut execution = IssueExecution::new(issue, ts(30));
        must(execution.attach_workspace(workspace));
        must(execution.claim(run).and_then(|execution| {
            execution.start_running(
                ts(50),
                super::DurationMs::new(10_000),
                Some(sample_conversation(true)),
            )
        }))
    }

    fn claimed_execution() -> IssueExecution {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let run = sample_run(&issue, &workspace, None, ts(40));
        let mut execution = IssueExecution::new(issue, ts(30));
        must(execution.attach_workspace(workspace));
        must(execution.claim(run))
    }

    #[test]
    fn state_transitions_are_explicit_and_testable() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        assert_eq!(execution.status(), SchedulerStatus::Claimed);

        let mut session = sample_conversation(true);
        session.stream_state = RuntimeStreamState::Attaching;

        let mut execution =
            must(execution.start_running(ts(50), super::DurationMs::new(300_000), Some(session)));
        assert_eq!(execution.status(), SchedulerStatus::Running);

        must(execution.record_turn_started(ts(55)));
        must(execution.observe_runtime_event(
            ts(56),
            Some("evt_1".to_owned()),
            Some("conversation_state_update".to_owned()),
            Some("ready".to_owned()),
            None,
        ));

        let running = must_some(execution.current_run(), "running attempt must exist");
        assert_eq!(running.turn_count, 1);
        let outcome = WorkerOutcomeRecord::from_run(
            running,
            WorkerOutcomeKind::Succeeded,
            ts(60),
            Some("worker exited cleanly".to_owned()),
            None,
        );

        let retry = must(RetryEntry::continuation(
            &issue,
            running.attempt,
            0,
            ts(60),
            RetryPolicy::default(),
        ));

        let execution = must(execution.queue_retry(retry.clone(), outcome.clone()));
        assert_eq!(execution.status(), SchedulerStatus::RetryQueued);
        assert_eq!(
            must_some(execution.retry(), "retry metadata must exist").attempt,
            retry.attempt
        );
        let retry_snapshot = execution.snapshot();
        assert_eq!(
            must_some(
                retry_snapshot.conversation,
                "retry-queued snapshots must retain conversation metadata",
            )
            .conversation_id
            .as_str(),
            "conv_260"
        );
        assert_eq!(
            must_some(
                execution.last_worker_outcome(),
                "last worker outcome must be recorded",
            )
            .outcome,
            WorkerOutcomeKind::Succeeded
        );

        let retry_run = sample_run(&issue, &workspace, Some(retry.attempt), ts(61));
        let execution = must(execution.claim(retry_run));
        assert_eq!(execution.status(), SchedulerStatus::Claimed);
        assert_eq!(
            must_some(execution.current_run(), "claimed retry run must exist").normal_retry_count,
            1
        );

        let execution = must(execution.release(ts(70), ReleaseReason::TrackerInactive, None));
        assert_eq!(execution.status(), SchedulerStatus::Released);

        let snapshot = execution.snapshot();
        assert_eq!(snapshot.runtime.state, SchedulerStatus::Released);
        assert_eq!(
            snapshot.runtime.release_reason,
            Some(ReleaseReason::TrackerInactive)
        );
        assert_eq!(snapshot.recent_worker_outcomes.len(), 1);
    }

    #[test]
    fn records_operator_cancel_interrupt_request() {
        let mut execution = running_execution();
        let (command, queued) = must(execution.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));

        assert!(queued);
        assert_eq!(command.run_id, "COE-260");
        assert_eq!(command.harness_kind, "openhands_agent_server");
        assert_eq!(command.reason, HarnessInterruptReason::OperatorCancel);
        assert_eq!(
            execution.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::Requested)
        );
    }

    #[test]
    fn records_tracker_merging_interrupt_request() {
        let mut execution = running_execution();
        let (command, queued) = must(execution.request_interrupt(
            "codex_app_server",
            Some("turn-1".to_string()),
            HarnessInterruptReason::TrackerMergingSupersedesHumanReview,
            HarnessInterruptExpectedNextState::CloseoutPending,
            ts(60),
        ));

        assert!(queued);
        assert_eq!(command.turn_id.as_deref(), Some("turn-1"));
        assert_eq!(
            command.reason,
            HarnessInterruptReason::TrackerMergingSupersedesHumanReview
        );
    }

    #[test]
    fn repeated_interrupt_request_is_idempotent_for_active_run() {
        let mut execution = running_execution();
        let first_command = {
            let (command, queued) = must(execution.request_interrupt(
                "openhands_agent_server",
                None,
                HarnessInterruptReason::OperatorCancel,
                HarnessInterruptExpectedNextState::Paused,
                ts(60),
            ));
            assert!(queued);
            command
        };

        let (second_command, queued) = must(execution.request_interrupt(
            "openhands_agent_server",
            Some("ignored".to_string()),
            HarnessInterruptReason::TrackerMergingSupersedesHumanReview,
            HarnessInterruptExpectedNextState::CloseoutPending,
            ts(61),
        ));

        assert!(!queued);
        assert_eq!(second_command, first_command);
    }

    #[test]
    fn acknowledged_interrupt_replaces_command_without_losing_stop_state() {
        let mut execution = running_execution();
        must(execution.request_interrupt(
            "openhands_agent_server",
            Some("turn-1".to_string()),
            HarnessInterruptReason::TrackerMergingSupersedesHumanReview,
            HarnessInterruptExpectedNextState::CloseoutPending,
            ts(60),
        ));
        must(execution.acknowledge_interrupt(ts(61)));

        let (command, queued) = must(execution.request_interrupt(
            "openhands_agent_server",
            Some("turn-2".to_string()),
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(62),
        ));

        assert!(!queued);
        assert_eq!(command.reason, HarnessInterruptReason::OperatorCancel);
        assert_eq!(command.turn_id.as_deref(), Some("turn-2"));
        assert_eq!(
            execution.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::Acknowledged)
        );
        assert_eq!(
            execution
                .interrupt()
                .map(|interrupt| interrupt.command.reason),
            Some(HarnessInterruptReason::OperatorCancel)
        );
    }

    #[test]
    fn interrupt_idempotency_does_not_cross_reopened_runs() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let mut execution = must(execution.start_running(
            ts(50),
            super::DurationMs::new(10_000),
            Some(sample_conversation(true)),
        ));

        let (first_command, queued) = must(execution.request_interrupt(
            "openhands_agent_server",
            Some("turn-1".to_string()),
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        assert!(queued);

        let execution = must(execution.release(ts(70), ReleaseReason::TrackerInactive, None));
        let execution = must(execution.reopen(ts(80)));

        let run = sample_run(&issue, &workspace, None, ts(90));
        let execution = must(execution.claim(run));
        assert!(execution.interrupt().is_none());

        let mut conversation = sample_conversation(false);
        conversation.conversation_id = must(super::ConversationId::new("conv_261"));
        let mut execution = must(execution.start_running(
            ts(100),
            super::DurationMs::new(10_000),
            Some(conversation),
        ));
        let (second_command, queued) = must(execution.request_interrupt(
            "openhands_agent_server",
            Some("turn-2".to_string()),
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(110),
        ));

        assert!(queued);
        assert_ne!(second_command, first_command);
        assert_eq!(second_command.conversation_id.as_str(), "conv_261");
        assert_eq!(second_command.turn_id.as_deref(), Some("turn-2"));
    }

    #[test]
    fn interrupt_status_records_acknowledged_failed_and_timeout() {
        let mut acknowledged = running_execution();
        must(acknowledged.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        must(acknowledged.acknowledge_interrupt(ts(61)));
        assert_eq!(
            acknowledged.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::Acknowledged)
        );

        let mut failed = running_execution();
        must(failed.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        must(failed.fail_interrupt(ts(62), "adapter refused interrupt"));
        assert_eq!(
            failed.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::Failed)
        );

        let mut timed_out = running_execution();
        must(timed_out.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        must(timed_out.timeout_interrupt(ts(63), "ack timeout"));
        assert_eq!(
            timed_out.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::TimedOut)
        );
    }

    #[test]
    fn failed_or_timed_out_interrupt_can_be_retried_for_the_same_run() {
        for timed_out in [false, true] {
            let mut execution = running_execution();
            let (command, queued) = must(execution.request_interrupt(
                "openhands_agent_server",
                None,
                HarnessInterruptReason::SchedulerAbort,
                HarnessInterruptExpectedNextState::Released,
                ts(60),
            ));
            assert!(queued);
            if timed_out {
                must(execution.timeout_interrupt(ts(61), "ack timeout"));
            } else {
                must(execution.fail_interrupt(ts(61), "adapter refused interrupt"));
            }

            let (retry_command, retry_queued) = must(execution.request_interrupt(
                "openhands_agent_server",
                None,
                HarnessInterruptReason::SchedulerAbort,
                HarnessInterruptExpectedNextState::Released,
                ts(62),
            ));
            assert!(retry_queued);
            assert_eq!(retry_command, command);
            assert_eq!(
                execution.interrupt().map(|interrupt| interrupt.status),
                Some(HarnessInterruptStatus::Requested)
            );
        }
    }

    #[test]
    fn failed_interrupt_retry_rebuilds_a_changed_request() {
        let mut execution = running_execution();
        must(execution.request_interrupt(
            "openhands_agent_server",
            Some("turn-1".to_string()),
            HarnessInterruptReason::TrackerMergingSupersedesHumanReview,
            HarnessInterruptExpectedNextState::CloseoutPending,
            ts(60),
        ));
        must(execution.fail_interrupt(ts(61), "adapter refused interrupt"));

        let (command, queued) = must(execution.request_interrupt(
            "codex_app_server",
            Some("turn-2".to_string()),
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(62),
        ));

        assert!(queued);
        assert_eq!(command.harness_kind, "codex_app_server");
        assert_eq!(command.turn_id.as_deref(), Some("turn-2"));
        assert_eq!(command.reason, HarnessInterruptReason::OperatorCancel);
        assert_eq!(
            command.expected_next_state,
            HarnessInterruptExpectedNextState::Paused
        );
    }

    #[test]
    fn cancel_failed_outcome_marks_requested_interrupt_failed() {
        let mut execution = running_execution();
        must(execution.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        let run = execution.current_run().expect("active run").clone();
        let outcome = WorkerOutcomeRecord::from_run(
            &run,
            WorkerOutcomeKind::CancelFailed,
            ts(70),
            Some("cancel failed".to_owned()),
            Some("adapter refused interrupt".to_owned()),
        );

        let execution =
            must(execution.release(ts(71), ReleaseReason::TrackerInactive, Some(outcome)));

        let interrupt = execution.interrupt().expect("interrupt state");
        assert_eq!(interrupt.status, HarnessInterruptStatus::Failed);
        assert_eq!(
            interrupt.detail.as_deref(),
            Some("adapter refused interrupt")
        );
    }

    #[test]
    fn non_cancel_outcome_does_not_infer_interrupt_terminal_status() {
        let mut execution = running_execution();
        must(execution.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        let run = execution.current_run().expect("active run").clone();
        let outcome = WorkerOutcomeRecord::from_run(
            &run,
            WorkerOutcomeKind::Succeeded,
            ts(70),
            Some("worker completed before interrupt acknowledgement".to_owned()),
            None,
        );

        let execution = must(execution.release(ts(71), ReleaseReason::Completed, Some(outcome)));

        assert_eq!(
            execution.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::Requested)
        );
    }

    #[test]
    fn request_interrupt_rejects_inactive_states_and_missing_conversation() {
        let mut unclaimed = IssueExecution::new(sample_issue(), ts(30));
        assert!(matches!(
            unclaimed.request_interrupt(
                "openhands_agent_server",
                None,
                HarnessInterruptReason::OperatorCancel,
                HarnessInterruptExpectedNextState::Paused,
                ts(60),
            ),
            Err(StateTransitionError::InvalidTransition {
                from: SchedulerStatus::Unclaimed,
                ..
            })
        ));

        let mut claimed = claimed_execution();
        assert!(matches!(
            claimed.request_interrupt(
                "openhands_agent_server",
                None,
                HarnessInterruptReason::OperatorCancel,
                HarnessInterruptExpectedNextState::Paused,
                ts(60),
            ),
            Err(StateTransitionError::ConversationNotAttached)
        ));

        let retry_issue = sample_issue();
        let retry = RetryEntry::failure(
            &retry_issue,
            None,
            1,
            ts(80),
            RetryReason::Failure,
            Some("failed".to_owned()),
            RetryPolicy::default(),
        )
        .expect("retry entry");
        let outcome = WorkerOutcomeRecord::from_run(
            claimed.current_run().expect("claimed run"),
            WorkerOutcomeKind::Failed,
            ts(70),
            None,
            Some("failed".to_owned()),
        );
        let mut retry_queued = must(claimed.queue_retry(retry, outcome));
        assert!(matches!(
            retry_queued.request_interrupt(
                "openhands_agent_server",
                None,
                HarnessInterruptReason::OperatorCancel,
                HarnessInterruptExpectedNextState::Paused,
                ts(90),
            ),
            Err(StateTransitionError::InvalidTransition {
                from: SchedulerStatus::RetryQueued,
                ..
            })
        ));

        let mut released =
            must(running_execution().release(ts(90), ReleaseReason::Cancelled, None));
        assert!(matches!(
            released.request_interrupt(
                "openhands_agent_server",
                None,
                HarnessInterruptReason::OperatorCancel,
                HarnessInterruptExpectedNextState::Paused,
                ts(91),
            ),
            Err(StateTransitionError::InvalidTransition {
                from: SchedulerStatus::Released,
                ..
            })
        ));
    }

    #[test]
    fn terminal_interrupt_status_updates_are_noops() {
        let mut acknowledged = running_execution();
        must(acknowledged.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        must(acknowledged.acknowledge_interrupt(ts(61)));
        must(acknowledged.fail_interrupt(ts(62), "late failure"));
        assert_eq!(
            acknowledged.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::Acknowledged)
        );

        let mut failed = running_execution();
        must(failed.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        must(failed.fail_interrupt(ts(62), "adapter refused interrupt"));
        must(failed.timeout_interrupt(ts(63), "late timeout"));
        assert_eq!(
            failed.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::Failed)
        );

        let mut timed_out = running_execution();
        must(timed_out.request_interrupt(
            "openhands_agent_server",
            None,
            HarnessInterruptReason::OperatorCancel,
            HarnessInterruptExpectedNextState::Paused,
            ts(60),
        ));
        must(timed_out.timeout_interrupt(ts(63), "ack timeout"));
        must(timed_out.acknowledge_interrupt(ts(64)));
        assert_eq!(
            timed_out.interrupt().map(|interrupt| interrupt.status),
            Some(HarnessInterruptStatus::TimedOut)
        );
    }

    #[test]
    fn invalid_transitions_and_attempt_mismatches_are_rejected() {
        let issue = sample_issue();
        let workspace = sample_workspace();

        let execution = IssueExecution::new(issue.clone(), ts(30));
        let error = match execution.start_running(ts(50), super::DurationMs::new(10_000), None) {
            Ok(_) => panic!("starting from unclaimed should fail"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            StateTransitionError::InvalidTransition { .. }
        ));

        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));
        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let outcome = WorkerOutcomeRecord {
            worker_id: must(WorkerId::new("worker-1")),
            attempt: None,
            outcome: WorkerOutcomeKind::Failed,
            started_at: ts(40),
            finished_at: ts(41),
            turn_count: 0,
            summary: None,
            error: Some("boom".to_owned()),
            harness_stopped: false,
            parent_verification: None,
        };
        let retry = must(RetryEntry::failure(
            &issue,
            None,
            0,
            ts(41),
            RetryReason::Failure,
            Some("boom".to_owned()),
            RetryPolicy::default(),
        ));
        let execution = must(execution.queue_retry(retry.clone(), outcome));

        let wrong_attempt_run = sample_run(&issue, &workspace, None, ts(42));
        let error = match execution.claim(wrong_attempt_run) {
            Ok(_) => panic!("claiming with the wrong retry attempt should fail"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            StateTransitionError::AttemptMismatch { .. }
        ));
    }

    #[test]
    fn claim_rejects_runs_without_an_attached_workspace() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let execution = IssueExecution::new(issue.clone(), ts(30));
        let run = sample_run(&issue, &workspace, None, ts(40));

        let error = match execution.claim(run) {
            Ok(_) => panic!("claiming without an attached workspace should fail"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            StateTransitionError::WorkspaceNotAttached { .. }
        ));
    }

    #[test]
    fn start_running_requires_conversation_metadata_for_first_run() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let error = match execution.start_running(ts(50), super::DurationMs::new(300), None) {
            Ok(_) => panic!("starting the first run without conversation metadata should fail"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            StateTransitionError::ConversationNotAttached
        ));
    }

    #[test]
    fn start_running_can_reuse_retained_conversation_metadata() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let execution = must(execution.start_running(
            ts(50),
            super::DurationMs::new(300),
            Some(sample_conversation(false)),
        ));
        let execution = must(execution.release(ts(60), ReleaseReason::TrackerInactive, None));
        let execution = must(execution.reopen(ts(70)));

        let run = sample_run(&issue, &workspace, None, ts(80));
        let execution = must(execution.claim(run));
        let execution = must(execution.start_running(ts(90), super::DurationMs::new(300), None));

        assert_eq!(
            must_some(
                execution.conversation(),
                "retained conversation metadata should be reused",
            )
            .conversation_id
            .as_str(),
            "conv_260"
        );
        assert_eq!(execution.status(), SchedulerStatus::Running);
    }

    #[test]
    fn claim_accepts_equivalent_normalized_workspace_paths() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let mut run = sample_run(&issue, &workspace, None, ts(40));
        run.workspace_path = PathBuf::from("/tmp/workspaces/../workspaces/COE-260");

        let execution = must(execution.claim(run));
        assert_eq!(execution.status(), SchedulerStatus::Claimed);
    }

    #[cfg(unix)]
    #[test]
    fn claim_accepts_workspace_paths_with_equivalent_symlink_roots() {
        let issue = sample_issue();
        let temp_root = unique_temp_path("workspace-symlink");
        let _temp_root_guard = TempPathGuard::new(temp_root.clone());
        let canonical_root = temp_root.join("canonical-root");
        let canonical_workspace = canonical_root.join("COE-260");
        let symlink_root = temp_root.join("symlink-root");

        must(fs::create_dir_all(&canonical_workspace));
        must(symlink(&canonical_root, &symlink_root));

        let workspace = WorkspaceRecord {
            path: symlink_root.join("COE-260"),
            ..sample_workspace()
        };

        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let mut run = sample_run(&issue, &workspace, None, ts(40));
        run.workspace_path = canonical_workspace;

        let execution = must(execution.claim(run));
        assert_eq!(execution.status(), SchedulerStatus::Claimed);
    }

    #[test]
    fn workspace_keys_are_sanitized_on_creation() {
        assert_eq!(must(WorkspaceKey::new("feature/42")).as_str(), "feature_42");
        assert_eq!(must(WorkspaceKey::new("../tmp")).as_str(), ".._tmp");
        assert_eq!(
            must(WorkspaceKey::new("Bug: weird path")).as_str(),
            "Bug__weird_path"
        );
    }

    #[test]
    fn retry_delay_math_matches_continuation_and_failure_rules() {
        let issue = sample_issue();
        let policy = RetryPolicy::default();

        let continuation = must(RetryEntry::continuation(&issue, None, 0, ts(100), policy));
        assert_eq!(continuation.attempt.get(), 1);
        assert_eq!(continuation.normal_retry_count, 1);
        assert_eq!(continuation.due_at, ts(1_100));

        let first_failure = must(RetryEntry::failure(
            &issue,
            None,
            1,
            ts(100),
            RetryReason::Failure,
            Some("first failure".to_owned()),
            policy,
        ));
        assert_eq!(first_failure.attempt.get(), 1);
        assert_eq!(first_failure.normal_retry_count, 2);
        assert_eq!(first_failure.due_at, ts(10_100));

        let capped_policy = RetryPolicy {
            continuation_delay_ms: super::DurationMs::new(1_000),
            failure_base_delay_ms: super::DurationMs::new(10_000),
            max_backoff_ms: super::DurationMs::new(25_000),
        };
        let fifth_attempt = must(RetryAttempt::new(5));
        assert_eq!(
            capped_policy.failure_delay(fifth_attempt),
            super::DurationMs::new(25_000)
        );
    }

    #[test]
    fn reopen_preserves_workspace_and_conversation_after_inactive_release() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let execution = must(execution.start_running(
            ts(50),
            super::DurationMs::new(300_000),
            Some(sample_conversation(false)),
        ));
        let execution = must(execution.release(ts(60), ReleaseReason::TrackerInactive, None));
        let execution = must(execution.reopen(ts(70)));

        assert_eq!(execution.status(), SchedulerStatus::Unclaimed);
        assert_eq!(execution.workspace(), Some(&workspace));
        assert!(execution.conversation().is_some());
    }

    #[test]
    fn reopen_clears_workspace_and_conversation_after_terminal_release() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let execution = must(execution.start_running(
            ts(50),
            super::DurationMs::new(300_000),
            Some(sample_conversation(false)),
        ));
        let execution = must(execution.release(ts(60), ReleaseReason::TrackerTerminal, None));
        let execution = must(execution.reopen(ts(70)));

        assert_eq!(execution.status(), SchedulerStatus::Unclaimed);
        assert!(execution.workspace().is_none());
        assert!(execution.conversation().is_none());
    }

    #[test]
    fn recent_worker_outcomes_are_bounded_to_latest_window() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let mut next_attempt = None;

        for index in 0_u64..12 {
            let claimed_at = ts(40 + index * 10);
            let run = sample_run(&issue, &workspace, next_attempt, claimed_at);
            execution = must(execution.claim(run));

            let current_run = must_some(execution.current_run(), "claimed run must exist");
            let summary = format!("outcome {index}");
            let finished_at = ts(45 + index * 10);
            let outcome = WorkerOutcomeRecord::from_run(
                current_run,
                WorkerOutcomeKind::Failed,
                finished_at,
                Some(summary.clone()),
                Some("boom".to_owned()),
            );
            let retry = must(RetryEntry::failure(
                &issue,
                current_run.attempt,
                0,
                finished_at,
                RetryReason::Failure,
                Some("boom".to_owned()),
                RetryPolicy::default(),
            ));

            next_attempt = Some(retry.attempt);
            execution = must(execution.queue_retry(retry, outcome));
        }

        let snapshot = execution.snapshot();
        assert_eq!(
            snapshot
                .last_worker_outcome
                .as_ref()
                .and_then(|outcome| outcome.summary.as_deref()),
            Some("outcome 11")
        );
        assert_eq!(snapshot.recent_worker_outcomes.len(), 10);
        assert_eq!(
            snapshot.recent_worker_outcomes[0].summary.as_deref(),
            Some("outcome 2")
        );
        assert_eq!(
            snapshot.recent_worker_outcomes[9].summary.as_deref(),
            Some("outcome 11")
        );
    }

    #[test]
    fn snapshot_models_serialize_stably() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));
        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let issue_snapshot = IssueSnapshot::from(&execution);

        let snapshot = OrchestratorSnapshot::new(
            ts(100),
            super::DaemonSnapshot::new(
                HealthStatus::Healthy,
                30_000,
                4,
                Some(ts(90)),
                ComponentHealthSnapshot {
                    status: HealthStatus::Healthy,
                    detail: Some("ready".to_owned()),
                    updated_at: Some(ts(95)),
                },
                RuntimeUsageTotals::default(),
            ),
            vec![issue_snapshot],
        );

        let json = must(serde_json::to_value(&snapshot));
        assert_eq!(json["generated_at"], json!(100));
        assert_eq!(json["daemon"]["health"], json!("healthy"));
        assert_eq!(json["daemon"]["running_issue_count"], json!(0));
        assert_eq!(json["issues"][0]["issue"]["identifier"], json!("COE-260"));
        assert_eq!(json["issues"][0]["runtime"]["state"], json!("claimed"));
        assert_eq!(
            json["issues"][0]["workspace"]["path"],
            json!("/tmp/workspaces/COE-260")
        );
        assert_eq!(json["issues"][0]["retry"], serde_json::Value::Null);
    }

    #[test]
    fn replayed_runtime_events_do_not_hide_existing_stalls() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let mut execution = must(execution.start_running(
            ts(50),
            super::DurationMs::new(300),
            Some(sample_conversation(false)),
        ));

        must(execution.observe_runtime_event(
            ts(60),
            Some("evt_latest".to_owned()),
            Some("conversation_state_update".to_owned()),
            Some("ready".to_owned()),
            None,
        ));
        must(execution.observe_runtime_event(
            ts(55),
            Some("evt_old".to_owned()),
            Some("tool_call".to_owned()),
            Some("replayed".to_owned()),
            None,
        ));

        let conversation = must_some(
            execution.conversation(),
            "running execution must keep conversation metadata",
        );
        assert_eq!(conversation.last_event_at, Some(ts(60)));
        assert_eq!(conversation.last_event_id.as_deref(), Some("evt_latest"));

        let snapshot = execution.snapshot();
        assert_eq!(snapshot.runtime.last_event_at, Some(ts(60)));
        assert_eq!(snapshot.runtime.stalled_at, Some(ts(360)));
    }

    #[test]
    fn delayed_operator_resolution_restarts_idle_clock_without_extending_absolute_cap() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));
        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let mut execution = must(execution.start_running(
            ts(50),
            super::DurationMs::new(100),
            Some(sample_conversation(false)),
        ));
        // Both an answered request and a callback closed by the peer use this
        // transition; each may arrive after the prior idle deadline.
        execution.observe_operator_resolution(ts(500));
        assert_eq!(execution.snapshot().runtime.stalled_at, Some(ts(600)));
        execution.observe_operator_resolution(ts(800));
        assert_eq!(execution.snapshot().runtime.stalled_at, Some(ts(900)));

        let mut capped = super::StallMetadata::with_runtime_cap(
            ts(50),
            super::DurationMs::new(100),
            Some(super::DurationMs::new(700)),
        );
        capped.observe_activity(ts(500));
        assert_eq!(capped.stalled_at, ts(600));
        capped.observe_activity(ts(800));
        assert_eq!(capped.stalled_at, ts(750));
    }

    #[test]
    fn attach_workspace_rejects_rebinding_to_different_identity() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue, ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let rebound_workspace = WorkspaceRecord {
            path: PathBuf::from("/tmp/workspaces/COE-260-alt"),
            workspace_key: must(WorkspaceKey::new("COE-260-alt")),
            ..workspace.clone()
        };

        let error = match execution.attach_workspace(rebound_workspace) {
            Ok(_) => panic!("rebinding a different workspace identity should fail"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            StateTransitionError::WorkspaceIdentityMismatch { .. }
        ));
        assert_eq!(execution.workspace(), Some(&workspace));
    }

    #[test]
    fn attach_workspace_rejects_first_binding_for_the_wrong_issue_path() {
        let issue = sample_issue();
        let workspace = WorkspaceRecord {
            path: PathBuf::from("/tmp/workspaces/COE-261"),
            workspace_key: must(WorkspaceKey::new("COE-260")),
            ..sample_workspace()
        };
        let mut execution = IssueExecution::new(issue, ts(30));

        let error = match execution.attach_workspace(workspace) {
            Ok(_) => panic!("first workspace attachment for a different issue path should fail"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            StateTransitionError::WorkspaceIssueMismatch { .. }
        ));
        assert!(execution.workspace().is_none());
    }

    #[test]
    fn attach_workspace_allows_refresh_for_same_identity() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue, ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let refreshed_workspace = WorkspaceRecord {
            updated_at: Some(ts(99)),
            last_seen_tracker_refresh_at: Some(ts(100)),
            ..workspace.clone()
        };

        must(execution.attach_workspace(refreshed_workspace.clone()));
        assert_eq!(execution.workspace(), Some(&refreshed_workspace));
    }

    #[test]
    fn attach_workspace_accepts_a_nested_parent_generation_identity() {
        let issue = sample_issue();
        let parent_key = "parent-COE-260-0123456789abcdef";
        let workspace = WorkspaceRecord {
            path: PathBuf::from(format!("/tmp/workspaces/parents/{parent_key}/4")),
            workspace_key: must(WorkspaceKey::new(parent_key)),
            ..sample_workspace()
        };
        let mut execution = IssueExecution::new(issue, ts(30));

        must(execution.attach_workspace(workspace.clone()));
        assert_eq!(execution.workspace(), Some(&workspace));
    }

    #[test]
    fn retry_queued_execution_adopts_same_key_replacement_generation() {
        let mut execution = claimed_execution();
        let issue = execution.issue().clone();
        let run = execution
            .current_run()
            .expect("claimed execution should have a run")
            .clone();
        let outcome = WorkerOutcomeRecord::from_run(
            &run,
            WorkerOutcomeKind::Failed,
            ts(60),
            None,
            Some("retryable failure".to_owned()),
        );
        let retry = must(RetryEntry::failure(
            &issue,
            run.attempt,
            0,
            ts(60),
            RetryReason::Failure,
            Some("retryable failure".to_owned()),
            RetryPolicy::default(),
        ));
        execution = must(execution.queue_retry(retry, outcome));

        let replacement = WorkspaceRecord {
            path: PathBuf::from("/tmp/workspaces/COE-260--replacement-generation"),
            updated_at: Some(ts(99)),
            ..sample_workspace()
        };
        must(execution.attach_workspace(replacement.clone()));
        assert_eq!(execution.workspace(), Some(&replacement));
    }

    #[test]
    fn running_snapshot_last_event_at_stays_none_without_runtime_events() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let mut execution = must(execution.start_running(
            ts(50),
            super::DurationMs::new(300),
            Some(sample_conversation(false)),
        ));

        must(execution.record_turn_started(ts(55)));

        let snapshot = execution.snapshot();
        assert_eq!(snapshot.runtime.last_event_at, None);
        assert_eq!(snapshot.runtime.stalled_at, Some(ts(355)));
        assert_eq!(
            snapshot
                .runtime
                .worker
                .as_ref()
                .map(|worker| worker.normal_retry_count),
            Some(0)
        );
    }

    #[test]
    fn queue_retry_rejects_outcomes_from_a_different_worker() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(run));
        let outcome = WorkerOutcomeRecord {
            worker_id: must(WorkerId::new("worker-2")),
            attempt: None,
            outcome: WorkerOutcomeKind::Failed,
            started_at: ts(40),
            finished_at: ts(41),
            turn_count: 0,
            summary: Some("stale worker".to_owned()),
            error: Some("boom".to_owned()),
            harness_stopped: false,
            parent_verification: None,
        };
        let retry = must(RetryEntry::failure(
            &issue,
            None,
            0,
            ts(41),
            RetryReason::Failure,
            Some("boom".to_owned()),
            RetryPolicy::default(),
        ));

        let error = match execution.queue_retry(retry, outcome) {
            Ok(_) => panic!("queue_retry should reject stale worker outcomes"),
            Err(error) => error,
        };
        assert!(matches!(error, StateTransitionError::WorkerMismatch { .. }));
    }

    #[test]
    fn queue_retry_rejects_outcomes_from_a_different_attempt() {
        let issue = sample_issue();
        let workspace = sample_workspace();
        let mut execution = IssueExecution::new(issue.clone(), ts(30));
        must(execution.attach_workspace(workspace.clone()));

        let first_run = sample_run(&issue, &workspace, None, ts(40));
        let execution = must(execution.claim(first_run));
        let first_outcome = WorkerOutcomeRecord::from_run(
            must_some(execution.current_run(), "claimed run must exist"),
            WorkerOutcomeKind::Succeeded,
            ts(50),
            Some("completed".to_owned()),
            None,
        );
        let first_retry = must(RetryEntry::continuation(
            &issue,
            None,
            0,
            ts(50),
            RetryPolicy::default(),
        ));
        let execution = must(execution.queue_retry(first_retry.clone(), first_outcome));

        let retry_run = sample_run(&issue, &workspace, Some(first_retry.attempt), ts(60));
        let execution = must(execution.claim(retry_run));
        let stale_outcome = WorkerOutcomeRecord {
            worker_id: must(WorkerId::new("worker-1")),
            attempt: None,
            outcome: WorkerOutcomeKind::Failed,
            started_at: ts(40),
            finished_at: ts(61),
            turn_count: 1,
            summary: Some("old attempt".to_owned()),
            error: Some("boom".to_owned()),
            harness_stopped: false,
            parent_verification: None,
        };
        let retry = must(RetryEntry::failure(
            &issue,
            Some(first_retry.attempt),
            1,
            ts(61),
            RetryReason::Failure,
            Some("boom".to_owned()),
            RetryPolicy::default(),
        ));

        let error = match execution.queue_retry(retry, stale_outcome) {
            Ok(_) => panic!("queue_retry should reject stale attempt outcomes"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            StateTransitionError::AttemptMismatch { .. }
        ));
    }
}
