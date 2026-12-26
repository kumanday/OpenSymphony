use std::{collections::BTreeMap, fs, process::Stdio, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use tempfile::TempDir;
use tokio::{io::AsyncWriteExt, net::TcpListener, process::Command};

#[tokio::test]
async fn init_copies_template_files_and_customizes_workflow() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "\n\ndemo-project\nno\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed: stdout={stdout}, stderr={stderr}",
    );

    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    let config = fs::read_to_string(repo.path().join("config.yaml")).expect("config should exist");
    assert!(workflow.contains("project_slug: \"demo-project\""));
    assert!(workflow.contains("git clone --depth 1 'https://github.com/example/demo.git' ."));
    assert!(
        workflow.contains("Active review provider: `none`"),
        "declining review setup should record provider `none`: {workflow}",
    );
    assert!(
        workflow.contains("Target branch: `develop`"),
        "init should record the default target branch: {workflow}",
    );
    assert!(
        workflow.contains("Keep feature branches current with `origin/develop`."),
        "init should patch generated branch guidance: {workflow}",
    );
    assert!(
        !workflow.contains("Target branch: `origin/develop`"),
        "stored marker must stay local-only: {workflow}",
    );
    assert!(config.contains("tool_dir: ~/.opensymphony/openhands-server"));

    assert!(
        repo.path().join("AGENTS.md").is_file(),
        "AGENTS.md should be created"
    );
    assert!(
        repo.path().join(".agents/skills/pull/SKILL.md").is_file(),
        "skill file should be created"
    );
    assert!(
        !repo
            .path()
            .join(".agents/skills/opensymphony-memory/SKILL.md")
            .exists(),
        "memory skill should only be created when the template repo provides it"
    );
    assert!(
        repo.path()
            .join(".agents/skills/commit/scripts/helper.sh")
            .is_file(),
        "skill helper files should be copied recursively"
    );
    assert!(
        repo.path()
            .join(".agents/skills/linear/references/using-the-helper.md")
            .is_file(),
        "linear reference file should be created"
    );
    assert!(
        repo.path()
            .join(".agents/skills/linear/queries/issue_create.graphql")
            .is_file(),
        "linear issue creation query file should be created"
    );
    assert!(
        repo.path()
            .join(".agents/skills/linear/queries/issue_update.graphql")
            .is_file(),
        "linear issue update query file should be created"
    );
    assert!(
        repo.path().join("config.yaml").is_file(),
        "config.yaml should be created"
    );
    assert!(
        !repo.path().join("docs/tasks/README.md").exists(),
        "target repos should not receive docs/tasks bootstrap files"
    );
    let gitignore =
        fs::read_to_string(repo.path().join(".gitignore")).expect(".gitignore should exist");
    assert_eq!(gitignore, memory_gitignore_policy(""));
    let memory_config = fs::read_to_string(repo.path().join(".opensymphony/memory/memory.yaml"))
        .expect("memory config should be initialized");
    assert!(
        memory_config.contains("memory_root: .opensymphony/memory"),
        "memory config should contain the default memory root: {memory_config}",
    );
    assert!(
        !repo
            .path()
            .join(".github/workflows/ai-pr-review.yml")
            .exists(),
        "AI PR review workflow should not be added unless requested"
    );
    assert!(
        stdout.contains("Initialization summary"),
        "stdout should contain a summary: {stdout}",
    );
    assert!(
        stdout.contains("Examples: `develop` (default), `main`, `release/next`, etc."),
        "stdout should show target branch examples: {stdout}",
    );
    assert!(
        stdout.contains("Created:")
            && stdout.contains("- .gitignore")
            && stdout.contains("- .opensymphony/memory/memory.yaml"),
        "stdout should report the generated memory files: {stdout}",
    );
}

#[tokio::test]
async fn init_uses_template_memory_skill_when_template_provides_it() {
    let server = TemplateServer::start_with_assets(template_assets_with_memory_skill()).await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "\n\ndemo-project\nno\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        !stdout.contains("CLI-bundled"),
        "stdout should not mention a CLI-bundled memory skill: {stdout}",
    );

    let memory_skill = fs::read_to_string(
        repo.path()
            .join(".agents/skills/opensymphony-memory/SKILL.md"),
    )
    .expect("memory skill should exist");
    assert!(
        memory_skill.contains("template memory skill"),
        "template-fetched memory skill should be written: {memory_skill}",
    );
}

#[tokio::test]
async fn init_non_interactive_succeeds_with_flags_and_closed_stdin() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &["--non-interactive", "--linear-project-slug", "demo-project"],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "non-interactive init should succeed: stdout={stdout}, stderr={stderr}",
    );

    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    assert!(workflow.contains("project_slug: \"demo-project\""));
    assert!(workflow.contains("git clone --depth 1 'https://github.com/example/demo.git' ."));
    assert!(
        workflow.contains("Target branch: `develop`"),
        "non-interactive init should record the default target branch: {workflow}",
    );
    assert!(
        workflow.contains("Keep feature branches current with `origin/develop`."),
        "non-interactive init should patch generated branch guidance: {workflow}",
    );
    assert!(
        stdout.contains("Skipped automatic commit/push. Pass `--commit-and-push`"),
        "non-interactive init should skip commit/push without prompting: {stdout}",
    );
    assert!(
        !stdout.contains("Configure automated AI PR code review"),
        "non-interactive init should not print prompt text: {stdout}",
    );
    assert!(
        !stdout.contains("Enter your Linear project slug/key"),
        "non-interactive init should not prompt for Linear slug: {stdout}",
    );
    assert!(
        !stdout.contains("Target branch for feature PRs and syncs"),
        "non-interactive init should not prompt for target branch: {stdout}",
    );
}

