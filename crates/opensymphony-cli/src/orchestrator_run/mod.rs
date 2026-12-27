pub(crate) mod backends;
mod code_refresh;
pub(super) mod config;
mod snapshot;

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::{AtomicU64, Ordering},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

#[cfg(not(unix))]
use std::thread;

#[cfg(any(
    not(unix),
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
))]
use std::process::Command;

use crate::opensymphony_control::{RecentEvent, RecentEventKind, SnapshotStore};
use crate::opensymphony_domain::{InMemoryEventJournal, StreamBroker, TimestampMs};
use crate::opensymphony_gateway::{GatewayServer, LinearTaskGraphClient};
use crate::opensymphony_gateway_schema::event_journal::{EventActor, EventKind, EventRecord};
use crate::opensymphony_linear::{LinearError, LinearOAuth};
use crate::opensymphony_memory::MemoryVisibility;
use crate::opensymphony_openhands::OpenHandsError;
use crate::opensymphony_orchestrator::{
    IssueStateCategory, OperatorResponseDelivery, OrchestratorSnapshot, Scheduler, SchedulerConfig,
    SchedulerError, TrackerBackend, WorkerBackend, WorkspaceBackend,
};
use crate::opensymphony_workspace::WorkspaceError;
use chrono::{DateTime, Utc};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;
use tokio::{
    net::TcpListener,
    time::{MissedTickBehavior, interval},
};
use tracing::{info, warn};
use uuid::Uuid;

use self::{
    backends::{
        ManagedLocalPreparation, RuntimeWorkerBackend, RuntimeWorkspaceBackend,
        build_linear_client, build_runtime_transport, build_tracker_backend,
        build_workspace_manager_config_with_retention, prepare_active_conversation_store,
    },
    config::{
        RunRuntimeConfig, looks_like_central_config, resolve_runtime_config, select_config_path,
    },
    snapshot::{
        current_agent_server_status, current_memory_server_status, map_snapshot, push_recent_event,
        terminal_state_set,
    },
};

const MEMORY_SERVER_BIND_STATE: &str = ".opensymphony-memory-bind.json";

/// Overrides how often `opensymphony run` refreshes tracker states for running
/// issues. Intended for local diagnostics and process-level tests; production
/// runs keep the scheduler's 30-second default to bound Linear reads.
const RUNNING_STATE_REFRESH_INTERVAL_ENV: &str = "OPENSYMPHONY_RUNNING_STATE_REFRESH_MS";

fn running_state_refresh_interval_override(value: Option<&str>) -> Option<u64> {
    let value = value?.trim();
    match value.parse::<u64>() {
        Ok(interval_ms) if interval_ms > 0 => Some(interval_ms),
        _ => {
            tracing::warn!(
                value,
                "ignoring invalid {RUNNING_STATE_REFRESH_INTERVAL_ENV}; expected a positive integer of milliseconds"
            );
            None
        }
    }
}

enum RunWake {
    Shutdown,
    Server(Result<io::Result<()>, tokio::task::JoinError>),
    OperatorCommand(Box<crate::opensymphony_gateway::OperatorCommand>),
    OperatorUpdate,
    ActivityTick,
    TrackerTick,
}

struct RunTimers {
    tracker: tokio::time::Interval,
    activity: tokio::time::Interval,
}

impl RunTimers {
    fn new(poll_interval: Duration) -> Self {
        let mut tracker = interval(poll_interval);
        tracker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        // Batch streaming notifications independently of Linear. The first
        // tracker tick is immediate, so only check the queue after one batch.
        let batch = Duration::from_millis(500);
        let mut activity = tokio::time::interval_at(tokio::time::Instant::now() + batch, batch);
        activity.set_missed_tick_behavior(MissedTickBehavior::Skip);
        Self { tracker, activity }
    }
}

struct OperatorDeliveryCompleted {
    interaction: crate::opensymphony_gateway_schema::approval::OperatorInteraction,
    delivered: Result<bool, String>,
    reply: tokio::sync::oneshot::Sender<Result<(), String>>,
}

fn spawn_operator_delivery_completion(
    delivery: OperatorResponseDelivery,
    interaction: crate::opensymphony_gateway_schema::approval::OperatorInteraction,
    reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    delivered_tx: tokio::sync::mpsc::Sender<OperatorDeliveryCompleted>,
    notify: Arc<tokio::sync::Notify>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let completed = OperatorDeliveryCompleted {
            interaction,
            delivered: delivery.wait().await,
            reply,
        };
        if delivered_tx.send(completed).await.is_ok() {
            notify.notify_one();
        }
    })
}

async fn start_shutdown_listener() -> tokio::task::JoinHandle<io::Result<()>> {
    use std::future::Future;

    let (armed_tx, armed_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let signal = tokio::signal::ctrl_c();
        tokio::pin!(signal);
        let mut armed = Some(armed_tx);
        std::future::poll_fn(|cx| {
            let result = signal.as_mut().poll(cx);
            if let Some(armed) = armed.take() {
                let _ = armed.send(());
            }
            result
        })
        .await
    });
    let _ = armed_rx.await;
    task
}

async fn next_run_wake(
    shutdown_task: &mut tokio::task::JoinHandle<io::Result<()>>,
    server_task: &mut tokio::task::JoinHandle<io::Result<()>>,
    operator_commands_rx: &mut tokio::sync::mpsc::Receiver<
        crate::opensymphony_gateway::OperatorCommand,
    >,
    operator_update_notify: &tokio::sync::Notify,
    timers: &mut RunTimers,
) -> RunWake {
    tokio::select! {
        _ = shutdown_task => RunWake::Shutdown,
        result = server_task => RunWake::Server(result),
        Some(command) = operator_commands_rx.recv() => RunWake::OperatorCommand(Box::new(command)),
        _ = operator_update_notify.notified() => RunWake::OperatorUpdate,
        _ = timers.tracker.tick() => RunWake::TrackerTick,
        _ = timers.activity.tick() => RunWake::ActivityTick,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct MemoryServerBindState {
    schema_version: u32,
    configured_ip: String,
    selected_addr: String,
}

#[derive(Debug, Args, Clone)]
pub struct RunArgs {
    #[arg(help = "Runtime config YAML path; defaults to ./config.yaml when present")]
    #[arg(long)]
    pub config: Option<PathBuf>,
    #[arg(
        long,
        help = "Preview selected harness/model routing without launching model-backed workers"
    )]
    pub dry_run: bool,
}

