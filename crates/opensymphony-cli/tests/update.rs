use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use tempfile::TempDir;
use tokio::{net::TcpListener, process::Command};

#[tokio::test]
async fn update_skips_reinstall_when_current_matches_latest_and_refreshes_skills() {
    let server = UpdateServer::start(env!("CARGO_PKG_VERSION")).await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");

    fs::write(repo.path().join("WORKFLOW.md"), "# workflow\n").expect("workflow should write");
    fs::write(
        repo.path().join("config.yaml"),
        "openhands:\n  tool_dir: ~/.opensymphony\n",
    )
    .expect("config should write");
    fs::create_dir_all(repo.path().join(".agents/skills/linear"))
        .expect("linear skill dir should exist");
    fs::write(
        repo.path().join(".agents/skills/linear/SKILL.md"),
        "# stale linear\n",
    )
    .expect("stale linear skill should write");
    fs::create_dir_all(repo.path().join(".agents/skills/commit"))
        .expect("commit skill dir should exist");
    fs::write(
        repo.path().join(".agents/skills/commit/SKILL.md"),
        "# commit\n",
    )
    .expect("commit skill should write");
    fs::create_dir_all(repo.path().join(".agents/skills/local-only"))
        .expect("local-only dir should exist");
    fs::write(
        repo.path().join(".agents/skills/local-only/SKILL.md"),
        "# keep me\n",
    )
    .expect("local skill should write");

    let output = run_update(repo.path(), &cargo_log, &server).await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "update should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert_eq!(
        cargo_invocation_count(&cargo_log),
        0,
        "cargo should not run when the installed version is current",
    );
    assert_eq!(
        fs::read_to_string(repo.path().join(".agents/skills/linear/SKILL.md"))
            .expect("linear skill should exist"),
        "# linear\n",
    );
    assert!(
        repo.path().join(".agents/skills/push/SKILL.md").is_file(),
        "new template-managed skills should be created",
    );
    assert!(
        !repo
            .path()
            .join(".agents/skills/opensymphony-memory/SKILL.md")
            .exists(),
        "memory skill should only be refreshed when the template repo provides it",
    );
    assert_eq!(
        fs::read_to_string(repo.path().join(".agents/skills/local-only/SKILL.md"))
            .expect("local-only skill should survive"),
        "# keep me\n",
    );
    let memory_config = fs::read_to_string(repo.path().join(".opensymphony/memory/memory.yaml"))
        .expect("update should initialize memory config in target repos");
    assert!(
        memory_config.contains("memory_root: .opensymphony/memory"),
        "memory config should contain the default memory root: {memory_config}",
    );
    assert_eq!(
        fs::read_to_string(repo.path().join(".gitignore")).expect(".gitignore should exist"),
        memory_gitignore_policy("")
    );
    assert!(
        !repo.path().join("AGENTS.md").exists(),
        "update should not create other bootstrap assets",
    );
    assert!(
        !repo.path().join(".github/CODEOWNERS").exists(),
        "update should not copy .github bootstrap files",
    );
    assert!(
        stdout.contains("skipping `cargo install opensymphony --locked`"),
        "stdout should explain the skipped reinstall: {stdout}",
    );
    assert!(
        stdout.contains("Detected an OpenSymphony target repo"),
        "stdout should explain why skills were refreshed: {stdout}",
    );
    assert!(
        stdout.contains("Updated:") && stdout.contains("- .agents/skills/linear/SKILL.md"),
        "stdout should list updated skill files: {stdout}",
    );
    assert!(
        stdout.contains("Created:")
            && stdout.contains("- .agents/skills/push/SKILL.md")
            && !stdout.contains("- .agents/skills/opensymphony-memory/SKILL.md"),
        "stdout should list created skill files: {stdout}",
    );
    assert!(
        stdout.contains("Memory init summary:")
            && stdout.contains("- .opensymphony/memory/memory.yaml")
            && stdout.contains("- .gitignore"),
        "stdout should list memory initialization files: {stdout}",
    );
}

