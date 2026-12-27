use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    future::Future,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[cfg(unix)]
use std::os::unix::fs::FileTypeExt;

use chrono::Utc;
#[cfg(unix)]
use rustix::{
    io::Errno,
    process::{Pid, Signal, kill_process_group},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    time::{Instant, timeout},
};
use url::Url;
use uuid::Uuid;

use super::{
    CheckoutManifest, CheckoutRepository, CleanupDecision, CleanupIntent, CleanupOutcome,
    CleanupRequest, CleanupTarget, CleanupTerminalOutcome, CleanupTombstone, ConversationManifest,
    EnsureWorkspaceResult, HookDefinition, HookExecutionRecord, HookExecutionStatus, HookKind,
    IssueContextArtifact, IssueDescriptor, IssueLifecycleState, IssueManifest,
    ParentCheckoutRequest, ParentChildCheckoutMap, ParentExecutionManifest, ParentExecutionRoot,
    ParentIntegrationCheckout, ParentRetainedCheckout, ParentRuntimeCheckout,
    ParentRuntimeDescriptor, ParentRuntimeEnvelope, PromptCaptureDescriptor, PromptCaptureManifest,
    RunDescriptor, RunManifest, RunStatus, SessionContextArtifact, TerminalRuntimeEnvelope,
    WorkspaceError, WorkspaceHandle, WorkspaceManagerConfig, WorkspaceOwnershipConflictDetails,
    git_program,
    models::{
        AfterCreateBootstrapReceipt, InstructionProvenance, SSH_AUTH_SOCK_ENV,
        redact_runtime_diagnostic,
    },
    paths::{
        checkout_workspace_key, normalize_absolute_path, parent_workspace_key,
        resolve_path_within_root, sanitize_workspace_key,
    },
};
use crate::opensymphony_domain::{RepositoryBinding, SafeRemoteFingerprint};

const MAX_INSTRUCTION_FILE_BYTES: u64 = 1024 * 1024;
const MAX_TOTAL_INSTRUCTION_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone)]
pub struct WorkspaceManager {
    config: WorkspaceManagerConfig,
    legacy_repository: Option<crate::opensymphony_domain::CanonicalRepositoryId>,
    legacy_single_routing: bool,
    checkout_repositories: BTreeMap<String, CheckoutRepository>,
    checkout_credential_envs: BTreeSet<String>,
}

struct HookFailure {
    error: WorkspaceError,
    record: HookExecutionRecord,
}

enum ExistingIssueManifestState {
    Missing,
    Owned(IssueManifest),
    ForeignArtifact,
    Conflict(IssueManifest),
}

enum ExistingReceiptState {
    Missing,
    Owned,
    ForeignArtifact,
    Conflict(Box<AfterCreateBootstrapReceipt>),
}

enum ExistingWorkspaceState {
    Missing,
    Owned,
    AfterCreateCompleted,
    ForeignArtifact,
    Conflict(WorkspaceOwnershipClaim),
}

struct WorkspaceOwnershipClaim {
    issue_id: String,
    identifier: String,
}

async fn checkout_operation_with_timeout<T, F>(
    checkout_timeout: Option<Duration>,
    path: &Path,
    operation: &str,
    future: F,
) -> Result<T, WorkspaceError>
where
    F: Future<Output = Result<T, WorkspaceError>>,
{
    match checkout_timeout {
        Some(timeout_duration) => match timeout(timeout_duration, future).await {
            Ok(result) => result,
            Err(_) => Err(WorkspaceError::CheckoutOperation {
                operation: operation.to_owned(),
                path: path.to_path_buf(),
                detail: format!("checkout acquisition timed out after {timeout_duration:?}"),
            }),
        },
        None => future.await,
    }
}

const RETAINED_CHECKOUT_VERIFICATION_TIMEOUT: Duration = Duration::from_secs(60);

fn checkout_deadline(timeout_duration: Option<Duration>) -> Option<Instant> {
    timeout_duration.map(|duration| Instant::now() + duration)
}

fn checkout_time_remaining(deadline: Option<Instant>) -> Option<Duration> {
    deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()))
}

enum HookCommandOutput {
    Completed(std::process::Output),
    TimedOut { stdout: String, stderr: String },
}

#[derive(Debug, Deserialize, Serialize)]
struct StagingIntentMarker {
    schema_version: u32,
    generation: String,
    workspace_key: String,
    staging_path: PathBuf,
    #[serde(default)]
    published_path: Option<PathBuf>,
}

struct StagingCleanupGuard {
    paths: Vec<PathBuf>,
}

async fn replace_staged_path(temporary: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(not(windows))]
    {
        fs::rename(temporary, destination).await
    }

    #[cfg(windows)]
    {
        let temporary = temporary.to_path_buf();
        let destination = destination.to_path_buf();
        tokio::task::spawn_blocking(move || {
            use std::os::windows::ffi::OsStrExt;

            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn MoveFileExW(existing_name: *const u16, new_name: *const u16, flags: u32) -> i32;
            }

            const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
            const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
            let existing = temporary
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect::<Vec<_>>();
            let replacement = destination
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect::<Vec<_>>();
            // SAFETY: both paths are NUL-terminated UTF-16 buffers owned for the call.
            let replaced = unsafe {
                MoveFileExW(
                    existing.as_ptr(),
                    replacement.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if replaced == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        })
        .await
        .map_err(|error| io::Error::other(format!("manifest replacement task failed: {error}")))?
    }
}

impl StagingCleanupGuard {
    fn new(path: PathBuf) -> Self {
        Self { paths: vec![path] }
    }

    fn register(&mut self, path: PathBuf) {
        self.paths.push(path);
    }

    fn disarm(&mut self) {
        self.paths.clear();
    }
}

impl Drop for StagingCleanupGuard {
    fn drop(&mut self) {
        let paths = std::mem::take(&mut self.paths);
        if paths.is_empty() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            drop(handle.spawn_blocking(move || {
                for path in paths {
                    let _ = std::fs::remove_file(&path);
                    let _ = std::fs::remove_dir_all(&path);
                }
            }));
        } else {
            for path in paths {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
}

impl WorkspaceManager {
    pub fn new(mut config: WorkspaceManagerConfig) -> Result<Self, WorkspaceError> {
        config.root = normalize_absolute_path(&config.root)?;
        Ok(Self {
            config,
            legacy_repository: None,
            legacy_single_routing: false,
            checkout_repositories: BTreeMap::new(),
            checkout_credential_envs: BTreeSet::new(),
        })
    }

    pub fn with_legacy_repository(
        mut self,
        legacy_repository: Option<crate::opensymphony_domain::CanonicalRepositoryId>,
    ) -> Self {
        self.legacy_repository = legacy_repository;
        self
    }

    pub fn with_legacy_single_routing(mut self, enabled: bool) -> Self {
        self.legacy_single_routing = enabled;
        self
    }

    pub fn with_repository_checkouts(
        mut self,
        repositories: BTreeMap<String, CheckoutRepository>,
    ) -> Self {
        self.checkout_credential_envs =
            super::checkout_credential_environment_variables(&repositories);
        self.checkout_repositories = repositories;
        self
    }

    pub fn config(&self) -> &WorkspaceManagerConfig {
        &self.config
    }

    pub fn with_blocked_environment(mut self, variables: BTreeSet<String>) -> Self {
        self.checkout_credential_envs.extend(variables);
        self
    }

    pub fn checkout_credential_envs(&self) -> &BTreeSet<String> {
        &self.checkout_credential_envs
    }

    pub fn workspace_path_for(&self, issue_identifier: &str) -> Result<PathBuf, WorkspaceError> {
        super::workspace_path_for_root(&self.config.root, issue_identifier)
    }

    pub async fn prepare_parent_execution_root(
        &self,
        issue: &IssueDescriptor,
        hierarchy_generation: u64,
        requests: Vec<ParentCheckoutRequest>,
    ) -> Result<ParentExecutionRoot, WorkspaceError> {
        if hierarchy_generation == 0 || issue.repository_binding.is_some() {
            return Err(checkout_verification(
                &self.config.root,
                "parent preparation requires a repository-neutral issue and a hierarchy generation",
            ));
        }
        let workspace_key = parent_workspace_key(&issue.identifier, &issue.issue_id)?;
        let parent_relative = PathBuf::from("parents").join(&workspace_key);
        self.reject_symlinked_path_components(&self.config.root, &parent_relative)
            .await?;
        let parent_base = resolve_path_within_root(&self.config.root, &parent_relative)?;
        self.create_directory(&parent_base).await?;
        let root = parent_base.join(hierarchy_generation.to_string());
        let parent_pin_path = self
            .parent_child_checkout_pin_path(&workspace_key, hierarchy_generation)
            .await?;
        self.reject_symlinked_workspace_root(&root).await?;
        if path_exists(&root).await? {
            let parent = self
                .open_parent_execution_root_with_changes(issue, hierarchy_generation, &root, true)
                .await?;
            self.verify_parent_requests(&parent, &requests)?;
            return Ok(parent);
        }
        self.create_directory(&root).await?;
        let result = async {
            let root = self.canonicalize_path(&root).await?;
            ensure_descendant(&self.canonicalize_path(&self.config.root).await?, &root)?;
            let handle = WorkspaceHandle::new(
                issue.issue_id.clone(),
                issue.identifier.clone(),
                workspace_key,
                root,
            );
            match self.execute_hook(HookKind::AfterCreate, &handle).await {
                Ok(Some(_)) => self.write_after_create_receipt(issue, &handle).await?,
                Ok(None) => {}
                Err(failure) => return Err(failure.error),
            }
            if path_exists(&handle.workspace_path().join(".git")).await? {
                return Err(checkout_verification(
                    handle.workspace_path(),
                    "parent after_create hook created a root-level Git repository",
                ));
            }
            self.bootstrap_workspace_layout(&handle).await?;
            self.create_managed_directory(&handle, &handle.workspace_path().join("evidence"))
                .await?;
            self.create_managed_directory(&handle, &handle.workspace_path().join("repositories"))
                .await?;

            let retained = self.list_all_workspaces().await?;
            let mut grouped = BTreeMap::<String, Vec<ParentCheckoutRequest>>::new();
            let mut request_keys = BTreeSet::new();
            for request in requests {
            if request.issue_id.trim().is_empty()
                || request.repository_id.trim().is_empty()
                || request.checkout_generation.trim().is_empty()
                || request.lease_owner.trim().is_empty()
            {
                return Err(checkout_verification(
                    handle.workspace_path(),
                    "parent checkout request is missing a generation-bound identity or lease owner",
                ));
            }
            if !request_keys.insert((
                request.repository_id.clone(),
                request.issue_id.clone(),
                request.checkout_generation.clone(),
            )) {
                return Err(checkout_verification(
                    handle.workspace_path(),
                    "parent checkout requests contain a duplicate generation-bound handle",
                ));
            }
                grouped
                    .entry(request.repository_id.clone())
                    .or_default()
                    .push(request);
            }

            let mut repositories = BTreeMap::new();
            for (repository_id, mut repository_requests) in grouped {
            repository_requests.sort_by(|left, right| {
                left.issue_id
                    .cmp(&right.issue_id)
                    .then_with(|| left.checkout_generation.cmp(&right.checkout_generation))
            });
            let repository = self
                .checkout_repositories
                .get(&repository_id)
                .ok_or_else(|| {
                    checkout_verification(
                        handle.workspace_path(),
                        "parent checkout repository policy is unavailable",
                    )
                })?;
            let mut retained_checkouts = Vec::with_capacity(repository_requests.len());
            let mut source = None;
            let mut required_merge_commits = BTreeSet::new();
            for request in repository_requests {
                let (child_handle, child_issue) = retained
                    .iter()
                    .find(|(candidate, manifest)| {
                        manifest.issue_id == request.issue_id
                            && candidate.checkout_generation()
                                == Some(request.checkout_generation.as_str())
                    })
                    .cloned()
                    .ok_or_else(|| {
                        checkout_verification(
                            handle.workspace_path(),
                            "retained child checkout generation is unavailable",
                        )
                    })?;
                let deadline = checkout_deadline(Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT));
                checkout_operation_with_timeout(
                    checkout_time_remaining(deadline),
                    child_handle.workspace_path(),
                    "validate retained child process configuration",
                    self.reject_checkout_controlled_process_filters(
                        child_handle.workspace_path(),
                    ),
                )
                .await?;
                let (checkout, facts) = self
                    .verify_checkout_facts_with_worker_changes_timeout(
                        &child_handle,
                        true,
                        true,
                        deadline,
                    )
                    .await?;
                if checkout.repository_binding.repository_id().as_str() != repository_id {
                    return Err(checkout_verification(
                        child_handle.workspace_path(),
                        "retained child checkout has the wrong canonical repository",
                    ));
                }
                if !facts.clean {
                    return Err(checkout_verification(
                        child_handle.workspace_path(),
                        "retained child checkout is dirty",
                    ));
                }
                let GitFacts {
                    branch: child_branch,
                    head: child_head,
                    ..
                } = facts;
                source.get_or_insert((child_handle.clone(), checkout.clone()));
                required_merge_commits.extend(
                    request
                        .required_merge_commits
                        .into_iter()
                        .filter(|commit| !commit.trim().is_empty()),
                );
                retained_checkouts.push(ParentRetainedCheckout {
                    issue_id: request.issue_id,
                    identifier: child_issue.identifier,
                    checkout_generation: request.checkout_generation,
                    lease_owner: request.lease_owner,
                    child_branch,
                    child_head,
                });
            }
            let (source_handle, source_manifest) = source.expect("non-empty repository group");
            self.fetch_parent_target(&source_handle, repository).await?;
            let target_ref = format!("refs/remotes/origin/{}", repository.target_branch);
            let target_commit = self
                .git(source_handle.workspace_path(), &["rev-parse", &target_ref])
                .await?;
            for required in &required_merge_commits {
                if !self
                    .git_is_ancestor(
                        source_handle.workspace_path(),
                        &["merge-base", "--is-ancestor", required, &target_commit],
                    )
                    .await?
                {
                    return Err(checkout_verification(
                        source_handle.workspace_path(),
                        &format!(
                            "provider merge result {required} is not reachable from target commit {target_commit}"
                        ),
                    ));
                }
            }

            let checkout_handle = parent_checkout_handle(&repository_id, hierarchy_generation);
            let relative_path = PathBuf::from("repositories").join(&checkout_handle);
            let integration_path = handle.workspace_path().join(&relative_path);
            let integration_deadline =
                checkout_deadline(Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT));
            let integration_path_text = integration_path.to_str().ok_or_else(|| {
                checkout_verification(&integration_path, "integration checkout path is not UTF-8")
            })?;
            checkout_operation_with_timeout(
                checkout_time_remaining(integration_deadline),
                source_handle.workspace_path(),
                "validate parent worktree process-filter configuration",
                self.reject_checkout_controlled_process_filters(source_handle.workspace_path()),
            )
            .await?;
            checkout_operation_with_timeout(
                checkout_time_remaining(integration_deadline),
                source_handle.workspace_path(),
                "create parent integration worktree",
                self.git_with_isolated_hooks_and_global_config(
                    source_handle.workspace_path(),
                    &[
                        "worktree",
                        "add",
                        "--detach",
                        integration_path_text,
                        &target_commit,
                    ],
                ),
            )
            .await?;
            let instruction = checkout_operation_with_timeout(
                checkout_time_remaining(integration_deadline),
                &integration_path,
                "load parent integration instructions",
                self.load_instruction_provenance(&integration_path, repository, &target_commit),
            )
            .await?;
            let record = ParentIntegrationCheckout {
                checkout_handle: checkout_handle.clone(),
                repository_id: repository_id.clone(),
                safe_remote_fingerprint: source_manifest.remote_fingerprint.clone(),
                relative_path,
                target_branch: repository.target_branch.clone(),
                target_commit,
                storage_source_generation: source_manifest.generation,
                retained_checkouts,
                required_merge_commits: required_merge_commits.into_iter().collect(),
                instruction,
                review_profile: repository.review_profile.clone(),
                review_provider: repository.review_provider.clone(),
                review_policy_generation: repository.review_policy_generation.clone(),
                required_checks: repository.required_checks,
                required_review: repository.required_review,
                merge_method: repository.merge_method.clone(),
            };
            checkout_operation_with_timeout(
                checkout_time_remaining(integration_deadline),
                &integration_path,
                "verify parent integration worktree",
                self.verify_parent_integration_checkout(&handle, &record, &source_handle, false),
            )
            .await?;
                repositories.insert(repository_id, record);
            }

            let now = Utc::now();
            let child_checkout_map = ParentChildCheckoutMap {
            schema_version: 1,
            hierarchy_generation,
            repositories,
            };
            let manifest = ParentExecutionManifest {
            schema_version: 1,
            parent_issue_id: issue.issue_id.clone(),
            parent_identifier: issue.identifier.clone(),
            hierarchy_generation,
            workspace_path: handle.workspace_path().to_path_buf(),
            child_checkout_map: PathBuf::from("child-checkouts.json"),
            integration_plan: PathBuf::from("integration-plan.md"),
            evidence_directory: PathBuf::from("evidence"),
            repositories_directory: PathBuf::from("repositories"),
            created_at: now,
            updated_at: now,
            };
            self.write_manifest_atomically(
            &handle,
            &handle.child_checkouts_path(),
            &child_checkout_map,
        )
            .await?;
            self.write_parent_child_checkout_pin(
                &parent_pin_path,
                &child_checkout_map,
            )
            .await?;
            self.write_bytes_artifact_atomically(
            &handle,
            &handle.workspace_path().join("integration-plan.md"),
            render_parent_integration_plan(&child_checkout_map).as_bytes(),
        )
            .await?;
            self.write_manifest_atomically(&handle, &handle.parent_manifest_path(), &manifest)
                .await?;
            let issue_manifest = self.upsert_issue_manifest(issue, &handle).await?;
            debug_assert_eq!(issue_manifest.workspace_path, handle.workspace_path());
            self.remove_cleanup_tombstone(&handle, &format!("parent:{hierarchy_generation}"))
                .await?;
            Ok(ParentExecutionRoot {
                handle,
                manifest,
                child_checkout_map,
                created: true,
            })
        }
        .await;
        if result.is_err() {
            self.rollback_parent_preparation(&root).await;
            self.remove_parent_child_checkout_pin(&parent_pin_path)
                .await;
        }
        result
    }

    pub async fn open_parent_execution_root(
        &self,
        issue: &IssueDescriptor,
        hierarchy_generation: u64,
        root: &Path,
    ) -> Result<ParentExecutionRoot, WorkspaceError> {
        self.open_parent_execution_root_with_changes(issue, hierarchy_generation, root, false)
            .await
    }