#[tokio::test]
async fn init_non_interactive_accepts_explicit_target_branch() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--linear-project-slug",
            "demo-project",
            "--target-branch",
            "main",
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "non-interactive init should succeed: stdout={stdout}, stderr={stderr}",
    );

    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    assert!(
        workflow.contains("Target branch: `main`"),
        "explicit target branch should be recorded: {workflow}",
    );
    assert!(
        workflow.contains("Keep feature branches current with `origin/main`."),
        "explicit target branch should drive generated guidance: {workflow}",
    );
    assert!(
        !stdout.contains("Target branch for feature PRs and syncs"),
        "non-interactive explicit branch should not prompt: {stdout}",
    );
}

#[tokio::test]
async fn init_rejects_remote_target_branch_before_writing() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &["--target-branch", "origin/develop"],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "invalid target branch should fail: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        stdout.contains(
            "target branch `origin/develop` must be a local branch name, not a remote or full ref"
        ),
        "failure should explain local branch requirement: {stdout}",
    );
    assert!(
        !repo.path().join("WORKFLOW.md").exists(),
        "failed validation should not write bootstrap files",
    );
}

#[tokio::test]
async fn init_non_interactive_default_target_branch_does_not_require_git_on_path() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child_with_env(
        repo.path(),
        server.base_url(),
        &["--non-interactive", "--linear-project-slug", "demo-project"],
        &[("PATH", "")],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "non-interactive init should not require git to validate the default branch: stdout={stdout}, stderr={stderr}",
    );

    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    assert!(
        workflow.contains("Target branch: `develop`"),
        "init should record the static default target branch: {workflow}",
    );
}

#[tokio::test]
async fn init_non_interactive_fails_before_writing_without_conflict_policy() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");
    fs::write(repo.path().join("WORKFLOW.md"), "user workflow\n")
        .expect("existing workflow should write");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &["--non-interactive", "--linear-project-slug", "demo-project"],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "non-interactive init should fail on unresolved conflicts: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        stdout
            .contains("non-interactive init requires a conflict policy for existing `WORKFLOW.md`"),
        "stdout should explain the missing automation flag: {stdout}",
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should still exist"),
        "user workflow\n"
    );
    assert!(
        !repo.path().join("AGENTS.md").exists(),
        "no additional files should be written after non-interactive conflict failure",
    );
}

#[tokio::test]
async fn init_non_interactive_conflict_policy_skip_preserves_existing_files() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");
    fs::write(repo.path().join("WORKFLOW.md"), "user workflow\n")
        .expect("existing workflow should write");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--linear-project-slug",
            "demo-project",
            "--conflict-policy",
            "skip",
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "non-interactive skip policy should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should still exist"),
        "user workflow\n",
        "skip should preserve the existing conflicting file"
    );
    assert!(
        repo.path().join("AGENTS.md").is_file(),
        "skip policy should still allow non-conflicting files to be created"
    );
    assert!(
        stdout.contains("Skipped:") && stdout.contains("- WORKFLOW.md"),
        "stdout should report the skipped conflicting file: {stdout}",
    );
    assert!(
        !stdout.contains("Choose [s]kip"),
        "non-interactive skip should not prompt for conflict resolution: {stdout}",
    );
}

#[tokio::test]
async fn init_interactive_skipped_workflow_does_not_prompt_for_target_branch() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");
    fs::write(repo.path().join("WORKFLOW.md"), "user workflow\n")
        .expect("existing workflow should write");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "\nskip\nno\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed after skipping workflow: stdout={stdout}, stderr={stderr}",
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should still exist"),
        "user workflow\n",
        "skipped workflow should stay untouched",
    );
    assert!(
        !stdout.contains("Target branch for feature PRs and syncs"),
        "skipping WORKFLOW.md should avoid target branch prompt: {stdout}",
    );
}

#[tokio::test]
async fn init_non_interactive_conflict_policy_overwrite_replaces_existing_files() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");
    fs::write(repo.path().join("WORKFLOW.md"), "user workflow\n")
        .expect("existing workflow should write");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--linear-project-slug",
            "demo-project",
            "--conflict-policy",
            "overwrite",
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "non-interactive overwrite policy should succeed: stdout={stdout}, stderr={stderr}",
    );
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    assert!(
        workflow.contains("project_slug: \"demo-project\"")
            && workflow.contains("git clone --depth 1 'https://github.com/example/demo.git' ."),
        "overwrite should replace the workflow with customized template content: {workflow}",
    );
    assert!(
        workflow.contains("Target branch: `develop`"),
        "overwrite should render the default target branch: {workflow}",
    );
    assert!(
        !workflow.contains("user workflow"),
        "overwrite should remove the old conflicting file content: {workflow}",
    );
    assert!(
        stdout.contains("Overwritten:") && stdout.contains("- WORKFLOW.md"),
        "stdout should report the overwritten conflicting file: {stdout}",
    );
    assert!(
        !stdout.contains("Choose [s]kip"),
        "non-interactive overwrite should not prompt for conflict resolution: {stdout}",
    );
}

#[tokio::test]
async fn init_can_scaffold_ai_pr_review_and_print_fallback_commands_when_gh_cannot_access_repo() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "openhands\n\n\n\n\n\n\ndemo-project\nno\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        repo.path()
            .join(".github/workflows/ai-pr-review.yml")
            .is_file(),
        "AI PR review workflow should be created"
    );
    assert!(
        repo.path()
            .join(".agents/skills/custom-codereview-guide.md")
            .is_file(),
        "starter review guide should be created"
    );
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    assert!(
        workflow.contains("Active review provider: `openhands`"),
        "openhands provider should be recorded in WORKFLOW.md: {workflow}",
    );
    assert!(
        !repo
            .path()
            .join("docs/ai-pr-review-human-setup.md")
            .exists(),
        "AI PR review should not create repo-local docs setup files"
    );
    assert!(
        stdout.contains(
            "For the managed local OpenHands server, run `opensymphony install openhands`"
        ),
        "stdout should present managed local OpenHands as the normal path: {stdout}",
    );
    assert!(
        stdout.contains("OpenHands PR review scaffolding was added."),
        "stdout should contain AI review guidance: {stdout}",
    );
    assert!(
        stdout.contains(
            "gh variable set AI_REVIEW_MODEL_ID -R example/demo --body 'accounts/fireworks/models/glm-5p1'"
        ),
        "stdout should contain GitHub variable commands: {stdout}",
    );
    assert!(
        stdout.contains(
            "Manual setup guide: https://github.com/kumanday/OpenSymphony/blob/main/docs/ai-pr-review-human-setup.md"
        ),
        "stdout should point to the upstream setup guide: {stdout}",
    );
    assert!(
        stdout.contains("`gh` could not access `example/demo`"),
        "stdout should explain why automation fell back to manual commands: {stdout}",
    );
}