#[tokio::test]
async fn update_installs_when_latest_is_newer_and_skips_skill_refresh_outside_target_repo() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");

    let output = run_update(repo.path(), &cargo_log, &server).await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "update should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert_eq!(
        cargo_invocation_count(&cargo_log),
        1,
        "cargo install should run when a newer published version exists",
    );
    let cargo_log = fs::read_to_string(&cargo_log).expect("cargo log should exist");
    assert!(
        cargo_log.contains("ARGS=install opensymphony --locked"),
        "cargo install should use the published lockfile: {cargo_log}",
    );
    assert!(
        stdout.contains("Skipped template skill refresh because this directory is missing `WORKFLOW.md` and `config.yaml`."),
        "stdout should explain why the skill refresh was skipped: {stdout}",
    );
}

#[tokio::test]
async fn marker_only_target_branch_update_skips_reinstall_template_fetch_and_memory_bootstrap() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");
    fs::write(
        repo.path().join("WORKFLOW.md"),
        r#"## Branch target

Target branch: `main`

Keep feature branches current with `origin/main`.
- `pull`: keep branch updated with latest origin/main before handoff.
- `pull`: keep branch updated with latest `origin/main` before handoff.
Run the pull skill to sync with latest origin/main before any code edits.
Leave https://github.com/origin/main.git unchanged.
Do not delete `origin/main`.

## Automated AI PR review

Active review provider: `openhands`
"#,
    )
    .expect("workflow should write");
    fs::write(repo.path().join("config.yaml"), "tracker: {}\n").expect("config should write");

    let output = run_update_with_args(
        repo.path(),
        &cargo_log,
        &server,
        &["--target-branch", "develop"],
    )
    .await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "update should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert_eq!(
        cargo_invocation_count(&cargo_log),
        0,
        "marker-only mode should not run cargo install",
    );
    assert!(
        server.requested_paths().is_empty(),
        "marker-only mode should not fetch crate metadata or template assets: {:?}",
        server.requested_paths(),
    );
    assert!(
        !repo
            .path()
            .join(".opensymphony/memory/memory.yaml")
            .exists(),
        "marker-only mode should not initialize memory",
    );
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should read");
    assert!(workflow.contains("Target branch: `develop`"));
    assert!(workflow.contains("Active review provider: `openhands`"));
    assert!(workflow.contains("Keep feature branches current with `origin/develop`."));
    assert!(workflow.contains("latest origin/develop before handoff"));
    assert!(workflow.contains("latest `origin/develop` before handoff"));
    assert!(workflow.contains("sync with latest origin/develop before"));
    assert!(workflow.contains("https://github.com/origin/main.git"));
    assert!(workflow.contains("Do not delete `origin/main`."));
}

#[tokio::test]
async fn marker_only_code_review_update_changes_only_provider_marker() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");
    fs::write(
        repo.path().join("WORKFLOW.md"),
        r#"## Branch target

Target branch: `main`

Keep feature branches current with `origin/main`.

## Automated AI PR review

Active review provider: `openhands`
"#,
    )
    .expect("workflow should write");
    fs::write(repo.path().join("config.yaml"), "tracker: {}\n").expect("config should write");

    let output = run_update_with_args(
        repo.path(),
        &cargo_log,
        &server,
        &["--code-review", "codex"],
    )
    .await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "update should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert_eq!(cargo_invocation_count(&cargo_log), 0);
    assert!(server.requested_paths().is_empty());
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should read");
    assert!(workflow.contains("Target branch: `main`"));
    assert!(workflow.contains("Keep feature branches current with `origin/main`."));
    assert!(workflow.contains("Active review provider: `codex`"));
}

#[tokio::test]
async fn marker_only_combined_update_changes_both_markers() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");
    fs::write(
        repo.path().join("WORKFLOW.md"),
        r#"## Branch target

Target branch: `main`

## Automated AI PR review

Active review provider: `openhands`
"#,
    )
    .expect("workflow should write");
    fs::write(repo.path().join("config.yaml"), "tracker: {}\n").expect("config should write");

    let output = run_update_with_args(
        repo.path(),
        &cargo_log,
        &server,
        &["--target-branch", "develop", "--code-review", "codex"],
    )
    .await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "update should succeed: stdout={stdout}, stderr={stderr}",
    );
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should read");
    assert!(workflow.contains("Target branch: `develop`"));
    assert!(workflow.contains("Active review provider: `codex`"));
    assert_eq!(cargo_invocation_count(&cargo_log), 0);
    assert!(server.requested_paths().is_empty());
}