    async fn open_parent_execution_root_with_changes(
        &self,
        issue: &IssueDescriptor,
        hierarchy_generation: u64,
        root: &Path,
        allow_worker_changes: bool,
    ) -> Result<ParentExecutionRoot, WorkspaceError> {
        self.reject_symlinked_path_components(
            &self.config.root,
            &PathBuf::from("parents")
                .join(parent_workspace_key(&issue.identifier, &issue.issue_id)?)
                .join(hierarchy_generation.to_string()),
        )
        .await?;
        let canonical_root = self.canonicalize_path(root).await?;
        ensure_descendant(
            &self.canonicalize_path(&self.config.root).await?,
            &canonical_root,
        )?;
        let handle = WorkspaceHandle::new(
            issue.issue_id.clone(),
            issue.identifier.clone(),
            parent_workspace_key(&issue.identifier, &issue.issue_id)?,
            canonical_root,
        );
        let expected_root = self
            .config
            .root
            .join("parents")
            .join(handle.workspace_key())
            .join(hierarchy_generation.to_string());
        if self.canonicalize_path(&expected_root).await? != handle.workspace_path() {
            return Err(checkout_verification(
                handle.workspace_path(),
                "parent execution root is not the generation-bound managed path",
            ));
        }
        let manifest = self
            .load_manifest::<ParentExecutionManifest>(&handle, &handle.parent_manifest_path())
            .await?
            .ok_or_else(|| {
                checkout_verification(handle.workspace_path(), "parent manifest is missing")
            })?;
        let mut child_checkout_map = self
            .load_manifest::<ParentChildCheckoutMap>(&handle, &handle.child_checkouts_path())
            .await?
            .ok_or_else(|| {
                checkout_verification(handle.workspace_path(), "child checkout map is missing")
            })?;
        let mut pinned_child_checkout_map = self
            .load_parent_child_checkout_pin(handle.workspace_key(), hierarchy_generation)
            .await?
            .ok_or_else(|| {
                checkout_verification(
                    handle.workspace_path(),
                    "orchestrator-owned parent checkout pin is missing",
                )
            })?;
        if let Some(pending_refresh) = self
            .load_parent_child_checkout_refresh(handle.workspace_key(), hierarchy_generation)
            .await?
        {
            let pin_path = self
                .parent_child_checkout_pin_path(handle.workspace_key(), hierarchy_generation)
                .await?;
            self.write_parent_child_checkout_pin(&pin_path, &pending_refresh)
                .await?;
            self.write_manifest_atomically(
                &handle,
                &handle.child_checkouts_path(),
                &pending_refresh,
            )
            .await?;
            self.remove_parent_child_checkout_refresh(handle.workspace_key(), hierarchy_generation)
                .await;
            child_checkout_map = pending_refresh.clone();
            pinned_child_checkout_map = pending_refresh;
        }
        let child_policy_migrated =
            self.migrate_parent_checkout_review_policy(&mut child_checkout_map)?;
        let pin_policy_migrated =
            self.migrate_parent_checkout_review_policy(&mut pinned_child_checkout_map)?;
        if child_policy_migrated || pin_policy_migrated {
            let pin_path = self
                .parent_child_checkout_pin_path(handle.workspace_key(), hierarchy_generation)
                .await?;
            self.write_parent_child_checkout_pin(&pin_path, &pinned_child_checkout_map)
                .await?;
            self.write_manifest_atomically(
                &handle,
                &handle.child_checkouts_path(),
                &child_checkout_map,
            )
            .await?;
        }
        if manifest.schema_version != 1
            || manifest.parent_issue_id != issue.issue_id
            || manifest.parent_identifier != issue.identifier
            || manifest.hierarchy_generation != hierarchy_generation
            || manifest.workspace_path != handle.workspace_path()
            || manifest.child_checkout_map != Path::new("child-checkouts.json")
            || manifest.integration_plan != Path::new("integration-plan.md")
            || manifest.evidence_directory != Path::new("evidence")
            || manifest.repositories_directory != Path::new("repositories")
            || child_checkout_map.schema_version != 1
            || child_checkout_map.hierarchy_generation != hierarchy_generation
            || child_checkout_map != pinned_child_checkout_map
            || path_exists(&handle.workspace_path().join(".git")).await?
        {
            return Err(checkout_verification(
                handle.workspace_path(),
                "parent execution root identity is inconsistent",
            ));
        }
        if self.config.hooks.after_create.is_some()
            && !matches!(
                self.inspect_after_create_receipt_state(issue, &handle)
                    .await?,
                ExistingReceiptState::Owned
            )
        {
            return Err(checkout_verification(
                handle.workspace_path(),
                "parent after_create hook completion receipt is missing or invalid",
            ));
        }
        for record in child_checkout_map.repositories.values() {
            let source = self.validate_parent_retained_checkouts(record).await?;
            checkout_operation_with_timeout(
                Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT),
                handle.workspace_path(),
                "verify retained parent integration worktree",
                self.verify_parent_integration_checkout(
                    &handle,
                    record,
                    &source,
                    allow_worker_changes,
                ),
            )
            .await?;
        }
        Ok(ParentExecutionRoot {
            handle,
            manifest,
            child_checkout_map,
            created: false,
        })
    }

    fn migrate_parent_checkout_review_policy(
        &self,
        map: &mut ParentChildCheckoutMap,
    ) -> Result<bool, WorkspaceError> {
        let mut migrated = false;
        for record in map.repositories.values_mut() {
            if let Some(method) = record.merge_method.as_mut() {
                let canonical = method.trim().to_ascii_lowercase();
                if *method != canonical {
                    *method = canonical;
                    migrated = true;
                }
            }
            if !record.review_profile.is_empty()
                || !record.review_provider.is_empty()
                || !record.review_policy_generation.is_empty()
                || record.required_checks
                || record.required_review
                || record.merge_method.is_some()
            {
                continue;
            }
            let repository = self
                .checkout_repositories
                .get(&record.repository_id)
                .ok_or_else(|| {
                    checkout_verification(
                        &self.config.root,
                        "legacy parent checkout review policy repository is unavailable",
                    )
                })?;
            record.review_profile = repository.review_profile.clone();
            record.review_provider = repository.review_provider.clone();
            record.review_policy_generation = repository.review_policy_generation.clone();
            record.required_checks = repository.required_checks;
            record.required_review = repository.required_review;
            record.merge_method = repository.merge_method.clone();
            migrated = true;
        }
        Ok(migrated)
    }

    pub async fn open_parent_execution_root_at(
        &self,
        issue: &IssueDescriptor,
        root: &Path,
    ) -> Result<ParentExecutionRoot, WorkspaceError> {
        let canonical_root = self.canonicalize_path(root).await?;
        let handle = WorkspaceHandle::new(
            issue.issue_id.clone(),
            issue.identifier.clone(),
            parent_workspace_key(&issue.identifier, &issue.issue_id)?,
            canonical_root,
        );
        let manifest = self
            .load_manifest::<ParentExecutionManifest>(&handle, &handle.parent_manifest_path())
            .await?
            .ok_or_else(|| {
                checkout_verification(handle.workspace_path(), "parent manifest is missing")
            })?;
        self.open_parent_execution_root(issue, manifest.hierarchy_generation, root)
            .await
    }

    pub async fn open_parent_execution_root_at_for_retry(
        &self,
        issue: &IssueDescriptor,
        root: &Path,
    ) -> Result<ParentExecutionRoot, WorkspaceError> {
        let canonical_root = self.canonicalize_path(root).await?;
        let handle = WorkspaceHandle::new(
            issue.issue_id.clone(),
            issue.identifier.clone(),
            parent_workspace_key(&issue.identifier, &issue.issue_id)?,
            canonical_root,
        );
        let manifest = self
            .load_manifest::<ParentExecutionManifest>(&handle, &handle.parent_manifest_path())
            .await?
            .ok_or_else(|| {
                checkout_verification(handle.workspace_path(), "parent manifest is missing")
            })?;
        self.open_parent_execution_root_with_changes(
            issue,
            manifest.hierarchy_generation,
            root,
            true,
        )
        .await
    }

    pub async fn open_parent_execution_root_for_retry(
        &self,
        issue: &IssueDescriptor,
        hierarchy_generation: u64,
    ) -> Result<ParentExecutionRoot, WorkspaceError> {
        let root = self
            .config
            .root
            .join("parents")
            .join(parent_workspace_key(&issue.identifier, &issue.issue_id)?)
            .join(hierarchy_generation.to_string());
        self.open_parent_execution_root_at_for_retry(issue, &root)
            .await
    }

    pub async fn open_parent_execution_root_at_for_repair(
        &self,
        issue: &IssueDescriptor,
        root: &Path,
        checkout_handle: &str,
        repository_id: &str,
        branch: &str,
    ) -> Result<ParentExecutionRoot, WorkspaceError> {
        let parent = self
            .open_parent_execution_root_at_for_retry(issue, root)
            .await?;
        let target = parent
            .child_checkout_map
            .repositories
            .get(repository_id)
            .filter(|record| record.checkout_handle == checkout_handle)
            .ok_or_else(|| checkout_verification(root, "repair checkout handle is stale"))?;
        let target_path = parent.handle.workspace_path().join(&target.relative_path);
        let current_branch = self
            .git(&target_path, &["branch", "--show-current"])
            .await?;
        if current_branch != branch {
            return Err(checkout_verification(
                &target_path,
                "repair checkout is not on its recorded branch",
            ));
        }
        for record in parent
            .child_checkout_map
            .repositories
            .values()
            .filter(|record| record.checkout_handle != checkout_handle)
        {
            let source = self.validate_parent_retained_checkouts(record).await?;
            checkout_operation_with_timeout(
                Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT),
                parent.handle.workspace_path(),
                "verify non-target parent integration worktree",
                self.verify_parent_integration_checkout(&parent.handle, record, &source, false),
            )
            .await?;
        }
        Ok(parent)
    }

    pub async fn resolve_parent_checkout(
        &self,
        parent: &ParentExecutionRoot,
        checkout_handle: &str,
    ) -> Result<PathBuf, WorkspaceError> {
        let record = parent
            .child_checkout_map
            .repositories
            .values()
            .find(|record| record.checkout_handle == checkout_handle)
            .ok_or_else(|| {
                checkout_verification(
                    parent.handle.workspace_path(),
                    "checkout handle is not present in the pinned parent map",
                )
            })?;
        let source = self.validate_parent_retained_checkouts(record).await?;
        checkout_operation_with_timeout(
            Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT),
            parent.handle.workspace_path(),
            "verify resolved parent integration worktree",
            self.verify_parent_integration_checkout(&parent.handle, record, &source, true),
        )
        .await?;
        Ok(parent.handle.workspace_path().join(&record.relative_path))
    }

    fn verify_parent_requests(
        &self,
        parent: &ParentExecutionRoot,
        requests: &[ParentCheckoutRequest],
    ) -> Result<(), WorkspaceError> {
        let expected = requests
            .iter()
            .map(|request| {
                (
                    request.repository_id.as_str(),
                    request.issue_id.as_str(),
                    request.checkout_generation.as_str(),
                    request.lease_owner.as_str(),
                )
            })
            .collect::<BTreeSet<_>>();
        let observed = parent
            .child_checkout_map
            .repositories
            .values()
            .flat_map(|repository| {
                repository.retained_checkouts.iter().map(|checkout| {
                    (
                        repository.repository_id.as_str(),
                        checkout.issue_id.as_str(),
                        checkout.checkout_generation.as_str(),
                        checkout.lease_owner.as_str(),
                    )
                })
            })
            .collect::<BTreeSet<_>>();
        let expected_merges = requests
            .iter()
            .flat_map(|request| {
                request
                    .required_merge_commits
                    .iter()
                    .map(|commit| (request.repository_id.as_str(), commit.as_str()))
            })
            .filter(|(_, commit)| !commit.trim().is_empty())
            .collect::<BTreeSet<_>>();
        let observed_merges = parent
            .child_checkout_map
            .repositories
            .values()
            .flat_map(|repository| {
                repository
                    .required_merge_commits
                    .iter()
                    .map(|commit| (repository.repository_id.as_str(), commit.as_str()))
            })
            .collect::<BTreeSet<_>>();
        if expected.len() != requests.len()
            || expected != observed
            || expected_merges != observed_merges
        {
            return Err(checkout_verification(
                parent.handle.workspace_path(),
                "existing parent checkout map does not match the generation-bound preparation request",
            ));
        }
        Ok(())
    }

    pub async fn parent_repository_instructions(
        &self,
        parent: &ParentExecutionRoot,
    ) -> Result<BTreeMap<String, String>, WorkspaceError> {
        let mut instructions = BTreeMap::new();
        let mut total_bytes = 0;
        for record in parent.child_checkout_map.repositories.values() {
            let checkout = self
                .resolve_parent_checkout(parent, &record.checkout_handle)
                .await?;
            if record.instruction.path.as_os_str().is_empty() {
                continue;
            }
            let path = resolve_path_within_root(&checkout, &record.instruction.path)?;
            let relative = path
                .strip_prefix(parent.handle.workspace_path())
                .map_err(|_| {
                    checkout_verification(&path, "repository instruction path escapes parent root")
                })?;
            self.reject_symlinked_path_components(parent.handle.workspace_path(), relative)
                .await?;
            let (hash, mut bytes) =
                read_bounded_instruction_file(&path, &mut total_bytes, true).await?;
            let hash = if is_workflow_instruction_path(&record.instruction.path) {
                bytes = workflow_body(&bytes);
                hash_bytes(&bytes)
            } else {
                hash
            };
            if hash != record.instruction.content_hash {
                return Err(checkout_verification(
                    &path,
                    "repository instruction hash does not match the parent checkout map",
                ));
            }
            instructions.insert(
                record.repository_id.clone(),
                String::from_utf8_lossy(&bytes).into_owned(),
            );
        }
        Ok(instructions)
    }

    pub async fn reconcile_parent_repair_branch(
        &self,
        issue: &IssueDescriptor,
        parent_root: &Path,
        checkout_handle: &str,
        branch: &str,
        target_commit: &str,
    ) -> Result<(Option<String>, String), WorkspaceError> {
        let parent = self
            .open_parent_execution_root_at_for_retry(issue, parent_root)
            .await?;
        let record = parent
            .child_checkout_map
            .repositories
            .values()
            .find(|record| record.checkout_handle == checkout_handle)
            .ok_or_else(|| checkout_verification(parent_root, "repair checkout handle is stale"))?;
        if record.target_commit != target_commit {
            return Err(checkout_verification(
                parent_root,
                "repair target no longer matches the pinned integration target",
            ));
        }
        let checkout = self
            .resolve_parent_checkout(&parent, checkout_handle)
            .await?;
        let repository = self
            .checkout_repositories
            .get(&record.repository_id)
            .ok_or_else(|| {
                checkout_verification(&checkout, "repair repository policy is unavailable")
            })?;
        let instruction = self
            .load_instruction_provenance(&checkout, repository, target_commit)
            .await?;
        let heads = self
            .git(
                &checkout,
                &["branch", "--list", "--format=%(objectname)", branch],
            )
            .await?;
        let head = heads
            .lines()
            .find(|line| !line.trim().is_empty())
            .map(str::to_owned);
        Ok((head, instruction.content_hash))
    }

    pub async fn create_parent_repair_branch(
        &self,
        issue: &IssueDescriptor,
        parent_root: &Path,
        checkout_handle: &str,
        branch: &str,
        target_commit: &str,
    ) -> Result<String, WorkspaceError> {
        let (existing, instruction_hash) = self
            .reconcile_parent_repair_branch(
                issue,
                parent_root,
                checkout_handle,
                branch,
                target_commit,
            )
            .await?;
        if let Some(existing) = existing {
            if existing == target_commit {
                return Ok(instruction_hash);
            }
            return Err(checkout_verification(
                parent_root,
                "repair branch already exists at an unrecorded commit",
            ));
        }
        let parent = self
            .open_parent_execution_root_at_for_retry(issue, parent_root)
            .await?;
        let checkout = self
            .resolve_parent_checkout(&parent, checkout_handle)
            .await?;
        self.git(&checkout, &["switch", "--create", branch, target_commit])
            .await?;
        Ok(instruction_hash)
    }

    pub async fn reconcile_parent_repair_push(
        &self,
        issue: &IssueDescriptor,
        parent_root: &Path,
        checkout_handle: &str,
        repository_id: &str,
        branch: &str,
    ) -> Result<Option<String>, WorkspaceError> {
        let parent = self
            .open_parent_execution_root_at_for_retry(issue, parent_root)
            .await?;
        let checkout = self
            .resolve_parent_checkout(&parent, checkout_handle)
            .await?;
        let repository = self
            .checkout_repositories
            .get(repository_id)
            .ok_or_else(|| {
                checkout_verification(&checkout, "repair repository policy is unavailable")
            })?;
        self.reject_checkout_controlled_transport_config(&checkout)
            .await?;
        let reference = format!("refs/heads/{branch}");
        let output = self
            .run_authenticated_git(
                &checkout,
                repository,
                &["ls-remote", "--heads", &repository.remote, &reference],
            )
            .await?;
        Ok(output
            .split_whitespace()
            .next()
            .filter(|_| output.split_whitespace().nth(1) == Some(reference.as_str()))
            .map(str::to_owned))
    }

    pub async fn parent_repair_has_uncommitted_changes(
        &self,
        issue: &IssueDescriptor,
        parent_root: &Path,
        checkout_handle: &str,
        branch: &str,
    ) -> Result<bool, WorkspaceError> {
        let parent = self
            .open_parent_execution_root_at_for_retry(issue, parent_root)
            .await?;
        let checkout = self
            .resolve_parent_checkout(&parent, checkout_handle)
            .await?;
        let current_branch = self.git(&checkout, &["branch", "--show-current"]).await?;
        if current_branch != branch {
            return Err(checkout_verification(
                &checkout,
                "repair checkout is not on its recorded branch",
            ));
        }
        Ok(!self
            .git(
                &checkout,
                &["status", "--porcelain", "--untracked-files=all"],
            )
            .await?
            .is_empty())
    }

    pub async fn publish_parent_repair(
        &self,
        issue: &IssueDescriptor,
        parent_root: &Path,
        checkout_handle: &str,
        repository_id: &str,
        branch: &str,
    ) -> Result<String, WorkspaceError> {
        let parent = self
            .open_parent_execution_root_at_for_retry(issue, parent_root)
            .await?;
        let record = parent
            .child_checkout_map
            .repositories
            .get(repository_id)
            .filter(|record| record.checkout_handle == checkout_handle)
            .ok_or_else(|| checkout_verification(parent_root, "repair checkout handle is stale"))?;
        let checkout = self
            .resolve_parent_checkout(&parent, checkout_handle)
            .await?;
        let repository = self
            .checkout_repositories
            .get(repository_id)
            .ok_or_else(|| {
                checkout_verification(&checkout, "repair repository policy is unavailable")
            })?;
        let current_branch = self.git(&checkout, &["branch", "--show-current"]).await?;
        if current_branch != branch {
            return Err(checkout_verification(
                &checkout,
                "repair checkout is not on its recorded branch",
            ));
        }
        let status = self
            .git(
                &checkout,
                &["status", "--porcelain", "--untracked-files=all"],
            )
            .await?;
        if !status.is_empty() {
            self.git(&checkout, &["add", "--all"]).await?;
            let message = format!("fix: repair parent integration ({branch})");
            self.git(
                &checkout,
                &[
                    "-c",
                    "user.name=OpenSymphony",
                    "-c",
                    "user.email=opensymphony@localhost",
                    "commit",
                    "--no-verify",
                    "--no-gpg-sign",
                    "--message",
                    &message,
                ],
            )
            .await?;
        }
        let head = self.git(&checkout, &["rev-parse", "HEAD"]).await?;
        if head == record.target_commit {
            return Err(checkout_verification(
                &checkout,
                "repair branch has no commit beyond its recorded target",
            ));
        }
        if !self
            .git_is_ancestor(
                &checkout,
                &["merge-base", "--is-ancestor", &record.target_commit, &head],
            )
            .await?
        {
            return Err(checkout_verification(
                &checkout,
                "repair branch no longer descends from its recorded target",
            ));
        }
        self.reject_checkout_controlled_transport_config(&checkout)
            .await?;
        let refspec = format!("HEAD:refs/heads/{branch}");
        self.run_authenticated_git(
            &checkout,
            repository,
            &["push", &repository.remote, &refspec],
        )
        .await?;
        Ok(head)
    }

    pub async fn refresh_parent_repair_target(
        &self,
        issue: &IssueDescriptor,
        parent_root: &Path,
        checkout_handle: &str,
        repository_id: &str,
        merge_result_commit: &str,
    ) -> Result<(String, PathBuf, String), WorkspaceError> {
        let mut parent = self
            .open_parent_execution_root_at_for_retry(issue, parent_root)
            .await?;
        let existing = parent
            .child_checkout_map
            .repositories
            .get(repository_id)
            .cloned()
            .filter(|record| record.checkout_handle == checkout_handle)
            .ok_or_else(|| checkout_verification(parent_root, "repair checkout handle is stale"))?;
        let source = self.validate_parent_retained_checkouts(&existing).await?;
        let repository = self
            .checkout_repositories
            .get(repository_id)
            .ok_or_else(|| {
                checkout_verification(parent_root, "repair repository policy is unavailable")
            })?;
        self.fetch_parent_target(&source, repository).await?;
        let target_ref = format!("refs/remotes/origin/{}", repository.target_branch);
        let target_commit = self
            .git(source.workspace_path(), &["rev-parse", &target_ref])
            .await?;
        if !self
            .git_is_ancestor(
                source.workspace_path(),
                &[
                    "merge-base",
                    "--is-ancestor",
                    merge_result_commit,
                    &target_commit,
                ],
            )
            .await?
        {
            return Err(checkout_verification(
                parent_root,
                "provider merge result is not reachable from refreshed target",
            ));
        }
        for required_merge_commit in &existing.required_merge_commits {
            if !self
                .git_is_ancestor(
                    source.workspace_path(),
                    &[
                        "merge-base",
                        "--is-ancestor",
                        required_merge_commit,
                        &target_commit,
                    ],
                )
                .await?
            {
                return Err(checkout_verification(
                    parent_root,
                    &format!(
                        "retained child merge result `{required_merge_commit}` is not reachable from refreshed target"
                    ),
                ));
            }
        }
        let checkout = self
            .resolve_parent_checkout(&parent, checkout_handle)
            .await?;
        if !self
            .git(
                &checkout,
                &["status", "--porcelain", "--untracked-files=all"],
            )
            .await?
            .is_empty()
        {
            return Err(checkout_verification(
                &checkout,
                "repair checkout is dirty during post-merge refresh",
            ));
        }
        self.git(&checkout, &["switch", "--detach", &target_commit])
            .await?;
        let instruction = self
            .load_instruction_provenance(&checkout, repository, &target_commit)
            .await?;
        let instruction_path = instruction.path.clone();
        let instruction_hash = instruction.content_hash.clone();
        let record = parent
            .child_checkout_map
            .repositories
            .get_mut(repository_id)
            .expect("record was checked");
        record.target_commit = target_commit.clone();
        record.instruction = instruction;
        self.write_parent_child_checkout_refresh(
            parent.handle.workspace_key(),
            parent.manifest.hierarchy_generation,
            &parent.child_checkout_map,
        )
        .await?;
        let pin_path = self
            .parent_child_checkout_pin_path(
                parent.handle.workspace_key(),
                parent.manifest.hierarchy_generation,
            )
            .await?;
        self.write_parent_child_checkout_pin(&pin_path, &parent.child_checkout_map)
            .await?;
        self.write_manifest_atomically(
            &parent.handle,
            &parent.handle.child_checkouts_path(),
            &parent.child_checkout_map,
        )
        .await?;
        self.remove_parent_child_checkout_refresh(
            parent.handle.workspace_key(),
            parent.manifest.hierarchy_generation,
        )
        .await;
        Ok((target_commit, instruction_path, instruction_hash))
    }

    pub async fn write_parent_runtime_envelope(
        &self,
        parent: &ParentExecutionRoot,
        envelope: &ParentRuntimeEnvelope,
    ) -> Result<(), WorkspaceError> {
        self.verify_parent_runtime_envelope(parent, envelope)?;
        self.write_manifest_atomically(
            &parent.handle,
            &parent.handle.parent_runtime_envelope_path(),
            envelope,
        )
        .await
    }

    pub fn verify_parent_runtime_envelope(
        &self,
        parent: &ParentExecutionRoot,
        envelope: &ParentRuntimeEnvelope,
    ) -> Result<(), WorkspaceError> {
        if envelope.parent_issue_id != parent.manifest.parent_issue_id
            || envelope.parent_identifier != parent.manifest.parent_identifier
            || envelope.hierarchy_generation != parent.manifest.hierarchy_generation
            || envelope.workspace_path != parent.handle.workspace_path()
            || envelope.checkouts.len() != parent.child_checkout_map.repositories.len()
            || envelope.requested_execution_scope != "parent_multi_checkout"
            || !matches!(
                envelope.effective_containment.as_str(),
                "trusted_host" | "workspace_confined"
            )
            || parent
                .child_checkout_map
                .repositories
                .values()
                .any(|record| {
                    envelope
                        .checkouts
                        .get(&record.checkout_handle)
                        .is_none_or(|checkout| {
                            checkout.repository_id != record.repository_id
                                || checkout.relative_path != record.relative_path
                                || checkout.target_branch != record.target_branch
                                || checkout.target_commit != record.target_commit
                                || checkout.instruction_path != record.instruction.path
                                || checkout.instruction_hash != record.instruction.content_hash
                        })
                })
        {
            return Err(checkout_verification(
                parent.handle.workspace_path(),
                "parent runtime envelope does not match the prepared execution root",
            ));
        }
        Ok(())
    }

    pub fn parent_runtime_envelope(
        &self,
        parent: &ParentExecutionRoot,
        descriptor: ParentRuntimeDescriptor,
    ) -> ParentRuntimeEnvelope {
        let checkouts = parent
            .child_checkout_map
            .repositories
            .values()
            .map(|record| {
                (
                    record.checkout_handle.clone(),
                    ParentRuntimeCheckout {
                        repository_id: record.repository_id.clone(),
                        checkout_handle: record.checkout_handle.clone(),
                        relative_path: record.relative_path.clone(),
                        target_branch: record.target_branch.clone(),
                        target_commit: record.target_commit.clone(),
                        instruction_path: record.instruction.path.clone(),
                        instruction_hash: record.instruction.content_hash.clone(),
                    },
                )
            })
            .collect();
        let (integration_instruction_path, integration_instruction_hash) = descriptor
            .integration_instruction
            .map_or((None, None), |(path, hash)| (Some(path), Some(hash)));
        ParentRuntimeEnvelope {
            parent_issue_id: parent.manifest.parent_issue_id.clone(),
            parent_identifier: parent.manifest.parent_identifier.clone(),
            run_id: descriptor.run_id,
            attempt: descriptor.attempt,
            hierarchy_generation: parent.manifest.hierarchy_generation,
            workspace_path: parent.handle.workspace_path().to_path_buf(),
            checkouts,
            integration_instruction_path,
            integration_instruction_hash,
            harness: descriptor.harness,
            model_profile: descriptor.model_profile,
            model: descriptor.model,
            requested_execution_scope: "parent_multi_checkout".to_owned(),
            effective_containment: descriptor.effective_containment,
            conversation_binding: None,
        }
    }

    async fn find_retained_checkout(
        &self,
        repository_id: &str,
        generation: &str,
        issue_id: Option<&str>,
    ) -> Result<WorkspaceHandle, WorkspaceError> {
        self.list_all_workspaces()
            .await?
            .into_iter()
            .find_map(|(handle, manifest)| {
                (handle.checkout_generation() == Some(generation)
                    && issue_id.is_none_or(|issue_id| manifest.issue_id == issue_id)
                    && manifest
                        .repository_binding
                        .as_ref()
                        .and_then(
                            crate::opensymphony_domain::RepositoryBindingOutcome::repository_id,
                        )
                        .is_some_and(|candidate| candidate.as_str() == repository_id))
                .then_some(handle)
            })
            .ok_or_else(|| {
                checkout_verification(
                    &self.config.root,
                    "generation-bound retained checkout handle is stale",
                )
            })
    }

    async fn fetch_parent_target(
        &self,
        source: &WorkspaceHandle,
        repository: &CheckoutRepository,
    ) -> Result<(), WorkspaceError> {
        checkout_operation_with_timeout(
            Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT),
            source.workspace_path(),
            "validate parent fetch transport configuration",
            self.reject_checkout_controlled_transport_config(source.workspace_path()),
        )
        .await?;
        let shallow = self
            .git(
                source.workspace_path(),
                &["rev-parse", "--is-shallow-repository"],
            )
            .await?
            == "true";
        let mut args = vec!["fetch", "--prune"];
        if shallow {
            args.push("--unshallow");
        }
        let refspec = format!(
            "+refs/heads/{0}:refs/remotes/origin/{0}",
            repository.target_branch
        );
        args.extend([repository.remote.as_str(), refspec.as_str()]);
        self.run_authenticated_git(source.workspace_path(), repository, &args)
            .await
            .map(|_| ())
    }

    async fn reject_checkout_controlled_transport_config(
        &self,
        checkout: &Path,
    ) -> Result<(), WorkspaceError> {
        let names = self.checkout_controlled_config_names(checkout).await?;
        if let Some(name) = names.iter().find(|name| {
            let name = name.trim().to_ascii_lowercase();
            name.starts_with("http.")
                || name.starts_with("credential.")
                || name == "core.gitproxy"
                || name == "core.sshcommand"
                || name == "ssh.variant"
                || name.starts_with("protocol.")
                || (name.starts_with("url.")
                    && (name.ends_with(".insteadof") || name.ends_with(".pushinsteadof")))
        }) {
            return Err(checkout_verification(
                checkout,
                &format!(
                    "checkout-controlled Git transport configuration `{}` is not allowed for authenticated parent fetches",
                    name.trim()
                ),
            ));
        }
        Ok(())
    }

    async fn reject_checkout_controlled_process_filters(
        &self,
        checkout: &Path,
    ) -> Result<(), WorkspaceError> {
        let names = self.checkout_controlled_config_names(checkout).await?;
        if let Some(name) = names.iter().find(|name| {
            let name = name.trim().to_ascii_lowercase();
            name.starts_with("filter.")
                || name == "core.fsmonitor"
                || name == "core.hookspath"
                || name.starts_with("includeif.")
        }) {
            return Err(checkout_verification(
                checkout,
                &format!(
                    "checkout-controlled Git process configuration or conditional include `{}` is not allowed for parent worktree creation or verification",
                    name.trim()
                ),
            ));
        }
        Ok(())
    }

    async fn checkout_controlled_config_names(
        &self,
        checkout: &Path,
    ) -> Result<Vec<String>, WorkspaceError> {
        let local_names = self
            .git(
                checkout,
                &["config", "--local", "--includes", "--name-only", "--list"],
            )
            .await?;
        let worktree_config_enabled = if local_names.lines().any(|name| {
            name.trim()
                .eq_ignore_ascii_case("extensions.worktreeConfig")
        }) {
            matches!(
                self.git(
                    checkout,
                    &[
                        "config",
                        "--local",
                        "--includes",
                        "--bool",
                        "--get",
                        "extensions.worktreeConfig",
                    ],
                )
                .await?
                .as_str(),
                "true"
            )
        } else {
            false
        };
        let mut names = local_names.lines().map(str::to_owned).collect::<Vec<_>>();
        if worktree_config_enabled {
            let worktree_config_path = self
                .git(checkout, &["rev-parse", "--git-path", "config.worktree"])
                .await?;
            let worktree_config_path = PathBuf::from(worktree_config_path);
            let worktree_config_path = if worktree_config_path.is_absolute() {
                worktree_config_path
            } else {
                checkout.join(worktree_config_path)
            };
            if path_exists(&worktree_config_path).await? {
                names.extend(
                    self.git(
                        checkout,
                        &[
                            "config",
                            "--worktree",
                            "--includes",
                            "--name-only",
                            "--list",
                        ],
                    )
                    .await?
                    .lines()
                    .map(str::to_owned),
                );
            }
        }
        Ok(names)
    }

    /// Fetch into a private, never checked out object store. No issue
    /// workspace, operator ref, hook or worktree config is used for transport.
    pub(crate) async fn fetch_code_target(
        &self,
        mirror: &Path,
        source: &Path,
        repo_id: &str,
        branch: &str,
    ) -> Result<String, &'static str> {
        const FETCH: &str = "Cannot verify target. Check repository access, network and branch.";
        let repository = self.checkout_repositories.get(repo_id);
        let remote = if let Some(repository) = repository {
            if repository.target_branch != branch {
                return Err("Target branch does not match repository routing.");
            }
            repository.remote.clone()
        } else if self.checkout_repositories.is_empty() {
            self.git(
                source,
                &[
                    "config",
                    "--local",
                    "--no-includes",
                    "--get-all",
                    "remote.origin.url",
                ],
            )
            .await
            .map_err(|_| "Configure a readable origin to verify the target.")?
        } else {
            return Err("Repository has no checkout credential route.");
        };
        if remote.is_empty()
            || remote.starts_with('-')
            || remote.chars().any(char::is_control)
            || remote_contains_credentials(&remote)
            || remote.contains("::")
            || remote.contains(['?', '#'])
        {
            return Err("Configure one credential-free repository remote.");
        }
        // Git resolves a checkout's relative origin from the worktree top
        // level, even when the configured source is a nested directory.
        let remote = if repository.is_none() && relative_git_remote(&remote) {
            let top = self
                .git(source, &["rev-parse", "--show-toplevel"])
                .await
                .map_err(|_| "Cannot resolve the checkout root for the relative origin.")?;
            Path::new(&top)
                .join(remote)
                .into_os_string()
                .into_string()
                .map_err(|_| "Cannot resolve the relative origin path.")?
        } else {
            remote
        };
        if !mirror.join(".git").exists() {
            self.git_with_isolated_hooks_and_global_config(
                mirror,
                &["init", "--quiet", "--template="],
            )
            .await
            .map_err(|_| "Cannot initialize private Code Graph object store.")?;
        }
        let reference = format!("refs/remotes/origin/{branch}");
        let spec = format!("+refs/heads/{branch}:{reference}");
        let args = [
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "protocol.file.allow=always",
            "-c",
            "fetch.fsckObjects=true",
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--no-recurse-submodules",
            "--no-auto-maintenance",
            "--depth=1",
            "--",
            &remote,
            &spec,
        ];
        let result = if let Some(repository) = repository {
            self.authenticated_git(mirror, repository, &args, true)
                .await
        } else {
            self.git_command(mirror, &args, true).await
        };
        result.map_err(|error| code_fetch_diagnostic(&error.to_string()))?;
        self.git(
            mirror,
            &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
        )
        .await
        .map_err(|_| FETCH)
    }

    async fn run_authenticated_git(
        &self,
        checkout: &Path,
        repository: &CheckoutRepository,
        args: &[&str],
    ) -> Result<String, WorkspaceError> {
        self.authenticated_git(checkout, repository, args, false)
            .await
    }

    async fn authenticated_git(
        &self,
        checkout: &Path,
        repository: &CheckoutRepository,
        args: &[&str],
        private_mirror: bool,
    ) -> Result<String, WorkspaceError> {
        let environment_credential = repository.credential_kind == "environment";
        let ssh_agent_credential = repository.credential_kind == "ssh-agent";
        let environment_credential_value = environment_credential
            .then_some(repository.credential_env.as_deref())
            .flatten()
            .and_then(std::env::var_os)
            .map(|value| value.to_string_lossy().into_owned());
        if (environment_credential && environment_credential_value.is_none())
            || (ssh_agent_credential && !ssh_agent_socket_is_usable())
            || (!environment_credential && !ssh_agent_credential)
        {
            return Err(WorkspaceError::CheckoutOperation {
                operation: "resolve repository credential provider".to_owned(),
                path: checkout.to_path_buf(),
                detail: if ssh_agent_credential {
                    "SSH_AUTH_SOCK is unset or does not point to a usable SSH agent socket"
                        .to_owned()
                } else {
                    "repository credential provider is unavailable".to_owned()
                },
            });
        }

        let askpass_path = if environment_credential {
            let metadata_directory = checkout.join(".opensymphony");
            fs::create_dir_all(&metadata_directory)
                .await
                .map_err(|source| WorkspaceError::CheckoutOperation {
                    operation: "prepare Git credential helper".to_owned(),
                    path: metadata_directory.clone(),
                    detail: source.to_string(),
                })?;
            let path = metadata_directory.join(format!("askpass-{}", Uuid::new_v4().simple()));
            fs::write(
                &path,
                b"#!/bin/sh\ncase \"$1\" in\n  *Username*) printf '%s\\n' \"$OPENSYMPHONY_CHECKOUT_USERNAME\" ;;\n  *) printf '%s\\n' \"$OPENSYMPHONY_CHECKOUT_CREDENTIAL\" ;;\nesac\n",
            )
            .await
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "prepare Git credential helper".to_owned(),
                path: path.clone(),
                detail: source.to_string(),
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
                    .await
                    .map_err(|source| WorkspaceError::CheckoutOperation {
                        operation: "prepare Git credential helper".to_owned(),
                        path: path.clone(),
                        detail: source.to_string(),
                    })?;
            }
            Some(path)
        } else {
            None
        };

        let hooks_directory = tempfile::Builder::new()
            .prefix("opensymphony-empty-git-hooks-")
            .tempdir()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "isolate Git hooks".to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(hooks_directory.path());
        let mut command = Command::new(git_program());
        command
            .arg("-c")
            .arg("credential.helper=")
            .arg("-c")
            .arg("core.fsmonitor=")
            .arg("-c")
            .arg(hooks_config)
            .arg("-C")
            .arg(checkout)
            .args(args);
        for variable in &self.checkout_credential_envs {
            command.env_remove(variable);
        }
        sanitize_git_environment(&mut command);
        command
            .env_remove("OPENSYMPHONY_CHECKOUT_CREDENTIAL")
            .env_remove("GIT_SSH_COMMAND")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
            .env("GIT_NO_REPLACE_OBJECTS", "1");
        if private_mirror {
            command
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env(
                    "GIT_CONFIG_GLOBAL",
                    hooks_directory.path().join("empty.config"),
                )
                .env_remove("GIT_CONFIG_PARAMETERS")
                .env_remove("GIT_CONFIG_COUNT");
        }
        if ssh_agent_credential {
            let value = std::env::var_os(SSH_AUTH_SOCK_ENV)
                .expect("usable SSH agent socket was validated above");
            command.env(SSH_AUTH_SOCK_ENV, &value).env(
                "GIT_SSH_COMMAND",
                format!(
                    "ssh -o IdentityAgent={}",
                    shell_single_quote(&value.to_string_lossy())
                ),
            );
        }
        if let Some(value) = environment_credential_value.as_deref() {
            command.env("OPENSYMPHONY_CHECKOUT_CREDENTIAL", value);
        }
        command.env(
            "OPENSYMPHONY_CHECKOUT_USERNAME",
            git_askpass_username(&repository.provider),
        );
        if let Some(path) = askpass_path.as_ref() {
            command
                .env("GIT_ASKPASS", path)
                .env("GIT_TERMINAL_PROMPT", "0");
        }
        configure_process_group(&mut command);
        command.kill_on_drop(true);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(source) => {
                if let Some(path) = askpass_path.as_ref() {
                    let _ = fs::remove_file(path).await;
                }
                return Err(WorkspaceError::CheckoutOperation {
                    operation: args.first().copied().unwrap_or("git").to_owned(),
                    path: checkout.to_path_buf(),
                    detail: source.to_string(),
                });
            }
        };
        let process_id = child.id();
        #[cfg(unix)]
        let mut process_group_guard = ProcessGroupGuard::new(process_id);
        let stdout_task = tokio::spawn(read_child_pipe(child.stdout.take()));
        let stderr_task = tokio::spawn(read_child_pipe(child.stderr.take()));
        let status = match timeout(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT, child.wait()).await {
            Ok(Ok(status)) => status,
            Ok(Err(source)) => {
                let terminate = terminate_process_tree(&mut child, process_id).await;
                let _ = child.wait().await;
                #[cfg(unix)]
                process_group_guard.disarm();
                let _ = join_child_pipe(stdout_task).await;
                let _ = join_child_pipe(stderr_task).await;
                if let Some(path) = askpass_path.as_ref() {
                    let _ = fs::remove_file(path).await;
                }
                if let Err(error) = terminate {
                    return Err(WorkspaceError::CheckoutOperation {
                        operation: "terminate authenticated Git process tree".to_owned(),
                        path: checkout.to_path_buf(),
                        detail: error.to_string(),
                    });
                }
                return Err(WorkspaceError::CheckoutOperation {
                    operation: args.first().copied().unwrap_or("git").to_owned(),
                    path: checkout.to_path_buf(),
                    detail: source.to_string(),
                });
            }
            Err(_) => {
                let terminate = terminate_process_tree(&mut child, process_id).await;
                let _ = child.wait().await;
                #[cfg(unix)]
                process_group_guard.disarm();
                let _ = join_child_pipe(stdout_task).await;
                let _ = join_child_pipe(stderr_task).await;
                if let Some(path) = askpass_path.as_ref() {
                    let _ = fs::remove_file(path).await;
                }
                if let Err(error) = terminate {
                    return Err(WorkspaceError::CheckoutOperation {
                        operation: "terminate authenticated Git process tree".to_owned(),
                        path: checkout.to_path_buf(),
                        detail: error.to_string(),
                    });
                }
                return Err(WorkspaceError::CheckoutOperation {
                    operation: args.first().copied().unwrap_or("git").to_owned(),
                    path: checkout.to_path_buf(),
                    detail: format!(
                        "operation timed out after {:?}",
                        RETAINED_CHECKOUT_VERIFICATION_TIMEOUT
                    ),
                });
            }
        };
        #[cfg(unix)]
        process_group_guard.disarm();
        let stdout = join_child_pipe(stdout_task).await.map_err(|source| {
            WorkspaceError::CheckoutOperation {
                operation: args.first().copied().unwrap_or("git").to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            }
        })?;
        let stderr = join_child_pipe(stderr_task).await.map_err(|source| {
            WorkspaceError::CheckoutOperation {
                operation: args.first().copied().unwrap_or("git").to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            }
        })?;
        if let Some(path) = askpass_path.as_ref() {
            let _ = fs::remove_file(path).await;
        }
        if status.success() {
            return Ok(String::from_utf8_lossy(&stdout).trim().to_owned());
        }
        let mut detail = redact_runtime_diagnostic(&String::from_utf8_lossy(&stderr));
        if let Some(value) = environment_credential_value.as_deref() {
            detail = detail.replace(value, "<redacted>");
        }
        Err(WorkspaceError::CheckoutOperation {
            operation: args.first().copied().unwrap_or("git").to_owned(),
            path: checkout.to_path_buf(),
            detail,
        })
    }

    async fn verify_parent_integration_checkout(
        &self,
        parent: &WorkspaceHandle,
        record: &ParentIntegrationCheckout,
        source: &WorkspaceHandle,
        allow_worker_changes: bool,
    ) -> Result<(), WorkspaceError> {
        let integration = resolve_path_within_root(parent.workspace_path(), &record.relative_path)?;
        let repositories = parent.workspace_path().join("repositories");
        self.reject_symlinked_path_components(parent.workspace_path(), Path::new("repositories"))
            .await?;
        let canonical_parent = self.canonicalize_path(parent.workspace_path()).await?;
        let canonical_repositories = self.canonicalize_path(&repositories).await?;
        ensure_descendant(&canonical_parent, &canonical_repositories)?;
        let canonical_integration = self.canonicalize_path(&integration).await?;
        ensure_descendant(&canonical_repositories, &canonical_integration)?;
        if integration.file_name().and_then(|name| name.to_str())
            != Some(record.checkout_handle.as_str())
        {
            return Err(checkout_verification(
                &integration,
                "integration checkout path does not match its opaque handle",
            ));
        }
        self.reject_checkout_controlled_process_filters(&integration)
            .await?;
        let layout = self
            .git(
                &integration,
                &["rev-parse", "--show-toplevel", "--git-common-dir", "HEAD"],
            )
            .await?;
        let [worktree_root, common, head] = rev_parse_lines(&layout).ok_or_else(|| {
            checkout_verification(
                &integration,
                "integration checkout Git root is inconsistent",
            )
        })?;
        if self.canonicalize_path(Path::new(worktree_root)).await? != canonical_integration {
            return Err(checkout_verification(
                &integration,
                "integration checkout Git root is inconsistent",
            ));
        }
        let common = PathBuf::from(common);
        let common = if common.is_absolute() {
            common
        } else {
            integration.join(common)
        };
        let source_common = self
            .git(source.workspace_path(), &["rev-parse", "--git-common-dir"])
            .await?;
        let source_common = PathBuf::from(source_common);
        let source_common = if source_common.is_absolute() {
            source_common
        } else {
            source.workspace_path().join(source_common)
        };
        if self.canonicalize_path(&common).await? != self.canonicalize_path(&source_common).await? {
            return Err(checkout_verification(
                &integration,
                "integration checkout does not share retained child Git storage",
            ));
        }
        for required in &record.required_merge_commits {
            if !self
                .git_is_ancestor(
                    &integration,
                    &[
                        "merge-base",
                        "--is-ancestor",
                        required,
                        &record.target_commit,
                    ],
                )
                .await?
            {
                return Err(checkout_verification(
                    &integration,
                    &format!(
                        "provider merge result {required} is not reachable from the pinned target commit"
                    ),
                ));
            }
        }
        if (!allow_worker_changes && head != record.target_commit)
            || (allow_worker_changes
                && !self
                    .git_is_ancestor(
                        &integration,
                        &["merge-base", "--is-ancestor", &record.target_commit, head],
                    )
                    .await?)
        {
            return Err(checkout_verification(
                &integration,
                "integration checkout does not retain its recorded target commit",
            ));
        }
        if !allow_worker_changes
            && !self
                .git(
                    &integration,
                    &["status", "--porcelain", "--untracked-files=all"],
                )
                .await?
                .is_empty()
        {
            return Err(checkout_verification(
                &integration,
                "integration checkout is dirty",
            ));
        }
        let repository = self
            .checkout_repositories
            .get(&record.repository_id)
            .ok_or_else(|| {
                checkout_verification(&integration, "repository policy is unavailable")
            })?;
        let expected = SafeRemoteFingerprint::from_remote(
            &repository.provider,
            repository.provider_id.as_deref(),
            &repository.remote,
        )
        .map_err(|error| checkout_verification(&integration, &error.to_string()))?;
        let expected_locator = SafeRemoteFingerprint::from_remote(
            &repository.provider,
            None,
            &repository.remote_locator,
        )
        .map_err(|error| checkout_verification(&integration, &error.to_string()))?;
        for (kind, args) in [
            ("fetch", ["remote", "get-url", "--all", "origin"].as_slice()),
            (
                "push",
                ["remote", "get-url", "--all", "--push", "origin"].as_slice(),
            ),
        ] {
            let remotes = self.git(&integration, args).await.map_err(|_| {
                checkout_verification(
                    &integration,
                    &format!("origin {kind} remote is unavailable"),
                )
            })?;
            let mut found = false;
            for remote in remotes
                .lines()
                .map(str::trim)
                .filter(|remote| !remote.is_empty())
            {
                found = true;
                if remote_contains_credentials(remote) {
                    return Err(checkout_verification(
                        &integration,
                        "observed remote contains credentials",
                    ));
                }
                let actual = SafeRemoteFingerprint::from_remote(
                    &repository.provider,
                    repository.provider_id.as_deref(),
                    remote,
                )
                .map_err(|error| checkout_verification(&integration, &error.to_string()))?;
                let actual_locator =
                    SafeRemoteFingerprint::from_remote(&repository.provider, None, remote)
                        .map_err(|error| checkout_verification(&integration, &error.to_string()))?;
                if actual != expected
                    || actual.as_str() != record.safe_remote_fingerprint
                    || actual_locator != expected_locator
                {
                    return Err(checkout_verification(
                        &integration,
                        "origin remote fingerprint mismatch",
                    ));
                }
            }
            if !found {
                return Err(checkout_verification(
                    &integration,
                    &format!("origin {kind} remote is unavailable"),
                ));
            }
        }
        if record.review_profile != repository.review_profile
            || record.review_provider != repository.review_provider
            || record.review_policy_generation != repository.review_policy_generation
            || record.required_checks != repository.required_checks
            || record.required_review != repository.required_review
            || record.merge_method != repository.merge_method
        {
            return Err(checkout_verification(
                &integration,
                "repository review policy does not match the parent checkout map",
            ));
        }
        if !allow_worker_changes {
            let instruction = self
                .load_instruction_provenance(&integration, repository, &record.target_commit)
                .await?;
            if instruction != record.instruction {
                return Err(checkout_verification(
                    &integration,
                    "repository instruction provenance does not match the parent checkout map",
                ));
            }
        }
        Ok(())
    }

    async fn validate_parent_retained_checkouts(
        &self,
        record: &ParentIntegrationCheckout,
    ) -> Result<WorkspaceHandle, WorkspaceError> {
        let mut source = None;
        for retained in &record.retained_checkouts {
            let deadline = checkout_deadline(Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT));
            let child = self
                .find_retained_checkout(
                    &record.repository_id,
                    &retained.checkout_generation,
                    Some(&retained.issue_id),
                )
                .await?;
            checkout_operation_with_timeout(
                checkout_time_remaining(deadline),
                child.workspace_path(),
                "validate retained child process configuration",
                self.reject_checkout_controlled_process_filters(child.workspace_path()),
            )
            .await?;
            let (_, facts) = self
                .verify_checkout_facts_with_worker_changes_timeout(&child, true, true, deadline)
                .await?;
            if !facts.clean {
                return Err(checkout_verification(
                    child.workspace_path(),
                    "retained child checkout is dirty",
                ));
            }
            if facts.head != retained.child_head || facts.branch != retained.child_branch {
                return Err(checkout_verification(
                    child.workspace_path(),
                    "retained child evidence no longer matches the pinned parent map",
                ));
            }
            if retained.checkout_generation == record.storage_source_generation {
                source = Some(child);
            }
        }
        source.ok_or_else(|| {
            checkout_verification(
                &self.config.root,
                "parent checkout map has no retained storage source",
            )
        })
    }

    async fn rollback_parent_preparation(&self, root: &Path) {
        let repositories = root.join("repositories");
        if let Ok(mut entries) = fs::read_dir(&repositories).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let integration = entry.path();
                if entry
                    .file_type()
                    .await
                    .is_ok_and(|file_type| file_type.is_dir() && !file_type.is_symlink())
                    && let Some(integration_text) = integration.to_str()
                {
                    let _ = checkout_operation_with_timeout(
                        Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT),
                        &integration,
                        "roll back parent integration worktree",
                        self.git(
                            &integration,
                            &["worktree", "remove", "--force", integration_text],
                        ),
                    )
                    .await;
                }
            }
        }
        if let Err(error) = fs::remove_dir_all(root).await
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(
                path = %root.display(),
                %error,
                "failed to roll back incomplete parent execution root"
            );
        }
    }

    pub async fn ensure(
        &self,
        issue: &IssueDescriptor,
    ) -> Result<EnsureWorkspaceResult, WorkspaceError> {
        self.ensure_with_run_id(issue, None).await
    }

    pub async fn ensure_with_checkout_timeout(
        &self,
        issue: &IssueDescriptor,
        checkout_timeout: Duration,
    ) -> Result<EnsureWorkspaceResult, WorkspaceError> {
        if !self.legacy_single_routing
            && let Some(binding) = issue
                .repository_binding
                .as_ref()
                .and_then(crate::opensymphony_domain::RepositoryBindingOutcome::resolved_binding)
        {
            let repository = self.checkout_repository_for_binding(binding)?;
            return self
                .ensure_verified_checkout_for_run(
                    issue,
                    binding,
                    repository,
                    None,
                    Some(checkout_timeout),
                )
                .await;
        }

        self.ensure(issue).await
    }

    pub async fn ensure_with_run_id(
        &self,
        issue: &IssueDescriptor,
        run_id: Option<&str>,
    ) -> Result<EnsureWorkspaceResult, WorkspaceError> {
        if !self.legacy_single_routing
            && let Some(binding) = issue
                .repository_binding
                .as_ref()
                .and_then(crate::opensymphony_domain::RepositoryBindingOutcome::resolved_binding)
        {
            let repository = self.checkout_repository_for_binding(binding)?;
            return self
                .ensure_verified_checkout_for_run(issue, binding, repository, run_id, None)
                .await;
        }

        self.create_directory(&self.config.root).await?;
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let workspace_key = sanitize_workspace_key(&issue.identifier)?;
        let workspace_path = super::workspace_path_for_root(&canonical_root, &issue.identifier)?;

        self.reject_symlinked_workspace_root(&workspace_path)
            .await?;
        self.create_directory(&workspace_path).await?;
        self.reject_symlinked_workspace_root(&workspace_path)
            .await?;
        let canonical_workspace = self.canonicalize_path(&workspace_path).await?;
        ensure_descendant(&canonical_root, &canonical_workspace)?;

        let handle = WorkspaceHandle::new(
            issue.issue_id.clone(),
            issue.identifier.clone(),
            workspace_key,
            canonical_workspace,
        );
        let existing_state = self.inspect_workspace_state(issue, &handle).await?;
        if let ExistingWorkspaceState::Conflict(claim) = &existing_state {
            return Err(WorkspaceError::WorkspaceOwnershipConflict {
                details: Box::new(WorkspaceOwnershipConflictDetails {
                    workspace: handle.workspace_path().to_path_buf(),
                    workspace_key: handle.workspace_key().to_string(),
                    existing_issue_id: claim.issue_id.clone(),
                    existing_identifier: claim.identifier.clone(),
                    requested_issue_id: issue.issue_id.clone(),
                    requested_identifier: issue.identifier.clone(),
                }),
            });
        }

        if matches!(
            &existing_state,
            ExistingWorkspaceState::Owned | ExistingWorkspaceState::AfterCreateCompleted
        ) {
            let existing_repository = self
                .load_issue_manifest(&handle)
                .await?
                .and_then(|manifest| manifest.repository_binding)
                .and_then(|binding| binding.repository_id().cloned())
                .map(|repository| repository.to_string());
            let historical_repository = self
                .load_run_manifest(&handle)
                .await?
                .and_then(|manifest| manifest.repository_binding)
                .map(|binding| binding.repository_id().to_string());
            let receipt_repository = self
                .load_manifest::<AfterCreateBootstrapReceipt>(
                    &handle,
                    &handle.after_create_receipt_path(),
                )
                .await?
                .and_then(|receipt| receipt.repository_binding)
                .map(|binding| binding.repository_id().to_string());
            let historical_repository = historical_repository.or(receipt_repository);
            let requested_repository = issue
                .repository_binding
                .as_ref()
                .and_then(|binding| binding.repository_id().cloned())
                .map(|repository| repository.to_string());
            let configured_legacy_repository =
                self.legacy_repository.as_ref().map(ToString::to_string);
            let legacy_repository_mismatch = configured_legacy_repository
                .as_ref()
                .is_some_and(|configured| Some(configured) != requested_repository.as_ref());
            if existing_repository != requested_repository
                && requested_repository.is_some()
                && (existing_repository.is_some()
                    || historical_repository != requested_repository
                    || legacy_repository_mismatch)
            {
                return Err(WorkspaceError::RepositoryBindingMismatch {
                    workspace: handle.workspace_path().to_path_buf(),
                    existing_repository,
                    requested_repository,
                });
            }
        }

        let created = matches!(
            existing_state,
            ExistingWorkspaceState::Missing | ExistingWorkspaceState::ForeignArtifact
        );
        let after_create = if created {
            match self.execute_hook(HookKind::AfterCreate, &handle).await {
                Ok(record) => {
                    if record.is_some() {
                        self.write_after_create_receipt(issue, &handle).await?;
                    }
                    record
                }
                Err(failure) => return Err(failure.error),
            }
        } else {
            None
        };
        self.bootstrap_workspace_layout(&handle).await?;
        let issue_manifest = self.upsert_issue_manifest(issue, &handle).await?;
        if created {
            self.remove_cleanup_tombstone(&handle, &format!("workspace:{}", issue.issue_id))
                .await?;
        }

        Ok(EnsureWorkspaceResult {
            handle,
            issue_manifest,
            created,
            after_create,
        })
    }

    fn checkout_repository_for_binding(
        &self,
        binding: &RepositoryBinding,
    ) -> Result<&CheckoutRepository, WorkspaceError> {
        self.checkout_repositories
            .get(binding.repository_id().as_str())
            .ok_or_else(|| {
                checkout_verification(
                    &self.config.root,
                    "resolved repository binding has no configured checkout policy",
                )
            })
    }

    /// Create or reuse one immutable, verified checkout for a bound issue.
    pub async fn ensure_verified_checkout(
        &self,
        issue: &IssueDescriptor,
        binding: &RepositoryBinding,
        repository: &CheckoutRepository,
    ) -> Result<EnsureWorkspaceResult, WorkspaceError> {
        self.ensure_verified_checkout_for_run(issue, binding, repository, None, None)
            .await
    }

    async fn ensure_verified_checkout_for_run(
        &self,
        issue: &IssueDescriptor,
        binding: &RepositoryBinding,
        repository: &CheckoutRepository,
        run_id: Option<&str>,
        checkout_timeout: Option<Duration>,
    ) -> Result<EnsureWorkspaceResult, WorkspaceError> {
        let mut checkout_deadline = checkout_deadline(checkout_timeout);
        self.create_directory(&self.config.root).await?;
        let workspace_key = checkout_workspace_key(
            &issue.identifier,
            &issue.issue_id,
            binding.repository_id().as_str(),
        )?;

        let compatible = checkout_operation_with_timeout(
            checkout_time_remaining(checkout_deadline),
            &self.config.root,
            "scan retained checkout generations",
            self.find_compatible_checkout(issue, binding, checkout_deadline),
        )
        .await?;
        if let Some(existing) = compatible {
            if let Some(run_id) = run_id {
                self.update_checkout_run_id(&existing.handle, run_id)
                    .await?;
            }
            return Ok(existing);
        }

        let generation = Uuid::new_v4().simple().to_string();
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let published_path = published_checkout_path(&canonical_root, &workspace_key, &generation);
        let staging_root = canonical_root.join(".opensymphony-staging");
        self.reject_symlinked_workspace_root(&staging_root).await?;
        self.create_directory(&staging_root).await?;
        let canonical_staging_root = self.canonicalize_path(&staging_root).await?;
        ensure_descendant(
            &self.canonicalize_path(&self.config.root).await?,
            &canonical_staging_root,
        )?;
        let staging_path = staging_root.join(format!("{workspace_key}--{generation}"));
        self.reject_symlinked_workspace_root(&staging_path).await?;
        let staging_intent_path = staging_intent_marker_path(&staging_root, &staging_path);
        let staging_intent = StagingIntentMarker {
            schema_version: 1,
            generation: generation.clone(),
            workspace_key: workspace_key.clone(),
            staging_path: staging_path.clone(),
            published_path: Some(published_path.clone()),
        };
        let staging_intent_payload =
            serde_json::to_vec_pretty(&staging_intent).map_err(|source| {
                WorkspaceError::EncodeManifest {
                    path: staging_intent_path.clone(),
                    source,
                }
            })?;
        fs::write(&staging_intent_path, staging_intent_payload)
            .await
            .map_err(|source| WorkspaceError::WriteManifest {
                path: staging_intent_path.clone(),
                source,
            })?;
        let mut staging_cleanup = StagingCleanupGuard::new(staging_path.clone());
        staging_cleanup.register(staging_intent_path);
        let clone_result = self
            .run_git_clone(
                repository,
                &staging_path,
                &mut staging_cleanup,
                checkout_time_remaining(checkout_deadline),
            )
            .await;
        if clone_result.is_err() {
            let _ = fs::remove_dir_all(&staging_path).await;
        }
        clone_result?;

        let facts = match checkout_operation_with_timeout(
            checkout_time_remaining(checkout_deadline),
            &staging_path,
            "verify acquired checkout",
            self.verify_git_checkout(&staging_path, binding, repository, true, true, false),
        )
        .await
        {
            Ok(facts) => facts,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging_path).await;
                return Err(error);
            }
        };
        let instruction = match checkout_operation_with_timeout(
            checkout_time_remaining(checkout_deadline),
            &staging_path,
            "discover checkout instructions",
            self.load_instruction_provenance(&staging_path, repository, &facts.head),
        )
        .await
        {
            Ok(instruction) => instruction,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging_path).await;
                return Err(error);
            }
        };
        if let Err(error) = checkout_operation_with_timeout(
            checkout_time_remaining(checkout_deadline),
            &staging_path,
            "prepare checkout metadata",
            self.exclude_metadata_from_git(&staging_path),
        )
        .await
        {
            let _ = fs::remove_dir_all(&staging_path).await;
            return Err(error);
        }

        let staging_path = match self.canonicalize_path(&staging_path).await {
            Ok(path) => path,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging_path).await;
                return Err(error);
            }
        };
        let staging_workspace = WorkspaceHandle::new(
            issue.issue_id.clone(),
            issue.identifier.clone(),
            workspace_key,
            staging_path,
        )
        .with_checkout_generation(generation.clone());

        fs::rename(staging_workspace.workspace_path(), &published_path)
            .await
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "publish checkout generation before after_create".to_owned(),
                path: published_path.clone(),
                detail: source.to_string(),
            })?;
        staging_cleanup.register(published_path.clone());
        let workspace = WorkspaceHandle::new(
            issue.issue_id.clone(),
            issue.identifier.clone(),
            staging_workspace.workspace_key().to_owned(),
            self.canonicalize_path(&published_path).await?,
        )
        .with_checkout_generation(generation.clone());
        let after_create_started = Instant::now();
        let after_create = match self.execute_hook(HookKind::AfterCreate, &workspace).await {
            Ok(record) => record,
            Err(failure) => {
                let _ = fs::remove_dir_all(workspace.workspace_path()).await;
                return Err(failure.error);
            }
        };
        if let Some(deadline) = checkout_deadline.as_mut() {
            *deadline += after_create_started.elapsed();
        }
        if after_create.is_some()
            && let Err(error) = self.write_after_create_receipt(issue, &workspace).await
        {
            let _ = fs::remove_dir_all(workspace.workspace_path()).await;
            return Err(error);
        }
        if after_create.is_some() {
            // The receipt is the durable ownership handoff for a completed
            // hook. Preserve its generation if the outer launch future is
            // cancelled before the remaining verification finishes.
            staging_cleanup.disarm();
        }
        if let Err(error) = checkout_operation_with_timeout(
            checkout_time_remaining(checkout_deadline),
            workspace.workspace_path(),
            "verify checkout after creation hook",
            self.verify_git_checkout(
                workspace.workspace_path(),
                binding,
                repository,
                true,
                true,
                false,
            ),
        )
        .await
        {
            self.handle_receipt_owned_checkout_failure(&workspace, &error)
                .await;
            return Err(error);
        }
        if let Err(error) = self.bootstrap_workspace_layout(&workspace).await {
            self.handle_receipt_owned_checkout_failure(&workspace, &error)
                .await;
            return Err(error);
        }

        let now = Utc::now();
        let checkout_manifest = CheckoutManifest {
            schema_version: 1,
            generation: generation.clone(),
            issue_id: issue.issue_id.clone(),
            identifier: issue.identifier.clone(),
            run_id: run_id.unwrap_or(&issue.issue_id).to_owned(),
            sanitized_workspace_key: workspace.workspace_key().to_owned(),
            workspace_path: workspace.workspace_path().to_path_buf(),
            repository_binding: binding.clone(),
            policy_generation: repository.policy_generation.clone(),
            review_profile: repository.review_profile.clone(),
            review_provider: repository.review_provider.clone(),
            review_policy_generation: repository.review_policy_generation.clone(),
            remote_fingerprint: binding
                .repository
                .safe_remote_fingerprint
                .as_str()
                .to_owned(),
            target_branch: facts.branch.clone(),
            target_commit: facts.head.clone(),
            current_branch: facts.branch,
            head: facts.head,
            shallow: facts.shallow,
            clean: facts.clean,
            instruction,
            created_at: now,
            verified_at: now,
            quarantined: false,
            quarantine_reason: None,
        };
        if let Err(error) = self
            .write_manifest_atomically(
                &workspace,
                &workspace.checkout_manifest_path(),
                &checkout_manifest,
            )
            .await
        {
            self.handle_receipt_owned_checkout_failure(&workspace, &error)
                .await;
            return Err(error);
        }
        let issue_manifest = match self.upsert_issue_manifest(issue, &workspace).await {
            Ok(manifest) => manifest,
            Err(error) => {
                self.handle_receipt_owned_checkout_failure(&workspace, &error)
                    .await;
                return Err(error);
            }
        };
        if let Err(error) = checkout_operation_with_timeout(
            checkout_time_remaining(checkout_deadline),
            workspace.workspace_path(),
            "verify published checkout",
            self.verify_checkout(&workspace),
        )
        .await
        {
            self.handle_receipt_owned_checkout_failure(&workspace, &error)
                .await;
            return Err(error);
        }
        staging_cleanup.disarm();

        Ok(EnsureWorkspaceResult {
            handle: workspace,
            issue_manifest,
            created: true,
            after_create,
        })
    }

    pub async fn verify_checkout(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<CheckoutManifest, WorkspaceError> {
        self.verify_checkout_with_worker_changes(workspace, false)
            .await
    }

    pub async fn verify_runtime_envelope(
        &self,
        workspace: &WorkspaceHandle,
        expected: &TerminalRuntimeEnvelope,
    ) -> Result<CheckoutManifest, WorkspaceError> {
        self.verify_runtime_envelope_with_worker_changes(workspace, expected, false)
            .await
    }

    pub async fn verify_runtime_envelope_for_retry(
        &self,
        workspace: &WorkspaceHandle,
        expected: &TerminalRuntimeEnvelope,
    ) -> Result<CheckoutManifest, WorkspaceError> {
        let deadline = checkout_deadline(Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT));
        let manifest = self
            .verify_checkout_with_worker_changes_timeout(workspace, true, false, deadline)
            .await?;
        if manifest.repository_binding != expected.repository_binding
            || manifest.policy_generation != expected.policy_generation
            || manifest.review_profile != expected.review_profile
            || manifest.review_provider != expected.review_provider
            || manifest.review_policy_generation != expected.review_policy_generation
            || manifest.generation != expected.checkout_generation
            || workspace.workspace_path() != expected.checkout_path
            || manifest.target_branch != expected.target_branch
            || manifest.target_commit != expected.target_commit
            || manifest.instruction != expected.instruction
        {
            return Err(WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: manifest.generation,
                reason: "runtime envelope does not match the verified checkout".to_owned(),
            });
        }
        Ok(manifest)
    }

    async fn verify_runtime_envelope_with_worker_changes(
        &self,
        workspace: &WorkspaceHandle,
        expected: &TerminalRuntimeEnvelope,
        allow_worker_changes: bool,
    ) -> Result<CheckoutManifest, WorkspaceError> {
        let manifest = self
            .verify_checkout_with_worker_changes(workspace, allow_worker_changes)
            .await?;
        if manifest.repository_binding != expected.repository_binding
            || manifest.policy_generation != expected.policy_generation
            || manifest.review_profile != expected.review_profile
            || manifest.review_provider != expected.review_provider
            || manifest.review_policy_generation != expected.review_policy_generation
            || manifest.generation != expected.checkout_generation
            || workspace.workspace_path() != expected.checkout_path
            || manifest.target_branch != expected.target_branch
            || manifest.target_commit != expected.target_commit
            || manifest.instruction != expected.instruction
        {
            return Err(WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: manifest.generation,
                reason: "runtime envelope does not match the verified checkout".to_owned(),
            });
        }
        Ok(manifest)
    }

    async fn verify_checkout_with_worker_changes(
        &self,
        workspace: &WorkspaceHandle,
        allow_worker_changes: bool,
    ) -> Result<CheckoutManifest, WorkspaceError> {
        self.verify_checkout_with_worker_changes_timeout(
            workspace,
            allow_worker_changes,
            false,
            None,
        )
        .await
    }

    async fn verify_checkout_with_worker_changes_timeout(
        &self,
        workspace: &WorkspaceHandle,
        allow_worker_changes: bool,
        allow_shallow: bool,
        checkout_deadline: Option<Instant>,
    ) -> Result<CheckoutManifest, WorkspaceError> {
        self.verify_checkout_facts_with_worker_changes_timeout(
            workspace,
            allow_worker_changes,
            allow_shallow,
            checkout_deadline,
        )
        .await
        .map(|(manifest, _)| manifest)
    }

    /// Verifies a retained checkout and also returns the Git state observed
    /// during verification, so callers do not query branch, HEAD, and
    /// cleanliness a second time.
    async fn verify_checkout_facts_with_worker_changes_timeout(
        &self,
        workspace: &WorkspaceHandle,
        allow_worker_changes: bool,
        allow_shallow: bool,
        checkout_deadline: Option<Instant>,
    ) -> Result<(CheckoutManifest, GitFacts), WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        let manifest = self
            .load_manifest::<CheckoutManifest>(workspace, &workspace.checkout_manifest_path())
            .await?
            .ok_or_else(|| WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: workspace
                    .checkout_generation()
                    .unwrap_or("unknown")
                    .to_owned(),
                reason: "generation manifest is missing".to_owned(),
            })?;
        if workspace
            .checkout_generation()
            .is_some_and(|generation| generation != manifest.generation)
        {
            return Err(WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: manifest.generation,
                reason: "workspace handle generation does not match manifest".to_owned(),
            });
        }
        if manifest.quarantined {
            return Err(WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: manifest.generation,
                reason: "checkout generation is already quarantined".to_owned(),
            });
        }
        let repository = self
            .checkout_repositories
            .get(manifest.repository_binding.repository_id().as_str())
            .ok_or_else(|| WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: manifest.generation.clone(),
                reason: "repository policy is unavailable".to_owned(),
            })?;
        let facts = checkout_operation_with_timeout(
            checkout_time_remaining(checkout_deadline),
            workspace.workspace_path(),
            "verify retained checkout",
            self.verify_git_checkout(
                workspace.workspace_path(),
                &manifest.repository_binding,
                repository,
                !allow_worker_changes,
                false,
                allow_shallow,
            ),
        )
        .await?;
        if manifest.schema_version != 1
            || manifest.remote_fingerprint
                != manifest
                    .repository_binding
                    .repository
                    .safe_remote_fingerprint
                    .as_str()
            || manifest.target_branch != repository.target_branch
            || manifest.policy_generation != repository.policy_generation
            || manifest.review_profile != repository.review_profile
            || manifest.review_provider != repository.review_provider
            || manifest.review_policy_generation != repository.review_policy_generation
            || (!allow_worker_changes && manifest.target_branch != manifest.current_branch)
            || manifest.target_commit != manifest.head
        {
            return Err(WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: manifest.generation,
                reason: "checkout manifest provenance is inconsistent".to_owned(),
            });
        }
        let shallow_state_matches =
            facts.shallow == manifest.shallow || (manifest.shallow && !facts.shallow);
        if (!allow_worker_changes && facts.head != manifest.head)
            || (!allow_worker_changes && facts.branch != manifest.current_branch)
            || !shallow_state_matches
            || (!allow_worker_changes && (!facts.clean || manifest.clean != facts.clean))
        {
            return Err(WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: manifest.generation,
                reason: "Git state does not match the recorded generation".to_owned(),
            });
        }
        if allow_worker_changes {
            let is_ancestor = checkout_operation_with_timeout(
                checkout_time_remaining(checkout_deadline),
                workspace.workspace_path(),
                "verify retained checkout ancestry",
                self.git_is_ancestor(
                    workspace.workspace_path(),
                    &[
                        "merge-base",
                        "--is-ancestor",
                        &manifest.target_commit,
                        &facts.head,
                    ],
                ),
            )
            .await?;
            if !is_ancestor {
                return Err(WorkspaceError::CheckoutVerification {
                    path: workspace.workspace_path().to_path_buf(),
                    generation: manifest.generation,
                    reason: "retained checkout HEAD no longer descends from the verified target"
                        .to_owned(),
                });
            }
        }
        let instruction = checkout_operation_with_timeout(
            checkout_time_remaining(checkout_deadline),
            workspace.workspace_path(),
            "verify checkout instructions",
            self.load_instruction_provenance(
                workspace.workspace_path(),
                repository,
                &manifest.head,
            ),
        )
        .await?;
        if instruction != manifest.instruction {
            return Err(WorkspaceError::CheckoutVerification {
                path: workspace.workspace_path().to_path_buf(),
                generation: manifest.generation,
                reason: "instruction provenance does not match the recorded commit".to_owned(),
            });
        }
        Ok((manifest, facts))
    }

    pub async fn read_checkout_instructions(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<Option<String>, WorkspaceError> {
        self.read_checkout_instructions_with_worker_changes(workspace, false)
            .await
    }

    pub async fn verify_checkout_for_retry(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<CheckoutManifest, WorkspaceError> {
        let deadline = checkout_deadline(Some(RETAINED_CHECKOUT_VERIFICATION_TIMEOUT));
        self.verify_checkout_with_worker_changes_timeout(workspace, true, false, deadline)
            .await
    }

    pub async fn checkout_allows_worker_changes(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<bool, WorkspaceError> {
        self.retained_checkout_allows_worker_changes(workspace)
            .await
    }

    pub async fn read_checkout_instructions_for_retry(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<Option<String>, WorkspaceError> {
        self.read_checkout_instructions_with_worker_changes(workspace, true)
            .await
    }

    async fn read_checkout_instructions_with_worker_changes(
        &self,
        workspace: &WorkspaceHandle,
        allow_worker_changes: bool,
    ) -> Result<Option<String>, WorkspaceError> {
        let manifest = self
            .verify_checkout_with_worker_changes(workspace, allow_worker_changes)
            .await?;
        self.read_checkout_instructions_from_manifest(workspace, &manifest)
            .await
    }

    pub async fn read_checkout_instructions_from_manifest(
        &self,
        workspace: &WorkspaceHandle,
        manifest: &CheckoutManifest,
    ) -> Result<Option<String>, WorkspaceError> {
        if manifest.instruction.path.as_os_str().is_empty() {
            return Ok(None);
        }
        let path =
            resolve_path_within_root(workspace.workspace_path(), &manifest.instruction.path)?;
        let path = self.validate_workspace_owned_path(workspace, &path).await?;
        let mut total_bytes = 0;
        let (_, bytes) = read_bounded_instruction_file(&path, &mut total_bytes, true).await?;
        let content = if is_workflow_instruction_path(&manifest.instruction.path) {
            workflow_body(&bytes)
        } else {
            bytes
        };
        Ok(Some(String::from_utf8_lossy(&content).into_owned()))
    }

    async fn find_compatible_checkout(
        &self,
        issue: &IssueDescriptor,
        binding: &RepositoryBinding,
        checkout_deadline: Option<Instant>,
    ) -> Result<Option<EnsureWorkspaceResult>, WorkspaceError> {
        let repository = self.checkout_repository_for_binding(binding)?;
        let expected_workspace_key = checkout_workspace_key(
            &issue.identifier,
            &issue.issue_id,
            binding.repository_id().as_str(),
        )?;
        let mut expected_generation_prefixes = vec![format!("{expected_workspace_key}--")];
        if let Some((base_identifier, _)) = issue.identifier.split_once('/') {
            let base_workspace_key = checkout_workspace_key(
                base_identifier,
                &issue.issue_id,
                binding.repository_id().as_str(),
            )?;
            if base_workspace_key != expected_workspace_key {
                expected_generation_prefixes
                    .push(format!("{}_", sanitize_workspace_key(base_identifier)?));
            }
        }
        let mut entries = fs::read_dir(&self.config.root).await.map_err(|source| {
            WorkspaceError::ReadDirectory {
                path: self.config.root.clone(),
                source,
            }
        })?;
        while let Some(entry) =
            entries
                .next_entry()
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: self.config.root.clone(),
                    source,
                })?
        {
            let name = entry.file_name();
            if !expected_generation_prefixes
                .iter()
                .any(|prefix| name.to_string_lossy().starts_with(prefix))
            {
                continue;
            }
            let file_type =
                entry
                    .file_type()
                    .await
                    .map_err(|source| WorkspaceError::ReadDirectory {
                        path: entry.path(),
                        source,
                    })?;
            if !file_type.is_dir() {
                continue;
            }
            let Some((handle, manifest)) =
                (match self.load_workspace_from_directory(&entry.path()).await {
                    Ok(workspace) => workspace,
                    Err(WorkspaceError::DecodeManifest { path, source }) => {
                        tracing::warn!(
                            path = %path.display(),
                            %source,
                            "skipping retained checkout with a malformed generation manifest"
                        );
                        if self
                            .checkout_generation_ownership_is_proven(&entry.path())
                            .await?
                        {
                            self.quarantine_checkout_path(
                                &entry.path(),
                                "malformed retained checkout generation manifest",
                            )
                            .await?;
                        }
                        continue;
                    }
                    Err(error) => return Err(error),
                })
            else {
                continue;
            };
            let checkout = match self
                .load_manifest::<CheckoutManifest>(&handle, &handle.checkout_manifest_path())
                .await
            {
                Ok(checkout) => checkout,
                Err(WorkspaceError::DecodeManifest { .. }) => {
                    if self
                        .checkout_generation_ownership_is_proven(&entry.path())
                        .await?
                    {
                        self.quarantine_checkout_path(
                            &entry.path(),
                            "malformed retained checkout generation manifest",
                        )
                        .await?;
                    }
                    continue;
                }
                Err(error) => return Err(error),
            };
            if checkout.is_some_and(|checkout| checkout.quarantined) {
                tracing::warn!(
                    path = %handle.workspace_path().display(),
                    "skipping retained checkout already marked quarantined"
                );
                continue;
            }
            if manifest.issue_id != issue.issue_id {
                continue;
            }
            let expected_workspace_key = checkout_workspace_key(
                &issue.identifier,
                &issue.issue_id,
                binding.repository_id().as_str(),
            )?;
            if manifest.identifier != issue.identifier {
                self.quarantine_checkout(
                    &handle,
                    "checkout identifier changed for the same tracker issue".to_owned(),
                )
                .await?;
                continue;
            }
            if manifest.sanitized_workspace_key != expected_workspace_key
                || manifest.workspace_path != handle.workspace_path()
            {
                self.quarantine_checkout(
                    &handle,
                    "issue manifest deterministic workspace key does not match the requested issue"
                        .to_owned(),
                )
                .await?;
                continue;
            }
            let checkout = match self
                .load_manifest::<CheckoutManifest>(&handle, &handle.checkout_manifest_path())
                .await
            {
                Ok(Some(checkout)) => checkout,
                Ok(None) if handle.checkout_generation().is_some() => {
                    let receipt = self
                        .load_manifest::<AfterCreateBootstrapReceipt>(
                            &handle,
                            &handle.after_create_receipt_path(),
                        )
                        .await?;
                    let Some(receipt_binding) =
                        receipt.and_then(|receipt| receipt.repository_binding)
                    else {
                        self.quarantine_checkout(
                            &handle,
                            "receipt-owned checkout is missing its repository binding".to_owned(),
                        )
                        .await?;
                        continue;
                    };
                    if receipt_binding != *binding {
                        self.quarantine_checkout(
                            &handle,
                            "receipt-owned checkout repository binding differs from the requested binding"
                                .to_owned(),
                        )
                        .await?;
                        continue;
                    }
                    let facts = match self
                        .verify_git_checkout(
                            handle.workspace_path(),
                            &receipt_binding,
                            repository,
                            true,
                            true,
                            false,
                        )
                        .await
                    {
                        Ok(facts) => facts,
                        Err(error) => {
                            self.handle_receipt_owned_checkout_failure(&handle, &error)
                                .await;
                            continue;
                        }
                    };
                    let instruction = match self
                        .load_instruction_provenance(
                            handle.workspace_path(),
                            repository,
                            &facts.head,
                        )
                        .await
                    {
                        Ok(instruction) => instruction,
                        Err(error) => {
                            self.handle_receipt_owned_checkout_failure(&handle, &error)
                                .await;
                            continue;
                        }
                    };
                    let now = Utc::now();
                    let checkout = CheckoutManifest {
                        schema_version: 1,
                        generation: handle
                            .checkout_generation()
                            .expect("receipt-owned published checkout has a generation")
                            .to_owned(),
                        issue_id: issue.issue_id.clone(),
                        identifier: issue.identifier.clone(),
                        run_id: issue.issue_id.clone(),
                        sanitized_workspace_key: handle.workspace_key().to_owned(),
                        workspace_path: handle.workspace_path().to_path_buf(),
                        repository_binding: receipt_binding,
                        policy_generation: repository.policy_generation.clone(),
                        review_profile: repository.review_profile.clone(),
                        review_provider: repository.review_provider.clone(),
                        review_policy_generation: repository.review_policy_generation.clone(),
                        remote_fingerprint: binding
                            .repository
                            .safe_remote_fingerprint
                            .as_str()
                            .to_owned(),
                        target_branch: facts.branch.clone(),
                        target_commit: facts.head.clone(),
                        current_branch: facts.branch,
                        head: facts.head,
                        shallow: facts.shallow,
                        clean: facts.clean,
                        instruction,
                        created_at: now,
                        verified_at: now,
                        quarantined: false,
                        quarantine_reason: None,
                    };
                    self.write_manifest_atomically(
                        &handle,
                        &handle.checkout_manifest_path(),
                        &checkout,
                    )
                    .await?;
                    checkout
                }
                Ok(None) => continue,
                Err(error) => {
                    self.quarantine_checkout(&handle, error.to_string()).await?;
                    continue;
                }
            };
            if manifest.identifier != issue.identifier
                || manifest.sanitized_workspace_key != expected_workspace_key
                || manifest.workspace_path != handle.workspace_path()
                || checkout.issue_id != issue.issue_id
                || checkout.identifier != issue.identifier
                || checkout.sanitized_workspace_key != expected_workspace_key
                || checkout.workspace_path != handle.workspace_path()
            {
                self.quarantine_checkout(
                    &handle,
                    "checkout ownership manifest does not match the requested issue".to_owned(),
                )
                .await?;
                continue;
            }
            let entry_name = entry.file_name();
            let expected_generation = entry_name
                .to_str()
                .and_then(|name| {
                    name.strip_prefix(&format!("{}--", manifest.sanitized_workspace_key))
                })
                .filter(|generation| !generation.is_empty());
            if expected_generation != Some(checkout.generation.as_str()) {
                self.quarantine_checkout(
                    &handle,
                    "published checkout path does not match generation manifest".to_owned(),
                )
                .await?;
                continue;
            }
            if checkout.repository_binding != *binding {
                self.quarantine_checkout(
                    &handle,
                    "repository binding or policy generation mismatch".to_owned(),
                )
                .await?;
                continue;
            }
            let allow_worker_changes = self
                .retained_checkout_allows_worker_changes(&handle)
                .await?;
            match self
                .verify_checkout_with_worker_changes_timeout(
                    &handle,
                    allow_worker_changes,
                    false,
                    checkout_deadline,
                )
                .await
            {
                Ok(_) => {
                    if self.config.hooks.after_create.is_some()
                        && !matches!(
                            self.inspect_after_create_receipt_state(issue, &handle)
                                .await?,
                            ExistingReceiptState::Owned
                        )
                    {
                        self.quarantine_checkout(
                            &handle,
                            "after_create hook completion receipt is missing or invalid".to_owned(),
                        )
                        .await?;
                        continue;
                    }
                    let issue_manifest = self.upsert_issue_manifest(issue, &handle).await?;
                    return Ok(Some(EnsureWorkspaceResult {
                        handle,
                        issue_manifest,
                        created: false,
                        after_create: None,
                    }));
                }
                Err(error) => {
                    if is_proven_checkout_invalid(&error) {
                        if path_exists(&handle.conversation_manifest_path()).await? {
                            return Err(error);
                        }
                        self.quarantine_checkout(&handle, error.to_string()).await?;
                    } else {
                        return Err(error);
                    }
                }
            }
        }
        Ok(None)
    }

    async fn sweep_abandoned_staging_checkouts(&self) -> Result<(), WorkspaceError> {
        let staging_root = self.config.root.join(".opensymphony-staging");
        if !path_exists(&staging_root).await? {
            return Ok(());
        }
        self.reject_symlinked_workspace_root(&staging_root).await?;
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let canonical_staging_root = self.canonicalize_path(&staging_root).await?;
        ensure_descendant(&canonical_root, &canonical_staging_root)?;

        let mut entries =
            fs::read_dir(&staging_root)
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: staging_root.clone(),
                    source,
                })?;
        while let Some(entry) =
            entries
                .next_entry()
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: staging_root.clone(),
                    source,
                })?
        {
            let path = entry.path();
            let file_type =
                entry
                    .file_type()
                    .await
                    .map_err(|source| WorkspaceError::ReadDirectory {
                        path: path.clone(),
                        source,
                    })?;
            if file_type.is_dir() {
                if self
                    .staging_intent_owns_path(&canonical_staging_root, &path)
                    .await?
                {
                    let marker_path = staging_intent_marker_path(&staging_root, &path);
                    self.remove_incomplete_published_checkout(&path).await?;
                    match fs::remove_file(marker_path).await {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(source) => {
                            return Err(WorkspaceError::RemoveWorkspace {
                                path: path.clone(),
                                source,
                            });
                        }
                    }
                }
            } else if file_type.is_file()
                && staging_intent_marker_for_path(&path).is_some()
                && self
                    .staging_intent_is_orphaned(&canonical_staging_root, &path)
                    .await?
            {
                if let Some(published_path) = self.staging_intent_published_path(&path).await? {
                    self.remove_incomplete_published_checkout(&published_path)
                        .await?;
                }
                match fs::remove_file(&path).await {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(source) => {
                        return Err(WorkspaceError::RemoveWorkspace { path, source });
                    }
                }
            }
        }
        Ok(())
    }

    async fn staging_intent_owns_path(
        &self,
        canonical_staging_root: &Path,
        staging_path: &Path,
    ) -> Result<bool, WorkspaceError> {
        let Some((workspace_key, generation)) = staging_generation_identity(staging_path) else {
            return Ok(false);
        };
        let marker_path = staging_intent_marker_path(
            staging_path.parent().unwrap_or_else(|| Path::new(".")),
            staging_path,
        );
        if matches!(
            fs::symlink_metadata(&marker_path).await,
            Ok(metadata) if metadata.file_type().is_symlink()
        ) {
            return Ok(false);
        }
        let Ok(raw) = fs::read_to_string(&marker_path).await else {
            return Ok(false);
        };
        let Ok(marker) = serde_json::from_str::<StagingIntentMarker>(&raw) else {
            return Ok(false);
        };
        let canonical_path = self.canonicalize_path(staging_path).await?;
        ensure_descendant(canonical_staging_root, &canonical_path)?;
        Ok(marker.schema_version == 1
            && marker.generation == generation
            && marker.workspace_key == workspace_key
            && marker.staging_path == staging_path)
    }

    async fn staging_intent_is_orphaned(
        &self,
        canonical_staging_root: &Path,
        marker_path: &Path,
    ) -> Result<bool, WorkspaceError> {
        let Some(staging_path) = staging_path_from_intent_marker(marker_path) else {
            return Ok(false);
        };
        let Some((workspace_key, generation)) = staging_generation_identity(&staging_path) else {
            return Ok(false);
        };
        let Ok(raw) = fs::read_to_string(marker_path).await else {
            return Ok(false);
        };
        let Ok(marker) = serde_json::from_str::<StagingIntentMarker>(&raw) else {
            return Ok(false);
        };
        let Some(marker_parent) = marker_path.parent() else {
            return Ok(false);
        };
        let canonical_marker_parent = self.canonicalize_path(marker_parent).await?;
        ensure_descendant(canonical_staging_root, &canonical_marker_parent)?;
        if marker.published_path.is_some() {
            let canonical_root = self.canonicalize_path(&self.config.root).await?;
            let expected_published =
                published_checkout_path(&canonical_root, &workspace_key, &generation);
            let Some(published_path) = self.staging_intent_published_path(marker_path).await?
            else {
                return Ok(false);
            };
            if published_path != expected_published {
                return Ok(false);
            }
        }
        if let Some(published_path) = marker.published_path.as_deref()
            && path_exists(published_path).await?
            && self
                .staging_intent_claims_published_path(published_path)
                .await?
        {
            return Ok(false);
        }
        Ok(marker.schema_version == 1
            && marker.generation == generation
            && marker.workspace_key == workspace_key
            && marker.staging_path == staging_path
            && !path_exists(&staging_path).await?)
    }

    async fn staging_intent_published_path(
        &self,
        marker_path: &Path,
    ) -> Result<Option<PathBuf>, WorkspaceError> {
        let raw = match fs::read_to_string(marker_path).await {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(WorkspaceError::ReadManifest {
                    path: marker_path.to_path_buf(),
                    source,
                });
            }
        };
        let marker = serde_json::from_str::<StagingIntentMarker>(&raw).map_err(|source| {
            WorkspaceError::DecodeManifest {
                path: marker_path.to_path_buf(),
                source,
            }
        })?;
        let Some(published_path) = marker.published_path else {
            return Ok(None);
        };
        let published_path = normalize_absolute_path(&published_path)?;
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let canonical_published = match fs::canonicalize(&published_path).await {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let parent =
                    published_path
                        .parent()
                        .ok_or_else(|| WorkspaceError::Canonicalize {
                            path: published_path.clone(),
                            source: io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "published checkout path has no parent",
                            ),
                        })?;
                let canonical_parent = self.canonicalize_path(parent).await?;
                let file_name =
                    published_path
                        .file_name()
                        .ok_or_else(|| WorkspaceError::Canonicalize {
                            path: published_path.clone(),
                            source: io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "published checkout path has no file name",
                            ),
                        })?;
                canonical_parent.join(file_name)
            }
            Err(source) => {
                return Err(WorkspaceError::Canonicalize {
                    path: published_path,
                    source,
                });
            }
        };
        ensure_descendant(&canonical_root, &canonical_published)?;
        Ok(Some(canonical_published))
    }

    /// Sweep staging generations once during orchestrator startup, before any
    /// worker can begin acquiring a checkout. Lifecycle discovery must not call
    /// this while another acquisition may still own a staging directory.
    pub async fn recover_abandoned_staging_checkouts(&self) -> Result<(), WorkspaceError> {
        self.sweep_abandoned_staging_checkouts().await
    }

    async fn retained_checkout_allows_worker_changes(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<bool, WorkspaceError> {
        let Some(run) = self.load_run_manifest(workspace).await? else {
            return Ok(false);
        };
        if run.pending_retry
            || matches!(
                run.status,
                RunStatus::Running
                    | RunStatus::Succeeded
                    | RunStatus::Failed
                    | RunStatus::Cancelled
            )
        {
            return Ok(true);
        }
        if run.status != RunStatus::Prepared {
            return Ok(false);
        }

        // OpenHands persists active_run_id and trigger_pending_run_id before
        // the run manifest advances from Prepared to Running. A crash in that
        // window may leave legitimate worker edits in the checkout, so treat
        // a matching active marker with either a matching or cleared pending
        // marker as worker-active during recovery. Parse only the marker
        // fields here to keep the workspace crate independent of the
        // harness-specific conversation manifest type.
        let Some(raw_manifest) = self
            .read_text_artifact(workspace, &workspace.conversation_manifest_path())
            .await?
        else {
            return Ok(false);
        };
        let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&raw_manifest) else {
            return Ok(false);
        };
        let active_run_matches = manifest
            .get("active_run_id")
            .and_then(serde_json::Value::as_str)
            == Some(run.run_id.as_str());
        let trigger_pending_run = manifest
            .get("trigger_pending_run_id")
            .and_then(serde_json::Value::as_str);
        Ok(active_run_matches && trigger_pending_run.is_none_or(|run_id| run_id == run.run_id))
    }

    async fn quarantine_checkout(
        &self,
        workspace: &WorkspaceHandle,
        reason: String,
    ) -> Result<(), WorkspaceError> {
        match self
            .load_manifest::<CheckoutManifest>(workspace, &workspace.checkout_manifest_path())
            .await
        {
            Ok(Some(mut manifest)) => {
                manifest.quarantined = true;
                manifest.quarantine_reason = Some(redact_runtime_diagnostic(&reason));
                self.write_json_artifact(workspace, &workspace.checkout_manifest_path(), &manifest)
                    .await?;
            }
            Ok(None) | Err(WorkspaceError::DecodeManifest { .. }) => {}
            Err(error) => return Err(error),
        }
        self.quarantine_checkout_path(workspace.workspace_path(), &reason)
            .await
    }

    async fn quarantine_checkout_path(
        &self,
        workspace_path: &Path,
        reason: &str,
    ) -> Result<(), WorkspaceError> {
        self.reject_symlinked_workspace_root(workspace_path).await?;
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let canonical_workspace = self.canonicalize_path(workspace_path).await?;
        ensure_descendant(&canonical_root, &canonical_workspace)?;

        let quarantine_root = self.config.root.join(".opensymphony-quarantine");
        self.reject_symlinked_workspace_root(&quarantine_root)
            .await?;
        self.create_directory(&quarantine_root).await?;
        self.reject_symlinked_workspace_root(&quarantine_root)
            .await?;
        let canonical_quarantine_root = self.canonicalize_path(&quarantine_root).await?;
        ensure_descendant(&canonical_root, &canonical_quarantine_root)?;
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let destination = quarantine_root.join(format!(
            "{}-{suffix}",
            workspace_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("checkout")
        ));
        self.reject_symlinked_workspace_root(&destination).await?;
        fs::rename(workspace_path, &destination)
            .await
            .map_err(|source| WorkspaceError::CheckoutQuarantined {
                path: workspace_path.to_path_buf(),
                reason: format!("{reason}; quarantine failed: {source}"),
            })
    }

    async fn handle_receipt_owned_checkout_failure(
        &self,
        workspace: &WorkspaceHandle,
        error: &WorkspaceError,
    ) {
        if matches!(
            &error,
            WorkspaceError::CheckoutVerification { .. }
                | WorkspaceError::InstructionPathEscape { .. }
                | WorkspaceError::MissingInstruction { .. }
                | WorkspaceError::ManagedPathSymlink { .. }
                | WorkspaceError::WorkspacePathSymlink { .. }
                | WorkspaceError::WorkspaceOwnershipConflict { .. }
        ) && let Err(quarantine_error) = self
            .quarantine_checkout_path(workspace.workspace_path(), &error.to_string())
            .await
        {
            tracing::warn!(
                path = %workspace.workspace_path().display(),
                %quarantine_error,
                "failed to quarantine invalid receipt-owned checkout; preserving it for recovery"
            );
        }
    }

    async fn remove_incomplete_published_checkout(
        &self,
        workspace_path: &Path,
    ) -> Result<(), WorkspaceError> {
        match fs::remove_dir_all(workspace_path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(WorkspaceError::RemoveWorkspace {
                path: workspace_path.to_path_buf(),
                source,
            }),
        }
    }

    async fn run_git_clone(
        &self,
        repository: &CheckoutRepository,
        destination: &Path,
        staging_cleanup: &mut StagingCleanupGuard,
        timeout_duration: Option<Duration>,
    ) -> Result<(), WorkspaceError> {
        let environment_credential = repository.credential_kind == "environment";
        let ssh_agent_credential = repository.credential_kind == "ssh-agent";
        let environment_credential_value = environment_credential
            .then_some(repository.credential_env.as_deref())
            .flatten()
            .and_then(std::env::var_os)
            .map(|value| value.to_string_lossy().into_owned());
        let credential_available = if environment_credential {
            environment_credential_value.is_some()
        } else if ssh_agent_credential {
            ssh_agent_socket_is_usable()
        } else {
            false
        };
        if !credential_available {
            return Err(WorkspaceError::CheckoutOperation {
                operation: "resolve repository credential provider".to_owned(),
                path: destination.to_path_buf(),
                detail: if ssh_agent_credential {
                    "SSH_AUTH_SOCK is unset or does not point to a usable SSH agent socket"
                        .to_owned()
                } else {
                    "repository credential provider is unavailable".to_owned()
                },
            });
        }
        let askpass_path = if environment_credential
            && repository.credential_env.is_some()
            && environment_credential_value.is_some()
        {
            let path = destination
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(format!(".opensymphony-askpass-{}", Uuid::new_v4().simple()));
            staging_cleanup.register(path.clone());
            fs::write(
                &path,
                b"#!/bin/sh\ncase \"$1\" in\n  *Username*) printf '%s\\n' \"$OPENSYMPHONY_CHECKOUT_USERNAME\" ;;\n  *) printf '%s\\n' \"$OPENSYMPHONY_CHECKOUT_CREDENTIAL\" ;;\nesac\n",
            )
            .await
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "prepare Git credential helper".to_owned(),
                path: path.clone(),
                detail: source.to_string(),
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
                    .await
                    .map_err(|source| WorkspaceError::CheckoutOperation {
                        operation: "prepare Git credential helper".to_owned(),
                        path: path.clone(),
                        detail: source.to_string(),
                    })?;
            }
            Some(path)
        } else {
            None
        };
        let mut command = Command::new(git_program());
        command
            .arg("clone")
            .arg("--single-branch")
            .arg("--branch")
            .arg(&repository.target_branch)
            .arg(&repository.remote)
            .arg(destination);
        for variable in &self.checkout_credential_envs {
            command.env_remove(variable);
        }
        sanitize_git_environment(&mut command);
        command.env_remove("OPENSYMPHONY_CHECKOUT_CREDENTIAL");
        command.env_remove("GIT_SSH_COMMAND");
        if ssh_agent_credential {
            let value = std::env::var_os(SSH_AUTH_SOCK_ENV)
                .expect("usable SSH agent socket was validated above");
            command.env(SSH_AUTH_SOCK_ENV, &value).env(
                "GIT_SSH_COMMAND",
                format!(
                    "ssh -o IdentityAgent={}",
                    shell_single_quote(&value.to_string_lossy())
                ),
            );
        }
        if let Some(value) = environment_credential_value.as_deref() {
            command.env("OPENSYMPHONY_CHECKOUT_CREDENTIAL", value);
        }
        command.env(
            "OPENSYMPHONY_CHECKOUT_USERNAME",
            git_askpass_username(&repository.provider),
        );
        if let Some(path) = askpass_path.as_ref() {
            command
                .env("GIT_ASKPASS", path)
                .env("GIT_TERMINAL_PROMPT", "0");
        }
        command.env_remove("GIT_OBJECT_DIRECTORY");
        command.env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES");
        configure_process_group(&mut command);
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(source) => {
                if let Some(path) = askpass_path {
                    let _ = fs::remove_file(path).await;
                }
                return Err(WorkspaceError::CheckoutOperation {
                    operation: "clone repository".to_owned(),
                    path: destination.to_path_buf(),
                    detail: source.to_string(),
                });
            }
        };
        let process_id = child.id();
        #[cfg(unix)]
        let mut process_group_guard = ProcessGroupGuard::new(process_id);
        let stdout_task = tokio::spawn(read_child_pipe(child.stdout.take()));
        let stderr_task = tokio::spawn(read_child_pipe(child.stderr.take()));
        let status = match timeout_duration {
            Some(timeout_duration) => match timeout(timeout_duration, child.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    let terminate = terminate_process_tree(&mut child, process_id).await;
                    let _ = child.wait().await;
                    #[cfg(unix)]
                    process_group_guard.disarm();
                    let _ = join_child_pipe(stdout_task).await;
                    let _ = join_child_pipe(stderr_task).await;
                    if let Some(path) = askpass_path {
                        let _ = fs::remove_file(path).await;
                    }
                    if let Err(error) = terminate {
                        return Err(WorkspaceError::CheckoutOperation {
                            operation: "terminate clone process group".to_owned(),
                            path: destination.to_path_buf(),
                            detail: error.to_string(),
                        });
                    }
                    return Err(WorkspaceError::CheckoutOperation {
                        operation: "acquire verified checkout".to_owned(),
                        path: destination.to_path_buf(),
                        detail: format!(
                            "checkout acquisition timed out after {timeout_duration:?}"
                        ),
                    });
                }
            },
            None => child.wait().await,
        };
        let status = match status {
            Ok(status) => status,
            Err(source) => {
                let _ = join_child_pipe(stdout_task).await;
                let _ = join_child_pipe(stderr_task).await;
                if let Some(path) = askpass_path {
                    let _ = fs::remove_file(path).await;
                }
                return Err(WorkspaceError::CheckoutOperation {
                    operation: "clone repository".to_owned(),
                    path: destination.to_path_buf(),
                    detail: source.to_string(),
                });
            }
        };
        #[cfg(unix)]
        process_group_guard.disarm();
        let _stdout = join_child_pipe(stdout_task).await.map_err(|source| {
            WorkspaceError::CheckoutOperation {
                operation: "read clone output".to_owned(),
                path: destination.to_path_buf(),
                detail: source.to_string(),
            }
        })?;
        let stderr = join_child_pipe(stderr_task).await.map_err(|source| {
            WorkspaceError::CheckoutOperation {
                operation: "read clone error output".to_owned(),
                path: destination.to_path_buf(),
                detail: source.to_string(),
            }
        })?;
        if let Some(path) = askpass_path {
            let _ = fs::remove_file(path).await;
        }
        if status.success() {
            return Ok(());
        }
        let mut detail = redact_runtime_diagnostic(&String::from_utf8_lossy(&stderr));
        if let Some(value) = environment_credential_value.as_deref() {
            detail = detail.replace(value, "<redacted>");
        }
        Err(WorkspaceError::CheckoutOperation {
            operation: "clone repository".to_owned(),
            path: destination.to_path_buf(),
            detail,
        })
    }

    async fn verify_git_checkout(
        &self,
        checkout: &Path,
        binding: &RepositoryBinding,
        repository: &CheckoutRepository,
        enforce_worktree_state: bool,
        require_remote_head: bool,
        allow_shallow: bool,
    ) -> Result<GitFacts, WorkspaceError> {
        // One rev-parse answers every repository-layout question. Outside a
        // work tree `--show-toplevel` fails, so any failure means the same
        // thing as `--is-inside-work-tree` not printing `true`.
        let layout = self
            .git(
                checkout,
                &[
                    "rev-parse",
                    "--is-inside-work-tree",
                    "--show-toplevel",
                    "--git-dir",
                    "--git-common-dir",
                    "--git-path",
                    "objects",
                    "--git-path",
                    "info/grafts",
                    "--is-shallow-repository",
                ],
            )
            .await
            .map_err(|_| checkout_verification(checkout, "not a Git worktree"))?;
        let [
            inside,
            worktree_root,
            git_dir,
            git_common_dir,
            object_dir,
            grafts_path,
            shallow,
        ] = rev_parse_lines(&layout)
            .ok_or_else(|| checkout_verification(checkout, "not a Git worktree"))?;
        if inside != "true" {
            return Err(checkout_verification(checkout, "not a Git worktree"));
        }
        let canonical_checkout = self
            .canonicalize_path(checkout)
            .await
            .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
        let canonical_worktree_root = self
            .canonicalize_path(Path::new(worktree_root))
            .await
            .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
        if canonical_worktree_root != canonical_checkout {
            return Err(checkout_verification(
                checkout,
                "Git worktree root does not equal the checkout generation",
            ));
        }
        for git_path in [git_dir, git_common_dir] {
            let git_path = PathBuf::from(git_path);
            let git_path = if git_path.is_absolute() {
                git_path
            } else {
                canonical_checkout.join(git_path)
            };
            let canonical_git_path = self
                .canonicalize_path(&git_path)
                .await
                .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
            if ensure_descendant(&canonical_checkout, &canonical_git_path).is_err() {
                return Err(checkout_verification(
                    checkout,
                    "Git directory escapes the checkout generation",
                ));
            }
        }
        self.verify_git_object_alternates(checkout, &canonical_checkout, object_dir)
            .await?;
        let grafts_path = PathBuf::from(grafts_path);
        let grafts_path = if grafts_path.is_absolute() {
            grafts_path
        } else {
            canonical_checkout.join(grafts_path)
        };
        if path_exists(&grafts_path).await? {
            return Err(checkout_verification(
                checkout,
                "Git grafts are not permitted in a verified checkout",
            ));
        }
        let expected = SafeRemoteFingerprint::from_remote(
            &repository.provider,
            repository.provider_id.as_deref(),
            &repository.remote,
        )
        .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
        let expected_locator = SafeRemoteFingerprint::from_remote(
            &repository.provider,
            None,
            &repository.remote_locator,
        )
        .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
        for (kind, args) in [
            ("fetch", vec!["remote", "get-url", "--all", "origin"]),
            (
                "push",
                vec!["remote", "get-url", "--all", "--push", "origin"],
            ),
        ] {
            let remotes = self
                .git(checkout, &args)
                .await
                .map_err(|_| checkout_verification(checkout, "origin remote is unavailable"))?;
            let mut found = false;
            for remote in remotes
                .lines()
                .map(str::trim)
                .filter(|remote| !remote.is_empty())
            {
                found = true;
                if remote_contains_credentials(remote) {
                    return Err(checkout_verification(
                        checkout,
                        "observed remote contains credentials",
                    ));
                }
                let actual = SafeRemoteFingerprint::from_remote(
                    &repository.provider,
                    repository.provider_id.as_deref(),
                    remote,
                )
                .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
                let actual_locator =
                    SafeRemoteFingerprint::from_remote(&repository.provider, None, remote)
                        .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
                if actual != expected
                    || actual != binding.repository.safe_remote_fingerprint
                    || actual_locator != expected_locator
                {
                    return Err(checkout_verification(
                        checkout,
                        &format!("{kind} remote fingerprint mismatch"),
                    ));
                }
            }
            if !found {
                return Err(checkout_verification(
                    checkout,
                    &format!("origin {kind} remote is unavailable"),
                ));
            }
        }
        // `--symbolic-full-name HEAD` prints `refs/heads/<branch>` on a branch
        // and `HEAD` when detached, matching `git branch --show-current`.
        let head_state = self
            .git(
                checkout,
                &["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"],
            )
            .await?;
        let [head, symbolic_head] = rev_parse_lines(&head_state)
            .ok_or_else(|| checkout_verification(checkout, "HEAD is unavailable"))?;
        let head = head.to_owned();
        let branch = symbolic_head
            .strip_prefix("refs/heads/")
            .unwrap_or_default()
            .to_owned();
        if enforce_worktree_state && branch != repository.target_branch {
            return Err(checkout_verification(checkout, "target branch mismatch"));
        }
        let remote_ref = format!("refs/remotes/origin/{}", repository.target_branch);
        self.git(checkout, &["show-ref", "--verify", &remote_ref])
            .await
            .map_err(|_| {
                checkout_verification(checkout, "target branch is not present on origin")
            })?;
        if require_remote_head {
            let remote_head = self.git(checkout, &["rev-parse", &remote_ref]).await?;
            if head != remote_head {
                return Err(checkout_verification(
                    checkout,
                    "HEAD does not match the configured target branch tip",
                ));
            }
        }
        let shallow = shallow == "true";
        if shallow && !allow_shallow {
            return Err(checkout_verification(checkout, "history is shallow"));
        }
        let status = self
            .git(
                checkout,
                &["status", "--porcelain", "--untracked-files=all"],
            )
            .await?;
        if enforce_worktree_state && !status.is_empty() {
            return Err(checkout_verification(checkout, "worktree is dirty"));
        }
        self.git_fsck(checkout).await?;
        Ok(GitFacts {
            branch,
            head,
            shallow,
            clean: status.is_empty(),
        })
    }

    async fn verify_git_object_alternates(
        &self,
        checkout: &Path,
        canonical_checkout: &Path,
        object_dir: &str,
    ) -> Result<(), WorkspaceError> {
        let object_dir = PathBuf::from(object_dir);
        let object_dir = if object_dir.is_absolute() {
            object_dir
        } else {
            canonical_checkout.join(object_dir)
        };
        let object_dir = self
            .canonicalize_path(&object_dir)
            .await
            .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
        ensure_descendant(canonical_checkout, &object_dir).map_err(|_| {
            checkout_verification(
                checkout,
                "Git object directory escapes the checkout generation",
            )
        })?;

        let alternates = object_dir.join("info").join("alternates");
        let metadata = match fs::symlink_metadata(&alternates).await {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(source) => {
                return Err(WorkspaceError::ReadManagedFile {
                    path: alternates,
                    source,
                });
            }
        };
        if metadata.file_type().is_symlink() {
            return Err(checkout_verification(
                checkout,
                "Git alternates file escapes the checkout generation",
            ));
        }
        let contents = fs::read_to_string(&alternates).await.map_err(|source| {
            WorkspaceError::ReadManagedFile {
                path: alternates.clone(),
                source,
            }
        })?;
        for alternate in contents
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let alternate = PathBuf::from(alternate);
            let alternate = if alternate.is_absolute() {
                alternate
            } else {
                object_dir.join(alternate)
            };
            let canonical_alternate = self
                .canonicalize_path(&alternate)
                .await
                .map_err(|error| checkout_verification(checkout, &error.to_string()))?;
            if ensure_descendant(canonical_checkout, &canonical_alternate).is_err() {
                return Err(checkout_verification(
                    checkout,
                    "Git object alternates escape the checkout generation",
                ));
            }
        }
        Ok(())
    }

    async fn git_with_isolated_hooks_and_global_config(
        &self,
        checkout: &Path,
        args: &[&str],
    ) -> Result<String, WorkspaceError> {
        let isolated_config = tempfile::Builder::new()
            .prefix("opensymphony-isolated-git-")
            .tempdir()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "isolate Git worktree creation".to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(isolated_config.path());
        let mut command = Command::new(git_program());
        command
            .arg("-c")
            .arg("core.fsmonitor=")
            .arg("-c")
            .arg(hooks_config)
            .arg("-C")
            .arg(checkout)
            .args(args);
        for variable in &self.checkout_credential_envs {
            command.env_remove(variable);
        }
        sanitize_git_environment(&mut command);
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                isolated_config.path().join("global.gitconfig"),
            )
            .env("GIT_NO_REPLACE_OBJECTS", "1");
        configure_process_group(&mut command);
        command
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = command
            .spawn()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: args.first().copied().unwrap_or("git").to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let process_id = child.id();
        #[cfg(unix)]
        let mut process_group_guard = ProcessGroupGuard::new(process_id);
        let output =
            child
                .wait_with_output()
                .await
                .map_err(|source| WorkspaceError::CheckoutOperation {
                    operation: args.first().copied().unwrap_or("git").to_owned(),
                    path: checkout.to_path_buf(),
                    detail: source.to_string(),
                })?;
        #[cfg(unix)]
        process_group_guard.disarm();
        if !output.status.success() {
            return Err(WorkspaceError::CheckoutOperation {
                operation: args.first().copied().unwrap_or("git").to_owned(),
                path: checkout.to_path_buf(),
                detail: redact_runtime_diagnostic(&String::from_utf8_lossy(&output.stderr)),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    async fn git(&self, checkout: &Path, args: &[&str]) -> Result<String, WorkspaceError> {
        self.git_command(checkout, args, false).await
    }

    async fn git_command(
        &self,
        checkout: &Path,
        args: &[&str],
        private_mirror: bool,
    ) -> Result<String, WorkspaceError> {
        let hooks_directory = tempfile::Builder::new()
            .prefix("opensymphony-empty-git-hooks-")
            .tempdir()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "isolate Git verification hooks".to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(hooks_directory.path());
        let mut command = Command::new(git_program());
        command
            .arg("-c")
            .arg("core.fsmonitor=")
            .arg("-c")
            .arg(hooks_config)
            .arg("-C")
            .arg(checkout)
            .args(args);
        for variable in &self.checkout_credential_envs {
            command.env_remove(variable);
        }
        sanitize_git_environment(&mut command);
        command.env("GIT_NO_REPLACE_OBJECTS", "1");
        if private_mirror {
            command
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
                .stdin(Stdio::null());
        }
        configure_process_group(&mut command);
        command
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = command
            .spawn()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: args.first().copied().unwrap_or("git").to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let process_id = child.id();
        #[cfg(unix)]
        let mut process_group_guard = ProcessGroupGuard::new(process_id);
        let output =
            child
                .wait_with_output()
                .await
                .map_err(|source| WorkspaceError::CheckoutOperation {
                    operation: args.first().copied().unwrap_or("git").to_owned(),
                    path: checkout.to_path_buf(),
                    detail: source.to_string(),
                })?;
        #[cfg(unix)]
        process_group_guard.disarm();
        if !output.status.success() {
            return Err(WorkspaceError::CheckoutOperation {
                operation: args.first().copied().unwrap_or("git").to_owned(),
                path: checkout.to_path_buf(),
                detail: redact_runtime_diagnostic(&String::from_utf8_lossy(&output.stderr)),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    async fn git_fsck(&self, checkout: &Path) -> Result<(), WorkspaceError> {
        let hooks_directory = tempfile::Builder::new()
            .prefix("opensymphony-empty-git-hooks-")
            .tempdir()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "isolate Git integrity-check hooks".to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(hooks_directory.path());
        let mut command = Command::new(git_program());
        command
            .arg("-c")
            .arg("core.fsmonitor=")
            .arg("-c")
            .arg(hooks_config)
            .arg("-C")
            .arg(checkout)
            .args(["fsck", "--no-dangling"]);
        for variable in &self.checkout_credential_envs {
            command.env_remove(variable);
        }
        sanitize_git_environment(&mut command);
        command.env("GIT_NO_REPLACE_OBJECTS", "1");
        configure_process_group(&mut command);
        command
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = command
            .spawn()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "fsck".to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let process_id = child.id();
        #[cfg(unix)]
        let mut process_group_guard = ProcessGroupGuard::new(process_id);
        let output =
            child
                .wait_with_output()
                .await
                .map_err(|source| WorkspaceError::CheckoutOperation {
                    operation: "fsck".to_owned(),
                    path: checkout.to_path_buf(),
                    detail: source.to_string(),
                })?;
        #[cfg(unix)]
        process_group_guard.disarm();
        if output.status.success() {
            return Ok(());
        }
        if output.status.code().is_some() {
            return Err(checkout_verification(
                checkout,
                "Git integrity check failed",
            ));
        }
        Err(WorkspaceError::CheckoutOperation {
            operation: "fsck".to_owned(),
            path: checkout.to_path_buf(),
            detail: format!(
                "Git integrity check exited abnormally: {}",
                redact_runtime_diagnostic(&String::from_utf8_lossy(&output.stderr))
            ),
        })
    }

    async fn git_is_ancestor(
        &self,
        checkout: &Path,
        args: &[&str],
    ) -> Result<bool, WorkspaceError> {
        let hooks_directory = tempfile::Builder::new()
            .prefix("opensymphony-empty-git-hooks-")
            .tempdir()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: "isolate Git ancestry-check hooks".to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(hooks_directory.path());
        let mut command = Command::new(git_program());
        command
            .arg("-c")
            .arg("core.fsmonitor=")
            .arg("-c")
            .arg(hooks_config)
            .arg("-C")
            .arg(checkout)
            .args(args);
        for variable in &self.checkout_credential_envs {
            command.env_remove(variable);
        }
        sanitize_git_environment(&mut command);
        command.env_remove("GIT_OBJECT_DIRECTORY");
        command.env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES");
        command.env("GIT_NO_REPLACE_OBJECTS", "1");
        configure_process_group(&mut command);
        command
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = command
            .spawn()
            .map_err(|source| WorkspaceError::CheckoutOperation {
                operation: args.first().copied().unwrap_or("git").to_owned(),
                path: checkout.to_path_buf(),
                detail: source.to_string(),
            })?;
        let process_id = child.id();
        #[cfg(unix)]
        let mut process_group_guard = ProcessGroupGuard::new(process_id);
        let output =
            child
                .wait_with_output()
                .await
                .map_err(|source| WorkspaceError::CheckoutOperation {
                    operation: args.first().copied().unwrap_or("git").to_owned(),
                    path: checkout.to_path_buf(),
                    detail: source.to_string(),
                })?;
        #[cfg(unix)]
        process_group_guard.disarm();
        if output.status.success() {
            return Ok(true);
        }
        if output.status.code() == Some(1) {
            return Ok(false);
        }
        Err(WorkspaceError::CheckoutOperation {
            operation: args.first().copied().unwrap_or("git").to_owned(),
            path: checkout.to_path_buf(),
            detail: redact_runtime_diagnostic(&String::from_utf8_lossy(&output.stderr)),
        })
    }

    async fn load_instruction_provenance(
        &self,
        checkout: &Path,
        repository: &CheckoutRepository,
        source_commit: &str,
    ) -> Result<InstructionProvenance, WorkspaceError> {
        let candidates = [
            (
                !repository.instructions_path.as_os_str().is_empty(),
                repository.instructions_path.clone(),
                "configured",
            ),
            (true, PathBuf::from("AGENTS.md"), "agents"),
            (true, PathBuf::from("WORKFLOW.md"), "workflow"),
        ];
        let mut selected = None;
        for (enabled, relative, source) in candidates {
            if !enabled {
                continue;
            }
            self.reject_symlinked_path_components(checkout, &relative)
                .await?;
            let path = resolve_path_within_root(checkout, &relative)?;
            let metadata = match fs::symlink_metadata(&path).await {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if source == "configured" {
                        return Err(WorkspaceError::MissingInstruction { path });
                    }
                    continue;
                }
                Err(source) => return Err(WorkspaceError::ReadManagedFile { path, source }),
            };
            if metadata.file_type().is_symlink() {
                return Err(WorkspaceError::InstructionPathEscape { path });
            }
            if source == "configured" && !metadata.is_file() {
                return Err(WorkspaceError::CheckoutVerification {
                    path,
                    generation: source_commit.to_owned(),
                    reason: "configured instruction path is not a regular file".to_owned(),
                });
            }
            if source == "configured" {
                let relative =
                    relative
                        .to_str()
                        .ok_or_else(|| WorkspaceError::CheckoutVerification {
                            path: path.clone(),
                            generation: source_commit.to_owned(),
                            reason: "configured instruction path is not valid Unicode".to_owned(),
                        })?;
                #[cfg(windows)]
                let relative = relative.replace('\\', "/");
                let blob = format!("{source_commit}:{relative}");
                let literal_path = format!(":(literal){relative}");
                if !matches!(
                    self.git(checkout, &["cat-file", "-t", &blob]).await,
                    Ok(kind) if kind == "blob"
                ) || self
                    .git(
                        checkout,
                        &[
                            "diff",
                            "--quiet",
                            "--no-ext-diff",
                            source_commit,
                            "--",
                            &literal_path,
                        ],
                    )
                    .await
                    .is_err()
                {
                    return Err(WorkspaceError::CheckoutVerification {
                        path,
                        generation: source_commit.to_owned(),
                        reason: "configured instruction is not a blob matching the source commit"
                            .to_owned(),
                    });
                }
            }
            if metadata.is_file() {
                selected = Some((relative, path, source));
                break;
            }
        }
        let agents =
            discover_agents_with_credentials(checkout, &self.checkout_credential_envs).await?;
        let (native_discovery_hashes, mut total_bytes) =
            self.hash_discovered_instructions(checkout, &agents).await?;
        let Some((relative, path, source)) = selected else {
            return Ok(InstructionProvenance {
                path: PathBuf::new(),
                content_hash: hash_bytes(&[]),
                source_commit: source_commit.to_owned(),
                source: "none".to_owned(),
                native_discovery_paths: agents,
                native_discovery_hashes,
            });
        };
        let content_hash = if !is_workflow_instruction_path(&relative)
            && let Some(hash) = native_discovery_hashes.get(&relative)
        {
            hash.clone()
        } else {
            let (_, mut content) =
                read_bounded_instruction_file(&path, &mut total_bytes, true).await?;
            if is_workflow_instruction_path(&relative) {
                content = workflow_body(&content);
            }
            hash_bytes(&content)
        };
        Ok(InstructionProvenance {
            path: relative,
            content_hash,
            source_commit: source_commit.to_owned(),
            source: source.to_owned(),
            native_discovery_paths: agents,
            native_discovery_hashes,
        })
    }

    async fn hash_discovered_instructions(
        &self,
        checkout: &Path,
        paths: &[PathBuf],
    ) -> Result<(BTreeMap<PathBuf, String>, u64), WorkspaceError> {
        let mut hashes = BTreeMap::new();
        let mut total_bytes = 0;
        for relative in paths {
            self.reject_symlinked_path_components(checkout, relative)
                .await?;
            let path = resolve_path_within_root(checkout, relative)?;
            let (hash, _) = read_bounded_instruction_file(&path, &mut total_bytes, false).await?;
            hashes.insert(relative.clone(), hash);
        }
        Ok((hashes, total_bytes))
    }

    async fn update_checkout_run_id(
        &self,
        workspace: &WorkspaceHandle,
        run_id: &str,
    ) -> Result<(), WorkspaceError> {
        let Some(mut manifest) = self
            .load_manifest::<CheckoutManifest>(workspace, &workspace.checkout_manifest_path())
            .await?
        else {
            return Ok(());
        };
        if manifest.run_id != run_id {
            manifest.run_id = run_id.to_owned();
            self.write_manifest_atomically(
                workspace,
                &workspace.checkout_manifest_path(),
                &manifest,
            )
            .await?;
        }
        Ok(())
    }

    async fn exclude_metadata_from_git(&self, checkout: &Path) -> Result<(), WorkspaceError> {
        let exclude = checkout.join(".git").join("info").join("exclude");
        let mut contents = fs::read_to_string(&exclude).await.map_err(|source| {
            WorkspaceError::ReadManagedFile {
                path: exclude.clone(),
                source,
            }
        })?;
        let required = [".opensymphony/", ".opensymphony.after_create.json"];
        let missing = required
            .iter()
            .filter(|entry| !contents.lines().any(|line| line.trim() == **entry))
            .copied()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            if !contents.ends_with('\n') {
                contents.push('\n');
            }
            for entry in missing {
                contents.push_str(entry);
                contents.push('\n');
            }
            fs::write(&exclude, contents).await.map_err(|source| {
                WorkspaceError::WriteArtifact {
                    path: exclude,
                    source,
                }
            })?;
        }
        Ok(())
    }

    pub async fn start_run(
        &self,
        workspace: &WorkspaceHandle,
        run: &RunDescriptor,
    ) -> Result<RunManifest, WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;

        let mut manifest = RunManifest::new(workspace, run);
        self.write_run_manifest(workspace, &manifest).await?;

        match self.execute_hook(HookKind::BeforeRun, workspace).await {
            Ok(Some(record)) => manifest.hooks.push(record),
            Ok(None) => {}
            Err(failure) => {
                manifest.status = RunStatus::PreparationFailed;
                manifest.status_detail = Some(failure.error.to_string());
                manifest.updated_at = Utc::now();
                manifest.hooks.push(failure.record);
                self.write_run_manifest(workspace, &manifest).await?;
                return Err(failure.error);
            }
        }

        manifest.status = RunStatus::Prepared;
        manifest.updated_at = Utc::now();
        self.write_run_manifest(workspace, &manifest).await?;
        Ok(manifest)
    }

    pub async fn finish_run(
        &self,
        workspace: &WorkspaceHandle,
        run_manifest: &mut RunManifest,
        status: RunStatus,
    ) -> Result<(), WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;

        run_manifest.status = status;
        run_manifest.updated_at = Utc::now();
        self.write_run_manifest(workspace, run_manifest).await?;

        match self.execute_hook(HookKind::AfterRun, workspace).await {
            Ok(Some(record)) => run_manifest.hooks.push(record),
            Ok(None) => {}
            Err(failure) => run_manifest.hooks.push(failure.record),
        }

        run_manifest.updated_at = Utc::now();
        self.write_run_manifest(workspace, run_manifest).await
    }

    pub fn cleanup_decision(&self, state: IssueLifecycleState) -> CleanupDecision {
        match (state, self.config.cleanup.remove_terminal_workspaces) {
            (IssueLifecycleState::Terminal, true) => CleanupDecision::Remove,
            _ => CleanupDecision::Retain,
        }
    }

    pub async fn cleanup(
        &self,
        workspace: &WorkspaceHandle,
        state: IssueLifecycleState,
    ) -> Result<CleanupOutcome, WorkspaceError> {
        let generation = self.cleanup_generation(workspace).await?;
        self.cleanup_with_request(
            workspace,
            state,
            CleanupRequest {
                generation,
                outcome: CleanupTerminalOutcome::Succeeded,
                remove: self.config.cleanup.remove_terminal_workspaces,
            },
        )
        .await
    }

    /// Remove a failed terminal workspace even when ordinary terminal
    /// workspaces are retained by configuration. Retry exhaustion has its own
    /// `retain_failed` policy at the scheduler layer.
    pub async fn cleanup_failed_terminal_workspace(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<CleanupOutcome, WorkspaceError> {
        let generation = self.cleanup_generation(workspace).await?;
        self.cleanup_with_request(
            workspace,
            IssueLifecycleState::Terminal,
            CleanupRequest {
                generation,
                outcome: CleanupTerminalOutcome::Failed,
                remove: true,
            },
        )
        .await
    }

    pub async fn cleanup_target(
        &self,
        target: &CleanupTarget,
    ) -> Result<CleanupOutcome, WorkspaceError> {
        let workspace = Self::workspace_handle_for_cleanup_target(target);
        self.cleanup_with_request(
            &workspace,
            IssueLifecycleState::Terminal,
            CleanupRequest {
                generation: target.generation.clone(),
                outcome: target.outcome,
                remove: true,
            },
        )
        .await
    }

    pub async fn cleanup_target_deletion_started(
        &self,
        target: &CleanupTarget,
    ) -> Result<bool, WorkspaceError> {
        let workspace = Self::workspace_handle_for_cleanup_target(target);
        let request = CleanupRequest {
            generation: target.generation.clone(),
            outcome: target.outcome,
            remove: true,
        };
        Ok(self
            .matching_cleanup_tombstone(&workspace, &request)
            .await?
            .is_some_and(|tombstone| tombstone.deleted_at.is_none()))
    }

    pub async fn prepare_cleanup_target(
        &self,
        target: &CleanupTarget,
    ) -> Result<(), WorkspaceError> {
        let workspace = Self::workspace_handle_for_cleanup_target(target);
        let request = CleanupRequest {
            generation: target.generation.clone(),
            outcome: target.outcome,
            remove: true,
        };
        if !path_exists(workspace.workspace_path()).await? {
            return self
                .matching_cleanup_tombstone(&workspace, &request)
                .await?
                .map(|_| ())
                .ok_or_else(|| WorkspaceError::MissingCleanupTombstone {
                    path: workspace.workspace_path().to_path_buf(),
                    generation: request.generation,
                });
        }
        self.validate_workspace_handle(&workspace).await?;
        if self
            .matching_cleanup_tombstone(&workspace, &request)
            .await?
            .is_some_and(|tombstone| tombstone.deleted_at.is_none())
        {
            return Ok(());
        }
        let actual_generation = self.cleanup_generation(&workspace).await?;
        if actual_generation != request.generation {
            return Err(WorkspaceError::CleanupGenerationMismatch {
                path: workspace.workspace_path().to_path_buf(),
                expected: request.generation,
                actual: actual_generation,
            });
        }
        self.prepare_removal(&workspace, &request).await?;
        Ok(())
    }

    fn workspace_handle_for_cleanup_target(target: &CleanupTarget) -> WorkspaceHandle {
        let mut workspace = WorkspaceHandle::new(
            target.issue_id.clone(),
            target.identifier.clone(),
            target.workspace.workspace_key.to_string(),
            target.workspace.path.clone(),
        );
        if !target.generation.starts_with("parent:") && !target.generation.starts_with("workspace:")
        {
            workspace = workspace.with_checkout_generation(target.generation.clone());
        }
        workspace
    }

    pub async fn cleanup_with_request(
        &self,
        workspace: &WorkspaceHandle,
        state: IssueLifecycleState,
        request: CleanupRequest,
    ) -> Result<CleanupOutcome, WorkspaceError> {
        if !path_exists(workspace.workspace_path()).await? {
            if state != IssueLifecycleState::Terminal || !request.remove {
                return Err(WorkspaceError::MissingCleanupTombstone {
                    path: workspace.workspace_path().to_path_buf(),
                    generation: request.generation,
                });
            }
            let mut tombstone = self
                .matching_cleanup_tombstone(workspace, &request)
                .await?
                .ok_or_else(|| WorkspaceError::MissingCleanupTombstone {
                    path: workspace.workspace_path().to_path_buf(),
                    generation: request.generation.clone(),
                })?;
            self.release_parent_child_checkout_pins(workspace, &request.generation)
                .await?;
            self.release_checkout_staging_intent(workspace, &request.generation)
                .await?;
            if tombstone.deleted_at.is_none() {
                tombstone.deleted_at = Some(Utc::now());
                self.write_cleanup_tombstone(workspace, &tombstone).await?;
            }
            return Ok(CleanupOutcome {
                decision: CleanupDecision::Remove,
                before_remove: tombstone.before_remove.clone(),
                tombstone: Some(tombstone),
            });
        }

        self.validate_workspace_handle(workspace).await?;
        if state != IssueLifecycleState::Terminal {
            return Ok(CleanupOutcome {
                decision: CleanupDecision::Retain,
                before_remove: None,
                tombstone: None,
            });
        }

        if request.remove
            && let Some(mut tombstone) =
                self.matching_cleanup_tombstone(workspace, &request).await?
            && tombstone.deleted_at.is_none()
        {
            match fs::remove_dir_all(workspace.workspace_path()).await {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(WorkspaceError::RemoveWorkspace {
                        path: workspace.workspace_path().to_path_buf(),
                        source: error,
                    });
                }
            }
            self.release_parent_child_checkout_pins(workspace, &request.generation)
                .await?;
            self.release_checkout_staging_intent(workspace, &request.generation)
                .await?;
            tombstone.deleted_at = Some(Utc::now());
            self.write_cleanup_tombstone(workspace, &tombstone).await?;
            return Ok(CleanupOutcome {
                decision: CleanupDecision::Remove,
                before_remove: tombstone.before_remove.clone(),
                tombstone: Some(tombstone),
            });
        }

        let actual_generation = self.cleanup_generation(workspace).await?;
        if actual_generation != request.generation {
            return Err(WorkspaceError::CleanupGenerationMismatch {
                path: workspace.workspace_path().to_path_buf(),
                expected: request.generation,
                actual: actual_generation,
            });
        }
        let decision = if request.remove {
            CleanupDecision::Remove
        } else {
            CleanupDecision::Retain
        };

        if decision == CleanupDecision::Retain {
            let before_remove = match self.execute_hook(HookKind::BeforeRemove, workspace).await {
                Ok(record) => record,
                Err(failure) => Some(failure.record),
            };
            return Ok(CleanupOutcome {
                decision,
                before_remove,
                tombstone: None,
            });
        }

        let mut run_manifest = self.prepare_removal(workspace, &request).await?;
        let deletion_started_at = run_manifest
            .cleanup_intent
            .as_ref()
            .and_then(|intent| intent.deletion_started_at)
            .unwrap_or_else(Utc::now);
        {
            let intent = run_manifest
                .cleanup_intent
                .as_mut()
                .expect("cleanup intent was initialized");
            intent.deletion_started_at = Some(deletion_started_at);
            intent.last_error = None;
        }
        self.write_run_manifest(workspace, &run_manifest).await?;
        let mut tombstone = CleanupTombstone {
            schema_version: 1,
            issue_id: workspace.issue_id().to_owned(),
            identifier: workspace.identifier().to_owned(),
            sanitized_workspace_key: workspace.workspace_key().to_owned(),
            workspace_path: workspace.workspace_path().to_path_buf(),
            generation: request.generation,
            outcome: request.outcome,
            deletion_started_at,
            before_remove: run_manifest
                .cleanup_intent
                .as_ref()
                .and_then(|intent| intent.before_remove.clone()),
            deleted_at: None,
        };
        self.write_cleanup_tombstone(workspace, &tombstone).await?;
        match fs::remove_dir_all(workspace.workspace_path()).await {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(WorkspaceError::RemoveWorkspace {
                    path: workspace.workspace_path().to_path_buf(),
                    source: error,
                });
            }
        }
        self.release_parent_child_checkout_pins(workspace, &tombstone.generation)
            .await?;
        self.release_checkout_staging_intent(workspace, &tombstone.generation)
            .await?;
        tombstone.deleted_at = Some(Utc::now());
        self.write_cleanup_tombstone(workspace, &tombstone).await?;
        Ok(CleanupOutcome {
            decision,
            before_remove: run_manifest
                .cleanup_intent
                .and_then(|intent| intent.before_remove),
            tombstone: Some(tombstone),
        })
    }

    async fn prepare_removal(
        &self,
        workspace: &WorkspaceHandle,
        request: &CleanupRequest,
    ) -> Result<RunManifest, WorkspaceError> {
        let mut run_manifest = match self.load_run_manifest(workspace).await? {
            Some(manifest) => manifest,
            None => RunManifest::new(
                workspace,
                &RunDescriptor::new(format!("cleanup:{}", request.generation), 0),
            ),
        };
        match run_manifest.cleanup_intent.as_ref() {
            Some(intent) if intent.generation != request.generation => {
                return Err(WorkspaceError::CleanupGenerationMismatch {
                    path: workspace.workspace_path().to_path_buf(),
                    expected: request.generation.clone(),
                    actual: intent.generation.clone(),
                });
            }
            Some(intent) if intent.outcome != request.outcome => {
                return Err(WorkspaceError::CleanupOutcomeMismatch {
                    path: workspace.workspace_path().to_path_buf(),
                    expected: format!("{:?}", request.outcome),
                    actual: format!("{:?}", intent.outcome),
                });
            }
            Some(_) => {}
            None => {
                run_manifest.cleanup_intent = Some(CleanupIntent::new(request));
                self.write_run_manifest(workspace, &run_manifest).await?;
            }
        }

        let before_remove_recorded = run_manifest
            .cleanup_intent
            .as_ref()
            .and_then(|intent| intent.before_remove.as_ref())
            .is_some();
        if !before_remove_recorded {
            let mut run_before_remove = true;
            if let Some(hook) = self.hook_definition(HookKind::BeforeRemove).cloned() {
                let started_at = Utc::now();
                match self
                    .resolve_hook_cwd(workspace, HookKind::BeforeRemove, &hook)
                    .await
                {
                    Ok(cwd) => {
                        run_manifest
                            .cleanup_intent
                            .as_mut()
                            .expect("cleanup intent was initialized")
                            .before_remove = Some(HookExecutionRecord {
                            kind: HookKind::BeforeRemove,
                            command: hook.command,
                            cwd,
                            best_effort: true,
                            status: HookExecutionStatus::Failed,
                            started_at,
                            finished_at: started_at,
                            duration_ms: 0,
                            exit_code: None,
                            stdout: String::new(),
                            stderr: "hook outcome is indeterminate after an interrupted cleanup; the hook will not be repeated"
                                .to_owned(),
                        });
                        self.write_run_manifest(workspace, &run_manifest).await?;
                    }
                    Err(failure) => {
                        run_manifest.hooks.push(failure.record.clone());
                        let intent = run_manifest
                            .cleanup_intent
                            .as_mut()
                            .expect("cleanup intent was initialized");
                        intent.before_remove = Some(failure.record);
                        intent.retry_count = intent.retry_count.saturating_add(1);
                        intent.last_error = Some(failure.error.to_string());
                        self.write_run_manifest(workspace, &run_manifest).await?;
                        run_before_remove = false;
                    }
                }
            }
            if run_before_remove {
                match self.execute_hook(HookKind::BeforeRemove, workspace).await {
                    Ok(record) => {
                        if let Some(record) = record {
                            run_manifest.hooks.push(record.clone());
                            run_manifest
                                .cleanup_intent
                                .as_mut()
                                .expect("cleanup intent was initialized")
                                .before_remove = Some(record);
                        }
                        let intent = run_manifest
                            .cleanup_intent
                            .as_mut()
                            .expect("cleanup intent was initialized");
                        intent.last_error = None;
                        self.write_run_manifest(workspace, &run_manifest).await?;
                    }
                    Err(failure) => {
                        run_manifest.hooks.push(failure.record.clone());
                        let intent = run_manifest
                            .cleanup_intent
                            .as_mut()
                            .expect("cleanup intent was initialized");
                        intent.before_remove = Some(failure.record);
                        intent.retry_count = intent.retry_count.saturating_add(1);
                        intent.last_error = Some(failure.error.to_string());
                        self.write_run_manifest(workspace, &run_manifest).await?;
                    }
                }
            }
        }

        if let Err(error) = self
            .unregister_parent_integration_worktrees(workspace, &mut run_manifest)
            .await
        {
            let intent = run_manifest
                .cleanup_intent
                .as_mut()
                .expect("cleanup intent was initialized");
            intent.retry_count = intent.retry_count.saturating_add(1);
            intent.last_error = Some(error.to_string());
            self.write_run_manifest(workspace, &run_manifest).await?;
            return Err(error);
        }

        Ok(run_manifest)
    }

    async fn unregister_parent_integration_worktrees(
        &self,
        workspace: &WorkspaceHandle,
        run_manifest: &mut RunManifest,
    ) -> Result<(), WorkspaceError> {
        let Some(_manifest) = self
            .load_manifest::<ParentExecutionManifest>(workspace, &workspace.parent_manifest_path())
            .await?
        else {
            return Ok(());
        };
        let checkout_map = self
            .load_manifest::<ParentChildCheckoutMap>(workspace, &workspace.child_checkouts_path())
            .await?
            .ok_or_else(|| {
                checkout_verification(
                    workspace.workspace_path(),
                    "parent cleanup requires its pinned child checkout map",
                )
            })?;
        for record in checkout_map.repositories.values() {
            if run_manifest.cleanup_intent.as_ref().is_some_and(|intent| {
                intent
                    .removed_integration_worktrees
                    .contains(&record.checkout_handle)
            }) {
                continue;
            }
            let source = self.validate_parent_retained_checkouts(record).await?;
            let integration =
                resolve_path_within_root(workspace.workspace_path(), &record.relative_path)?;
            let integration_text = integration.to_str().ok_or_else(|| {
                checkout_verification(&integration, "integration checkout path is not UTF-8")
            })?;
            let worktrees = self
                .git(
                    source.workspace_path(),
                    &["worktree", "list", "--porcelain"],
                )
                .await?;
            let registered = worktrees.lines().any(|line| {
                line.strip_prefix("worktree ")
                    .is_some_and(|path| path == integration_text)
            });
            if registered {
                self.git_with_isolated_hooks_and_global_config(
                    source.workspace_path(),
                    &["worktree", "remove", "--force", "--force", integration_text],
                )
                .await?;
            }
            run_manifest
                .cleanup_intent
                .as_mut()
                .expect("parent worktree cleanup requires an initialized intent")
                .removed_integration_worktrees
                .insert(record.checkout_handle.clone());
            self.write_run_manifest(workspace, run_manifest).await?;
        }
        Ok(())
    }

    async fn cleanup_generation(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<String, WorkspaceError> {
        if workspace.checkout_generation().is_some() {
            let checkout = self
                .load_manifest::<CheckoutManifest>(workspace, &workspace.checkout_manifest_path())
                .await?
                .ok_or_else(|| {
                    checkout_verification(
                        workspace.workspace_path(),
                        "cleanup target checkout manifest is missing",
                    )
                })?;
            let issue = self
                .load_manifest::<IssueManifest>(workspace, &workspace.issue_manifest_path())
                .await?
                .ok_or_else(|| {
                    checkout_verification(
                        workspace.workspace_path(),
                        "cleanup target issue manifest is missing",
                    )
                })?;
            if checkout.schema_version != 1
                || checkout.quarantined
                || issue.issue_id != workspace.issue_id()
                || issue.identifier != workspace.identifier()
                || !issue_manifest_claims_workspace(workspace, &issue)
                || !issue_manifest_owns_checkout(workspace, &issue, &checkout)
            {
                return Err(checkout_verification(
                    workspace.workspace_path(),
                    "cleanup target ownership manifests are inconsistent",
                ));
            }
            return Ok(checkout.generation);
        }
        if path_exists(workspace.workspace_path()).await?
            && let Some(parent) = self
                .load_manifest::<ParentExecutionManifest>(
                    workspace,
                    &workspace.parent_manifest_path(),
                )
                .await?
        {
            if parent.schema_version != 1
                || parent.parent_issue_id != workspace.issue_id()
                || parent.parent_identifier != workspace.identifier()
                || normalize_absolute_path(&parent.workspace_path)? != workspace.workspace_path()
            {
                return Err(checkout_verification(
                    workspace.workspace_path(),
                    "parent cleanup target manifest is inconsistent",
                ));
            }
            return Ok(format!("parent:{}", parent.hierarchy_generation));
        }
        if path_exists(workspace.workspace_path()).await? {
            let issue = self
                .load_manifest::<IssueManifest>(workspace, &workspace.issue_manifest_path())
                .await?
                .ok_or_else(|| {
                    checkout_verification(
                        workspace.workspace_path(),
                        "cleanup target issue manifest is missing",
                    )
                })?;
            if issue.issue_id != workspace.issue_id()
                || issue.identifier != workspace.identifier()
                || !issue_manifest_claims_workspace(workspace, &issue)
            {
                return Err(checkout_verification(
                    workspace.workspace_path(),
                    "cleanup target issue manifest is inconsistent",
                ));
            }
            return Ok(format!("workspace:{}", workspace.issue_id()));
        }
        Err(WorkspaceError::MissingCleanupTombstone {
            path: workspace.workspace_path().to_path_buf(),
            generation: "unknown".to_owned(),
        })
    }

    async fn matching_cleanup_tombstone(
        &self,
        workspace: &WorkspaceHandle,
        request: &CleanupRequest,
    ) -> Result<Option<CleanupTombstone>, WorkspaceError> {
        if !path_exists(&self.config.root).await? {
            return Ok(None);
        }
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let handle = self.orchestrator_state_handle(canonical_root.clone());
        let path = self.cleanup_tombstone_path(&canonical_root, workspace, &request.generation);
        let tombstone = self
            .load_manifest::<CleanupTombstone>(&handle, &path)
            .await?;
        Ok(tombstone.filter(|tombstone| {
            tombstone.schema_version == 1
                && tombstone.issue_id == workspace.issue_id()
                && tombstone.identifier == workspace.identifier()
                && tombstone.sanitized_workspace_key == workspace.workspace_key()
                && tombstone.workspace_path == workspace.workspace_path()
                && tombstone.generation == request.generation
                && tombstone.outcome == request.outcome
        }))
    }

    async fn write_cleanup_tombstone(
        &self,
        workspace: &WorkspaceHandle,
        tombstone: &CleanupTombstone,
    ) -> Result<(), WorkspaceError> {
        self.create_directory(&self.config.root).await?;
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let handle = self.orchestrator_state_handle(canonical_root.clone());
        let path = self.cleanup_tombstone_path(&canonical_root, workspace, &tombstone.generation);
        let mut sanitized = tombstone.clone();
        if let Some(hook) = sanitized.before_remove.as_mut() {
            redact_hook_execution_record(hook);
        }
        self.write_manifest_atomically(&handle, &path, &sanitized)
            .await
    }

    async fn remove_cleanup_tombstone(
        &self,
        workspace: &WorkspaceHandle,
        generation: &str,
    ) -> Result<(), WorkspaceError> {
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let path = self.cleanup_tombstone_path(&canonical_root, workspace, generation);
        match fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(WorkspaceError::WriteManifest { path, source }),
        }
    }

    fn cleanup_tombstone_path(
        &self,
        canonical_root: &Path,
        workspace: &WorkspaceHandle,
        generation: &str,
    ) -> PathBuf {
        let mut hasher = Sha256::new();
        hasher.update(workspace.issue_id().as_bytes());
        hasher.update([0]);
        hasher.update(workspace.workspace_path().as_os_str().as_encoded_bytes());
        hasher.update([0]);
        hasher.update(generation.as_bytes());
        canonical_root
            .join(".opensymphony-cleanup-tombstones")
            .join(format!("{:x}.json", hasher.finalize()))
    }

    pub async fn load_issue_manifest(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<Option<IssueManifest>, WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.load_manifest(workspace, &workspace.issue_manifest_path())
            .await
    }

    pub async fn find_workspace_by_issue_reference(
        &self,
        issue_reference: &str,
    ) -> Result<Option<WorkspaceHandle>, WorkspaceError> {
        self.create_directory(&self.config.root).await?;

        match super::workspace_path_for_root(&self.config.root, issue_reference) {
            Ok(candidate) => match self.load_workspace_from_directory(&candidate).await {
                Ok(Some((handle, manifest)))
                    if workspace_matches_issue_reference(&manifest, issue_reference) =>
                {
                    return Ok(Some(handle));
                }
                Ok(_) => {}
                Err(WorkspaceError::DecodeManifest { .. }) => {
                    if self
                        .checkout_generation_ownership_is_proven(&candidate)
                        .await?
                    {
                        self.quarantine_checkout_path(
                            &candidate,
                            "malformed retained checkout generation manifest",
                        )
                        .await?;
                    }
                }
                Err(error) => return Err(error),
            },
            Err(WorkspaceError::EmptyIdentifier | WorkspaceError::InvalidWorkspaceKey { .. }) => {}
            Err(error) => return Err(error),
        }

        let mut entries = fs::read_dir(&self.config.root).await.map_err(|source| {
            WorkspaceError::ReadDirectory {
                path: self.config.root.clone(),
                source,
            }
        })?;
        while let Some(entry) =
            entries
                .next_entry()
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: self.config.root.clone(),
                    source,
                })?
        {
            let file_type =
                entry
                    .file_type()
                    .await
                    .map_err(|source| WorkspaceError::ReadDirectory {
                        path: entry.path(),
                        source,
                    })?;
            if !file_type.is_dir() {
                continue;
            }

            match self.load_workspace_from_directory(&entry.path()).await {
                Ok(Some((handle, manifest)))
                    if workspace_matches_issue_reference(&manifest, issue_reference) =>
                {
                    return Ok(Some(handle));
                }
                Ok(_) => {}
                Err(WorkspaceError::DecodeManifest { .. }) => {
                    if self
                        .checkout_generation_ownership_is_proven(&entry.path())
                        .await?
                    {
                        self.quarantine_checkout_path(
                            &entry.path(),
                            "malformed retained checkout generation manifest",
                        )
                        .await?;
                    }
                }
                Err(error) => return Err(error),
            }
        }

        Ok(None)
    }

    pub async fn find_verified_workspace_by_issue_reference(
        &self,
        issue_reference: &str,
    ) -> Result<Option<WorkspaceHandle>, WorkspaceError> {
        let mut verification_error = None;
        for (handle, manifest) in self.list_all_workspaces().await? {
            if !workspace_matches_issue_reference(&manifest, issue_reference)
                || handle.checkout_generation().is_none()
            {
                continue;
            }
            match self.verify_checkout_for_retry(&handle).await {
                Ok(checkout) if issue_manifest_owns_checkout(&handle, &manifest, &checkout) => {
                    return Ok(Some(handle));
                }
                Ok(_) => {
                    verification_error.get_or_insert(checkout_verification(
                        handle.workspace_path(),
                        "checkout ownership manifest does not match the issue manifest",
                    ));
                }
                Err(error) => {
                    verification_error.get_or_insert(error);
                }
            }
        }
        verification_error.map_or(Ok(None), Err)
    }

    /// List all valid workspaces in the workspace root.
    pub async fn list_all_workspaces(
        &self,
    ) -> Result<Vec<(WorkspaceHandle, IssueManifest)>, WorkspaceError> {
        self.create_directory(&self.config.root).await?;
        let mut workspaces = Vec::new();
        let mut entries = fs::read_dir(&self.config.root).await.map_err(|source| {
            WorkspaceError::ReadDirectory {
                path: self.config.root.clone(),
                source,
            }
        })?;

        while let Some(entry) =
            entries
                .next_entry()
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: self.config.root.clone(),
                    source,
                })?
        {
            let file_type =
                entry
                    .file_type()
                    .await
                    .map_err(|source| WorkspaceError::ReadDirectory {
                        path: entry.path(),
                        source,
                    })?;
            if !file_type.is_dir() {
                continue;
            }

            match self.load_workspace_from_directory(&entry.path()).await {
                Ok(Some((handle, manifest))) if handle.checkout_generation().is_some() => {
                    match self
                        .load_manifest::<CheckoutManifest>(
                            &handle,
                            &handle.checkout_manifest_path(),
                        )
                        .await
                    {
                        Err(WorkspaceError::DecodeManifest { .. }) => {
                            self.quarantine_checkout_path(
                                handle.workspace_path(),
                                "malformed retained checkout generation manifest",
                            )
                            .await?;
                        }
                        Err(error) => return Err(error),
                        Ok(Some(checkout)) if checkout.quarantined => tracing::warn!(
                            path = %handle.workspace_path().display(),
                            "skipping workspace already marked quarantined during recovery"
                        ),
                        Ok(Some(checkout))
                            if issue_manifest_owns_checkout(&handle, &manifest, &checkout) =>
                        {
                            workspaces.push((handle, manifest));
                        }
                        Ok(Some(_)) => {
                            self.quarantine_checkout(
                                &handle,
                                "checkout ownership manifests do not match".to_owned(),
                            )
                            .await?;
                        }
                        Ok(None) => {}
                    }
                }
                Ok(Some((handle, manifest))) => workspaces.push((handle, manifest)),
                Ok(None) => {}
                Err(WorkspaceError::DecodeManifest { path, source }) => {
                    tracing::warn!(
                        path = %path.display(),
                        %source,
                        "skipping workspace with malformed checkout manifest during recovery"
                    );
                    if self
                        .checkout_generation_ownership_is_proven(&entry.path())
                        .await?
                    {
                        self.quarantine_checkout_path(
                            &entry.path(),
                            "malformed retained checkout generation manifest",
                        )
                        .await?;
                    }
                }
                Err(error @ WorkspaceError::CheckoutVerification { .. }) => {
                    if self
                        .checkout_generation_ownership_is_proven(&entry.path())
                        .await?
                    {
                        tracing::warn!(
                            path = %entry.path().display(),
                            %error,
                            "quarantining retained checkout generation that failed ownership validation"
                        );
                        self.quarantine_checkout_path(
                            &entry.path(),
                            "retained checkout generation failed ownership validation",
                        )
                        .await?;
                    }
                }
                Err(error @ WorkspaceError::ManagedPathSymlink { .. }) => {
                    if self
                        .checkout_generation_ownership_is_proven(&entry.path())
                        .await?
                    {
                        tracing::warn!(
                            path = %entry.path().display(),
                            %error,
                            "quarantining retained checkout generation with a symlinked managed manifest"
                        );
                        self.quarantine_checkout_path(
                            &entry.path(),
                            "retained checkout generation contains a symlinked managed manifest",
                        )
                        .await?;
                    }
                }
                Err(error @ WorkspaceError::WorkspacePathSymlink { .. }) => {
                    if self
                        .checkout_generation_ownership_is_proven(&entry.path())
                        .await?
                    {
                        tracing::warn!(
                            path = %entry.path().display(),
                            %error,
                            "quarantining retained checkout generation with a symlinked workspace path"
                        );
                        self.quarantine_checkout_path(
                            &entry.path(),
                            "retained checkout generation contains a symlinked workspace path",
                        )
                        .await?;
                    }
                }
                Err(error) => return Err(error),
            }
        }

        let parents_root = self.config.root.join("parents");
        self.reject_symlinked_path_components(&self.config.root, Path::new("parents"))
            .await?;
        let mut parent_keys = match fs::read_dir(&parents_root).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(workspaces),
            Err(source) => {
                return Err(WorkspaceError::ReadDirectory {
                    path: parents_root,
                    source,
                });
            }
        };
        while let Some(parent_key) =
            parent_keys
                .next_entry()
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: parents_root.clone(),
                    source,
                })?
        {
            if !parent_key
                .file_type()
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: parent_key.path(),
                    source,
                })?
                .is_dir()
            {
                continue;
            }
            let parent_key_path = parent_key.path();
            let mut generations = fs::read_dir(&parent_key_path).await.map_err(|source| {
                WorkspaceError::ReadDirectory {
                    path: parent_key_path.clone(),
                    source,
                }
            })?;
            while let Some(generation) =
                generations
                    .next_entry()
                    .await
                    .map_err(|source| WorkspaceError::ReadDirectory {
                        path: parent_key_path.clone(),
                        source,
                    })?
            {
                if !generation
                    .file_type()
                    .await
                    .map_err(|source| WorkspaceError::ReadDirectory {
                        path: generation.path(),
                        source,
                    })?
                    .is_dir()
                {
                    continue;
                }
                let path = generation.path();
                let loaded = match self.load_workspace_from_directory(&path).await {
                    Ok(loaded) => loaded,
                    Err(error) => {
                        tracing::warn!(
                            path = %path.display(),
                            %error,
                            "skipping invalid parent execution root during recovery"
                        );
                        continue;
                    }
                };
                let Some((handle, issue)) = loaded else {
                    continue;
                };
                let parent = match self
                    .load_manifest::<ParentExecutionManifest>(
                        &handle,
                        &handle.parent_manifest_path(),
                    )
                    .await
                {
                    Ok(Some(parent)) => parent,
                    Ok(None) => continue,
                    Err(error) => {
                        tracing::warn!(
                            path = %path.display(),
                            %error,
                            "skipping parent execution root with invalid manifest during recovery"
                        );
                        continue;
                    }
                };
                let expected_generation = generation
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse::<u64>().ok());
                let expected_key = parent_key.file_name();
                let generated_key = parent_workspace_key(&issue.identifier, &issue.issue_id).ok();
                if parent.schema_version != 1
                    || parent.parent_issue_id != issue.issue_id
                    || parent.parent_identifier != issue.identifier
                    || handle.checkout_generation().is_some()
                    || expected_generation != Some(parent.hierarchy_generation)
                    || expected_key.to_str() != Some(handle.workspace_key())
                    || generated_key.as_deref() != Some(handle.workspace_key())
                    || normalize_absolute_path(&parent.workspace_path)
                        .ok()
                        .as_deref()
                        != Some(handle.workspace_path())
                    || parent.child_checkout_map != Path::new("child-checkouts.json")
                    || parent.integration_plan != Path::new("integration-plan.md")
                    || parent.evidence_directory != Path::new("evidence")
                    || parent.repositories_directory != Path::new("repositories")
                    || path_exists(&handle.workspace_path().join(".git")).await?
                {
                    tracing::warn!(
                        path = %path.display(),
                        "skipping parent execution root with inconsistent identity during recovery"
                    );
                    continue;
                }
                workspaces.push((handle, issue));
            }
        }

        Ok(workspaces)
    }

    pub async fn write_issue_manifest(
        &self,
        workspace: &WorkspaceHandle,
        manifest: &IssueManifest,
    ) -> Result<(), WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.write_manifest(workspace, &workspace.issue_manifest_path(), manifest)
            .await
    }

    pub async fn load_run_manifest(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<Option<RunManifest>, WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.load_manifest(workspace, &workspace.run_manifest_path())
            .await
    }

    pub async fn write_run_manifest(
        &self,
        workspace: &WorkspaceHandle,
        manifest: &RunManifest,
    ) -> Result<(), WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        let mut sanitized = manifest.clone();
        sanitized.status_detail = sanitized
            .status_detail
            .as_deref()
            .map(redact_runtime_diagnostic);
        sanitized.retry_error = sanitized
            .retry_error
            .as_deref()
            .map(redact_runtime_diagnostic);
        for hook in &mut sanitized.hooks {
            redact_hook_execution_record(hook);
        }
        if let Some(cleanup) = sanitized.cleanup_intent.as_mut() {
            cleanup.last_error = cleanup.last_error.as_deref().map(redact_runtime_diagnostic);
            if let Some(hook) = cleanup.before_remove.as_mut() {
                redact_hook_execution_record(hook);
            }
        }
        self.write_manifest_atomically(workspace, &workspace.run_manifest_path(), &sanitized)
            .await
    }

    pub async fn read_text_artifact(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
    ) -> Result<Option<String>, WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        let path = self.validate_workspace_owned_path(workspace, path).await?;
        match fs::read_to_string(&path).await {
            Ok(raw) => Ok(Some(raw)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(WorkspaceError::ReadManagedFile {
                path,
                source: error,
            }),
        }
    }

    pub async fn write_text_artifact(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
        contents: &str,
    ) -> Result<(), WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.write_bytes_artifact(workspace, path, contents.as_bytes())
            .await
    }

    pub async fn write_json_artifact<T>(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
        artifact: &T,
    ) -> Result<(), WorkspaceError>
    where
        T: Serialize,
    {
        self.validate_workspace_handle(workspace).await?;
        let path = normalize_absolute_path(path)?;
        let payload = serde_json::to_vec_pretty(artifact).map_err(|error| {
            WorkspaceError::EncodeJsonArtifact {
                path: path.clone(),
                source: error,
            }
        })?;
        self.write_bytes_artifact(workspace, &path, &payload).await
    }

    pub async fn write_json_artifact_atomically<T>(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
        artifact: &T,
    ) -> Result<(), WorkspaceError>
    where
        T: Serialize,
    {
        self.validate_workspace_handle(workspace).await?;
        let path = normalize_absolute_path(path)?;
        let payload = serde_json::to_vec_pretty(artifact).map_err(|error| {
            WorkspaceError::EncodeJsonArtifact {
                path: path.clone(),
                source: error,
            }
        })?;
        self.write_bytes_artifact_atomically(workspace, &path, &payload)
            .await
    }

    /// Read the scheduler-owned state kept beside managed workspaces. The
    /// synthetic handle keeps the same containment and symlink checks as a
    /// normal workspace artifact.
    pub async fn load_orchestrator_state<T>(&self) -> Result<Option<T>, WorkspaceError>
    where
        T: DeserializeOwned,
    {
        if !path_exists(&self.config.root).await? {
            return Ok(None);
        }
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let handle = self.orchestrator_state_handle(canonical_root.clone());
        self.validate_workspace_handle(&handle).await?;
        self.load_manifest(&handle, &self.orchestrator_state_path(&canonical_root))
            .await
    }

    pub async fn write_orchestrator_state_atomically<T>(
        &self,
        state: &T,
    ) -> Result<(), WorkspaceError>
    where
        T: Serialize,
    {
        self.create_directory(&self.config.root).await?;
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let handle = self.orchestrator_state_handle(canonical_root.clone());
        self.write_json_artifact_atomically(
            &handle,
            &self.orchestrator_state_path(&canonical_root),
            state,
        )
        .await
    }

    fn orchestrator_state_handle(&self, canonical_root: PathBuf) -> WorkspaceHandle {
        WorkspaceHandle::new(
            "__opensymphony_orchestrator_state__",
            "__opensymphony_orchestrator_state__",
            "__opensymphony_orchestrator_state__",
            canonical_root,
        )
    }

    fn orchestrator_state_path(&self, canonical_root: &Path) -> PathBuf {
        canonical_root.join(".opensymphony-orchestrator-state.json")
    }

    async fn parent_child_checkout_pin_path(
        &self,
        workspace_key: &str,
        hierarchy_generation: u64,
    ) -> Result<PathBuf, WorkspaceError> {
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        Ok(canonical_root
            .join(".opensymphony-parent-pins")
            .join(workspace_key)
            .join(format!("{hierarchy_generation}.json")))
    }

    async fn write_parent_child_checkout_pin(
        &self,
        path: &Path,
        map: &ParentChildCheckoutMap,
    ) -> Result<(), WorkspaceError> {
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let handle = self.orchestrator_state_handle(canonical_root);
        self.write_json_artifact_atomically(&handle, path, map)
            .await
    }

    async fn parent_child_checkout_refresh_path(
        &self,
        workspace_key: &str,
        hierarchy_generation: u64,
    ) -> Result<PathBuf, WorkspaceError> {
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        Ok(canonical_root
            .join(".opensymphony-parent-pins")
            .join(workspace_key)
            .join(format!("{hierarchy_generation}.refresh.json")))
    }

    async fn write_parent_child_checkout_refresh(
        &self,
        workspace_key: &str,
        hierarchy_generation: u64,
        map: &ParentChildCheckoutMap,
    ) -> Result<(), WorkspaceError> {
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let handle = self.orchestrator_state_handle(canonical_root);
        let path = self
            .parent_child_checkout_refresh_path(workspace_key, hierarchy_generation)
            .await?;
        self.write_json_artifact_atomically(&handle, &path, map)
            .await
    }

    async fn load_parent_child_checkout_refresh(
        &self,
        workspace_key: &str,
        hierarchy_generation: u64,
    ) -> Result<Option<ParentChildCheckoutMap>, WorkspaceError> {
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let handle = self.orchestrator_state_handle(canonical_root);
        let path = self
            .parent_child_checkout_refresh_path(workspace_key, hierarchy_generation)
            .await?;
        self.load_manifest(&handle, &path).await
    }

    async fn remove_parent_child_checkout_refresh(
        &self,
        workspace_key: &str,
        hierarchy_generation: u64,
    ) {
        let Ok(path) = self
            .parent_child_checkout_refresh_path(workspace_key, hierarchy_generation)
            .await
        else {
            return;
        };
        if let Err(error) = fs::remove_file(&path).await
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), %error, "failed to remove completed parent refresh transaction");
        }
    }

    async fn load_parent_child_checkout_pin(
        &self,
        workspace_key: &str,
        hierarchy_generation: u64,
    ) -> Result<Option<ParentChildCheckoutMap>, WorkspaceError> {
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let handle = self.orchestrator_state_handle(canonical_root);
        let path = self
            .parent_child_checkout_pin_path(workspace_key, hierarchy_generation)
            .await?;
        self.load_manifest(&handle, &path).await
    }

    async fn remove_parent_child_checkout_pin(&self, path: &Path) {
        if let Err(error) = fs::remove_file(path).await
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(
                path = %path.display(),
                error = %error,
                "failed to remove incomplete parent checkout pin"
            );
        }
    }

    async fn release_parent_child_checkout_pins(
        &self,
        workspace: &WorkspaceHandle,
        generation: &str,
    ) -> Result<(), WorkspaceError> {
        let Some(number) = generation.strip_prefix("parent:") else {
            return Ok(());
        };
        let hierarchy_generation =
            number
                .parse::<u64>()
                .map_err(|_| WorkspaceError::CleanupGenerationMismatch {
                    path: workspace.workspace_path().to_path_buf(),
                    expected: "parent:<numeric hierarchy generation>".to_owned(),
                    actual: generation.to_owned(),
                })?;
        let root = self.canonicalize_path(&self.config.root).await?;
        let relative_dir =
            PathBuf::from(".opensymphony-parent-pins").join(workspace.workspace_key());
        let directory = resolve_path_within_root(&root, &relative_dir)?;
        self.reject_symlinked_path_components(&root, &relative_dir)
            .await?;
        for name in [
            format!("{hierarchy_generation}.json"),
            format!("{hierarchy_generation}.refresh.json"),
        ] {
            let path = directory.join(name);
            match fs::remove_file(&path).await {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(source) => return Err(WorkspaceError::RemoveWorkspace { path, source }),
            }
        }
        match fs::remove_dir(&directory).await {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
                ) => {}
            Err(source) => {
                return Err(WorkspaceError::RemoveWorkspace {
                    path: directory,
                    source,
                });
            }
        }
        Ok(())
    }

    async fn release_checkout_staging_intent(
        &self,
        workspace: &WorkspaceHandle,
        generation: &str,
    ) -> Result<(), WorkspaceError> {
        let Some(checkout_generation) = workspace.checkout_generation() else {
            return Ok(());
        };
        if checkout_generation != generation {
            return Err(WorkspaceError::CleanupGenerationMismatch {
                path: workspace.workspace_path().to_path_buf(),
                expected: checkout_generation.to_owned(),
                actual: generation.to_owned(),
            });
        }
        let root = self.canonicalize_path(&self.config.root).await?;
        let relative = PathBuf::from(".opensymphony-staging").join(format!(
            "{}--{generation}.intent.json",
            workspace.workspace_key()
        ));
        let marker_path = resolve_path_within_root(&root, &relative)?;
        self.reject_symlinked_path_components(&root, &relative)
            .await?;
        match fs::symlink_metadata(&marker_path).await {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(source) => {
                return Err(WorkspaceError::ReadManagedFile {
                    path: marker_path,
                    source,
                });
            }
            Ok(metadata) if !metadata.is_file() => {
                return Err(checkout_verification(
                    &marker_path,
                    "checkout staging intent is not a regular file",
                ));
            }
            Ok(_) => {}
        }
        let staging_root = root.join(".opensymphony-staging");
        let canonical_staging_root = self.canonicalize_path(&staging_root).await?;
        if !self
            .staging_intent_is_orphaned(&canonical_staging_root, &marker_path)
            .await?
        {
            return Err(checkout_verification(
                &marker_path,
                "checkout staging intent does not match the deleted generation",
            ));
        }
        fs::remove_file(&marker_path)
            .await
            .map_err(|source| WorkspaceError::RemoveWorkspace {
                path: marker_path,
                source,
            })?;
        Ok(())
    }

    pub async fn load_conversation_manifest(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<Option<ConversationManifest>, WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.load_manifest(workspace, &workspace.conversation_manifest_path())
            .await
    }

    pub async fn write_conversation_manifest(
        &self,
        workspace: &WorkspaceHandle,
        manifest: &ConversationManifest,
    ) -> Result<(), WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.write_manifest(workspace, &workspace.conversation_manifest_path(), manifest)
            .await
    }

    pub async fn write_prompt_capture(
        &self,
        workspace: &WorkspaceHandle,
        run: &RunDescriptor,
        descriptor: PromptCaptureDescriptor,
        prompt: &str,
    ) -> Result<PromptCaptureManifest, WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;

        let manifest = PromptCaptureManifest::new(workspace, run, descriptor, prompt);
        let archived_manifest_path =
            workspace.run_prompt_manifest_path(run.attempt, descriptor.kind, descriptor.sequence);
        let stable_manifest_path = workspace.latest_prompt_manifest_path(descriptor.kind);

        self.write_text_artifact(workspace, &manifest.archived_prompt_path, prompt)
            .await?;
        self.write_text_artifact(workspace, &manifest.stable_prompt_path, prompt)
            .await?;
        self.write_manifest(workspace, &archived_manifest_path, &manifest)
            .await?;
        self.write_manifest(workspace, &stable_manifest_path, &manifest)
            .await?;

        Ok(manifest)
    }

    pub async fn write_issue_context(
        &self,
        workspace: &WorkspaceHandle,
        artifact: &IssueContextArtifact,
    ) -> Result<(), WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.write_text_artifact(
            workspace,
            &workspace.issue_context_path(),
            &artifact.render_markdown(workspace),
        )
        .await
    }

    pub async fn load_session_context(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<Option<SessionContextArtifact>, WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.load_manifest(workspace, &workspace.session_context_path())
            .await
    }

    pub async fn write_session_context(
        &self,
        workspace: &WorkspaceHandle,
        artifact: &SessionContextArtifact,
    ) -> Result<(), WorkspaceError> {
        self.validate_workspace_handle(workspace).await?;
        self.write_manifest(workspace, &workspace.session_context_path(), artifact)
            .await
    }

    async fn upsert_issue_manifest(
        &self,
        issue: &IssueDescriptor,
        workspace: &WorkspaceHandle,
    ) -> Result<IssueManifest, WorkspaceError> {
        self.upsert_issue_manifest_at_path(issue, workspace, workspace.workspace_path())
            .await
    }

    async fn upsert_issue_manifest_at_path(
        &self,
        issue: &IssueDescriptor,
        workspace: &WorkspaceHandle,
        manifest_workspace_path: &Path,
    ) -> Result<IssueManifest, WorkspaceError> {
        let existing = match self.inspect_issue_manifest_state(issue, workspace).await? {
            ExistingIssueManifestState::Owned(manifest) => Some(manifest),
            ExistingIssueManifestState::Conflict(manifest) => {
                return Err(WorkspaceError::WorkspaceOwnershipConflict {
                    details: Box::new(WorkspaceOwnershipConflictDetails {
                        workspace: workspace.workspace_path().to_path_buf(),
                        workspace_key: workspace.workspace_key().to_string(),
                        existing_issue_id: manifest.issue_id,
                        existing_identifier: manifest.identifier,
                        requested_issue_id: issue.issue_id.clone(),
                        requested_identifier: issue.identifier.clone(),
                    }),
                });
            }
            ExistingIssueManifestState::Missing | ExistingIssueManifestState::ForeignArtifact => {
                None
            }
        };
        let now = Utc::now();
        let manifest = IssueManifest {
            issue_id: issue.issue_id.clone(),
            identifier: issue.identifier.clone(),
            title: issue.title.clone(),
            current_state: issue.current_state.clone(),
            sanitized_workspace_key: workspace.workspace_key().to_string(),
            workspace_path: manifest_workspace_path.to_path_buf(),
            created_at: existing
                .as_ref()
                .map(|manifest| manifest.created_at)
                .unwrap_or(now),
            updated_at: now,
            last_seen_tracker_refresh_at: issue.last_seen_tracker_refresh_at,
            repository_binding: issue.repository_binding.clone(),
        };

        self.write_manifest_atomically(workspace, &workspace.issue_manifest_path(), &manifest)
            .await?;
        Ok(manifest)
    }

    async fn write_after_create_receipt(
        &self,
        issue: &IssueDescriptor,
        workspace: &WorkspaceHandle,
    ) -> Result<(), WorkspaceError> {
        self.write_after_create_receipt_at_path(issue, workspace, workspace.workspace_path())
            .await
    }

    async fn write_after_create_receipt_at_path(
        &self,
        issue: &IssueDescriptor,
        workspace: &WorkspaceHandle,
        manifest_workspace_path: &Path,
    ) -> Result<(), WorkspaceError> {
        let mut receipt = AfterCreateBootstrapReceipt::new(workspace, issue);
        receipt.workspace_path = manifest_workspace_path.to_path_buf();
        self.write_json_artifact_atomically(
            workspace,
            &workspace.after_create_receipt_path(),
            &receipt,
        )
        .await
    }

    async fn bootstrap_workspace_layout(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<(), WorkspaceError> {
        for directory in [
            workspace.metadata_dir(),
            workspace.logs_dir(),
            workspace.generated_dir(),
            workspace.openhands_dir(),
            workspace.prompts_dir(),
            workspace.runs_dir(),
        ] {
            self.create_managed_directory(workspace, &directory).await?;
        }

        Ok(())
    }

    async fn inspect_issue_manifest_state(
        &self,
        issue: &IssueDescriptor,
        workspace: &WorkspaceHandle,
    ) -> Result<ExistingIssueManifestState, WorkspaceError> {
        let path = workspace.issue_manifest_path();
        let path = self.validate_workspace_owned_path(workspace, &path).await?;
        let raw = match fs::read_to_string(&path).await {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(ExistingIssueManifestState::Missing);
            }
            Err(error) => {
                return Err(WorkspaceError::ReadManifest {
                    path,
                    source: error,
                });
            }
        };

        match serde_json::from_str::<IssueManifest>(&raw) {
            Ok(manifest) => Ok(classify_issue_manifest_ownership(
                issue, workspace, manifest,
            )),
            Err(_) => Ok(ExistingIssueManifestState::ForeignArtifact),
        }
    }

    async fn inspect_after_create_receipt_state(
        &self,
        issue: &IssueDescriptor,
        workspace: &WorkspaceHandle,
    ) -> Result<ExistingReceiptState, WorkspaceError> {
        let path = workspace.after_create_receipt_path();
        let path = self.validate_workspace_owned_path(workspace, &path).await?;
        let raw = match fs::read_to_string(&path).await {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(ExistingReceiptState::Missing);
            }
            Err(error) => {
                return Err(WorkspaceError::ReadManifest {
                    path,
                    source: error,
                });
            }
        };

        match serde_json::from_str::<AfterCreateBootstrapReceipt>(&raw) {
            Ok(receipt) => Ok(classify_after_create_receipt_ownership(
                issue, workspace, receipt,
            )),
            Err(_) => Ok(ExistingReceiptState::ForeignArtifact),
        }
    }

    async fn inspect_workspace_state(
        &self,
        issue: &IssueDescriptor,
        workspace: &WorkspaceHandle,
    ) -> Result<ExistingWorkspaceState, WorkspaceError> {
        let issue_manifest_state = self.inspect_issue_manifest_state(issue, workspace).await?;
        let issue_manifest_is_foreign = matches!(
            issue_manifest_state,
            ExistingIssueManifestState::ForeignArtifact
        );
        match issue_manifest_state {
            ExistingIssueManifestState::Owned(_) => return Ok(ExistingWorkspaceState::Owned),
            ExistingIssueManifestState::Conflict(manifest) => {
                return Ok(ExistingWorkspaceState::Conflict(
                    ownership_claim_from_issue_manifest(manifest),
                ));
            }
            ExistingIssueManifestState::Missing | ExistingIssueManifestState::ForeignArtifact => {}
        }

        let receipt_state = self
            .inspect_after_create_receipt_state(issue, workspace)
            .await?;
        match receipt_state {
            ExistingReceiptState::Owned => Ok(ExistingWorkspaceState::AfterCreateCompleted),
            ExistingReceiptState::Conflict(receipt) => Ok(ExistingWorkspaceState::Conflict(
                ownership_claim_from_after_create_receipt(*receipt),
            )),
            ExistingReceiptState::ForeignArtifact => Ok(ExistingWorkspaceState::ForeignArtifact),
            ExistingReceiptState::Missing => {
                if issue_manifest_is_foreign {
                    Ok(ExistingWorkspaceState::ForeignArtifact)
                } else {
                    Ok(ExistingWorkspaceState::Missing)
                }
            }
        }
    }

    async fn load_workspace_from_directory(
        &self,
        workspace_path: &Path,
    ) -> Result<Option<(WorkspaceHandle, IssueManifest)>, WorkspaceError> {
        self.reject_symlinked_workspace_root(workspace_path).await?;
        if !path_exists(workspace_path).await? {
            return Ok(None);
        }

        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let canonical_workspace = self.canonicalize_path(workspace_path).await?;
        ensure_descendant(&canonical_root, &canonical_workspace)?;

        let issue_manifest_path = canonical_workspace.join(".opensymphony").join("issue.json");
        if is_published_checkout_generation_directory(workspace_path)
            && !path_exists(&issue_manifest_path).await?
        {
            if let Some(manifest) = self
                .receipt_owned_issue_manifest(&canonical_workspace)
                .await?
            {
                let handle = WorkspaceHandle::new(
                    manifest.issue_id.clone(),
                    manifest.identifier.clone(),
                    manifest.sanitized_workspace_key.clone(),
                    canonical_workspace.clone(),
                );
                let handle = match self
                    .load_manifest::<CheckoutManifest>(&handle, &handle.checkout_manifest_path())
                    .await?
                {
                    Some(checkout) => handle.with_checkout_generation(checkout.generation),
                    None => published_checkout_generation(&canonical_workspace)
                        .map_or(handle.clone(), |generation| {
                            handle.with_checkout_generation(generation)
                        }),
                };
                tracing::warn!(
                    path = %canonical_workspace.display(),
                    issue = %manifest.identifier,
                    "preserving receipt-owned published checkout generation for recovery"
                );
                return Ok(Some((handle, manifest)));
            }
            let generation = published_checkout_generation(&canonical_workspace);
            let has_published_marker = match generation.as_deref() {
                Some(generation) => {
                    self.published_checkout_ownership_marker(&canonical_workspace, generation)
                        .await
                }
                None => false,
            };
            let has_staging_intent = self
                .staging_intent_claims_published_path(&canonical_workspace)
                .await?;
            if has_staging_intent {
                tracing::warn!(
                    path = %canonical_workspace.display(),
                    "preserving published checkout generation with an ownership marker"
                );
            } else if has_published_marker {
                tracing::warn!(
                    path = %canonical_workspace.display(),
                    "sweeping incomplete published checkout generation with an ownership marker"
                );
                self.remove_incomplete_published_checkout(&canonical_workspace)
                    .await?;
            } else {
                tracing::warn!(
                    path = %canonical_workspace.display(),
                    "preserving generation-shaped directory without an ownership marker"
                );
            }
            return Ok(None);
        }
        let raw = match fs::read_to_string(&issue_manifest_path).await {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let checkout_manifest_path = canonical_workspace
                    .join(".opensymphony")
                    .join("checkout.json");
                if path_exists(&checkout_manifest_path).await? {
                    return Err(missing_manifest_error(issue_manifest_path));
                }
                return Ok(None);
            }
            Err(source) => {
                return Err(WorkspaceError::ReadManifest {
                    path: issue_manifest_path,
                    source,
                });
            }
        };
        let manifest = match serde_json::from_str::<IssueManifest>(&raw) {
            Ok(manifest) => manifest,
            Err(source) => {
                let checkout_manifest_path = canonical_workspace
                    .join(".opensymphony")
                    .join("checkout.json");
                if path_exists(&checkout_manifest_path).await? {
                    return Err(WorkspaceError::DecodeManifest {
                        path: issue_manifest_path,
                        source,
                    });
                }
                return Ok(None);
            }
        };

        let handle = WorkspaceHandle::new(
            manifest.issue_id.clone(),
            manifest.identifier.clone(),
            manifest.sanitized_workspace_key.clone(),
            canonical_workspace,
        );
        if !issue_manifest_claims_workspace(&handle, &manifest) {
            let checkout_manifest_path = handle.checkout_manifest_path();
            if path_exists(&checkout_manifest_path).await?
                || is_generation_shaped_directory(workspace_path, &manifest.sanitized_workspace_key)
            {
                return Err(checkout_verification(
                    workspace_path,
                    "issue manifest ownership does not match published checkout",
                ));
            }
            return Ok(None);
        }

        let handle = match self
            .load_manifest::<CheckoutManifest>(&handle, &handle.checkout_manifest_path())
            .await
        {
            Ok(Some(checkout)) => handle.with_checkout_generation(checkout.generation),
            Ok(None)
                if is_generation_shaped_directory(
                    workspace_path,
                    &manifest.sanitized_workspace_key,
                ) =>
            {
                return Err(missing_manifest_error(handle.checkout_manifest_path()));
            }
            Ok(None) => handle,
            Err(error @ WorkspaceError::DecodeManifest { .. })
                if workspace_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with(&format!("{}--", manifest.sanitized_workspace_key))
                    }) =>
            {
                return Err(error);
            }
            Err(WorkspaceError::DecodeManifest { .. }) => handle,
            Err(error) => return Err(error),
        };

        Ok(Some((handle, manifest)))
    }

    async fn receipt_owned_issue_manifest(
        &self,
        workspace_path: &Path,
    ) -> Result<Option<IssueManifest>, WorkspaceError> {
        let receipt_path = workspace_path.join(".opensymphony.after_create.json");
        let raw = match fs::read_to_string(&receipt_path).await {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(WorkspaceError::ReadManifest {
                    path: receipt_path,
                    source,
                });
            }
        };
        let receipt = match serde_json::from_str::<AfterCreateBootstrapReceipt>(&raw) {
            Ok(receipt) => receipt,
            Err(_) => return Ok(None),
        };
        let handle = WorkspaceHandle::new(
            receipt.issue_id.clone(),
            receipt.identifier.clone(),
            receipt.sanitized_workspace_key.clone(),
            workspace_path.to_path_buf(),
        );
        if !after_create_receipt_claims_workspace(&handle, &receipt) {
            return Ok(None);
        }
        Ok(Some(IssueManifest {
            issue_id: receipt.issue_id,
            identifier: receipt.identifier,
            title: String::new(),
            current_state: String::new(),
            sanitized_workspace_key: receipt.sanitized_workspace_key,
            workspace_path: receipt.workspace_path,
            created_at: receipt.completed_at,
            updated_at: receipt.completed_at,
            last_seen_tracker_refresh_at: None,
            repository_binding: receipt
                .repository_binding
                .map(crate::opensymphony_domain::RepositoryBindingOutcome::Resolved),
        }))
    }

    async fn published_checkout_ownership_marker(
        &self,
        workspace_path: &Path,
        generation: &str,
    ) -> bool {
        let path = workspace_path.join(".opensymphony").join("checkout.json");
        let Ok(raw) = fs::read_to_string(path).await else {
            return false;
        };
        let Ok(manifest) = serde_json::from_str::<CheckoutManifest>(&raw) else {
            return false;
        };
        let path_matches = self.canonicalize_path(&manifest.workspace_path).await.ok()
            == self.canonicalize_path(workspace_path).await.ok();
        manifest.schema_version == 1
            && !manifest.quarantined
            && manifest.generation == generation
            && path_matches
    }

    async fn staging_intent_claims_published_path(
        &self,
        workspace_path: &Path,
    ) -> Result<bool, WorkspaceError> {
        let Some((workspace_key, generation)) = staging_generation_identity(workspace_path) else {
            return Ok(false);
        };
        let staging_root = self.config.root.join(".opensymphony-staging");
        let staging_path = staging_root.join(
            workspace_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default(),
        );
        let marker_path = staging_intent_marker_path(&staging_root, &staging_path);
        let Ok(raw) = fs::read_to_string(marker_path).await else {
            return Ok(false);
        };
        let Ok(marker) = serde_json::from_str::<StagingIntentMarker>(&raw) else {
            return Ok(false);
        };
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let canonical_workspace = self.canonicalize_path(workspace_path).await?;
        let canonical_published = if let Some(path) = marker.published_path.as_deref() {
            Some(self.canonicalize_path(path).await?)
        } else {
            None
        };
        let marker_matches = marker.schema_version == 1
            && marker.generation == generation
            && marker.workspace_key == workspace_key
            && marker.staging_path == staging_path
            && canonical_published.as_deref() == Some(canonical_workspace.as_path())
            && ensure_descendant(&canonical_root, &canonical_workspace).is_ok();
        if !marker_matches {
            return Ok(false);
        }
        if self
            .receipt_owned_issue_manifest(&canonical_workspace)
            .await?
            .is_some()
        {
            return Ok(true);
        }
        self.published_checkout_has_complete_ownership(&canonical_workspace, &generation)
            .await
    }

    async fn published_checkout_has_complete_ownership(
        &self,
        workspace_path: &Path,
        generation: &str,
    ) -> Result<bool, WorkspaceError> {
        let canonical_workspace = self.canonicalize_path(workspace_path).await?;
        let issue_manifest_path = canonical_workspace.join(".opensymphony").join("issue.json");
        let checkout_manifest_path = canonical_workspace
            .join(".opensymphony")
            .join("checkout.json");
        let issue_manifest = match fs::read_to_string(&issue_manifest_path).await {
            Ok(raw) => match serde_json::from_str::<IssueManifest>(&raw) {
                Ok(manifest) => manifest,
                Err(_) => return Ok(false),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(source) => {
                return Err(WorkspaceError::ReadManifest {
                    path: issue_manifest_path,
                    source,
                });
            }
        };
        let checkout_manifest = match fs::read_to_string(&checkout_manifest_path).await {
            Ok(raw) => match serde_json::from_str::<CheckoutManifest>(&raw) {
                Ok(manifest) => manifest,
                Err(_) => return Ok(false),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(source) => {
                return Err(WorkspaceError::ReadManifest {
                    path: checkout_manifest_path,
                    source,
                });
            }
        };
        let handle = WorkspaceHandle::new(
            issue_manifest.issue_id.clone(),
            issue_manifest.identifier.clone(),
            issue_manifest.sanitized_workspace_key.clone(),
            canonical_workspace,
        )
        .with_checkout_generation(generation.to_owned());
        Ok(
            issue_manifest_owns_checkout(&handle, &issue_manifest, &checkout_manifest)
                && checkout_manifest.schema_version == 1
                && checkout_manifest.generation == generation
                && !checkout_manifest.quarantined,
        )
    }

    async fn checkout_generation_ownership_is_proven(
        &self,
        workspace_path: &Path,
    ) -> Result<bool, WorkspaceError> {
        if self
            .receipt_owned_issue_manifest(workspace_path)
            .await?
            .is_some()
        {
            return Ok(true);
        }
        let Some(generation) = published_checkout_generation(workspace_path) else {
            return Ok(false);
        };
        let proven = self
            .published_checkout_ownership_marker(workspace_path, &generation)
            .await;
        Ok(proven)
    }

    async fn execute_hook(
        &self,
        kind: HookKind,
        workspace: &WorkspaceHandle,
    ) -> Result<Option<HookExecutionRecord>, Box<HookFailure>> {
        let Some(hook) = self.hook_definition(kind) else {
            return Ok(None);
        };
        let cwd = self.resolve_hook_cwd(workspace, kind, hook).await?;
        let mut command = build_shell_command(&hook.command);
        configure_process_group(&mut command);
        command
            .current_dir(&cwd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for variable in &self.checkout_credential_envs {
            command.env_remove(variable);
        }
        sanitize_git_environment(&mut command);
        command.env_remove("GIT_OBJECT_DIRECTORY");
        command.env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES");

        let started_at = Utc::now();
        let started = Instant::now();
        let output = run_hook_command(command, self.config.hooks.timeout)
            .await
            .map_err(|error| {
                Box::new(HookFailure {
                    error: WorkspaceError::LaunchHook {
                        hook: kind,
                        cwd: cwd.clone(),
                        source: error,
                    },
                    record: HookExecutionRecord {
                        kind,
                        command: hook.command.clone(),
                        cwd: cwd.clone(),
                        best_effort: !kind.is_required(),
                        status: HookExecutionStatus::Failed,
                        started_at,
                        finished_at: Utc::now(),
                        duration_ms: started.elapsed().as_millis() as u64,
                        exit_code: None,
                        stdout: String::new(),
                        stderr: String::new(),
                    },
                })
            })?;
        let finished_at = Utc::now();
        let duration_ms = started.elapsed().as_millis() as u64;

        match output {
            HookCommandOutput::Completed(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                let exit_code = output.status.code();

                if output.status.success() {
                    Ok(Some(HookExecutionRecord {
                        kind,
                        command: hook.command.clone(),
                        cwd,
                        best_effort: !kind.is_required(),
                        status: HookExecutionStatus::Succeeded,
                        started_at,
                        finished_at,
                        duration_ms,
                        exit_code,
                        stdout,
                        stderr,
                    }))
                } else {
                    let record = HookExecutionRecord {
                        kind,
                        command: hook.command.clone(),
                        cwd,
                        best_effort: !kind.is_required(),
                        status: HookExecutionStatus::Failed,
                        started_at,
                        finished_at,
                        duration_ms,
                        exit_code,
                        stdout: stdout.clone(),
                        stderr: stderr.clone(),
                    };
                    Err(Box::new(HookFailure {
                        error: WorkspaceError::HookFailed {
                            hook: kind,
                            command: hook.command.clone(),
                            exit_code,
                            stdout,
                            stderr,
                        },
                        record,
                    }))
                }
            }
            HookCommandOutput::TimedOut { stdout, stderr } => Err(Box::new(HookFailure {
                error: WorkspaceError::HookTimedOut {
                    hook: kind,
                    command: hook.command.clone(),
                    timeout: self.config.hooks.timeout,
                },
                record: HookExecutionRecord {
                    kind,
                    command: hook.command.clone(),
                    cwd,
                    best_effort: !kind.is_required(),
                    status: HookExecutionStatus::TimedOut,
                    started_at,
                    finished_at,
                    duration_ms,
                    exit_code: None,
                    stdout,
                    stderr,
                },
            })),
        }
    }

    fn hook_definition(&self, kind: HookKind) -> Option<&HookDefinition> {
        match kind {
            HookKind::AfterCreate => self.config.hooks.after_create.as_ref(),
            HookKind::BeforeRun => self.config.hooks.before_run.as_ref(),
            HookKind::AfterRun => self.config.hooks.after_run.as_ref(),
            HookKind::BeforeRemove => self.config.hooks.before_remove.as_ref(),
        }
    }

    async fn resolve_hook_cwd(
        &self,
        workspace: &WorkspaceHandle,
        kind: HookKind,
        hook: &HookDefinition,
    ) -> Result<PathBuf, Box<HookFailure>> {
        let workspace_path = workspace.workspace_path().to_path_buf();
        let cwd = match hook.cwd.as_ref() {
            Some(cwd) => {
                let lexical_cwd =
                    resolve_path_within_root(&workspace_path, cwd).map_err(|error| {
                        let escaped = match &error {
                            WorkspaceError::PathEscape { path, .. } => path.clone(),
                            _ => cwd.clone(),
                        };

                        Box::new(HookFailure {
                            error: WorkspaceError::HookPathEscape {
                                hook: kind,
                                workspace: workspace_path.clone(),
                                cwd: escaped.clone(),
                            },
                            record: HookExecutionRecord {
                                kind,
                                command: hook.command.clone(),
                                cwd: escaped,
                                best_effort: !kind.is_required(),
                                status: HookExecutionStatus::Failed,
                                started_at: Utc::now(),
                                finished_at: Utc::now(),
                                duration_ms: 0,
                                exit_code: None,
                                stdout: String::new(),
                                stderr: String::new(),
                            },
                        })
                    })?;

                let canonical_cwd = fs::canonicalize(&lexical_cwd).await.map_err(|error| {
                    Box::new(HookFailure {
                        error: WorkspaceError::LaunchHook {
                            hook: kind,
                            cwd: lexical_cwd.clone(),
                            source: error,
                        },
                        record: HookExecutionRecord {
                            kind,
                            command: hook.command.clone(),
                            cwd: lexical_cwd.clone(),
                            best_effort: !kind.is_required(),
                            status: HookExecutionStatus::Failed,
                            started_at: Utc::now(),
                            finished_at: Utc::now(),
                            duration_ms: 0,
                            exit_code: None,
                            stdout: String::new(),
                            stderr: String::new(),
                        },
                    })
                })?;

                ensure_descendant(&workspace_path, &canonical_cwd).map_err(|_| {
                    Box::new(HookFailure {
                        error: WorkspaceError::HookPathEscape {
                            hook: kind,
                            workspace: workspace_path.clone(),
                            cwd: canonical_cwd.clone(),
                        },
                        record: HookExecutionRecord {
                            kind,
                            command: hook.command.clone(),
                            cwd: canonical_cwd.clone(),
                            best_effort: !kind.is_required(),
                            status: HookExecutionStatus::Failed,
                            started_at: Utc::now(),
                            finished_at: Utc::now(),
                            duration_ms: 0,
                            exit_code: None,
                            stdout: String::new(),
                            stderr: String::new(),
                        },
                    })
                })?;

                canonical_cwd
            }
            None => workspace_path,
        };

        Ok(cwd)
    }

    async fn validate_workspace_handle(
        &self,
        workspace: &WorkspaceHandle,
    ) -> Result<(), WorkspaceError> {
        self.reject_symlinked_workspace_root(workspace.workspace_path())
            .await?;
        let canonical_root = self.canonicalize_path(&self.config.root).await?;
        let canonical_workspace = self.canonicalize_path(workspace.workspace_path()).await?;
        ensure_descendant(&canonical_root, &canonical_workspace)
    }

    async fn create_directory(&self, path: &Path) -> Result<(), WorkspaceError> {
        fs::create_dir_all(path)
            .await
            .map_err(|error| WorkspaceError::CreateDirectory {
                path: path.to_path_buf(),
                source: error,
            })
    }

    async fn create_managed_directory(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
    ) -> Result<(), WorkspaceError> {
        let path = self.validate_workspace_owned_path(workspace, path).await?;
        self.create_directory(&path).await?;
        self.validate_workspace_owned_path(workspace, &path).await?;
        Ok(())
    }

    async fn canonicalize_path(&self, path: &Path) -> Result<PathBuf, WorkspaceError> {
        fs::canonicalize(path)
            .await
            .map_err(|error| WorkspaceError::Canonicalize {
                path: path.to_path_buf(),
                source: error,
            })
    }

    async fn reject_symlinked_workspace_root(&self, path: &Path) -> Result<(), WorkspaceError> {
        match fs::symlink_metadata(path).await {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                Err(WorkspaceError::WorkspacePathSymlink {
                    path: path.to_path_buf(),
                })
            }
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(WorkspaceError::Canonicalize {
                path: path.to_path_buf(),
                source: error,
            }),
        }
    }

    async fn reject_symlinked_path_components(
        &self,
        root: &Path,
        relative: &Path,
    ) -> Result<(), WorkspaceError> {
        let mut current = root.to_path_buf();
        for component in relative.components() {
            let std::path::Component::Normal(component) = component else {
                continue;
            };
            current.push(component);
            match fs::symlink_metadata(&current).await {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(WorkspaceError::InstructionPathEscape { path: current });
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(source) => {
                    return Err(WorkspaceError::ReadManagedFile {
                        path: current,
                        source,
                    });
                }
            }
        }
        Ok(())
    }

    async fn load_manifest<T>(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
    ) -> Result<Option<T>, WorkspaceError>
    where
        T: DeserializeOwned,
    {
        let path = self.validate_workspace_owned_path(workspace, path).await?;
        let raw = match fs::read_to_string(&path).await {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(WorkspaceError::ReadManifest {
                    path: path.to_path_buf(),
                    source: error,
                });
            }
        };

        serde_json::from_str(&raw)
            .map(Some)
            .map_err(|error| WorkspaceError::DecodeManifest {
                path: path.to_path_buf(),
                source: error,
            })
    }

    async fn write_manifest<T>(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
        manifest: &T,
    ) -> Result<(), WorkspaceError>
    where
        T: Serialize,
    {
        if let Some(parent) = path.parent() {
            self.create_managed_directory(workspace, parent).await?;
        }
        let path = self.validate_workspace_owned_path(workspace, path).await?;

        let payload = serde_json::to_vec_pretty(manifest).map_err(|error| {
            WorkspaceError::EncodeManifest {
                path: path.clone(),
                source: error,
            }
        })?;

        fs::write(&path, payload)
            .await
            .map_err(|error| WorkspaceError::WriteManifest {
                path,
                source: error,
            })
    }

    async fn write_manifest_atomically<T>(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
        manifest: &T,
    ) -> Result<(), WorkspaceError>
    where
        T: Serialize,
    {
        if let Some(parent) = path.parent() {
            self.create_managed_directory(workspace, parent).await?;
        }
        let path = self.validate_workspace_owned_path(workspace, path).await?;
        let payload = serde_json::to_vec_pretty(manifest).map_err(|error| {
            WorkspaceError::EncodeManifest {
                path: path.clone(),
                source: error,
            }
        })?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("manifest.json");
        let temporary_path = path.with_file_name(format!(".{file_name}.tmp-{}", Uuid::new_v4()));
        let temporary_path = self
            .validate_workspace_owned_path(workspace, &temporary_path)
            .await?;
        if let Err(source) = fs::write(&temporary_path, payload).await {
            let _ = fs::remove_file(&temporary_path).await;
            return Err(WorkspaceError::WriteManifest { path, source });
        }
        if let Err(source) = replace_staged_path(&temporary_path, &path).await {
            let _ = fs::remove_file(&temporary_path).await;
            return Err(WorkspaceError::WriteManifest { path, source });
        }
        Ok(())
    }

    async fn write_bytes_artifact(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
        payload: &[u8],
    ) -> Result<(), WorkspaceError> {
        if let Some(parent) = path.parent() {
            self.create_managed_directory(workspace, parent).await?;
        }
        let path = self.validate_workspace_owned_path(workspace, path).await?;

        fs::write(&path, payload)
            .await
            .map_err(|error| WorkspaceError::WriteArtifact {
                path,
                source: error,
            })
    }

    async fn write_bytes_artifact_atomically(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
        payload: &[u8],
    ) -> Result<(), WorkspaceError> {
        if let Some(parent) = path.parent() {
            self.create_managed_directory(workspace, parent).await?;
        }
        let path = self.validate_workspace_owned_path(workspace, path).await?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("artifact.json");
        let temporary_path = path.with_file_name(format!(".{file_name}.tmp-{}", Uuid::new_v4()));
        let temporary_path = self
            .validate_workspace_owned_path(workspace, &temporary_path)
            .await?;
        if let Err(source) = fs::write(&temporary_path, payload).await {
            let _ = fs::remove_file(&temporary_path).await;
            return Err(WorkspaceError::WriteArtifact { path, source });
        }
        if let Err(source) = replace_staged_path(&temporary_path, &path).await {
            let _ = fs::remove_file(&temporary_path).await;
            return Err(WorkspaceError::WriteArtifact { path, source });
        }
        Ok(())
    }

    pub(crate) async fn validate_workspace_owned_path(
        &self,
        workspace: &WorkspaceHandle,
        path: &Path,
    ) -> Result<PathBuf, WorkspaceError> {
        let normalized = normalize_absolute_path(path)?;
        ensure_descendant(workspace.workspace_path(), &normalized)?;

        let relative = normalized
            .strip_prefix(workspace.workspace_path())
            .expect("managed workspace paths should remain within the workspace");
        let mut current = workspace.workspace_path().to_path_buf();

        for component in relative.components() {
            current.push(component.as_os_str());

            match fs::symlink_metadata(&current).await {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(WorkspaceError::ManagedPathSymlink {
                        path: current.clone(),
                    });
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => {
                    return Err(WorkspaceError::Canonicalize {
                        path: current.clone(),
                        source: error,
                    });
                }
            }
        }

        Ok(normalized)
    }
}