#[tokio::test]
async fn init_non_interactive_scaffolds_ai_review_from_flags() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--ai-pr-review",
            "--ai-review-provider-kind",
            "litellm-native",
            "--ai-review-model-id",
            "custom-review-model",
            "--ai-review-style",
            "concise",
            "--ai-review-require-evidence",
            "false",
            "--linear-project-slug",
            "demo-project",
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "non-interactive AI review init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        repo.path()
            .join(".github/workflows/ai-pr-review.yml")
            .is_file(),
        "AI PR review workflow should be created"
    );
    assert!(
        stdout.contains(
            "gh variable set AI_REVIEW_PROVIDER_KIND -R example/demo --body 'litellm-native'"
        ),
        "stdout should use the provider flag in fallback commands: {stdout}",
    );
    assert!(
        stdout.contains(
            "gh variable set AI_REVIEW_MODEL_ID -R example/demo --body 'custom-review-model'"
        ),
        "stdout should use the model flag in fallback commands: {stdout}",
    );
    assert!(
        stdout
            .contains("gh variable set AI_REVIEW_REQUIRE_EVIDENCE -R example/demo --body 'false'"),
        "stdout should use the evidence flag in fallback commands: {stdout}",
    );
    assert!(
        !stdout.contains("Configure the default AI PR review provider"),
        "non-interactive AI review init should not prompt for provider settings: {stdout}",
    );
}

#[tokio::test]
async fn init_interactive_codex_review_provider_skips_openhands_scaffolding() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "codex\n\ndemo-project\nno\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "codex review init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        !repo
            .path()
            .join(".github/workflows/ai-pr-review.yml")
            .exists(),
        "codex provider should not scaffold the OpenHands Actions workflow"
    );
    assert!(
        repo.path()
            .join(".agents/skills/custom-codereview-guide.md")
            .is_file(),
        "codex provider should still write the shared review guide"
    );
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    assert!(
        workflow.contains("Active review provider: `codex`"),
        "codex provider should be recorded in WORKFLOW.md: {workflow}",
    );
    assert!(
        stdout.contains("https://chatgpt.com/codex"),
        "stdout should print the Codex setup checklist: {stdout}",
    );
    assert!(
        stdout.contains("@codex review"),
        "stdout should explain the re-review trigger comment: {stdout}",
    );
    assert!(
        stdout.contains("separate code-review usage pool"),
        "stdout should explain the separate review quota: {stdout}",
    );
    assert!(
        !stdout.contains("gh variable set AI_REVIEW_MODEL_ID"),
        "codex provider should not configure OpenHands Actions variables: {stdout}",
    );
    assert!(
        !stdout.contains("Configure the default AI PR review provider"),
        "codex provider should not prompt for OpenHands provider settings: {stdout}",
    );
}

#[tokio::test]
async fn init_non_interactive_codex_review_provider_from_flag() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--review-provider",
            "codex",
            "--linear-project-slug",
            "demo-project",
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "non-interactive codex init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        !repo
            .path()
            .join(".github/workflows/ai-pr-review.yml")
            .exists(),
        "codex provider should not scaffold the OpenHands Actions workflow"
    );
    assert!(
        repo.path()
            .join(".agents/skills/custom-codereview-guide.md")
            .is_file(),
        "codex provider should still write the shared review guide"
    );
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    assert!(
        workflow.contains("Active review provider: `codex`"),
        "codex provider should be recorded in WORKFLOW.md: {workflow}",
    );
    assert!(
        stdout.contains("https://chatgpt.com/codex"),
        "stdout should print the Codex setup checklist: {stdout}",
    );
}

#[tokio::test]
async fn init_claude_review_provider_installs_workflow_and_prints_setup() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--review-provider",
            "claude",
            "--linear-project-slug",
            "demo-project",
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(output.status.success(), "claude init failed: {stdout}");
    assert_eq!(
        fs::read_to_string(repo.path().join(".github/workflows/claude-code-review.yml"))
            .expect("claude workflow should exist"),
        include_str!("../src/claude_code_review.yml"),
    );
    assert!(
        !repo
            .path()
            .join(".github/workflows/ai-pr-review.yml")
            .exists()
    );
    assert!(
        repo.path()
            .join(".agents/skills/custom-codereview-guide.md")
            .is_file()
    );
    let workflow =
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should exist");
    assert!(workflow.contains("Active review provider: `claude`"));
    assert_eq!(workflow.matches("### Claude Code review").count(), 1);
    for snippet in [
        "claude setup-token",
        "gh secret set CLAUDE_CODE_OAUTH_TOKEN -R example/demo",
        "gh label create review-this -R example/demo",
        "docs/claude-code-review-setup.md",
    ] {
        assert!(
            stdout.contains(snippet),
            "stdout should include `{snippet}`: {stdout}"
        );
    }
}