#[tokio::test]
async fn marker_only_openhands_warns_when_review_workflow_file_is_absent() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");
    fs::write(
        repo.path().join("WORKFLOW.md"),
        "## Automated AI PR review\n\nActive review provider: `none`\n",
    )
    .expect("workflow should write");
    fs::write(repo.path().join("config.yaml"), "tracker: {}\n").expect("config should write");

    let output = run_update_with_args(
        repo.path(),
        &cargo_log,
        &server,
        &["--code-review", "openhands"],
    )
    .await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "update should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        stderr.contains("Warning: `--code-review openhands` updated WORKFLOW.md"),
        "stderr should warn about missing OpenHands workflow: {stderr}",
    );
}

#[tokio::test]
async fn marker_only_openhands_enables_existing_review_workflow() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");
    let gh_log = repo.path().join("gh.log");
    write_fake_gh(repo.path().join(".test-bin/gh"), &gh_log, 0);
    write_target_repo_files(repo.path(), "none");
    write_openhands_review_workflow(repo.path());

    let output = run_update_with_args(
        repo.path(),
        &cargo_log,
        &server,
        &["--code-review", "openhands"],
    )
    .await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "update should succeed: stdout={stdout}, stderr={stderr}",
    );
    let gh_log = fs::read_to_string(gh_log).expect("gh log should exist");
    assert!(
        gh_log.contains("ARGS=workflow enable ai-pr-review.yml"),
        "update should enable the existing OpenHands workflow: {gh_log}",
    );
    assert!(
        stdout.contains("enabled existing OpenHands GitHub Actions review workflow."),
        "stdout should report workflow sync: {stdout}",
    );
}

#[tokio::test]
async fn marker_only_non_openhands_providers_disable_existing_review_workflow() {
    for provider in ["codex", "claude", "none"] {
        let server = UpdateServer::start("9.9.9").await;
        let repo = TempDir::new().expect("temp repo should exist");
        let cargo_log = repo.path().join("cargo.log");
        let gh_log = repo.path().join("gh.log");
        write_fake_gh(repo.path().join(".test-bin/gh"), &gh_log, 0);
        write_target_repo_files(repo.path(), "openhands");
        write_openhands_review_workflow(repo.path());

        let output = run_update_with_args(
            repo.path(),
            &cargo_log,
            &server,
            &["--code-review", provider],
        )
        .await;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        assert!(
            output.status.success(),
            "update should succeed for {provider}: stdout={stdout}, stderr={stderr}",
        );
        let gh_log = fs::read_to_string(gh_log).expect("gh log should exist");
        assert!(
            gh_log.contains("ARGS=workflow disable ai-pr-review.yml"),
            "update should disable the existing OpenHands workflow for {provider}: {gh_log}",
        );
    }
}

#[tokio::test]
async fn claude_code_review_update_installs_then_toggles_its_workflow() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");
    let gh_log = repo.path().join("gh.log");
    let workflow_path = repo.path().join(".github/workflows/claude-code-review.yml");
    write_fake_gh(repo.path().join(".test-bin/gh"), &gh_log, 0);
    write_target_repo_files(repo.path(), "codex");

    let args = ["--code-review", "claude"];
    let output = run_update_with_args(repo.path(), &cargo_log, &server, &args).await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "update failed: {stdout}");
    assert!(stdout.contains("gh secret set CLAUDE_CODE_OAUTH_TOKEN"));
    assert_eq!(
        fs::read_to_string(&workflow_path).expect("claude workflow should be installed"),
        include_str!("../src/claude_code_review.yml"),
    );
    assert!(
        !gh_log.exists(),
        "a new workflow has no GitHub state to toggle"
    );
    let marked = fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should read");
    assert!(marked.contains("Active review provider: `claude`"));
    assert_eq!(marked.matches("### Claude Code review").count(), 1);

    // A second run keeps local workflow edits and enables the existing file.
    fs::write(&workflow_path, "name: customized\n").expect("workflow should write");
    let output = run_update_with_args(repo.path(), &cargo_log, &server, &args).await;
    assert!(output.status.success());
    assert_eq!(
        fs::read_to_string(&workflow_path).expect("workflow should read"),
        "name: customized\n"
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should read"),
        marked
    );

    let output = run_update_with_args(
        repo.path(),
        &cargo_log,
        &server,
        &["--code-review", "codex"],
    )
    .await;
    assert!(output.status.success());
    let gh_log = fs::read_to_string(gh_log).expect("gh log should exist");
    assert!(gh_log.contains("ARGS=workflow enable claude-code-review.yml"));
    assert!(gh_log.contains("ARGS=workflow disable claude-code-review.yml"));
}