#[derive(Debug, Error)]
pub(crate) enum RunCommandError {
    #[error("failed to determine the current working directory: {0}")]
    CurrentDir(#[source] io::Error),
    #[error("failed to acquire configured runtime root ownership: {detail}")]
    RootOwnership { detail: String },
    #[error("failed to acquire the central strict-run marker {path}: {detail}")]
    StrictRunMarker { path: PathBuf, detail: String },
    #[error("failed to read {path}: {source}")]
    ReadConfig {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("failed to parse {path}: {source}")]
    ParseConfig {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },
    #[error("failed to expand {path}: {detail}")]
    ResolveConfig { path: PathBuf, detail: String },
    #[error("central config validation failed: {0}")]
    CentralConfig(#[from] config::CentralConfigError),
    #[error("invalid control-plane bind address `{value}`: {source}")]
    InvalidBind {
        value: String,
        #[source]
        source: std::net::AddrParseError,
    },
    #[error("failed to load workflow {path}: {source}")]
    LoadWorkflow {
        path: PathBuf,
        #[source]
        source: crate::opensymphony_workflow::WorkflowLoadError,
    },
    #[error("failed to resolve workflow {path}: {source}")]
    ResolveWorkflow {
        path: PathBuf,
        #[source]
        source: crate::opensymphony_workflow::WorkflowConfigError,
    },
    #[error(
        "memory auto-capture is enabled but {path} is missing; run `opensymphony memory init` or `opensymphony update` from the target repo before `opensymphony run`"
    )]
    MissingMemoryConfig { path: PathBuf },
    #[error("failed to build tracker client: {0}")]
    Tracker(#[from] LinearError),
    #[error("failed to create workspace manager: {0}")]
    WorkspaceManager(#[from] WorkspaceError),
    #[error("failed to prepare ACP session host: {0}")]
    AcpHost(#[from] crate::opensymphony_acp::HostError),
    #[error("failed to prepare OpenHands transport: {0}")]
    Transport(#[from] OpenHandsError),
    #[error("failed to prepare OpenHands conversation store: {0}")]
    ConversationStore(#[from] crate::opensymphony_openhands::ConversationStoreError),
    #[error(
        "managed local OpenHands tooling at {tool_dir} is missing or invalid: {detail}. Run `opensymphony install openhands` or `opensymphony doctor --config <path>`."
    )]
    ToolingSetupRequired { tool_dir: PathBuf, detail: String },
    #[error("failed to start local OpenHands supervisor: {0}")]
    Supervisor(#[from] crate::opensymphony_openhands::SupervisorError),
    #[error("failed to start memory server: {0}")]
    MemoryServer(#[from] crate::opensymphony_memory::MemoryError),
    #[error("failed to build scheduler configuration: {0}")]
    SchedulerConfig(#[from] SchedulerError),
    #[error("failed to bind control-plane listener: {0}")]
    BindListener(#[source] io::Error),
    #[error("control-plane server exited unexpectedly: {0}")]
    Serve(#[source] io::Error),
    #[error(
        "workflow config requires a managed local OpenHands server, but `openhands.tool_dir` is missing from config.yaml (recommended: ~/.opensymphony/openhands-server)"
    )]
    MissingToolDir,
    #[error(
        "OpenHands transport URL `{value}` does not include an explicit port and has no default port"
    )]
    MissingTransportPort { value: String },
    #[error("failed to mint Linear OAuth token: {0}")]
    LinearOAuthToken(String),
}

#[derive(Debug)]
pub(crate) struct RuntimeRootOwnership {
    locks: Vec<RuntimeRootLock>,
}

#[derive(Debug)]
struct RuntimeRootLock {
    marker: PathBuf,
    registry_marker: PathBuf,
    _file: File,
}

struct RootOwnershipSerialization {
    #[cfg(not(unix))]
    path: PathBuf,
    #[cfg(unix)]
    _file: File,
}

static ATOMIC_MARKER_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Publish a fully initialized marker without ever exposing an empty final
/// path.  A hard link is used instead of rename so an existing owner cannot
/// be replaced by a concurrent claimant.
pub(crate) fn publish_initialized_marker(path: &Path, contents: &str) -> io::Result<File> {
    let sequence = ATOMIC_MARKER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let timestamp = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let staging = path.with_file_name(format!(
        ".{}.staging-{}-{timestamp}-{sequence}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("marker"),
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)?;
    if let Err(error) = file.write_all(contents.as_bytes()) {
        let _ = fs::remove_file(&staging);
        return Err(error);
    }
    #[cfg(unix)]
    rustix::fs::fchmod(&file, rustix::fs::Mode::from_raw_mode(0o644)).map_err(|error| {
        let _ = fs::remove_file(&staging);
        io::Error::other(format!(
            "failed to make marker cross-user-readable: {error}"
        ))
    })?;
    if let Err(error) = file.sync_all() {
        let _ = fs::remove_file(&staging);
        return Err(error);
    }
    match fs::hard_link(&staging, path) {
        Ok(()) => {
            let _ = fs::remove_file(staging);
            Ok(file)
        }
        Err(error) => {
            let _ = fs::remove_file(staging);
            Err(error)
        }
    }
}

impl Drop for RootOwnershipSerialization {
    #[cfg(not(unix))]
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }

    #[cfg(unix)]
    fn drop(&mut self) {}
}

impl Drop for RuntimeRootOwnership {
    fn drop(&mut self) {
        for RuntimeRootLock {
            marker,
            registry_marker,
            _file,
        } in self.locks.drain(..)
        {
            drop(_file);
            let _ = fs::remove_file(marker);
            let _ = fs::remove_file(registry_marker);
        }
    }
}

fn acquire_runtime_root_ownership(
    runtime: &RunRuntimeConfig,
) -> Result<RuntimeRootOwnership, RunCommandError> {
    let mut roots = vec![runtime.workflow.config.workspace.root.clone()];
    if let Some(state_root) = &runtime.state_root {
        roots.push(state_root.clone());
    }
    acquire_root_ownership(roots)
}

pub(crate) fn acquire_root_ownership(
    roots: impl IntoIterator<Item = PathBuf>,
) -> Result<RuntimeRootOwnership, RunCommandError> {
    static ROOT_OWNERSHIP_SERIALIZATION: OnceLock<Mutex<()>> = OnceLock::new();
    let _serialization_guard = ROOT_OWNERSHIP_SERIALIZATION
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| RunCommandError::RootOwnership {
            detail: "runtime root ownership serialization was poisoned".to_owned(),
        })?;
    // ponytail: one host-wide file lock serializes cross-process claims; per-root
    // handshakes would add more failure states without improving this local MVP.
    let _filesystem_serialization = acquire_root_ownership_serialization()?;
    let mut canonical_roots = BTreeSet::new();
    for root in roots {
        fs::create_dir_all(&root).map_err(|source| RunCommandError::RootOwnership {
            detail: format!("failed to create {}: {source}", root.display()),
        })?;
        let root = fs::canonicalize(&root).map_err(|source| RunCommandError::RootOwnership {
            detail: format!("failed to resolve {}: {source}", root.display()),
        })?;
        if !canonical_roots.insert(root.clone()) {
            return Err(RunCommandError::RootOwnership {
                detail: format!(
                    "configured roots resolve to the same directory: {}",
                    root.display()
                ),
            });
        }
    }

    let canonical_roots_vec = canonical_roots.iter().collect::<Vec<_>>();
    for (index, root) in canonical_roots_vec.iter().enumerate() {
        for other in canonical_roots_vec.iter().skip(index + 1) {
            if root.starts_with(other) || other.starts_with(*root) {
                return Err(RunCommandError::RootOwnership {
                    detail: format!(
                        "configured roots {} and {} overlap",
                        root.display(),
                        other.display()
                    ),
                });
            }
        }
    }

    let mut ownership = RuntimeRootOwnership {
        locks: Vec::with_capacity(canonical_roots.len()),
    };
    for root in canonical_roots {
        let mut ancestor = root.parent();
        while let Some(path) = ancestor {
            let marker = path.join(".opensymphony-instance.lock");
            if root_marker_blocks(&marker) {
                return Err(RunCommandError::RootOwnership {
                    detail: format!(
                        "{} is nested below the owned root {}",
                        root.display(),
                        path.display()
                    ),
                });
            }
            ancestor = path.parent();
        }
        if let Some((_, owned_root)) = find_live_registered_root_marker(&root, &BTreeSet::new())? {
            return Err(RunCommandError::RootOwnership {
                detail: format!(
                    "{} contains the owned nested root {}",
                    root.display(),
                    owned_root.display()
                ),
            });
        }
        let marker = root.join(".opensymphony-instance.lock");
        let file = loop {
            match initialize_root_marker_atomic(&marker) {
                Ok(file) => break file,
                Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
                    if root_lock_owner_alive(&marker) {
                        return Err(RunCommandError::RootOwnership {
                            detail: format!("{} is already owned by another run", root.display()),
                        });
                    }
                    let stale_marker = root.join(format!(
                        ".opensymphony-instance.lock.stale-{}-{}",
                        std::process::id(),
                        Utc::now().timestamp_nanos_opt().unwrap_or_default()
                    ));
                    match fs::rename(&marker, &stale_marker) {
                        Ok(()) => {
                            let _ = fs::remove_file(stale_marker);
                        }
                        Err(rename_error) if rename_error.kind() == io::ErrorKind::NotFound => {}
                        Err(rename_error) => {
                            return Err(RunCommandError::RootOwnership {
                                detail: format!(
                                    "failed to reclaim stale {}: {rename_error}",
                                    marker.display()
                                ),
                            });
                        }
                    }
                }
                Err(source) => {
                    return Err(RunCommandError::RootOwnership {
                        detail: format!("failed to lock {}: {source}", root.display()),
                    });
                }
            }
        };
        let registry_marker = match claim_root_registry_marker(&root) {
            Ok(marker) => marker,
            Err(error) => {
                drop(file);
                let _ = fs::remove_file(&marker);
                return Err(error);
            }
        };
        ownership.locks.push(RuntimeRootLock {
            marker,
            registry_marker,
            _file: file,
        });
    }

    Ok(ownership)
}

fn acquire_root_ownership_serialization() -> Result<RootOwnershipSerialization, RunCommandError> {
    let path =
        root_ownership_coordination_directory().join("opensymphony-runtime-root-ownership.lock");
    acquire_root_ownership_serialization_at(&path)
}

#[cfg(unix)]
fn acquire_root_ownership_serialization_at(
    path: &Path,
) -> Result<RootOwnershipSerialization, RunCommandError> {
    let file = match OpenOptions::new().read(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(path)
            {
                Ok(file) => {
                    // The coordination file lives in the shared host temp
                    // directory. Defeat a restrictive creator umask before
                    // publishing the descriptor so later users can open the
                    // same advisory-lock file.
                    rustix::fs::fchmod(&file, rustix::fs::Mode::from_raw_mode(0o644)).map_err(
                        |error| RunCommandError::RootOwnership {
                            detail: format!(
                                "failed to make {} cross-user-readable: {error}",
                                path.display()
                            ),
                        },
                    )?;
                    file
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => OpenOptions::new()
                    .read(true)
                    .open(path)
                    .map_err(|error| RunCommandError::RootOwnership {
                        detail: format!("failed to open {}: {error}", path.display()),
                    })?,
                Err(error) => {
                    return Err(RunCommandError::RootOwnership {
                        detail: format!("failed to create {}: {error}", path.display()),
                    });
                }
            }
        }
        Err(error) => {
            return Err(RunCommandError::RootOwnership {
                detail: format!("failed to open {}: {error}", path.display()),
            });
        }
    };
    rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive).map_err(|error| {
        RunCommandError::RootOwnership {
            detail: format!("failed to lock {}: {error}", path.display()),
        }
    })?;
    Ok(RootOwnershipSerialization { _file: file })
}

#[cfg(not(unix))]
fn acquire_root_ownership_serialization_at(
    path: &Path,
) -> Result<RootOwnershipSerialization, RunCommandError> {
    loop {
        // Fully initialize a sibling staging file before publishing it with
        // hard_link. Unlike rename, hard_link never replaces an existing
        // destination, so a concurrent contender cannot steal a live lock;
        // unlike create_new on the final path, a crash before initialization
        // leaves only an unreferenced staging file and never an empty lock.
        let staging_path = path.with_file_name(format!(
            "{}.staging-{}-{}",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("lock"),
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging_path)
        {
            Ok(mut file) => {
                let initialize = file
                    .write_all(process_marker_fields().as_bytes())
                    .and_then(|_| file.sync_all());
                if let Err(source) = initialize {
                    let _ = fs::remove_file(&staging_path);
                    return Err(RunCommandError::RootOwnership {
                        detail: format!("failed to initialize {}: {source}", path.display()),
                    });
                }
                match fs::hard_link(&staging_path, path) {
                    Ok(()) => {
                        let _ = fs::remove_file(staging_path);
                        return Ok(RootOwnershipSerialization {
                            path: path.to_path_buf(),
                        });
                    }
                    Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
                        let _ = fs::remove_file(staging_path);
                    }
                    Err(source) => {
                        let _ = fs::remove_file(staging_path);
                        return Err(RunCommandError::RootOwnership {
                            detail: format!("failed to publish {}: {source}", path.display()),
                        });
                    }
                }
            }
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(RunCommandError::RootOwnership {
                    detail: format!("failed to stage {}: {source}", path.display()),
                });
            }
        }

        if !serialization_lock_owner_alive(path) {
            let stale = path.with_file_name(format!(
                "opensymphony-runtime-root-ownership.lock.stale-{}-{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap_or_default()
            ));
            match fs::rename(path, &stale) {
                Ok(()) => {
                    let _ = fs::remove_file(stale);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(RunCommandError::RootOwnership {
                        detail: format!("failed to reclaim {}: {error}", path.display()),
                    });
                }
            }
            continue;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(not(unix))]
fn serialization_lock_owner_alive(marker: &Path) -> bool {
    let Ok(contents) = fs::read_to_string(marker) else {
        return true;
    };
    let Some(pid) = contents
        .lines()
        .find_map(|line| line.strip_prefix("pid=")?.trim().parse::<i32>().ok())
    else {
        // This path is only used for the atomically published host-wide
        // serialization marker. An empty/malformed marker can only be an
        // interrupted pre-publication file from an older implementation and
        // is therefore reclaimable.
        return false;
    };
    process_owner_alive(
        pid,
        contents
            .lines()
            .find_map(|line| line.strip_prefix("start=").map(str::trim)),
    )
}

fn root_marker_blocks(marker: &Path) -> bool {
    let metadata = match fs::symlink_metadata(marker) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    metadata.file_type().is_symlink() || root_lock_owner_alive(marker)
}

fn root_ownership_registry_path() -> PathBuf {
    #[cfg(unix)]
    {
        // Unix's sticky host temp directory lets every user publish and own
        // its own marker without requiring a shared child directory owned by
        // whichever user happened to start the first process.
        root_ownership_coordination_directory()
    }
    #[cfg(not(unix))]
    {
        root_ownership_coordination_directory().join("opensymphony-runtime-root-ownership-registry")
    }
}

fn root_ownership_coordination_directory() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/tmp")
    }
    #[cfg(windows)]
    {
        std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
    }
    #[cfg(not(any(unix, windows)))]
    {
        PathBuf::from("/tmp")
    }
}

fn claim_root_registry_marker(root: &Path) -> Result<PathBuf, RunCommandError> {
    let registry = root_ownership_registry_path();
    #[cfg(not(unix))]
    fs::create_dir_all(&registry).map_err(|source| RunCommandError::RootOwnership {
        detail: format!("failed to create {}: {source}", registry.display()),
    })?;
    let sequence = ATOMIC_MARKER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let instance = Uuid::new_v4().simple().to_string();
    let marker = registry.join(format!(
        "root-{}-{instance}-{sequence}.active",
        std::process::id()
    ));
    publish_initialized_marker(
        &marker,
        &format!("{}root={}\n", process_marker_fields(), root.display()),
    )
    .map(|_| marker.clone())
    .map_err(|source| RunCommandError::RootOwnership {
        detail: format!("failed to publish {}: {source}", marker.display()),
    })
}

fn find_live_registered_root_marker(
    root: &Path,
    own_registry_markers: &BTreeSet<PathBuf>,
) -> Result<Option<(PathBuf, PathBuf)>, RunCommandError> {
    let registry = root_ownership_registry_path();
    let entries = match fs::read_dir(&registry) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(RunCommandError::RootOwnership {
                detail: format!("failed to inspect {}: {source}", registry.display()),
            });
        }
    };
    for entry in entries {
        let entry = entry.map_err(|source| RunCommandError::RootOwnership {
            detail: format!("failed to inspect {}: {source}", registry.display()),
        })?;
        let marker = entry.path();
        if own_registry_markers.contains(&marker) {
            continue;
        }
        let Some(name) = marker.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("root-") || !name.ends_with(".active") {
            continue;
        }
        let metadata = match fs::symlink_metadata(&marker) {
            Ok(metadata) => metadata,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) =>
            {
                continue;
            }
            Err(source) => {
                return Err(RunCommandError::RootOwnership {
                    detail: format!("failed to inspect {}: {source}", marker.display()),
                });
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            continue;
        }
        let contents = match fs::read_to_string(&marker) {
            Ok(contents) => contents,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) =>
            {
                // Registry entries are untrusted cross-user coordination
                // artifacts. An unreadable foreign entry cannot safely prove
                // ownership, so ignore it like a concurrently removed one.
                continue;
            }
            Err(source) => {
                return Err(RunCommandError::RootOwnership {
                    detail: format!("failed to read {}: {source}", marker.display()),
                });
            }
        };
        let Some(pid) = contents
            .lines()
            .find_map(|line| line.strip_prefix("pid=")?.trim().parse::<i32>().ok())
        else {
            // The registry is shared through a sticky host directory. Treat
            // unrelated or truncated entries as untrusted noise rather than
            // allowing them to block every runtime-root claim.
            continue;
        };
        let start = contents
            .lines()
            .find_map(|line| line.strip_prefix("start=").map(str::trim));
        if !process_owner_alive(pid, start) {
            let _ = fs::remove_file(&marker);
            continue;
        }
        let Some(owned_root) = contents
            .lines()
            .find_map(|line| line.strip_prefix("root=").map(PathBuf::from))
        else {
            continue;
        };
        if paths_overlap(root, &owned_root) {
            return Ok(Some((marker, owned_root)));
        }
    }
    Ok(None)
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    left == right || left.starts_with(right) || right.starts_with(left)
}

fn initialize_root_marker_atomic(marker: &Path) -> io::Result<File> {
    publish_initialized_marker(marker, &process_marker_fields())
}

#[cfg(test)]
fn initialize_root_marker(mut file: File, marker: &Path) -> Result<File, RunCommandError> {
    if let Err(source) = file.write_all(process_marker_fields().as_bytes()) {
        drop(file);
        let _ = fs::remove_file(marker);
        return Err(RunCommandError::RootOwnership {
            detail: format!("failed to initialize {}: {source}", marker.display()),
        });
    }
    Ok(file)
}

pub(crate) fn root_lock_owner_alive(marker: &Path) -> bool {
    let Ok(contents) = fs::read_to_string(marker) else {
        return true;
    };
    let Some(pid) = contents
        .lines()
        .find_map(|line| line.strip_prefix("pid=")?.trim().parse::<i32>().ok())
    else {
        return true;
    };

    process_owner_alive(
        pid,
        contents
            .lines()
            .find_map(|line| line.strip_prefix("start=").map(str::trim)),
    )
}

