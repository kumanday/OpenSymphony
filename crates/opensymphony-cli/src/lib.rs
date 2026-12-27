mod debug_session;
mod desktop_launcher;
mod init_repo;
mod install_tooling;
mod memory;
mod memory_init_summary;
mod migration;
mod orchestrator_run;
mod update_repo;

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    net::SocketAddr,
    num::NonZeroU64,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use crate::opensymphony_codex::CODEX_APP_SERVER_KIND;
use crate::opensymphony_control::{
    AgentServerStatus, ControlPlaneServer, DaemonSnapshot, DaemonState, DaemonStatus,
    IssueRuntimeState, IssueSnapshot, MetricsSnapshot, RecentEvent, RecentEventKind, SnapshotStore,
    WorkerOutcome,
};
use crate::opensymphony_domain::{RepositoryRouting, RepositoryRoutingMode};
use crate::opensymphony_openhands::{
    ConversationCreateRequest, LocalServerSupervisor, LocalServerTooling, OpenHandsClient,
    SupervisedServerConfig, SupervisorConfig, TransportConfig,
};
use crate::opensymphony_workflow::{
    Environment, ProcessEnvironment, ResolvedWorkflow, WorkflowDefinition,
};
use crate::opensymphony_workspace::{TerminalRuntimeEnvelope, environment_variable_names_equal};
use chrono::{Duration as ChronoDuration, Utc};
use clap::{Args, Parser, Subcommand};
use install_tooling::{
    DEFAULT_MANAGED_OPENHANDS_TOOL_DIR, default_managed_openhands_tool_dir,
    ensure_openhands_tooling,
};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;
use thiserror::Error;
use tokio::fs;
use tracing::info;
use tracing_subscriber::{EnvFilter, fmt};
use url::Url;

#[derive(Debug, Parser)]
#[command(name = "opensymphony", version)]
#[command(about = "Operate the OpenSymphony local MVP on a trusted machine")]
#[command(
    long_about = "Operate the OpenSymphony local MVP on a trusted machine.\n\nUse this CLI to run the orchestrator, local control-plane demos, preflight checks, and GraphQL-backed Linear workflows.\n\nSafety: local OpenSymphony runs agent activity on the host with process-level isolation only. It is not sandboxed."
)]
pub struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    #[command(about = "Initialize the current target repository with OpenSymphony files")]
    Init(init_repo::InitArgs),
    #[command(about = "Update the installed CLI and refresh template-managed skills")]
    Update(update_repo::UpdateArgs),
    #[command(about = "Install app-managed runtimes and integrations")]
    Install(InstallArgs),
    #[command(
        about = "Install or launch the cached desktop app bundle",
        visible_alias = "desktop"
    )]
    App(desktop_launcher::AppArgs),
    #[command(about = "Run the real orchestrator against the current project workflow")]
    Run(orchestrator_run::RunArgs),
    #[command(about = "Resume an issue conversation for interactive debugging")]
    Debug(debug_session::DebugArgs),
    #[command(about = "Capture, query, and sync project memory")]
    Memory(memory::MemoryArgs),
    #[command(about = "Preflight, apply, and roll back central configuration migration")]
    Migrate(migration::MigrationArgs),
    #[command(about = "Linear operations guarded by OpenSymphony state")]
    Linear(memory::LinearArgs),
    #[command(about = "Serve the local control-plane demo stream")]
    Daemon(DaemonArgs),
    #[command(about = "Attach the FrankenTUI operator client to a control plane")]
    Tui(TuiArgs),
    #[command(about = "Run local preflight checks for trusted-machine deployment")]
    Doctor(DoctorArgs),
    #[command(about = "Smart rehydration: recreate conversations with history preservation")]
    Rehydrate(RehydrateArgs),
}

#[derive(Debug, Args)]
struct InstallArgs {
    #[command(subcommand)]
    target: InstallTarget,
}

#[derive(Debug, Subcommand)]
enum InstallTarget {
    #[command(
        name = "openhands",
        about = "Install the pinned app-managed OpenHands agent-server runtime"
    )]
    OpenHands(InstallOpenHandsArgs),
}

#[derive(Debug, Args)]
struct InstallOpenHandsArgs {}

#[derive(Debug, Args)]
struct DaemonArgs {
    #[arg(help = "Socket address for the local control-plane HTTP and SSE server")]
    #[arg(long, default_value = "127.0.0.1:2468")]
    bind: SocketAddr,
    #[arg(help = "Milliseconds between sample snapshot updates")]
    #[arg(long, default_value = "1200")]
    sample_interval_ms: NonZeroU64,
}

#[derive(Debug, Args)]
struct TuiArgs {
    #[arg(help = "Control-plane base URL")]
    #[arg(long, default_value = "http://127.0.0.1:2468/")]
    url: Url,
    #[arg(help = "Exit after the specified number of milliseconds; useful for smoke tests")]
    #[arg(long)]
    exit_after_ms: Option<u64>,
}

const DEFAULT_DOCTOR_CONFIG_FILE: &str = "config.yaml";

#[derive(Debug, Args)]
pub struct DoctorArgs {
    #[arg(help = "Doctor config YAML path; defaults to ./config.yaml when present")]
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(help = "Run the live OpenHands probe instead of static preflight only")]
    #[arg(long)]
    live_openhands: bool,
    #[arg(help = "Rehydrate all conversations missing LLM API keys")]
    #[arg(long)]
    rehydrate: bool,
    #[arg(help = "Maximum events to include in summary during rehydration")]
    #[arg(long, default_value = "50")]
    max_summary_events: usize,
    #[arg(help = "Skip summarization during rehydration (faster, but no context preserved)")]
    #[arg(long)]
    no_summary: bool,
}

#[derive(Debug, Args)]
pub struct RehydrateArgs {
    #[arg(help = "Issue identifier to rehydrate (e.g., COE-123)")]
    issue: String,
    #[arg(long, help = "Central or repository runtime config YAML path")]
    config: Option<PathBuf>,
    #[arg(help = "Reason for rehydration")]
    #[arg(long, default_value = "manual rehydration via CLI")]
    reason: String,
    #[arg(help = "Maximum events to include in summary")]
    #[arg(long, default_value = "50")]
    max_summary_events: usize,
    #[arg(help = "Skip summarization (faster, but no context preserved)")]
    #[arg(long)]
    no_summary: bool,
}

#[derive(Debug, Deserialize)]
struct DoctorConfig {
    target_repo: Option<String>,
    openhands: OpenHandsDoctorConfig,
    #[serde(default)]
    linear: LinearDoctorConfig,
}

#[derive(Debug, Default, Deserialize)]
struct RehydrateConfigFile {
    #[serde(default)]
    target_repo: Option<String>,
    #[serde(default)]
    openhands: RehydrateOpenHandsConfig,
}

#[derive(Debug, Default, Deserialize)]
struct RehydrateOpenHandsConfig {
    #[serde(default)]
    tool_dir: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenHandsDoctorConfig {
    #[serde(default)]
    tool_dir: Option<String>,
    probe_model: Option<String>,
    probe_api_key_env: Option<String>,
    probe_llm_base_url_env: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct LinearDoctorConfig {
    #[serde(default)]
    enabled: bool,
}

struct DoctorRuntimeConfig {
    target_repo: PathBuf,
    workflow_path: PathBuf,
    instruction_path_required: bool,
    workflow: ResolvedWorkflow,
    tool_dir: Option<PathBuf>,
    probe_model: Option<String>,
    probe_api_key_env: Option<String>,
    probe_llm_base_url_env: Option<String>,
    checkout_credential_envs: BTreeSet<String>,
}

struct RehydrateRuntimeConfig {
    workflow: ResolvedWorkflow,
    tool_dir: Option<PathBuf>,
    repository_routing: Option<RepositoryRouting>,
    repository_checkouts:
        Option<BTreeMap<String, crate::opensymphony_workspace::CheckoutRepository>>,
}

fn strict_recovery_enabled(repository_routing: Option<&RepositoryRouting>) -> bool {
    repository_routing
        .is_some_and(|routing| matches!(routing.mode, RepositoryRoutingMode::ProjectSet))
}

fn strict_recovery_configured(
    repository_routing: Option<&RepositoryRouting>,
    repository_checkouts: Option<
        &BTreeMap<String, crate::opensymphony_workspace::CheckoutRepository>,
    >,
) -> bool {
    let _ = repository_checkouts;
    strict_recovery_enabled(repository_routing)
}

fn live_openhands_checks_blocked(
    repository_routing: Option<&RepositoryRouting>,
    repository_checkouts: Option<
        &BTreeMap<String, crate::opensymphony_workspace::CheckoutRepository>,
    >,
) -> bool {
    strict_recovery_configured(repository_routing, repository_checkouts)
}

struct DoctorWorkflowEnvironment {
    fallback_linear_api_key: bool,
    blocked: BTreeSet<String>,
}

impl Environment for DoctorWorkflowEnvironment {
    fn get(&self, name: &str) -> Option<String> {
        if self
            .blocked
            .iter()
            .any(|blocked| environment_variable_names_equal(blocked, name))
        {
            return None;
        }
        env::var_os(name)
            .map(|value| value.to_string_lossy().into_owned())
            .or_else(|| {
                if self.fallback_linear_api_key
                    && environment_variable_names_equal(name, "LINEAR_API_KEY")
                {
                    Some("doctor-linear-disabled-placeholder".to_string())
                } else {
                    None
                }
            })
    }
}

#[derive(Debug, Serialize)]
struct DoctorProbeIssue<'a> {
    identifier: &'a str,
    title: &'a str,
    state: &'a str,
    description: Option<&'a str>,
    priority: Option<u8>,
    labels: Vec<&'a str>,
    url: &'a str,
}

#[derive(Debug, Error)]
enum ExpandEnvTokensError {
    #[error("missing environment variable(s): {vars}")]
    MissingVars { vars: String },
    #[error("unterminated environment token `${{{token}}}`")]
    UnterminatedToken { token: String },
}

#[derive(Debug, Error)]
enum ResolveDoctorConfigError {
    #[error("{field}: {source}")]
    Field {
        field: &'static str,
        #[source]
        source: ExpandEnvTokensError,
    },
}

#[derive(Clone, Copy)]
enum CheckStatus {
    Pass,
    Warn,
    Fail,
    Skip,
}

struct CheckResult {
    status: CheckStatus,
    name: &'static str,
    detail: String,
}

impl CheckResult {
    fn pass(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status: CheckStatus::Pass,
            name,
            detail: detail.into(),
        }
    }

    fn warn(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status: CheckStatus::Warn,
            name,
            detail: detail.into(),
        }
    }

    fn fail(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status: CheckStatus::Fail,
            name,
            detail: detail.into(),
        }
    }

    fn skip(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status: CheckStatus::Skip,
            name,
            detail: detail.into(),
        }
    }
}

struct ToolingInspection {
    tooling: Option<LocalServerTooling>,
    checks: Vec<CheckResult>,
}

pub async fn run() -> ExitCode {
    init_tracing();
    let cli = Cli::parse();
    match cli.command {
        Command::Init(args) => init_repo::run_command(args).await,
        Command::Update(args) => update_repo::run_command(args).await,
        Command::Install(args) => run_install(args).await,
        Command::App(args) => desktop_launcher::run_command(args).await,
        Command::Run(args) => orchestrator_run::run_command(args).await,
        Command::Debug(args) => debug_session::run_command(args).await,
        Command::Memory(args) => memory::run_command(args).await,
        Command::Migrate(args) => migration::run(args).await,
        Command::Linear(args) => memory::run_linear_command(args).await,
        Command::Doctor(args) => run_doctor(args).await,
        Command::Daemon(args) => run_daemon(args).await,
        Command::Tui(args) => run_tui(args).await,
        Command::Rehydrate(args) => run_rehydrate(args).await,
    }
}

async fn run_install(args: InstallArgs) -> ExitCode {
    match args.target {
        InstallTarget::OpenHands(args) => run_install_openhands(args).await,
    }
}

