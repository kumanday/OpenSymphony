//! Read-only GitHub access for parked issues. Never derive a host from a PR link.
use super::*;
use crate::opensymphony_domain::{IssueSnapshot, ProviderObservation};

#[derive(Default)]
pub(super) struct GitHubQuota {
    pub(super) authenticated: bool,
    limit: Option<u64>,
    remaining: Option<u64>,
    reset: Option<TimestampMs>,
}

impl GitHubQuota {
    pub(super) fn record(&mut self, headers: &reqwest::header::HeaderMap) {
        let number = |key: &str| headers.get(key)?.to_str().ok()?.parse::<u64>().ok();
        self.limit = number("x-ratelimit-limit").or(self.limit);
        let reset = number("x-ratelimit-reset").map(|s| TimestampMs::new(s.saturating_mul(1000)));
        if let Some(remaining) = number("x-ratelimit-remaining") {
            // Parallel checks may arrive out of order within a window.
            self.remaining = Some(if reset.is_some() && reset == self.reset {
                self.remaining.unwrap_or(remaining).min(remaining)
            } else {
                remaining
            });
        }
        self.reset = reset.or(self.reset);
    }
}

pub(super) struct GitHubObserver {
    reads: GitHubReads,
    report: ProviderObservation,
    // Only linked issue waits count toward stale provider health.
    issues: HashMap<IssueId, IssueRead>,
}

#[derive(Default)]
struct IssueRead {
    attempted: Option<TimestampMs>,
    success: Option<TimestampMs>,
    error: Option<&'static str>,
}

fn configured_source(
    repository: &CheckoutRepository,
    default: Option<&str>,
    env: &impl Environment,
) -> Option<String> {
    if let Some(name) = &repository.review_credential_env {
        return Some(name.clone());
    }
    if github_remote_authority(&repository.remote_locator).as_deref() != Some("github.com") {
        return None;
    }
    default.map(str::to_owned).or_else(|| {
        ["GITHUB_TOKEN", "GH_TOKEN"]
            .into_iter()
            .find(|name| env.get(name).is_some_and(|v| !v.trim().is_empty()))
            .map(str::to_owned)
    })
}

#[derive(serde::Deserialize)]
struct Accounts {
    hosts: HashMap<String, Vec<Account>>,
}

#[derive(serde::Deserialize)]
struct Account {
    login: String,
    active: bool,
    state: String,
}

fn sole_account(json: &[u8], host: &str) -> Result<String, &'static str> {
    let accounts: Accounts = serde_json::from_slice(json).map_err(|_| "missing_authentication")?;
    match accounts.hosts.get(host).map(Vec::as_slice) {
        Some([account])
            if account.active && account.state == "success" && !account.login.is_empty() =>
        {
            Ok(account.login.clone())
        }
        Some([_, _, ..]) => Err("ambiguous_account"),
        Some([_]) => Err("invalid_authentication"),
        _ => Err("missing_authentication"),
    }
}

async fn cli_token(host: &str) -> Result<String, &'static str> {
    async fn gh(args: &[&str]) -> Result<Vec<u8>, &'static str> {
        let output = Command::new("gh")
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .env_remove("GH_ENTERPRISE_TOKEN")
            .env_remove("GITHUB_ENTERPRISE_TOKEN")
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|_| "missing_authentication")?;
        output
            .status
            .success()
            .then_some(output.stdout)
            .ok_or("missing_authentication")
    }
    let json = gh(&["auth", "status", "--hostname", host, "--json", "hosts"]).await?;
    let login = sole_account(&json, host)?;
    let token = gh(&["auth", "token", "--hostname", host, "--user", &login]).await?;
    String::from_utf8(token)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or("missing_authentication")
}

pub(super) fn failure_status(error: &LinearError) -> &'static str {
    match error.category() {
        TrackerErrorCategory::Auth => "invalid_authentication",
        TrackerErrorCategory::PermissionDenied | TrackerErrorCategory::NotFound => {
            "permission_denied"
        }
        TrackerErrorCategory::RateLimited => "rate_limited",
        _ => "unavailable",
    }
}

