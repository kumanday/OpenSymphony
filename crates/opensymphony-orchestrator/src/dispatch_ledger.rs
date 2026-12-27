//! Decides whether an active issue may start another model-backed run.
//!
//! Tracker state says whether an issue is *active*. This ledger separately
//! records whether there is anything for a model to do, so an issue can stay
//! active and visible while it waits without inference.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::opensymphony_domain::{
    ConversationId, DurationMs, ExternalEvent, ExternalEventKind, IssueObservation, IssueUsage,
    IssueWait, TimestampMs, WaitReason, Watch, WorkerDisposition, WorkerOutcomeKind,
};

/// Allowance for clock differences when attributing a comment to the worker
/// that just finished.
const WORKER_AUTHORSHIP_GRACE_MS: u64 = 5_000;

/// First recheck of a wait that OpenSymphony cannot watch. Each recheck that
/// changes nothing doubles the next delay, up to eight times this one.
const UNWATCHED_RECHECK_MS: u64 = 30 * 60_000;
const MAX_UNWATCHED_RECHECK_DOUBLINGS: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchPolicy {
    /// Normalized names of active states that are observed without inference.
    pub waiting_states: BTreeSet<String>,
    pub max_no_progress_continuations: u32,
    pub max_consecutive_failures: u32,
    pub max_runs_per_issue: Option<u64>,
    pub max_tokens_per_issue: Option<u64>,
}

