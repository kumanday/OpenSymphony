//! Repository maintenance is independent of issue ownership, capture and
//! worker slots. Only the run's configured repositories can enqueue work.
use super::{RunRuntimeConfig, backends::RuntimeTrackerBackend};
use crate::{
    opensymphony_domain::InMemoryEventJournal,
    opensymphony_gateway::{
        append_code_graph_updated_event, append_code_index_status_event, code_index_status,
    },
    opensymphony_gateway_schema::code_graph::{CodeIndexStatus, CodeRefreshStatus as Status},
    opensymphony_memory::{
        CodeRefresh, MemoryConfig, MemoryRepositorySource, code_index_branch_for_config,
        code_target_indexed, configured_code_repo_id, git_repo_prefix,
        index_code_repository_in_batches,
    },
    opensymphony_workspace::{CheckoutRepository, WorkspaceManager},
};
use chrono::Utc;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{
    sync::Semaphore,
    task::JoinSet,
    time::{sleep, timeout},
};

const PERIOD: Duration = Duration::from_secs(300);
const DEBOUNCE: Duration = Duration::from_secs(2);
const LEGACY: &str = "";

pub(super) fn merged(
    routes: &BTreeMap<String, CodeRefresh>,
    repository: &CheckoutRepository,
    branch: &str,
    number: u64,
) {
    if let Some(slot) = routes
        .get(&repository.remote_locator)
        .or_else(|| routes.get(LEGACY))
    {
        slot.merged(branch, number);
    }
}

#[derive(Default)]
pub(super) struct Maintenance {
    tasks: JoinSet<()>,
    workers: Vec<RepositoryRefresh>,
    slots: Vec<CodeRefresh>,
}

impl Drop for Maintenance {
    fn drop(&mut self) {
        for slot in &self.slots {
            slot.state().stopped = true;
        }
    }
}

impl Maintenance {
    pub(super) fn start(&mut self) {
        for worker in self.workers.drain(..) {
            self.tasks.spawn(worker.run(PERIOD, DEBOUNCE));
        }
    }

    pub(super) fn prepare(
        catalog: &mut MemoryConfig,
        runtime: &RunRuntimeConfig,
        tracker: &mut RuntimeTrackerBackend,
        manager: Arc<WorkspaceManager>,
        journal: InMemoryEventJournal,
    ) -> Self {
        let mut maintenance = Self::default();
        let permits = Arc::new(Semaphore::new(2));
        let mut repos = catalog
            .repository_sources
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        if let Some(routing) = &runtime.repository_routing {
            repos.extend(
                routing
                    .project_repositories
                    .values()
                    .flatten()
                    .map(ToString::to_string),
            );
        } else if repos.is_empty() {
            repos.insert(configured_code_repo_id(catalog));
        }
        for id in repos {
            let route = runtime
                .repository_checkouts
                .as_ref()
                .and_then(|routes| routes.get(&id));
            let mirror = tempfile::Builder::new()
                .prefix("opensymphony-code-")
                .tempdir()
                .ok()
                .map(Arc::new);
            let mut slot = CodeRefresh::default();
            // Project-set routing permits repositories without a static
            // checkout. Their empty mirror provides no workspace content.
            if !catalog.repository_sources.contains_key(&id)
                && let Some(route) = route
            {
                let Some(root) = &mirror else {
                    tracing::warn!(repo_id=%id, "Cannot allocate Code Graph mirror");
                    continue;
                };
                let project_scope_ids = runtime
                    .repository_routing
                    .iter()
                    .flat_map(|routing| &routing.project_repositories)
                    .filter(|(_, repos)| repos.iter().any(|repo| repo.as_str() == id))
                    .map(|(project, _)| project.clone())
                    .collect();
                slot.mirror_source = Some(MemoryRepositorySource {
                    repository_id: id.clone(),
                    root: root.path().to_owned(),
                    project_scope_ids,
                    target_branch: Some(route.target_branch.clone()),
                    commit_sha: None,
                });
            }
            tracker.code_refresh.insert(
                route.map_or(LEGACY, |r| &r.remote_locator).to_owned(),
                slot.clone(),
            );
            catalog.code_refresh.insert(id.clone(), slot.clone());
            maintenance.slots.push(slot.clone());
            let mut config = catalog.clone();
            if let Some(source) = config
                .repository_sources
                .get(&id)
                .or(slot.mirror_source.as_ref())
            {
                config.repo_root.clone_from(&source.root);
                config
                    .code_index_target_branch
                    .clone_from(&source.target_branch);
            }
            let worker = RepositoryRefresh {
                id,
                config,
                slot,
                mirror,
                manager: manager.clone(),
                journal: journal.clone(),
                permits: permits.clone(),
                standalone: runtime.memory.server.is_none(),
            };
            maintenance.workers.push(worker);
        }
        maintenance
    }
}