pub(crate) fn process_owner_alive(pid: i32, expected_start: Option<&str>) -> bool {
    let alive = {
        #[cfg(unix)]
        {
            let Some(pid) = rustix::process::Pid::from_raw(pid) else {
                return true;
            };
            match rustix::process::test_kill_process(pid) {
                Ok(()) => true,
                Err(error) if error == rustix::io::Errno::SRCH => false,
                Err(_) => true,
            }
        }
        #[cfg(not(unix))]
        {
            let Ok(output) = Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/NH"])
                .output()
            else {
                // If process liveness cannot be determined, fail closed.
                return true;
            };
            tasklist_process_is_alive(output.status.success(), &output.stdout, pid)
        }
    };
    alive && process_owner_incarnation_matches(expected_start, process_incarnation(pid as u32))
}

fn process_owner_incarnation_matches(expected: Option<&str>, actual: Option<String>) -> bool {
    expected.is_none_or(|expected| actual.as_deref().is_none_or(|actual| actual == expected))
}

pub(crate) fn process_marker_fields() -> String {
    let mut fields = format!("pid={}\n", std::process::id());
    if let Some(start) = process_incarnation(std::process::id()) {
        fields.push_str("start=");
        fields.push_str(&start);
        fields.push('\n');
    }
    fields
}

fn process_incarnation(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let after_command = stat.rsplit_once(')')?.1;
        let start_time = after_command.split_whitespace().nth(19)?;
        Some(format!("linux:{start_time}"))
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    {
        let output = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "lstart="])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let start = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (!start.is_empty()).then(|| format!("ps:{start}"))
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;

        type Handle = *mut c_void;
        #[repr(C)]
        struct FileTime {
            low: u32,
            high: u32,
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> Handle;
            fn GetProcessTimes(
                process: Handle,
                creation: *mut FileTime,
                exit: *mut FileTime,
                kernel: *mut FileTime,
                user: *mut FileTime,
            ) -> i32;
            fn CloseHandle(object: Handle) -> i32;
        }

        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut creation = FileTime { low: 0, high: 0 };
        let mut exit = FileTime { low: 0, high: 0 };
        let mut kernel = FileTime { low: 0, high: 0 };
        let mut user = FileTime { low: 0, high: 0 };
        let result =
            unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
        unsafe {
            CloseHandle(handle);
        }
        if result == 0 {
            return None;
        }
        let ticks = (u64::from(creation.high) << 32) | u64::from(creation.low);
        Some(format!("windows:{ticks}"))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "windows"
    )))]
    {
        let _ = pid;
        None
    }
}

#[cfg(any(test, not(unix)))]
fn tasklist_process_is_alive(status_success: bool, stdout: &[u8], pid: i32) -> bool {
    if !status_success {
        // An unsuccessful probe is unknown, not proof that the owner exited.
        return true;
    }
    String::from_utf8_lossy(stdout).lines().any(|line| {
        line.split_whitespace()
            .nth(1)
            .and_then(|value| value.parse::<u32>().ok())
            == Some(pid as u32)
    })
}

fn acquire_strict_run_marker(
    runtime: &RunRuntimeConfig,
) -> Result<Option<super::migration::StrictRunMarkerGuard>, RunCommandError> {
    if !runtime.central_config {
        return Ok(None);
    }
    let Some(config_path) = runtime.config_path.as_deref() else {
        return Ok(None);
    };
    let marker = super::migration::strict_run_marker_path(config_path);
    super::migration::claim_strict_run_marker(config_path, &runtime.config_generation)
        .map(Some)
        .map_err(|source| RunCommandError::StrictRunMarker {
            path: marker,
            detail: source.to_string(),
        })
}

async fn preclaim_strict_run_marker(
    args: &RunArgs,
) -> Result<Option<super::migration::StrictRunMarkerGuard>, RunCommandError> {
    let cwd = std::env::current_dir().map_err(RunCommandError::CurrentDir)?;
    let Some(config_path) = select_config_path(&cwd, args.config.as_deref()) else {
        return Ok(None);
    };
    let raw = tokio::fs::read_to_string(&config_path)
        .await
        .map_err(|source| RunCommandError::ReadConfig {
            path: config_path.clone(),
            source,
        })?;
    if !looks_like_central_config(&raw) {
        return Ok(None);
    }
    let marker = super::migration::strict_run_marker_path(&config_path);
    super::migration::claim_strict_run_marker(&config_path, "pending-resolution")
        .map(Some)
        .map_err(|source| RunCommandError::StrictRunMarker {
            path: marker,
            detail: source.to_string(),
        })
}