#[tokio::test]
async fn marker_only_workflow_toggle_failure_warns_and_keeps_marker_update() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");
    let gh_log = repo.path().join("gh.log");
    write_fake_gh(repo.path().join(".test-bin/gh"), &gh_log, 42);
    write_target_repo_files(repo.path(), "openhands");
    write_openhands_review_workflow(repo.path());

    let output = run_update_with_args(
        repo.path(),
        &cargo_log,
        &server,
        &["--code-review", "codex"],
    )
    .await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "toggle failure should not fail marker update: stdout={stdout}, stderr={stderr}",
    );
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should read");
    assert!(workflow.contains("Active review provider: `codex`"));
    assert!(
        stderr.contains("Warning: `gh workflow disable ai-pr-review.yml` exited with exit code 42")
            && stderr.contains("WORKFLOW.md marker remains updated"),
        "stderr should warn with the failed command: {stderr}",
    );
}

#[tokio::test]
async fn marker_only_update_requires_target_repo_markers_before_side_effects() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let cargo_log = repo.path().join("cargo.log");

    let output = run_update_with_args(
        repo.path(),
        &cargo_log,
        &server,
        &["--code-review", "codex"],
    )
    .await;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "update should fail outside a target repo: stdout={stdout}, stderr={stderr}",
    );
    assert_eq!(
        cargo_invocation_count(&cargo_log),
        0,
        "marker-only mode should not run cargo install before marker validation",
    );
    assert!(
        server.requested_paths().is_empty(),
        "marker-only mode should not fetch before marker validation: {:?}",
        server.requested_paths(),
    );
    assert!(
        stderr.contains("workflow settings mode requires an OpenSymphony target repo"),
        "stderr should explain missing target repo markers: {stderr}",
    );
}

async fn run_update(
    repo_root: &Path,
    cargo_log: &Path,
    server: &UpdateServer,
) -> std::process::Output {
    run_update_with_args(repo_root, cargo_log, server, &[]).await
}

async fn run_update_with_args(
    repo_root: &Path,
    cargo_log: &Path,
    server: &UpdateServer,
    args: &[&str],
) -> std::process::Output {
    let fake_bin_dir = repo_root.join(".test-bin");
    fs::create_dir_all(&fake_bin_dir).expect("fake bin dir should exist");
    write_fake_cargo(fake_bin_dir.join("cargo"), cargo_log);

    Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .arg("update")
        .args(args)
        .current_dir(repo_root)
        .env("PATH", path_only(fake_bin_dir.as_path()))
        .env("OPENSYMPHONY_TEMPLATE_BASE_URL", server.base_url())
        .env(
            "OPENSYMPHONY_UPDATE_CRATE_METADATA_URL",
            server.crate_metadata_url(),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output()
        .await
        .expect("update command should run")
}

struct UpdateServer {
    base_url: String,
    crate_metadata_url: String,
    requests: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl UpdateServer {
    async fn start(latest_version: &str) -> Self {
        let state = Arc::new(ServerState {
            latest_version: latest_version.to_string(),
            assets: template_assets(),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let requests = Arc::clone(&state.requests);
        let app = Router::new()
            .fallback(get(update_handler))
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("update server should bind");
        let address = listener
            .local_addr()
            .expect("update server should have an address");
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("update server should run");
        });

        Self {
            base_url: format!("http://{address}/"),
            crate_metadata_url: format!("http://{address}/__crate.json"),
            requests,
            task,
        }
    }

    fn base_url(&self) -> &str {
        &self.base_url
    }

    fn crate_metadata_url(&self) -> &str {
        &self.crate_metadata_url
    }

    fn requested_paths(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("request log should not be poisoned")
            .clone()
    }
}

impl Drop for UpdateServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct ServerState {
    latest_version: String,
    assets: BTreeMap<String, String>,
    requests: Arc<Mutex<Vec<String>>>,
}

async fn update_handler(
    State(state): State<Arc<ServerState>>,
    uri: Uri,
    _request: Request,
) -> Response {
    let path = uri.path().trim_start_matches('/');
    state
        .requests
        .lock()
        .expect("request log should not be poisoned")
        .push(path.to_string());
    if path == "__crate.json" {
        return (
            StatusCode::OK,
            serde_json::json!({
                "crate": {
                    "max_version": state.latest_version,
                }
            })
            .to_string(),
        )
            .into_response();
    }

    if path == "__tree.json" {
        let tree = state
            .assets
            .keys()
            .map(|path| serde_json::json!({ "path": path, "type": "blob" }))
            .collect::<Vec<_>>();
        return (
            StatusCode::OK,
            serde_json::json!({ "tree": tree }).to_string(),
        )
            .into_response();
    }

    match state.assets.get(path) {
        Some(content) => (StatusCode::OK, content.clone()).into_response(),
        None => (StatusCode::NOT_FOUND, format!("missing asset {path}")).into_response(),
    }
}

fn template_assets() -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            ".agents/skills/commit/SKILL.md".to_string(),
            "# commit\n".to_string(),
        ),
        (
            ".agents/skills/linear/SKILL.md".to_string(),
            "# linear\n".to_string(),
        ),
        (
            ".agents/skills/push/SKILL.md".to_string(),
            "# push\n".to_string(),
        ),
        (
            ".agents/skills/linear/queries/viewer.graphql".to_string(),
            "query Viewer { viewer { id } }\n".to_string(),
        ),
    ])
}