#[tokio::test]
async fn init_claude_configure_github_sets_label_and_secret_without_leaking_the_token() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    let gh_log = repo.path().join("gh.log");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");
    fs::create_dir_all(repo.path().join(".github/workflows")).expect("workflow dir should exist");
    fs::write(
        repo.path().join(".github/workflows/ai-pr-review.yml"),
        "name: openhands\n",
    )
    .expect("openhands workflow should write");

    let mut child = spawn_init_child_with_env(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--review-provider",
            "claude",
            "--configure-github",
            "--ai-review-secret-env",
            "TEST_CLAUDE_TOKEN",
        ],
        &[
            ("OPENSYMPHONY_TEST_GH_MODE", "success"),
            (
                "OPENSYMPHONY_TEST_GH_LOG",
                gh_log.to_str().expect("gh log path should be valid"),
            ),
            ("TEST_CLAUDE_TOKEN", "fixture-token-value"),
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let gh_log = fs::read_to_string(&gh_log).expect("gh log should exist");

    assert!(output.status.success(), "claude init failed: {stdout}");
    assert!(gh_log.contains("gh label create review-this -R example/demo"));
    assert!(gh_log.contains("gh secret set CLAUDE_CODE_OAUTH_TOKEN -R example/demo"));
    assert!(gh_log.contains("gh workflow disable ai-pr-review.yml -R example/demo"));
    assert!(!gh_log.contains("workflow disable claude-code-review.yml"));
    assert!(!gh_log.contains("gh variable set"));
    assert!(!stdout.contains("fixture-token-value") && !gh_log.contains("fixture-token-value"));
    assert!(
        !stdout.contains("claude setup-token"),
        "completed steps should not be repeated: {stdout}"
    );
}

#[tokio::test]
async fn init_prints_disable_command_for_a_replaced_review_workflow() {
    let server = TemplateServer::start().await;
    for (provider, stale) in [
        ("claude", "ai-pr-review.yml"),
        ("codex", "claude-code-review.yml"),
    ] {
        let repo = TempDir::new().expect("temp repo should exist");
        init_git_repo(repo.path(), "https://github.com/example/demo.git");
        let workflows = repo.path().join(".github/workflows");
        fs::create_dir_all(&workflows).expect("workflow dir should exist");
        fs::write(workflows.join(stale), "name: stale\n").expect("workflow should write");

        let mut child = spawn_init_child(
            repo.path(),
            server.base_url(),
            &["--non-interactive", "--review-provider", provider],
        );
        write_stdin(&mut child, "").await;
        let output = child
            .wait_with_output()
            .await
            .expect("init command should finish");
        let stdout = String::from_utf8_lossy(&output.stdout);

        assert!(output.status.success(), "{provider} init failed: {stdout}");
        assert!(
            stdout.contains(&format!("gh workflow disable {stale} -R example/demo")),
            "{provider} should name the stale workflow: {stdout}"
        );
        assert_eq!(stdout.matches("gh workflow disable").count(), 1);
    }
}

#[tokio::test]
async fn init_enables_the_selected_review_workflow_when_switching_back() {
    let server = TemplateServer::start().await;
    for (provider, selected, replaced) in [
        ("openhands", "ai-pr-review.yml", "claude-code-review.yml"),
        ("claude", "claude-code-review.yml", "ai-pr-review.yml"),
    ] {
        let repo = TempDir::new().expect("temp repo should exist");
        let gh_log = repo.path().join("gh.log");
        init_git_repo(repo.path(), "https://github.com/example/demo.git");
        let workflows = repo.path().join(".github/workflows");
        fs::create_dir_all(&workflows).expect("workflow dir should exist");
        for file in [selected, replaced] {
            fs::write(workflows.join(file), "name: existing\n").expect("workflow should write");
        }

        let mut child = spawn_init_child_with_env(
            repo.path(),
            server.base_url(),
            &[
                "--non-interactive",
                "--review-provider",
                provider,
                "--configure-github",
                "--skip-ai-review-secret",
                "--conflict-policy",
                "skip",
            ],
            &[
                ("OPENSYMPHONY_TEST_GH_MODE", "success"),
                (
                    "OPENSYMPHONY_TEST_GH_LOG",
                    gh_log.to_str().expect("gh log path should be valid"),
                ),
            ],
        );
        write_stdin(&mut child, "").await;
        let output = child
            .wait_with_output()
            .await
            .expect("init command should finish");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let gh_log = fs::read_to_string(&gh_log).expect("gh log should exist");

        assert!(output.status.success(), "{provider} init failed: {stdout}");
        assert!(gh_log.contains(&format!("gh workflow enable {selected} -R example/demo")));
        assert!(gh_log.contains(&format!("gh workflow disable {replaced} -R example/demo")));
        assert_eq!(gh_log.matches("gh workflow").count(), 2, "{gh_log}");
    }
}

#[tokio::test]
async fn init_leaves_review_workflows_alone_when_a_kept_workflow_names_another_provider() {
    let server = TemplateServer::start().await;
    for (recorded, switches) in [("openhands", false), ("claude", true)] {
        let repo = TempDir::new().expect("temp repo should exist");
        let gh_log = repo.path().join("gh.log");
        init_git_repo(repo.path(), "https://github.com/example/demo.git");
        let workflows = repo.path().join(".github/workflows");
        fs::create_dir_all(&workflows).expect("workflow dir should exist");
        fs::write(workflows.join("ai-pr-review.yml"), "name: openhands\n")
            .expect("workflow should write");
        let kept = format!(
            "# Custom\n\n## Automated AI PR review\n\nActive review provider: `{recorded}`\n"
        );
        fs::write(repo.path().join("WORKFLOW.md"), &kept).expect("WORKFLOW.md should write");

        let mut child = spawn_init_child_with_env(
            repo.path(),
            server.base_url(),
            &[
                "--non-interactive",
                "--review-provider",
                "claude",
                "--configure-github",
                "--skip-ai-review-secret",
                "--conflict-policy",
                "skip",
            ],
            &[
                ("OPENSYMPHONY_TEST_GH_MODE", "success"),
                (
                    "OPENSYMPHONY_TEST_GH_LOG",
                    gh_log.to_str().expect("gh log path should be valid"),
                ),
            ],
        );
        write_stdin(&mut child, "").await;
        let output = child
            .wait_with_output()
            .await
            .expect("init command should finish");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let gh_log = fs::read_to_string(&gh_log).expect("gh log should exist");

        assert!(output.status.success(), "init failed: {stdout}");
        assert_eq!(
            fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("WORKFLOW.md should read"),
            kept
        );
        assert_eq!(
            gh_log.contains("gh workflow disable ai-pr-review.yml"),
            switches
        );
        assert_eq!(
            stdout.contains("opensymphony update --code-review claude"),
            !switches,
            "{stdout}"
        );
    }
}