pub fn compose_terminal_prompt(
    central_procedure: &str,
    task_facts: &str,
    checkout_facts: &str,
    repository_instructions: Option<&str>,
    capabilities: &str,
) -> String {
    let repository_section = repository_instructions
        .filter(|instructions| !instructions.trim().is_empty())
        .unwrap_or("No repository-specific instructions were selected.");
    format!(
        "## Central Execution Procedure\n\n{central_procedure}\n\n## Task Facts\n\n{task_facts}\n\n## Verified Checkout\n\n{checkout_facts}\n\n## Repository Instructions\n\n{repository_section}\n\n## Runtime Capabilities\n\n{capabilities}\n"
    )
}

pub fn compose_parent_prompt(
    central_procedure: &str,
    task_facts: &str,
    envelope: &ParentRuntimeEnvelope,
    integration_instructions: Option<&str>,
    repository_instructions: &BTreeMap<String, String>,
) -> String {
    let checkout_map = envelope
        .checkouts
        .values()
        .map(|checkout| {
            format!(
                "- handle={} repository={} path={} branch={} commit={}",
                checkout.checkout_handle,
                checkout.repository_id,
                checkout.relative_path.display(),
                checkout.target_branch,
                checkout.target_commit
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let integration = integration_instructions
        .filter(|instructions| !instructions.trim().is_empty())
        .unwrap_or("No project-set integration instructions were configured.");
    let repositories = repository_instructions
        .iter()
        .map(|(repository_id, instructions)| {
            format!("### Repository `{repository_id}`\n\n{instructions}")
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let repositories = if repositories.is_empty() {
        "No repository-specific instructions were selected.".to_owned()
    } else {
        repositories
    };
    let verification_commits = envelope
        .checkouts
        .values()
        .map(|checkout| {
            format!(
                "    \"{}\": \"{}\"",
                checkout.repository_id, checkout.target_commit
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "## Central Execution Procedure\n\n{central_procedure}\n\n## Parent Task Facts\n\n{task_facts}\n\n## Verified Child Checkout Map\n\nParent root: {}\nHierarchy generation: {}\n{}\n\n## Project-set Integration Instructions\n\n{}\n\n## Repository Instructions by Canonical ID\n\n{}\n\n## Final Verification Receipt\n\nRun the final integration check as one bounded foreground command from the parent root or one named checkout. Do not leave background processes running. After it exits, atomically write `evidence/final-verification.json` with this shape. `command` must be the exact shell command observed by the harness and `root` is `parent_root` or a verified checkout handle:\n\n```json\n{{\n  \"schema_version\": 1,\n  \"run_id\": \"{}\",\n  \"attempt\": {},\n  \"hierarchy_generation\": {},\n  \"repository_commits\": {{\n{}\n  }},\n  \"command\": \"cargo test\",\n  \"root\": \"parent_root\",\n  \"repair_repository_id\": null\n}}\n```\n\nIf the selected check fails because one repository needs a code repair, replace `null` with its exact canonical repository ID without editing the checkout. OpenSymphony will create the verified repair branch and resume this conversation with repair instructions. This field is only a repair request; OpenSymphony owns every Git and provider receipt. Use the exact inspected commits and the real verification command. The file only selects harness-observed evidence: OpenSymphony takes timing, exit status, bounded output, process ownership, and teardown from runtime command events. A successful harness turn or an unobserved command does not complete the parent.\n\n## Runtime Capabilities\n\nharness={} cwd={} requested_scope={} containment={}\n",
        envelope.workspace_path.display(),
        envelope.hierarchy_generation,
        checkout_map,
        integration,
        repositories,
        envelope.run_id,
        envelope.attempt,
        envelope.hierarchy_generation,
        verification_commits,
        envelope.harness,
        envelope.workspace_path.display(),
        envelope.requested_execution_scope,
        envelope.effective_containment,
    )
}

/// Current attempt facts for a reused parent conversation. This deliberately
/// excludes the full workflow and repository instructions already supplied to
/// the conversation, while refreshing the run-bound receipt contract.
pub fn compose_parent_continuation_prompt(envelope: &ParentRuntimeEnvelope) -> String {
    let verification_commits = envelope
        .checkouts
        .values()
        .map(|checkout| {
            format!(
                "    \"{}\": \"{}\"",
                checkout.repository_id, checkout.target_commit
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "## Current Parent Verification Attempt\n\nThis continuation is bound to run `{}` attempt {} and hierarchy generation {}. Run the final integration check as one bounded foreground command from the parent root or one named checkout. After it exits, atomically write `evidence/final-verification.json` with the exact observed command and verified root:\n\n```json\n{{\n  \"schema_version\": 1,\n  \"run_id\": \"{}\",\n  \"attempt\": {},\n  \"hierarchy_generation\": {},\n  \"repository_commits\": {{\n{}\n  }},\n  \"command\": \"cargo test\",\n  \"root\": \"parent_root\",\n  \"repair_repository_id\": null\n}}\n```\n\nIf the selected check fails because one repository needs a code repair, replace `null` with its exact canonical repository ID without editing the checkout. OpenSymphony will create the verified repair branch and resume this conversation with repair instructions. This field is only a repair request; OpenSymphony owns every Git and provider receipt. The file only selects harness-observed evidence. OpenSymphony takes timing, exit status, bounded output, process ownership, and teardown from runtime command events.\n",
        envelope.run_id,
        envelope.attempt,
        envelope.hierarchy_generation,
        envelope.run_id,
        envelope.attempt,
        envelope.hierarchy_generation,
        verification_commits,
    )
}

fn parent_checkout_handle(repository_id: &str, hierarchy_generation: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(repository_id.as_bytes());
    hasher.update([0]);
    hasher.update(hierarchy_generation.to_le_bytes());
    format!("checkout-{}", &format!("{:x}", hasher.finalize())[..16])
}

fn render_parent_integration_plan(map: &ParentChildCheckoutMap) -> String {
    let repositories = map
        .repositories
        .values()
        .map(|checkout| {
            format!(
                "- `{}` via `{}` at `{}`",
                checkout.repository_id, checkout.checkout_handle, checkout.target_commit
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "# Parent Integration Plan\n\nHierarchy generation: {}\n\n{}\n",
        map.hierarchy_generation, repositories
    )
}

fn is_workflow_instruction_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("WORKFLOW.md"))
}

async fn run_hook_command(
    mut command: Command,
    timeout_duration: Duration,
) -> io::Result<HookCommandOutput> {
    let mut child = command.spawn()?;
    let process_id = child.id();
    let stdout_task = tokio::spawn(read_child_pipe(child.stdout.take()));
    let stderr_task = tokio::spawn(read_child_pipe(child.stderr.take()));

    match timeout(timeout_duration, child.wait()).await {
        Ok(status) => {
            let status = status?;
            let stdout = join_child_pipe(stdout_task).await?;
            let stderr = join_child_pipe(stderr_task).await?;

            Ok(HookCommandOutput::Completed(std::process::Output {
                status,
                stdout,
                stderr,
            }))
        }
        Err(_) => {
            terminate_process_tree(&mut child, process_id).await?;
            let _ = child.wait().await?;
            let stdout = join_child_pipe(stdout_task).await?;
            let stderr = join_child_pipe(stderr_task).await?;

            Ok(HookCommandOutput::TimedOut {
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
            })
        }
    }
}

#[derive(Debug)]
struct GitFacts {
    branch: String,
    head: String,
    shallow: bool,
    clean: bool,
}

/// Splits the output of a multi-option `git rev-parse` into exactly `N`
/// answers, one per line. Returns `None` when the line count differs, for
/// example because a path contains a newline, so callers fail closed.
fn rev_parse_lines<const N: usize>(output: &str) -> Option<[&str; N]> {
    let lines = output.lines().collect::<Vec<_>>();
    lines.try_into().ok()
}

fn checkout_verification(path: &Path, reason: &str) -> WorkspaceError {
    WorkspaceError::CheckoutVerification {
        path: path.to_path_buf(),
        generation: "unknown".to_owned(),
        reason: reason.to_owned(),
    }
}

fn ssh_agent_socket_is_usable() -> bool {
    let Some(value) = std::env::var_os(SSH_AUTH_SOCK_ENV) else {
        return false;
    };
    ssh_agent_socket_path_is_usable(Path::new(&value))
}

fn ssh_agent_socket_path_is_usable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        std::fs::metadata(path).is_ok_and(|metadata| metadata.file_type().is_socket())
    }
    #[cfg(windows)]
    {
        windows_named_pipe_path(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

#[cfg(any(windows, test))]
fn windows_named_pipe_path(path: &Path) -> bool {
    let Some(path) = path.to_str() else {
        return false;
    };
    let prefix = r"\\.\pipe\";
    path.len() > prefix.len()
        && path
            .get(..prefix.len())
            .is_some_and(|value| value.eq_ignore_ascii_case(prefix))
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn relative_git_remote(remote: &str) -> bool {
    // A colon before the first slash denotes a transport URL or SCP
    // shorthand. A colon after a slash can be part of a local filename.
    Path::new(remote).is_relative()
        && !remote
            .split('/')
            .next()
            .is_some_and(|part| part.contains(':'))
}

fn code_fetch_diagnostic(error: &str) -> &'static str {
    let detail = error.to_ascii_lowercase();
    if detail.contains("rate limit") || detail.contains("429") {
        "Git provider rate limited the fetch. Retrying automatically."
    } else if detail.contains("credential provider")
        || detail.contains("authentication")
        || detail.contains("permission denied")
        || detail.contains("ssh_auth_sock")
        || detail.contains("could not read username")
    {
        "Checkout credential unavailable. Check the repository credential or SSH agent."
    } else {
        "Cannot verify target. Check repository access, network and branch."
    }
}

fn remote_contains_credentials(remote: &str) -> bool {
    if let Ok(url) = Url::parse(remote) {
        if url.password().is_some() {
            return true;
        }
        if !url.username().is_empty()
            && (is_credential_shaped_username(url.username())
                || !url.scheme().eq_ignore_ascii_case("ssh"))
        {
            return true;
        }
    }

    let Some((authority, _path)) = remote.split_once(':') else {
        return false;
    };
    if authority.contains('/') || authority.contains('\\') {
        return false;
    }
    let Some((username, host)) = authority.split_once('@') else {
        return false;
    };
    host.is_empty()
        || username.is_empty()
        || username.contains(':')
        || is_credential_shaped_username(username)
}

fn is_credential_shaped_username(username: &str) -> bool {
    let username = username.trim().to_ascii_lowercase();
    [
        "bearer ",
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "oauth",
        "pat-",
        "pat_",
        "token",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
    ]
    .iter()
    .any(|prefix| username.starts_with(prefix))
}

fn git_askpass_username(provider: &str) -> &str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "github" => "x-access-token",
        "gitlab" => "oauth2",
        "bitbucket" => "x-token-auth",
        _ if !provider.trim().is_empty() => provider.trim(),
        _ => "git",
    }
}

fn is_proven_checkout_invalid(error: &WorkspaceError) -> bool {
    matches!(
        error,
        WorkspaceError::CheckoutVerification { .. }
            | WorkspaceError::InstructionPathEscape { .. }
            | WorkspaceError::MissingInstruction { .. }
            | WorkspaceError::InstructionSizeLimit { .. }
            | WorkspaceError::PathEscape { .. }
    )
}

fn hash_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

async fn read_bounded_instruction_file(
    path: &Path,
    total_bytes: &mut u64,
    retain_contents: bool,
) -> Result<(String, Vec<u8>), WorkspaceError> {
    let metadata = fs::metadata(path)
        .await
        .map_err(|source| WorkspaceError::ReadManagedFile {
            path: path.to_path_buf(),
            source,
        })?;
    if metadata.len() > MAX_INSTRUCTION_FILE_BYTES {
        return Err(WorkspaceError::InstructionSizeLimit {
            path: path.to_path_buf(),
            scope: "per-file",
            limit: MAX_INSTRUCTION_FILE_BYTES,
        });
    }
    if total_bytes
        .checked_add(metadata.len())
        .is_none_or(|bytes| bytes > MAX_TOTAL_INSTRUCTION_BYTES)
    {
        return Err(WorkspaceError::InstructionSizeLimit {
            path: path.to_path_buf(),
            scope: "aggregate",
            limit: MAX_TOTAL_INSTRUCTION_BYTES,
        });
    }

    let mut file =
        fs::File::open(path)
            .await
            .map_err(|source| WorkspaceError::ReadManagedFile {
                path: path.to_path_buf(),
                source,
            })?;
    let mut hasher = Sha256::new();
    let mut contents = if retain_contents {
        Vec::with_capacity(metadata.len() as usize)
    } else {
        Vec::new()
    };
    let mut file_bytes = 0_u64;
    let mut buffer = vec![0_u8; 8192];
    loop {
        let read =
            file.read(&mut buffer)
                .await
                .map_err(|source| WorkspaceError::ReadManagedFile {
                    path: path.to_path_buf(),
                    source,
                })?;
        if read == 0 {
            break;
        }
        file_bytes = file_bytes.saturating_add(read as u64);
        if file_bytes > MAX_INSTRUCTION_FILE_BYTES {
            return Err(WorkspaceError::InstructionSizeLimit {
                path: path.to_path_buf(),
                scope: "per-file",
                limit: MAX_INSTRUCTION_FILE_BYTES,
            });
        }
        if total_bytes
            .checked_add(file_bytes)
            .is_none_or(|bytes| bytes > MAX_TOTAL_INSTRUCTION_BYTES)
        {
            return Err(WorkspaceError::InstructionSizeLimit {
                path: path.to_path_buf(),
                scope: "aggregate",
                limit: MAX_TOTAL_INSTRUCTION_BYTES,
            });
        }
        hasher.update(&buffer[..read]);
        if retain_contents {
            contents.extend_from_slice(&buffer[..read]);
        }
    }
    *total_bytes += file_bytes;
    Ok((format!("sha256:{:x}", hasher.finalize()), contents))
}

fn workflow_body(bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    let Some(rest) = text.strip_prefix("---") else {
        return bytes.to_vec();
    };
    let Some((_, body)) = rest.split_once("\n---") else {
        return bytes.to_vec();
    };
    body.trim_start_matches('\n').as_bytes().to_vec()
}

#[cfg(test)]
async fn discover_agents(root: &Path) -> Result<Vec<PathBuf>, WorkspaceError> {
    discover_agents_with_credentials(root, &BTreeSet::new()).await
}

async fn discover_agents_with_credentials(
    root: &Path,
    checkout_credential_envs: &BTreeSet<String>,
) -> Result<Vec<PathBuf>, WorkspaceError> {
    const MAX_INSTRUCTION_CANDIDATES: usize = 10_000;
    const MAX_VISITED_DIRECTORIES: usize = 4_096;
    const MAX_VISITED_ENTRIES: usize = 100_000;
    let mut pending = vec![root.to_path_buf()];
    let mut paths = Vec::new();
    let mut tracked_agents_paths = None;
    let mut instruction_candidates = 0;
    let mut visited_directories = 0;
    let mut visited_entries = 0;
    while let Some(directory) = pending.pop() {
        visited_directories += 1;
        if visited_directories > MAX_VISITED_DIRECTORIES {
            return Err(checkout_verification(
                root,
                "instruction discovery exceeded the directory limit",
            ));
        }
        let mut entries =
            fs::read_dir(&directory)
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: directory.clone(),
                    source,
                })?;
        while let Some(entry) =
            entries
                .next_entry()
                .await
                .map_err(|source| WorkspaceError::ReadDirectory {
                    path: directory.clone(),
                    source,
                })?
        {
            visited_entries += 1;
            if visited_entries > MAX_VISITED_ENTRIES {
                return Err(checkout_verification(
                    root,
                    "instruction discovery exceeded the entry limit",
                ));
            }
            let path = entry.path();
            let file_type =
                entry
                    .file_type()
                    .await
                    .map_err(|source| WorkspaceError::ReadDirectory {
                        path: path.clone(),
                        source,
                    })?;
            if file_type.is_symlink() {
                if entry.file_name() == "AGENTS.md" {
                    return Err(WorkspaceError::InstructionPathEscape { path });
                }
                continue;
            }
            if file_type.is_dir() {
                let generated_tree = matches!(
                    entry.file_name().to_str(),
                    Some(
                        ".git"
                            | ".opensymphony"
                            | "node_modules"
                            | "target"
                            | "vendor"
                            | ".venv"
                            | "__pycache__"
                            | "build"
                            | "dist"
                    )
                );
                if generated_tree && let Ok(relative) = path.strip_prefix(root) {
                    if tracked_agents_paths.is_none() {
                        tracked_agents_paths =
                            Some(tracked_instruction_paths(root, checkout_credential_envs).await?);
                    }
                    if !tracked_agents_paths.as_ref().is_some_and(|paths| {
                        paths.iter().any(|tracked| tracked.starts_with(relative))
                    }) {
                        continue;
                    }
                }
                pending.push(path);
            } else if file_type.is_file()
                && entry.file_name() == "AGENTS.md"
                && let Ok(relative) = path.strip_prefix(root)
            {
                instruction_candidates += 1;
                if instruction_candidates > MAX_INSTRUCTION_CANDIDATES {
                    return Err(checkout_verification(
                        root,
                        "instruction discovery exceeded the candidate limit",
                    ));
                }
                paths.push(relative.to_path_buf());
            }
        }
    }
    paths.sort();
    Ok(paths)
}

#[cfg(test)]
async fn tracked_instruction_tree(
    root: &Path,
    relative: &Path,
    checkout_credential_envs: &BTreeSet<String>,
) -> Result<bool, WorkspaceError> {
    Ok(tracked_instruction_paths(root, checkout_credential_envs)
        .await?
        .iter()
        .any(|path| path.starts_with(relative)))
}

async fn tracked_instruction_paths(
    root: &Path,
    checkout_credential_envs: &BTreeSet<String>,
) -> Result<Vec<PathBuf>, WorkspaceError> {
    const MAX_TRACKED_INSTRUCTION_PATHS: usize = 10_000;
    const MAX_TRACKED_INSTRUCTION_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
    let hooks_directory = tempfile::Builder::new()
        .prefix("opensymphony-empty-git-hooks-")
        .tempdir()
        .map_err(|_| checkout_verification(root, "tracked instruction probe failed"))?;
    let mut hooks_config = OsString::from("core.hooksPath=");
    hooks_config.push(hooks_directory.path());
    let mut command = Command::new(git_program());
    command
        .arg("-c")
        .arg("core.fsmonitor=")
        .arg("-c")
        .arg(hooks_config)
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--cached", "-z", "--", ":(glob)**/AGENTS.md"]);
    for variable in checkout_credential_envs {
        command.env_remove(variable);
    }
    sanitize_git_environment(&mut command);
    command.env("GIT_NO_REPLACE_OBJECTS", "1");
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| checkout_verification(root, "tracked instruction probe failed"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| checkout_verification(root, "tracked instruction probe failed"))?;
    let mut paths = Vec::new();
    let mut record = Vec::new();
    let mut buffer = vec![0_u8; 8 * 1024];
    let mut output_bytes = 0;
    loop {
        let read = stdout
            .read(&mut buffer)
            .await
            .map_err(|_| checkout_verification(root, "tracked instruction probe failed"))?;
        if read == 0 {
            break;
        }
        output_bytes += read;
        if output_bytes > MAX_TRACKED_INSTRUCTION_OUTPUT_BYTES {
            return Err(checkout_verification(
                root,
                "tracked instruction probe exceeded the output limit",
            ));
        }
        for byte in &buffer[..read] {
            if *byte == 0 {
                if record.is_empty() {
                    continue;
                }
                if paths.len() >= MAX_TRACKED_INSTRUCTION_PATHS {
                    return Err(checkout_verification(
                        root,
                        "tracked instruction probe exceeded the path limit",
                    ));
                }
                paths.push(path_from_git_bytes(&record));
                record.clear();
            } else {
                record.push(*byte);
            }
        }
    }
    if !record.is_empty() {
        return Err(checkout_verification(
            root,
            "tracked instruction probe returned malformed output",
        ));
    }
    let status = child
        .wait()
        .await
        .map_err(|_| checkout_verification(root, "tracked instruction probe failed"))?;
    if !status.success() {
        return Err(checkout_verification(
            root,
            "tracked instruction probe exited unsuccessfully",
        ));
    }
    Ok(paths)
}

#[cfg(unix)]
fn path_from_git_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;

    PathBuf::from(OsString::from_vec(bytes.to_vec()))
}

#[cfg(not(unix))]
fn path_from_git_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).as_ref())
}

async fn read_child_pipe<R>(pipe: Option<R>) -> io::Result<Vec<u8>>
where
    R: AsyncRead + Unpin,
{
    let Some(mut pipe) = pipe else {
        return Ok(Vec::new());
    };
    let mut buffer = Vec::new();
    pipe.read_to_end(&mut buffer).await?;
    Ok(buffer)
}

async fn join_child_pipe(
    task: tokio::task::JoinHandle<io::Result<Vec<u8>>>,
) -> io::Result<Vec<u8>> {
    match task.await {
        Ok(result) => result,
        Err(error) => Err(io::Error::other(error)),
    }
}

#[cfg(unix)]
pub(crate) fn configure_process_group(command: &mut Command) {
    command.process_group(0);
}

#[cfg(not(unix))]
pub(crate) fn configure_process_group(_command: &mut Command) {}

fn sanitize_git_environment(command: &mut Command) {
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        command.env_remove(variable);
    }
}

#[cfg(unix)]
pub(crate) async fn terminate_process_tree(
    _child: &mut tokio::process::Child,
    process_id: Option<u32>,
) -> io::Result<()> {
    let Some(process_id) = process_id else {
        return Ok(());
    };

    let process_id = i32::try_from(process_id).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("hook process id {process_id} does not fit in i32"),
        )
    })?;
    let process_group = Pid::from_raw(process_id).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("hook process id {process_id} is not a valid Unix pid"),
        )
    })?;

    match kill_process_group(process_group, Signal::KILL) {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
pub(crate) async fn terminate_process_tree(
    child: &mut tokio::process::Child,
    process_id: Option<u32>,
) -> io::Result<()> {
    let Some(process_id) = process_id else {
        return child.kill().await;
    };

    let status = Command::new("taskkill")
        .arg("/T")
        .arg("/F")
        .arg("/PID")
        .arg(process_id.to_string())
        .status()
        .await?;

    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "taskkill /T /F /PID {process_id} exited with {status}"
        )))
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) async fn terminate_process_tree(
    child: &mut tokio::process::Child,
    _process_id: Option<u32>,
) -> io::Result<()> {
    child.kill().await
}