async fn run_install_openhands(_args: InstallOpenHandsArgs) -> ExitCode {
    let tool_dir = match default_managed_openhands_tool_dir() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(1);
        }
    };

    println!(
        "Installing pinned OpenHands tooling into {}",
        tool_dir.display()
    );

    match ensure_openhands_tooling(&tool_dir).await {
        Ok(report) => {
            println!("{}", report.summary());
            println!(
                "Managed local OpenHands is ready. Point `openhands.tool_dir` at {}.",
                tool_dir.display()
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

async fn run_daemon(args: DaemonArgs) -> ExitCode {
    match run_daemon_command(args.bind, args.sample_interval_ms).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

async fn run_daemon_command(
    bind: SocketAddr,
    sample_interval_ms: NonZeroU64,
) -> Result<(), CommandError> {
    let store = SnapshotStore::new(sample_snapshot(0));
    spawn_demo_updates(
        store.clone(),
        Duration::from_millis(sample_interval_ms.get()),
    );
    let server = ControlPlaneServer::new(store);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    info!(%bind, "control plane listening");

    let server_task = tokio::spawn(async move { server.serve(listener).await });
    tokio::select! {
        result = server_task => {
            result.map_err(CommandError::Join)??;
            Ok(())
        }
        _ = tokio::signal::ctrl_c() => {
            info!("shutting down control plane");
            Ok(())
        }
    }
}

async fn run_tui(args: TuiArgs) -> ExitCode {
    match run_tui_command(args.url, args.exit_after_ms).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

async fn run_tui_command(url: Url, exit_after_ms: Option<u64>) -> Result<(), CommandError> {
    let exit_after = exit_after_ms.map(Duration::from_millis);
    tokio::task::spawn_blocking(move || crate::opensymphony_tui::run_operator(url, exit_after))
        .await
        .map_err(CommandError::Join)?
        .map_err(CommandError::Tui)
}

async fn run_doctor(args: DoctorArgs) -> ExitCode {
    let cwd = match env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("failed to determine current directory: {e}");
            return ExitCode::from(1);
        }
    };

    let config_path = match &args.config {
        Some(path) => path.clone(),
        None => {
            let candidate = orchestrator_run::config::select_config_path(&cwd, None)
                .unwrap_or_else(|| cwd.join(DEFAULT_DOCTOR_CONFIG_FILE));
            if candidate.exists() {
                candidate
            } else {
                eprintln!("error: no config file found at ./{DEFAULT_DOCTOR_CONFIG_FILE}");
                eprintln!(
                    "hint: create a config.yaml in the current directory, or specify --config <path>"
                );
                return ExitCode::from(1);
            }
        }
    };

    run_doctor_command(
        config_path,
        args.live_openhands,
        args.rehydrate,
        args.max_summary_events,
        args.no_summary,
    )
    .await
}

async fn run_rehydrate(args: RehydrateArgs) -> ExitCode {
    match run_rehydrate_command(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rehydration failed: {error}");
            ExitCode::from(1)
        }
    }
}

pub async fn run_doctor_command(
    config_path: PathBuf,
    live_openhands: bool,
    rehydrate: bool,
    max_summary_events: usize,
    no_summary: bool,
) -> ExitCode {
    let mut checks = Vec::new();

    let raw_config = match fs::read_to_string(&config_path).await {
        Ok(raw) => raw,
        Err(error) => {
            checks.push(CheckResult::fail(
                "config",
                format!("failed to read {}: {error}", config_path.display()),
            ));
            print_checks(&checks);
            return ExitCode::from(1);
        }
    };
    let central_config = if orchestrator_run::config::looks_like_central_config(&raw_config) {
        match orchestrator_run::config::load_central_config(&config_path).await {
            Ok(config) => Some(config),
            Err(error) => {
                checks.push(CheckResult::fail("config", error.to_string()));
                print_checks(&checks);
                return ExitCode::from(1);
            }
        }
    } else {
        None
    };
    let config = match central_config.as_ref() {
        Some(central) => {
            checks.push(CheckResult::pass(
                "config",
                format!("parsed central config {}", config_path.display()),
            ));
            let (probe_model, probe_api_key_env, probe_llm_base_url_env) =
                central_doctor_probe_settings(&central.workflow_front_matter);
            DoctorConfig {
                target_repo: central.target_repo().map(|path| path.display().to_string()),
                openhands: OpenHandsDoctorConfig {
                    tool_dir: central.tool_dir().map(|path| path.display().to_string()),
                    probe_model,
                    probe_api_key_env,
                    probe_llm_base_url_env,
                },
                linear: LinearDoctorConfig { enabled: true },
            }
        }
        None => match load_config(&config_path).await {
            Ok(config) => {
                checks.push(CheckResult::pass(
                    "config",
                    format!("parsed {}", config_path.display()),
                ));
                config
            }
            Err(error) => {
                checks.push(CheckResult::fail("config", error));
                print_checks(&checks);
                return ExitCode::from(1);
            }
        },
    };

    let config_root = config_path.parent().unwrap_or_else(|| Path::new("."));
    let configured_target_repo = match config
        .target_repo
        .as_deref()
        .map(|target_repo| resolve_required_path(config_root, "target_repo", target_repo))
        .transpose()
    {
        Ok(target_repo) => target_repo,
        Err(error) => {
            checks.push(CheckResult::fail("config", error.to_string()));
            print_checks(&checks);
            return ExitCode::from(1);
        }
    };
    // Use configured target_repo, or auto-detect:
    // 1. If config_root contains WORKFLOW.md, use config_root (for real projects like StackPerf)
    // 2. Otherwise, fall back to cargo workspace root + examples/target-repo (for OpenSymphony tests)
    let target_repo = match configured_target_repo.clone() {
        Some(target_repo) => target_repo,
        None => {
            let workflow_in_config = config_root.join("WORKFLOW.md");
            if workflow_in_config.exists() {
                // Real project: config.yaml and WORKFLOW.md are in the same directory
                config_root.to_path_buf()
            } else {
                // OpenSymphony test setup: find cargo workspace and use examples/target-repo
                let repo_root = find_cargo_workspace_root(config_root)
                    .unwrap_or_else(|| config_root.to_path_buf());
                repo_root.join("examples/target-repo")
            }
        }
    };
    let runtime = resolve_doctor_runtime(
        &config,
        config_root,
        &target_repo,
        central_config
            .as_ref()
            .and_then(|central| central.repository_instruction_path.as_deref()),
        central_config
            .as_ref()
            .map(|central| &central.workflow_front_matter),
        central_config
            .as_ref()
            .map(|central| {
                crate::opensymphony_workspace::checkout_credential_environment_variables(
                    &central.repository_checkouts,
                )
            })
            .unwrap_or_default(),
    );

    // For repo check, try to find the cargo workspace root from the config_root
    // This allows the doctor to work with non-Rust projects (no Cargo.toml at target_repo)
    // while still reporting the cargo workspace location if one exists
    let repo_root = find_cargo_workspace_root(config_root).unwrap_or_else(|| target_repo.clone());
    checks.push(check_repo_root(&repo_root));

    let (runtime, rendered_probe_prompt) = match runtime {
        Ok(runtime) => {
            checks.push(
                check_target_repo(
                    &runtime.target_repo,
                    &runtime.workflow_path,
                    runtime.instruction_path_required,
                )
                .await,
            );
            checks.push(check_workflow(&runtime));

            let rendered_probe_prompt = match render_doctor_probe_prompt(&runtime.workflow) {
                Ok(prompt) => {
                    checks.push(CheckResult::pass(
                        "workflow-prompt",
                        format!(
                            "rendered {} characters from {}",
                            prompt.len(),
                            runtime.workflow_path.display()
                        ),
                    ));
                    prompt
                }
                Err(error) => {
                    checks.push(CheckResult::fail("workflow-prompt", error));
                    print_checks(&checks);
                    return ExitCode::from(1);
                }
            };

            checks.push(check_workspace_root(&runtime.workflow.config.workspace.root).await);
            checks.push(check_local_safety());
            checks.push(check_openhands_transport(&runtime.workflow));
            checks.push(check_linear(&config.linear, &runtime.workflow));
            (runtime, rendered_probe_prompt)
        }
        Err(error) => {
            let fallback_target_repo =
                configured_target_repo.unwrap_or_else(|| config_root.to_path_buf());
            checks.push(
                check_target_repo(
                    &fallback_target_repo,
                    &fallback_target_repo.join("WORKFLOW.md"),
                    true,
                )
                .await,
            );
            checks.push(CheckResult::fail("workflow", error));
            print_checks(&checks);
            return ExitCode::from(1);
        }
    };

    let managed_local = match managed_local_openhands_enabled(&runtime.workflow) {
        Ok(enabled) => enabled,
        Err(error) => {
            checks.push(CheckResult::fail("openhands-auth", error));
            print_checks(&checks);
            return ExitCode::from(1);
        }
    };

    let prerequisite_checks = check_required_commands(managed_local);
    let prerequisite_failures = prerequisite_checks
        .iter()
        .any(|check| matches!(check.status, CheckStatus::Fail));
    checks.extend(prerequisite_checks);

    let mut tooling = None;
    if managed_local {
        let Some(tool_dir) = runtime.tool_dir.as_ref() else {
            checks.push(CheckResult::fail(
                "openhands-tooling",
                managed_local_tool_dir_required_message(),
            ));
            print_checks(&checks);
            return ExitCode::from(1);
        };

        if prerequisite_failures {
            checks.push(CheckResult::skip(
                "openhands-install",
                format!(
                    "skipped automatic bootstrap for {} because prerequisite checks failed",
                    tool_dir.display()
                ),
            ));
        } else {
            match ensure_openhands_tooling(tool_dir).await {
                Ok(report) => checks.push(CheckResult::pass("openhands-install", report.summary())),
                Err(error) => {
                    checks.push(CheckResult::fail("openhands-install", error.to_string()))
                }
            }
        }

        checks.push(check_tool_dir(tool_dir).await);
        let ToolingInspection {
            tooling: inspected_tooling,
            checks: tooling_checks,
        } = inspect_local_tooling(tool_dir);
        checks.extend(tooling_checks);
        tooling = inspected_tooling;
    } else {
        checks.push(CheckResult::skip(
            "openhands-install",
            "configured OpenHands transport does not require managed local tooling",
        ));
        checks.push(CheckResult::skip(
            "openhands-tooling",
            "managed local OpenHands tooling not required for configured transport",
        ));
    }

    // Track supervisor for cleanup after rehydration (if both live_openhands and rehydrate)
    let mut live_checks_supervisor = None;

    if live_openhands {
        if live_openhands_checks_blocked(
            central_config
                .as_ref()
                .map(|central| &central.repository_routing),
            central_config
                .as_ref()
                .map(|central| &central.repository_checkouts),
        ) {
            checks.push(CheckResult::fail(
                "openhands-live",
                "live OpenHands checks are unavailable when verified checkout policies are configured; use issue-scoped strict recovery",
            ));
        } else {
            let live_checks =
                run_live_openhands_checks(&runtime, &rendered_probe_prompt, tooling.as_ref()).await;
            checks.extend(live_checks.checks);
            live_checks_supervisor = live_checks.supervisor;
        }
    } else {
        checks.push(CheckResult::skip(
            "openhands-live",
            "live OpenHands checks skipped; rerun with --live-openhands on a prepared machine",
        ));
    }

    // Run bulk rehydration if requested
    if rehydrate {
        if strict_recovery_configured(
            central_config
                .as_ref()
                .map(|central| &central.repository_routing),
            central_config
                .as_ref()
                .map(|central| &central.repository_checkouts),
        ) {
            checks.push(CheckResult::fail(
                "rehydration",
                "bulk doctor rehydration is unavailable when verified checkout policies are configured; use issue-scoped strict recovery",
            ));
        } else {
            match run_doctor_rehydration(&runtime, max_summary_events, no_summary).await {
                Ok((success_count, total_count)) => {
                    let fail_count = total_count - success_count;
                    checks.push(CheckResult::pass(
                        "rehydration",
                        format!(
                            "rehydrated {}/{} conversations ({} failed)",
                            success_count, total_count, fail_count
                        ),
                    ));
                }
                Err(error) => {
                    checks.push(CheckResult::fail("rehydration", error));
                }
            }
        }
    }

    // Stop supervisor if it was started and not already stopped
    if let Some(mut supervisor) = live_checks_supervisor {
        match supervisor.stop() {
            Ok(status) => checks.push(CheckResult::pass(
                "openhands-supervisor-stop",
                format!("stopped {}", status.base_url),
            )),
            Err(error) => checks.push(CheckResult::fail(
                "openhands-supervisor-stop",
                error.to_string(),
            )),
        }
    }

    print_checks(&checks);
    if checks
        .iter()
        .any(|check| matches!(check.status, CheckStatus::Fail))
    {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn central_doctor_probe_settings(
    front_matter: &crate::opensymphony_workflow::WorkflowFrontMatter,
) -> (Option<String>, Option<String>, Option<String>) {
    let llm = front_matter
        .openhands
        .conversation
        .agent
        .as_ref()
        .and_then(|agent| agent.llm.as_ref());
    (
        llm.and_then(|llm| llm.model.clone()),
        llm.and_then(|llm| llm.api_key_env.clone()),
        llm.and_then(|llm| llm.base_url_env.clone()),
    )
}

/// Bulk rehydration for all workspaces with missing/corrupted LLM API keys
async fn run_doctor_rehydration(
    runtime: &DoctorRuntimeConfig,
    max_summary_events: usize,
    no_summary: bool,
) -> Result<(usize, usize), String> {
    // Returns (success_count, total_count)
    use crate::opensymphony_domain::{
        IssueId, IssueIdentifier, IssueState, IssueStateCategory, RunAttempt, TimestampMs, WorkerId,
    };
    use crate::opensymphony_openhands::{
        IssueConversationManifest, IssueSessionRunner, IssueSessionRunnerConfig, RehydrationOptions,
    };
    use crate::opensymphony_workspace::{
        RunDescriptor, RunManifest, WorkspaceManager, WorkspaceManagerConfig,
    };

    // Create workspace manager
    let workspace_config = WorkspaceManagerConfig {
        root: runtime.workflow.config.workspace.root.clone(),
        hooks: crate::opensymphony_workspace::HookConfig {
            after_create: runtime
                .workflow
                .config
                .hooks
                .after_create
                .clone()
                .map(crate::opensymphony_workspace::HookDefinition::shell),
            before_run: runtime
                .workflow
                .config
                .hooks
                .before_run
                .clone()
                .map(crate::opensymphony_workspace::HookDefinition::shell),
            after_run: runtime
                .workflow
                .config
                .hooks
                .after_run
                .clone()
                .map(crate::opensymphony_workspace::HookDefinition::shell),
            before_remove: runtime
                .workflow
                .config
                .hooks
                .before_remove
                .clone()
                .map(crate::opensymphony_workspace::HookDefinition::shell),
            timeout: Duration::from_millis(runtime.workflow.config.hooks.timeout_ms),
        },
        cleanup: crate::opensymphony_workspace::CleanupConfig {
            remove_terminal_workspaces: false,
        },
    };

    let workspace_manager = WorkspaceManager::new(workspace_config)
        .map_err(|e| format!("failed to create workspace manager: {e}"))?;

    // List all workspaces
    let workspaces = workspace_manager
        .list_all_workspaces()
        .await
        .map_err(|e| format!("failed to list workspaces: {e}"))?;

    if workspaces.is_empty() {
        return Ok((0, 0));
    }

    println!(
        "\n🔍 Found {} workspace(s) to check for rehydration",
        workspaces.len()
    );

    // Create OpenHands client
    let transport = TransportConfig::from_workflow(&runtime.workflow, &ProcessEnvironment)
        .map_err(|e| format!("failed to create transport config: {e}"))?;
    let client = OpenHandsClient::new(transport);

    let runner_config = IssueSessionRunnerConfig::default();
    let runner = IssueSessionRunner::new(client.clone(), runner_config.clone());

    let mut success_count = 0;
    let total_count = workspaces.len();

    for (workspace, _manifest) in workspaces {
        let issue_id = workspace.issue_id().to_string();
        let identifier = workspace.identifier().to_string();

        // Load conversation manifest
        let manifest_path = workspace.conversation_manifest_path();
        let manifest_content = match workspace_manager
            .read_text_artifact(&workspace, &manifest_path)
            .await
        {
            Ok(Some(content)) => content,
            Ok(None) => {
                println!("  ⚠️  {identifier}: No conversation manifest found, skipping");
                continue;
            }
            Err(e) => {
                println!("  ⚠️  {identifier}: Failed to read manifest: {e}");
                continue;
            }
        };

        let old_manifest: IssueConversationManifest = match serde_json::from_str(&manifest_content)
        {
            Ok(m) => m,
            Err(e) => {
                println!("  ⚠️  {identifier}: Failed to parse manifest: {e}");
                continue;
            }
        };

        let conversation_id = old_manifest.conversation_id.clone();
        let conversation_id_str = conversation_id.as_str();

        // Always rehydrate when --rehydrate is passed
        // This ensures all conversations get the current API key from environment
        println!("  🔄 {identifier}: Rehydrating conversation {conversation_id_str}...");

        let run_descriptor = RunDescriptor::new("doctor-rehydrate", 1);
        let mut run_manifest = RunManifest::new(&workspace, &run_descriptor);

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("valid system time")
            .as_millis() as u64;

        let run_attempt = RunAttempt::new(
            WorkerId::new("doctor-worker").expect("valid worker id"),
            IssueId::new(&issue_id).expect("valid issue id"),
            IssueIdentifier::new(&identifier).expect("valid identifier"),
            workspace.workspace_path().to_path_buf(),
            TimestampMs::new(now),
            None,
            8,
        );

        let dummy_issue = crate::opensymphony_domain::NormalizedIssue {
            id: IssueId::new(&issue_id).expect("valid issue id"),
            identifier: IssueIdentifier::new(&identifier).expect("valid identifier"),
            title: "Doctor Rehydration".to_string(),
            description: None,
            priority: None,
            state: IssueState {
                id: None,
                name: "In Progress".to_string(),
                category: IssueStateCategory::Active,
            },
            branch_name: None,
            pr_url: None,
            pr_urls: Vec::new(),
            url: None,
            labels: vec![],
            project_id: None,
            project_slug: None,
            project_name: None,
            parent_id: None,
            repository_binding: None,
            blocked_by: vec![],
            sub_issues: vec![],
            created_at: None,
            updated_at: None,
        };

        let options = RehydrationOptions {
            reason: "Doctor: LLM API key missing or conversation corrupted".to_string(),
            summarize: !no_summary,
            max_summary_events,
        };

        match runner
            .rehydrate_conversation(
                &workspace_manager,
                &workspace,
                &mut run_manifest,
                &run_attempt,
                &dummy_issue,
                &runtime.workflow,
                &old_manifest,
                options,
            )
            .await
        {
            Ok(_result) => {
                println!("  ✓  {identifier}: Rehydrated successfully");
                success_count += 1;
            }
            Err(e) => {
                println!("  ✗  {identifier}: Rehydration failed: {e}");
            }
        }
    }

    println!();
    Ok((success_count, total_count))
}

async fn load_config(path: &Path) -> Result<DoctorConfig, String> {
    let raw = fs::read_to_string(path)
        .await
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    let config = serde_yaml::from_str(&raw)
        .map_err(|error| format!("failed to parse {}: {error}", path.display()))?;
    resolve_doctor_config(config)
        .map_err(|error| format!("failed to expand {}: {error}", path.display()))
}

fn resolve_doctor_config(
    mut config: DoctorConfig,
) -> Result<DoctorConfig, ResolveDoctorConfigError> {
    if let Some(target_repo) = config.target_repo.take() {
        config.target_repo = Some(resolve_required_config_value("target_repo", &target_repo)?);
    }

    let tool_dir = config.openhands.tool_dir.take();
    config.openhands.tool_dir =
        resolve_present_optional_config_value("openhands.tool_dir", tool_dir.as_deref())?;

    let probe_model = config.openhands.probe_model.take();
    config.openhands.probe_model =
        resolve_optional_config_value("openhands.probe_model", probe_model.as_deref())?;

    let probe_api_key_env = config.openhands.probe_api_key_env.take();
    config.openhands.probe_api_key_env =
        resolve_optional_config_value("openhands.probe_api_key_env", probe_api_key_env.as_deref())?;

    Ok(config)
}

fn expand_env_tokens(input: &str) -> Result<String, ExpandEnvTokensError> {
    let mut expanded = String::new();
    let mut chars = input.chars().peekable();
    let mut missing = BTreeSet::new();

    while let Some(ch) = chars.next() {
        if ch == '$' && chars.peek() == Some(&'{') {
            let _ = chars.next();
            let mut key = String::new();
            let mut closed = false;
            for next in chars.by_ref() {
                if next == '}' {
                    closed = true;
                    break;
                }
                key.push(next);
            }
            if !closed {
                return Err(ExpandEnvTokensError::UnterminatedToken { token: key });
            }
            match env::var(&key) {
                Ok(value) => expanded.push_str(&value),
                Err(_) => {
                    missing.insert(key);
                }
            }
        } else {
            expanded.push(ch);
        }
    }

    if missing.is_empty() {
        Ok(expanded)
    } else {
        Err(ExpandEnvTokensError::MissingVars {
            vars: missing.into_iter().collect::<Vec<_>>().join(", "),
        })
    }
}

fn resolve_required_config_value(
    field: &'static str,
    raw: &str,
) -> Result<String, ResolveDoctorConfigError> {
    expand_env_tokens(raw).map_err(|source| ResolveDoctorConfigError::Field { field, source })
}

fn resolve_optional_config_value(
    field: &'static str,
    raw: Option<&str>,
) -> Result<Option<String>, ResolveDoctorConfigError> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    match expand_env_tokens(raw) {
        Ok(value) => Ok(match value.trim() {
            "" => None,
            normalized => Some(normalized.to_owned()),
        }),
        Err(ExpandEnvTokensError::MissingVars { .. }) => Ok(None),
        Err(source) => Err(ResolveDoctorConfigError::Field { field, source }),
    }
}

fn resolve_present_optional_config_value(
    field: &'static str,
    raw: Option<&str>,
) -> Result<Option<String>, ResolveDoctorConfigError> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    resolve_required_config_value(field, raw).map(|value| match value.trim() {
        "" => None,
        normalized => Some(normalized.to_owned()),
    })
}

fn resolve_path(base: &Path, raw: &str) -> PathBuf {
    let path = expand_home_path(raw);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn expand_home_path(raw: &str) -> PathBuf {
    if raw == "~" {
        return open_user_home_dir().unwrap_or_else(|| PathBuf::from(raw));
    }

    if let Some(rest) = raw.strip_prefix("~/") {
        return open_user_home_dir()
            .map(|home| home.join(rest))
            .unwrap_or_else(|| PathBuf::from(raw));
    }

    PathBuf::from(raw)
}

fn open_user_home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn recommended_openhands_tool_dir() -> &'static str {
    DEFAULT_MANAGED_OPENHANDS_TOOL_DIR
}

fn managed_local_tool_dir_required_message() -> String {
    format!(
        "managed local OpenHands requires `openhands.tool_dir` in config.yaml (recommended: {})",
        recommended_openhands_tool_dir()
    )
}

fn resolve_required_path(
    base: &Path,
    field: &'static str,
    raw: &str,
) -> Result<PathBuf, ResolveDoctorConfigError> {
    resolve_required_config_value(field, raw).map(|value| resolve_path(base, &value))
}

fn find_cargo_workspace_root(path: &Path) -> Option<PathBuf> {
    let start = if path.is_file() { path.parent()? } else { path };
    start
        .ancestors()
        .find(|candidate| candidate.join("Cargo.toml").is_file())
        .map(normalize_workspace_root)
}

fn normalize_workspace_root(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    } else {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }
}

fn effective_openhands_probe_base_url(
    configured_base_url: &str,
    started_supervisor_base_url: Option<&str>,
) -> String {
    started_supervisor_base_url
        .unwrap_or(configured_base_url)
        .to_string()
}

fn build_doctor_transport(
    runtime: &DoctorRuntimeConfig,
    base_url_override: Option<String>,
) -> Result<TransportConfig, String> {
    let environment =
        BlockedEnvironment::new(ProcessEnvironment, runtime.checkout_credential_envs.clone());
    let transport = TransportConfig::from_workflow(&runtime.workflow, &environment)
        .map_err(|error| error.to_string())?;
    Ok(match base_url_override {
        Some(base_url) => TransportConfig::new(base_url).with_auth(transport.auth().clone()),
        None => transport,
    })
}

fn resolve_doctor_runtime(
    config: &DoctorConfig,
    config_root: &Path,
    default_target_repo: &Path,
    central_instruction_path: Option<&Path>,
    central_front_matter: Option<&crate::opensymphony_workflow::WorkflowFrontMatter>,
    checkout_credential_envs: BTreeSet<String>,
) -> Result<DoctorRuntimeConfig, String> {
    let target_repo = config
        .target_repo
        .as_deref()
        .map(|target_repo| resolve_path(config_root, target_repo))
        .unwrap_or_else(|| default_target_repo.to_path_buf());
    let workflow_path = central_instruction_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| target_repo.join("WORKFLOW.md"));
    let instruction_path_required =
        central_front_matter.is_none() || central_instruction_path.is_some();
    let workflow = if central_front_matter.is_some() && central_instruction_path.is_none() {
        WorkflowDefinition::parse("")
            .map_err(|error| format!("failed to parse central workflow front matter: {error}"))?
    } else {
        WorkflowDefinition::load_from_path(&workflow_path)
            .map_err(|error| format!("failed to load {}: {error}", workflow_path.display()))?
    };
    let workflow = central_front_matter
        .cloned()
        .map(|front_matter| WorkflowDefinition {
            front_matter,
            prompt_template: workflow.prompt_template.clone(),
        })
        .unwrap_or(workflow);
    let workflow = resolve_doctor_workflow(&workflow, &target_repo, config.linear.enabled)
        .map_err(|error| format!("failed to resolve {}: {error}", workflow_path.display()))?;

    Ok(DoctorRuntimeConfig {
        target_repo,
        workflow_path,
        instruction_path_required,
        workflow,
        tool_dir: config
            .openhands
            .tool_dir
            .as_deref()
            .map(|value| resolve_path(config_root, value)),
        probe_model: config.openhands.probe_model.clone(),
        probe_api_key_env: config.openhands.probe_api_key_env.clone(),
        probe_llm_base_url_env: config.openhands.probe_llm_base_url_env.clone(),
        checkout_credential_envs,
    })
}