fn after(now: TimestampMs, delay: Duration) -> TimestampMs {
    now.saturating_add(DurationMs::new(
        delay.as_millis().try_into().unwrap_or(u64::MAX),
    ))
}

impl GitHubObserver {
    fn new(
        http: reqwest::Client,
        repository: &CheckoutRepository,
        default: Option<&str>,
    ) -> Option<Self> {
        let (_, owner, name) = github_repository_api(repository).ok()?;
        let host = github_remote_authority(&repository.remote_locator)?;
        let source = configured_source(repository, default, &ProcessEnvironment);
        Some(Self {
            reads: GitHubReads::new(http, None),
            report: ProviderObservation {
                provider: "github".into(),
                repository: format!("{host}/{owner}/{name}"),
                credential_source: source.unwrap_or_else(|| "gh".into()),
                status: "unverified".into(),
                ..Default::default()
            },
            issues: HashMap::new(),
        })
    }

    async fn authenticate(&mut self, host: &str) -> Result<(), &'static str> {
        if self.reads.github_token.is_some() {
            return Ok(());
        }
        let source = &self.report.credential_source;
        let token = if source == "gh" {
            timeout(Duration::from_secs(3), cli_token(host))
                .await
                .map_err(|_| "unavailable")??
        } else {
            env::var(source)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .ok_or("missing_authentication")?
        };
        self.reads = GitHubReads::new(self.reads.github_http.clone(), Some(token));
        Ok(())
    }

    fn finish(
        &mut self,
        failure: Option<&'static str>,
        retry: Option<Duration>,
        now: TimestampMs,
    ) -> Option<TimestampMs> {
        let report = &mut self.report;
        if let Ok(quota) = self.reads.quota.lock() {
            if quota.authenticated {
                report.authenticated = Some(true);
            }
            report.limit = quota.limit;
            report.remaining = quota.remaining;
            report.reset_at = quota.reset;
        }
        let failure = failure.or_else(|| {
            (report.remaining == Some(0) && report.reset_at.is_some_and(|t| t > now))
                .then_some("rate_limited")
        });
        report.next_attempt_at = None;
        report.status = failure.unwrap_or("healthy").into();
        if let Some(status) = failure {
            report.last_error = Some(status.into());
            if matches!(
                status,
                "missing_authentication" | "ambiguous_account" | "invalid_authentication"
            ) {
                report.authenticated = Some(false);
                self.reads.github_token = None;
            }
            let reset = report
                .reset_at
                .filter(|_| report.remaining == Some(0))
                .map(|at| Duration::from_millis(at.as_u64().saturating_sub(now.as_u64())));
            report.next_attempt_at = Some(after(now, github_observation_backoff(retry.max(reset))));
            if status == "rate_limited" {
                return report.next_attempt_at;
            }
        } else {
            report.authenticated = Some(true);
            report.last_success_at = Some(now);
        }
        None
    }
    async fn probe(
        &self,
        repo: &CheckoutRepository,
        api: &(String, String, String),
    ) -> Result<(), LinearError> {
        #[derive(serde::Deserialize)]
        struct Metadata {
            default_branch: String,
        }
        #[derive(serde::Deserialize)]
        struct Pull {
            number: u64,
            head: GitHubPullRequestHead,
        }
        let (root, owner, name) = api;
        let url = format!("{root}/repos/{owner}/{name}");
        let metadata = self.reads.github_get_json::<Metadata>(&url, repo).await?;
        let pulls = self
            .reads
            .github_get_json::<Vec<Pull>>(&format!("{url}/pulls?state=all&per_page=1"), repo)
            .await?;
        let mut head = metadata.default_branch;
        if let Some(pr) = pulls.first() {
            self.reads
                .github_get_json::<Vec<serde_json::Value>>(
                    &format!("{url}/pulls/{}/reviews?per_page=1", pr.number),
                    repo,
                )
                .await?;
            head = pr.head.sha.clone().unwrap_or(head);
        }
        let head = url::form_urlencoded::byte_serialize(head.as_bytes()).collect::<String>();
        for path in [
            "issues/comments".into(),
            "pulls/comments".into(),
            format!("commits/{head}/check-runs"),
            format!("commits/{head}/status"),
        ] {
            self.reads
                .github_get_json::<serde_json::Value>(&format!("{url}/{path}?per_page=1"), repo)
                .await?;
        }
        Ok(())
    }
}

