// A run owns one slot per configured repository. Gateway, MCP and observer
// clones share the slot. A fresh run must verify its own remote observations.
#[derive(Debug, Default)]
pub(crate) struct TargetObservation {
    pub status: CodeRevisionStatus,
    pub verified: bool,
    pub manual: bool,
    pub queued: bool,
    pub automatic: bool,
    pub stopped: bool,
    merges: std::collections::VecDeque<u64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CodeRefresh {
    pub(crate) mirror_source: Option<MemoryRepositorySource>,
    state: Arc<Mutex<TargetObservation>>,
    wake: Arc<tokio::sync::Notify>,
}

impl PartialEq for CodeRefresh {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }
}
impl Eq for CodeRefresh {}

impl CodeRefresh {
    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, TargetObservation> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn merged(&self, branch: &str, number: u64) {
        let mut state = self.state();
        if !state.automatic
            || state.status.target_branch.as_deref() != Some(branch)
            || state.merges.contains(&number)
        {
            return;
        }
        if state.merges.len() == 256 {
            state.merges.pop_front();
        }
        state.merges.push_back(number);
        drop(state);
        self.request(false);
    }

    pub(crate) fn request(&self, manual: bool) {
        let mut state = self.state();
        if !manual && !state.automatic {
            return;
        }
        if manual && matches!(state.status.index_status, Some(CodeRefreshStatus::Indexing)) {
            return;
        }
        state.manual |= manual;
        state.queued = true;
        state.verified = false;
        state.status.index_status = Some(CodeRefreshStatus::Queued);
        self.wake.notify_one();
    }

    pub(crate) async fn notified(&self) {
        self.wake.notified().await;
    }

    pub(crate) fn superseded(&self) -> bool {
        let state = self.state();
        state.queued || state.stopped
    }
}

fn describe_code_revision(config: &MemoryConfig, repo: &mut CodeRepoSummary) {
    use CodeRefreshStatus as Status;
    let baseline = &mut repo.revision;
    let mut verified = false;
    if let Some(refresh) = config.code_refresh.get(&repo.repo_id) {
        let state = refresh.state();
        verified = state.verified
            && !state.stopped
            && state
                .status
                .target_checked_at
                .is_some_and(|at| Utc::now() - at < chrono::Duration::minutes(10));
        *baseline = CodeRevisionStatus {
            indexed_branch: baseline.indexed_branch.clone(),
            coverage_limited: baseline.coverage_limited,
            skipped_files: baseline.skipped_files,
            ..state.status.clone()
        };
    } else if !config.enabled || !config.code_intel.enabled || !config.code_intel.ast.enabled {
        baseline.index_status = Some(Status::Disabled);
    }
    if baseline.index_status.is_none() {
        baseline.index_status = Some(if repo.indexed {
            Status::Idle
        } else {
            Status::Unindexed
        });
    }
    repo.freshness = if !verified || !repo.indexed {
        CodeGraphFreshness::Unknown
    } else if !repo.worktree_dirty
        && baseline.indexed_branch == baseline.target_branch
        && repo.head_revision.is_some()
        && repo.head_revision == baseline.observed_target_revision
    {
        CodeGraphFreshness::Current
    } else {
        CodeGraphFreshness::Stale
    };
}

/// Cheap no-op check. A partial ingestion without target-tree membership
/// cannot satisfy this query, even if it happens to have the same SHA.
pub(crate) fn code_target_indexed(
    config: &MemoryConfig,
    repo: &str,
    branch: &str,
    sha: &str,
    prefix: &Path,
) -> Result<bool, MemoryError> {
    let Some(db) = open_existing_index_read_only(config)? else {
        return Ok(false);
    };
    Ok(!db.read(
        "MATCH (r:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot)-[:HAS_SUMMARY]->(m:SnapshotSummary)
         WHERE r.head=s.id AND s.dirty=false AND s.branch=$branch AND s.revision=$sha AND s.fingerprint=$fp RETURN m.id LIMIT 1",
        vec![("repo",param(repo)),("branch",param(branch)),("sha",param(sha)),("fp",param(code_index_config_fingerprint(config, prefix)))],
    )?.is_empty())
}

// A checkout-free project-set route is visible only to graph queries. It
// must never be registered as a local source of capsules or trusted policy.
impl MemoryConfig {
    pub(crate) fn graph_read_config(&self) -> Self {
        let mut resolved = self.clone();
        for (id, refresh) in &self.code_refresh {
            if let Some(source) = &refresh.mirror_source {
                resolved
                    .repository_sources
                    .insert(id.clone(), source.clone());
            }
        }
        resolved
    }
}