#[cfg(unix)]
pub(crate) struct ProcessGroupGuard(Option<Pid>);

#[cfg(unix)]
impl ProcessGroupGuard {
    pub(crate) fn new(process_id: Option<u32>) -> Self {
        let process_group = process_id
            .and_then(|process_id| i32::try_from(process_id).ok())
            .and_then(Pid::from_raw);
        Self(process_group)
    }

    pub(crate) fn disarm(&mut self) {
        self.0 = None;
    }
}

#[cfg(unix)]
impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if let Some(process_group) = self.0.take() {
            let _ = kill_process_group(process_group, Signal::KILL);
        }
    }
}

fn classify_issue_manifest_ownership(
    issue: &IssueDescriptor,
    workspace: &WorkspaceHandle,
    manifest: IssueManifest,
) -> ExistingIssueManifestState {
    if !issue_manifest_claims_workspace(workspace, &manifest) {
        return ExistingIssueManifestState::ForeignArtifact;
    }

    if manifest.issue_id == issue.issue_id && manifest.identifier == issue.identifier {
        ExistingIssueManifestState::Owned(manifest)
    } else {
        ExistingIssueManifestState::Conflict(manifest)
    }
}

fn classify_after_create_receipt_ownership(
    issue: &IssueDescriptor,
    workspace: &WorkspaceHandle,
    receipt: AfterCreateBootstrapReceipt,
) -> ExistingReceiptState {
    if !after_create_receipt_claims_workspace(workspace, &receipt) {
        return ExistingReceiptState::ForeignArtifact;
    }

    if receipt.issue_id == issue.issue_id && receipt.identifier == issue.identifier {
        ExistingReceiptState::Owned
    } else {
        ExistingReceiptState::Conflict(Box::new(receipt))
    }
}