struct RepositoryRefresh {
    id: String,
    config: MemoryConfig,
    slot: CodeRefresh,
    mirror: Option<Arc<tempfile::TempDir>>,
    manager: Arc<WorkspaceManager>,
    journal: InMemoryEventJournal,
    permits: Arc<Semaphore>,
    standalone: bool,
}

impl RepositoryRefresh {
    async fn run(self, period: Duration, debounce: Duration) {
        let mut retry = Duration::from_secs(15);
        loop {
            let permit = self.permits.acquire().await.expect("owned semaphore");
            let manual = {
                let mut state = self.slot.state();
                state.queued = false;
                std::mem::take(&mut state.manual)
            };
            let result = self.reconcile(manual).await;
            drop(permit);
            let delay = if let Err(message) = result
                && !self.slot.superseded()
            {
                {
                    let mut state = self.slot.state();
                    state.status.index_status = Some(Status::Failed);
                    state.status.last_index_error = Some(message.into());
                }
                tracing::warn!(repo_id=%self.id, message, "Code Graph refresh failed");
                self.report(CodeIndexStatus::Failed, None, message).await;
                let delay = retry.min(period);
                retry = (retry * 2).min(period);
                delay
            } else {
                retry = Duration::from_secs(15);
                period
            };
            loop {
                tokio::select! {
                    _ = sleep(delay) => break,
                    _ = self.slot.notified() => {
                        if self.slot.state().queued {
                            sleep(debounce).await;
                            break;
                        }
                    }
                }
            }
        }
    }

    async fn report(&self, status: CodeIndexStatus, sha: Option<String>, message: &str) {
        let report = code_index_status(&self.id, status, sha, message);
        let _ = append_code_index_status_event(&self.journal, &self.id, &report).await;
    }