#[tokio::test]
async fn init_updates_an_installed_review_gate_for_the_selected_provider() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");
    fs::create_dir_all(repo.path().join(".github")).expect("github dir should exist");
    fs::write(
        repo.path().join(".github/opensymphony-auto-merge.json"),
        r#"{"mode":"review-gated","required_checks":["ci"]}"#,
    )
    .expect("policy should write");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &["--non-interactive", "--review-provider", "claude"],
    );
    write_stdin(&mut child, "").await;
    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(output.status.success(), "init failed: {stdout}");
    assert!(
        stdout.contains("The review gate will verify `claude` reviews"),
        "{stdout}"
    );
    assert_eq!(
        fs::read_to_string(repo.path().join(".github/scripts/review_gate.py"))
            .expect("gate script should be installed"),
        include_str!("../../../.github/scripts/review_gate.py")
    );
}

#[tokio::test]
async fn init_rejects_openhands_flags_with_codex_provider() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--review-provider",
            "codex",
            "--ai-pr-review",
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(
        !output.status.success(),
        "mixing codex provider with OpenHands flags should fail: {stdout}",
    );
    assert!(
        stdout.contains("--review-provider openhands"),
        "failure should explain the conflicting flags: {stdout}",
    );
    assert!(
        !repo.path().join("WORKFLOW.md").exists(),
        "failed validation should not write bootstrap files"
    );
}

#[tokio::test]
async fn init_can_scaffold_ai_pr_review_and_configure_github_with_gh() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    let gh_log = repo.path().join("gh.log");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child_with_env(
        repo.path(),
        server.base_url(),
        &[],
        &[
            ("OPENSYMPHONY_TEST_GH_MODE", "success"),
            (
                "OPENSYMPHONY_TEST_GH_LOG",
                gh_log.to_str().expect("gh log path should be valid"),
            ),
        ],
    );
    write_stdin(
        &mut child,
        "openhands\n\n\n\n\n\n\ndemo-project\nyes\nyes\nno\n",
    )
    .await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        stdout.contains("GitHub Actions settings for `example/demo` were configured with `gh`."),
        "stdout should confirm GitHub automation: {stdout}",
    );
    assert!(
        !stdout.contains("gh variable set AI_REVIEW_MODEL_ID"),
        "successful automation should not dump fallback gh commands: {stdout}",
    );

    let gh_log = fs::read_to_string(&gh_log).expect("gh log should exist");
    assert!(
        gh_log.contains("gh --version"),
        "preflight should verify gh exists: {gh_log}",
    );
    assert!(
        gh_log.contains("gh repo view example/demo --json nameWithOwner"),
        "preflight should verify repo access: {gh_log}",
    );
    assert!(
        gh_log.contains(
            "gh variable set AI_REVIEW_PROVIDER_KIND -R example/demo --body openai-compatible"
        ),
        "provider variable should be configured: {gh_log}",
    );
    assert!(
        gh_log.contains("gh label create review-this -R example/demo --description Trigger AI PR review --color d73a4a --force"),
        "label should be ensured: {gh_log}",
    );
    assert!(
        gh_log.contains("gh secret set AI_REVIEW_API_KEY -R example/demo"),
        "secret should be configured when the user reuses LLM_API_KEY: {gh_log}",
    );
}

#[tokio::test]
async fn init_non_interactive_configure_github_uses_flag_without_prompting() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    let gh_log = repo.path().join("gh.log");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child_with_env(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--configure-github",
            "--reuse-llm-api-key-for-ai-review-secret",
            "--linear-project-slug",
            "demo-project",
        ],
        &[
            ("OPENSYMPHONY_TEST_GH_MODE", "success"),
            (
                "OPENSYMPHONY_TEST_GH_LOG",
                gh_log.to_str().expect("gh log path should be valid"),
            ),
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "non-interactive configure-github init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        stdout.contains("GitHub Actions settings for `example/demo` were configured with `gh`."),
        "stdout should confirm GitHub automation: {stdout}",
    );
    assert!(
        !stdout.contains("Configure GitHub Actions variables"),
        "non-interactive configure-github should not prompt: {stdout}",
    );
    assert!(
        repo.path()
            .join(".github/workflows/ai-pr-review.yml")
            .is_file(),
        "configure-github should request AI review scaffolding"
    );

    let gh_log = fs::read_to_string(&gh_log).expect("gh log should exist");
    assert!(
        gh_log.contains(
            "gh variable set AI_REVIEW_PROVIDER_KIND -R example/demo --body openai-compatible"
        ),
        "provider variable should be configured: {gh_log}",
    );
    assert!(
        gh_log.contains("gh secret set AI_REVIEW_API_KEY -R example/demo"),
        "secret should be configured from the reused LLM_API_KEY: {gh_log}",
    );
}

#[tokio::test]
async fn init_can_commit_and_push_bootstrap_changes_when_prompt_confirmed() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    let remote = TempDir::new().expect("temp remote should exist");
    run_git(remote.path(), &["init", "--bare", "-q", "."]);
    init_git_repo(
        repo.path(),
        remote.path().to_str().expect("remote path should be utf-8"),
    );
    run_git(repo.path(), &["config", "user.email", "test@example.com"]);
    run_git(repo.path(), &["config", "user.name", "OpenSymphony Test"]);
    fs::write(repo.path().join("scratch.txt"), "do not commit\n")
        .expect("scratch file should write");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "\n\ndemo-project\nyes\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        stdout.contains("Commit and push these OpenSymphony bootstrap changes"),
        "interactive init should prompt before publishing: {stdout}",
    );
    assert!(
        stdout.contains("Committed and pushed OpenSymphony bootstrap changes"),
        "stdout should confirm the git publish step: {stdout}",
    );
    assert_bootstrap_commit_pushed(repo.path(), remote.path());
}