fn cargo_invocation_count(log_path: &Path) -> usize {
    match fs::read_to_string(log_path) {
        Ok(contents) => contents
            .lines()
            .filter(|line| line.starts_with("ARGS="))
            .count(),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => 0,
        Err(source) => panic!("cargo log should be readable: {source}"),
    }
}

fn memory_gitignore_policy(prefix: &str) -> String {
    format!(
        "{prefix}.opensymphony*\n!.opensymphony/\n.opensymphony/*\n!.opensymphony/memory/\n.opensymphony/memory/*\n!.opensymphony/memory/memory.yaml\n"
    )
}

fn path_only(path: &Path) -> OsString {
    let mut paths = vec![path.to_path_buf()];
    if let Some(existing) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&existing));
    }
    std::env::join_paths(paths).expect("path should join")
}

fn write_fake_cargo(path: PathBuf, log_path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("fake bin dir should exist");
    }
    write_executable(
        path,
        &format!(
            "#!/bin/sh\nset -eu\nprintf 'PWD=%s\\n' \"$PWD\" >> \"{}\"\nprintf 'ARGS=%s\\n' \"$*\" >> \"{}\"\n",
            log_path.display(),
            log_path.display(),
        ),
    );
}

fn write_fake_gh(path: PathBuf, log_path: &Path, exit_code: i32) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("fake bin dir should exist");
    }
    write_executable(
        path,
        &format!(
            "#!/bin/sh\nset -eu\nprintf 'PWD=%s\\n' \"$PWD\" >> \"{}\"\nprintf 'ARGS=%s\\n' \"$*\" >> \"{}\"\nexit {exit_code}\n",
            log_path.display(),
            log_path.display(),
        ),
    );
}

fn write_target_repo_files(repo_root: &Path, provider: &str) {
    fs::write(
        repo_root.join("WORKFLOW.md"),
        format!(
            "## Branch target\n\nTarget branch: `main`\n\n## Automated AI PR review\n\nActive review provider: `{provider}`\n"
        ),
    )
    .expect("workflow should write");
    fs::write(repo_root.join("config.yaml"), "tracker: {}\n").expect("config should write");
}

fn write_openhands_review_workflow(repo_root: &Path) {
    let path = repo_root.join(".github/workflows/ai-pr-review.yml");
    fs::create_dir_all(path.parent().expect("workflow should have parent"))
        .expect("workflow dir should exist");
    fs::write(path, "name: ai-pr-review\n").expect("workflow should write");
}

fn write_executable(path: PathBuf, contents: &str) {
    fs::write(&path, contents).expect("executable should be written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mut permissions = fs::metadata(&path)
            .expect("executable metadata should exist")
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).expect("executable should be executable");
    }
}