impl RuntimeTrackerBackend {
    pub(in crate::opensymphony_cli::orchestrator_run) async fn preflight_github(&mut self) {
        for repository in self.repository_checkouts.values().chain(&self.legacy_watch) {
            if !repository.provider.eq_ignore_ascii_case("github") {
                continue;
            }
            let Some(mut observer) = GitHubObserver::new(
                self.github.github_http.clone(),
                repository,
                self.github_credential_env.as_deref(),
            ) else {
                tracing::warn!("cannot determine GitHub observation host or repository");
                continue;
            };
            let Ok(api) = github_repository_api(repository) else {
                continue;
            };
            let host = github_remote_authority(&repository.remote_locator).unwrap_or_default();
            let key = (host.clone(), observer.report.credential_source.clone());
            let now = now_timestamp();
            if let Some(until) = self.github_blocked_until.get(&key).filter(|t| **t > now) {
                observer.report.status = "rate_limited".into();
                observer.report.next_attempt_at = Some(*until);
            } else {
                let (failure, retry) = match observer.authenticate(&host).await {
                    Err(status) => (Some(status), None),
                    Ok(()) => {
                        match timeout(GITHUB_OBSERVATION_TIMEOUT, observer.probe(repository, &api))
                            .await
                        {
                            Ok(Ok(())) => (None, None),
                            Ok(Err(error)) => (Some(failure_status(&error)), error.retry_after()),
                            Err(_) => (Some("unavailable"), None),
                        }
                    }
                };
                if let Some(until) = observer.finish(failure, retry, now_timestamp()) {
                    self.github_blocked_until.insert(key, until);
                }
            }
            let report = &observer.report;
            if report.status == "healthy" {
                tracing::info!(?report, "GitHub observation ready");
            } else {
                tracing::warn!(
                    ?report,
                    "GitHub observation degraded. Check tracker.github_credential_env and repository read access"
                );
            }
            self.observers
                .insert(repository.remote_locator.clone(), observer);
        }
    }

    pub(super) fn github_status(
        &self,
        issues: &[IssueSnapshot],
        now: TimestampMs,
    ) -> Vec<ProviderObservation> {
        let mut reports = Vec::new();
        for (locator, observer) in &self.observers {
            let mut report = observer.report.clone();
            let mut oldest = now;
            let mut affected = None;
            let mut earliest = None;
            for item in issues {
                let Some(wait) = item.wait.as_ref() else {
                    continue;
                };
                let issue = &item.issue;
                let Some(repo) = self
                    .checkout_policy(
                        &issue.labels,
                        issue.project_id.as_deref(),
                        issue.project_slug.as_deref(),
                        false,
                    )
                    .or(self.legacy_watch.as_ref())
                else {
                    continue;
                };
                let read = observer.issues.get(&issue.id);
                if wait.reason == crate::opensymphony_domain::WaitReason::BudgetExhausted
                    || !issue.sub_issues.is_empty()
                    || &repo.remote_locator != locator
                    || (read.is_none()
                        && !issue
                            .pr_urls
                            .iter()
                            .chain(&issue.pr_url)
                            .any(|url| github_pull_number(url, repo).is_some()))
                {
                    continue;
                }
                report.parked_tasks += 1;
                affected = affected.or_else(|| read.and_then(|r| r.error));
                oldest = oldest.min(
                    read.and_then(|r| r.success)
                        .unwrap_or(wait.since)
                        .max(wait.since),
                );
                let due = read
                    .and_then(|r| r.attempted)
                    .map(|last| after(last, Duration::from_secs(60)))
                    .unwrap_or(now);
                earliest = Some(earliest.map_or(due, |t: TimestampMs| t.min(due)));
            }
            if let Some(due) = earliest {
                let next = now.max(due);
                report.next_attempt_at = Some(if report.authenticated == Some(false) {
                    report.next_attempt_at.unwrap_or(next).max(next)
                } else {
                    next
                });
            }
            let host = github_remote_authority(locator).unwrap_or_default();
            if let Some(until) = self
                .github_blocked_until
                .get(&(host, report.credential_source.clone()))
                .filter(|t| **t > now)
            {
                report.status = "rate_limited".into();
                report.next_attempt_at = Some(*until);
            } else if report.status == "healthy" {
                let stale = after(
                    oldest,
                    Duration::from_secs(180 + 15 * report.parked_tasks as u64),
                ) < now;
                if let Some(error) = affected {
                    report.status = error.into();
                    report.last_error = Some(error.into());
                } else if stale {
                    report.status = "stale".into();
                }
            }
            reports.push(report);
        }
        reports
    }