#[tokio::test]
async fn init_non_interactive_can_commit_and_push_bootstrap_changes_when_requested() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    let remote = TempDir::new().expect("temp remote should exist");
    run_git(remote.path(), &["init", "--bare", "-q", "."]);
    init_git_repo(
        repo.path(),
        remote.path().to_str().expect("remote path should be utf-8"),
    );
    run_git(repo.path(), &["config", "user.email", "test@example.com"]);
    run_git(repo.path(), &["config", "user.name", "OpenSymphony Test"]);
    fs::write(repo.path().join("scratch.txt"), "do not commit\n")
        .expect("scratch file should write");

    let mut child = spawn_init_child(
        repo.path(),
        server.base_url(),
        &[
            "--non-interactive",
            "--linear-project-slug",
            "demo-project",
            "--commit-and-push",
        ],
    );
    write_stdin(&mut child, "").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        stdout.contains("Committed and pushed OpenSymphony bootstrap changes"),
        "stdout should confirm the git publish step: {stdout}",
    );
    assert!(
        !stdout.contains("Commit and push these OpenSymphony bootstrap changes"),
        "non-interactive commit/push should not prompt before publishing: {stdout}",
    );

    assert_bootstrap_commit_pushed(repo.path(), remote.path());
}

#[tokio::test]
async fn init_copies_agents_template_to_example_when_agents_already_exists() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    fs::write(
        repo.path().join("AGENTS.md"),
        "# Existing Agents\n\nKeep me.\n",
    )
    .expect("existing AGENTS should write");
    fs::create_dir_all(repo.path().join(".github")).expect(".github should exist");
    fs::write(
        repo.path().join(".github/pull_request_template.md"),
        "keep this template\n",
    )
    .expect("existing PR template should write");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "\nskip\n\ndemo-project\nno\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed: stdout={stdout}, stderr={stderr}",
    );

    let agents = fs::read_to_string(repo.path().join("AGENTS.md")).expect("AGENTS.md should exist");
    assert_eq!(
        agents, "# Existing Agents\n\nKeep me.\n",
        "existing AGENTS content should be left untouched",
    );
    let agents_example = fs::read_to_string(repo.path().join("AGENTS-example.md"))
        .expect("AGENTS-example.md should exist");
    assert!(
        agents_example.contains("Template agents."),
        "template guidance should be copied to AGENTS-example.md: {agents_example}",
    );
    assert!(
        stdout.contains("`AGENTS.md` already existed"),
        "init should tell the user to review AGENTS-example.md: {stdout}",
    );

    let pr_template = fs::read_to_string(repo.path().join(".github/pull_request_template.md"))
        .expect("PR template should exist");
    assert_eq!(pr_template, "keep this template\n");
    assert!(
        stdout.contains("- .github/pull_request_template.md"),
        "skipped file should appear in summary: {stdout}",
    );
}

#[tokio::test]
async fn init_repairs_gitignore_for_memory_policy() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");
    fs::write(repo.path().join(".gitignore"), "node_modules/\n").expect(".gitignore should write");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "\n\ndemo-project\nno\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "init should succeed: stdout={stdout}, stderr={stderr}",
    );

    let gitignore =
        fs::read_to_string(repo.path().join(".gitignore")).expect(".gitignore should exist");
    assert_eq!(gitignore, memory_gitignore_policy("node_modules/\n"));
    assert!(
        stdout.contains("Updated:") && stdout.contains("- .gitignore"),
        "stdout should report the updated ignore entry: {stdout}",
    );
}

#[tokio::test]
async fn init_aborts_before_writing_when_user_requests_abort() {
    let server = TemplateServer::start().await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    fs::write(repo.path().join("WORKFLOW.md"), "user workflow\n")
        .expect("existing workflow should write");

    let mut child = spawn_init_child(repo.path(), server.base_url(), &[]);
    write_stdin(&mut child, "\nabort\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "init should fail when aborted: stdout={stdout}, stderr={stderr}",
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("WORKFLOW.md")).expect("workflow should still exist"),
        "user workflow\n"
    );
    assert!(
        !repo.path().join("AGENTS.md").exists(),
        "no additional files should be written after abort",
    );
}

#[tokio::test]
async fn init_fails_when_template_fetch_times_out() {
    let server = TemplateServer::start_with_delay(Duration::from_millis(250)).await;
    let repo = TempDir::new().expect("temp repo should exist");
    init_git_repo(repo.path(), "https://github.com/example/demo.git");

    let mut child = spawn_init_child_with_env(
        repo.path(),
        server.base_url(),
        &[],
        &[("OPENSYMPHONY_TEMPLATE_FETCH_TIMEOUT_MS", "50")],
    );
    write_stdin(&mut child, "\n").await;

    let output = child
        .wait_with_output()
        .await
        .expect("init command should finish");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "init should fail on template fetch timeout: stdout={stdout}, stderr={stderr}",
    );
    assert!(
        stdout.contains("opensymphony init failed: failed to fetch template tree"),
        "stdout should report the fetch failure: {stdout}",
    );
    assert!(
        !repo.path().join("WORKFLOW.md").exists(),
        "no files should be written when the template fetch times out",
    );
}

fn spawn_init_child(
    repo_root: &std::path::Path,
    template_base_url: &str,
    extra_args: &[&str],
) -> tokio::process::Child {
    spawn_init_child_with_env(repo_root, template_base_url, extra_args, &[])
}

fn spawn_init_child_with_env(
    repo_root: &std::path::Path,
    template_base_url: &str,
    extra_args: &[&str],
    extra_env: &[(&str, &str)],
) -> tokio::process::Child {
    let gh_bin_dir = repo_root.join(".test-bin");
    fs::create_dir_all(&gh_bin_dir).expect("fake gh bin dir should exist");
    let gh_bin = gh_bin_dir.join("gh");
    fs::write(&gh_bin, fake_gh_script()).expect("fake gh should be written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mut permissions = fs::metadata(&gh_bin)
            .expect("fake gh metadata should exist")
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&gh_bin, permissions).expect("fake gh should be executable");
    }
    let path = format!(
        "{}:{}",
        gh_bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let mut command = Command::new(env!("CARGO_BIN_EXE_opensymphony"));
    command
        .arg("init")
        .args(extra_args)
        .current_dir(repo_root)
        .env("PATH", path)
        .env("OPENSYMPHONY_TEMPLATE_BASE_URL", template_base_url)
        .env("OPENSYMPHONY_TEST_GH_MODE", "deny-repo")
        .env("LLM_MODEL", "already-set-model")
        .env("LLM_API_KEY", "already-set-key")
        .env("LLM_BASE_URL", "https://example.com/llm")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (name, value) in extra_env {
        command.env(name, value);
    }
    command.spawn().expect("init command should spawn")
}