#[tokio::test]
async fn offline_memory_directives_preserve_custom_workflows_and_refuse_conflicts() {
    let repo = TempDir::new().expect("project");
    let root = repo.path();
    let workflow = root.join("WORKFLOW.md");
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_opensymphony"));
        cmd.arg("update")
            .args(args)
            .current_dir(root)
            .env("PATH", "")
            .env("OPENSYMPHONY_UPDATE_CRATE_METADATA_URL", "invalid")
            .env("OPENSYMPHONY_TEMPLATE_BASE_URL", "invalid");
        async move { cmd.output().await }
    };
    let apply = ["--memory-directives"];
    let original = "---\r\ntracker:\r\n  project_slug: team\r\n---\r\nCustom {{ issue.identifier }}\r\nTarget branch: `release/stable`\r\nActive review provider: `none`\r\n## Agent Harness Workpad\r\n### Custom tests\r\n- retain this check\r\n### Notes\r\nNo trailing newline";
    fs::write(&workflow, original).expect("custom workflow");
    assert!(!run(&apply).await.expect("missing config").status.success());
    fs::write(root.join("config.yaml"), "memory: {}\n").expect("config");
    assert!(
        !run(&["--dry-run"])
            .await
            .expect("without opt-in")
            .status
            .success()
    );
    assert!(
        !run(&["--memory-directives", "--code-review", "none"])
            .await
            .expect("conflict")
            .status
            .success()
    );
    let preview = run(&["--memory-directives", "--dry-run"])
        .await
        .expect("preview");
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let output = String::from_utf8_lossy(&preview.stdout);
    assert!(output.contains("### Engineering handoff") && !output.contains("retain this check"));
    assert_eq!(fs::read_to_string(&workflow).expect("read"), original);
    let result = run(&apply).await.expect("apply");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let updated = fs::read_to_string(&workflow).expect("read");
    assert!(updated.starts_with("---\r\ntracker:\r\n  project_slug: team\r\n---\r\n"));
    assert!(updated.contains(
        &original
            [original.find("Custom").expect("start")..original.find("### Notes").expect("end")]
    ));
    assert!(updated.ends_with("### Notes\r\nNo trailing newline"));
    assert!(!updated.replace("\r\n", "").contains('\n'));
    assert_eq!(updated.matches("opensymphony:memory:v4:start").count(), 1);
    assert_eq!(updated.matches("### Engineering handoff").count(), 2); // inline instructions and template
    assert!(run(&apply).await.expect("repeat").status.success());
    assert_eq!(fs::read_to_string(&workflow).expect("read"), updated);
    assert!(!root.join(".opensymphony").exists() && !root.join(".agents").exists());
    assert_eq!(
        fs::read_to_string(root.join("config.yaml")).expect("config"),
        "memory: {}\n"
    );
    for conflict in [
        updated.replace("direct dependency", "local custom"),
        updated.replace("<!-- opensymphony:memory:v4:end -->", ""),
        format!("{updated}\r\n<!-- opensymphony:memory:v4:start -->"),
        format!("{original}\r\n### Engineering handoff"),
        format!("{original}\r\n### Notes"),
        original.replace("### Notes", "## Other\r\n### Notes"),
        format!("{original}\r\n<<<<<<< HEAD"),
        "---\ntracker: [\n---\nPrompt".into(),
    ] {
        fs::write(&workflow, &conflict).expect("conflict");
        let result = run(&apply).await.expect("conflict");
        assert!(
            !result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert_eq!(fs::read_to_string(&workflow).expect("read"), conflict);
    }
    #[cfg(unix)]
    {
        let outside = TempDir::new().expect("outside");
        let file = outside.path().join("workflow");
        fs::write(&file, original).expect("outside workflow");
        fs::remove_file(&workflow).expect("remove fixture");
        std::os::unix::fs::symlink(&file, &workflow).expect("link");
        assert!(!run(&apply).await.expect("symlink").status.success());
        assert_eq!(fs::read_to_string(file).expect("read"), original);
    }
}