    pub(super) fn forget_github_issue(&mut self, issue: &IssueId) {
        for observer in self.observers.values_mut() {
            observer.issues.remove(issue);
        }
    }

    pub(super) async fn observe_github(
        &mut self,
        repository: &CheckoutRepository,
        api: &(String, String, String),
        pulls: BTreeSet<u64>,
        issue: &NormalizedIssue,
        observation: &mut IssueObservation,
    ) {
        let Some(observer) = self.observers.get_mut(&repository.remote_locator) else {
            return;
        };
        let host = github_remote_authority(&repository.remote_locator).unwrap_or_default();
        let key = (host.clone(), observer.report.credential_source.clone());
        let now = now_timestamp();
        observer
            .issues
            .entry(issue.id.clone())
            .or_default()
            .attempted = Some(now);
        if self
            .github_blocked_until
            .get(&key)
            .is_some_and(|t| *t > now)
        {
            observation.pull_status = Some("GitHub API rate limited".into());
            return;
        }
        if observer.report.next_attempt_at.is_some_and(|t| t > now)
            && matches!(
                observer.report.status.as_str(),
                "missing_authentication" | "invalid_authentication" | "ambiguous_account"
            )
        {
            observation.pull_status = Some(format!(
                "GitHub {}",
                observer.report.status.replace('_', " ")
            ));
            return;
        }
        let mut failure = None;
        let mut backoff = None;
        let mut watches = Vec::new();
        let finished = timeout(GITHUB_OBSERVATION_TIMEOUT, async {
            if let Err(status) = observer.authenticate(&host).await {
                failure = Some(status);
                return;
            }
            for number in pulls.into_iter().rev().take(MAX_OBSERVED_PULL_REQUESTS) {
                let observed = observer
                    .reads
                    .github_pull_request_events(api, number, repository, issue)
                    .await;
                if let Some(branch) = &observed.merged_into {
                    super::super::code_refresh::merged(
                        &self.code_refresh,
                        repository,
                        branch,
                        number,
                    );
                }
                observation.events.extend(observed.events);
                observation.held |= observed.held;
                if observation.pull_status.is_none() || observed.held {
                    observation.pull_status = observed.status;
                }
                watches.push((observed.checks, observed.reviews));
                if observed.failure.is_some() {
                    failure = observed.failure;
                    backoff = observed.backoff;
                    if backoff.is_some() {
                        break;
                    }
                }
            }
        })
        .await;
        if finished.is_err() {
            failure = Some("unavailable");
        }
        if let Some(until) = observer.finish(failure, backoff, now_timestamp()) {
            self.github_blocked_until.insert(key, until);
        }
        let read = observer.issues.entry(issue.id.clone()).or_default();
        read.error = failure;
        if let Some(status) = failure {
            observation.pull_status = Some(format!("GitHub {}", status.replace('_', " ")));
        } else {
            read.success = Some(now);
            observation.partial = false;
            if let Some((checks, reviews)) = watches
                .into_iter()
                .reduce(|a, b| (a.0.or(b.0), a.1.or(b.1)))
            {
                observation.checks = checks;
                observation.reviews = reviews;
            }
        }
    }
}