async fn write_stdin(child: &mut tokio::process::Child, input: &str) {
    let mut stdin = child.stdin.take().expect("stdin should exist");
    stdin
        .write_all(input.as_bytes())
        .await
        .expect("stdin should accept scripted input");
    drop(stdin);
}

fn init_git_repo(repo_root: &std::path::Path, remote_url: &str) {
    run_git(repo_root, &["init", "-q"]);
    run_git(repo_root, &["remote", "add", "origin", remote_url]);
}

fn run_git(repo_root: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(repo_root)
        .status()
        .expect("git should run");
    assert!(status.success(), "git {:?} should succeed", args);
}

fn git_stdout(repo_root: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(repo_root)
        .output()
        .expect("git should run");
    assert!(
        output.status.success(),
        "git {:?} should succeed: stdout={}, stderr={}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn assert_bootstrap_commit_pushed(repo_root: &std::path::Path, remote_root: &std::path::Path) {
    let subject = git_stdout(repo_root, &["log", "-1", "--pretty=%s"]);
    assert_eq!(subject.trim(), "chore: bootstrap OpenSymphony");
    let committed_files = git_stdout(repo_root, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(
        committed_files.contains("WORKFLOW.md")
            && committed_files.contains(".agents/skills/pull/SKILL.md")
            && committed_files.contains(".opensymphony/memory/memory.yaml"),
        "generated bootstrap files should be committed: {committed_files}",
    );
    assert!(
        !committed_files.contains("scratch.txt"),
        "unrelated untracked files should not be committed: {committed_files}",
    );

    let local_head = git_stdout(repo_root, &["rev-parse", "HEAD"]);
    let remote_commits = git_stdout(remote_root, &["rev-list", "--all"]);
    assert!(
        remote_commits.contains(local_head.trim()),
        "pushed remote should contain local init commit: remote={remote_commits}, local={local_head}",
    );
    let status = git_stdout(repo_root, &["status", "--short"]);
    assert!(
        status.contains("?? scratch.txt"),
        "unrelated untracked file should remain untracked: {status}",
    );
}

fn memory_gitignore_policy(prefix: &str) -> String {
    format!(
        "{prefix}.opensymphony*\n!.opensymphony/\n.opensymphony/*\n!.opensymphony/memory/\n.opensymphony/memory/*\n!.opensymphony/memory/memory.yaml\n"
    )
}

struct TemplateServer {
    base_url: String,
    task: tokio::task::JoinHandle<()>,
}

impl TemplateServer {
    async fn start() -> Self {
        Self::start_with_delay(Duration::ZERO).await
    }

    async fn start_with_assets(assets: BTreeMap<String, String>) -> Self {
        Self::start_with_assets_and_delay(assets, Duration::ZERO).await
    }

    async fn start_with_delay(delay: Duration) -> Self {
        Self::start_with_assets_and_delay(template_assets(), delay).await
    }

    async fn start_with_assets_and_delay(
        assets: BTreeMap<String, String>,
        delay: Duration,
    ) -> Self {
        let assets = Arc::new(assets);
        let app = Router::new()
            .fallback(get(template_handler))
            .with_state((assets, delay));
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("template server should bind");
        let address = listener
            .local_addr()
            .expect("template server should have an address");
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("template server should run");
        });

        Self {
            base_url: format!("http://{address}/"),
            task,
        }
    }

    fn base_url(&self) -> &str {
        &self.base_url
    }
}

impl Drop for TemplateServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn template_handler(
    State((assets, delay)): State<(Arc<BTreeMap<String, String>>, Duration)>,
    uri: Uri,
    _request: Request,
) -> Response {
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    let path = uri.path().trim_start_matches('/');
    if path == "__tree.json" {
        let tree = assets
            .keys()
            .map(|path| serde_json::json!({ "path": path, "type": "blob" }))
            .collect::<Vec<_>>();
        return (
            StatusCode::OK,
            serde_json::json!({ "tree": tree }).to_string(),
        )
            .into_response();
    }
    match assets.get(path) {
        Some(content) => (StatusCode::OK, content.clone()).into_response(),
        None => (StatusCode::NOT_FOUND, format!("missing asset {path}")).into_response(),
    }
}

fn template_assets() -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "WORKFLOW.md".to_string(),
            r#"---
tracker:
  kind: linear
  project_slug: "YOUR-PROJECT-SLUG"
hooks:
  after_create: |
    git clone --depth 1 https://github.com/YOUR-ORG/YOUR-REPO.git .
openhands:
  conversation:
    agent:
      llm:
        model: ${LLM_MODEL}
---

## Branch target

Target branch: `YOUR-TARGET-BRANCH`

Keep feature branches current with `origin/main`.

## Automated AI PR review