#[test]
fn review_gate_is_offline_opt_in_and_idempotent() {
    let repo = TempDir::new().expect("project");
    let root = repo.path();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_opensymphony"))
            .arg("update")
            .args(args)
            .current_dir(root)
            .env("PATH", "")
            .env("OPENSYMPHONY_UPDATE_CRATE_METADATA_URL", "invalid")
            .output()
            .expect("start update")
    };
    let on = ["--auto-merge", "review-gated"];
    let off = ["--auto-merge", "manual"];
    let apply = [
        "--auto-merge",
        "review-gated",
        "--required-check",
        "rust",
        "--required-check",
        "acp-windows",
        "--required-check",
        "typescript",
    ];
    let workflow = root.join("WORKFLOW.md");
    let policy = root.join(".github/opensymphony-auto-merge.json");
    let script = root.join(".github/scripts/review_gate.py");
    let action = root.join(".github/workflows/review-gated-auto-merge.yml");
    let text = "Custom prompt\r\nTarget branch: `develop`\r\nActive review provider: `codex`\r\n";
    fs::write(&workflow, text).expect("workflow");
    assert!(!run(&apply).status.success());
    fs::write(root.join("config.yaml"), "memory: {}\n").expect("config");
    assert!(run(&off).status.success());
    assert!(!run(&on).status.success());
    for extra in [
        ["--required-check", "rust"],
        ["--required-check", "code-review-clean"],
        ["--target-branch", "develop"],
        ["--code-review", "codex"],
    ] {
        assert!(!run(&[&apply[..], &extra].concat()).status.success());
    }
    for invalid in [
        text.replace("develop", "main"),
        text.replace("codex", "none"),
        format!("{text}{text}"),
    ] {
        fs::write(&workflow, &invalid).expect("invalid workflow");
        assert!(!run(&apply).status.success());
    }
    fs::write(&workflow, text).expect("workflow");
    let preview = run(&[&apply[..], &["--dry-run"]].concat());
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert!(
        String::from_utf8_lossy(&preview.stdout)
            .contains("Would update .github/opensymphony-auto-merge.json")
    );
    assert!(!root.join(".github").exists());
    assert_eq!(fs::read_to_string(&workflow).expect("read"), text);

    #[cfg(unix)]
    {
        let outside = TempDir::new().expect("outside");
        std::os::unix::fs::symlink(outside.path(), root.join(".github")).expect("link");
        assert!(!run(&apply).status.success());
        assert!(fs::read_dir(outside.path()).expect("read").next().is_none());
        fs::remove_file(root.join(".github")).expect("remove fixture");
    }
    fs::create_dir_all(script.parent().expect("parent")).expect("fixture");
    fs::write(&script, "local changes").expect("conflict");
    assert!(!run(&apply).status.success());
    assert!(!action.exists() && !policy.exists());
    assert_eq!(fs::read_to_string(&workflow).expect("read"), text);
    fs::remove_file(&script).expect("resolve");

    let result = run(&apply);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let updated = fs::read_to_string(&workflow).expect("updated");
    assert!(updated.starts_with(text) && updated.contains("symphony-ready"));
    assert!(!updated.replace("\r\n", "").contains('\n'));
    assert_eq!(
        fs::read_to_string(&script).expect("script"),
        include_str!("../../../.github/scripts/review_gate.py")
    );
    assert_eq!(
        fs::read_to_string(&action).expect("workflow"),
        include_str!("../../../.github/workflows/review-gated-auto-merge.yml")
    );
    let json = fs::read_to_string(&policy).expect("policy");
    assert!(json.contains("review-gated") && json.contains("acp-windows"));
    for args in [&on[..], &apply] {
        let repeat = run(args);
        assert!(
            repeat.status.success()
                && String::from_utf8_lossy(&repeat.stdout).contains("unchanged.")
        );
        assert_eq!(fs::read_to_string(&workflow).expect("read"), updated);
        assert_eq!(fs::read_to_string(&policy).expect("read"), json);
    }
    assert!(run(&off).status.success());
    assert_eq!(
        fs::read_to_string(&policy).expect("manual"),
        json.replace("review-gated", "manual")
    );
    assert!(run(&off).status.success());
    assert!(!root.join(".opensymphony").exists());
}

/// The gate files as OpenSymphony 4.2.3 bundled them.
fn earlier_gate_workflow() -> String {
    include_str!("../../../.github/workflows/review-gated-auto-merge.yml")
        .replace("[ci, claude-code-review]", "[ci]")
        .replace("      actions: read\n", "")
}