impl PullRequestObservation {
    pub(super) fn record_mergeability(
        &mut self,
        pull: &GitHubPullRequest,
        repo: &CheckoutRepository,
        number: u64,
        issue: &NormalizedIssue,
    ) {
        let Some((owner, name)) = github_remote_repository(&repo.remote_locator) else {
            return;
        };
        let Some(host) = github_remote_authority(&repo.remote_locator) else {
            return;
        };
        let target = &pull.base.ref_name;
        let slug = format!("{owner}/{name}");
        if !pull.state.eq_ignore_ascii_case("open")
            || pull.number != number
            || !pull.base.repo.full_name.eq_ignore_ascii_case(&slug)
            || (!repo.target_branch.is_empty() && target != &repo.target_branch)
            || pull.merged_at.is_some()
            || pull.closed_at.is_some()
        {
            return;
        }
        let label = |name: &str| {
            pull.labels
                .iter()
                .flatten()
                .any(|l| l.name.eq_ignore_ascii_case(name))
        };
        let head = pull.head.sha.as_deref().unwrap_or_default();
        let managed = label("symphony")
            || label("symphony-ready")
            || github_head_branch_matches_issue(
                &pull.head.ref_name,
                Some(issue.branch_name.as_deref().unwrap_or_default()),
                issue.identifier.as_str(),
            );
        let state = pull
            .mergeable_state
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let conflict = matches!(&pull.mergeable, Some(Mergeability::Graphql(value)) if value.eq_ignore_ascii_case("conflicting"))
            || (state == "dirty"
                && matches!(pull.mergeable, None | Some(Mergeability::Rest(false))));
        let status = if label("human-review") || label("do-not-merge") {
            self.held = true;
            "Explicit human hold"
        } else if pull.draft == Some(true) {
            "Draft"
        } else if pull.draft.is_none()
            || pull.labels.is_none()
            || head.is_empty()
            || !head.bytes().all(|b| b.is_ascii_hexdigit())
            || target.is_empty()
            || target.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            "Mergeability unknown"
        } else if conflict && managed {
            self.events.push(ExternalEvent {
                id: format!(
                    "{host}/{}#{number} at head {head} targeting {target}",
                    slug.to_ascii_lowercase()
                ),
                kind: ExternalEventKind::PullRequestConflicting,
                at: None,
                worker_identity: false,
            });
            "Merge conflict requiring rework"
        } else if state == "blocked" {
            "Branch protection or required approvals pending"
        } else if state == "behind" {
            "Behind target branch"
        } else if state == "clean" && label("symphony-ready") {
            "Ready and awaiting merge"
        } else if state == "unknown" || pull.mergeable.is_none() {
            "Mergeability unknown"
        } else {
            return;
        };
        self.status = Some(format!("PR #{number} · {status}"));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{github_test_repository, sample_issue, sample_workflow};
    use super::*;
    use crate::opensymphony_domain::{IssueExecution, IssueWait, WaitReason};