fn issue_manifest_claims_workspace(workspace: &WorkspaceHandle, manifest: &IssueManifest) -> bool {
    workspace_path_claim_matches(
        workspace,
        &manifest.sanitized_workspace_key,
        &manifest.workspace_path,
    )
}

fn after_create_receipt_claims_workspace(
    workspace: &WorkspaceHandle,
    receipt: &AfterCreateBootstrapReceipt,
) -> bool {
    workspace_path_claim_matches(
        workspace,
        &receipt.sanitized_workspace_key,
        &receipt.workspace_path,
    )
}

fn workspace_path_claim_matches(
    workspace: &WorkspaceHandle,
    claimed_workspace_key: &str,
    claimed_workspace_path: &Path,
) -> bool {
    if claimed_workspace_key != workspace.workspace_key() {
        return false;
    }

    match normalize_absolute_path(claimed_workspace_path) {
        Ok(path) => path == workspace.workspace_path(),
        Err(_) => false,
    }
}

fn ownership_claim_from_issue_manifest(manifest: IssueManifest) -> WorkspaceOwnershipClaim {
    WorkspaceOwnershipClaim {
        issue_id: manifest.issue_id,
        identifier: manifest.identifier,
    }
}

fn ownership_claim_from_after_create_receipt(
    receipt: AfterCreateBootstrapReceipt,
) -> WorkspaceOwnershipClaim {
    WorkspaceOwnershipClaim {
        issue_id: receipt.issue_id,
        identifier: receipt.identifier,
    }
}