fn resolve_doctor_workflow(
    workflow: &WorkflowDefinition,
    target_repo: &Path,
    linear_enabled: bool,
) -> Result<ResolvedWorkflow, crate::opensymphony_workflow::WorkflowConfigError> {
    if linear_enabled || workflow.front_matter.tracker.api_key.is_some() {
        workflow.resolve_with_process_env(target_repo)
    } else {
        workflow.resolve(
            target_repo,
            &DoctorWorkflowEnvironment {
                fallback_linear_api_key: true,
                blocked: BTreeSet::new(),
            },
        )
    }
}

fn render_doctor_probe_prompt(workflow: &ResolvedWorkflow) -> Result<String, String> {
    let issue = DoctorProbeIssue {
        identifier: "DOCTOR-PROBE",
        title: "Doctor workflow/runtime probe",
        state: "In Progress",
        description: Some(
            "Validate that the target repository workflow resolves and renders inside the doctor runtime path.",
        ),
        priority: Some(3),
        labels: vec!["doctor", "probe"],
        url: "https://github.com/OpenHands/OpenSymphony/issues/DOCTOR-PROBE",
    };

    workflow.render_prompt(&issue, None).map_err(|error| {
        format!(
            "failed to render the target repo workflow prompt with the doctor probe issue shape: {error}"
        )
    })
}

fn check_workflow(runtime: &DoctorRuntimeConfig) -> CheckResult {
    let linear_mode =
        if runtime.workflow.config.tracker.api_key == "doctor-linear-disabled-placeholder" {
            "tracker api_key fallback relaxed because `linear.enabled` is false"
        } else {
            "tracker auth resolved"
        };

    CheckResult::pass(
        "workflow",
        format!(
            "resolved {} -> workspace {}, OpenHands {}, project {}, {linear_mode}",
            runtime.workflow_path.display(),
            runtime.workflow.config.workspace.root.display(),
            runtime.workflow.extensions.openhands.transport.base_url,
            runtime.workflow.config.tracker.project_slug,
        ),
    )
}

fn check_repo_root(repo_root: &Path) -> CheckResult {
    if repo_root.join("Cargo.toml").exists() {
        CheckResult::pass(
            "repo",
            format!("found Cargo workspace at {}", repo_root.display()),
        )
    } else {
        // Not a failure - doctor works with non-Rust projects too
        CheckResult::pass(
            "repo",
            format!(
                "no Cargo workspace at {} (non-Rust project)",
                repo_root.display()
            ),
        )
    }
}

async fn check_target_repo(
    target_repo: &Path,
    workflow_path: &Path,
    instruction_path_required: bool,
) -> CheckResult {
    if !target_repo.exists() {
        return CheckResult::fail(
            "target-repo",
            format!("missing target repo {}", target_repo.display()),
        );
    }

    if !instruction_path_required {
        CheckResult::pass(
            "target-repo",
            format!(
                "found target repo {}; using central workflow front matter",
                target_repo.display()
            ),
        )
    } else if workflow_path.exists() {
        CheckResult::pass("target-repo", format!("found {}", workflow_path.display()))
    } else {
        CheckResult::fail(
            "target-repo",
            format!(
                "missing repository instruction file {}",
                workflow_path.display()
            ),
        )
    }
}