impl Default for DispatchPolicy {
    fn default() -> Self {
        Self {
            waiting_states: BTreeSet::from(["human review".to_owned()]),
            max_no_progress_continuations: 3,
            max_consecutive_failures: 10,
            max_runs_per_issue: None,
            max_tokens_per_issue: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenCounters {
    pub input: u64,
    pub cache_read: u64,
    pub output: u64,
    pub total: u64,
}

/// A finished run whose effect on the workspace is still being determined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct UnsettledRun {
    outcome: WorkerOutcomeKind,
    disposition: Option<WorkerDisposition>,
    state: String,
    state_unconfirmed: bool,
    finished_at: TimestampMs,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IssueDispatchLedger {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<IssueWait>,
    /// An external change earned one run in a waiting state. Stays set through
    /// launch failures and restarts until that run completes.
    admitted: bool,
    /// Events at or before this time are already visible to the worker.
    baseline_at: TimestampMs,
    last_run_finished_at: Option<TimestampMs>,
    /// Events that already earned a run. Guards against provider clocks that
    /// run ahead of ours and covers events without a timestamp.
    handled_events: BTreeSet<String>,
    // Conflicts are outstanding work, not historical activity. A missing or
    // recomputing PR must never make a consumed head eligible again.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    handled_conflicts: BTreeSet<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_conflict: Option<String>,
    #[serde(skip)]
    pub pull_status: Option<String>,
    /// Untimed events are compared with the first observation of each wait.
    untimed_baseline_pending: bool,
    progress_fingerprint: Option<String>,
    unproductive_runs: u32,
    /// Runs whose effect on the workspace could not be determined.
    unverified_runs: u32,
    failed_runs: u32,
    /// The tracker could not be read when the wait was recorded, so the
    /// worker may have moved the issue during its run.
    wait_state_unconfirmed: bool,
    /// Set while a wait is rechecked on a timer because OpenSymphony cannot
    /// watch it. Holds the detail the worker reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    unwatched_detail: Option<String>,
    /// The parent repair cycle that the counters above belong to.
    #[serde(skip_serializing_if = "Option::is_none")]
    repair_cycle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unsettled_run: Option<UnsettledRun>,
    /// A baseline read after a restart would include the run's own changes, so
    /// an unfinished one is not restored.
    #[serde(skip)]
    unsettled_baseline: Option<(TimestampMs, String)>,
    /// The baseline was read, even if the workspace could not be compared.
    #[serde(skip)]
    baseline_settled: bool,
    /// Set and saved before a worker is started, and cleared once the result
    /// is known. Still set after a restart, it means that OpenSymphony stopped
    /// in between and a turn may have run.
    launching: bool,
    pub usage: IssueUsage,
    /// Last cumulative provider counters seen per conversation.
    conversation_counters: BTreeMap<ConversationId, TokenCounters>,
}

impl IssueDispatchLedger {
    pub fn new(observed_at: TimestampMs) -> Self {
        Self {
            baseline_at: observed_at,
            untimed_baseline_pending: true,
            ..Self::default()
        }
    }

    /// Whether a run may start now. Records the wait when it may not.
    pub fn admit(&mut self, state: &str, now: TimestampMs, policy: &DispatchPolicy) -> bool {
        let waiting_state = policy.waiting_states.contains(state);
        if self.repair_cycle.take().is_some() {
            // The parent moved past the repair these counters describe.
            self.release();
        }
        if !self.wait_is_over(state, now, policy) {
            return false;
        }
        if self.park_if_over_budget(state, now, policy) {
            return false;
        }
        if waiting_state && self.pending_conflict.is_some() {
            self.pending_conflict = None;
            self.admitted = false;
        }
        if waiting_state && !self.admitted {
            self.park(WaitReason::Human, String::new(), state, now, None);
            return false;
        }
        true
    }

    /// Whether a parent repair may start another run. Provider evidence
    /// justifies each repair cycle, so waits from before it do not apply and
    /// neither do waiting states. The limits do.
    pub fn admit_repair(
        &mut self,
        cycle: &str,
        state: &str,
        now: TimestampMs,
        policy: &DispatchPolicy,
    ) -> bool {
        if self.repair_cycle.as_deref() != Some(cycle) {
            self.release();
            self.repair_cycle = Some(cycle.to_owned());
        }
        self.wait_is_over(state, now, policy) && !self.park_if_over_budget(state, now, policy)
    }

    fn wait_is_over(&mut self, state: &str, now: TimestampMs, policy: &DispatchPolicy) -> bool {
        if std::mem::take(&mut self.wait_state_unconfirmed)
            && let Some(wait) = self.wait.as_mut()
        {
            wait.tracker_state = state.to_owned();
        }
        if let Some(wait) = self.wait.as_ref() {
            if wait.tracker_state != state {
                // A tracker transition is a decision made outside the worker.
                self.release();
                self.admitted = !policy.waiting_states.contains(state);
            } else if wait.wake_at.is_some_and(|wake_at| wake_at <= now) {
                // Time passing is not progress, so the counters stand.
                self.end_wait();
                self.admitted = true;
            } else if wait.reason == WaitReason::BudgetExhausted
                && self.budget_detail(policy).is_none()
            {
                self.release();
            } else {
                return false;
            }
        }
        true
    }

    fn park_if_over_budget(
        &mut self,
        state: &str,
        now: TimestampMs,
        policy: &DispatchPolicy,
    ) -> bool {
        let Some(detail) = self.budget_detail(policy) else {
            return false;
        };
        self.park(WaitReason::BudgetExhausted, detail, state, now, None);
        true
    }

    /// The tracker moved the issue out of every active state.
    pub fn left_active_states(&mut self) {
        self.release();
        self.pending_conflict = None;
        self.admitted = false;
        self.unsettled_run = None;
        self.unsettled_baseline = None;
        self.baseline_settled = false;
    }

    /// Called when a run is launched: everything visible now is its input.
    pub fn run_started(&mut self, now: TimestampMs) {
        self.launching = false;
        self.baseline_at = now;
        self.last_run_finished_at = None;
        self.usage.model_runs = self.usage.model_runs.saturating_add(1);
    }

    /// Called, and saved, before a worker is started or reattached.
    pub fn launch_begins(&mut self) {
        self.launching = true;
    }

    /// The launch started no new turn.
    pub fn launch_ended(&mut self) {
        self.launching = false;
    }

    pub fn is_launching(&self) -> bool {
        self.launching
    }

    /// Whether a run was launched and its end never recorded.
    pub fn has_unrecorded_run(&self) -> bool {
        self.launching
            || (self.usage.model_runs > 0
                && self.last_run_finished_at.is_none()
                && self.unsettled_run.is_none())
    }

    /// Count a launch that a restart cut short as a failed run, because its
    /// turn may have used tokens. Returns whether there was one.
    pub fn count_interrupted_launch(
        &mut self,
        state: &str,
        now: TimestampMs,
        policy: &DispatchPolicy,
    ) -> bool {
        if !std::mem::take(&mut self.launching) {
            return false;
        }
        self.usage.model_runs = self.usage.model_runs.saturating_add(1);
        self.record_failure(state, now, policy);
        true
    }

    pub fn needs_progress_baseline(&self) -> bool {
        self.progress_fingerprint.is_none() && self.usage.model_runs == 0 && !self.baseline_settled
    }

    /// Read the workspace before the first run. That run does not start until
    /// the fingerprint arrives through [`Self::settle`], or it would include
    /// the run's own changes.
    pub fn expect_progress_baseline(&mut self, state: String, requested_at: TimestampMs) {
        self.unsettled_baseline = Some((requested_at, state));
    }

    /// Record a finished run. No further run starts until its fingerprint
    /// arrives through [`Self::settle`]. `state_unconfirmed` means the first
    /// state the tracker confirms becomes the state of a resulting wait. A
    /// repair is scheduled by its parent controller, which a reported wait must
    /// not hold back.
    pub fn expect_settlement(
        &mut self,
        outcome: WorkerOutcomeKind,
        disposition: Option<WorkerDisposition>,
        state: String,
        state_unconfirmed: bool,
        repairing: bool,
        finished_at: TimestampMs,
    ) {
        if !repairing {
            self.repair_cycle = None;
        }
        let disposition = disposition.filter(|_| !repairing);
        self.unsettled_run = Some(UnsettledRun {
            outcome,
            disposition,
            state,
            state_unconfirmed,
            finished_at,
        });
    }

    /// Whether the next run must wait for a fingerprint.
    pub fn is_settling(&self) -> bool {
        self.awaited_fingerprint().is_some()
    }

    pub fn is_reading_baseline(&self) -> bool {
        self.unsettled_baseline.is_some()
    }

    /// Identifies the fingerprint needed next, if any.
    pub fn awaited_fingerprint(&self) -> Option<TimestampMs> {
        self.unsettled_baseline
            .as_ref()
            .map(|(requested_at, _)| *requested_at)
            .or_else(|| self.unsettled_run.as_ref().map(|run| run.finished_at))
    }

    /// Deliver the content fingerprint named by [`Self::awaited_fingerprint`].
    pub fn settle(&mut self, content: Option<String>, policy: &DispatchPolicy) {
        let fingerprint = |state: &str| content.map(|content| format!("{state}|{content}"));
        if let Some((_, state)) = self.unsettled_baseline.take() {
            self.progress_fingerprint = fingerprint(&state);
            self.baseline_settled = true;
        } else if let Some(run) = self.unsettled_run.take() {
            self.run_finished(
                run.outcome,
                run.disposition,
                fingerprint(&run.state),
                &run.state,
                run.finished_at,
                policy,
            );
            self.wait_state_unconfirmed = run.state_unconfirmed && self.wait.is_some();
        }
    }

    fn run_finished(
        &mut self,
        outcome: WorkerOutcomeKind,
        disposition: Option<WorkerDisposition>,
        progress_fingerprint: Option<String>,
        state: &str,
        now: TimestampMs,
        policy: &DispatchPolicy,
    ) {
        self.pending_conflict = None;
        self.pull_status = None;
        self.last_run_finished_at = Some(now);
        self.untimed_baseline_pending = true;
        let verified = progress_fingerprint.is_some();
        let progressed = verified && self.progress_fingerprint != progress_fingerprint;
        if progressed {
            self.progress_fingerprint = progress_fingerprint;
            self.unproductive_runs = 0;
            self.failed_runs = 0;
        }
        if outcome != WorkerOutcomeKind::Succeeded {
            self.record_failure(state, now, policy);
            return;
        }
        // A wake time that has already passed means the work is due now.
        let (disposition, due) = match disposition {
            Some(disposition) if disposition.wake_at.is_some_and(|wake_at| wake_at <= now) => {
                (None, true)
            }
            disposition => (disposition, false),
        };
        self.admitted = due;
        self.failed_runs = 0;
        if !verified {
            self.unverified_runs = self.unverified_runs.saturating_add(1);
        } else {
            self.unverified_runs = 0;
            if !progressed {
                self.unproductive_runs = self.unproductive_runs.saturating_add(1);
            }
        }
        let limit = if self.unproductive_runs >= policy.max_no_progress_continuations {
            Some(format!(
                "{} consecutive runs without a changed commit, file or tracker state",
                self.unproductive_runs
            ))
        } else if self.unverified_runs >= policy.max_consecutive_failures {
            // Inconclusive runs get a longer leash, but not an endless one.
            Some(format!(
                "{} consecutive runs whose changes could not be checked",
                self.unverified_runs
            ))
        } else {
            None
        };
        match (disposition, limit) {
            // These waits need a person, so they cannot become a polling loop.
            (Some(disposition), limit)
                if limit.is_none()
                    || matches!(
                        disposition.waiting_for,
                        WaitReason::Human | WaitReason::ExternalDependency
                    ) =>
            {
                self.park(
                    disposition.waiting_for,
                    disposition.detail,
                    state,
                    now,
                    disposition.wake_at,
                );
            }
            (disposition, Some(mut detail)) => {
                if let Some(reported) = disposition.filter(|wait| !wait.detail.is_empty()) {
                    detail = format!("{detail}; the last one reported: {}", reported.detail);
                }
                self.admitted = false;
                self.park(WaitReason::NoProgress, detail, state, now, None);
            }
            _ => {}
        }
    }

    fn record_failure(&mut self, state: &str, now: TimestampMs, policy: &DispatchPolicy) {
        self.failed_runs = self.failed_runs.saturating_add(1);
        if self.failed_runs >= policy.max_consecutive_failures {
            self.admitted = false;
            let detail = format!("{} consecutive failed runs", self.failed_runs);
            self.park(WaitReason::RepeatedFailures, detail, state, now, None);
        }
    }

    /// Apply an observation to a parked issue. Returns true when it wakes.
    pub fn observe(&mut self, observation: &IssueObservation, now: TimestampMs) -> bool {
        let events = &observation.events;
        let Some(reason) = self.wait.as_ref().map(|wait| wait.reason) else {
            return false;
        };
        self.pull_status.clone_from(&observation.pull_status);
        if observation.held
            && matches!(
                reason,
                WaitReason::Checks | WaitReason::Review | WaitReason::Merge
            )
        {
            self.apply_watch(&Watch::Watched, now);
            return false;
        }
        if !observation.partial {
            let present = events
                .iter()
                .map(|event| event.id.as_str())
                .collect::<BTreeSet<_>>();
            self.handled_events
                .retain(|id| present.contains(id.as_str()));
        }
        if self.untimed_baseline_pending {
            // What a partial observation missed belongs to the baseline too.
            self.untimed_baseline_pending = observation.partial;
            self.handled_events.extend(
                events
                    .iter()
                    .filter(|event| {
                        event.at.is_none()
                            && event.kind != ExternalEventKind::PullRequestConflicting
                    })
                    .map(|event| event.id.clone()),
            );
        }
        let waking = events
            .iter()
            .filter(|event| wakes(reason, event.kind) && self.is_new(event))
            .collect::<Vec<_>>();
        if waking.is_empty() {
            // A provider outage must also cancel a fallback timer left
            // by an earlier unwatchable result.
            if observation.partial && self.unwatched_detail.is_some() {
                self.apply_watch(&Watch::Watched, now);
            }
            match reason {
                WaitReason::Checks => self.apply_watch(&observation.checks, now),
                WaitReason::Review => self.apply_watch(&observation.reviews, now),
                _ => {}
            }
            return false;
        }
        for event in &waking {
            if event.kind == ExternalEventKind::PullRequestConflicting {
                self.handled_conflicts.insert(event.id.clone());
                if let Some(pending) = &mut self.pending_conflict {
                    pending.push_str(", ");
                    pending.push_str(&event.id);
                } else {
                    self.pending_conflict = Some(event.id.clone());
                }
            }
        }
        self.handled_events.extend(
            events
                .iter()
                .filter(|event| event.kind != ExternalEventKind::PullRequestConflicting)
                .map(|event| event.id.clone()),
        );
        if waking.iter().all(|event| {
            matches!(
                event.kind,
                ExternalEventKind::BotComment | ExternalEventKind::PullRequestConflicting
            )
        }) {
            // Bot replies and conflict notifications do not prove worker progress.
            self.end_wait();
        } else {
            self.release();
        }
        self.admitted = true;
        true
    }

    /// Recheck a wait on a timer while nothing would report its end.
    fn apply_watch(&mut self, watch: &Watch, now: TimestampMs) {
        let doublings = self
            .unproductive_runs
            .saturating_add(self.unverified_runs)
            .min(MAX_UNWATCHED_RECHECK_DOUBLINGS);
        let Some(wait) = self.wait.as_mut() else {
            return;
        };
        match watch {
            Watch::Unwatchable(why) if wait.wake_at.is_none() => {
                let reported = std::mem::take(&mut wait.detail);
                wait.detail = if reported.is_empty() {
                    format!("rechecking on a timer because {why}")
                } else {
                    format!("{reported} (rechecking on a timer because {why})")
                };
                wait.wake_at =
                    Some(now.saturating_add(DurationMs::new(UNWATCHED_RECHECK_MS << doublings)));
                self.unwatched_detail = Some(reported);
            }
            Watch::Watched => {
                if let Some(reported) = self.unwatched_detail.take() {
                    wait.detail = reported;
                    wait.wake_at = None;
                }
            }
            Watch::Unwatchable(_) | Watch::Unknown => {}
        }
    }

    fn is_new(&self, event: &ExternalEvent) -> bool {
        if event.kind == ExternalEventKind::PullRequestConflicting {
            return !self.handled_conflicts.contains(&event.id);
        }
        if self.handled_events.contains(&event.id) {
            return false;
        }
        let Some(at) = event.at else {
            return true;
        };
        if at <= self.baseline_at {
            return false;
        }
        let written_by_worker = event.worker_identity
            && self.last_run_finished_at.is_some_and(|finished_at| {
                at.as_u64()
                    <= finished_at
                        .as_u64()
                        .saturating_add(WORKER_AUTHORSHIP_GRACE_MS)
            });
        !written_by_worker
    }

    /// Called at launch with the conversation's counters. Usage from before
    /// this ledger existed is not charged to the issue.
    pub fn conversation_attached(
        &mut self,
        conversation: &ConversationId,
        fresh: bool,
        input: u64,
        cache_read: u64,
        output: u64,
        total: u64,
    ) {
        let baseline = if fresh {
            TokenCounters::default()
        } else if total > 0 {
            TokenCounters {
                input,
                cache_read,
                output,
                total,
            }
        } else {
            // A resumed conversation without counters: its first report
            // becomes the starting point.
            return;
        };
        self.conversation_counters
            .entry(conversation.clone())
            .or_insert(baseline);
    }

    /// Add the usage of a helper thread the harness started itself. A forked
    /// thread starts with its parent's total, so a thread not seen before is
    /// charged from its latest request on.
    pub fn record_helper_usage(
        &mut self,
        thread: &ConversationId,
        total: TokenCounters,
        last: Option<TokenCounters>,
    ) {
        self.conversation_counters
            .entry(thread.clone())
            .or_insert_with(|| {
                last.map_or_else(TokenCounters::default, |last| TokenCounters {
                    input: total.input.saturating_sub(last.input),
                    cache_read: total.cache_read.saturating_sub(last.cache_read),
                    output: total.output.saturating_sub(last.output),
                    total: total.total.saturating_sub(last.total),
                })
            });
        self.record_usage(
            thread,
            total.input,
            total.cache_read,
            total.output,
            total.total,
        );
    }

    /// Fold a cumulative per-conversation counter into the issue totals.
    pub fn record_usage(
        &mut self,
        conversation: &ConversationId,
        input: u64,
        cache_read: u64,
        output: u64,
        total: u64,
    ) {
        let current = TokenCounters {
            input,
            cache_read,
            output,
            total,
        };
        let Some(previous) = self
            .conversation_counters
            .insert(conversation.clone(), current)
        else {
            return;
        };
        // A lower total means the provider restarted its counter.
        let previous = if previous.total <= total {
            previous
        } else {
            TokenCounters::default()
        };
        let add = |sum: &mut u64, now: u64, before: u64| {
            *sum = sum.saturating_add(now.saturating_sub(before));
        };
        add(&mut self.usage.input_tokens, input, previous.input);
        add(
            &mut self.usage.cache_read_tokens,
            cache_read,
            previous.cache_read,
        );
        add(&mut self.usage.output_tokens, output, previous.output);
        add(&mut self.usage.total_tokens, total, previous.total);
    }

    fn budget_detail(&self, policy: &DispatchPolicy) -> Option<String> {
        if let Some(limit) = policy.max_runs_per_issue
            && self.usage.model_runs >= limit
        {
            return Some(format!("{} of {limit} runs used", self.usage.model_runs));
        }
        policy
            .max_tokens_per_issue
            .filter(|limit| self.usage.total_tokens >= *limit)
            .map(|limit| format!("{} of {limit} tokens used", self.usage.total_tokens))
    }

    fn end_wait(&mut self) {
        self.wait = None;
        self.wait_state_unconfirmed = false;
        self.unwatched_detail = None;
    }

    /// End the wait after a real change, which also clears the counters.
    fn release(&mut self) {
        self.end_wait();
        self.unproductive_runs = 0;
        self.unverified_runs = 0;
        self.failed_runs = 0;
    }

    fn park(
        &mut self,
        reason: WaitReason,
        detail: String,
        state: &str,
        since: TimestampMs,
        wake_at: Option<TimestampMs>,
    ) {
        self.unwatched_detail = None;
        self.wait = Some(IssueWait {
            reason,
            detail,
            since,
            tracker_state: state.to_owned(),
            wake_at,
        });
    }
}

fn wakes(reason: WaitReason, kind: ExternalEventKind) -> bool {
    use ExternalEventKind as Kind;
    if kind == Kind::PullRequestConflicting {
        return matches!(
            reason,
            WaitReason::Checks | WaitReason::Review | WaitReason::Merge
        );
    }
    match reason {
        WaitReason::Merge => !matches!(kind, Kind::ChecksPassed | Kind::BotComment),
        // Only a larger budget resumes these; feedback must not bypass it.
        WaitReason::BudgetExhausted => false,
        WaitReason::RepeatedFailures | WaitReason::ScheduledTime => {
            matches!(kind, Kind::HumanFeedback | Kind::IssueContent)
        }
        WaitReason::Human => !matches!(kind, Kind::BotComment | Kind::ChecksPassed),
        WaitReason::ExternalDependency => kind != Kind::BotComment,
        WaitReason::Checks | WaitReason::NoProgress => kind != Kind::BotComment,
        WaitReason::Review => true,
    }
}