    #[test]
    fn scoped_source_precedence_and_cli_ambiguity() {
        let mut repo = github_test_repository();
        let mut env = BTreeMap::<String, String>::new();
        assert_eq!(configured_source(&repo, None, &env), None);
        let one =
            br#"{"hosts":{"github.com":[{"login":"worker","active":true,"state":"success"}]}}"#;
        assert_eq!(sole_account(one, "github.com").as_deref(), Ok("worker"));
        assert!(sole_account(one, "other.example").is_err());
        let two = br#"{"hosts":{"github.com":[{"login":"worker","active":true,"state":"success"},{"login":"other","active":false,"state":"success"}]}}"#;
        assert_eq!(sole_account(two, "github.com"), Err("ambiguous_account"));
        env.insert("GH_TOKEN".into(), "a".into());
        assert_eq!(
            configured_source(&repo, None, &env).as_deref(),
            Some("GH_TOKEN")
        );
        env.insert("GITHUB_TOKEN".into(), "b".into());
        assert_eq!(
            configured_source(&repo, None, &env).as_deref(),
            Some("GITHUB_TOKEN")
        );
        assert_eq!(
            configured_source(&repo, Some("GH_DEFAULT"), &env).as_deref(),
            Some("GH_DEFAULT")
        );
        repo.review_credential_env = Some("GH_TEAM".into());
        assert_eq!(
            configured_source(&repo, Some("GH_DEFAULT"), &env).as_deref(),
            Some("GH_TEAM")
        );
        repo.remote_locator = "https://enterprise.example/acme/repo".into();
        repo.review_credential_env = None;
        assert!(configured_source(&repo, None, &env).is_none());
    }

    fn pull() -> serde_json::Value {
        serde_json::json!({
            "number":7,"state":"open","created_at":"2026-01-01T00:00:00Z",
            "head":{"sha":"abcdef","ref":"feature"},
            "base":{"ref":"main","repo":{"full_name":"acme/repo"}},
            "mergeable_state":"dirty","mergeable":false,"draft":false,
            "labels":[{"name":"symphony"}]
        })
    }

    #[test]
    fn only_confirmed_managed_open_conflicts_have_a_stable_identity() {
        let observe = |value| {
            let mut observation = PullRequestObservation::default();
            observation.record_mergeability(
                &serde_json::from_value(value).expect("pull"),
                &github_test_repository(),
                7,
                &sample_issue(),
            );
            observation
        };
        let rest = observe(pull());
        let event = &rest.events[0];
        assert_eq!(event.kind, ExternalEventKind::PullRequestConflicting);
        assert_eq!(event.at, None);
        assert!(
            conflict_guidance(&event.id)
                .contains("github.com/acme/repo#7 at head abcdef targeting main")
        );
        let mut value = pull();
        value["base"]["sha"] = "later".into();
        value["mergeable_state"] = "UNKNOWN".into();
        value["mergeable"] = "CONFLICTING".into();
        assert_eq!(observe(value.clone()).events, rest.events);
        value["head"]["sha"] = "fedcba".into();
        assert_ne!(observe(value).events, rest.events);
        for state in ["behind", "blocked", "unknown", "clean", "unstable"] {
            let mut value = pull();
            value["mergeable_state"] = state.into();
            value["mergeable"] = serde_json::Value::Null;
            assert!(observe(value).events.is_empty());
        }
        for (field, value) in [
            ("draft", true.into()),
            ("state", "closed".into()),
            ("labels", serde_json::json!([])),
            ("labels", serde_json::Value::Null),
            ("mergeable", true.into()),
            (
                "base",
                serde_json::json!({"ref":"other","repo":{"full_name":"acme/repo"}}),
            ),
        ] {
            let mut pr = pull();
            pr[field] = value;
            assert!(observe(pr).events.is_empty());
        }
        for label in ["do-not-merge", "Human-Review"] {
            let mut pr = pull();
            pr["labels"] = serde_json::json!([{"name":"symphony"},{"name":label}]);
            let obs = observe(pr);
            assert!(obs.held && obs.events.is_empty());
        }
    }