Active review provider: `YOUR-REVIEW-PROVIDER`
"#
            .to_string(),
        ),
        (
            "AGENTS.md".to_string(),
            "# AGENTS.md\n\nTemplate agents.\n".to_string(),
        ),
        (
            "config.yaml".to_string(),
            "control_plane:\n  bind: 127.0.0.1:2468\n\nopenhands:\n  tool_dir: ~/.opensymphony/openhands-server\n".to_string(),
        ),
        (
            ".agents/skills/commit/SKILL.md".to_string(),
            "# commit\n".to_string(),
        ),
        (
            ".agents/skills/commit/scripts/helper.sh".to_string(),
            "#!/usr/bin/env bash\necho helper\n".to_string(),
        ),
        (
            ".agents/skills/convert-tasks-to-linear/SKILL.md".to_string(),
            "# convert\n".to_string(),
        ),
        (
            ".agents/skills/create-implementation-plan/SKILL.md".to_string(),
            "# plan\n".to_string(),
        ),
        (
            ".agents/skills/land/SKILL.md".to_string(),
            "# land\n".to_string(),
        ),
        (
            ".agents/skills/linear/SKILL.md".to_string(),
            "# linear\n".to_string(),
        ),
        (
            ".agents/skills/linear/scripts/linear_graphql.py".to_string(),
            "#!/usr/bin/env python3\n".to_string(),
        ),
        (
            ".agents/skills/linear/references/using-the-helper.md".to_string(),
            "# helper\n".to_string(),
        ),
        (
            ".agents/skills/linear/references/issue-and-comment-operations.md".to_string(),
            "# issue ops\n".to_string(),
        ),
        (
            ".agents/skills/linear/references/project-and-advanced-operations.md".to_string(),
            "# project ops\n".to_string(),
        ),
        (
            ".agents/skills/linear/queries/viewer.graphql".to_string(),
            "query Viewer { viewer { id } }\n".to_string(),
        ),
        (
            ".agents/skills/linear/queries/issue_create.graphql".to_string(),
            "mutation IssueCreate($input: IssueCreateInput!) { issueCreate(input: $input) { success } }\n".to_string(),
        ),
        (
            ".agents/skills/linear/queries/issue_update.graphql".to_string(),
            "mutation IssueUpdate($id: String!, $input: IssueUpdateInput!) { issueUpdate(id: $id, input: $input) { success } }\n".to_string(),
        ),
        (
            ".agents/skills/pull/SKILL.md".to_string(),
            "# pull\n".to_string(),
        ),
        (
            ".agents/skills/push/SKILL.md".to_string(),
            "# push\n".to_string(),
        ),
        (".github/CODEOWNERS".to_string(), "* @example\n".to_string()),
        (
            ".github/pull_request_template.md".to_string(),
            "template body\n".to_string(),
        ),
        (
            ".github/workflows/ai-pr-review.yml".to_string(),
            "name: ai-pr-review\n".to_string(),
        ),
    ])
}

fn template_assets_with_memory_skill() -> BTreeMap<String, String> {
    let mut assets = template_assets();
    assets.insert(
        ".agents/skills/opensymphony-memory/SKILL.md".to_string(),
        "# template memory skill\n".to_string(),
    );
    assets
}

fn fake_gh_script() -> &'static str {
    r#"#!/bin/sh
set -eu

mode="${OPENSYMPHONY_TEST_GH_MODE:-deny-repo}"
log_path="${OPENSYMPHONY_TEST_GH_LOG:-}"

log_command() {
  if [ -n "$log_path" ]; then
    printf 'gh %s\n' "$*" >> "$log_path"
  fi
}

case "${1-}" in
  --version)
    log_command "$*"
    printf 'gh version test\n'
    exit 0
    ;;
  repo)
    log_command "$*"
    if [ "$mode" = "success" ]; then
      printf '{"nameWithOwner":"example/demo"}\n'
      exit 0
    fi
    printf 'authentication required or repository access denied\n' >&2
    exit 1
    ;;
  variable)
    log_command "$*"
    if [ "$mode" = "success" ]; then
      exit 0
    fi
    printf 'repository settings access denied\n' >&2
    exit 1
    ;;
  label)
    log_command "$*"
    if [ "$mode" = "success" ]; then
      exit 0
    fi
    printf 'label write access denied\n' >&2
    exit 1
    ;;
  secret)
    log_command "$*"
    cat >/dev/null
    if [ "$mode" = "success" ]; then
      exit 0
    fi
    printf 'secret write access denied\n' >&2
    exit 1
    ;;
  *)
    log_command "$*"
    printf 'unexpected gh invocation: %s\n' "$*" >&2
    exit 1
    ;;
esac
"#
}

#[tokio::test]
async fn init_codex_memory_is_opt_in_idempotent_and_keeps_user_policy() {
    let server = TemplateServer::start().await;
    let home = TempDir::new().expect("valid test fixture");
    let config = home.path().join("config.toml");
    let original = "# keep this\n[shell_environment_policy]\ninclude_only = ['PATH', 'OPENSYMPHONY_MEMORY_TOKEN']\nexclude = ['SECRET_*']\n";
    fs::write(&config, original).expect("valid test fixture");
    let mut previous = None;
    for opt_in in [false, true, true] {
        let repo = TempDir::new().expect("valid test fixture");
        init_git_repo(repo.path(), "https://github.com/example/demo.git");
        let mut args = vec!["--non-interactive", "--linear-project-slug", "demo-project"];
        if opt_in {
            args.push("--configure-codex-memory");
        }
        let mut child = spawn_init_child_with_env(
            repo.path(),
            server.base_url(),
            &args,
            &[(
                "CODEX_HOME",
                home.path().to_str().expect("valid test fixture"),
            )],
        );
        write_stdin(&mut child, "").await;
        let out = child.wait_with_output().await.expect("valid test fixture");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("worker-memory.md"));
        let contents = fs::read_to_string(&config).expect("valid test fixture");
        if !opt_in {
            assert_eq!(contents, original);
            continue;
        }
        assert!(contents.starts_with("# keep this"));
        let parsed = contents.parse::<toml::Value>().expect("valid test fixture");
        let policy = &parsed["shell_environment_policy"];
        assert_eq!(policy["exclude"][0].as_str(), Some("SECRET_*"));
        let list = policy["include_only"]
            .as_array()
            .expect("valid test fixture");
        assert_eq!(list.len(), 9);
        assert_eq!(list[0].as_str(), Some("PATH"));
        assert!(contents.contains("OPENSYMPHONY_MEMORY_ENDPOINT"));
        assert!(!contents.contains("ADMIN_TOKEN"));
        if let Some(prev) = previous {
            assert_eq!(contents, prev);
        }
        previous = Some(contents);
    }
}