fn workspace_matches_issue_reference(manifest: &IssueManifest, issue_reference: &str) -> bool {
    manifest.identifier == issue_reference || manifest.issue_id == issue_reference
}

fn issue_manifest_binding_matches_checkout(
    manifest: &IssueManifest,
    checkout: &CheckoutManifest,
) -> bool {
    manifest
        .repository_binding
        .as_ref()
        .and_then(crate::opensymphony_domain::RepositoryBindingOutcome::resolved_binding)
        .is_some_and(|binding| binding == &checkout.repository_binding)
}

fn issue_manifest_owns_checkout(
    handle: &WorkspaceHandle,
    manifest: &IssueManifest,
    checkout: &CheckoutManifest,
) -> bool {
    checkout.issue_id == manifest.issue_id
        && checkout.identifier == manifest.identifier
        && checkout.sanitized_workspace_key == manifest.sanitized_workspace_key
        && checkout.workspace_path == handle.workspace_path()
        && issue_manifest_binding_matches_checkout(manifest, checkout)
}

fn redact_hook_execution_record(record: &mut HookExecutionRecord) {
    record.command = redact_runtime_diagnostic(&record.command);
    record.stdout = redact_runtime_diagnostic(&record.stdout);
    record.stderr = redact_runtime_diagnostic(&record.stderr);
}