    #[tokio::test]
    async fn missing_explicit_credential_is_degraded_without_anonymous_fallback() {
        let dir = tempfile::tempdir().expect("dir");
        let workflow = sample_workflow(dir.path(), dir.path());
        let mut repo = github_test_repository();
        repo.review_credential_env = Some("OPENSYMPHONY_UNSET_OBSERVATION_TEST".into());
        let mut tracker = build_tracker_backend(
            &workflow,
            BTreeMap::from([("repo".into(), repo)]),
            None,
            None,
        )
        .expect("tracker");
        tracker.preflight_github().await;
        let mut issue = sample_issue();
        issue.pr_url = Some("https://github.com/acme/repo/pull/7".into());
        let mut item = IssueSnapshot::from(&IssueExecution::new(issue, now_timestamp()));
        item.wait = Some(IssueWait {
            reason: WaitReason::Checks,
            detail: String::new(),
            tracker_state: "in progress".into(),
            since: now_timestamp(),
            wake_at: None,
        });
        let reports = tracker.github_status(std::slice::from_ref(&item), now_timestamp());
        let report = &reports[0];
        assert_eq!(report.status, "missing_authentication");
        assert_eq!(report.authenticated, Some(false));
        assert_eq!(report.parked_tasks, 1);
        assert!(report.next_attempt_at.is_some());
        let observer = tracker.observers.values_mut().next().expect("observer");
        observer.report.status = "healthy".into();
        let later = after(now_timestamp(), Duration::from_secs(300));
        assert_eq!(
            tracker.github_status(std::slice::from_ref(&item), later)[0].status,
            "stale"
        );
        item.issue.pr_url = None;
        assert_eq!(tracker.github_status(&[item], later)[0].parked_tasks, 0);
    }

