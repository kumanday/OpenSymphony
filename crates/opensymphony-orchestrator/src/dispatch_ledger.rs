//! Decides whether an active issue may start another model-backed run.
//!
//! Tracker state says whether an issue is *active*. This ledger separately
//! records whether there is anything for a model to do, so an issue can stay
//! active and visible while it waits without inference.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::opensymphony_domain::{
    ConversationId, ExternalEvent, ExternalEventKind, IssueUsage, IssueWait, TimestampMs,
    WaitReason, WorkerDisposition, WorkerOutcomeKind,
};

/// Allowance for clock differences when attributing a comment to the worker
/// that just finished.
const WORKER_AUTHORSHIP_GRACE_MS: u64 = 5_000;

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
struct TokenCounters {
    input: u64,
    cache_read: u64,
    output: u64,
    total: u64,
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
        if std::mem::take(&mut self.wait_state_unconfirmed)
            && let Some(wait) = self.wait.as_mut()
        {
            wait.tracker_state = state.to_owned();
        }
        if let Some(wait) = self.wait.as_ref() {
            if wait.tracker_state != state {
                // A tracker transition is a decision made outside the worker.
                self.release();
                self.admitted = !waiting_state;
            } else if wait.wake_at.is_some_and(|wake_at| wake_at <= now) {
                self.release();
                self.admitted = true;
            } else if wait.reason == WaitReason::BudgetExhausted
                && self.budget_detail(policy).is_none()
            {
                self.release();
            } else {
                return false;
            }
        }
        if let Some(detail) = self.budget_detail(policy) {
            self.park(WaitReason::BudgetExhausted, detail, state, now, None);
            return false;
        }
        if waiting_state && !self.admitted {
            self.park(WaitReason::Human, String::new(), state, now, None);
            return false;
        }
        true
    }

    /// Called when a run is launched: everything visible now is its input.
    pub fn run_started(&mut self, now: TimestampMs) {
        self.baseline_at = now;
        self.last_run_finished_at = None;
        self.usage.model_runs = self.usage.model_runs.saturating_add(1);
    }

    pub fn needs_progress_baseline(&self) -> bool {
        self.progress_fingerprint.is_none() && self.usage.model_runs == 0
    }

    pub fn set_progress_baseline(&mut self, fingerprint: Option<String>) {
        self.progress_fingerprint = fingerprint;
    }

    /// Repair runs are scheduled by the parent controller, so neither an
    /// earlier wait nor one they report may hold back what it queues next.
    pub fn repair_run_finished(&mut self, now: TimestampMs) {
        self.end_wait_for_repair();
        self.last_run_finished_at = Some(now);
        self.untimed_baseline_pending = true;
    }

    pub fn end_wait_for_repair(&mut self) {
        self.release();
    }

    /// The first state the tracker confirms becomes the state of this wait.
    pub fn mark_wait_state_unconfirmed(&mut self) {
        self.wait_state_unconfirmed = self.wait.is_some();
    }

    pub fn run_finished(
        &mut self,
        outcome: WorkerOutcomeKind,
        disposition: Option<WorkerDisposition>,
        progress_fingerprint: Option<String>,
        state: &str,
        now: TimestampMs,
        policy: &DispatchPolicy,
    ) {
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
            self.failed_runs = self.failed_runs.saturating_add(1);
            if self.failed_runs >= policy.max_consecutive_failures {
                self.admitted = false;
                let detail = format!("{} consecutive failed runs", self.failed_runs);
                self.park(WaitReason::RepeatedFailures, detail, state, now, None);
            }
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
        if let Some(disposition) = disposition {
            self.park(
                disposition.waiting_for,
                disposition.detail,
                state,
                now,
                disposition.wake_at,
            );
        } else if self.unproductive_runs >= policy.max_no_progress_continuations {
            let detail = format!(
                "{} consecutive runs without a changed commit, file or tracker state",
                self.unproductive_runs
            );
            self.admitted = false;
            self.park(WaitReason::NoProgress, detail, state, now, None);
        } else if self.unverified_runs >= policy.max_consecutive_failures {
            // Inconclusive runs get a longer leash, but not an endless one.
            let detail = format!(
                "{} consecutive runs whose changes could not be checked",
                self.unverified_runs
            );
            self.admitted = false;
            self.park(WaitReason::NoProgress, detail, state, now, None);
        }
    }

    /// Apply an observation to a parked issue. Returns true when it wakes.
    pub fn observe(&mut self, events: &[ExternalEvent]) -> bool {
        let Some(reason) = self.wait.as_ref().map(|wait| wait.reason) else {
            return false;
        };
        let present = events
            .iter()
            .map(|event| event.id.as_str())
            .collect::<BTreeSet<_>>();
        self.handled_events
            .retain(|id| present.contains(id.as_str()));
        if std::mem::take(&mut self.untimed_baseline_pending) {
            self.handled_events.extend(
                events
                    .iter()
                    .filter(|event| event.at.is_none())
                    .map(|event| event.id.clone()),
            );
        }
        let wakes = events
            .iter()
            .any(|event| wakes(reason, event.kind) && self.is_new(event));
        if wakes {
            self.handled_events
                .extend(events.iter().map(|event| event.id.clone()));
            self.release();
            self.admitted = true;
        }
        wakes
    }

    fn is_new(&self, event: &ExternalEvent) -> bool {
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

    fn release(&mut self) {
        self.wait = None;
        self.wait_state_unconfirmed = false;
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
    match reason {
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