fn ensure_descendant(root: &Path, candidate: &Path) -> Result<(), WorkspaceError> {
    if candidate.starts_with(root) {
        Ok(())
    } else {
        Err(WorkspaceError::PathEscape {
            root: root.to_path_buf(),
            path: candidate.to_path_buf(),
        })
    }
}

async fn path_exists(path: &Path) -> Result<bool, WorkspaceError> {
    match fs::metadata(path).await {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(WorkspaceError::Canonicalize {
            path: path.to_path_buf(),
            source: error,
        }),
    }
}

fn is_generation_shaped_directory(path: &Path, workspace_key: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(&format!("{workspace_key}--")))
        .is_some_and(|generation| !generation.is_empty())
}

fn is_published_checkout_generation_directory(path: &Path) -> bool {
    published_checkout_generation(path).is_some()
}

fn published_checkout_path(root: &Path, workspace_key: &str, generation: &str) -> PathBuf {
    root.join(format!("{workspace_key}--{generation}"))
}

fn published_checkout_generation(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.rsplit_once("--"))
        .map(|(_, generation)| generation)
        .filter(|generation| {
            generation.len() == 32
                && generation
                    .chars()
                    .all(|character| character.is_ascii_hexdigit())
        })
        .map(str::to_owned)
}

fn staging_generation_identity(path: &Path) -> Option<(String, String)> {
    let name = path.file_name()?.to_str()?;
    let (workspace_key, generation) = name.rsplit_once("--")?;
    if generation.len() != 32
        || !generation
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        return None;
    }
    Some((workspace_key.to_owned(), generation.to_owned()))
}