pub async fn run_command(args: RunArgs) -> ExitCode {
    match run_orchestrator(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

async fn run_orchestrator(args: RunArgs) -> Result<(), RunCommandError> {
    let strict_run_marker = preclaim_strict_run_marker(&args).await?;
    let oauth = if let Some((id, secret)) = linear_oauth_credentials_from_env() {
        Some(Arc::new(
            LinearOAuth::new(id, secret)
                .await
                .map_err(RunCommandError::LinearOAuthToken)?,
        ))
    } else {
        None
    };
    let linear_worker_env = oauth
        .as_ref()
        .map(|session| {
            info!("using Linear OAuth client-credentials token for orchestrator and workers");
            BTreeMap::from([("LINEAR_API_KEY".to_owned(), session.authorization())])
        })
        .unwrap_or_default();
    let runtime = resolve_runtime_config(
        &args,
        linear_worker_env.get("LINEAR_API_KEY").map(String::as_str),
    )
    .await?;
    if let Some(marker) = strict_run_marker.as_ref() {
        marker
            .update_generation(&runtime.config_generation)
            .map_err(|source| RunCommandError::StrictRunMarker {
                path: super::migration::strict_run_marker_path(
                    runtime
                        .config_path
                        .as_deref()
                        .expect("central runtime should retain its config path"),
                ),
                detail: source.to_string(),
            })?;
    }
    let _root_ownership = acquire_runtime_root_ownership(&runtime)?;
    let _strict_run_marker = match strict_run_marker {
        Some(marker) => Some(marker),
        None => acquire_strict_run_marker(&runtime)?,
    };
    info!(
        config = runtime
            .config_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "<none>".to_string()),
        config_generation = %runtime.config_generation,
        target_repo = %runtime.target_repo.display(),
        workflow = %runtime.workflow_path.display(),
        bind = %runtime.bind,
        "starting OpenSymphony orchestrator"
    );

    let mut tracker = build_tracker_backend(
        &runtime.workflow,
        runtime.repository_checkouts.clone().unwrap_or_default(),
        runtime.repository_routing.clone(),
        oauth.clone(),
    )?;
    let capture_client = tracker.capture_client();
    if runtime.repository_checkouts.is_none() && runtime.repository_routing.is_none() {
        tracker.discover_legacy_watch(&runtime.target_repo).await;
    }
    tracker.preflight_github().await;
    let legacy_repository = runtime.repository_routing.as_ref().and_then(|routing| {
        routing
            .legacy_repository
            .as_deref()
            .and_then(|alias| routing.inventory.get(alias))
            .map(|entry| entry.identity.id.clone())
    });
    let workspace_manager = Arc::new(
        crate::opensymphony_workspace::WorkspaceManager::new(
            build_workspace_manager_config_with_retention(
                &runtime.workflow,
                runtime.retain_failed,
                runtime.preserve_terminal_workspaces,
            ),
        )?
        .with_legacy_repository(legacy_repository)
        .with_legacy_single_routing(runtime.repository_routing.as_ref().is_some_and(|routing| {
            matches!(
                routing.mode,
                crate::opensymphony_domain::RepositoryRoutingMode::LegacySingle
            )
        }))
        .with_repository_checkouts(runtime.repository_checkouts.clone().unwrap_or_default())
        .with_blocked_environment(backends::runtime_checkout_credential_envs(&runtime)),
    );
    workspace_manager
        .recover_abandoned_staging_checkouts()
        .await?;
    let retry_state_root = runtime.state_root.clone().unwrap_or_else(|| {
        workspace_manager
            .config()
            .root
            .join(".opensymphony-retry-state")
    });
    let acp_host =
        crate::opensymphony_acp::SessionHost::new(crate::opensymphony_acp::RetentionPolicy {
            max_sessions: 128,
            ..crate::opensymphony_acp::RetentionPolicy::default()
        })?;
    let mut workspace = RuntimeWorkspaceBackend::new_with_retention_and_state_root(
        workspace_manager.clone(),
        &runtime.workflow,
        runtime.retain_failed,
        retry_state_root,
    )
    .with_acp_host(acp_host.clone())
    .with_openhands_conversation_store(runtime.openhands_conversation_store.clone());
    let selected_openhands = selected_openhands_harness(&runtime)
        || backends::requires_openhands_recovery(workspace_manager.as_ref()).await?;
    let managed_local_preparation = if selected_openhands {
        prepare_active_conversation_store(&runtime, &mut tracker, workspace_manager.as_ref())
            .await?
    } else {
        ManagedLocalPreparation::default()
    };
    let active_store_preparation = &managed_local_preparation.active_conversations;
    let legacy_store_migration = &managed_local_preparation.legacy_conversations;
    if legacy_store_migration.moved_to_archived > 0 {
        info!(
            moved_to_archived = legacy_store_migration.moved_to_archived,
            already_archived = legacy_store_migration.already_archived,
            missing = legacy_store_migration.missing,
            skipped_non_terminal = legacy_store_migration.skipped_non_terminal,
            skipped_without_manifest = legacy_store_migration.skipped_without_manifest,
            skipped_invalid_manifest = legacy_store_migration.skipped_invalid_manifest,
            "migrated terminal OpenHands conversations into the repo archived store"
        );
    }
    if active_store_preparation.moved > 0 {
        info!(
            moved = active_store_preparation.moved,
            already_active = active_store_preparation.already_active,
            missing = active_store_preparation.missing,
            skipped_without_workspace = active_store_preparation.skipped_without_workspace,
            skipped_without_manifest = active_store_preparation.skipped_without_manifest,
            skipped_invalid_manifest = active_store_preparation.skipped_invalid_manifest,
            "prepared repo-scoped active OpenHands conversations before server startup"
        );
    }

    let gateway_journal = InMemoryEventJournal::new(10_000, 256);
    let gateway_broker = StreamBroker::new(gateway_journal.clone());
    let mut gateway_memory_config = if runtime.memory.server.is_some()
        || runtime.memory.auto_capture
        || runtime
            .target_repo
            .join(crate::opensymphony_memory::DEFAULT_PRIVATE_MEMORY_CONFIG_FILE)
            .exists()
        || runtime
            .target_repo
            .join(crate::opensymphony_memory::DEFAULT_MEMORY_CONFIG_FILE)
            .is_file()
        || runtime
            .target_repo
            .join(crate::opensymphony_memory::FALLBACK_PRIVATE_MEMORY_CONFIG_FILE)
            .is_file()
        || runtime.memory_catalog_root.is_some()
    {
        Some(load_runtime_memory_config(&runtime)?)
    } else {
        None
    };
    let mut maintenance = gateway_memory_config.as_mut().map(|config| {
        code_refresh::Maintenance::prepare(
            config,
            &runtime,
            &mut tracker,
            workspace_manager.clone(),
            gateway_journal.clone(),
        )
    });
    let mut memory_server =
        start_runtime_memory_server(&runtime, gateway_memory_config.as_ref()).await?;
    if let Some(maintenance) = maintenance.as_mut() {
        maintenance.start();
    }
    if let Some(server) = &memory_server {
        workspace = workspace.with_scope_grants(Some(server.scope_grant_registry()));
    }
    let execution_repo = runtime
        .memory_sources
        .values()
        .find(|source| source.checkout_path == runtime.target_repo)
        .map(|source| source.repository_id.clone());
    let memory_env = memory_server.as_ref().map(|server| RuntimeMemoryEnv {
        endpoint: server.endpoint().to_string(),
        token: runtime
            .memory
            .server
            .as_ref()
            .and_then(|server| server.token.clone()),
        project: runtime.workflow.config.tracker.project_slug.clone(),
        project_set: runtime.project_set_id.clone(),
        visibility: server.visibility(),
        run_id: None,
        attempt: None,
        target_commit: None,
        checkout_head: None,
        execution_repo: execution_repo.unwrap_or_else(|| runtime.target_repo.display().to_string()),
        parent_scope: false,
        authorized_repositories: BTreeSet::from([runtime.target_repo.display().to_string()]),
        authorized_repositories_by_project: runtime
            .repository_routing
            .as_ref()
            .map(|routing| {
                routing
                    .project_repositories
                    .iter()
                    .map(|(project, repositories)| {
                        (
                            project.clone(),
                            repositories.iter().map(ToString::to_string).collect(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        scope_grants: Some(server.scope_grant_registry()),
    });
    if let Some(env) = &memory_env {
        info!(endpoint = %env.endpoint, "started OpenSymphony memory server");
    }

    let (client, mut supervisor) = if selected_openhands {
        let (transport, supervisor) = build_runtime_transport(
            &runtime,
            managed_local_preparation.tooling,
            &linear_worker_env,
        )
        .await?;
        let client = crate::opensymphony_openhands::OpenHandsClient::new(transport);
        client.openapi_probe().await?;
        (Some(client), supervisor)
    } else {
        (None, None)
    };
    let agent_server_base_url = client
        .as_ref()
        .map(|client| client.base_url())
        .unwrap_or("");
    let acp_profiles = crate::opensymphony_acp::profile_capabilities(
        &runtime.workflow.extensions.acp,
        &linear_worker_env,
        &backends::runtime_checkout_credential_envs(&runtime),
    );

    let worker = RuntimeWorkerBackend::new_with_client(
        client.clone(),
        Arc::new(runtime.workflow.clone()),
        workspace_manager,
        memory_env.clone(),
        linear_worker_env,
        oauth.clone(),
    )
    .with_openhands_conversation_store(runtime.openhands_conversation_store.clone())
    .with_acp_host(acp_host)
    .with_integration_instructions(runtime.integration_instructions.clone())
    .with_checkout_credential_envs(backends::runtime_checkout_credential_envs(&runtime));
    let operator_update_notify = worker.operator_update_notify();
    let mut scheduler_config = SchedulerConfig::from_workflow(&runtime.workflow)?;
    scheduler_config.max_retry_attempts = runtime.retry_max_attempts;
    scheduler_config.repository_routing = runtime.repository_routing.clone();
    if let Some(interval_ms) = running_state_refresh_interval_override(
        std::env::var(RUNNING_STATE_REFRESH_INTERVAL_ENV)
            .ok()
            .as_deref(),
    ) {
        tracing::info!(
            interval_ms,
            "using {RUNNING_STATE_REFRESH_INTERVAL_ENV} running-state refresh cadence"
        );
        scheduler_config.running_state_refresh_interval_ms = interval_ms;
    }
    let mut scheduler = Scheduler::new(tracker, workspace, worker, scheduler_config);

    let mut recent_events = VecDeque::new();
    push_recent_event(
        &mut recent_events,
        RecentEventKind::SnapshotPublished,
        None,
        format!(
            "loaded {} (config generation {})",
            runtime.workflow_path.display(),
            runtime.config_generation
        ),
        Utc::now(),
    );
    if let Some(env) = &memory_env {
        push_recent_event(
            &mut recent_events,
            RecentEventKind::SnapshotPublished,
            None,
            format!("memory server listening at {}", env.endpoint),
            Utc::now(),
        );
    }

    let initial_snapshot = map_snapshot(
        &scheduler.snapshot(now_timestamp()),
        runtime.workflow.config.workspace.root.as_path(),
        &terminal_state_set(&runtime.workflow),
        current_agent_server_status(&mut supervisor, agent_server_base_url),
        current_memory_server_status(memory_server.as_ref()),
        &recent_events,
    );

    let store = SnapshotStore::new(initial_snapshot);
    let listener = TcpListener::bind(runtime.bind)
        .await
        .map_err(RunCommandError::BindListener)?;
    let server_memory_config = if runtime.memory.server.is_some() {
        gateway_memory_config.clone()
    } else {
        None
    };
    let (operator_commands_tx, mut operator_commands_rx) = tokio::sync::mpsc::channel(64);
    let (operator_deliveries_tx, mut operator_deliveries_rx) = tokio::sync::mpsc::channel(64);
    let server =
        GatewayServer::with_journal(store.clone(), gateway_journal.clone(), gateway_broker)
            .with_operator_commands(operator_commands_tx)
            .with_linear_task_graph(build_optional_task_graph_client(&runtime.workflow, oauth))
            .with_memory_config(server_memory_config)
            .with_harness_profiles(acp_profiles)
            .with_active_states(
                runtime
                    .workflow
                    .config
                    .tracker
                    .active_states
                    .iter()
                    .cloned(),
            )
            .with_terminal_states(terminal_state_set(&runtime.workflow));
    let mut server_task = tokio::spawn(async move { server.serve(listener).await });
    // Keep SIGINT armed while bootstrap and scheduler mutations await. A
    // short-lived ctrl_c future inside select can miss a signal during a tick.
    let mut shutdown_task = start_shutdown_listener().await;
    let mut gateway_action_cursor = 0;

    let bootstrap_snapshot = match scheduler.bootstrap(now_timestamp()).await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            server_task.abort();
            shutdown_task.abort();
            shutdown_memory_server(&mut memory_server).await?;
            return Err(RunCommandError::SchedulerConfig(error));
        }
    };
    let dispatch_log = gateway_memory_config
        .as_ref()
        .filter(|c| c.enabled)
        .map(|config| tokio::spawn(observe_dispatch(config.clone(), store.subscribe())));
    let startup_terminal_issues = terminal_issue_identifiers(&bootstrap_snapshot);
    let recovered_completed_parent_captures = scheduler.completed_subtree_cleanup_identifiers();
    let mut auto_capture_completed_issues = initial_auto_capture_completed_issues(
        &startup_terminal_issues,
        &recovered_completed_parent_captures,
        runtime.memory.auto_capture,
    );
    push_recent_event(
        &mut recent_events,
        RecentEventKind::SnapshotPublished,
        None,
        format!(
            "recovered startup state; running={}, retry_queue={}",
            bootstrap_snapshot.daemon.running_issue_count,
            bootstrap_snapshot.daemon.retry_queue_count
        ),
        Utc::now(),
    );
    store
        .publish(map_snapshot(
            &bootstrap_snapshot,
            runtime.workflow.config.workspace.root.as_path(),
            &terminal_state_set(&runtime.workflow),
            current_agent_server_status(&mut supervisor, agent_server_base_url),
            current_memory_server_status(memory_server.as_ref()),
            &recent_events,
        ))
        .await;

    let poll_interval = Duration::from_millis(runtime.workflow.config.polling.interval_ms);
    let mut timers = RunTimers::new(poll_interval);

    loop {
        // Only wait for the next event inside select. Scheduler mutations can
        // await after changing state and must run to completion once started.
        let wake = next_run_wake(
            &mut shutdown_task,
            &mut server_task,
            &mut operator_commands_rx,
            &operator_update_notify,
            &mut timers,
        )
        .await;
        match wake {
            RunWake::Shutdown => {
                info!("received shutdown signal");
                break;
            }
            RunWake::Server(result) => match result {
                Ok(Ok(())) => break,
                Ok(Err(error)) => {
                    shutdown_memory_server(&mut memory_server).await?;
                    return Err(RunCommandError::Serve(error));
                }
                Err(error) => {
                    shutdown_memory_server(&mut memory_server).await?;
                    return Err(RunCommandError::Serve(io::Error::other(error.to_string())));
                }
            },
            RunWake::OperatorCommand(command) => match *command {
                crate::opensymphony_gateway::OperatorCommand::Response {
                    interaction,
                    answer,
                    reply,
                    delivery,
                } => {
                    if !delivery.claim() {
                        let _ = reply.send(Err("operator response delivery timed out".into()));
                        continue;
                    }
                    match scheduler
                        .begin_operator_response(&interaction, answer)
                        .await
                    {
                        Ok(delivery) => {
                            spawn_operator_delivery_completion(
                                delivery,
                                interaction,
                                reply,
                                operator_deliveries_tx.clone(),
                                operator_update_notify.clone(),
                            );
                        }
                        Err(error) => {
                            let _ = reply.send(Err(error));
                        }
                    }
                }
                crate::opensymphony_gateway::OperatorCommand::HarnessOperation {
                    issue_identifier,
                    run_id,
                    operation_id,
                    arguments,
                    reply,
                    delivery,
                } => {
                    if !delivery.claim() {
                        let _ = reply.send(Err("harness operation dispatch timed out".into()));
                        continue;
                    }
                    match scheduler
                        .begin_harness_operation(
                            &issue_identifier,
                            &run_id,
                            &operation_id,
                            arguments,
                        )
                        .await
                    {
                        Ok(delivery) => {
                            tokio::spawn(async move {
                                let _ = reply.send(delivery.wait().await);
                            });
                        }
                        Err(error) => {
                            let _ = reply.send(Err(error));
                        }
                    }
                }
            },
            RunWake::ActivityTick if !scheduler.worker().has_pending_updates() => continue,
            RunWake::OperatorUpdate | RunWake::ActivityTick => {
                while let Ok(completed) = operator_deliveries_rx.try_recv() {
                    let result = scheduler
                        .complete_operator_response(&completed.interaction, completed.delivered);
                    let _ = completed.reply.send(result);
                }
                let observed_at = now_timestamp();
                let snapshot = match scheduler.drain_worker_updates(observed_at).await {
                    Ok(snapshot) => snapshot,
                    Err(error) => {
                        warn!(%error, "worker update failed");
                        push_recent_event(
                            &mut recent_events,
                            RecentEventKind::Warning,
                            None,
                            format!("worker update failed: {error}"),
                            Utc::now(),
                        );
                        scheduler.snapshot(observed_at)
                    }
                };
                store
                    .publish(map_snapshot(
                        &snapshot,
                        runtime.workflow.config.workspace.root.as_path(),
                        &terminal_state_set(&runtime.workflow),
                        current_agent_server_status(&mut supervisor, agent_server_base_url),
                        current_memory_server_status(memory_server.as_ref()),
                        &recent_events,
                    ))
                    .await;
            }
            RunWake::TrackerTick => {
                let observed_at = now_timestamp();
                let result = match apply_gateway_action_events(
                    &mut scheduler,
                    &gateway_journal,
                    &mut gateway_action_cursor,
                    observed_at,
                )
                .await
                {
                    Ok(()) => scheduler.tick(observed_at).await,
                    Err(error) => Err(error),
                };
                match result {
                    Ok(snapshot) => {
                        let current_terminal_issues = terminal_issue_identifiers(&snapshot);
                        let auto_capture_candidates = auto_capture_candidates(
                            &current_terminal_issues,
                            &mut auto_capture_completed_issues,
                            runtime.memory.auto_capture,
                        );
                        push_recent_event(
                            &mut recent_events,
                            RecentEventKind::SnapshotPublished,
                            None,
                            format!(
                                "polled tracker; running={}, retry_queue={}",
                                snapshot.daemon.running_issue_count,
                                snapshot.daemon.retry_queue_count
                            ),
                            Utc::now(),
                        );
                        store
                            .publish(map_snapshot(
                                &snapshot,
                                runtime.workflow.config.workspace.root.as_path(),
                                &terminal_state_set(&runtime.workflow),
                                current_agent_server_status(&mut supervisor, agent_server_base_url),
                                current_memory_server_status(memory_server.as_ref()),
                                &recent_events,
                            ))
                            .await;
                        if !auto_capture_candidates.is_empty() {
                            // Parent completion and its exact commit evidence
                            // can become durable in this scheduler tick. Load
                            // bindings afterward so capture does not use the
                            // pre-finalization controller snapshot.
                            let capture_bindings =
                                super::memory::load_all_terminal_capture_bindings(
                                    &runtime.workflow.config.workspace.root,
                                );
                            let auto_capture_result = match capture_bindings {
                                Ok(capture_bindings) => {
                                    super::memory::auto_capture_terminal(
                                        &runtime.target_repo,
                                        &runtime.workflow_path,
                                        &runtime.workflow,
                                        &capture_client,
                                        &auto_capture_candidates,
                                        Some(&capture_bindings),
                                        runtime.openhands_conversation_store.as_ref(),
                                        runtime.memory.auto_archive,
                                        gateway_memory_config.as_ref(),
                                        memory_server
                                            .as_ref()
                                            .and_then(|server| server.writer_gate()),
                                    )
                                    .await
                                }
                                Err(error) => Err(error),
                            };
                            let cleanup_acknowledged = match &auto_capture_result {
                                Ok(report) if report.workflow_completed() => {
                                    let completed = if report.completed_issue_keys.is_empty()
                                        && report.warnings.is_empty()
                                    {
                                        auto_capture_candidates.clone()
                                    } else {
                                        report.completed_issue_keys.clone()
                                    };
                                    match scheduler
                                        .acknowledge_terminal_capture(&completed, observed_at)
                                        .await
                                    {
                                        Ok(()) => true,
                                        Err(error) => {
                                            warn!(%error, "failed to persist terminal capture acknowledgement; cleanup will wait for retry");
                                            false
                                        }
                                    }
                                }
                                _ => true,
                            };
                            if cleanup_acknowledged {
                                mark_auto_capture_completed(
                                    &mut auto_capture_completed_issues,
                                    &auto_capture_candidates,
                                    &auto_capture_result,
                                );
                            }
                            publish_auto_capture_event(
                                auto_capture_result,
                                &snapshot,
                                &gateway_journal,
                                SnapshotPublishContext {
                                    runtime: &runtime,
                                    supervisor: &mut supervisor,
                                    agent_server_base_url,
                                    memory_server: memory_server.as_ref(),
                                    memory_config: gateway_memory_config.as_ref(),
                                    recent_events: &mut recent_events,
                                    store: &store,
                                },
                            )
                            .await;
                        }
                    }
                    Err(error) => {
                        warn!(%error, "scheduler tick failed");
                        push_recent_event(
                            &mut recent_events,
                            RecentEventKind::Warning,
                            None,
                            format!("scheduler tick failed: {error}"),
                            Utc::now(),
                        );
                        let snapshot = scheduler.snapshot(observed_at);
                        store
                            .publish(map_snapshot(
                                &snapshot,
                                runtime.workflow.config.workspace.root.as_path(),
                                &terminal_state_set(&runtime.workflow),
                                current_agent_server_status(&mut supervisor, agent_server_base_url),
                                current_memory_server_status(memory_server.as_ref()),
                                &recent_events,
                            ))
                            .await;
                    }
                }
            }
        }
    }

    if let Some(observer) = dispatch_log {
        observer.abort();
    }
    drop(maintenance);
    server_task.abort();
    shutdown_task.abort();
    shutdown_memory_server(&mut memory_server).await?;
    if let Some(mut supervisor) = supervisor {
        let _ = supervisor.stop();
    }

    Ok(())
}

// The scheduler remains the only authority for dispatch. Persist changes
// off the tick path and never block an attempt on graph availability.
async fn observe_dispatch(
    config: crate::opensymphony_memory::MemoryConfig,
    mut snapshots: tokio::sync::broadcast::Receiver<crate::opensymphony_domain::SnapshotEnvelope>,
) {
    use crate::opensymphony_memory::{DispatchObservation, record_dispatch};
    use tokio::sync::broadcast::error::RecvError;
    let mut prior = BTreeMap::new();
    loop {
        let snapshot = match snapshots.recv().await {
            Ok(event) => event,
            Err(RecvError::Closed) => break,
            Err(RecvError::Lagged(n)) => {
                warn!(skipped = n, "dispatch history missed snapshots");
                prior.clear();
                continue;
            }
        };
        let current: BTreeMap<_, _> = snapshot
            .snapshot
            .issues
            .into_iter()
            .map(|i| {
                let decision = DispatchObservation {
                    issue: i.identifier.clone(),
                    reason: i.dispatch_reason,
                    state: format!("{} / {:?}", i.tracker_state, i.runtime_state),
                    blockers: i.blocked_by,
                    effective: i.last_event_at,
                };
                (i.identifier, decision)
            })
            .collect();
        let changes: Vec<_> = current
            .iter()
            .filter_map(|(id, d)| {
                if prior.get(id).is_some_and(|prev: &DispatchObservation| {
                    prev.state == d.state && prev.reason == d.reason && prev.blockers == d.blockers
                }) {
                    None
                } else {
                    Some(d.clone())
                }
            })
            .collect();
        if !changes.is_empty() {
            let target = config.clone();
            if !matches!(
                tokio::task::spawn_blocking(move || record_dispatch(
                    &target,
                    &changes,
                    snapshot.published_at
                ))
                .await,
                Ok(Ok(()))
            ) {
                warn!("dispatch history unavailable, retrying on next snapshot");
                continue;
            }
        }
        prior = current;
    }
}

async fn shutdown_memory_server(
    memory_server: &mut Option<super::memory::MemoryServerHandle>,
) -> Result<(), RunCommandError> {
    if let Some(server) = memory_server.take() {
        server.abort();
        server.wait().await?;
    }
    Ok(())
}

fn selected_openhands_harness(runtime: &RunRuntimeConfig) -> bool {
    runtime.workflow.config.routing.harness == "openhands_agent_server"
}

async fn apply_gateway_action_events<T, W, M>(
    scheduler: &mut Scheduler<T, W, M>,
    journal: &InMemoryEventJournal,
    cursor: &mut u64,
    observed_at: TimestampMs,
) -> Result<(), SchedulerError>
where
    T: TrackerBackend,
    W: WorkspaceBackend,
    M: WorkerBackend,
{
    for event in journal.all_events().await {
        if event.sequence <= *cursor {
            continue;
        }
        let sequence = event.sequence;
        if let Some(target) = gateway_cancel_target(&event) {
            scheduler
                .interrupt_operator_cancel(target, observed_at)
                .await?;
        } else if let Some((target, accepted_generation)) = gateway_replan_request(&event) {
            let outcome = match scheduler
                .replan_parent_target(target, accepted_generation, observed_at)
                .await
            {
                Ok(changed) => Ok(changed),
                Err(SchedulerError::Workspace { detail })
                    if detail.starts_with("cannot replan hierarchy parent ") =>
                {
                    Err(detail)
                }
                Err(error) => return Err(error),
            };
            let outcome = gateway_replan_outcome_event(&event, outcome);
            journal
                .append(outcome)
                .await
                .map_err(|error| SchedulerError::Workspace {
                    detail: format!("failed to record replan outcome: {error:?}"),
                })?;
        }
        *cursor = sequence;
    }
    Ok(())
}

fn gateway_cancel_target(event: &EventRecord) -> Option<&str> {
    match &event.kind {
        EventKind::GatewayActionDispatched { action } if action == "cancel" => {}
        _ => return None,
    }
    let payload = event.payload.as_ref()?;
    if payload["status"] != "accepted" {
        return None;
    }
    payload["target_entity"]["id"].as_str()
}

fn gateway_replan_request(event: &EventRecord) -> Option<(&str, u64)> {
    match &event.kind {
        EventKind::GatewayActionDispatched { action } if action == "replan" => {}
        _ => return None,
    }
    let payload = event.payload.as_ref()?;
    if payload["status"] != "accepted" {
        return None;
    }
    let target = payload["target_entity"]["id"].as_str()?;
    let accepted_generation = payload["payload"]["hierarchy_generation"].as_u64()?;
    Some((target, accepted_generation))
}

fn gateway_replan_outcome_event(
    dispatch: &EventRecord,
    outcome: Result<bool, String>,
) -> EventRecord {
    let (completed, reason) = match outcome {
        Ok(true) => (true, None),
        Ok(false) => (
            false,
            Some("target is not blocked by HierarchyChanged".to_owned()),
        ),
        Err(reason) => (false, Some(reason)),
    };
    let status = if completed { "completed" } else { "rejected" };
    EventRecord::builder()
        .actor(EventActor::system("orchestrator"))
        .correlation_id_opt(dispatch.correlation_id.clone())
        .entity_refs(dispatch.entity_refs.clone())
        .kind(if completed {
            EventKind::GatewayActionCompleted {
                action: "replan".to_owned(),
            }
        } else {
            EventKind::GatewayActionFailed {
                action: "replan".to_owned(),
                reason: reason
                    .clone()
                    .expect("a rejected replan must carry a reason"),
            }
        })
        .summary(if completed {
            "Hierarchy replan completed"
        } else {
            "Hierarchy replan rejected"
        })
        .payload(json!({
            "action_id": dispatch.payload.as_ref().and_then(|payload| payload.get("action_id")),
            "action_kind": "replan",
            "correlation_id": dispatch.correlation_id,
            "status": status,
            "target_entity": dispatch.payload.as_ref().and_then(|payload| payload.get("target_entity")),
            "reason": reason,
        }))
        .build()
}

fn linear_oauth_credentials_from_env() -> Option<(String, String)> {
    let client_id = std::env::var("LINEAR_CLIENT_ID").ok()?.trim().to_string();
    let client_secret = std::env::var("LINEAR_CLIENT_SECRET")
        .ok()?
        .trim()
        .to_string();
    (!client_id.is_empty() && !client_secret.is_empty()).then_some((client_id, client_secret))
}

#[derive(Debug, Clone)]
pub(super) struct RuntimeMemoryEnv {
    pub(super) endpoint: String,
    pub(super) token: Option<String>,
    pub(super) project: String,
    pub(super) project_set: Option<String>,
    pub(super) visibility: MemoryVisibility,
    pub(super) run_id: Option<String>,
    pub(super) attempt: Option<u32>,
    pub(super) target_commit: Option<String>,
    pub(super) checkout_head: Option<String>,
    pub(super) execution_repo: String,
    pub(super) parent_scope: bool,
    pub(super) authorized_repositories: BTreeSet<String>,
    pub(super) authorized_repositories_by_project: BTreeMap<String, BTreeSet<String>>,
    pub(super) scope_grants: Option<super::memory::MemoryScopeGrantRegistry>,
}

async fn start_runtime_memory_server(
    runtime: &RunRuntimeConfig,
    memory: Option<&crate::opensymphony_memory::MemoryConfig>,
) -> Result<Option<super::memory::MemoryServerHandle>, RunCommandError> {
    let Some(server) = runtime.memory.server.as_ref() else {
        return Ok(None);
    };
    let config = memory.expect("memory server has a runtime catalog").clone();
    let configured_bind = server.bind;
    let selected_bind = resolve_runtime_memory_server_bind(
        &runtime.workflow.config.workspace.root,
        configured_bind,
    )?;
    let handle = super::memory::start_memory_server_with_resolved_config(
        config,
        selected_bind,
        server.token.clone(),
        Some(runtime.workflow.config.workspace.root.clone()),
        runtime.config_path.clone(),
        Some(runtime.workflow.clone()),
        Some(runtime.config_generation.clone()),
    )
    .await
    .map_err(RunCommandError::MemoryServer)?;
    if configured_bind.port() == 0 {
        persist_runtime_memory_server_bind(
            &runtime.workflow.config.workspace.root,
            configured_bind,
            handle.local_addr(),
        )?;
    }
    Ok(Some(handle))
}

fn resolve_runtime_memory_server_bind(
    workspace_root: &Path,
    configured: SocketAddr,
) -> Result<SocketAddr, RunCommandError> {
    if configured.port() != 0 {
        return Ok(configured);
    }
    let path = workspace_root.join(MEMORY_SERVER_BIND_STATE);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(configured),
        Err(error) => {
            return Err(RunCommandError::MemoryServer(
                crate::opensymphony_memory::MemoryError::InvalidInput(format!(
                    "failed to read persisted memory server bind {}: {error}",
                    path.display()
                )),
            ));
        }
    };
    let state: MemoryServerBindState = serde_json::from_str(&raw).map_err(|error| {
        RunCommandError::MemoryServer(crate::opensymphony_memory::MemoryError::InvalidInput(
            format!(
                "failed to decode persisted memory server bind {}: {error}",
                path.display()
            ),
        ))
    })?;
    let selected: SocketAddr = state.selected_addr.parse().map_err(|error| {
        RunCommandError::MemoryServer(crate::opensymphony_memory::MemoryError::InvalidInput(
            format!(
                "persisted memory server bind {} is invalid: {error}",
                path.display()
            ),
        ))
    })?;
    if state.schema_version != 1
        || state.configured_ip != configured.ip().to_string()
        || selected.ip() != configured.ip()
        || selected.port() == 0
    {
        return Err(RunCommandError::MemoryServer(
            crate::opensymphony_memory::MemoryError::InvalidInput(format!(
                "persisted memory server bind {} does not match the configured interface",
                path.display()
            )),
        ));
    }
    Ok(selected)
}

fn persist_runtime_memory_server_bind(
    workspace_root: &Path,
    configured: SocketAddr,
    selected: SocketAddr,
) -> Result<(), RunCommandError> {
    fs::create_dir_all(workspace_root).map_err(|error| {
        RunCommandError::MemoryServer(crate::opensymphony_memory::MemoryError::InvalidInput(
            format!(
                "failed to create workspace root {} for memory bind persistence: {error}",
                workspace_root.display()
            ),
        ))
    })?;
    let path = workspace_root.join(MEMORY_SERVER_BIND_STATE);
    let state = MemoryServerBindState {
        schema_version: 1,
        configured_ip: configured.ip().to_string(),
        selected_addr: selected.to_string(),
    };
    let payload = serde_json::to_vec_pretty(&state).map_err(|error| {
        RunCommandError::MemoryServer(crate::opensymphony_memory::MemoryError::InvalidInput(
            format!("failed to encode persisted memory server bind: {error}"),
        ))
    })?;
    let temporary = workspace_root.join(format!(
        "{MEMORY_SERVER_BIND_STATE}.{}.tmp",
        Uuid::new_v4().simple()
    ));
    fs::write(&temporary, payload).map_err(|error| {
        RunCommandError::MemoryServer(crate::opensymphony_memory::MemoryError::InvalidInput(
            format!(
                "failed to write persisted memory server bind {}: {error}",
                temporary.display()
            ),
        ))
    })?;
    if let Err(error) = fs::rename(&temporary, &path) {
        let _ = fs::remove_file(&temporary);
        return Err(RunCommandError::MemoryServer(
            crate::opensymphony_memory::MemoryError::InvalidInput(format!(
                "failed to publish persisted memory server bind {}: {error}",
                path.display()
            )),
        ));
    }
    Ok(())
}

fn load_runtime_memory_config(
    runtime: &RunRuntimeConfig,
) -> Result<crate::opensymphony_memory::MemoryConfig, crate::opensymphony_memory::MemoryError> {
    let mut config = crate::opensymphony_memory::MemoryConfig::load(&runtime.target_repo, None)?;
    config
        .code_index_target_branch
        .clone_from(&runtime.workflow.config.tracker.github_target_branch);
    if let Some(memory_root) = runtime.memory_catalog_root.as_ref() {
        config.memory_root = memory_root.clone();
        config.index_path = memory_root.join(crate::opensymphony_memory::DEFAULT_INDEX_FILE_NAME);
        config.containment_root = runtime.state_root.clone();
    }
    for source in runtime.memory_sources.values() {
        config =
            config.with_repository_source(crate::opensymphony_memory::MemoryRepositorySource {
                repository_id: source.repository_id.clone(),
                root: source.checkout_path.clone(),
                commit_sha: None,
                project_scope_ids: source.project_scope_ids.clone(),
                target_branch: Some(source.target_branch.clone()),
            });
        config = config.with_repository_remote_locator(
            source.repository_id.clone(),
            source.remote_locator.clone(),
        );
    }
    if let Some(project_set_id) = runtime.project_set_id.clone() {
        config = config.with_default_project_set_id(project_set_id);
    }
    if let Some(repository_routing) = runtime.repository_routing.as_ref() {
        config = config.with_project_scope_ids(repository_routing.active_projects.iter().cloned());
    }
    let active_repository_id = runtime
        .memory_sources
        .values()
        .find(|source| source.checkout_path == runtime.target_repo)
        .map(|source| source.repository_id.clone());
    if let Some(repository_id) = active_repository_id.or_else(|| {
        (runtime.memory_sources.len() == 1)
            .then(|| runtime.memory_sources.keys().next().cloned())
            .flatten()
    }) {
        config = config.with_default_repository_id(repository_id.clone());
    }
    Ok(config)
}

async fn publish_auto_capture_event(
    result: Result<super::memory::AutoMemoryReport, crate::opensymphony_memory::MemoryError>,
    snapshot: &OrchestratorSnapshot,
    journal: &InMemoryEventJournal,
    context: SnapshotPublishContext<'_>,
) {
    if should_publish_memory_graph_update(&result)
        && let Some(config) = context.memory_config
    {
        match append_memory_graph_updated_event(journal, config).await {
            Ok(_) => {}
            Err(error) => {
                warn!(%error, "failed to publish memory graph update event");
                push_recent_event(
                    context.recent_events,
                    RecentEventKind::Warning,
                    None,
                    format!("memory graph update event publish failed: {error}"),
                    Utc::now(),
                );
            }
        }
    }

    if record_auto_capture_recent_event(context.recent_events, result) {
        context
            .store
            .publish(map_snapshot(
                snapshot,
                context.runtime.workflow.config.workspace.root.as_path(),
                &terminal_state_set(&context.runtime.workflow),
                current_agent_server_status(context.supervisor, context.agent_server_base_url),
                current_memory_server_status(context.memory_server),
                context.recent_events,
            ))
            .await;
    }
}

fn should_publish_memory_graph_update(
    result: &Result<super::memory::AutoMemoryReport, crate::opensymphony_memory::MemoryError>,
) -> bool {
    result.as_ref().is_ok_and(|report| {
        report.capture_completed
            && (!report.captured_issue_keys.is_empty()
                || !report.archived_issue_keys.is_empty()
                || !report.docs_written.is_empty())
    })
}

async fn append_memory_graph_updated_event(
    journal: &InMemoryEventJournal,
    config: &crate::opensymphony_memory::MemoryConfig,
) -> Result<EventRecord, String> {
    let update = crate::opensymphony_memory::memory_graph_updated_event(
        config,
        crate::opensymphony_memory::DEFAULT_MEMORY_GRAPH_BUNDLE_ID,
        crate::opensymphony_memory::MemoryGraphAccess::AllAccessible,
    )
    .map_err(|error| error.to_string())?;
    let record = memory_graph_updated_record(update)?;
    journal
        .append(record)
        .await
        .map_err(|error| format!("{error:?}"))
}

fn memory_graph_updated_record(
    update: crate::opensymphony_gateway_schema::memory_graph::MemoryGraphUpdatedEvent,
) -> Result<EventRecord, String> {
    let bundle_id = update.bundle_id.clone();
    let payload = serde_json::to_value(&update).map_err(|error| error.to_string())?;
    Ok(EventRecord::builder()
        .actor(EventActor::system("memory"))
        .kind(EventKind::MemoryGraphUpdated {
            bundle_id: bundle_id.clone(),
        })
        .summary(format!("memory graph updated for bundle {bundle_id}"))
        .payload(payload)
        .build())
}

struct SnapshotPublishContext<'a> {
    runtime: &'a RunRuntimeConfig,
    supervisor: &'a mut Option<crate::opensymphony_openhands::LocalServerSupervisor>,
    agent_server_base_url: &'a str,
    memory_server: Option<&'a super::memory::MemoryServerHandle>,
    memory_config: Option<&'a crate::opensymphony_memory::MemoryConfig>,
    recent_events: &'a mut VecDeque<RecentEvent>,
    store: &'a SnapshotStore,
}

fn record_auto_capture_recent_event(
    recent_events: &mut VecDeque<RecentEvent>,
    result: Result<super::memory::AutoMemoryReport, crate::opensymphony_memory::MemoryError>,
) -> bool {
    match result {
        Ok(report) => {
            if report.captured_issue_keys.is_empty() && report.warnings.is_empty() {
                return false;
            }
            let mut summary = if report.captured_issue_keys.is_empty() {
                "memory capture reported no new capsules".to_string()
            } else {
                format!(
                    "memory captured {} issue(s)",
                    report.captured_issue_keys.len()
                )
            };
            if !report.docs_written.is_empty() {
                summary.push_str(&format!(", synced {} doc(s)", report.docs_written.len()));
            }
            if !report.archived_issue_keys.is_empty() {
                summary.push_str(&format!(
                    ", archived {} issue(s)",
                    report.archived_issue_keys.len()
                ));
            }
            if !report.warnings.is_empty() {
                summary.push_str(&format!(", {} warning(s)", report.warnings.len()));
            }
            push_recent_event(
                recent_events,
                if report.warnings.is_empty() {
                    RecentEventKind::SnapshotPublished
                } else {
                    RecentEventKind::Warning
                },
                None,
                summary,
                Utc::now(),
            );
            true
        }
        Err(error) => {
            warn!(%error, "automatic memory capture failed");
            push_recent_event(
                recent_events,
                RecentEventKind::Warning,
                None,
                format!("automatic memory capture failed: {error}"),
                Utc::now(),
            );
            true
        }
    }
}

fn build_optional_task_graph_client(
    workflow: &crate::opensymphony_workflow::ResolvedWorkflow,
    oauth: Option<Arc<LinearOAuth>>,
) -> Option<Arc<dyn LinearTaskGraphClient>> {
    optional_task_graph_client(build_linear_client(workflow, oauth))
}

fn optional_task_graph_client(
    client: Result<crate::opensymphony_linear::LinearClient, LinearError>,
) -> Option<Arc<dyn LinearTaskGraphClient>> {
    match client {
        Ok(client) => Some(Arc::new(client) as Arc<dyn LinearTaskGraphClient>),
        Err(error) => {
            warn!(
                %error,
                "Linear task graph reader unavailable; task graph endpoint will return 503"
            );
            None
        }
    }
}

fn terminal_issue_identifiers(snapshot: &OrchestratorSnapshot) -> BTreeSet<String> {
    snapshot
        .issues
        .iter()
        .filter(|issue| issue.issue.state.category == IssueStateCategory::Terminal)
        .map(|issue| issue.issue.identifier.to_string())
        .collect()
}

fn auto_capture_candidates(
    current_terminal_issues: &BTreeSet<String>,
    completed_issues: &mut BTreeSet<String>,
    auto_capture_enabled: bool,
) -> Vec<String> {
    completed_issues.retain(|issue| current_terminal_issues.contains(issue));
    if !auto_capture_enabled {
        *completed_issues = current_terminal_issues.clone();
        return Vec::new();
    }
    current_terminal_issues
        .difference(completed_issues)
        .cloned()
        .collect()
}

fn initial_auto_capture_completed_issues(
    startup_terminal_issues: &BTreeSet<String>,
    recovered_completed_parent_captures: &BTreeSet<String>,
    auto_capture_enabled: bool,
) -> BTreeSet<String> {
    if auto_capture_enabled {
        recovered_completed_parent_captures.clone()
    } else {
        startup_terminal_issues.clone()
    }
}

fn mark_auto_capture_completed(
    completed_issues: &mut BTreeSet<String>,
    candidates: &[String],
    result: &Result<super::memory::AutoMemoryReport, crate::opensymphony_memory::MemoryError>,
) {
    match result {
        Ok(report) if report.workflow_completed() && !report.completed_issue_keys.is_empty() => {
            completed_issues.extend(report.completed_issue_keys.iter().cloned());
        }
        Ok(report) if report.workflow_completed() && report.warnings.is_empty() => {
            completed_issues.extend(candidates.iter().cloned());
        }
        Ok(_) | Err(_) => {}
    }
}

pub(super) fn timestamp_to_datetime(value: TimestampMs) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(value.as_u64() as i64).unwrap_or_else(Utc::now)
}

pub(super) fn datetime_to_timestamp_ms(value: DateTime<Utc>) -> TimestampMs {
    TimestampMs::new(value.timestamp_millis().max(0) as u64)
}

pub(super) fn now_timestamp() -> TimestampMs {
    TimestampMs::new(Utc::now().timestamp_millis().max(0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opensymphony_memory::MemoryError;

    #[test]
    fn running_state_refresh_override_accepts_only_positive_milliseconds() {
        assert_eq!(running_state_refresh_interval_override(None), None);
        assert_eq!(
            running_state_refresh_interval_override(Some("250")),
            Some(250)
        );
        assert_eq!(
            running_state_refresh_interval_override(Some(" 50 ")),
            Some(50)
        );
        assert_eq!(running_state_refresh_interval_override(Some("0")), None);
        assert_eq!(running_state_refresh_interval_override(Some("-5")), None);
        assert_eq!(running_state_refresh_interval_override(Some("soon")), None);
    }

    #[tokio::test(start_paused = true)]
    async fn activity_tick_batches_worker_updates_without_advancing_tracker_poll() {
        let mut timers = RunTimers::new(Duration::from_secs(30));
        let (_tx, mut commands) = tokio::sync::mpsc::channel(1);
        let notify = tokio::sync::Notify::new();
        let mut server = tokio::spawn(std::future::pending::<io::Result<()>>());
        let mut shutdown = tokio::spawn(std::future::pending::<io::Result<()>>());
        let start = timers.tracker.tick().await;
        let wake = next_run_wake(
            &mut shutdown,
            &mut server,
            &mut commands,
            &notify,
            &mut timers,
        )
        .await;
        assert!(matches!(wake, RunWake::ActivityTick));
        assert_eq!(start.elapsed(), Duration::from_millis(500));
        assert_eq!(timers.tracker.tick().await - start, Duration::from_secs(30));
        server.abort();
        shutdown.abort();
    }

    #[tokio::test]
    async fn pending_operator_flush_allows_worker_wake_and_shutdown() {
        use crate::opensymphony_gateway_schema::approval::{
            OperatorInteraction, OperatorInteractionKind,
        };

        let mut timers = RunTimers::new(Duration::from_secs(300));
        let (_commands_tx, mut commands_rx) = tokio::sync::mpsc::channel(1);
        let notify = Arc::new(tokio::sync::Notify::new());
        let (delivered_tx, mut delivered_rx) = tokio::sync::mpsc::channel(1);
        let mut server_task = tokio::spawn(std::future::pending::<io::Result<()>>());
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let mut shutdown_task = tokio::spawn(async move {
            shutdown_rx.await.map_err(io::Error::other)?;
            Ok(())
        });
        assert!(matches!(
            next_run_wake(
                &mut shutdown_task,
                &mut server_task,
                &mut commands_rx,
                &notify,
                &mut timers,
            )
            .await,
            RunWake::TrackerTick
        ));

        let now = Utc::now();
        let interaction = OperatorInteraction {
            request_id: "delayed-flush".into(),
            run_id: "run-worker".into(),
            issue_id: "issue".into(),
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
        let (acknowledge, acknowledgement) = tokio::sync::oneshot::channel();
        let (reply, received) = tokio::sync::oneshot::channel();
        let delivery = OperatorResponseDelivery::new(async move {
            acknowledgement.await.expect("worker flush acknowledgement")
        });
        let delivery_task = spawn_operator_delivery_completion(
            delivery,
            interaction.clone(),
            reply,
            delivered_tx,
            notify.clone(),
        );
        notify.notify_one(); // an unrelated worker update arrives during the flush
        assert!(matches!(
            tokio::time::timeout(
                Duration::from_millis(250),
                next_run_wake(
                    &mut shutdown_task,
                    &mut server_task,
                    &mut commands_rx,
                    &notify,
                    &mut timers,
                ),
            )
            .await
            .expect("worker wake remains responsive"),
            RunWake::OperatorUpdate
        ));
        assert!(delivered_rx.try_recv().is_err());
        shutdown_tx.send(()).expect("signal shutdown");
        assert!(matches!(
            tokio::time::timeout(
                Duration::from_millis(250),
                next_run_wake(
                    &mut shutdown_task,
                    &mut server_task,
                    &mut commands_rx,
                    &notify,
                    &mut timers,
                ),
            )
            .await
            .expect("shutdown remains responsive"),
            RunWake::Shutdown
        ));
        acknowledge.send(Ok(true)).expect("release flush");
        delivery_task.await.expect("delivery completion task");
        let completed = delivered_rx.recv().await.expect("actor completion message");
        assert_eq!(completed.interaction, interaction);
        assert_eq!(completed.delivered, Ok(true));
        completed.reply.send(Ok(())).expect("gateway receipt");
        received
            .await
            .expect("authoritative receipt")
            .expect("accepted");
        server_task.abort();
    }

    #[tokio::test]
    async fn selected_tracker_tick_completes_before_queued_operator_wakes() {
        use crate::opensymphony_gateway::OperatorCommand;
        use crate::opensymphony_gateway_schema::approval::{
            OperatorAnswer, OperatorInteraction, OperatorInteractionKind,
        };

        let mut timers = RunTimers::new(Duration::from_secs(300));
        let (commands_tx, mut commands_rx) = tokio::sync::mpsc::channel(1);
        let operator_notify = Arc::new(tokio::sync::Notify::new());
        let mut server_task = tokio::spawn(std::future::pending::<io::Result<()>>());
        let mut shutdown_task = tokio::spawn(std::future::pending::<io::Result<()>>());
        assert!(matches!(
            next_run_wake(
                &mut shutdown_task,
                &mut server_task,
                &mut commands_rx,
                &operator_notify,
                &mut timers,
            )
            .await,
            RunWake::TrackerTick
        ));

        let (tick_entered_tx, tick_entered_rx) = tokio::sync::oneshot::channel();
        let (tick_release_tx, tick_release_rx) = tokio::sync::oneshot::channel();
        let signal = operator_notify.clone();
        let queued_wakes = tokio::spawn(async move {
            tick_entered_rx.await.expect("tick entered");
            signal.notify_one();
            let now = Utc::now();
            let (reply, _received) = tokio::sync::oneshot::channel();
            commands_tx
                .send(OperatorCommand::Response {
                    interaction: OperatorInteraction {
                        request_id: "request".into(),
                        run_id: "run".into(),
                        issue_id: "issue".into(),
                        issue_identifier: "COE-612".into(),
                        session_id: "session".into(),
                        generation: 1,
                        rpc_id: "0".into(),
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
                    delivery: crate::opensymphony_gateway::OperatorCommandFence::default(),
                })
                .await
                .expect("queue operator command");
            tick_release_tx.send(()).expect("release tick");
        });
        let selected_tick = async {
            tick_entered_tx.send(()).expect("start tick");
            tick_release_rx.await.expect("tick release");
        };
        selected_tick.await;
        queued_wakes.await.expect("queued wakes");

        let first = next_run_wake(
            &mut shutdown_task,
            &mut server_task,
            &mut commands_rx,
            &operator_notify,
            &mut timers,
        )
        .await;
        let second = next_run_wake(
            &mut shutdown_task,
            &mut server_task,
            &mut commands_rx,
            &operator_notify,
            &mut timers,
        )
        .await;
        assert!(matches!(
            &first,
            RunWake::OperatorCommand(_) | RunWake::OperatorUpdate
        ));
        assert!(matches!(
            &second,
            RunWake::OperatorCommand(_) | RunWake::OperatorUpdate
        ));
        assert_ne!(
            matches!(&first, RunWake::OperatorCommand(_)),
            matches!(&second, RunWake::OperatorCommand(_)),
            "both queued event types remain available after the tick"
        );
        server_task.abort();
        shutdown_task.abort();
    }

    #[tokio::test]
    async fn shutdown_queued_during_tick_wakes_after_tick_completes() {
        let mut timers = RunTimers::new(Duration::from_secs(300));
        let (_commands_tx, mut commands_rx) = tokio::sync::mpsc::channel(1);
        let operator_notify = tokio::sync::Notify::new();
        let mut server_task = tokio::spawn(std::future::pending::<io::Result<()>>());
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let mut shutdown_task = tokio::spawn(async move {
            shutdown_rx.await.map_err(io::Error::other)?;
            Ok(())
        });
        assert!(matches!(
            next_run_wake(
                &mut shutdown_task,
                &mut server_task,
                &mut commands_rx,
                &operator_notify,
                &mut timers,
            )
            .await,
            RunWake::TrackerTick
        ));

        // Model a long scheduler mutation: the signal listener must remain
        // armed while the selected tick is in progress.
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let queue_shutdown = tokio::spawn(async move {
            shutdown_tx.send(()).expect("queue shutdown");
            release_tx.send(()).expect("release tick");
        });
        release_rx.await.expect("tick completed");
        queue_shutdown.await.expect("queued signal");
        assert!(matches!(
            next_run_wake(
                &mut shutdown_task,
                &mut server_task,
                &mut commands_rx,
                &operator_notify,
                &mut timers,
            )
            .await,
            RunWake::Shutdown
        ));
        server_task.abort();
    }

    fn issue_set(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|key| key.to_string()).collect()
    }

    #[test]
    fn ephemeral_memory_bind_reuses_its_persisted_port_after_restart() {
        let root = tempfile::tempdir().expect("workspace root");
        let configured: SocketAddr = "127.0.0.1:0".parse().expect("configured bind");
        let selected: SocketAddr = "127.0.0.1:48123".parse().expect("selected bind");

        assert_eq!(
            resolve_runtime_memory_server_bind(root.path(), configured).expect("initial bind"),
            configured
        );
        persist_runtime_memory_server_bind(root.path(), configured, selected)
            .expect("persist selected bind");
        assert_eq!(
            resolve_runtime_memory_server_bind(root.path(), configured).expect("recovered bind"),
            selected
        );
        assert!(
            resolve_runtime_memory_server_bind(
                root.path(),
                "0.0.0.0:0".parse().expect("changed interface")
            )
            .is_err(),
            "a changed interface must not silently rotate a bound parent endpoint"
        );
    }

    #[test]
    fn gateway_replan_outcome_records_completed_or_rejected_result() {
        let dispatch = EventRecord::builder()
            .correlation_id("replan-correlation")
            .kind(EventKind::GatewayActionDispatched {
                action: "replan".to_owned(),
            })
            .payload(serde_json::json!({
                "action_id": "replan-action",
                "target_entity": { "id": "COE-552" },
            }))
            .build();

        let completed = gateway_replan_outcome_event(&dispatch, Ok(true));
        assert!(matches!(
            completed.kind,
            EventKind::GatewayActionCompleted { ref action } if action == "replan"
        ));
        assert_eq!(
            completed.payload.as_ref().expect("completion payload")["status"],
            "completed"
        );

        let rejected = gateway_replan_outcome_event(&dispatch, Ok(false));
        assert!(matches!(
            rejected.kind,
            EventKind::GatewayActionFailed { ref action, .. } if action == "replan"
        ));
        assert_eq!(
            rejected.payload.as_ref().expect("rejection payload")["status"],
            "rejected"
        );
        assert_eq!(
            rejected.payload.as_ref().expect("rejection payload")["reason"],
            "target is not blocked by HierarchyChanged"
        );

        let fenced = gateway_replan_outcome_event(
            &dispatch,
            Err("cannot replan hierarchy parent COE-552 while execution is running".to_owned()),
        );
        assert!(matches!(
            fenced.kind,
            EventKind::GatewayActionFailed { ref action, ref reason }
                if action == "replan"
                    && reason == "cannot replan hierarchy parent COE-552 while execution is running"
        ));
        assert_eq!(
            fenced.payload.as_ref().expect("fenced payload")["reason"],
            "cannot replan hierarchy parent COE-552 while execution is running"
        );
    }

    #[test]
    fn gateway_replan_request_requires_the_displayed_hierarchy_generation() {
        let dispatch = EventRecord::builder()
            .correlation_id("replan-correlation")
            .kind(EventKind::GatewayActionDispatched {
                action: "replan".to_owned(),
            })
            .payload(serde_json::json!({
                "status": "accepted",
                "target_entity": { "id": "COE-552" },
                "payload": { "hierarchy_generation": 7 },
            }))
            .build();

        assert_eq!(gateway_replan_request(&dispatch), Some(("COE-552", 7)));

        let missing_generation = EventRecord::builder()
            .correlation_id("replan-correlation")
            .kind(EventKind::GatewayActionDispatched {
                action: "replan".to_owned(),
            })
            .payload(serde_json::json!({
                "status": "accepted",
                "target_entity": { "id": "COE-552" },
            }))
            .build();
        assert_eq!(gateway_replan_request(&missing_generation), None);
    }

    #[test]
    fn optional_task_graph_client_returns_none_when_linear_reader_is_unavailable() {
        let client = optional_task_graph_client(Err(LinearError::InvalidConfiguration(
            "missing task graph config".to_owned(),
        )));

        assert!(
            client.is_none(),
            "gateway task graph reader should fail closed instead of aborting run startup",
        );
    }

    #[test]
    fn runtime_root_ownership_rejects_a_second_live_owner_and_releases_on_drop() {
        let root = tempfile::tempdir().expect("runtime root");
        let first = acquire_root_ownership([root.path().to_path_buf()])
            .expect("first owner should acquire the root");
        let second = acquire_root_ownership([root.path().to_path_buf()]);
        assert!(matches!(second, Err(RunCommandError::RootOwnership { .. })));
        drop(first);
        acquire_root_ownership([root.path().to_path_buf()])
            .expect("root should be available after owner drops");
    }

    #[test]
    fn central_runtime_memory_config_uses_state_root_containment() {
        let root = tempfile::tempdir().expect("runtime root");
        let repo = root.path().join("repo");
        let state = root.path().join("state");
        let memory = state.join("memory");
        fs::create_dir_all(&repo).expect("repository should exist");
        fs::create_dir_all(&memory).expect("memory catalog should exist");
        let workflow = crate::opensymphony_workflow::WorkflowDefinition::parse(
            "---\ntracker:\n  kind: linear\n  api_key: test-linear-key\n  project_slug: project\n  active_states: [Todo]\n  terminal_states: [Done]\n---\nTarget branch: develop\n",
        )
        .expect("workflow should parse")
        .resolve(&repo, &BTreeMap::new())
        .expect("workflow should resolve");
        let runtime = RunRuntimeConfig {
            config_path: None,
            central_config: true,
            config_generation: "test-generation".to_owned(),
            target_repo: repo.clone(),
            workflow_path: repo.join("WORKFLOW.md"),
            workflow,
            bind: "127.0.0.1:3000".parse().expect("bind should parse"),
            tool_dir: None,
            openhands_conversation_store: None,
            retry_max_attempts: None,
            repository_routing: None,
            repository_checkouts: None,
            state_root: Some(state.clone()),
            memory_catalog_root: Some(memory),
            memory_sources: BTreeMap::new(),
            integration_instructions: None,
            project_set_id: None,
            retain_failed: true,
            preserve_terminal_workspaces: true,
            memory: config::RunMemoryConfig {
                auto_capture: true,
                auto_archive: false,
                server: None,
            },
        };

        let config = load_runtime_memory_config(&runtime).expect("memory config should load");
        assert_eq!(config.containment_root, Some(state));
    }

    #[cfg(not(unix))]
    #[test]
    fn serialization_lock_reclaims_an_uninitialized_marker() {
        let root = tempfile::tempdir().expect("serialization root");
        let path = root.path().join("serialization.lock");
        fs::write(&path, "").expect("write interrupted marker");

        let owner = acquire_root_ownership_serialization_at(&path)
            .expect("an interrupted marker should be recoverable");
        let marker = fs::read_to_string(&path).expect("published marker should be readable");
        assert!(marker.starts_with(&format!("pid={}\n", std::process::id())));
        assert!(marker.lines().any(|line| line.starts_with("start=")));
        drop(owner);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn serialization_lock_uses_advisory_lock_without_marker_reclamation() {
        let root = tempfile::tempdir().expect("serialization root");
        let path = root.path().join("serialization.lock");

        let owner = acquire_root_ownership_serialization_at(&path)
            .expect("advisory lock should be acquired");
        assert!(path.exists());
        drop(owner);
        assert!(path.exists());
        fs::remove_file(path).expect("test lock should be removed");
    }

    #[test]
    fn runtime_ownership_rejects_a_pid_with_a_different_incarnation() {
        let marker = tempfile::NamedTempFile::new().expect("marker should exist");
        fs::write(
            marker.path(),
            format!("pid={}\nstart=stale-incarnation\n", std::process::id()),
        )
        .expect("marker should be written");

        assert!(!root_lock_owner_alive(marker.path()));
    }

    #[test]
    fn unavailable_process_incarnation_is_treated_as_live_unknown() {
        assert!(process_owner_incarnation_matches(
            Some("expected-incarnation"),
            None
        ));
        assert!(!process_owner_incarnation_matches(
            Some("expected-incarnation"),
            Some("different-incarnation".to_string())
        ));
    }

    #[test]
    fn runtime_root_ownership_releases_earlier_roots_when_a_later_root_is_busy() {
        let root = tempfile::tempdir().expect("runtime root");
        let first_root = root.path().join("a-first");
        let second_root = root.path().join("b-second");
        let blocker = acquire_root_ownership([second_root.clone()])
            .expect("second root should have a live blocker");

        let result = acquire_root_ownership([first_root.clone(), second_root.clone()]);

        assert!(matches!(result, Err(RunCommandError::RootOwnership { .. })));
        assert!(
            !first_root.join(".opensymphony-instance.lock").exists(),
            "a failed later acquisition must release earlier roots"
        );
        drop(blocker);
    }

    #[test]
    fn runtime_root_ownership_rejects_nested_configured_roots() {
        let root = tempfile::tempdir().expect("runtime root");
        let parent = root.path().join("workspaces");
        let child = parent.join("other-instance");

        let result = acquire_root_ownership([parent.clone(), child.clone()]);

        assert!(matches!(result, Err(RunCommandError::RootOwnership { .. })));
        assert!(!parent.join(".opensymphony-instance.lock").exists());
        assert!(!child.join(".opensymphony-instance.lock").exists());
    }

    #[test]
    fn runtime_root_ownership_rejects_duplicate_canonical_roots() {
        let root = tempfile::tempdir().expect("runtime root");
        let first = root.path().join("shared");
        let equivalent = root.path().join("shared/./");

        let result = acquire_root_ownership([first.clone(), equivalent]);

        assert!(matches!(result, Err(RunCommandError::RootOwnership { .. })));
        assert!(!first.join(".opensymphony-instance.lock").exists());
    }

    #[test]
    fn runtime_root_ownership_rejects_live_nested_owner_in_either_order() {
        let root = tempfile::tempdir().expect("runtime root");
        let parent = root.path().join("workspaces");
        let child = parent.join("other-instance");

        let child_owner = acquire_root_ownership([child.clone()]).expect("child owner");
        assert!(matches!(
            acquire_root_ownership([parent.clone()]),
            Err(RunCommandError::RootOwnership { .. })
        ));
        drop(child_owner);

        let parent_owner = acquire_root_ownership([parent.clone()]).expect("parent owner");
        assert!(matches!(
            acquire_root_ownership([child]),
            Err(RunCommandError::RootOwnership { .. })
        ));
        drop(parent_owner);
    }

    #[test]
    fn runtime_root_ownership_ignores_incomplete_registry_staging_files() {
        let root = tempfile::tempdir().expect("runtime root");
        let registry = root_ownership_registry_path();
        fs::create_dir_all(&registry).expect("ownership registry should exist");
        let staging = registry.join(format!(
            ".root-{}-incomplete.active.staging-test",
            std::process::id()
        ));
        fs::write(&staging, "").expect("incomplete staging marker should be written");

        let ownership = acquire_root_ownership([root.path().join("workspace")])
            .expect("incomplete registry staging files must be ignored");
        drop(ownership);
        fs::remove_file(staging).expect("staging marker should be removed");
    }

    #[test]
    fn runtime_root_ownership_ignores_malformed_registry_entries() {
        let root = tempfile::tempdir().expect("runtime root");
        let registry = root_ownership_registry_path();
        fs::create_dir_all(&registry).expect("ownership registry should exist");
        let marker = registry.join(format!("root-{}-malformed.active", std::process::id()));
        fs::write(&marker, "not a runtime marker\n").expect("malformed marker should be written");

        let ownership = acquire_root_ownership([root.path().join("workspace")])
            .expect("malformed registry entries must be ignored");
        drop(ownership);
        fs::remove_file(marker).expect("malformed marker should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn runtime_root_ownership_ignores_unreadable_registry_entries() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().expect("runtime root");
        let registry = root_ownership_registry_path();
        fs::create_dir_all(&registry).expect("ownership registry should exist");
        let marker = registry.join(format!(
            "root-{}-unreadable-{}.active",
            std::process::id(),
            ATOMIC_MARKER_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&marker, "pid=1\nroot=/foreign\n").expect("marker should be written");
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o000))
            .expect("marker should become unreadable");

        let ownership = acquire_root_ownership([root.path().join("workspace")])
            .expect("unreadable registry entries must be ignored");
        drop(ownership);

        fs::set_permissions(&marker, fs::Permissions::from_mode(0o600))
            .expect("marker should be restorable");
        fs::remove_file(marker).expect("unreadable marker should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn runtime_root_registry_markers_are_cross_user_readable() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().expect("runtime root");
        let marker = claim_root_registry_marker(root.path()).expect("registry marker");
        assert_eq!(
            fs::metadata(&marker)
                .expect("registry marker metadata")
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        fs::remove_file(marker).expect("registry marker should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn serialization_lock_is_cross_user_readable() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().expect("serialization root");
        let path = root.path().join("serialization.lock");
        let owner = acquire_root_ownership_serialization_at(&path)
            .expect("advisory lock should be acquired");
        assert_eq!(
            fs::metadata(&path)
                .expect("lock metadata")
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        drop(owner);
        fs::remove_file(path).expect("test lock should be removed");
    }

    #[tokio::test]
    async fn strict_run_marker_is_claimed_before_runtime_resolution() {
        let root = tempfile::tempdir().expect("config root");
        let config = root.path().join("config.yaml");
        fs::write(&config, "instance:\n  id: test\n")
            .expect("central-shaped config should be written");
        let args = RunArgs {
            config: Some(config.clone()),
            dry_run: false,
        };

        let marker = preclaim_strict_run_marker(&args)
            .await
            .expect("preclaim should succeed")
            .expect("central-shaped config should claim a marker");
        let marker_path = super::super::migration::strict_run_marker_path(&config);
        let marker_contents = fs::read_to_string(&marker_path).expect("marker should exist");
        assert!(marker_contents.contains("generation=pending-resolution"));
        marker
            .update_generation("sha256:resolved")
            .expect("marker generation should be updatable");
        assert!(
            fs::read_to_string(&marker_path)
                .expect("updated marker should exist")
                .contains("generation=sha256:resolved")
        );
        drop(marker);
        assert!(!marker_path.exists());
    }

    #[test]
    fn unsuccessful_tasklist_probe_is_treated_as_live_unknown() {
        assert!(tasklist_process_is_alive(false, b"", 1234));
    }

    #[test]
    fn successful_tasklist_probe_requires_the_requested_pid() {
        assert!(tasklist_process_is_alive(
            true,
            b"Image Name PID Session Name\nworker.exe 1234 Console\n",
            1234
        ));
        assert!(!tasklist_process_is_alive(
            true,
            b"Image Name PID Session Name\nworker.exe 5678 Console\n",
            1234
        ));
    }

    #[test]
    fn failed_root_marker_initialization_removes_marker() {
        let root = tempfile::tempdir().expect("runtime root");
        let marker = root.path().join(".opensymphony-instance.lock");
        let file = File::create(&marker).expect("marker should be created");
        drop(file);
        let file = File::open(&marker).expect("marker should be reopenable");

        assert!(initialize_root_marker(file, &marker).is_err());
        assert!(!marker.exists());
    }

    #[test]
    fn auto_capture_candidates_retry_until_capture_completes() {
        let current = issue_set(&["COE-1", "COE-2"]);
        let mut completed = issue_set(&["COE-1"]);

        let candidates = auto_capture_candidates(&current, &mut completed, true);

        assert_eq!(candidates, vec!["COE-2".to_string()]);
        mark_auto_capture_completed(
            &mut completed,
            &candidates,
            &Err(MemoryError::InvalidInput("capture failed".to_string())),
        );
        assert_eq!(completed, issue_set(&["COE-1"]));

        let retry_candidates = auto_capture_candidates(&current, &mut completed, true);
        assert_eq!(retry_candidates, vec!["COE-2".to_string()]);
    }

    #[test]
    fn startup_terminal_issues_retry_capture_after_daemon_restart() {
        let terminal = issue_set(&["COE-1", "COE-2"]);
        assert!(
            initial_auto_capture_completed_issues(&terminal, &BTreeSet::new(), true).is_empty()
        );
        assert_eq!(
            initial_auto_capture_completed_issues(&terminal, &BTreeSet::new(), false),
            terminal
        );
    }

    #[test]
    fn startup_preserves_durable_completed_parent_capture_markers() {
        let terminal = issue_set(&["COE-PARENT", "COE-LEAF"]);
        let recovered = issue_set(&["COE-PARENT"]);

        let mut completed = initial_auto_capture_completed_issues(&terminal, &recovered, true);
        assert_eq!(
            auto_capture_candidates(&terminal, &mut completed, true),
            vec!["COE-LEAF".to_owned()]
        );
    }

    #[test]
    fn auto_capture_candidates_forget_reopened_issues() {
        let current = issue_set(&["COE-2"]);
        let mut completed = issue_set(&["COE-1", "COE-2"]);

        let candidates = auto_capture_candidates(&current, &mut completed, true);

        assert!(candidates.is_empty());
        assert_eq!(completed, issue_set(&["COE-2"]));
    }

    #[test]
    fn auto_capture_result_waits_for_post_capture_steps_before_completing() {
        let mut completed = issue_set(&["COE-1"]);
        let candidates = vec!["COE-2".to_string()];
        let result = Ok(super::super::memory::AutoMemoryReport {
            completed_issue_keys: Vec::new(),
            captured_issue_keys: vec!["COE-2".to_string()],
            archived_issue_keys: Vec::new(),
            docs_written: Vec::new(),
            capture_completed: true,
            docs_sync_completed: false,
            archive_completed: true,
            warnings: vec!["docs sync failed after capture".to_string()],
        });

        mark_auto_capture_completed(&mut completed, &candidates, &result);

        assert_eq!(completed, issue_set(&["COE-1"]));
    }

    #[test]
    fn auto_capture_result_marks_full_workflow_complete() {
        let mut completed = issue_set(&["COE-1"]);
        let candidates = vec!["COE-2".to_string()];
        let result = Ok(super::super::memory::AutoMemoryReport {
            completed_issue_keys: vec!["COE-2".to_string()],
            captured_issue_keys: vec!["COE-2".to_string()],
            archived_issue_keys: Vec::new(),
            docs_written: vec![PathBuf::from("docs/runtime.md")],
            capture_completed: true,
            docs_sync_completed: true,
            archive_completed: true,
            warnings: Vec::new(),
        });

        mark_auto_capture_completed(&mut completed, &candidates, &result);

        assert_eq!(completed, issue_set(&["COE-1", "COE-2"]));
    }

    #[test]
    fn auto_capture_result_does_not_mark_default_noop_complete() {
        let mut completed = issue_set(&["COE-1"]);
        let candidates = vec!["COE-2".to_string()];
        let result = Ok(super::super::memory::AutoMemoryReport::default());

        mark_auto_capture_completed(&mut completed, &candidates, &result);

        assert_eq!(completed, issue_set(&["COE-1"]));
    }

    #[test]
    fn memory_graph_update_publish_requires_completed_capture() {
        let captured = Ok(super::super::memory::AutoMemoryReport {
            completed_issue_keys: vec!["COE-2".to_string()],
            captured_issue_keys: vec!["COE-2".to_string()],
            archived_issue_keys: Vec::new(),
            docs_written: Vec::new(),
            capture_completed: true,
            docs_sync_completed: true,
            archive_completed: true,
            warnings: Vec::new(),
        });
        assert!(should_publish_memory_graph_update(&captured));

        let no_write = Ok(super::super::memory::AutoMemoryReport {
            capture_completed: true,
            ..super::super::memory::AutoMemoryReport::default()
        });
        assert!(!should_publish_memory_graph_update(&no_write));

        let archived = Ok(super::super::memory::AutoMemoryReport {
            archived_issue_keys: vec!["COE-2".to_string()],
            capture_completed: true,
            ..super::super::memory::AutoMemoryReport::default()
        });
        assert!(should_publish_memory_graph_update(&archived));

        let docs_synced = Ok(super::super::memory::AutoMemoryReport {
            docs_written: vec![PathBuf::from("docs/memory.md")],
            capture_completed: true,
            ..super::super::memory::AutoMemoryReport::default()
        });
        assert!(should_publish_memory_graph_update(&docs_synced));

        let failed = Err(MemoryError::InvalidInput("capture failed".to_string()));
        assert!(!should_publish_memory_graph_update(&failed));
    }

    #[test]
    fn memory_graph_updated_record_carries_payload() {
        let update = crate::opensymphony_gateway_schema::memory_graph::MemoryGraphUpdatedEvent {
            schema_version: crate::opensymphony_gateway_schema::version::SchemaVersion::v1(),
            bundle_id: "local-default".to_string(),
            cursor: crate::opensymphony_gateway_schema::cursor::StreamCursor::new(
                42,
                "memory-graph:local-default",
            ),
            updated_at: Utc::now(),
        };

        let record = memory_graph_updated_record(update.clone()).expect("record should build");

        assert_eq!(record.actor, EventActor::system("memory"));
        assert!(matches!(
            record.kind,
            EventKind::MemoryGraphUpdated { ref bundle_id } if bundle_id == "local-default"
        ));
        assert_eq!(
            record.payload,
            Some(serde_json::to_value(update).expect("payload should serialize"))
        );
    }
}