#[tokio::test]
async fn switching_provider_updates_an_installed_review_gate() {
    let server = UpdateServer::start("9.9.9").await;
    let repo = TempDir::new().expect("temp repo should exist");
    let root = repo.path();
    let cargo_log = root.join("cargo.log");
    write_fake_gh(root.join(".test-bin/gh"), &root.join("gh.log"), 0);
    write_target_repo_files(root, "codex");
    let workflow = root.join("WORKFLOW.md");
    let text = format!(
        "# Custom\n\nTarget branch: `develop`\n\n## Automated AI PR review\n\nActive review provider: `codex`\n\n{}",
        include_str!("../src/auto_merge.md")
            .replace("a review from the active provider", "Codex review")
    );
    fs::write(&workflow, &text).expect("workflow should write");
    let gate = root.join(".github/workflows/review-gated-auto-merge.yml");
    let script = root.join(".github/scripts/review_gate.py");
    let policy = root.join(".github/opensymphony-auto-merge.json");
    let claude = root.join(".github/workflows/claude-code-review.yml");
    fs::create_dir_all(gate.parent().expect("parent")).expect("workflow dir");
    fs::create_dir_all(script.parent().expect("parent")).expect("script dir");
    let policy_text = r#"{"mode":"review-gated","required_checks":["workspace"]}"#;
    fs::write(&policy, policy_text).expect("policy should write");
    fs::write(&gate, earlier_gate_workflow()).expect("gate should write");
    fs::write(&script, "customized\n").expect("script should write");
    let switch = async |provider: &str| {
        run_update_with_args(root, &cargo_log, &server, &["--code-review", provider]).await
    };

    // A customized gate stops the switch before anything changes.
    assert!(!switch("claude").await.status.success());
    assert_eq!(fs::read_to_string(&workflow).expect("read"), text);
    assert_eq!(
        fs::read_to_string(&gate).expect("read"),
        earlier_gate_workflow()
    );
    assert!(!claude.exists());
    fs::remove_file(&script).expect("move aside");

    let output = switch("claude").await;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("The review gate will verify `claude` reviews"));
    assert_eq!(
        fs::read_to_string(&gate).expect("read"),
        include_str!("../../../.github/workflows/review-gated-auto-merge.yml")
    );
    assert_eq!(
        fs::read_to_string(&script).expect("read"),
        include_str!("../../../.github/scripts/review_gate.py")
    );
    assert_eq!(
        fs::read_to_string(&claude).expect("read"),
        include_str!("../src/claude_code_review.yml")
    );
    assert_eq!(fs::read_to_string(&policy).expect("read"), policy_text);
    let switched = fs::read_to_string(&workflow).expect("read");
    assert!(switched.contains("Active review provider: `claude`"));
    assert!(!switched.contains("with Codex review"));

    // The installer accepts claude too. Local settings survive while the evidence remains.
    let tuned = include_str!("../src/claude_code_review.yml").replace(
        "--permission-mode dontAsk",
        "--permission-mode dontAsk\n            --model claude-sonnet-5-6",
    );
    fs::write(&claude, &tuned).expect("tuned workflow should write");
    let install =
        run_update_with_args(root, &cargo_log, &server, &["--auto-merge", "review-gated"]).await;
    assert!(install.status.success());
    // `init` may have installed template wording that names Codex.
    fs::write(
        &workflow,
        switched.replace("a review from the active provider", "Codex review"),
    )
    .expect("workflow should write");
    let install =
        run_update_with_args(root, &cargo_log, &server, &["--auto-merge", "review-gated"]).await;
    assert!(install.status.success());
    assert_eq!(fs::read_to_string(&workflow).expect("read"), switched);
    assert!(switch("claude").await.status.success());
    assert_eq!(fs::read_to_string(&claude).expect("read"), tuned);
    fs::write(&claude, "name: claude-code-review\n").expect("workflow should write");
    let output = switch("claude").await;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("claude-code-review.yml lacks"));

    // Codex works with any gate version, and an unsupported provider warns.
    fs::write(&script, "customized\n").expect("script should write");
    assert!(switch("codex").await.status.success());
    assert_eq!(fs::read_to_string(&script).expect("read"), "customized\n");
    let output = switch("openhands").await;
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("verifies only codex and claude reviews")
    );
}