async fn check_workspace_root(workspace_root: &Path) -> CheckResult {
    match fs::create_dir_all(workspace_root).await {
        Ok(()) => {
            if workspace_root.to_string_lossy().contains("/tmp")
                || workspace_root.to_string_lossy().contains("/Shared")
            {
                CheckResult::warn(
                    "workspace-root",
                    format!(
                        "workspace root {} is usable but looks shared",
                        workspace_root.display()
                    ),
                )
            } else {
                CheckResult::pass(
                    "workspace-root",
                    format!("ready at {}", workspace_root.display()),
                )
            }
        }
        Err(error) => CheckResult::fail(
            "workspace-root",
            format!("failed to create {}: {error}", workspace_root.display()),
        ),
    }
}

async fn check_tool_dir(tool_dir: &Path) -> CheckResult {
    let version = tool_dir.join("version.txt");
    let pyproject = tool_dir.join("pyproject.toml");
    let installer = tool_dir.join("install.sh");
    let runner = tool_dir.join("run-local.sh");

    if version.exists() && pyproject.exists() && installer.exists() && runner.exists() {
        CheckResult::pass(
            "openhands-tooling",
            format!(
                "pin files and helper scripts found in {}",
                tool_dir.display()
            ),
        )
    } else {
        CheckResult::fail(
            "openhands-tooling",
            format!(
                "expected {}, {}, {}, and {}",
                version.display(),
                pyproject.display(),
                installer.display(),
                runner.display()
            ),
        )
    }
}

fn managed_local_openhands_enabled(workflow: &ResolvedWorkflow) -> Result<bool, String> {
    let transport = TransportConfig::from_workflow(workflow, &ProcessEnvironment)
        .map_err(|error| error.to_string())?;
    transport
        .managed_local_server_base_url()
        .map(|candidate| candidate.is_some() && workflow.extensions.openhands.local_server.enabled)
        .map_err(|error| error.to_string())
}

fn check_required_commands(require_uv: bool) -> Vec<CheckResult> {
    let mut checks = vec![
        check_required_command(
            "cargo",
            "Rust workspace builds, tests, and CLI smoke checks",
        ),
        check_required_command("curl", "local control-plane and agent-server smoke probes"),
        check_required_command("git", "workspace hooks and local repository operations"),
    ];

    if require_uv {
        checks.push(check_required_command(
            "uv",
            "the pinned OpenHands environment used for managed local mode",
        ));
    } else {
        checks.push(CheckResult::skip(
            "prereq-uv",
            "uv is only required for managed local OpenHands tooling",
        ));
    }

    checks
}

fn check_required_command(name: &'static str, purpose: &'static str) -> CheckResult {
    match find_executable(name) {
        Some(path) => CheckResult::pass(
            command_check_name(name),
            format!("found {} at {} ({purpose})", name, path.display()),
        ),
        None => CheckResult::fail(
            command_check_name(name),
            format!("{} is not on PATH ({purpose})", name),
        ),
    }
}