    async fn reconcile(&self, manual: bool) -> Result<(), &'static str> {
        {
            let mut state = self.slot.state();
            state.verified = false;
            state.status.pending_revision = None;
            state.status.index_status = Some(Status::Checking);
        }
        let mut config = self.config.clone();
        let checkout_free = self.slot.mirror_source.is_some();
        let (mut config, branch) = tokio::task::spawn_blocking(move || {
            if !checkout_free {
                let local = MemoryConfig::load(&config.repo_root, None)
                    .map_err(|_| "Check repository memory settings.")?;
                config.code_intel = local.code_intel;
                config.enabled = local.enabled;
            }
            let branch = code_index_branch_for_config(&config)
                .map_err(|_| "Check the configured integration branch.")?;
            Ok::<_, &'static str>((config, branch))
        })
        .await
        .map_err(|_| "Cannot read Code Graph settings.")??;
        let enabled = config.enabled && config.code_intel.enabled && config.code_intel.ast.enabled;
        {
            let mut state = self.slot.state();
            state.automatic = enabled && config.code_intel.auto_refresh;
            if state.status.target_branch.as_ref() != Some(&branch) {
                state.status.observed_target_revision = None;
                state.status.target_checked_at = None;
            }
            state.status.target_branch = Some(branch.clone());
            if !enabled || (!manual && !state.automatic) {
                state.status.index_status = Some(Status::Disabled);
                state.status.last_index_error = None;
                return Ok(());
            }
        }
        let mirror = self
            .mirror
            .clone()
            .ok_or("Cannot allocate a private Code Graph mirror.")?;
        let sha = timeout(
            Duration::from_secs(60),
            self.manager
                .fetch_code_target(mirror.path(), &config.repo_root, &self.id, &branch),
        )
        .await
        .map_err(|_| "Target fetch timed out. Check network and repository access.")??;
        {
            let mut state = self.slot.state();
            state.status.observed_target_revision = Some(sha.clone());
            state.status.target_checked_at = Some(Utc::now());
            state.verified = !state.queued;
            state.status.last_index_error = None;
        }
        config.code_index_target_branch = Some(branch.clone());
        let target = (branch, sha.clone());
        let id = self.id.clone();
        let mirror_root = mirror.path().to_owned();
        let (config, target, already_indexed) = tokio::task::spawn_blocking(move || {
            // Reproduce Git's working-directory scope without checking out files.
            // A checkout-free route already uses the initialized mirror root.
            let prefix = git_repo_prefix(&config.repo_root)
                .map_err(|_| "Cannot resolve the configured Code Graph source directory.")?;
            config.repo_root = mirror_root.join(&prefix);
            std::fs::create_dir_all(&config.repo_root)
                .map_err(|_| "Cannot prepare the scoped Code Graph mirror.")?;
            let indexed = code_target_indexed(&config, &id, &target.0, &target.1, &prefix)
                .map_err(|_| "Cannot read the Code Graph catalog.")?;
            Ok::<_, &'static str>((config, target, indexed))
        })
        .await
        .map_err(|_| "Cannot check Code Graph coverage.")??;
        if already_indexed {
            if self.slot.superseded() {
                return Ok(());
            }
            self.slot.state().status.index_status = Some(Status::Idle);
            if manual {
                self.report(
                    CodeIndexStatus::Completed,
                    Some(sha),
                    "Target already indexed",
                )
                .await;
            }
            return Ok(());
        }
        {
            let mut state = self.slot.state();
            state.status.pending_revision = Some(sha.clone());
            state.status.index_status = Some(Status::Indexing);
        }
        self.report(
            CodeIndexStatus::Progress,
            Some(sha.clone()),
            "Indexing committed target tree",
        )
        .await;
        let id = self.id.clone();
        // The memory server holds the process coordination lock while serving.
        // Without it, claim the same offline lock as the manual CLI.
        let standalone = self.standalone.then(|| self.config.clone());
        let (tx, mut batches) = tokio::sync::mpsc::channel(1);
        let build = tokio::task::spawn_blocking(move || {
            let _mirror = mirror;
            let _lock = standalone
                .as_ref()
                .map(super::super::memory::acquire_memory_writer_lock)
                .transpose()?;
            index_code_repository_in_batches(&config, &id, target, &|parsed| {
                let (grant, ready) = tokio::sync::oneshot::channel();
                tx.blocking_send((parsed, grant)).is_ok() && ready.blocking_recv().is_ok()
            })
        });
        while let Some((parsed, grant)) = batches.recv().await {
            if self.slot.superseded() {
                break;
            }
            let mut progress = code_index_status(
                &self.id,
                CodeIndexStatus::Progress,
                Some(sha.clone()),
                "Parsing committed files",
            );
            progress.parsed_files = parsed;
            let _ = append_code_index_status_event(&self.journal, &self.id, &progress).await;
            let _ = grant.send(());
        }
        let report = build
            .await
            .map_err(|_| "Code Graph task stopped unexpectedly.")?
            .map_err(|_| "Cannot index committed tree. Check Git objects and catalog storage.")?;
        if report.status != CodeIndexStatus::Completed
            || report.head_revision.as_ref() != Some(&sha)
        {
            return Err("Target changed before promotion. Retrying.");
        }
        {
            let mut state = self.slot.state();
            state.status.pending_revision = None;
            if !state.queued {
                state.status.index_status = Some(Status::Idle);
            }
        }
        let _ = append_code_index_status_event(&self.journal, &self.id, &report).await;
        let _ =
            append_code_graph_updated_event(&self.journal, &self.config, &self.id, Some(sha)).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        opensymphony_gateway_schema::{code_graph::CodeGraphFreshness, event_journal::EventKind},
        opensymphony_memory::{CodeGraphContextQuery, code_graph_context, code_graph_repos},
        opensymphony_workspace::WorkspaceManagerConfig,
    };
    use std::{fs, path::Path, process::Command};

    fn git(root: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(root)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("run Git");
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("Git output")
            .trim()
            .to_owned()
    }

    fn commit(root: &Path, source: &str) -> String {
        fs::write(root.join("lib.rs"), source).expect("write source");
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", "change"]);
        git(root, &["rev-parse", "HEAD"])
    }

    fn fixture(root: &Path, id: &str, branch: &str) -> RepositoryRefresh {
        let origin = root.join(id);
        let local = root.join(format!("{id}-local"));
        fs::create_dir_all(&origin).expect("create remote");
        git(&origin, &["init", "-qb", branch]);
        fs::write(origin.join("other.rs"), "pub fn other() {}").expect("create other file");
        commit(&origin, "pub fn old() {}");
        git(
            root,
            &["clone", "-q", id, local.to_str().expect("checkout path")],
        );
        fs::write(
            local.join("opensymphony-memory.yaml"),
            "code_intel:\n  ast:\n    max_files_per_request: 1\n",
        )
        .expect("write memory policy");
        let mut config = MemoryConfig::load(&local, None).expect("load memory policy");
        config.code_index_target_branch = Some(branch.into());
        config.index_path = root.join(format!("{id}.lbug"));
        let slot = CodeRefresh::default();
        config.code_refresh.insert(id.into(), slot.clone());
        RepositoryRefresh {
            id: id.into(),
            slot,
            config,
            mirror: Some(Arc::new(tempfile::tempdir().expect("private mirror"))),
            manager: Arc::new(
                WorkspaceManager::new(WorkspaceManagerConfig {
                    root: root.join("workspaces"),
                    hooks: Default::default(),
                    cleanup: Default::default(),
                })
                .expect("workspace manager"),
            ),
            journal: InMemoryEventJournal::new(100, 16),
            permits: Arc::new(Semaphore::new(1)),
            standalone: true,
        }
    }

    async fn updates(journal: &InMemoryEventJournal) -> Vec<String> {
        journal
            .all_events()
            .await
            .into_iter()
            .filter(|event| matches!(event.kind, EventKind::CodeGraphUpdated { .. }))
            .map(|event| {
                event.payload.expect("update payload")["head_revision"]
                    .as_str()
                    .expect("update SHA")
                    .to_string()
            })
            .collect()
    }

    #[tokio::test]
    async fn mirror_keeps_subdirectory_scope_across_changes_and_same_tip_reconfiguration() {
        let root = tempfile::tempdir().expect("fixture");
        let mut worker = fixture(root.path(), "demo", "develop");
        let local = worker.config.repo_root.clone();
        let remote = root.path().join("demo");
        for name in ["configured", "sibling"] {
            fs::create_dir_all(local.join(name)).expect("configured directory");
            fs::create_dir_all(remote.join(name).join("src")).expect("remote directory");
            fs::write(
                remote.join(name).join("src/lib.rs"),
                format!("pub fn {name}() {{}}"),
            )
            .expect("remote source");
        }
        let first = commit(&remote, "pub fn outside() {}");
        let context = |config: &MemoryConfig, symbol: &str| {
            code_graph_context(
                config,
                CodeGraphContextQuery {
                    repo_id: "demo".into(),
                    path: Some("src/lib.rs".into()),
                    query: None,
                    symbol: Some(symbol.into()),
                    depth: 0,
                    limit: 5,
                },
                None,
            )
            .expect("source-relative context")
        };

        worker.config.repo_root = local.join("configured");
        worker.reconcile(false).await.expect("index subtree");
        let summary = code_graph_repos(&worker.config, false)
            .expect("summary")
            .repos
            .remove(0);
        assert_eq!(summary.document_count, 1);
        assert_eq!(
            context(&worker.config, "configured")["evidence"][0]["path"],
            "src/lib.rs"
        );
        worker.reconcile(false).await.expect("unchanged scope");
        assert_eq!(updates(&worker.journal).await, std::slice::from_ref(&first));

        fs::write(remote.join("configured/src/lib.rs"), "pub fn changed() {}")
            .expect("edit subtree");
        let second = commit(&remote, "pub fn outside() {}");
        worker.reconcile(false).await.expect("incremental refresh");
        assert_eq!(
            context(&worker.config, "changed")["evidence"][0]["name"],
            "changed"
        );

        worker.config.repo_root = local.join("sibling");
        worker
            .reconcile(false)
            .await
            .expect("change subtree at same SHA");
        assert_eq!(
            context(&worker.config, "sibling")["evidence"][0]["name"],
            "sibling"
        );
        assert_eq!(
            context(&worker.config, "changed")["evidence"],
            serde_json::json!([])
        );
        assert_eq!(
            updates(&worker.journal).await,
            [first, second.clone(), second]
        );
    }

    #[tokio::test]
    async fn relative_origin_uses_checkout_top_level_for_automatic_and_manual_refresh() {
        let root = tempfile::tempdir().expect("fixture");
        let mut worker = fixture(root.path(), "upstream.git", "main");
        let remote = root.path().join("upstream.git");
        let local = worker.config.repo_root.clone();
        git(&local, &["remote", "set-url", "origin", "../upstream.git"]);
        let head = git(&local, &["rev-parse", "HEAD"]);
        worker.reconcile(false).await.expect("automatic refresh");
        worker.config.repo_root = local.join("nested");
        fs::create_dir_all(&worker.config.repo_root).expect("local subtree");
        fs::create_dir_all(remote.join("nested")).expect("remote subtree");
        fs::write(remote.join("nested/lib.rs"), "fn inside() {}").expect("nested file");
        let next = commit(&remote, "fn outside() {}");
        worker.reconcile(true).await.expect("manual refresh");
        assert_eq!(updates(&worker.journal).await, [head.clone(), next]);
        assert_eq!(git(&local, &["rev-parse", "HEAD"]), head);
        assert_eq!(
            git(&local, &["remote", "get-url", "origin"]),
            "../upstream.git"
        );
    }

    #[tokio::test]
    async fn squash_refresh_is_atomic_and_preserves_dirty_checkout_and_context() {
        let root = tempfile::tempdir().expect("fixture");
        let worker = fixture(root.path(), "demo", "develop");
        let source = &worker.config.repo_root;
        let remote = root.path().join("demo");
        let a = git(source, &["rev-parse", "HEAD"]);
        worker
            .reconcile(false)
            .await
            .expect("initial reconciliation");
        assert_eq!(updates(&worker.journal).await, std::slice::from_ref(&a));
        assert!(worker.journal.all_events().await.iter().any(|event| {
            event.payload.as_ref().is_some_and(|report| {
                report["status"] == "progress"
                    && report["parsed_files"] == 1
                    && report["persisted_documents"] == 0
            })
        }));
        git(&remote, &["switch", "-qc", "feature"]);
        let feature = commit(&remote, "pub fn answer() {} pub fn caller() { answer(); }");
        git(&remote, &["switch", "-q", "develop"]);
        git(&remote, &["merge", "--squash", "feature"]);
        git(&remote, &["commit", "-qm", "integrated"]);
        let b = git(&remote, &["rev-parse", "HEAD"]);
        assert_ne!(feature, b);
        let local = commit(source, "pub fn local_only() {}");
        fs::write(source.join("lib.rs"), b"dirty\0").expect("dirty file");
        fs::write(source.join("untracked"), b"private").expect("untracked file");
        let before = git(source, &["status", "--porcelain"]);
        worker.reconcile(false).await.expect("refresh");
        worker.reconcile(false).await.expect("no-op");
        assert_eq!(updates(&worker.journal).await, [a.clone(), b.clone()]);
        assert_eq!(git(source, &["rev-parse", "HEAD"]), local);
        assert_eq!(git(source, &["rev-parse", "origin/develop"]), a);
        assert_eq!(git(source, &["status", "--porcelain"]), before);
        assert_eq!(
            fs::read(source.join("lib.rs")).expect("dirty bytes"),
            b"dirty\0"
        );
        assert_eq!(
            fs::read(source.join("untracked")).expect("untracked bytes"),
            b"private"
        );
        let query = |symbol: &str| {
            code_graph_context(
                &worker.config,
                CodeGraphContextQuery {
                    repo_id: "demo".into(),
                    query: None,
                    path: None,
                    symbol: Some(symbol.into()),
                    depth: 1,
                    limit: 20,
                },
                None,
            )
            .expect("graph context")
        };
        let context = query("answer");
        assert_eq!(context["indexedRevision"], b);
        assert_eq!(context["revisionFreshness"], "current");
        assert!(
            context["evidence"]
                .as_array()
                .expect("context evidence")
                .iter()
                .any(|item| item["relation"] == "caller")
        );
        assert_eq!(query("old")["evidence"], serde_json::json!([]));
        assert_eq!(query("local_only")["evidence"], serde_json::json!([]));
        let summary = code_graph_repos(&worker.config, false)
            .expect("repository list")
            .repos
            .remove(0);
        assert_eq!(summary.document_count, 2);
        assert!(!summary.revision.coverage_limited);
        fs::rename(&remote, root.path().join("offline")).expect("take remote offline");
        assert!(worker.reconcile(false).await.is_err());
        assert_eq!(query("answer")["revisionFreshness"], "unknown");
        assert_eq!(query("answer")["inspectRepository"], true);
        assert_eq!(query("answer")["indexedRevision"], b);
        fs::rename(root.path().join("offline"), &remote).expect("restore remote");
        worker.reconcile(false).await.expect("retry");
        assert_eq!(updates(&worker.journal).await, [a, b]);
    }

    async fn wait_for(slot: &CodeRefresh, status: Status, sha: Option<&str>) {
        timeout(Duration::from_secs(30), async {
            loop {
                {
                    let state = slot.state();
                    if state.status.index_status.as_ref() == Some(&status)
                        && sha.is_none_or(|sha| {
                            state.status.observed_target_revision.as_deref() == Some(sha)
                        })
                    {
                        return;
                    }
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("waiting for {status:?}, got {:?}", slot.state()));
    }

    #[tokio::test]
    async fn bounded_worker_coalesces_wakes_retries_and_recovers_after_restart() {
        let root = tempfile::tempdir().expect("fixture");
        let mut worker = fixture(root.path(), "first", "develop");
        let other = fixture(root.path(), "second", "main");
        worker.config.index_path = other.config.index_path.clone();
        other.reconcile(false).await.expect("other baseline");
        let other_head = updates(&other.journal).await;
        let config = worker.config.clone();
        let slot = worker.slot.clone();
        let journal = worker.journal.clone();
        let remote = root.path().join("first");
        let a = git(&remote, &["rev-parse", "HEAD"]);
        let task = tokio::spawn(worker.run(PERIOD, Duration::from_millis(100)));
        wait_for(&slot, Status::Idle, Some(&a)).await;
        slot.merged("main", 1);
        assert!(!slot.state().queued);
        for i in 0..3 {
            commit(&remote, &format!("pub fn sibling_{i}() {{}}"));
        }
        let d = git(&remote, &["rev-parse", "HEAD"]);
        for number in 1..=16 {
            slot.merged("develop", number);
        }
        wait_for(&slot, Status::Idle, Some(&d)).await;
        slot.merged("develop", 16);
        assert!(!slot.state().queued);
        assert_eq!(updates(&journal).await, [a, d.clone()]);
        fs::rename(&remote, root.path().join("offline")).expect("take remote offline");
        slot.request(true);
        wait_for(&slot, Status::Failed, None).await;
        let summary = code_graph_repos(&config, false)
            .expect("repository list")
            .repos
            .into_iter()
            .find(|r| r.repo_id == "first")
            .expect("first summary");
        assert_eq!(summary.freshness, CodeGraphFreshness::Unknown);
        assert_eq!(summary.head_revision, Some(d.clone()));
        assert_eq!(summary.revision.observed_target_revision, Some(d));
        assert!(summary.revision.last_index_error.is_some());
        task.abort();
        let _ = task.await;
        fs::rename(root.path().join("offline"), &remote).expect("restore remote");
        let e = commit(&remote, "fn restart() {}");
        let mut restarted = fixture(root.path(), "fresh", "develop");
        restarted.id = "first".into();
        restarted.config = config;
        restarted
            .config
            .code_refresh
            .insert("first".into(), restarted.slot.clone());
        let slot = restarted.slot.clone();
        let task = tokio::spawn(restarted.run(Duration::from_millis(250), Duration::ZERO));
        wait_for(&slot, Status::Idle, Some(&e)).await;
        let f = commit(&remote, "fn external() {}");
        wait_for(&slot, Status::Idle, Some(&f)).await;
        task.abort();
        other.reconcile(false).await.expect("other no-op");
        assert_eq!(updates(&other.journal).await, other_head);
    }

    #[tokio::test]
    async fn disabled_indexing_does_not_fetch_and_recovers_with_new_settings() {
        let root = tempfile::tempdir().expect("fixture");
        let worker = fixture(root.path(), "disabled", "main");
        let policy = worker.config.repo_root.join("opensymphony-memory.yaml");
        for setting in [
            "enabled: false",
            "code_intel: {enabled: false}",
            "code_intel: {ast: {enabled: false}}",
            "code_intel: {auto_refresh: false}",
        ] {
            fs::write(&policy, setting).expect("disable policy");
            worker.reconcile(false).await.expect("disabled check");
            assert_eq!(
                worker.slot.state().status.index_status,
                Some(Status::Disabled)
            );
            assert!(!worker.config.index_path.exists());
            assert!(
                !worker
                    .mirror
                    .as_ref()
                    .expect("private mirror")
                    .path()
                    .join(".git")
                    .exists()
            );
        }
        fs::write(policy, "code_intel: {ast: {max_file_bytes: 1}}").expect("byte limit");
        worker.reconcile(false).await.expect("resume indexing");
        let summary = code_graph_repos(&worker.config, false)
            .expect("summary")
            .repos
            .remove(0);
        assert_eq!(summary.freshness, CodeGraphFreshness::Current);
        assert!(summary.revision.coverage_limited);
    }

    #[tokio::test]
    async fn routed_credentials_are_repository_specific_and_fail_closed() {
        let root = tempfile::tempdir().expect("root");
        let mut first = fixture(root.path(), "one", "main");
        let mut second = fixture(root.path(), "two", "develop");
        let route = |id: &str, branch: &str, variable: &str| -> CheckoutRepository {
            serde_json::from_value(serde_json::json!({
                "provider": "github", "remote_locator": format!("example/{id}"),
                "remote": root.path().join(id), "target_branch": branch,
                "credential_kind": "environment", "credential_env": variable,
                "instructions_path": "AGENTS.md", "review_profile": "test"
            }))
            .expect("test route")
        };
        let first_route = route("one", "main", "CARGO_PKG_NAME");
        let second_route = route("two", "develop", "OPENSYMPHONY_TEST_MISSING_CHECKOUT_TOKEN");
        let routes = BTreeMap::from([
            ("one".into(), first_route.clone()),
            ("two".into(), second_route.clone()),
        ]);
        let manager = Arc::new(
            WorkspaceManager::new(first.manager.config().clone())
                .expect("manager")
                .with_repository_checkouts(routes),
        );
        first.manager = manager.clone();
        second.manager = manager;
        first.reconcile(false).await.expect("configured route");
        let error = second
            .reconcile(false)
            .await
            .expect_err("missing credential");
        assert!(error.contains("credential"), "{error}");
        assert!(updates(&second.journal).await.is_empty());
        let wakes = BTreeMap::from([
            (first_route.remote_locator.clone(), first.slot.clone()),
            (second_route.remote_locator.clone(), second.slot.clone()),
        ]);
        merged(&wakes, &first_route, "main", 17);
        assert!(first.slot.state().queued);
        assert!(!second.slot.state().queued);
    }

    #[tokio::test]
    async fn a_superseded_batch_never_replaces_the_last_committed_graph() {
        let root = tempfile::tempdir().expect("root");
        let worker = fixture(root.path(), "demo", "main");
        worker.reconcile(false).await.expect("baseline");
        let remote = root.path().join("demo");
        let a = git(&remote, &["rev-parse", "HEAD"]);
        fs::write(remote.join("other.rs"), "fn changed() {}").expect("second file");
        let b = commit(&remote, "fn intermediate() {}");
        let mut config = worker.config.clone();
        config.repo_root = remote.clone();
        let result = index_code_repository_in_batches(&config, "demo", ("main".into(), b), &|_| {
            let summary = code_graph_repos(&config, false)
                .expect("read during parse")
                .repos
                .remove(0);
            assert_eq!(summary.head_revision.as_ref(), Some(&a));
            commit(&remote, "fn newest() {}");
            false
        });
        assert!(result.is_err());
        assert_eq!(
            code_graph_repos(&config, false)
                .expect("last good graph")
                .repos[0]
                .head_revision
                .as_ref(),
            Some(&a)
        );
        let latest = git(&remote, &["rev-parse", "HEAD"]);
        worker.reconcile(false).await.expect("catch up");
        assert_eq!(updates(&worker.journal).await, [a, latest]);
    }
}