fn staging_intent_marker_path(staging_root: &Path, staging_path: &Path) -> PathBuf {
    staging_root.join(format!(
        "{}.intent.json",
        staging_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
    ))
}

fn staging_intent_marker_for_path(path: &Path) -> Option<()> {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| name.ends_with(".intent.json"))
        .and_then(|name| name.strip_suffix(".intent.json"))
        .and_then(|name| staging_generation_identity(Path::new(name)))
        .map(|_| ())
}

fn staging_path_from_intent_marker(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.strip_suffix(".intent.json")?;
    staging_generation_identity(Path::new(name))?;
    Some(path.parent()?.join(name))
}

fn missing_manifest_error(path: PathBuf) -> WorkspaceError {
    WorkspaceError::DecodeManifest {
        path,
        source: serde_json::from_str::<serde_json::Value>("")
            .expect_err("empty JSON must produce a decode error"),
    }
}

#[cfg(unix)]
fn build_shell_command(command: &str) -> Command {
    let mut process = Command::new("sh");
    process.arg("-c").arg(command);
    process
}

#[cfg(windows)]
fn build_shell_command(command: &str) -> Command {
    let mut process = Command::new("cmd");
    process.arg("/C").arg(command);
    process
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::ffi::OsString;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use super::{
        MAX_INSTRUCTION_FILE_BYTES, MAX_TOTAL_INSTRUCTION_BYTES, StagingIntentMarker,
        WorkspaceError, WorkspaceManager, WorkspaceManagerConfig, build_shell_command,
        discover_agents, git_askpass_username, path_from_git_bytes, read_bounded_instruction_file,
        remote_contains_credentials, sanitize_git_environment, shell_single_quote,
        ssh_agent_socket_path_is_usable, tracked_instruction_tree, windows_named_pipe_path,
    };
    use crate::opensymphony_workspace::{CleanupConfig, HookConfig};

    #[tokio::test]
    async fn bounded_instruction_reader_enforces_file_and_aggregate_limits() {
        let root = tempfile::tempdir().expect("instruction root should exist");
        let oversized = root.path().join("oversized-AGENTS.md");
        tokio::fs::write(
            &oversized,
            vec![b'x'; MAX_INSTRUCTION_FILE_BYTES as usize + 1],
        )
        .await
        .expect("oversized instruction should be written");
        let mut total_bytes = 0;
        assert!(matches!(
            read_bounded_instruction_file(&oversized, &mut total_bytes, true).await,
            Err(WorkspaceError::InstructionSizeLimit {
                scope: "per-file",
                ..
            })
        ));

        let small = root.path().join("AGENTS.md");
        tokio::fs::write(&small, b"abc")
            .await
            .expect("small instruction should be written");
        let mut total_bytes = MAX_TOTAL_INSTRUCTION_BYTES - 2;
        assert!(matches!(
            read_bounded_instruction_file(&small, &mut total_bytes, false).await,
            Err(WorkspaceError::InstructionSizeLimit {
                scope: "aggregate",
                ..
            })
        ));

        let mut total_bytes = 0;
        let (hash, contents) = read_bounded_instruction_file(&small, &mut total_bytes, false)
            .await
            .expect("small instruction should stream successfully");
        assert_eq!(hash, super::hash_bytes(b"abc"));
        assert!(contents.is_empty());
        assert_eq!(total_bytes, 3);
    }

    #[tokio::test]
    async fn orchestrator_state_round_trips_through_atomic_workspace_artifact() {
        let root = tempfile::tempdir().expect("workspace root should exist");
        let manager = WorkspaceManager::new(WorkspaceManagerConfig {
            root: root.path().join("workspaces"),
            hooks: HookConfig::default(),
            cleanup: CleanupConfig::default(),
        })
        .expect("workspace manager should be constructed");
        let state = serde_json::json!({
            "schema_version": 1,
            "hierarchy": {},
            "leases": []
        });

        manager
            .write_orchestrator_state_atomically(&state)
            .await
            .expect("scheduler state should write atomically");
        let loaded: Option<serde_json::Value> = manager
            .load_orchestrator_state()
            .await
            .expect("scheduler state should load");

        assert_eq!(loaded, Some(state));
        assert!(
            root.path()
                .join("workspaces/.opensymphony-orchestrator-state.json")
                .is_file()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn orchestrator_state_uses_canonical_root_for_symlinked_workspace_root() {
        let root = tempfile::tempdir().expect("workspace root should exist");
        let canonical_root = root.path().join("canonical-workspaces");
        let configured_root = root.path().join("configured-workspaces");
        tokio::fs::create_dir_all(&canonical_root)
            .await
            .expect("canonical workspace root should exist");
        symlink(&canonical_root, &configured_root).expect("workspace root symlink should exist");
        let manager = WorkspaceManager::new(WorkspaceManagerConfig {
            root: configured_root,
            hooks: HookConfig::default(),
            cleanup: CleanupConfig::default(),
        })
        .expect("workspace manager should be constructed");
        let state = serde_json::json!({
            "schema_version": 1,
            "hierarchy": {},
            "leases": []
        });

        manager
            .write_orchestrator_state_atomically(&state)
            .await
            .expect("scheduler state should write through a symlinked root");
        let loaded: Option<serde_json::Value> = manager
            .load_orchestrator_state()
            .await
            .expect("scheduler state should load through a symlinked root");

        assert_eq!(loaded, Some(state));
        assert!(
            canonical_root
                .join(".opensymphony-orchestrator-state.json")
                .is_file()
        );
    }

    #[tokio::test]
    async fn abandoned_staging_intent_rejects_mismatched_published_target() {
        let root = tempfile::tempdir().expect("workspace root should exist");
        let staging_root = root.path().join(".opensymphony-staging");
        tokio::fs::create_dir_all(&staging_root)
            .await
            .expect("staging root should exist");
        let workspace_key = "COE-549";
        let generation = "0123456789abcdef0123456789abcdef";
        let staging_path = staging_root.join(format!("{workspace_key}--{generation}"));
        let marker_path = super::staging_intent_marker_path(&staging_root, &staging_path);
        let marker = StagingIntentMarker {
            schema_version: 1,
            generation: generation.to_owned(),
            workspace_key: workspace_key.to_owned(),
            staging_path: staging_path.clone(),
            published_path: Some(root.path().join("COE-550--wrong-generation")),
        };
        tokio::fs::write(
            &marker_path,
            serde_json::to_vec(&marker).expect("marker should serialize"),
        )
        .await
        .expect("marker should be written");
        let manager = WorkspaceManager::new(WorkspaceManagerConfig {
            root: root.path().to_path_buf(),
            hooks: HookConfig::default(),
            cleanup: CleanupConfig::default(),
        })
        .expect("workspace manager should be constructed");
        let canonical_staging_root = tokio::fs::canonicalize(&staging_root)
            .await
            .expect("staging root should canonicalize");

        assert!(
            !manager
                .staging_intent_is_orphaned(&canonical_staging_root, &marker_path)
                .await
                .expect("staging intent inspection should succeed")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn discover_agents_rejects_symlinked_nested_agents_files() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().expect("checkout root should exist");
        let nested = root.path().join("nested");
        tokio::fs::create_dir(&nested)
            .await
            .expect("nested directory should exist");
        let outside = root.path().join("outside.md");
        tokio::fs::write(&outside, "outside instructions")
            .await
            .expect("outside instructions should exist");
        symlink(&outside, nested.join("AGENTS.md")).expect("nested symlink should exist");

        let error = discover_agents(root.path())
            .await
            .expect_err("symlinked nested instructions must block discovery");
        assert!(matches!(
            error,
            WorkspaceError::InstructionPathEscape { .. }
        ));
    }

    #[tokio::test]
    async fn configured_instruction_must_belong_to_the_source_commit() {
        let checkout = tempfile::tempdir().expect("checkout should exist");
        std::fs::write(checkout.path().join("AGENTS.md"), "tracked instructions\n")
            .expect("tracked instructions should be written");
        for args in [
            vec!["init", "--quiet"],
            vec!["add", "AGENTS.md"],
            vec![
                "-c",
                "user.name=OpenSymphony Test",
                "-c",
                "user.email=test@opensymphony.invalid",
                "commit",
                "--quiet",
                "-m",
                "fixture",
            ],
        ] {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(checkout.path())
                    .args(args)
                    .status()
                    .expect("git command should launch")
                    .success()
            );
        }
        let local_instruction = checkout.path().join(".git/hooks/local-instructions.md");
        std::fs::write(&local_instruction, "machine-local instructions\n")
            .expect("local instructions should be written");
        let head = std::process::Command::new("git")
            .arg("-C")
            .arg(checkout.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse should launch");
        assert!(head.status.success());
        let head = String::from_utf8(head.stdout)
            .expect("HEAD should be UTF-8")
            .trim()
            .to_owned();
        let manager = WorkspaceManager::new(WorkspaceManagerConfig {
            root: checkout.path().join("workspaces"),
            hooks: HookConfig::default(),
            cleanup: CleanupConfig::default(),
        })
        .expect("workspace manager should be constructed");
        let repository = crate::opensymphony_workspace::CheckoutRepository {
            provider: "git".to_owned(),
            provider_id: None,
            remote_locator: "example/repo".to_owned(),
            remote: "git@example.com:example/repo.git".to_owned(),
            target_branch: "develop".to_owned(),
            credential_kind: "ssh-agent".to_owned(),
            credential_reference: None,
            credential_env: None,
            review_credential_env: None,
            instructions_path: PathBuf::from(".git/hooks/local-instructions.md"),
            policy_generation: String::new(),
            review_profile: String::new(),
            review_provider: String::new(),
            review_policy_generation: String::new(),
            required_checks: false,
            required_review: false,
            merge_method: None,
        };

        let error = manager
            .load_instruction_provenance(checkout.path(), &repository, &head)
            .await
            .expect_err("machine-local instructions must not claim commit provenance");
        assert!(matches!(error, WorkspaceError::CheckoutVerification { .. }));
    }

    #[tokio::test]
    async fn discover_agents_prunes_generated_trees() {
        let root = tempfile::tempdir().expect("checkout root should exist");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(["init", "--quiet"])
            .status()
            .expect("git init should launch");
        assert!(status.success(), "git init should succeed");
        let source = root.path().join("src");
        tokio::fs::create_dir(&source)
            .await
            .expect("source directory should exist");
        tokio::fs::write(source.join("AGENTS.md"), "source instructions")
            .await
            .expect("source instructions should exist");
        for directory in ["node_modules", "target", "vendor", "dist"] {
            let nested = root.path().join(directory).join("nested");
            tokio::fs::create_dir_all(&nested)
                .await
                .expect("generated directory should exist");
            tokio::fs::write(nested.join("AGENTS.md"), "generated instructions")
                .await
                .expect("generated instructions should exist");
        }

        let paths = discover_agents(root.path())
            .await
            .expect("instruction discovery should succeed");
        assert_eq!(paths, vec![PathBuf::from("src/AGENTS.md")]);
    }

    #[tokio::test]
    async fn discover_agents_keeps_tracked_instructions_in_generated_named_trees() {
        let root = tempfile::tempdir().expect("checkout root should exist");
        let tracked = root.path().join("vendor").join("AGENTS.md");
        tokio::fs::create_dir_all(tracked.parent().expect("tracked parent should exist"))
            .await
            .expect("tracked parent should exist");
        tokio::fs::write(&tracked, "tracked vendor instructions")
            .await
            .expect("tracked instructions should exist");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(["init", "--quiet"])
            .status()
            .expect("git init should launch");
        assert!(status.success(), "git init should succeed");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(["add", "--", "vendor/AGENTS.md"])
            .status()
            .expect("git add should launch");
        assert!(status.success(), "git add should succeed");

        let paths = discover_agents(root.path())
            .await
            .expect("instruction discovery should succeed");
        assert_eq!(paths, vec![PathBuf::from("vendor/AGENTS.md")]);
    }

    #[tokio::test]
    async fn discover_agents_keeps_tracked_instructions_with_pathspec_metacharacters() {
        let root = tempfile::tempdir().expect("checkout root should exist");
        let tracked = root
            .path()
            .join("components")
            .join("[core]")
            .join("vendor")
            .join("nested")
            .join("AGENTS.md");
        tokio::fs::create_dir_all(tracked.parent().expect("tracked parent should exist"))
            .await
            .expect("tracked parent should exist");
        tokio::fs::write(&tracked, "tracked generated-tree instructions")
            .await
            .expect("tracked instructions should exist");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(["init", "--quiet"])
            .status()
            .expect("git init should launch");
        assert!(status.success(), "git init should succeed");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args([
                "add",
                "-f",
                "--",
                ":(literal)components/[core]/vendor/nested/AGENTS.md",
            ])
            .status()
            .expect("git add should launch");
        assert!(status.success(), "git add should succeed");

        let paths = discover_agents(root.path())
            .await
            .expect("instruction discovery should succeed");
        assert_eq!(
            paths,
            vec![PathBuf::from("components/[core]/vendor/nested/AGENTS.md")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn tracked_instruction_paths_preserve_non_utf8_ancestors() {
        let relative = path_from_git_bytes(&[b'c', 0xff, b'/', b'v', b'e', b'n', b'd', b'o', b'r']);
        let tracked = path_from_git_bytes(&[
            b'c', 0xff, b'/', b'v', b'e', b'n', b'd', b'o', b'r', b'/', b'A', b'G', b'E', b'N',
            b'T', b'S', b'.', b'm', b'd',
        ]);

        assert!(tracked.starts_with(&relative));
        assert_eq!(
            tracked.file_name(),
            Some(OsString::from("AGENTS.md").as_os_str())
        );
    }

    #[tokio::test]
    async fn discover_agents_ignores_generated_trees_with_only_tracked_non_instructions() {
        let root = tempfile::tempdir().expect("checkout root should exist");
        let tracked = root.path().join("vendor").join("README.md");
        tokio::fs::create_dir_all(tracked.parent().expect("tracked parent should exist"))
            .await
            .expect("tracked parent should exist");
        tokio::fs::write(&tracked, "tracked vendor data")
            .await
            .expect("tracked file should exist");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(["init", "--quiet"])
            .status()
            .expect("git init should launch");
        assert!(status.success(), "git init should succeed");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(["add", "--", "vendor/README.md"])
            .status()
            .expect("git add should launch");
        assert!(status.success(), "git add should succeed");

        assert!(
            !tracked_instruction_tree(
                root.path(),
                PathBuf::from("vendor").as_path(),
                &std::collections::BTreeSet::new(),
            )
            .await
            .expect("tracked instruction probe should succeed")
        );
    }

    #[tokio::test]
    async fn discover_agents_surfaces_tracked_instruction_probe_failures() {
        let root = tempfile::tempdir().expect("checkout root should exist");
        let tracked = root.path().join("vendor").join("AGENTS.md");
        tokio::fs::create_dir_all(tracked.parent().expect("tracked parent should exist"))
            .await
            .expect("tracked parent should exist");
        tokio::fs::write(&tracked, "tracked vendor instructions")
            .await
            .expect("tracked instructions should exist");

        let error = discover_agents(root.path())
            .await
            .expect_err("a failed tracked-instruction probe must be surfaced");
        assert!(error.to_string().contains("tracked instruction probe"));
    }

    #[cfg(unix)]
    #[test]
    fn unix_hook_commands_use_non_login_shell() {
        let command = build_shell_command("echo hook");
        let std_command = command.as_std();
        let args: Vec<OsString> = std_command.get_args().map(|arg| arg.to_owned()).collect();

        assert_eq!(std_command.get_program(), "sh");
        assert_eq!(
            args,
            vec![OsString::from("-c"), OsString::from("echo hook")]
        );
    }

    #[test]
    fn git_environment_sanitization_removes_repository_selection_variables() {
        let mut command = tokio::process::Command::new("git");
        command
            .env("GIT_DIR", "/tmp/foreign.git")
            .env("GIT_WORK_TREE", "/tmp/foreign-worktree")
            .env("GIT_OBJECT_DIRECTORY", "/tmp/foreign-objects")
            .env(
                "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                "/tmp/foreign-alternates",
            );
        sanitize_git_environment(&mut command);

        assert!(command.as_std().get_envs().all(|(name, value)| {
            !matches!(
                (name.to_str(), value),
                (
                    Some(
                        "GIT_DIR"
                            | "GIT_WORK_TREE"
                            | "GIT_OBJECT_DIRECTORY"
                            | "GIT_ALTERNATE_OBJECT_DIRECTORIES"
                    ),
                    Some(_)
                )
            )
        }));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn orchestrator_git_probe_disables_checkout_fsmonitor() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().expect("checkout root should exist");
        let checkout = root.path().join("checkout");
        std::fs::create_dir(&checkout).expect("checkout should exist");
        for args in [
            vec!["init", "--quiet"],
            vec!["config", "user.name", "Test User"],
            vec!["config", "user.email", "test@example.com"],
        ] {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&checkout)
                .args(args)
                .status()
                .expect("git setup should launch");
            assert!(status.success(), "git setup should succeed");
        }
        std::fs::write(checkout.join("tracked.txt"), "tracked\n")
            .expect("tracked file should exist");
        for args in [vec!["add", "tracked.txt"], vec!["commit", "-m", "initial"]] {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&checkout)
                .args(args)
                .status()
                .expect("git setup should launch");
            assert!(status.success(), "git setup should succeed");
        }

        let marker = root.path().join("fsmonitor-ran.txt");
        let hook_marker = root.path().join("post-index-change-ran.txt");
        let fsmonitor = root.path().join("fsmonitor.sh");
        std::fs::write(
            &fsmonitor,
            format!(
                "#!/bin/sh\nprintf invoked > {}\n",
                shell_single_quote(&marker.to_string_lossy())
            ),
        )
        .expect("fsmonitor should be written");
        std::fs::set_permissions(&fsmonitor, std::fs::Permissions::from_mode(0o755))
            .expect("fsmonitor should be executable");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&checkout)
            .args(["config", "core.fsmonitor"])
            .arg(&fsmonitor)
            .status()
            .expect("git config should launch");
        assert!(status.success(), "git config should succeed");
        let hook = checkout.join(".git/hooks/post-index-change");
        std::fs::write(
            &hook,
            format!(
                "#!/bin/sh\nprintf invoked > {}\n",
                shell_single_quote(&hook_marker.to_string_lossy())
            ),
        )
        .expect("post-index-change hook should be written");
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755))
            .expect("post-index-change hook should be executable");
        std::thread::sleep(std::time::Duration::from_millis(1_100));
        std::fs::write(checkout.join("tracked.txt"), "tracked\n")
            .expect("tracked file timestamp should change");

        let manager = WorkspaceManager::new(WorkspaceManagerConfig {
            root: root.path().join("workspaces"),
            hooks: HookConfig::default(),
            cleanup: CleanupConfig::default(),
        })
        .expect("workspace manager should be constructed");
        manager
            .git(&checkout, &["status", "--porcelain"])
            .await
            .expect("orchestrator Git probe should succeed");
        super::tracked_instruction_paths(&checkout, &std::collections::BTreeSet::new())
            .await
            .expect("tracked instruction probe should succeed");

        assert!(
            !marker.exists(),
            "checkout-controlled fsmonitor must be disabled on the Git command itself"
        );
        assert!(
            !hook_marker.exists(),
            "default checkout hooks must be disabled on the Git command itself"
        );
    }

    #[test]
    fn relative_origins_exclude_transport_urls_and_scp_shorthand() {
        for remote in ["../upstream.git", "./team:project", "local.git"] {
            assert!(super::relative_git_remote(remote), "{remote}");
        }
        for remote in [
            "https://example.test/team/repo",
            "ssh://git@example.test/repo",
            "git@example.test:team/repo",
            "host:team/repo",
            "file:///repo.git",
        ] {
            assert!(!super::relative_git_remote(remote), "{remote}");
        }
    }

    #[test]
    fn code_fetch_errors_disclose_only_the_recovery_action() {
        for (detail, message) in [
            ("HTTP 429", "rate limited"),
            ("Authentication failed", "credential"),
            ("connection refused", "network"),
        ] {
            let public = super::code_fetch_diagnostic(&format!(
                "https://private-value@example.test: {detail}"
            ));
            assert!(public.contains(message));
            assert!(!public.contains("private-value"));
        }
    }

    #[test]
    fn remote_credential_detection_handles_urls_and_scp_locators() {
        assert!(remote_contains_credentials(
            "https://token@example.com/org/repo.git"
        ));
        assert!(remote_contains_credentials(
            "TOKEN@example.com:org/repo.git"
        ));
        assert!(!remote_contains_credentials(
            "ssh://deploy@example.com/org/repo.git"
        ));
        assert!(remote_contains_credentials(
            "ssh://ghp_secret@example.com/org/repo.git"
        ));
        assert!(!remote_contains_credentials("git@example.com:org/repo.git"));
        assert!(!remote_contains_credentials(
            "deploy@example.com:org/repo.git"
        ));
        assert!(remote_contains_credentials(
            "ghp_secret@example.com:org/repo.git"
        ));
        assert!(remote_contains_credentials(
            "ssh://deploy:password@example.com/org/repo.git"
        ));
        assert!(!remote_contains_credentials(
            "https://example.com/org/repo.git"
        ));
    }

    #[test]
    fn git_askpass_username_matches_repository_provider() {
        assert_eq!(git_askpass_username("github"), "x-access-token");
        assert_eq!(git_askpass_username("GitLab"), "oauth2");
        assert_eq!(git_askpass_username("bitbucket"), "x-token-auth");
        assert_eq!(git_askpass_username("gitea"), "gitea");
    }

    #[test]
    fn ssh_agent_socket_requires_a_socket_path() {
        let root = tempfile::tempdir().expect("temporary directory should exist");
        let regular_file = root.path().join("not-an-agent");
        std::fs::write(&regular_file, b"not a socket").expect("regular file should exist");
        assert!(!ssh_agent_socket_path_is_usable(&regular_file));

        #[cfg(unix)]
        {
            use std::os::unix::net::UnixListener;

            let socket_path = root.path().join("agent.sock");
            let _listener = UnixListener::bind(&socket_path).expect("Unix socket should bind");
            assert!(ssh_agent_socket_path_is_usable(&socket_path));
        }
    }

    #[test]
    fn windows_ssh_agent_endpoint_requires_a_named_pipe_path() {
        assert!(windows_named_pipe_path(
            PathBuf::from(r"\\.\pipe\openssh-ssh-agent").as_path()
        ));
        assert!(windows_named_pipe_path(
            PathBuf::from(r"\\.\PIPE\custom-agent").as_path()
        ));
        assert!(!windows_named_pipe_path(
            PathBuf::from("agent.sock").as_path()
        ));
        assert!(!windows_named_pipe_path(
            PathBuf::from(r"\\.\pipe\").as_path()
        ));
    }

    #[test]
    fn shell_single_quote_protects_agent_socket_paths() {
        assert_eq!(
            shell_single_quote("/tmp/agent's socket"),
            "'/tmp/agent'\\''s socket'"
        );
    }
}