fn command_check_name(name: &'static str) -> &'static str {
    match name {
        "cargo" => "prereq-cargo",
        "curl" => "prereq-curl",
        "git" => "prereq-git",
        "uv" => "prereq-uv",
        _ => "prereq",
    }
}

fn find_executable(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    let suffixes = executable_suffixes();

    for directory in env::split_paths(&path) {
        for suffix in &suffixes {
            let candidate = directory.join(format!("{name}{suffix}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

fn executable_suffixes() -> Vec<String> {
    if cfg!(windows) {
        env::var_os("PATHEXT")
            .map(|value| {
                env::split_paths(&value)
                    .map(|entry| entry.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            })
            .filter(|suffixes| !suffixes.is_empty())
            .unwrap_or_else(|| vec![".EXE".to_string(), ".BAT".to_string(), ".CMD".to_string()])
    } else {
        vec![String::new()]
    }
}

fn check_local_safety() -> CheckResult {
    CheckResult::warn(
        "local-safety",
        "trusted-machine mode only; agent runs with host filesystem and host process access, with process-level isolation but no sandbox boundary",
    )
}

fn inspect_local_tooling(tool_dir: &Path) -> ToolingInspection {
    match LocalServerTooling::load(tool_dir) {
        Ok(tooling) => {
            let mut checks = vec![
                CheckResult::pass(
                    "openhands-launcher",
                    format!("{} [{}]", tooling.metadata.launcher, tooling.base_url(None)),
                ),
                CheckResult::pass(
                    "openhands-version",
                    format!("version.txt pins {}", tooling.version),
                ),
            ];

            if tooling.pin_status.is_ready() {
                checks.push(CheckResult::pass(
                    "openhands-pin",
                    format!("{} matches pyproject.toml and uv.lock", tooling.version),
                ));
            } else {
                checks.push(CheckResult::fail(
                    "openhands-pin",
                    tooling.pin_status.blocking_issues().join("; "),
                ));
            }

            ToolingInspection {
                tooling: Some(tooling),
                checks,
            }
        }
        Err(error) => ToolingInspection {
            tooling: None,
            checks: vec![CheckResult::fail(
                "openhands-tooling-load",
                error.to_string(),
            )],
        },
    }
}

fn check_openhands_transport(workflow: &ResolvedWorkflow) -> CheckResult {
    let base_url = &workflow.extensions.openhands.transport.base_url;
    match Url::parse(base_url) {
        Ok(url) => {
            let host = url.host_str().unwrap_or("<missing-host>");
            let path = if url.path().trim_matches('/').is_empty() {
                "root path".to_string()
            } else {
                format!("path prefix {}", url.path())
            };
            let auth_detail = workflow
                .extensions
                .openhands
                .transport
                .session_api_key_env
                .as_deref()
                .map(|env_name| format!("auth env {env_name}"))
                .unwrap_or_else(|| "no session API key env".to_string());
            let remote_target = !matches!(host, "127.0.0.1" | "localhost");
            if remote_target {
                CheckResult::warn(
                    "bind-scope",
                    format!(
                        "OpenHands target {base_url} is not loopback; local trusted-machine mode treats it as an external trusted server ({path}, websocket auth {}, {auth_detail})",
                        workflow.extensions.openhands.websocket.auth_mode
                    ),
                )
            } else {
                CheckResult::pass(
                    "bind-scope",
                    format!("OpenHands loopback target {base_url} ({path}, {auth_detail})"),
                )
            }
        }
        Err(error) => CheckResult::fail(
            "bind-scope",
            format!("invalid base URL `{base_url}`: {error}"),
        ),
    }
}

fn check_linear(linear: &LinearDoctorConfig, workflow: &ResolvedWorkflow) -> CheckResult {
    if !linear.enabled {
        return CheckResult::skip(
            "linear",
            format!(
                "Linear checks skipped because `linear.enabled` is false; workflow tracker project {} still resolved",
                workflow.config.tracker.project_slug
            ),
        );
    }

    CheckResult::pass(
        "linear",
        format!(
            "workflow tracker ready for project {} with {} active and {} terminal states",
            workflow.config.tracker.project_slug,
            workflow.config.tracker.active_states.len(),
            workflow.config.tracker.terminal_states.len(),
        ),
    )
}

/// Result of live OpenHands checks, including optional supervisor for cleanup
struct LiveOpenHandsChecks {
    checks: Vec<CheckResult>,
    supervisor: Option<LocalServerSupervisor>,
}

async fn run_live_openhands_checks(
    runtime: &DoctorRuntimeConfig,
    rendered_probe_prompt: &str,
    tooling: Option<&LocalServerTooling>,
) -> LiveOpenHandsChecks {
    let mut checks = Vec::new();
    let api_key = runtime
        .probe_api_key_env
        .as_ref()
        .and_then(|env_name| env::var(env_name).ok());
    let llm_base_url = runtime
        .probe_llm_base_url_env
        .as_ref()
        .and_then(|env_name| env::var(env_name).ok());

    if let Some(env_name) = &runtime.probe_api_key_env {
        if api_key.is_none() {
            checks.push(CheckResult::warn(
                "openhands-secret",
                format!(
                    "{} is not set; live probe will rely on server-side defaults",
                    env_name
                ),
            ));
        } else {
            checks.push(CheckResult::pass(
                "openhands-secret",
                format!("found {}", env_name),
            ));
        }
    }

    if let Some(env_name) = &runtime.probe_llm_base_url_env {
        if llm_base_url.is_none() {
            checks.push(CheckResult::warn(
                "openhands-llm-base-url",
                format!(
                    "{} is not set; live probe will rely on provider default endpoint",
                    env_name
                ),
            ));
        } else {
            checks.push(CheckResult::pass(
                "openhands-llm-base-url",
                format!("found {}", env_name),
            ));
        }
    }

    let base_url = &runtime.workflow.extensions.openhands.transport.base_url;
    let mut managed_supervisor = None;
    let mut probe_base_url = base_url.clone();
    let mut http_detail = format!("{probe_base_url} responded to /openapi.json");
    let mut transport = match build_doctor_transport(runtime, None) {
        Ok(transport) => transport,
        Err(error) => {
            checks.push(CheckResult::fail("openhands-auth", error));
            return LiveOpenHandsChecks {
                checks,
                supervisor: None,
            };
        }
    };
    let client = OpenHandsClient::new(transport.clone());
    if let Err(error) = client.openapi_probe().await {
        match maybe_start_local_supervisor(runtime, tooling, &transport) {
            Ok(Some(mut supervisor)) => {
                let started = match supervisor.status() {
                    Ok(status) => status,
                    Err(status_error) => {
                        checks.push(CheckResult::fail(
                            "openhands-supervisor-status",
                            status_error.to_string(),
                        ));
                        return LiveOpenHandsChecks {
                            checks: stop_managed_supervisor(checks, Some(supervisor)),
                            supervisor: None,
                        };
                    }
                };
                checks.push(CheckResult::pass(
                    "openhands-supervisor-start",
                    format!(
                        "started pid {} for {}",
                        started.pid.unwrap_or_default(),
                        started.base_url
                    ),
                ));
                probe_base_url =
                    effective_openhands_probe_base_url(base_url, Some(&started.base_url));
                managed_supervisor = Some(supervisor);
                transport = match build_doctor_transport(runtime, Some(probe_base_url.clone())) {
                    Ok(transport) => transport,
                    Err(error) => {
                        checks.push(CheckResult::fail("openhands-auth", error));
                        return LiveOpenHandsChecks {
                            checks: stop_managed_supervisor(checks, managed_supervisor),
                            supervisor: None,
                        };
                    }
                };
                http_detail = format!(
                    "started local supervisor and {probe_base_url} responded to /openapi.json"
                );
            }
            Ok(None) => {
                checks.push(CheckResult::fail("openhands-http", error.to_string()));
                return LiveOpenHandsChecks {
                    checks,
                    supervisor: None,
                };
            }
            Err(start_error) => {
                checks.push(CheckResult::fail("openhands-supervisor-start", start_error));
                return LiveOpenHandsChecks {
                    checks,
                    supervisor: None,
                };
            }
        }
    }

    let client = OpenHandsClient::new(transport);
    match client.openapi_probe().await {
        Ok(()) => checks.push(CheckResult::pass("openhands-http", http_detail)),
        Err(error) => {
            checks.push(CheckResult::fail("openhands-http", error.to_string()));
            return LiveOpenHandsChecks {
                checks: stop_managed_supervisor(checks, managed_supervisor),
                supervisor: None,
            };
        }
    }

    let temp_dir = match TempDir::new_in(&runtime.workflow.config.workspace.root) {
        Ok(temp_dir) => temp_dir,
        Err(error) => {
            checks.push(CheckResult::fail(
                "openhands-probe-dir",
                format!("failed to create probe dir: {error}"),
            ));
            return LiveOpenHandsChecks {
                checks: stop_managed_supervisor(checks, managed_supervisor),
                supervisor: None,
            };
        }
    };

    let probe_workspace = temp_dir.path().join("probe-workspace");
    let persistence_dir = probe_workspace.join(
        &runtime
            .workflow
            .extensions
            .openhands
            .conversation
            .persistence_dir_relative,
    );

    if let Err(error) = fs::create_dir_all(&persistence_dir).await {
        checks.push(CheckResult::fail(
            "openhands-probe-dir",
            format!("failed to build probe workspace: {error}"),
        ));
        return LiveOpenHandsChecks {
            checks: stop_managed_supervisor(checks, managed_supervisor),
            supervisor: None,
        };
    }

    let request = match build_doctor_probe_request(
        runtime,
        &probe_workspace,
        &persistence_dir,
        api_key,
        llm_base_url,
    ) {
        Ok(request) => request,
        Err(error) => {
            checks.push(CheckResult::fail("openhands-probe", error));
            return LiveOpenHandsChecks {
                checks: stop_managed_supervisor(checks, managed_supervisor),
                supervisor: None,
            };
        }
    };

    let probe_message = format!(
        "This is an OpenSymphony doctor health check. Do not inspect the repository, do not modify files, and do not call external tools. Confirm that the rendered workflow prompt below arrived successfully, then reply with the exact text `OpenSymphony doctor probe OK` and finish.\n\n--- BEGIN RENDERED WORKFLOW PROMPT ---\n{rendered_probe_prompt}\n--- END RENDERED WORKFLOW PROMPT ---"
    );

    match client
        .run_probe_with_message(&request, &probe_message, Duration::from_secs(5))
        .await
    {
        Ok(result) => {
            checks.push(CheckResult::pass(
                "openhands-conversation",
                format!("created {}", result.conversation.conversation_id),
            ));
            checks.push(CheckResult::pass(
                "openhands-websocket",
                format!("readiness event {}", result.ready_event.id),
            ));
            checks.push(CheckResult::pass(
                "openhands-reconcile",
                format!("reconciled {} event(s)", result.event_cache.items().len()),
            ));
        }
        Err(error) => {
            checks.push(CheckResult::fail("openhands-probe", error.to_string()));
            return LiveOpenHandsChecks {
                checks: stop_managed_supervisor(checks, managed_supervisor),
                supervisor: None,
            };
        }
    }

    // Return checks and supervisor (if any) for potential reuse during rehydration
    LiveOpenHandsChecks {
        checks,
        supervisor: managed_supervisor,
    }
}

fn build_doctor_probe_request(
    runtime: &DoctorRuntimeConfig,
    probe_workspace: &Path,
    persistence_dir: &Path,
    api_key: Option<String>,
    llm_base_url: Option<String>,
) -> Result<ConversationCreateRequest, String> {
    let conversation = &runtime.workflow.extensions.openhands.conversation;
    let model = runtime.probe_model.clone().or_else(|| {
        conversation
            .agent
            .llm
            .as_ref()
            .and_then(|llm| llm.model.clone())
    });
    let max_iterations = u32::try_from(conversation.max_iterations).map_err(|_| {
        format!(
            "workflow max_iterations {} exceeds u32::MAX ({}), which is the maximum the doctor probe can handle",
            conversation.max_iterations,
            u32::MAX
        )
    })?;
    Ok(ConversationCreateRequest::doctor_probe_with_config(
        probe_workspace.display().to_string(),
        persistence_dir.display().to_string(),
        crate::opensymphony_openhands::DoctorProbeConfig {
            max_iterations,
            stuck_detection: conversation.stuck_detection,
            confirmation_policy_kind: conversation.confirmation_policy.kind.clone(),
            agent_kind: conversation.agent.kind.clone(),
            model,
            api_key,
            base_url: llm_base_url,
        },
    ))
}

fn stop_managed_supervisor(
    mut checks: Vec<CheckResult>,
    managed_supervisor: Option<LocalServerSupervisor>,
) -> Vec<CheckResult> {
    if let Some(mut supervisor) = managed_supervisor {
        match supervisor.stop() {
            Ok(status) => checks.push(CheckResult::pass(
                "openhands-supervisor-stop",
                format!("stopped {}", status.base_url),
            )),
            Err(error) => checks.push(CheckResult::fail(
                "openhands-supervisor-stop",
                error.to_string(),
            )),
        }
    }

    checks
}

fn maybe_start_local_supervisor(
    runtime: &DoctorRuntimeConfig,
    tooling: Option<&LocalServerTooling>,
    transport: &TransportConfig,
) -> Result<Option<LocalServerSupervisor>, String> {
    if !runtime.workflow.extensions.openhands.local_server.enabled {
        return Ok(None);
    }

    let Some(tooling) = tooling else {
        return Ok(None);
    };

    if !tooling.pin_status.is_ready() {
        return Err(format!(
            "local tooling is not launchable: {}",
            tooling.pin_status.blocking_issues().join("; ")
        ));
    }

    let Some(supervisor_base_url) = transport
        .managed_local_server_base_url()
        .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    let url = Url::parse(&supervisor_base_url)
        .map_err(|error| format!("invalid OpenHands base URL `{supervisor_base_url}`: {error}"))?;

    let mut supervisor_config = SupervisedServerConfig::new(tooling.clone());
    supervisor_config.extra_env = runtime
        .workflow
        .extensions
        .openhands
        .local_server
        .env
        .clone();
    supervisor_config.env_remove = runtime.checkout_credential_envs.clone();
    supervisor_config.startup_timeout = Duration::from_millis(
        runtime
            .workflow
            .extensions
            .openhands
            .local_server
            .startup_timeout_ms,
    );
    supervisor_config.probe.path = runtime
        .workflow
        .extensions
        .openhands
        .local_server
        .readiness_probe_path
        .clone();
    supervisor_config.port_override = Some(url.port_or_known_default().ok_or_else(|| {
        format!("OpenHands base URL `{supervisor_base_url}` does not include a port")
    })?);

    let mut supervisor =
        LocalServerSupervisor::new(SupervisorConfig::Supervised(Box::new(supervisor_config)));
    supervisor
        .start()
        .map_err(|error| format!("failed to start local OpenHands supervisor: {error}"))?;
    Ok(Some(supervisor))
}

fn spawn_demo_updates(store: SnapshotStore, interval: Duration) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.tick().await;
        let mut step = 1_u64;
        loop {
            ticker.tick().await;
            let snapshot = sample_snapshot(step);
            store.publish(snapshot).await;
            step += 1;
        }
    });
}

fn sample_snapshot(step: u64) -> DaemonSnapshot {
    let now = Utc::now();
    let runtime = match step % 4 {
        0 => IssueRuntimeState::Running,
        1 => IssueRuntimeState::Running,
        2 => IssueRuntimeState::RetryQueued,
        _ => IssueRuntimeState::Completed,
    };
    let outcome = match step % 4 {
        0 | 1 => WorkerOutcome::Running,
        2 => WorkerOutcome::Continued,
        _ => WorkerOutcome::Completed,
    };
    let daemon_state = if step == 0 {
        DaemonState::Starting
    } else {
        DaemonState::Ready
    };
    let issues = vec![
        IssueSnapshot {
            operator_interactions: Vec::new(),
            harness_capability: None,
            execution_profile: None,
            wait: None,
            issue_usage: None,
            identifier: "COE-255".to_owned(),
            title: "Observability and FrankenTUI".to_owned(),
            tracker_state: "In Progress".to_owned(),
            runtime_state: runtime,
            last_outcome: outcome,
            last_event_at: now,
            conversation_id_suffix: "255-live".to_owned(),
            codex_thread_id: None,
            workspace_path_suffix: "COE-255".to_owned(),
            branch_name: None,
            pr_url: None,
            project_id: None,
            project_slug: None,
            project_name: None,
            workspace_label: Some("COE-255".to_owned()),
            retry_count: if matches!(runtime, IssueRuntimeState::RetryQueued) {
                1
            } else {
                0
            },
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
            server_base_url: Some("http://127.0.0.1:3000".to_owned()),
            transport_target: Some("loopback".to_owned()),
            http_auth_mode: Some("none".to_owned()),
            websocket_auth_mode: Some("none".to_owned()),
            websocket_query_param_name: None,
            recent_events: Vec::new(),
            modified_files: Vec::new(),
            input_tokens: 1024,
            output_tokens: 512,
            cache_read_tokens: 0,
            total_tokens: 1536,
            detached: false,
            cancel_requested: false,
            cancel_acknowledged: false,
            cancel_failed: false,
            cancel_timed_out: false,
            cancel_reason: None,
            operator: None,
        },
        IssueSnapshot {
            operator_interactions: Vec::new(),
            harness_capability: None,
            execution_profile: None,
            wait: None,
            issue_usage: None,
            identifier: "OSYM-401".to_owned(),
            title: "Control-plane API and snapshot store".to_owned(),
            tracker_state: "Done".to_owned(),
            runtime_state: IssueRuntimeState::Completed,
            last_outcome: WorkerOutcome::Completed,
            last_event_at: now - ChronoDuration::seconds(45),
            conversation_id_suffix: "401-done".to_owned(),
            codex_thread_id: None,
            workspace_path_suffix: "OSYM-401".to_owned(),
            branch_name: None,
            pr_url: None,
            project_id: None,
            project_slug: None,
            project_name: None,
            workspace_label: Some("OSYM-401".to_owned()),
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
            server_base_url: Some("https://agent.example.com/runtime".to_owned()),
            transport_target: Some("remote".to_owned()),
            http_auth_mode: Some("header".to_owned()),
            websocket_auth_mode: Some("query_param".to_owned()),
            websocket_query_param_name: Some("session_api_key".to_owned()),
            recent_events: Vec::new(),
            modified_files: Vec::new(),
            input_tokens: 2048,
            output_tokens: 1024,
            cache_read_tokens: 512,
            total_tokens: 3072,
            detached: false,
            cancel_requested: false,
            cancel_acknowledged: false,
            cancel_failed: false,
            cancel_timed_out: false,
            cancel_reason: None,
            operator: None,
        },
        IssueSnapshot {
            operator_interactions: Vec::new(),
            harness_capability: None,
            execution_profile: None,
            wait: None,
            issue_usage: None,
            identifier: "OSYM-402".to_owned(),
            title: "FrankenTUI operator client".to_owned(),
            tracker_state: "In Progress".to_owned(),
            runtime_state: if step.is_multiple_of(2) {
                IssueRuntimeState::Running
            } else {
                IssueRuntimeState::Idle
            },
            last_outcome: if step.is_multiple_of(2) {
                WorkerOutcome::Running
            } else {
                WorkerOutcome::Unknown
            },
            last_event_at: now - ChronoDuration::seconds(10),
            conversation_id_suffix: "402-ui".to_owned(),
            codex_thread_id: None,
            workspace_path_suffix: "OSYM-402".to_owned(),
            branch_name: None,
            pr_url: None,
            project_id: None,
            project_slug: None,
            project_name: None,
            workspace_label: Some("OSYM-402".to_owned()),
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
            server_base_url: Some("https://agent.example.com/runtime".to_owned()),
            transport_target: Some("remote".to_owned()),
            http_auth_mode: Some("header".to_owned()),
            websocket_auth_mode: Some("header".to_owned()),
            websocket_query_param_name: None,
            recent_events: Vec::new(),
            modified_files: Vec::new(),
            input_tokens: 512,
            output_tokens: 256,
            cache_read_tokens: 0,
            total_tokens: 768,
            detached: false,
            cancel_requested: false,
            cancel_acknowledged: false,
            cancel_failed: false,
            cancel_timed_out: false,
            cancel_reason: None,
            operator: None,
        },
    ];
    let running_issues = issues
        .iter()
        .filter(|issue| matches!(issue.runtime_state, IssueRuntimeState::Running))
        .count() as u32;
    let retry_queue_depth = issues
        .iter()
        .filter(|issue| matches!(issue.runtime_state, IssueRuntimeState::RetryQueued))
        .count() as u32;

    DaemonSnapshot {
        generated_at: now,
        daemon: DaemonStatus {
            provider_observations: Vec::new(),
            state: daemon_state,
            last_poll_at: now,
            workspace_root: "/tmp/opensymphony/workspaces".to_owned(),
            status_line: "scheduler heartbeat healthy".to_owned(),
        },
        agent_server: AgentServerStatus {
            reachable: true,
            base_url: "http://127.0.0.1:3002".to_owned(),
            conversation_count: 3,
            status_line: "local agent-server healthy".to_owned(),
        },
        memory_server: Default::default(),
        metrics: MetricsSnapshot {
            running_issues,
            retry_queue_depth,
            input_tokens: 2_048 + (step * 60),
            output_tokens: 4_096 + (step * 100),
            cache_read_tokens: 512,
            total_tokens: 8_000 + (step * 240),
            total_cost_micros: 340_000 + (step * 9_500),
        },
        issues,
        recent_events: vec![
            RecentEvent {
                happened_at: now,
                issue_identifier: Some("COE-255".to_owned()),
                kind: RecentEventKind::SnapshotPublished,
                summary: format!("snapshot sequence advanced to step {step}"),
            },
            RecentEvent {
                happened_at: now - ChronoDuration::seconds(5),
                issue_identifier: Some("COE-255".to_owned()),
                kind: RecentEventKind::ClientAttached,
                summary: "FrankenTUI watcher connected to the control plane".to_owned(),
            },
            RecentEvent {
                happened_at: now - ChronoDuration::seconds(12),
                issue_identifier: Some("OSYM-402".to_owned()),
                kind: RecentEventKind::WorkerStarted,
                summary: "operator client reducer refreshed after live update".to_owned(),
            },
        ],
    }
}

fn print_checks(checks: &[CheckResult]) {
    for check in checks {
        let status = match check.status {
            CheckStatus::Pass => "PASS",
            CheckStatus::Warn => "WARN",
            CheckStatus::Fail => "FAIL",
            CheckStatus::Skip => "SKIP",
        };

        println!("[{status}] {}: {}", check.name, check.detail);
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("opensymphony=info,opensymphony_control=info"));
    let _ = fmt().with_env_filter(filter).with_target(false).try_init();
}

#[derive(Debug, Error)]
enum CommandError {
    #[error("failed to bind control-plane listener: {0}")]
    Io(#[from] std::io::Error),
    #[error("daemon task failed: {0}")]
    Join(#[from] tokio::task::JoinError),
    #[error("FrankenTUI failed: {0}")]
    Tui(#[from] crate::opensymphony_tui::TuiError),
}

use crate::opensymphony_workspace::WorkspaceManagerConfig;

async fn run_rehydrate_command(args: RehydrateArgs) -> Result<(), String> {
    use crate::opensymphony_openhands::{
        IssueSessionRunner, IssueSessionRunnerConfig, RehydrationOptions,
    };
    use crate::opensymphony_workspace::{RunManifest, WorkspaceManager};

    println!("Rehydrating conversation for issue: {}", args.issue);
    println!("Reason: {}", args.reason);
    println!(
        "Summary events: {} (summarize: {})",
        args.max_summary_events, !args.no_summary
    );

    let current_dir =
        env::current_dir().map_err(|e| format!("failed to get current directory: {}", e))?;
    let runtime = resolve_rehydrate_runtime(&current_dir, args.config.as_deref()).await?;
    let configured_strict = strict_recovery_configured(
        runtime.repository_routing.as_ref(),
        runtime.repository_checkouts.as_ref(),
    );
    let workflow = runtime.workflow;

    // Setup workspace manager
    let workspace_config = build_rehydrate_workspace_config(&workflow);
    let legacy_repository = runtime.repository_routing.as_ref().and_then(|routing| {
        routing
            .legacy_repository
            .as_ref()
            .and_then(|alias| routing.inventory.get(alias))
            .map(|entry| entry.identity.id.clone())
    });
    let workspace_manager = WorkspaceManager::new(workspace_config)
        .map_err(|e| format!("failed to create workspace manager: {}", e))?
        .with_legacy_repository(legacy_repository)
        .with_legacy_single_routing(
            runtime
                .repository_routing
                .as_ref()
                .is_some_and(|routing| matches!(routing.mode, RepositoryRoutingMode::LegacySingle)),
        )
        .with_repository_checkouts(runtime.repository_checkouts.clone().unwrap_or_default());

    // Find workspace by issue reference
    let (workspace, strict_recovery) = if configured_strict {
        (
            workspace_manager
                .find_verified_workspace_by_issue_reference(&args.issue)
                .await
                .map_err(|e| format!("failed to find verified workspace: {}", e))?
                .ok_or_else(|| format!("No verified workspace found for issue {}", args.issue))?,
            true,
        )
    } else {
        match workspace_manager
            .find_verified_workspace_by_issue_reference(&args.issue)
            .await
            .map_err(|e| format!("failed to find verified workspace: {}", e))?
        {
            Some(workspace) => (workspace, true),
            None => (
                workspace_manager
                    .find_workspace_by_issue_reference(&args.issue)
                    .await
                    .map_err(|e| format!("failed to find workspace: {}", e))?
                    .ok_or_else(|| format!("No workspace found for issue {}", args.issue))?,
                false,
            ),
        }
    };

    // Load existing conversation manifest
    let manifest_path = workspace.conversation_manifest_path();
    let manifest_content = workspace_manager
        .read_text_artifact(&workspace, &manifest_path)
        .await
        .map_err(|e| format!("failed to read manifest: {}", e))?
        .ok_or_else(|| {
            format!(
                "No conversation manifest found at {}",
                manifest_path.display()
            )
        })?;

    let old_manifest: crate::opensymphony_openhands::IssueConversationManifest =
        serde_json::from_str(&manifest_content)
            .map_err(|e| format!("failed to parse conversation manifest: {}", e))?;

    if old_manifest.transport_target.as_deref() == Some(CODEX_APP_SERVER_KIND)
        || old_manifest
            .runtime_envelope
            .as_ref()
            .is_some_and(|envelope| envelope.harness == CODEX_APP_SERVER_KIND)
    {
        return Err(format!(
            "Codex conversation {} cannot be rehydrated by the OpenHands rehydrate command; use the Codex adapter recovery path",
            old_manifest.conversation_id
        ));
    }

    let persisted_run_manifest = workspace_manager
        .load_run_manifest(&workspace)
        .await
        .map_err(|e| format!("failed to read persisted run manifest: {e}"))?;
    let persisted_runtime_envelope = if strict_recovery {
        let persisted_run = persisted_run_manifest.as_ref().ok_or_else(|| {
            format!(
                "strict workspace {} has no persisted run manifest",
                workspace.identifier()
            )
        })?;
        let run_envelope = persisted_run.runtime_envelope.clone().ok_or_else(|| {
            format!(
                "strict workspace {} has no persisted run runtime envelope",
                workspace.identifier()
            )
        })?;
        let envelope = old_manifest.runtime_envelope.as_ref().ok_or_else(|| {
            format!(
                "strict workspace {} has no persisted runtime envelope",
                workspace.identifier()
            )
        })?;
        if envelope.conversation_binding.as_deref() != Some(old_manifest.conversation_id.as_str()) {
            return Err(format!(
                "strict conversation {} has a runtime envelope bound to a different conversation",
                old_manifest.conversation_id
            ));
        }
        if envelope != &run_envelope {
            return Err(format!(
                "strict conversation {} runtime envelope does not match its run manifest",
                old_manifest.conversation_id
            ));
        }
        workspace_manager
            .verify_runtime_envelope_for_retry(&workspace, envelope)
            .await
            .map_err(|error| format!("strict recovery verification failed: {error}"))?;
        Some(run_envelope)
    } else {
        old_manifest.runtime_envelope.clone()
    };
    let rehydration_runtime_envelope = persisted_runtime_envelope
        .as_ref()
        .map(|envelope| {
            refresh_rehydration_runtime_envelope(
                envelope,
                &workflow,
                runtime.repository_routing.as_ref(),
            )
        })
        .transpose()?;
    if strict_recovery
        && persisted_runtime_envelope.as_ref() != rehydration_runtime_envelope.as_ref()
    {
        return Err(format!(
            "strict conversation {} runtime envelope does not match the current repository, harness, or model configuration; refusing to replace it",
            old_manifest.conversation_id
        ));
    }

    println!(
        "Found existing conversation: {}",
        old_manifest.conversation_id
    );
    println!("Created at: {:?}", old_manifest.created_at);
    println!("Last attached: {:?}", old_manifest.last_attached_at);

    let checkout_credential_envs = runtime
        .repository_checkouts
        .as_ref()
        .map(crate::opensymphony_workspace::checkout_credential_environment_variables)
        .unwrap_or_default();
    let environment = BlockedEnvironment {
        base: ProcessEnvironment,
        blocked: checkout_credential_envs.clone(),
    };

    // Create OpenHands client with optional local server startup
    let transport = TransportConfig::from_workflow(&workflow, &environment)
        .map_err(|e| format!("failed to create transport config: {}", e))?;

    let (client, _supervisor, server_message) = build_rehydrate_client(
        &workflow,
        &transport,
        runtime.tool_dir.as_deref(),
        &checkout_credential_envs,
    )?;
    println!("{}", server_message);

    // Create session runner
    let runner_config = IssueSessionRunnerConfig::default();
    let runner = IssueSessionRunner::with_environment(client, runner_config, environment);

    // Create a minimal run descriptor for the rehydration
    use crate::opensymphony_workspace::RunDescriptor;
    let run_descriptor = RunDescriptor::new("rehydrate", 1);
    let mut run_manifest = persisted_run_manifest.unwrap_or_else(|| {
        let mut manifest = RunManifest::new(&workspace, &run_descriptor);
        manifest.runtime_envelope = rehydration_runtime_envelope.clone();
        manifest
    });
    if rehydration_runtime_envelope.is_some() {
        run_manifest.runtime_envelope = rehydration_runtime_envelope;
    }

    // Create a minimal RunAttempt for the rehydration
    use crate::opensymphony_domain::{IssueId, IssueIdentifier, RunAttempt, TimestampMs, WorkerId};
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("valid system time")
        .as_millis() as u64;
    let run_attempt = RunAttempt::new(
        WorkerId::new("rehydrate-worker").expect("valid worker id"),
        IssueId::new(workspace.issue_id()).expect("valid issue id"),
        IssueIdentifier::new(workspace.identifier()).expect("valid identifier"),
        workspace.workspace_path().to_path_buf(),
        TimestampMs::new(now),
        None,
        8, // max_turns
    );

    // Perform rehydration
    let options = RehydrationOptions {
        reason: args.reason,
        summarize: !args.no_summary,
        max_summary_events: args.max_summary_events,
    };

    println!("\nStarting rehydration...");

    // Create a minimal NormalizedIssue for the rehydration
    use crate::opensymphony_domain::{IssueState, IssueStateCategory};
    let dummy_issue = crate::opensymphony_domain::NormalizedIssue {
        id: IssueId::new(workspace.issue_id()).expect("valid issue id"),
        identifier: IssueIdentifier::new(workspace.identifier()).expect("valid identifier"),
        title: "Rehydration".to_string(),
        description: None,
        priority: None,
        state: IssueState {
            id: None,
            name: "In Progress".to_string(),
            category: IssueStateCategory::Active,
        },
        branch_name: None,
        pr_url: None,
        pr_urls: Vec::new(),
        url: None,
        labels: vec![],
        project_id: None,
        project_slug: None,
        project_name: None,
        parent_id: None,
        repository_binding: None,
        blocked_by: vec![],
        sub_issues: vec![],
        created_at: None,
        updated_at: None,
    };

    let result = runner
        .rehydrate_conversation(
            &workspace_manager,
            &workspace,
            &mut run_manifest,
            &run_attempt,
            &dummy_issue,
            &workflow,
            &old_manifest,
            options,
        )
        .await
        .map_err(|e| format!("rehydration failed: {}", e))?;

    println!("\n✓ Rehydration complete!");
    println!("  Old conversation: {}", result.old_conversation_id);
    println!("  Result: {:?}", result);

    if let Some(context) = &result.context {
        println!("\n  Context preserved ({} chars)", context.len());
        if context.len() < 500 {
            println!("  Preview: {}", context.lines().next().unwrap_or("..."));
        }
    } else {
        println!("\n  No context preserved (summarization skipped or failed)");
    }

    println!("\nThe conversation has been smartly rehydrated.");
    println!("The new conversation will be used on the next orchestrator run.");

    Ok(())
}

fn refresh_rehydration_runtime_envelope(
    persisted: &TerminalRuntimeEnvelope,
    workflow: &ResolvedWorkflow,
    routing: Option<&RepositoryRouting>,
) -> Result<TerminalRuntimeEnvelope, String> {
    let mut refreshed = persisted.clone();
    if let Some(routing) = routing {
        let entry = match routing.inventory.get(&persisted.repository_binding.alias) {
            Some(entry) if entry.identity.id == persisted.repository_binding.repository.id => entry,
            Some(_) => {
                return Err(format!(
                    "persisted repository alias {} resolves to a different current repository",
                    persisted.repository_binding.alias
                ));
            }
            None => {
                return Err(format!(
                    "persisted repository alias {} is absent from the current repository inventory",
                    persisted.repository_binding.alias
                ));
            }
        };
        refreshed.repository_binding.alias = entry.alias.clone();
        refreshed.repository_binding.repository = entry.identity.clone();
        refreshed.repository_binding.config_generation = routing.config_generation.clone();
        refreshed.repository_binding.inventory_generation = routing.inventory_generation.clone();
        refreshed.config_generation = routing.config_generation.clone();
        refreshed.inventory_generation = routing.inventory_generation.clone();
    }
    refreshed.harness = workflow.config.routing.harness.clone();
    refreshed.model_profile = workflow
        .config
        .routing
        .model_profile
        .clone()
        .unwrap_or_else(|| "default".to_string());
    refreshed.model = workflow.config.routing.model.clone().or_else(|| {
        workflow
            .extensions
            .openhands
            .conversation
            .agent
            .llm
            .as_ref()
            .and_then(|llm| llm.model.clone())
    });
    Ok(refreshed)
}

async fn resolve_rehydrate_runtime(
    current_dir: &Path,
    explicit_config_path: Option<&Path>,
) -> Result<RehydrateRuntimeConfig, String> {
    resolve_rehydrate_runtime_with_environment(
        current_dir,
        explicit_config_path,
        &ProcessEnvironment,
    )
    .await
}

async fn resolve_rehydrate_runtime_with_environment<E: Environment + Clone>(
    current_dir: &Path,
    explicit_config_path: Option<&Path>,
    environment: &E,
) -> Result<RehydrateRuntimeConfig, String> {
    let config_path =
        orchestrator_run::config::select_config_path(current_dir, explicit_config_path)
            .unwrap_or_else(|| current_dir.join(DEFAULT_DOCTOR_CONFIG_FILE));
    let mut central_instruction_path = None;
    let (target_repo, tool_dir, central_front_matter, repository_routing, repository_checkouts) =
        if config_path.is_file() {
            let raw = fs::read_to_string(&config_path)
                .await
                .map_err(|e| format!("failed to read {}: {}", config_path.display(), e))?;
            if orchestrator_run::config::looks_like_central_config(&raw) {
                let central = orchestrator_run::config::load_central_config(&config_path)
                    .await
                    .map_err(|error| error.to_string())?;
                central_instruction_path = central.repository_instruction_path.clone();
                (
                    central.target_repo().unwrap_or_else(|| {
                        config_path.parent().unwrap_or(current_dir).to_path_buf()
                    }),
                    central.tool_dir(),
                    Some(central.workflow_front_matter.clone()),
                    Some(central.repository_routing),
                    Some(central.repository_checkouts),
                )
            } else {
                let mut config: RehydrateConfigFile = serde_yaml::from_str(&raw)
                    .map_err(|e| format!("failed to parse {}: {}", config_path.display(), e))?;
                config.target_repo = config
                    .target_repo
                    .take()
                    .map(|value| resolve_rehydrate_value(&config_path, value))
                    .transpose()?;
                config.openhands.tool_dir = config
                    .openhands
                    .tool_dir
                    .take()
                    .map(|value| resolve_rehydrate_value(&config_path, value))
                    .transpose()?;

                let config_root = config_path.parent().unwrap_or(current_dir);
                let target_repo = config
                    .target_repo
                    .as_deref()
                    .map(|value| resolve_path(config_root, value))
                    .unwrap_or_else(|| current_dir.to_path_buf());
                let tool_dir = config
                    .openhands
                    .tool_dir
                    .as_deref()
                    .map(|value| resolve_path(config_root, value));
                (target_repo, tool_dir, None, None, None)
            }
        } else {
            (current_dir.to_path_buf(), None, None, None, None)
        };

    let central_instruction_configured = central_instruction_path.is_some();
    let checkout_credential_envs = repository_checkouts
        .as_ref()
        .map(crate::opensymphony_workspace::checkout_credential_environment_variables)
        .unwrap_or_default();
    let workflow_path = central_instruction_path.unwrap_or_else(|| target_repo.join("WORKFLOW.md"));
    if central_front_matter.is_none() && !workflow_path.exists() {
        return Err(format!(
            "repository instruction file not found at {}",
            workflow_path.display()
        ));
    }

    let workflow_def = if central_front_matter.is_some() && !central_instruction_configured {
        WorkflowDefinition::parse("").expect("empty central project-set workflow should parse")
    } else {
        let workflow_content = fs::read_to_string(&workflow_path)
            .await
            .map_err(|e| format!("failed to read repository instruction file: {}", e))?;
        WorkflowDefinition::parse(&workflow_content)
            .map_err(|e| format!("failed to parse WORKFLOW.md: {}", e))?
    };
    let workflow_def = central_front_matter
        .map(|front_matter| WorkflowDefinition {
            front_matter,
            prompt_template: workflow_def.prompt_template.clone(),
        })
        .unwrap_or(workflow_def);
    let workflow = if workflow_def.front_matter.tracker.api_key.is_some() {
        workflow_def.resolve(
            &target_repo,
            &BlockedEnvironment {
                base: environment.clone(),
                blocked: checkout_credential_envs.clone(),
            },
        )
    } else {
        workflow_def.resolve(
            &target_repo,
            &DoctorWorkflowEnvironment {
                fallback_linear_api_key: true,
                blocked: checkout_credential_envs,
            },
        )
    }
    .map_err(|e| format!("failed to resolve workflow: {}", e))?;

    Ok(RehydrateRuntimeConfig {
        workflow,
        tool_dir,
        repository_routing,
        repository_checkouts,
    })
}

#[derive(Clone, Debug)]
pub(crate) struct BlockedEnvironment<E> {
    base: E,
    blocked: BTreeSet<String>,
}

impl<E: Environment> Environment for BlockedEnvironment<E> {
    fn get(&self, name: &str) -> Option<String> {
        if self
            .blocked
            .iter()
            .any(|blocked| environment_variable_names_equal(blocked, name))
        {
            None
        } else {
            self.base.get(name)
        }
    }
}

impl<E> BlockedEnvironment<E> {
    pub(crate) fn new(base: E, blocked: BTreeSet<String>) -> Self {
        Self { base, blocked }
    }
}

fn resolve_rehydrate_value(path: &Path, value: String) -> Result<String, String> {
    expand_env_tokens(&value).map_err(|error| {
        format!(
            "failed to resolve config value in {}: {}",
            path.display(),
            error
        )
    })
}

fn build_rehydrate_workspace_config(workflow: &ResolvedWorkflow) -> WorkspaceManagerConfig {
    use crate::opensymphony_workspace::{CleanupConfig, HookConfig, HookDefinition};
    let hooks = &workflow.config.hooks;
    WorkspaceManagerConfig {
        root: workflow.config.workspace.root.clone(),
        hooks: HookConfig {
            after_create: hooks.after_create.clone().map(HookDefinition::shell),
            before_run: hooks.before_run.clone().map(HookDefinition::shell),
            after_run: hooks.after_run.clone().map(HookDefinition::shell),
            before_remove: hooks.before_remove.clone().map(HookDefinition::shell),
            timeout: Duration::from_millis(hooks.timeout_ms),
        },
        cleanup: CleanupConfig {
            remove_terminal_workspaces: false,
        },
    }
}

fn build_rehydrate_client(
    workflow: &ResolvedWorkflow,
    transport: &TransportConfig,
    configured_tool_dir: Option<&Path>,
    checkout_credential_envs: &BTreeSet<String>,
) -> Result<(OpenHandsClient, Option<LocalServerSupervisor>, String), String> {
    let supervisor_base_url = transport
        .managed_local_server_base_url()
        .map_err(|e| format!("failed to resolve local server base URL: {}", e))?;

    let Some(supervisor_base_url) = supervisor_base_url else {
        let message = format!(
            "Using configured OpenHands server at {}.",
            transport.base_url()
        );
        return Ok((OpenHandsClient::new(transport.clone()), None, message));
    };

    let tool_dir = configured_tool_dir.map(Path::to_path_buf).ok_or_else(|| {
        format!(
            "managed local-server rehydration requires `openhands.tool_dir` in config.yaml (recommended: {})",
            recommended_openhands_tool_dir()
        )
    })?;
    let tooling = LocalServerTooling::load(tool_dir.clone()).map_err(|error| {
        format!(
            "managed local OpenHands tooling at {} is missing or invalid: {}. Run `opensymphony install openhands` or `opensymphony doctor --config <path>`.",
            tool_dir.display(),
            error
        )
    })?;
    let url =
        Url::parse(&supervisor_base_url).expect("validated managed supervisor URL should parse");
    let mut config = SupervisedServerConfig::new(tooling);
    config.extra_env = workflow.extensions.openhands.local_server.env.clone();
    config.env_remove = checkout_credential_envs.clone();
    config.startup_timeout = Duration::from_millis(
        workflow
            .extensions
            .openhands
            .local_server
            .startup_timeout_ms,
    );
    config.probe.path = workflow
        .extensions
        .openhands
        .local_server
        .readiness_probe_path
        .clone();
    config.port_override = url.port_or_known_default();

    let mut supervisor = LocalServerSupervisor::new(SupervisorConfig::Supervised(Box::new(config)));
    match supervisor.start() {
        Ok(status) => {
            let base_url = status.base_url.clone();
            let transport = TransportConfig::new(&base_url).with_auth(transport.auth().clone());
            Ok((
                OpenHandsClient::new(transport),
                Some(supervisor),
                format!("Started local OpenHands server at {base_url} for rehydration."),
            ))
        }
        Err(crate::opensymphony_openhands::SupervisorError::ExistingReadyServer {
            base_url,
            ..
        }) => {
            let transport = TransportConfig::new(&base_url).with_auth(transport.auth().clone());
            Ok((
                OpenHandsClient::new(transport),
                None,
                format!("Using existing OpenHands server at {base_url}."),
            ))
        }
        Err(error) => Err(format!("failed to start local server: {}", error)),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet},
        fs,
        path::PathBuf,
        time::Duration,
    };

    use crate::opensymphony_domain::{
        ControlPlaneDaemonState as DaemonState, ControlPlaneIssueRuntimeState as IssueRuntimeState,
        RepositoryRouting, RepositoryRoutingMode,
    };
    use crate::opensymphony_workflow::WorkflowDefinition;
    use crate::opensymphony_workspace::{CheckoutRepository, TerminalRuntimeEnvelope};
    use clap::{Parser, error::ErrorKind};
    use tempfile::TempDir;

    use super::{
        CheckStatus, Cli, Command, DoctorRuntimeConfig, SnapshotStore, build_doctor_probe_request,
        central_doctor_probe_settings, check_target_repo, command_check_name,
        effective_openhands_probe_base_url, executable_suffixes, find_cargo_workspace_root,
        resolve_doctor_runtime, resolve_doctor_workflow, resolve_rehydrate_runtime,
        resolve_rehydrate_runtime_with_environment, sample_snapshot, spawn_demo_updates,
    };

    #[test]
    fn strict_recovery_requires_project_set_routing() {
        let mut routing = RepositoryRouting {
            mode: RepositoryRoutingMode::LegacySingle,
            inventory: BTreeMap::new(),
            project_repositories: BTreeMap::new(),
            active_projects: BTreeSet::new(),
            legacy_repository: Some("repo".to_owned()),
            config_generation: "config".to_owned(),
            inventory_generation: "inventory".to_owned(),
        };

        assert!(!super::strict_recovery_enabled(Some(&routing)));
        routing.mode = RepositoryRoutingMode::ProjectSet;
        assert!(super::strict_recovery_enabled(Some(&routing)));
        assert!(!super::strict_recovery_enabled(None));
    }

    #[test]
    fn strict_recovery_ignores_checkout_policies_for_legacy_single() {
        let routing = RepositoryRouting {
            mode: RepositoryRoutingMode::LegacySingle,
            inventory: BTreeMap::new(),
            project_repositories: BTreeMap::new(),
            active_projects: BTreeSet::new(),
            legacy_repository: Some("repo".to_owned()),
            config_generation: "config".to_owned(),
            inventory_generation: "inventory".to_owned(),
        };
        let checkouts = BTreeMap::from([(
            "repo".to_owned(),
            CheckoutRepository {
                provider: "git".to_owned(),
                provider_id: None,
                remote_locator: "owner/repo".to_owned(),
                remote: "git@github.com:owner/repo.git".to_owned(),
                target_branch: "develop".to_owned(),
                credential_kind: "ssh-agent".to_owned(),
                credential_reference: None,
                credential_env: None,
                review_credential_env: None,
                instructions_path: PathBuf::from("AGENTS.md"),
                policy_generation: "scheduler-policy".to_owned(),
                review_profile: "default".to_owned(),
                review_provider: "git".to_owned(),
                review_policy_generation: "review-policy".to_owned(),
                required_checks: false,
                required_review: false,
                merge_method: None,
            },
        )]);

        assert!(!super::strict_recovery_configured(
            Some(&routing),
            Some(&checkouts)
        ));
        assert!(!super::live_openhands_checks_blocked(
            Some(&routing),
            Some(&checkouts)
        ));
    }

    #[test]
    fn rehydrate_envelope_refresh_uses_current_repository_routing() {
        let runtime = sample_doctor_runtime();
        let persisted: TerminalRuntimeEnvelope = serde_json::from_value(serde_json::json!({
            "repository_binding": {
                "alias": "repo-z",
                "repository": {
                    "id": "git:repository:repo",
                    "safe_remote_fingerprint": "sha256:old"
                },
                "config_generation": "old-config",
                "inventory_generation": "old-inventory"
            },
            "config_generation": "old-config",
            "inventory_generation": "old-inventory",
            "policy_generation": "old-config",
            "checkout_generation": "generation-1",
            "checkout_path": "/workspace/COE-549--generation-1",
            "target_branch": "develop",
            "target_commit": "commit-1",
            "instruction": {
                "path": "AGENTS.md",
                "content_hash": "sha256:instructions",
                "source_commit": "commit-1",
                "source": "configured",
                "native_discovery_paths": [],
                "native_discovery_hashes": {}
            },
            "harness": "openhands_agent_server",
            "model_profile": "old-profile",
            "model": "old-model",
            "requested_execution_scope": "single_checkout",
            "effective_containment": "trusted_host_process_cwd",
            "conversation_binding": "conversation-1",
            "cleanup_intent": "workspace_manager_owned"
        }))
        .expect("runtime envelope fixture should decode");
        let mut routing: RepositoryRouting = serde_json::from_value(serde_json::json!({
            "mode": "project_set",
            "inventory": {
                "repo-a": {
                    "alias": "repo-a",
                    "identity": {
                        "id": "git:repository:repo",
                        "safe_remote_fingerprint": "sha256:new"
                    }
                },
                "repo-z": {
                    "alias": "repo-z",
                    "identity": {
                        "id": "git:repository:repo",
                        "safe_remote_fingerprint": "sha256:new"
                    }
                }
            },
            "project_repositories": {},
            "active_projects": [],
            "legacy_repository": null,
            "config_generation": "new-config",
            "inventory_generation": "new-inventory"
        }))
        .expect("routing fixture should decode");

        let refreshed = super::refresh_rehydration_runtime_envelope(
            &persisted,
            &runtime.workflow,
            Some(&routing),
        )
        .expect("current routing should refresh the desired envelope");

        assert_eq!(
            refreshed
                .repository_binding
                .repository
                .safe_remote_fingerprint
                .as_str(),
            "sha256:new"
        );
        assert_eq!(refreshed.repository_binding.alias, "repo-z");
        assert_eq!(refreshed.config_generation, "new-config");
        assert_eq!(refreshed.inventory_generation, "new-inventory");
        assert_eq!(refreshed.policy_generation, "old-config");
        assert_ne!(refreshed, persisted);

        routing.inventory.remove("repo-z");
        let error = super::refresh_rehydration_runtime_envelope(
            &persisted,
            &runtime.workflow,
            Some(&routing),
        )
        .expect_err("rehydration must not silently replace a missing persisted alias");
        assert!(error.contains("persisted repository alias repo-z is absent"));
    }

    #[test]
    fn daemon_rejects_zero_sample_interval() {
        let error = Cli::try_parse_from(["opensymphony", "daemon", "--sample-interval-ms", "0"])
            .expect_err("zero sample interval should be rejected");

        assert_eq!(error.kind(), ErrorKind::ValueValidation);
    }

    #[test]
    fn daemon_accepts_positive_sample_interval() {
        let cli = Cli::try_parse_from(["opensymphony", "daemon", "--sample-interval-ms", "250"])
            .expect("CLI fixture should parse");

        match cli.command {
            Command::Init(_) => panic!("expected daemon command"),
            Command::Daemon(args) => assert_eq!(args.sample_interval_ms.get(), 250),
            Command::App(_) => panic!("expected daemon command"),
            Command::Run(_)
            | Command::Debug(_)
            | Command::Tui(_)
            | Command::Doctor(_)
            | Command::Install(_)
            | Command::Memory(_)
            | Command::Migrate(_)
            | Command::Linear(_)
            | Command::Update(_)
            | Command::Rehydrate(_) => {
                panic!("expected daemon command")
            }
        }
    }

    #[test]
    fn sample_snapshot_metrics_match_rendered_issue_states() {
        for step in 0..8 {
            let snapshot = sample_snapshot(step);
            let running_issues = snapshot
                .issues
                .iter()
                .filter(|issue| matches!(issue.runtime_state, IssueRuntimeState::Running))
                .count() as u32;
            let retry_queue_depth = snapshot
                .issues
                .iter()
                .filter(|issue| matches!(issue.runtime_state, IssueRuntimeState::RetryQueued))
                .count() as u32;

            assert_eq!(snapshot.metrics.running_issues, running_issues);
            assert_eq!(snapshot.metrics.retry_queue_depth, retry_queue_depth);
        }
    }

    async fn wait_for_sequence(store: &SnapshotStore, target_sequence: u64) {
        loop {
            if store.current().await.sequence >= target_sequence {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn demo_updates_wait_for_the_first_interval_before_publishing() {
        let store = SnapshotStore::new(sample_snapshot(0));
        spawn_demo_updates(store.clone(), Duration::from_millis(120));

        tokio::time::sleep(Duration::from_millis(40)).await;
        let initial = store.current().await;
        assert_eq!(initial.sequence, 1);
        assert!(matches!(
            initial.snapshot.daemon.state,
            DaemonState::Starting
        ));

        tokio::time::timeout(Duration::from_millis(300), wait_for_sequence(&store, 2))
            .await
            .expect("first demo publish should occur after the configured interval");

        let updated = store.current().await;
        assert_eq!(updated.sequence, 2);
        assert!(matches!(updated.snapshot.daemon.state, DaemonState::Ready));
    }

    #[test]
    fn build_doctor_probe_request_reports_u32_limit_for_oversized_iterations() {
        let mut runtime = sample_doctor_runtime();
        runtime
            .workflow
            .extensions
            .openhands
            .conversation
            .max_iterations = u64::from(u32::MAX) + 1;

        let probe_workspace = PathBuf::from("/tmp/doctor-probe-workspace");
        let persistence_dir = probe_workspace.join("sessions");
        let error =
            build_doctor_probe_request(&runtime, &probe_workspace, &persistence_dir, None, None)
                .expect_err("oversized doctor probe max_iterations should fail");

        assert_eq!(
            error,
            format!(
                "workflow max_iterations {} exceeds u32::MAX ({}), which is the maximum the doctor probe can handle",
                u64::from(u32::MAX) + 1,
                u32::MAX
            )
        );
    }

    #[test]
    fn central_doctor_probe_settings_preserve_llm_environment_selectors() {
        let workflow = WorkflowDefinition::parse(
            "---\nopenhands:\n  conversation:\n    agent:\n      llm:\n        model: custom/model\n        api_key_env: CUSTOM_OPENAI_KEY\n        base_url_env: CUSTOM_OPENAI_BASE_URL\n---\nprobe\n",
        )
        .expect("central OpenHands front matter should parse");

        assert_eq!(
            central_doctor_probe_settings(&workflow.front_matter),
            (
                Some("custom/model".to_owned()),
                Some("CUSTOM_OPENAI_KEY".to_owned()),
                Some("CUSTOM_OPENAI_BASE_URL".to_owned()),
            )
        );
    }

    #[test]
    fn doctor_runtime_uses_the_central_repository_instruction_path() {
        let temp_dir = TempDir::new().expect("temp dir");
        let target_repo = temp_dir.path().join("checkout");
        let instruction_path = target_repo.join("AGENTS.md");
        fs::create_dir_all(&target_repo).expect("target repo should exist");
        fs::write(
            &instruction_path,
            "---\ntracker:\n  kind: linear\n  project_slug: legacy\n  active_states: [Todo]\n  terminal_states: [Done]\nworkspace:\n  root: ./workspaces\nopenhands:\n  transport:\n    base_url: http://127.0.0.1:8000\n---\n\n# Implementation guidance\n",
        )
        .expect("central instruction file should exist");
        let front_matter = WorkflowDefinition::parse(
            "---\ntracker:\n  kind: linear\n  project_slug: central\n  active_states: [Todo]\n  terminal_states: [Done]\nworkspace:\n  root: ./central-workspaces\nopenhands:\n  transport:\n    base_url: http://127.0.0.1:8000\n---\n\n# Central prompt\n",
        )
        .expect("central front matter should parse")
        .front_matter;
        let config = super::DoctorConfig {
            target_repo: None,
            openhands: super::OpenHandsDoctorConfig {
                tool_dir: None,
                probe_model: None,
                probe_api_key_env: None,
                probe_llm_base_url_env: None,
            },
            linear: super::LinearDoctorConfig { enabled: false },
        };

        let runtime = resolve_doctor_runtime(
            &config,
            temp_dir.path(),
            &target_repo,
            Some(&instruction_path),
            Some(&front_matter),
            BTreeSet::new(),
        )
        .expect("doctor runtime should use the configured instruction path");

        assert_eq!(runtime.workflow_path, instruction_path);
        assert_eq!(runtime.workflow.config.tracker.project_slug, "central");
    }

    #[tokio::test]
    async fn doctor_runtime_accepts_instructionless_central_workflow() {
        let temp_dir = TempDir::new().expect("temp dir");
        let target_repo = temp_dir.path().join("checkout");
        fs::create_dir_all(&target_repo).expect("target repo should exist");
        let front_matter = WorkflowDefinition::parse(
            "---\ntracker:\n  kind: linear\n  project_slug: central\n  active_states: [Todo]\n  terminal_states: [Done]\nworkspace:\n  root: ./central-workspaces\nopenhands:\n  transport:\n    base_url: http://127.0.0.1:8000\n---\n",
        )
        .expect("central front matter should parse")
        .front_matter;
        let config = super::DoctorConfig {
            target_repo: None,
            openhands: super::OpenHandsDoctorConfig {
                tool_dir: None,
                probe_model: None,
                probe_api_key_env: None,
                probe_llm_base_url_env: None,
            },
            linear: super::LinearDoctorConfig { enabled: false },
        };

        let runtime = resolve_doctor_runtime(
            &config,
            temp_dir.path(),
            &target_repo,
            None,
            Some(&front_matter),
            BTreeSet::new(),
        )
        .expect("instructionless central workflow should resolve");

        assert!(!runtime.instruction_path_required);
        assert!(matches!(
            check_target_repo(&runtime.target_repo, &runtime.workflow_path, false)
                .await
                .status,
            CheckStatus::Pass
        ));
    }

    #[test]
    fn find_cargo_workspace_root_walks_up_from_nested_paths() {
        let temp_dir = TempDir::new().expect("temp dir");
        let repo_root = temp_dir.path().join("repo");
        let config_root = repo_root.join("examples/configs");
        let tool_dir = repo_root.join("tools/openhands-server");
        fs::create_dir_all(&config_root).expect("config root should exist");
        fs::create_dir_all(&tool_dir).expect("tool dir should exist");
        fs::write(repo_root.join("Cargo.toml"), "[workspace]\nmembers = []\n")
            .expect("Cargo.toml should exist");

        let config_path = config_root.join("local-dev.yaml");
        let canonical_repo_root =
            fs::canonicalize(&repo_root).expect("repo root should canonicalize");

        assert_eq!(
            find_cargo_workspace_root(&config_path),
            Some(canonical_repo_root.clone())
        );
        assert_eq!(
            find_cargo_workspace_root(&tool_dir),
            Some(canonical_repo_root)
        );
    }

    #[tokio::test]
    async fn resolve_rehydrate_runtime_honors_root_config_tool_dir() {
        let temp_dir = TempDir::new().expect("temp dir");
        let target_repo = temp_dir.path().join("target");
        let tool_dir = temp_dir.path().join("shared/openhands-server");
        fs::create_dir_all(&target_repo).expect("target repo should exist");
        fs::create_dir_all(&tool_dir).expect("tool dir should exist");
        fs::write(
            target_repo.join("WORKFLOW.md"),
            r#"---
tracker:
  kind: linear
  project_slug: sample-project
  active_states:
    - Todo
    - In Progress
  terminal_states:
    - Done
workspace:
  root: ./var/workspaces
openhands:
  transport:
    base_url: http://127.0.0.1:8000
---
"#,
        )
        .expect("workflow should exist");
        fs::write(
            target_repo.join("config.yaml"),
            format!(
                "control_plane:\n  bind: 127.0.0.1:2468\n\nopenhands:\n  tool_dir: {}\n",
                tool_dir.display()
            ),
        )
        .expect("config should exist");

        let runtime = resolve_rehydrate_runtime(&target_repo, None)
            .await
            .expect("rehydrate runtime should resolve");

        assert_eq!(runtime.tool_dir, Some(tool_dir));
    }

    #[tokio::test]
    async fn resolve_rehydrate_runtime_honors_explicit_config_selection() {
        let temp_dir = TempDir::new().expect("temp dir");
        let current_dir = temp_dir.path().join("current");
        let selected_repo = temp_dir.path().join("selected");
        let selected_config = temp_dir.path().join("configs/selected.yaml");
        fs::create_dir_all(&current_dir).expect("current directory should exist");
        fs::create_dir_all(&selected_repo).expect("selected repo should exist");
        fs::create_dir_all(
            selected_config
                .parent()
                .expect("selected config should have a parent"),
        )
        .expect("config directory should exist");
        fs::write(
            selected_repo.join("WORKFLOW.md"),
            "---\ntracker:\n  kind: linear\n  project_slug: selected-project\n  active_states: [Todo]\n  terminal_states: [Done]\nworkspace:\n  root: ./workspaces\nopenhands:\n  transport:\n    base_url: http://127.0.0.1:8000\n---\n",
        )
        .expect("selected workflow should exist");
        fs::write(
            &selected_config,
            format!(
                "target_repo: {}\nopenhands:\n  tool_dir: ./tools\n",
                selected_repo.display()
            ),
        )
        .expect("selected config should exist");

        let runtime = resolve_rehydrate_runtime(&current_dir, Some(&selected_config))
            .await
            .expect("explicit rehydrate config should resolve");
        assert_eq!(
            runtime.workflow.config.tracker.project_slug,
            "selected-project"
        );
    }

    #[tokio::test]
    async fn resolve_rehydrate_runtime_uses_central_repository_instruction_path() {
        let temp_dir = TempDir::new().expect("temp dir");
        let checkout = temp_dir.path().join("checkout");
        let central = temp_dir.path().join("central.yaml");
        fs::create_dir_all(&checkout).expect("checkout should exist");
        fs::write(
            checkout.join("AGENTS.md"),
            "---\ntracker:\n  kind: linear\n  project_slug: legacy\n  active_states: [Todo]\n  terminal_states: [Done]\nworkspace:\n  root: ./workspaces\nopenhands:\n  transport:\n    base_url: http://127.0.0.1:8000\n---\n\n# Repository guidance\n",
        )
        .expect("repository instruction file should exist");
        fs::write(
            &central,
            format!(
                "schema_version: 1\ninstance:\n  id: central\n  state_root: {0}/state\nrouting:\n  mode: legacy_single\n  repository: repo\ntracker_profiles:\n  linear:\n    provider: linear\n    credential: linear-key\n    active_states: [Todo]\n    terminal_states: [Done]\nlinear_projects:\n  project:\n    provider_project_id: project\n    repositories: [repo]\nrepositories:\n  repo:\n    aliases: [repo]\n    remote:\n      provider: git\n      locator: example/repo\n      clone: git@github.com:example/repo.git\n    target_branch: develop\n    credential: git-key\n    review_profile: review\n    instructions:\n      path: AGENTS.md\n    checkout_path: {0}/checkout\ncredentials:\n  linear-key:\n    kind: environment\n    variable: LINEAR_API_KEY\n  git-key:\n    kind: ssh-agent\nreview_profiles:\n  review:\n    provider: git\n    credential: git-key\nworkspace:\n  root: {0}/workspace\nmemory:\n  catalog_root: {0}/state/memory\n",
                temp_dir.path().display()
            ),
        )
        .expect("central config should exist");

        let environment = BTreeMap::from([("LINEAR_API_KEY".to_owned(), "test-key".to_owned())]);
        let runtime = resolve_rehydrate_runtime_with_environment(
            temp_dir.path(),
            Some(&central),
            &environment,
        )
        .await
        .expect("rehydrate runtime should resolve the central instruction path");

        assert_eq!(runtime.workflow.config.tracker.project_slug, "project");
    }

    #[test]
    fn build_rehydrate_client_requires_tool_dir_for_managed_local_transport() {
        let runtime = sample_doctor_runtime();
        let transport = crate::opensymphony_openhands::TransportConfig::from_workflow(
            &runtime.workflow,
            &crate::opensymphony_workflow::ProcessEnvironment,
        )
        .expect("transport should resolve");

        let error = match super::build_rehydrate_client(
            &runtime.workflow,
            &transport,
            None,
            &BTreeSet::new(),
        ) {
            Err(error) => error,
            Ok(_) => panic!("managed-local rehydration should require tool_dir"),
        };

        assert!(
            error.contains(
                "managed local-server rehydration requires `openhands.tool_dir` in config.yaml"
            ),
            "rehydrate guidance should mention the missing managed-local tool_dir: {error}",
        );
    }

    #[test]
    fn build_rehydrate_client_reports_install_guidance_for_invalid_tooling() {
        let runtime = sample_doctor_runtime();
        let transport = crate::opensymphony_openhands::TransportConfig::from_workflow(
            &runtime.workflow,
            &crate::opensymphony_workflow::ProcessEnvironment,
        )
        .expect("transport should resolve");
        let temp_dir = TempDir::new().expect("temp dir");
        let tool_dir = temp_dir.path().join("missing/openhands-server");

        let error = match super::build_rehydrate_client(
            &runtime.workflow,
            &transport,
            Some(&tool_dir),
            &BTreeSet::new(),
        ) {
            Err(error) => error,
            Ok(_) => panic!("invalid managed-local tooling should be reported"),
        };

        assert!(
            error.contains("opensymphony install openhands")
                && error.contains("opensymphony doctor --config <path>"),
            "rehydrate guidance should explain how to provision tooling: {error}",
        );
        assert!(
            error.contains(&tool_dir.display().to_string()),
            "rehydrate guidance should mention the configured tool dir: {error}",
        );
    }

    #[test]
    fn effective_openhands_probe_base_url_prefers_the_started_supervisor() {
        assert_eq!(
            effective_openhands_probe_base_url(
                "http://localhost:8000/opensymphony",
                Some("http://127.0.0.1:8000"),
            ),
            "http://127.0.0.1:8000"
        );
        assert_eq!(
            effective_openhands_probe_base_url("http://localhost:8000/opensymphony", None),
            "http://localhost:8000/opensymphony"
        );
    }

    #[test]
    fn command_check_names_are_stable() {
        assert_eq!(command_check_name("cargo"), "prereq-cargo");
        assert_eq!(command_check_name("curl"), "prereq-curl");
        assert_eq!(command_check_name("git"), "prereq-git");
        assert_eq!(command_check_name("uv"), "prereq-uv");
    }

    #[test]
    fn executable_suffixes_are_non_empty() {
        assert!(
            !executable_suffixes().is_empty(),
            "executable lookup should always have at least one suffix"
        );
    }

    fn sample_doctor_runtime() -> DoctorRuntimeConfig {
        let temp_dir = TempDir::new().expect("temp dir should be created");
        let target_repo = temp_dir.path().join("target-repo");
        fs::create_dir_all(&target_repo).expect("target repo should exist");

        let workflow = WorkflowDefinition::parse(
            r#"---
tracker:
  kind: linear
  project_slug: sample-project
  active_states:
    - Todo
    - In Progress
  terminal_states:
    - Done
workspace:
  root: ./var/workspaces
openhands:
  transport:
    base_url: http://127.0.0.1:8000
---

# Doctor Probe
"#,
        )
        .expect("workflow should parse");
        let workflow = resolve_doctor_workflow(&workflow, &target_repo, false)
            .expect("workflow should resolve with Linear disabled");

        DoctorRuntimeConfig {
            target_repo,
            workflow_path: temp_dir.path().join("target-repo/WORKFLOW.md"),
            instruction_path_required: true,
            workflow,
            tool_dir: Some(temp_dir.path().join("tools/openhands-server")),
            probe_model: None,
            probe_api_key_env: None,
            probe_llm_base_url_env: None,
            checkout_credential_envs: BTreeSet::new(),
        }
    }
}