    #[tokio::test]
    async fn rate_limits_permissions_and_recovery_are_visible_without_secrets() {
        use axum::{
            Router,
            http::{HeaderMap, StatusCode, header},
            response::IntoResponse,
            routing::get,
        };
        let app = Router::new()
            .route(
                "/limited",
                get(|| async {
                    (
                        StatusCode::FORBIDDEN,
                        [
                            ("x-ratelimit-limit", "5000"),
                            ("x-ratelimit-remaining", "0"),
                            ("retry-after", "120"),
                        ],
                        "private",
                    )
                }),
            )
            .route(
                "/anonymous",
                get(|| async {
                    (
                        StatusCode::FORBIDDEN,
                        [("x-ratelimit-limit", "60"), ("x-ratelimit-remaining", "0")],
                        "private",
                    )
                }),
            )
            .route(
                "/secondary",
                get(|| async { (StatusCode::FORBIDDEN, [("retry-after", "90")], "private") }),
            )
            .route("/unauthorized", get(|| async { StatusCode::UNAUTHORIZED }))
            .route("/denied", get(|| async { StatusCode::FORBIDDEN }))
            .route("/down", get(|| async { StatusCode::BAD_GATEWAY }))
            .route(
                "/checks",
                get(|headers: HeaderMap| async move {
                    assert_eq!(headers[header::AUTHORIZATION], "Bearer synthetic");
                    if headers.contains_key(header::IF_NONE_MATCH) {
                        StatusCode::NOT_MODIFIED.into_response()
                    } else {
                        (
                            [("etag", "\"1\""), ("x-ratelimit-remaining", "4900")],
                            r#"{"total_count":0,"check_runs":[]}"#,
                        )
                            .into_response()
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let root = format!("http://{}", listener.local_addr().expect("addr"));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let repo = github_test_repository();
        let mut observer =
            GitHubObserver::new(reqwest::Client::new(), &repo, Some("GH_TEST")).expect("observer");
        for (path, status) in [
            ("anonymous", "rate_limited"),
            ("limited", "rate_limited"),
            ("secondary", "rate_limited"),
            ("denied", "permission_denied"),
            ("unauthorized", "invalid_authentication"),
            ("down", "unavailable"),
        ] {
            if path != "anonymous" {
                observer.reads.github_token = Some("synthetic".into());
            }
            let err = observer
                .reads
                .github_get_json::<serde_json::Value>(&format!("{root}/{path}"), &repo)
                .await
                .expect_err("error");
            assert_eq!(failure_status(&err), status);
            let now = now_timestamp();
            let until = observer.finish(Some(status), err.retry_after(), now);
            if path == "anonymous" {
                assert_eq!(observer.report.limit, Some(60));
            }
            if path == "limited" {
                assert_eq!(observer.report.limit, Some(5000));
                assert_eq!(until, Some(after(now, Duration::from_secs(120))));
            }
            if path == "secondary" {
                assert_eq!(until, Some(after(now, Duration::from_secs(90))));
            }
            assert_eq!(observer.report.status, status);
        }
        for _ in 0..2 {
            observer
                .reads
                .github_get_json::<GitHubCheckRuns>(&format!("{root}/checks"), &repo)
                .await
                .expect("conditional checks");
            observer.finish(None, None, now_timestamp());
        }
        assert_eq!(observer.report.remaining, Some(4900));
        assert_eq!(observer.report.status, "healthy");
        let rendered = serde_json::to_string(&observer.report).expect("report");
        assert!(!rendered.contains("synthetic") && !rendered.contains("private"));
        server.abort();
    }
    #[tokio::test]
    async fn rate_limited_probe_recovers_a_conflict_without_a_tracker_edit() {
        use axum::{
            Router,
            http::{HeaderMap, StatusCode, header},
            response::IntoResponse,
            routing::get,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        let app = Router::new()
            .route(
                "/repos/acme/repo",
                get(|| async { r#"{"default_branch":"main"}"# }),
            )
            .route(
                "/repos/acme/repo/pulls",
                get(|| async { axum::Json(vec![pull()]) }),
            )
            .route(
                "/repos/acme/repo/pulls/7",
                get(move |headers: HeaderMap| {
                    let index = counter.fetch_add(1, Ordering::SeqCst);
                    async move {
                        assert_eq!(headers[header::AUTHORIZATION], "Bearer synthetic");
                        if index == 0 {
                            return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "80")])
                                .into_response();
                        }
                        axum::Json(pull()).into_response()
                    }
                }),
            )
            .route(
                "/repos/acme/repo/commits/abcdef/check-runs",
                get(|| async { r#"{"total_count":0,"check_runs":[]}"# }),
            )
            .route(
                "/repos/acme/repo/commits/abcdef/status",
                get(|| async { r#"{"total_count":0,"statuses":[]}"# }),
            )
            .route("/user", get(|| async { r#"{"login":"user"}"# }))
            .fallback(|| async { "[]" });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let api = (
            format!("http://{}", listener.local_addr().expect("addr")),
            "acme".to_owned(),
            "repo".to_owned(),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let dir = tempfile::tempdir().expect("dir");
        let workflow = sample_workflow(dir.path(), dir.path());
        let repo = github_test_repository();
        let mut tracker =
            build_tracker_backend(&workflow, BTreeMap::new(), None, None).expect("tracker");
        let mut observer =
            GitHubObserver::new(reqwest::Client::new(), &repo, Some("GH_TEST")).expect("observer");
        observer.reads.github_token = Some("synthetic".into());
        observer.probe(&repo, &api).await.expect("read capability");
        tracker
            .observers
            .insert(repo.remote_locator.clone(), observer);
        for _ in 0..2 {
            let mut obs = IssueObservation {
                partial: true,
                ..Default::default()
            };
            tracker
                .observe_github(&repo, &api, BTreeSet::from([7]), &sample_issue(), &mut obs)
                .await;
            assert!(obs.partial && obs.events.is_empty());
        }
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        assert_eq!(
            tracker.github_status(&[], now_timestamp())[0].status,
            "rate_limited"
        );
        assert!(
            !tracker
                .github_blocked_until
                .contains_key(&("github.com".into(), "GH_OTHER".into()))
        );
        tracker.github_blocked_until.clear();
        let mut obs = IssueObservation {
            partial: true,
            ..Default::default()
        };
        tracker
            .observe_github(&repo, &api, BTreeSet::from([7]), &sample_issue(), &mut obs)
            .await;
        assert!(!obs.partial);
        assert_eq!(
            obs.events[0].kind,
            ExternalEventKind::PullRequestConflicting
        );
        assert_eq!(
            tracker.github_status(&[], now_timestamp())[0].status,
            "healthy"
        );
        server.abort();
    }
}
