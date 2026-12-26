use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    process::Command,
    sync::{Arc, Mutex},
    thread,
};

use tempfile::TempDir;

#[test]
fn memory_capture_write_query_and_sync_docs_are_reviewable() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_fixture(repo.path());

    let dry_run = run(
        repo.path(),
        [
            "memory",
            "import",
            "COE-123",
            "--source-file",
            "source.yaml",
            "--dry-run",
        ],
    );
    assert_success(&dry_run, "capture dry-run");
    let stdout = String::from_utf8_lossy(&dry_run.stdout);
    assert!(stdout.contains("Memory Capture Dry Run"));
    assert!(stdout.contains("GitHub PRs: #456"));
    assert!(stdout.contains("docs/openhands-runtime.md"));

    let write = run(
        repo.path(),
        [
            "memory",
            "import",
            "COE-123",
            "--source-file",
            "source.yaml",
        ],
    );
    assert_success(&write, "capture write");
    assert!(
        repo.path()
            .join(".opensymphony/memory/issues/COE-123.md")
            .is_file()
    );
    assert!(
        repo.path()
            .join(".opensymphony/memory/memory.lbug")
            .is_file()
    );

    let brief = run(repo.path(), ["memory", "brief", "COE-123"]);
    assert_success(&brief, "brief");
    let stdout = String::from_utf8_lossy(&brief.stdout);
    assert!(stdout.contains("WebSocket reconnect recovery"));
    assert!(stdout.contains("Validation evidence"));

    let search = run(repo.path(), ["memory", "search", "reconnect"]);
    assert_success(&search, "search");
    assert!(String::from_utf8_lossy(&search.stdout).contains("COE-123"));

    let docs = run(
        repo.path(),
        ["memory", "sync-docs", "--issues", "COE-123", "--dry-run"],
    );
    assert_success(&docs, "docs dry-run");
    let stdout = String::from_utf8_lossy(&docs.stdout);
    assert!(stdout.contains("Docs Sync Summary"));
    assert!(stdout.contains("COE-123"));
    assert!(!stdout.contains(".opensymphony/memory/issues"));

    let archive = run(
        repo.path(),
        [
            "linear",
            "archive",
            "--from-memory",
            "--state",
            "captured",
            "--dry-run",
        ],
    );
    assert_success(&archive, "archive dry-run");
    let stdout = String::from_utf8_lossy(&archive.stdout);
    assert!(stdout.contains("eligible"));
}

#[test]
fn memory_reindex_from_okf_preserves_query_commands() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_okf_reindex_fixture(repo.path());
    let index_path = repo.path().join(".opensymphony/memory/memory.lbug");
    let _ = fs::remove_file(&index_path);

    let reindex = run(
        repo.path(),
        ["memory", "reindex", "--from-okf", ".opensymphony/memory"],
    );
    assert_success(&reindex, "OKF reindex");
    let stdout = String::from_utf8_lossy(&reindex.stdout);
    assert!(stdout.contains("Indexed records: 2"));
    assert!(stdout.contains("Indexed warnings:"));
    assert!(index_path.is_file());

    let context = run(
        repo.path(),
        [
            "memory",
            "context",
            "--issue",
            "COE-999",
            "--include",
            "COE-123",
        ],
    );
    assert_success(&context, "context after OKF reindex");
    assert!(String::from_utf8_lossy(&context.stdout).contains("COE-123: OKF catalog rebuild"));

    let related = run(repo.path(), ["memory", "related", "--issue", "COE-123"]);
    assert_success(&related, "related after OKF reindex");
    assert!(String::from_utf8_lossy(&related.stdout).contains("COE-124"));

    let search = run(repo.path(), ["memory", "search", "generic concept"]);
    assert_success(&search, "search after OKF reindex");
    assert!(String::from_utf8_lossy(&search.stdout).contains("COE-124"));

    let docs = run(
        repo.path(),
        [
            "memory",
            "docs",
            "--area",
            "openhands-runtime",
            "--issue",
            "COE-123",
        ],
    );
    assert_success(&docs, "docs after OKF reindex");
    assert!(String::from_utf8_lossy(&docs.stdout).contains("Runtime docs from OKF"));

    let sync_docs = run(repo.path(), ["memory", "sync-docs", "--issues", "COE-123"]);
    assert_success(&sync_docs, "sync-docs after OKF reindex");
    let synced_docs =
        fs::read_to_string(repo.path().join("docs/openhands-runtime.md")).expect("synced docs");
    assert!(synced_docs.contains("COE-123"));
    assert!(synced_docs.contains("Private work item"));
    assert!(!synced_docs.contains("OKF catalog rebuild"));
    assert!(!synced_docs.contains("Rebuild catalog rows"));
    assert!(!synced_docs.contains(".opensymphony/memory/issues"));

    let help = run(repo.path(), ["memory", "reindex", "--help"]);
    assert_success(&help, "reindex help");
    assert!(
        String::from_utf8_lossy(&help.stdout).contains("clears derived GitHub metadata tables")
    );
}

#[test]
fn memory_export_okf_public_skips_private_and_private_keeps_it() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_okf_reindex_fixture(repo.path());
    write_public_okf_concept(repo.path(), "COE-200.md", "Public concept", "");
    write_private_okf_concept(
        repo.path(),
        "COE-201.md",
        "Private linked concept",
        "See .opensymphony/memory/issues/COE-201.md for private capture details.\n",
    );

    let public_export = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "public",
            "--output",
            "public-okf",
        ],
    );
    assert_success(&public_export, "public OKF export");
    assert!(repo.path().join("public-okf/issues/COE-200.md").is_file());
    assert!(!repo.path().join("public-okf/issues/COE-123.md").exists());
    assert!(repo.path().join("public-okf/index.md").is_file());
    assert!(repo.path().join("public-okf/log.md").is_file());
    let stdout = String::from_utf8_lossy(&public_export.stdout);
    assert!(stdout.contains("Visibility: public"));
    assert!(stdout.contains("Skipped private files: 3"));

    let lint = run(
        repo.path(),
        ["memory", "lint", "--okf", "--public-docs", "public-okf"],
    );
    assert_success(&lint, "public export lint");
    assert!(!String::from_utf8_lossy(&lint.stdout).contains("[error]"));

    let private_export = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "private",
            "--output",
            "private-okf",
        ],
    );
    assert_success(&private_export, "private OKF export");
    assert!(repo.path().join("private-okf/issues/COE-123.md").is_file());
    let private_linked = fs::read_to_string(repo.path().join("private-okf/issues/COE-201.md"))
        .expect("private linked concept should export");
    assert!(private_linked.contains(".opensymphony/memory/issues/COE-201.md"));
    assert!(repo.path().join("private-okf/issues/COE-200.md").is_file());
}

#[test]
fn memory_export_okf_public_fails_on_private_material_in_public_concepts() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_public_okf_concept(
        repo.path(),
        "COE-201.md",
        "Leaky comment",
        "Private comment source: linear:comment:abc123.\n",
    );
    write_public_okf_concept(
        repo.path(),
        "COE-202.md",
        "Leaky snapshot",
        "Private snapshot: ../.opensymphony/memory/source-snapshots/COE-202.md.\n",
    );
    write_public_okf_concept(
        repo.path(),
        "COE-203.md",
        "Leaky path",
        "Private path: .opensymphony/memory/issues/COE-203.md.\n",
    );

    let output = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "public",
            "--output",
            "public-okf",
        ],
    );

    assert_failure(&output, "public OKF export redaction");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("public export contains private comment references"));
    assert!(stderr.contains("public export contains private source snapshots"));
    assert!(stderr.contains("public export contains private local paths"));
    assert!(stderr.contains("COE-201.md"));
    assert!(stderr.contains("COE-202.md"));
    assert!(stderr.contains("COE-203.md"));
    assert!(
        !repo.path().join("public-okf").exists(),
        "failed public export should not leave partial output"
    );
}

#[test]
fn memory_export_okf_rejects_output_that_contains_source_bundle() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_public_okf_concept(repo.path(), "COE-205.md", "Public concept", "");

    let output = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "public",
            "--output",
            ".opensymphony",
        ],
    );

    assert_failure(&output, "overlapping OKF export output");
    assert!(String::from_utf8_lossy(&output.stderr).contains("must not overlap"));
}

#[cfg(unix)]
#[test]
fn memory_export_okf_rejects_output_parent_symlink() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_public_okf_concept(repo.path(), "COE-206.md", "Public concept", "");
    fs::create_dir(repo.path().join("real-exports")).expect("real export dir should write");
    std::os::unix::fs::symlink(
        repo.path().join("real-exports"),
        repo.path().join("export-link"),
    )
    .expect("export parent symlink should write");

    let output = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "public",
            "--output",
            "export-link/public-okf",
        ],
    );

    assert_failure(&output, "symlinked parent OKF export output");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("symlink component"));
    assert!(!repo.path().join("real-exports/public-okf").exists());
}

#[test]
fn memory_export_okf_public_ignores_private_patterns_in_markdown_code() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_public_okf_concept(
        repo.path(),
        "COE-204.md",
        "Code samples are not private links",
        "Inline sample: `.opensymphony/memory/issues/COE-204.md`.\n\n```text\nlinear:comment:abc123\n.opensymphony/memory/source-snapshots/COE-204.md\n```\n\n<!-- .opensymphony/memory/issues/COE-204.md -->\n",
    );

    let output = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "public",
            "--output",
            "public-okf",
        ],
    );

    assert_success(&output, "public OKF export ignores code/comment samples");
    assert!(repo.path().join("public-okf/issues/COE-204.md").is_file());
}

#[test]
fn memory_export_okf_source_lint_failure_leaves_no_staging_dir() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    fs::create_dir_all(repo.path().join(".opensymphony/memory/issues"))
        .expect("issues dir should write");
    fs::write(
        repo.path().join(".opensymphony/memory/issues/broken.md"),
        "---\ntype: [unterminated\n---\n\n# Broken\n",
    )
    .expect("broken source concept should write");

    let output = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "private",
            "--output",
            "private-okf",
        ],
    );

    assert_failure(&output, "source lint failure before OKF export staging");
    let leaked_staging = fs::read_dir(repo.path())
        .expect("repo should list")
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".private-okf.tmp-")
        });
    assert!(
        !leaked_staging,
        "source lint failure should not leak staging dir"
    );
}

#[test]
fn memory_export_okf_public_skips_private_concepts_with_private_paths() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_public_okf_concept(repo.path(), "COE-210.md", "Safe public concept", "");
    write_private_okf_concept(
        repo.path(),
        "COE-211.md",
        "Private leaky concept",
        "Private path: .opensymphony/memory/issues/COE-211.md.\n",
    );

    let output = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "public",
            "--output",
            "public-okf",
        ],
    );

    assert_success(&output, "public OKF export skips private leaky concept");
    assert!(repo.path().join("public-okf/issues/COE-210.md").is_file());
    assert!(!repo.path().join("public-okf/issues/COE-211.md").exists());
}

#[test]
fn memory_export_okf_public_skips_malformed_private_concepts() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_public_okf_concept(repo.path(), "COE-212.md", "Public survivor", "");
    fs::write(
        repo.path().join(".opensymphony/memory/issues/COE-213.md"),
        r#"---
title: "COE-213: Private malformed concept"
opensymphony:
  visibility: private
---

# Private malformed concept
"#,
    )
    .expect("malformed private concept should write");
    fs::write(
        repo.path().join(".opensymphony/memory/issues/COE-214.md"),
        r#"---
opensymphony: [
---

# Private malformed concept with invalid YAML
"#,
    )
    .expect("invalid YAML private concept should write");

    let output = run(
        repo.path(),
        [
            "memory",
            "export-okf",
            "--visibility",
            "public",
            "--output",
            "public-okf",
        ],
    );

    assert_success(&output, "public OKF export skips malformed private concept");
    assert!(repo.path().join("public-okf/issues/COE-212.md").is_file());
    assert!(!repo.path().join("public-okf/issues/COE-213.md").exists());
    assert!(!repo.path().join("public-okf/issues/COE-214.md").exists());
}

#[test]
fn memory_import_okf_tolerates_warnings_and_preserves_unknown_fields() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_import_warning_bundle(repo.path());

    let output = run(repo.path(), ["memory", "import-okf", "incoming-okf"]);

    assert_success(&output, "OKF import with warnings");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Copied files: 1"));
    assert!(stdout.contains("Indexed records: 1"));
    let imported = fs::read_to_string(repo.path().join(".opensymphony/memory/issues/COE-500.md"))
        .expect("imported concept should read");
    assert!(imported.contains("x_unknown: keep-me"));
    assert!(imported.contains("type: surprise-concept"));
    assert!(imported.contains(".opensymphony/memory/issues/COE-500.md"));
    assert!(!repo.path().join(".opensymphony/memory/index.md").exists());
    assert!(!repo.path().join(".opensymphony/memory/log.md").exists());

    let search = run(repo.path(), ["memory", "search", "warning-friendly"]);
    assert_success(&search, "search imported OKF");
    assert!(String::from_utf8_lossy(&search.stdout).contains("COE-500"));

    let duplicate = run(repo.path(), ["memory", "import-okf", "incoming-okf"]);
    assert_failure(&duplicate, "duplicate OKF import");
    let stderr = String::from_utf8_lossy(&duplicate.stderr);
    assert!(stderr.contains("already exists"));
    assert!(stderr.contains("--force"));

    let forced = run(
        repo.path(),
        ["memory", "import-okf", "incoming-okf", "--force"],
    );
    assert_success(&forced, "forced OKF import");
}

#[test]
fn memory_import_okf_rejects_overlapping_source_and_target() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_import_warning_bundle(repo.path());
    copy_dir_recursive(
        &repo.path().join("incoming-okf"),
        &repo.path().join(".opensymphony/memory/incoming-okf"),
    );

    let output = run(
        repo.path(),
        ["memory", "import-okf", ".opensymphony/memory/incoming-okf"],
    );

    assert_failure(&output, "overlapping OKF import source");
    assert!(String::from_utf8_lossy(&output.stderr).contains("must not overlap"));
}

#[cfg(unix)]
#[test]
fn memory_import_okf_force_rejects_target_symlink() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_import_warning_bundle(repo.path());
    fs::create_dir_all(repo.path().join(".opensymphony/memory/issues"))
        .expect("target issues dir should write");
    let outside_target = repo.path().join("outside-target.md");
    std::os::unix::fs::symlink(
        &outside_target,
        repo.path().join(".opensymphony/memory/issues/COE-500.md"),
    )
    .expect("target symlink should write");

    let output = run(
        repo.path(),
        ["memory", "import-okf", "incoming-okf", "--force"],
    );

    assert_failure(&output, "forced OKF import should reject target symlink");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("is a symlink"));
    assert!(
        !outside_target.exists(),
        "force import must not follow symlink outside memory root"
    );
}

#[test]
fn memory_import_okf_preflights_existing_target_lint_errors() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_import_warning_bundle(repo.path());
    fs::create_dir_all(repo.path().join(".opensymphony/memory/issues"))
        .expect("target issues dir should write");
    fs::write(
        repo.path().join(".opensymphony/memory/issues/BAD.md"),
        r#"---
title: "Existing malformed target concept"
---

# Existing malformed target concept
"#,
    )
    .expect("malformed target concept should write");

    let output = run(repo.path(), ["memory", "import-okf", "incoming-okf"]);

    assert_failure(&output, "OKF import should preflight target lint");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("OKF import target"));
    assert!(stderr.contains("BAD.md"));
    assert!(
        !repo
            .path()
            .join(".opensymphony/memory/issues/COE-500.md")
            .exists(),
        "target lint failure must happen before copying imported files"
    );
}

#[test]
fn memory_import_okf_preflight_failure_leaves_no_partial_copy() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_import_warning_bundle(repo.path());
    fs::create_dir_all(repo.path().join("incoming-okf/issues/nested"))
        .expect("nested source dir should write");
    fs::write(
        repo.path().join("incoming-okf/issues/nested/COE-501.md"),
        r#"---
type: issue-capsule
title: "COE-501: Nested import"
opensymphony:
  visibility: private
---

# COE-501: Nested import
"#,
    )
    .expect("nested import fixture should write");
    fs::create_dir_all(repo.path().join(".opensymphony/memory/issues"))
        .expect("target issues dir should write");
    fs::write(
        repo.path().join(".opensymphony/memory/issues/nested"),
        "blocking file",
    )
    .expect("blocking target should write");

    let output = run(repo.path(), ["memory", "import-okf", "incoming-okf"]);

    assert_failure(&output, "preflight OKF import failure");
    assert!(String::from_utf8_lossy(&output.stderr).contains("blocks OKF import"));
    assert!(
        !repo
            .path()
            .join(".opensymphony/memory/issues/COE-500.md")
            .exists(),
        "preflight failure should not copy earlier files"
    );
}

#[cfg(unix)]
#[test]
fn memory_import_okf_mid_copy_failure_documents_partial_state() {
    use std::os::unix::fs::PermissionsExt;

    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    write_import_warning_bundle(repo.path());
    fs::create_dir_all(repo.path().join("incoming-okf/readonly"))
        .expect("readonly source dir should write");
    fs::write(
        repo.path().join("incoming-okf/readonly/COE-501.md"),
        r#"---
type: issue-capsule
title: "COE-501: Mid-copy import"
opensymphony:
  visibility: private
---

# COE-501: Mid-copy import
"#,
    )
    .expect("mid-copy fixture should write");
    let readonly_target = repo.path().join(".opensymphony/memory/readonly");
    fs::create_dir_all(&readonly_target).expect("readonly target dir should write");
    fs::set_permissions(&readonly_target, fs::Permissions::from_mode(0o555))
        .expect("readonly target permissions should set");

    let output = run(repo.path(), ["memory", "import-okf", "incoming-okf"]);

    fs::set_permissions(&readonly_target, fs::Permissions::from_mode(0o755))
        .expect("readonly target permissions should restore");
    assert_failure(&output, "mid-copy OKF import failure");
    assert!(
        repo.path()
            .join(".opensymphony/memory/issues/COE-500.md")
            .exists(),
        "post-preflight copy failure documents the current partial-update behavior"
    );
    assert!(
        !repo
            .path()
            .join(".opensymphony/memory/readonly/COE-501.md")
            .exists()
    );
}

#[test]
fn memory_import_okf_reports_malformed_concept_paths() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    fs::create_dir_all(repo.path().join("incoming-okf/issues")).expect("bundle dir should write");
    fs::write(
        repo.path().join("incoming-okf/issues/broken.md"),
        "---\ntype: [unterminated\n---\n\n# Broken\n",
    )
    .expect("broken fixture should write");

    let output = run(repo.path(), ["memory", "import-okf", "incoming-okf"]);

    assert_failure(&output, "malformed OKF import");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("incoming-okf/issues/broken.md"));
    assert!(stderr.contains("frontmatter is not parseable YAML"));
}

#[test]
fn memory_init_creates_private_config_and_gitignore_policy() {
    let repo = TempDir::new().expect("temp repo should exist");
    fs::create_dir_all(repo.path().join("docs/tasks")).expect("tasks dir should write");
    fs::write(
        repo.path().join("docs/tasks/task.md"),
        "---\narea: agent-runtime\n---\n# Task\n",
    )
    .expect("task should write");
    fs::write(
        repo.path().join("docs/agent-runtime.md"),
        "# Agent Runtime\n",
    )
    .expect("doc should write");
    fs::write(repo.path().join(".gitignore"), ".opensymphony*\n").expect("gitignore should write");

    let output = run(repo.path(), ["memory", "init"]);
    assert_success(&output, "memory init");

    let config_path = repo.path().join(".opensymphony/memory/memory.yaml");
    let config = fs::read_to_string(&config_path).expect("memory config should exist");
    assert!(config.contains("agent-runtime:"));
    assert!(config.contains("docs_target: docs/agent-runtime.md"));
    assert!(config.contains("status: stable"));
    assert!(config.contains("confidence: 85"));
    assert!(
        !repo
            .path()
            .join(".opensymphony/memory/memory.lbug")
            .exists()
    );

    let gitignore =
        fs::read_to_string(repo.path().join(".gitignore")).expect("gitignore should be readable");
    assert!(gitignore.contains("!.opensymphony/memory/memory.yaml"));
    assert!(gitignore.contains(".opensymphony/memory/*"));

    let duplicate = run(repo.path(), ["memory", "init"]);
    assert_failure(&duplicate, "memory init duplicate");
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("already exists"));

    let forced = run(repo.path(), ["memory", "init", "--force"]);
    assert_success(&forced, "memory init force");
}

#[test]
fn memory_init_dry_run_does_not_write_files() {
    let repo = TempDir::new().expect("temp repo should exist");

    let output = run(repo.path(), ["memory", "init", "--dry-run"]);
    assert_success(&output, "memory init dry-run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Proposed config"));
    assert!(stdout.contains("areas:"));
    assert!(!stdout.contains("general:"));
    assert!(
        !repo
            .path()
            .join(".opensymphony/memory/memory.yaml")
            .exists()
    );
    assert!(!repo.path().join(".gitignore").exists());
}

#[test]
fn memory_context_can_include_code_intelligence_without_a_separate_cli_command() {
    let repo = TempDir::new().expect("temp repo should exist");
    fs::create_dir_all(repo.path().join("src")).expect("src dir should write");
    fs::write(
        repo.path().join("src/lib.rs"),
        "pub fn answer() -> u8 { 42 }\n",
    )
    .expect("source file should write");

    let output = run(
        repo.path(),
        [
            "memory",
            "context",
            "--issue",
            "COE-999",
            "--paths",
            "src/lib.rs",
            "--include-code-intel",
        ],
    );

    assert_success(&output, "context with code intelligence");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("# Memory Context: COE-999"));
    assert!(stdout.contains("## Code Intelligence"));
    assert!(stdout.contains("ast-summary: src/lib.rs"));
    assert!(stdout.contains("ast-symbols: Symbols in src/lib.rs"));
    assert!(stdout.contains("function `answer`"));
    assert!(stdout.contains("fallback: CodebaseAnalyzer not used"));

    let help = run(repo.path(), ["memory", "--help"]);
    assert_success(&help, "memory help");
    assert!(
        !String::from_utf8_lossy(&help.stdout).contains("code-context"),
        "memory help should keep context as the agent-facing command"
    );
}

#[test]
fn memory_context_code_intelligence_falls_back_for_unsupported_files() {
    let repo = TempDir::new().expect("temp repo should exist");
    fs::write(repo.path().join("notes.txt"), "Example\n").expect("notes should write");

    let output = run(
        repo.path(),
        [
            "memory",
            "context",
            "--issue",
            "COE-999",
            "--paths",
            "notes.txt",
            "--include-code-intel",
        ],
    );

    assert_success(&output, "unsupported code intelligence fallback");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Repository summary"));
    assert!(stdout.contains("fallback: CodebaseAnalyzer used"));
    assert!(stdout.contains("notes.txt has unsupported language"));
}

#[test]
fn memory_context_code_intelligence_falls_back_without_paths() {
    let repo = TempDir::new().expect("temp repo should exist");
    fs::create_dir_all(repo.path().join("src")).expect("src dir should write");
    fs::write(
        repo.path().join("src/lib.rs"),
        "pub fn answer() -> u8 { 42 }\n",
    )
    .expect("source file should write");

    let output = run(
        repo.path(),
        [
            "memory",
            "context",
            "--issue",
            "COE-999",
            "--include-code-intel",
        ],
    );

    assert_success(&output, "empty path code intelligence fallback");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Repository summary"));
    assert!(stdout.contains("no requested paths; repository summary fallback used"));
}

#[test]
fn memory_context_code_intelligence_mixes_ast_and_fallback_paths() {
    let repo = TempDir::new().expect("temp repo should exist");
    fs::create_dir_all(repo.path().join("src")).expect("src dir should write");
    fs::write(
        repo.path().join("src/lib.rs"),
        "pub fn answer() -> u8 { 42 }\n",
    )
    .expect("source file should write");
    fs::write(repo.path().join("notes.txt"), "Example\n").expect("notes should write");

    let output = run(
        repo.path(),
        [
            "memory",
            "context",
            "--issue",
            "COE-999",
            "--paths",
            "src/lib.rs,notes.txt",
            "--include-code-intel",
        ],
    );

    assert_success(&output, "mixed code intelligence fallback");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("ast-summary: src/lib.rs"));
    assert!(stdout.contains("function `answer`"));
    assert!(stdout.contains("Repository summary"));
    assert!(stdout.contains("notes.txt has unsupported language"));
}

#[test]
fn memory_context_code_intelligence_rejects_outside_paths() {
    let repo = TempDir::new().expect("temp repo should exist");
    let outside = TempDir::new().expect("outside repo should exist");
    let outside_file = outside.path().join("lib.rs");
    fs::write(&outside_file, "pub fn outside() {}\n").expect("outside file should write");

    let output = run(
        repo.path(),
        [
            "memory",
            "context",
            "--issue",
            "COE-999",
            "--paths",
            outside_file.to_str().expect("outside path"),
            "--include-code-intel",
        ],
    );

    assert_failure(&output, "outside code intelligence path");
    assert!(String::from_utf8_lossy(&output.stderr).contains("outside the repository root"));
}

#[test]
fn memory_read_commands_use_mcp_endpoint_when_configured() {
    let repo = TempDir::new().expect("temp repo should exist");
    let server = TinyGraphqlServer::start([
        r#"{"jsonrpc":"2.0","id":"opensymphony-cli","result":{"content":[{"type":"text","text":"remote brief"}]}}"#,
    ]);

    let output = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args(["memory", "brief", "COE-123"])
        .current_dir(repo.path())
        .env("OPENSYMPHONY_MEMORY_ENDPOINT", &server.base_url)
        .output()
        .expect("command should run");

    assert_success(&output, "remote memory brief");
    assert!(String::from_utf8_lossy(&output.stdout).contains("remote brief"));
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].contains("\"method\":\"tools/call\""));
    assert!(requests[0].contains("\"name\":\"memory.brief\""));
    assert!(requests[0].contains("\"issue\":\"COE-123\""));
}

#[test]
fn memory_read_commands_forward_worker_scope_to_mcp_endpoint() {
    let repo = TempDir::new().expect("temp repo should exist");
    let server = TinyGraphqlServer::start([
        r#"{"jsonrpc":"2.0","id":"opensymphony-cli","result":{"results":[]}}"#,
    ]);

    let output = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args(["memory", "search", "shared"])
        .current_dir(repo.path())
        .env("OPENSYMPHONY_MEMORY_ENDPOINT", &server.base_url)
        .env("OPENSYMPHONY_MEMORY_PROJECT", "project-alpha")
        .env("OPENSYMPHONY_MEMORY_EXECUTION_REPO", "services/api")
        .env("OPENSYMPHONY_MEMORY_TOKEN", "worker-grant")
        .output()
        .expect("command should run");

    assert_success(&output, "remote memory search");
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].contains("\"name\":\"memory.search\""));
    assert!(requests[0].contains("\"query\":\"shared\""));
    assert!(requests[0].contains("\"project\":\"project-alpha\""));
    assert!(requests[0].contains("\"repo\":\"services/api\""));
}

#[test]
fn memory_admin_commands_can_use_mcp_endpoint() {
    let repo = TempDir::new().expect("temp repo should exist");
    let server = TinyGraphqlServer::start([
        r#"{"jsonrpc":"2.0","id":"opensymphony-cli","result":{"findingCount":0,"findings":[]}}"#,
        r#"{"jsonrpc":"2.0","id":"opensymphony-cli","result":{"findingCount":0,"findings":[]}}"#,
        r#"{"jsonrpc":"2.0","id":"opensymphony-cli","result":{"outputPath":"public-okf","visibility":"public","copiedFiles":["issues/COE-123.md"],"skippedPrivateFiles":[],"findingCount":0}}"#,
        r#"{"jsonrpc":"2.0","id":"opensymphony-cli","result":{"sourcePath":"incoming-okf","targetPath":".opensymphony/memory","copiedFiles":["issues/COE-500.md"],"findingCount":0,"reindex":{"issueCount":1,"warningCount":0,"indexPath":".opensymphony/memory/memory.lbug","markdownIndexes":[]}}}"#,
    ]);

    let output = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args(["memory", "lint", "--public-docs"])
        .current_dir(repo.path())
        .env("OPENSYMPHONY_MEMORY_ENDPOINT", &server.base_url)
        .env("OPENSYMPHONY_MEMORY_ADMIN_TOKEN", "admin-token")
        .output()
        .expect("command should run");

    assert_success(&output, "remote memory lint");
    let okf_output = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args(["memory", "lint", "--okf", "fixtures/okf-migration"])
        .current_dir(repo.path())
        .env("OPENSYMPHONY_MEMORY_ENDPOINT", &server.base_url)
        .env("OPENSYMPHONY_MEMORY_ADMIN_TOKEN", "admin-token")
        .output()
        .expect("command should run");

    assert_success(&okf_output, "remote okf memory lint");
    let export_output = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args([
            "memory",
            "export-okf",
            "--visibility",
            "public",
            "--output",
            "public-okf",
        ])
        .current_dir(repo.path())
        .env("OPENSYMPHONY_MEMORY_ENDPOINT", &server.base_url)
        .env("OPENSYMPHONY_MEMORY_ADMIN_TOKEN", "admin-token")
        .output()
        .expect("command should run");

    assert_success(&export_output, "remote okf memory export");
    let import_output = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args(["memory", "import-okf", "incoming-okf", "--force"])
        .current_dir(repo.path())
        .env("OPENSYMPHONY_MEMORY_ENDPOINT", &server.base_url)
        .env("OPENSYMPHONY_MEMORY_ADMIN_TOKEN", "admin-token")
        .output()
        .expect("command should run");

    assert_success(&import_output, "remote okf memory import");
    let requests = server.requests();
    assert_eq!(requests.len(), 4);
    assert!(requests[0].contains("\"name\":\"memory.lint\""));
    assert!(requests[0].contains("\"publicDocs\":true"));
    assert!(requests[1].contains("\"name\":\"memory.lint\""));
    assert!(requests[1].contains("\"okf\":true"));
    assert!(requests[1].contains("\"bundleRoot\":\"fixtures/okf-migration\""));
    assert!(requests[2].contains("\"name\":\"memory.export_okf\""));
    assert!(requests[2].contains("\"visibility\":\"public\""));
    assert!(requests[2].contains("\"output\":\"public-okf\""));
    assert!(requests[3].contains("\"name\":\"memory.import_okf\""));
    assert!(requests[3].contains("\"bundleRoot\":\"incoming-okf\""));
    assert!(requests[3].contains("\"force\":true"));
}

#[test]
fn memory_lint_okf_reports_fixture_diagnostics() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let fixture = repo.path().join("fixtures/okf-migration");
    copy_dir_recursive(&okf_fixture("okf-migration"), &fixture);
    let output = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args(["memory", "lint", "--okf", "fixtures/okf-migration"])
        .current_dir(repo.path())
        .output()
        .expect("command should run");

    assert_success(&output, "okf lint fixture");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("[error]"));
    assert!(stdout.contains("frontmatter lacks non-empty `type`"));
    assert!(stdout.contains("reserved log.md must use ISO date headings"));
    assert!(stdout.contains("private export leak"));
    assert!(stdout.contains("[warn]"));
    assert!(stdout.contains("missing recommended field(s)"));
    assert!(stdout.contains("broken Markdown link"));
    assert!(stdout.contains("wiki-only link"));
    assert!(stdout.contains("missing generated index.md"));
    assert!(stdout.contains("citation section missing"));
    assert!(stdout.contains("[info]"));
    assert!(stdout.contains("legacy field(s) retained"));
}

#[test]
fn memory_search_defaults_cross_repo_and_repo_filters_by_changed_paths() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    fs::write(repo.path().join("source.yaml"), multi_repo_source())
        .expect("source evidence should write");

    assert_success(
        &run(
            repo.path(),
            [
                "memory",
                "import",
                "--issues",
                "COE-201,COE-202",
                "--source-file",
                "source.yaml",
            ],
        ),
        "capture multi-repo fixture",
    );

    let cross_repo = run(repo.path(), ["memory", "search", "shared"]);
    assert_success(&cross_repo, "cross-repo search");
    let stdout = String::from_utf8_lossy(&cross_repo.stdout);
    assert!(stdout.contains("COE-201"));
    assert!(stdout.contains("COE-202"));

    let api_only = run(
        repo.path(),
        ["memory", "search", "--repo", "services/api", "shared"],
    );
    assert_success(&api_only, "repo-scoped search");
    let stdout = String::from_utf8_lossy(&api_only.stdout);
    assert!(stdout.contains("COE-201"));
    assert!(!stdout.contains("COE-202"));
}

#[test]
fn memory_docs_applies_repo_scope_before_returning_area_doc() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    fs::write(repo.path().join("source.yaml"), multi_repo_source())
        .expect("source evidence should write");
    assert_success(
        &run(
            repo.path(),
            [
                "memory",
                "import",
                "--issues",
                "COE-201,COE-202",
                "--source-file",
                "source.yaml",
            ],
        ),
        "capture multi-repo fixture",
    );
    assert_success(
        &run(
            repo.path(),
            ["memory", "sync-docs", "--area", "openhands-runtime"],
        ),
        "sync scoped docs",
    );

    let api_docs = run(
        repo.path(),
        [
            "memory",
            "docs",
            "--area",
            "openhands-runtime",
            "--repo",
            "services/api",
        ],
    );
    assert_success(&api_docs, "docs with matching repo scope");
    assert!(String::from_utf8_lossy(&api_docs.stdout).contains("# OpenHands Runtime"));

    let mobile_docs = run(
        repo.path(),
        [
            "memory",
            "docs",
            "--area",
            "openhands-runtime",
            "--repo",
            "services/mobile",
        ],
    );
    assert_failure(&mobile_docs, "docs with non-matching repo scope");
    assert!(
        String::from_utf8_lossy(&mobile_docs.stderr)
            .contains("no captured memory for area `openhands-runtime`")
    );

    let project_docs = run(
        repo.path(),
        [
            "memory",
            "docs",
            "--area",
            "openhands-runtime",
            "--project",
            "unmatched-project",
        ],
    );
    assert_failure(&project_docs, "docs with non-matching project scope");
}

#[test]
fn sync_docs_requires_configured_area_mapping() {
    let repo = TempDir::new().expect("temp repo should exist");
    fs::write(repo.path().join("source.yaml"), candidate_only_source())
        .expect("source evidence should write");
    assert_success(
        &run(
            repo.path(),
            [
                "memory",
                "import",
                "COE-123",
                "--source-file",
                "source.yaml",
            ],
        ),
        "capture without config",
    );

    let output = run(repo.path(), ["memory", "sync-docs"]);
    assert_success(&output, "sync-docs without stable mappings");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("candidate or unmapped docs areas"));
    assert!(stdout.contains("confidence improves"));
    assert!(!repo.path().join("docs/readme-md.md").exists());
}

#[test]
fn sync_docs_writes_only_configured_areas_and_dry_run_writes_nothing() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_general_memory_config(repo.path());
    fs::write(repo.path().join("source.yaml"), noisy_file_source())
        .expect("source evidence should write");
    assert_success(
        &run(
            repo.path(),
            [
                "memory",
                "import",
                "COE-123",
                "--source-file",
                "source.yaml",
            ],
        ),
        "capture noisy file source",
    );

    let dry_run = run(repo.path(), ["memory", "sync-docs", "--dry-run"]);
    assert_success(&dry_run, "sync-docs dry-run");
    assert!(
        !repo.path().join("docs/general.md").exists(),
        "dry run should not write docs"
    );

    let write = run(repo.path(), ["memory", "sync-docs"]);
    assert_success(&write, "sync-docs write");
    assert!(repo.path().join("docs/general.md").is_file());
    for bad_path in ["docs/readme-md.md", "docs/cargo.md", "docs/cargo-lock.md"] {
        assert!(
            !repo.path().join(bad_path).exists(),
            "{bad_path} should not be generated from changed filenames"
        );
    }
}

#[test]
fn memory_import_reports_missing_source_file() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());

    let output = run(
        repo.path(),
        [
            "memory",
            "import",
            "COE-123",
            "--source-file",
            "missing.yaml",
            "--dry-run",
        ],
    );

    assert_failure(&output, "missing source file");
    assert!(String::from_utf8_lossy(&output.stderr).contains("failed to read"));
}

#[test]
fn memory_import_force_overwrites_non_generated_capsule() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_fixture(repo.path());
    let issue_dir = repo.path().join(".opensymphony/memory/issues");
    fs::create_dir_all(&issue_dir).expect("issue dir should write");
    fs::write(issue_dir.join("COE-123.md"), "operator note").expect("capsule should write");

    let blocked = run(
        repo.path(),
        [
            "memory",
            "import",
            "COE-123",
            "--source-file",
            "source.yaml",
        ],
    );
    assert_failure(&blocked, "capture without force");
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("does not look generated"));

    let forced = run(
        repo.path(),
        [
            "memory",
            "import",
            "COE-123",
            "--source-file",
            "source.yaml",
            "--force",
        ],
    );
    assert_success(&forced, "capture with force");
    let capsule =
        fs::read_to_string(issue_dir.join("COE-123.md")).expect("capsule should be readable");
    assert!(capsule.contains("BEGIN OPENSYMPHONY MANAGED ISSUE CAPSULE"));
}

#[test]
fn memory_lint_related_paths_and_from_memory_archive_cover_private_doc_links() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_fixture(repo.path());
    assert_success(
        &run(
            repo.path(),
            [
                "memory",
                "import",
                "COE-123",
                "--source-file",
                "source.yaml",
            ],
        ),
        "capture write",
    );

    fs::write(
        repo.path().join("docs/openhands-runtime.md"),
        "See .opensymphony/memory/issues/COE-123.md for private details.",
    )
    .expect("docs target should write");

    let lint = run(repo.path(), ["memory", "lint", "--public-docs"]);
    assert_success(&lint, "lint private links");
    assert!(
        String::from_utf8_lossy(&lint.stdout).contains("public docs contain a private memory path")
    );

    let related = run(
        repo.path(),
        [
            "memory",
            "related",
            "--paths",
            "crates/opensymphony-openhands/src/client.rs",
        ],
    );
    assert_success(&related, "related by paths");
    assert!(String::from_utf8_lossy(&related.stdout).contains("COE-123"));

    let archive = run(
        repo.path(),
        [
            "linear",
            "archive",
            "--from-memory",
            "--state",
            "captured",
            "--dry-run",
        ],
    );
    assert_success(&archive, "archive from memory captured");
    let stdout = String::from_utf8_lossy(&archive.stdout);
    assert!(stdout.contains("COE-123"));
    assert!(stdout.contains("eligible"));
}

#[test]
fn memory_import_generates_date_grouped_log_newest_first() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    fs::write(repo.path().join("source.yaml"), sample_two_issue_source())
        .expect("source evidence should write");

    assert_success(
        &run(
            repo.path(),
            [
                "memory",
                "import",
                "--issues",
                "COE-123,COE-124",
                "--source-file",
                "source.yaml",
            ],
        ),
        "capture two dated issues",
    );

    let log = fs::read_to_string(repo.path().join(".opensymphony/memory/indexes/log.md"))
        .expect("log should be readable");
    assert!(log.contains("## 2026-06-14"));
    assert!(log.contains("## 2026-06-13"));
    assert!(
        log.find("## 2026-06-14").expect("newer heading")
            < log.find("## 2026-06-13").expect("older heading")
    );
}

#[test]
fn memory_capture_discovers_github_by_default_and_reports_missing_gh() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_response("COE-123", "WebSocket reconnect recovery"),
        linear_empty_comments("issue-COE-123"),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let output = run_with_path(
        repo.path(),
        ["memory", "capture", "COE-123", "--dry-run"],
        "",
    );

    assert_failure(&output, "discover github without gh");
    assert!(String::from_utf8_lossy(&output.stderr).contains("gh CLI was not found"));
}

#[test]
fn memory_capture_can_skip_github_discovery() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_response("COE-123", "WebSocket reconnect recovery"),
        linear_empty_comments("issue-COE-123"),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let output = run_with_path(
        repo.path(),
        ["memory", "capture", "COE-123", "--no-github", "--dry-run"],
        "",
    );

    assert_success(&output, "capture without github discovery");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("GitHub PRs: none"));
    assert!(stdout.contains("no GitHub PR source was matched"));
}

#[test]
fn memory_capture_finds_branch_only_pr_after_empty_search() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_response("COE-123", "WebSocket reconnect recovery"),
        linear_empty_comments("issue-COE-123"),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let bin_dir = repo.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir should write");
    write_executable(
        bin_dir.join("gh"),
        r#"#!/bin/sh
case "$*" in
  "pr list --state all --search COE-123 "*) echo '[]' ;;
  "pr list --state all --limit 100 "*) echo '[{"number":456,"headRefName":"feat/coe-123-recovery"},{"number":457,"headRefName":"feat/coe-1234-other"},{"number":458,"headRefName":"feat/xcoe-123"}]' ;;
  "pr view 456 "*) echo '{"files":[],"commits":[],"reviews":[],"statusCheckRollup":[]}' ;;
  *) exit 1 ;;
esac
"#,
    );
    let output = run_with_path(
        repo.path(),
        ["memory", "capture", "COE-123", "--dry-run"],
        bin_dir.to_str().expect("bin path"),
    );
    assert_success(&output, "branch discovery");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.lines().any(|line| line.trim() == "GitHub PRs: #456"),
        "{stdout}"
    );
    assert!(!stdout.contains("Warnings:"), "{stdout}");
}

#[test]
fn memory_capture_discovers_matching_github_prs_by_default() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_response("COE-123", "WebSocket reconnect recovery"),
        linear_empty_comments("issue-COE-123"),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let bin_dir = repo.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir should write");
    let gh_log = repo.path().join("gh.log");
    write_fake_gh_discovery(bin_dir.join("gh"), &gh_log);

    let output = run_with_path(
        repo.path(),
        ["memory", "capture", "COE-123", "--dry-run"],
        bin_dir.to_str().expect("bin path should be utf-8"),
    );

    assert_success(&output, "capture with github discovery");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("GitHub PRs: #456"));
    assert!(
        fs::read_to_string(gh_log)
            .expect("gh log should be readable")
            .contains("pr list")
    );
}

#[test]
fn memory_capture_reports_github_enrichment_warnings() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_response("COE-123", "WebSocket reconnect recovery"),
        linear_empty_comments("issue-COE-123"),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let bin_dir = repo.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir should write");
    write_fake_gh_enrichment_failure(bin_dir.join("gh"));

    let output = run_with_path(
        repo.path(),
        ["memory", "capture", "COE-123", "--dry-run"],
        bin_dir.to_str().expect("bin path should be utf-8"),
    );

    assert_success(&output, "capture with partial github evidence");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("GitHub PRs: #456"));
    assert!(stdout.contains("GitHub PR enrichment for PR #456 failed"));
}

#[test]
fn memory_capture_expands_linear_children_and_links_graph() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_with_children_response("COE-123", "Parent capability", ["COE-124"]),
        linear_child_issue_response("COE-124", "Child implementation", "COE-123"),
        linear_empty_comments("issue-COE-123"),
        linear_empty_comments("issue-COE-124"),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let output = run(repo.path(), ["memory", "capture", "COE-123", "--no-github"]);

    assert_success(&output, "capture parent and child");
    assert!(String::from_utf8_lossy(&output.stdout).contains("Wrote 2 capsule(s)."));
    let parent = fs::read_to_string(repo.path().join(".opensymphony/memory/issues/COE-123.md"))
        .expect("parent capsule should be readable");
    let child = fs::read_to_string(repo.path().join(".opensymphony/memory/issues/COE-124.md"))
        .expect("child capsule should be readable");
    assert!(parent.contains("[[COE-124|COE-124: Child implementation]]"));
    assert!(child.contains("[[COE-123|COE-123: Parent capability]]"));
    assert!(
        parent.contains(
            "[[milestones/m3-symphony-orchestration-core|M3: Symphony orchestration core]]"
        )
    );
    assert!(
        repo.path()
            .join(".opensymphony/memory/milestones/m3-symphony-orchestration-core.md")
            .is_file()
    );
    assert_eq!(server.requests().len(), 4);
}

#[test]
fn linear_archive_live_capture_archives_expanded_children() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_with_children_response("COE-123", "Parent capability", ["COE-124"]),
        linear_child_issue_response("COE-124", "Child implementation", "COE-123"),
        linear_empty_comments("issue-COE-123"),
        linear_empty_comments("issue-COE-124"),
        r#"{"data":{"issueArchive":{"success":true}}}"#.to_string(),
        r#"{"data":{"issueArchive":{"success":true}}}"#.to_string(),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let archive = run(
        repo.path(),
        [
            "linear",
            "archive",
            "--issues",
            "COE-123",
            "--no-github",
            "--force",
        ],
    );

    assert_success(&archive, "archive parent and expanded child");
    let stdout = String::from_utf8_lossy(&archive.stdout);
    assert!(stdout.contains("Wrote 2 capsule(s)."));
    assert!(stdout.contains("Archived 2 Linear issue(s)."));
    assert_eq!(archive_status(repo.path(), "COE-123"), "archived");
    assert_eq!(archive_status(repo.path(), "COE-124"), "archived");
    let requests = server.requests();
    assert_eq!(requests.len(), 6);
    assert!(requests[4].contains("\"id\":\"COE-124\""));
    assert!(requests[5].contains("\"id\":\"COE-123\""));
}

#[test]
fn linear_archive_with_explicit_issues_captures_before_archiving() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_response("COE-123", "WebSocket reconnect recovery"),
        linear_empty_comments("issue-COE-123"),
        r#"{"data":{"issueArchive":{"success":true}}}"#.to_string(),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let bin_dir = repo.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir should write");
    let gh_log = repo.path().join("gh.log");
    write_fake_gh_discovery(bin_dir.join("gh"), &gh_log);

    let archive = run_with_path(
        repo.path(),
        ["linear", "archive", "--issues", "COE-123"],
        bin_dir.to_str().expect("bin path should be utf-8"),
    );

    assert_success(&archive, "archive with live capture");
    assert!(String::from_utf8_lossy(&archive.stdout).contains("Wrote 1 capsule(s)."));
    assert_eq!(archive_status(repo.path(), "COE-123"), "archived");
    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    assert!(requests[2].contains("\"id\":\"COE-123\""));
}

#[test]
fn linear_archive_does_not_block_when_no_github_pr_matches() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_response("COE-123", "WebSocket reconnect recovery"),
        linear_empty_comments("issue-COE-123"),
        r#"{"data":{"issueArchive":{"success":true}}}"#.to_string(),
    ]);
    write_workflow(repo.path(), &server.base_url);

    let bin_dir = repo.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir should write");
    write_fake_gh_no_matches(bin_dir.join("gh"));

    let archive = run_with_path(
        repo.path(),
        ["linear", "archive", "--issues", "COE-123"],
        bin_dir.to_str().expect("bin path should be utf-8"),
    );

    assert_success(&archive, "archive without matched GitHub PR");
    let stdout = String::from_utf8_lossy(&archive.stdout);
    assert!(stdout.contains("no GitHub PR source was matched"));
    assert!(!stdout.contains("Linear Archive Dry Run"));
    assert!(stdout.contains("Archived 1 Linear issue(s)."));
    assert_eq!(archive_status(repo.path(), "COE-123"), "archived");
    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    assert!(requests[2].contains("\"id\":\"COE-123\""));
}

#[test]
fn archive_from_memory_does_not_block_when_only_warning_is_no_github_pr() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    let server = TinyGraphqlServer::start([
        linear_issue_response("COE-123", "WebSocket reconnect recovery"),
        linear_empty_comments("issue-COE-123"),
        r#"{"data":{"issueArchive":{"success":true}}}"#.to_string(),
    ]);
    write_workflow(repo.path(), &server.base_url);

    assert_success(
        &run(repo.path(), ["memory", "capture", "COE-123", "--no-github"]),
        "capture without matched GitHub PR",
    );
    let archive = run(repo.path(), ["linear", "archive", "--from-memory"]);

    assert_success(&archive, "archive from memory without matched GitHub PR");
    assert!(String::from_utf8_lossy(&archive.stdout).contains("Archived 1 Linear issue(s)."));
    assert_eq!(archive_status(repo.path(), "COE-123"), "archived");
}

#[test]
fn linear_archive_write_marks_successes_before_reporting_partial_failure() {
    let repo = TempDir::new().expect("temp repo should exist");
    write_memory_config(repo.path());
    fs::write(repo.path().join("source.yaml"), sample_two_issue_source())
        .expect("source evidence should write");
    assert_success(
        &run(
            repo.path(),
            [
                "memory",
                "import",
                "--issues",
                "COE-123,COE-124",
                "--source-file",
                "source.yaml",
            ],
        ),
        "capture two issues",
    );

    let server = TinyGraphqlServer::start([
        r#"{"data":{"issueArchive":{"success":true}}}"#,
        r#"{"data":{"issueArchive":{"success":false}}}"#,
    ]);
    write_workflow(repo.path(), &server.base_url);

    let archive = run(
        repo.path(),
        ["linear", "archive", "--from-memory", "--state", "captured"],
    );

    assert_failure(&archive, "partial archive failure");
    assert!(String::from_utf8_lossy(&archive.stdout).contains("Archived 1 Linear issue(s)."));
    assert!(String::from_utf8_lossy(&archive.stderr).contains("failed to archive COE-124"));
    assert_eq!(
        archive_status(repo.path(), "COE-123"),
        "archived",
        "successful mutation should be recorded locally",
    );
    assert_eq!(
        archive_status(repo.path(), "COE-124"),
        "not_archived",
        "failed mutation should remain eligible for retry",
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].contains("\"id\":\"COE-123\""));
    assert!(requests[1].contains("\"id\":\"COE-124\""));
}

fn run<const N: usize>(repo: &std::path::Path, args: [&str; N]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args(args)
        .current_dir(repo)
        .output()
        .expect("command should run")
}

fn run_with_path<const N: usize>(
    repo: &std::path::Path,
    args: [&str; N],
    path: &str,
) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_opensymphony"))
        .args(args)
        .current_dir(repo)
        .env("PATH", path)
        .output()
        .expect("command should run")
}

fn assert_success(output: &std::process::Output, label: &str) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{label} should succeed: stdout={stdout}, stderr={stderr}",
    );
}

fn assert_failure(output: &std::process::Output, label: &str) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "{label} should fail: stdout={stdout}, stderr={stderr}",
    );
}

fn write_memory_fixture(repo: &std::path::Path) {
    write_memory_config(repo);
    fs::write(repo.join("source.yaml"), sample_source()).expect("source evidence should write");
}

fn okf_fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates/opensymphony-memory/tests/fixtures")
        .join(name)
}

fn copy_dir_recursive(source: &std::path::Path, destination: &std::path::Path) {
    fs::create_dir_all(destination).expect("destination directory should be created");
    for entry in fs::read_dir(source).expect("source directory should be readable") {
        let entry = entry.expect("source entry should be readable");
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        if entry
            .file_type()
            .expect("source entry type should be readable")
            .is_dir()
        {
            copy_dir_recursive(&source_path, &destination_path);
        } else {
            fs::copy(&source_path, &destination_path).expect("fixture file should copy");
        }
    }
}

fn write_memory_config(repo: &std::path::Path) {
    fs::create_dir_all(repo.join("docs")).expect("docs dir should write");
    fs::write(
        repo.join("opensymphony-memory.yaml"),
        r#"
areas:
  openhands-runtime:
    title: OpenHands Runtime
    docs_target: docs/openhands-runtime.md
    status: stable
    confidence: 90
    aliases:
      - runtime
      - OpenHands Runtime
    source_refs:
      linear_labels:
        - runtime
"#,
    )
    .expect("memory config should write");
}

fn write_okf_reindex_fixture(repo: &std::path::Path) {
    write_memory_config(repo);
    fs::write(
        repo.join("docs/openhands-runtime.md"),
        "# OpenHands Runtime\n\nRuntime docs from OKF.\n",
    )
    .expect("docs should write");
    copy_dir_recursive(
        &okf_fixture("okf-reindex"),
        &repo.join(".opensymphony/memory"),
    );
}

fn write_public_okf_concept(repo: &std::path::Path, file_name: &str, title: &str, body: &str) {
    fs::create_dir_all(repo.join(".opensymphony/memory/issues")).expect("issues dir should write");
    fs::write(
        repo.join(".opensymphony/memory/issues").join(file_name),
        format!(
            r#"---
type: topic-doc
title: "{title}"
description: Public OKF fixture.
resource: https://example.com/{file_name}
tags: [memory, okf]
timestamp: 2026-06-22T10:00:00Z
opensymphony:
  visibility: public
  kind: topic_doc
---

# {title}

{body}
"#
        ),
    )
    .expect("public OKF concept should write");
}

fn write_private_okf_concept(repo: &std::path::Path, file_name: &str, title: &str, body: &str) {
    fs::create_dir_all(repo.join(".opensymphony/memory/issues")).expect("issues dir should write");
    fs::write(
        repo.join(".opensymphony/memory/issues").join(file_name),
        format!(
            r#"---
type: issue-capsule
title: "{title}"
description: Private OKF fixture.
resource: https://example.com/{file_name}
tags: [memory, okf]
timestamp: 2026-06-22T10:00:00Z
opensymphony:
  visibility: private
  kind: issue_capsule
---

# {title}

{body}
"#
        ),
    )
    .expect("private OKF concept should write");
}

fn write_import_warning_bundle(repo: &std::path::Path) {
    fs::create_dir_all(repo.join("incoming-okf/issues")).expect("incoming dir should write");
    fs::write(
        repo.join("incoming-okf/index.md"),
        "# Imported bundle index\n\nThis generated file should not be copied.\n",
    )
    .expect("incoming index should write");
    fs::write(
        repo.join("incoming-okf/log.md"),
        "# Imported bundle log\n\n## 2026-06-23\n\n- Generated source log.\n",
    )
    .expect("incoming log should write");
    fs::write(
        repo.join("incoming-okf/issues/COE-500.md"),
        r#"---
type: surprise-concept
title: "COE-500: Warning-friendly import"
x_unknown: keep-me
opensymphony:
  visibility: private
  scope_refs:
    - kind: work_item
      id: COE-500
---

# COE-500: Warning-friendly import

This warning-friendly concept has a [broken link](missing.md).
It also preserves a private round-trip link to .opensymphony/memory/issues/COE-500.md.
"#,
    )
    .expect("warning import fixture should write");
}

fn write_general_memory_config(repo: &std::path::Path) {
    fs::create_dir_all(repo.join(".opensymphony/memory")).expect("memory dir should write");
    fs::write(
        repo.join(".opensymphony/memory/memory.yaml"),
        r#"
areas:
  general:
    title: General
    docs_target: docs/general.md
    status: stable
    confidence: 90
    aliases:
      - general
    source_refs:
      linear_labels:
        - general
"#,
    )
    .expect("memory config should write");
}

fn write_workflow(repo: &std::path::Path, linear_endpoint: &str) {
    fs::write(
        repo.join("WORKFLOW.md"),
        format!(
            r#"---
tracker:
  kind: linear
  endpoint: {linear_endpoint}
  api_key: test-token
  project_slug: test-project
  active_states:
    - Todo
  terminal_states:
    - Done
---
{{{{ issue.identifier }}}}
"#
        ),
    )
    .expect("workflow should write");
}

fn linear_issue_response(identifier: &str, title: &str) -> String {
    let issue_id = format!("issue-{identifier}");
    format!(
        r#"{{
  "data": {{
    "issue": {{
      "id": "{issue_id}",
      "identifier": "{identifier}",
      "url": "https://linear.app/example/issue/{identifier}",
      "title": "{title}",
      "description": "Captured from Linear.",
      "priority": 0.0,
      "createdAt": "2026-03-20T10:00:00Z",
      "updatedAt": "2026-03-21T12:00:00Z",
      "state": {{
        "id": "state-done",
        "name": "Done",
        "type": "completed"
      }},
      "parent": null,
      "children": {{
        "nodes": []
      }},
      "labels": {{
        "nodes": [
          {{ "name": "runtime" }}
        ],
        "pageInfo": {{
          "hasNextPage": false,
          "endCursor": null
        }}
      }},
      "inverseRelations": {{
        "nodes": [],
        "pageInfo": {{
        "hasNextPage": false,
        "endCursor": null
        }}
      }}
    }}
  }}
}}"#
    )
}

fn linear_issue_with_children_response<const N: usize>(
    identifier: &str,
    title: &str,
    children: [&str; N],
) -> String {
    linear_issue_tree_response(identifier, title, None, &children)
}

fn linear_child_issue_response(identifier: &str, title: &str, parent: &str) -> String {
    linear_issue_tree_response(identifier, title, Some(parent), &[])
}

fn linear_issue_tree_response(
    identifier: &str,
    title: &str,
    parent: Option<&str>,
    children: &[&str],
) -> String {
    let issue_id = format!("issue-{identifier}");
    let parent_json = parent.map_or_else(
        || "null".to_string(),
        |parent| {
            format!(
                r#"{{
        "id": "issue-{parent}",
        "identifier": "{parent}",
        "url": "https://linear.app/example/issue/{parent}",
        "title": "Parent capability",
        "state": {{ "name": "Done" }}
      }}"#
            )
        },
    );
    let children_json = children
        .iter()
        .map(|child| {
            format!(
                r#"{{
          "id": "issue-{child}",
          "identifier": "{child}",
          "url": "https://linear.app/example/issue/{child}",
          "title": "Child implementation",
          "state": {{ "name": "Done" }}
        }}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{
  "data": {{
    "issue": {{
      "id": "{issue_id}",
      "identifier": "{identifier}",
      "url": "https://linear.app/example/issue/{identifier}",
      "title": "{title}",
      "description": "Captured from Linear.",
      "priority": 0.0,
      "createdAt": "2026-03-20T10:00:00Z",
      "updatedAt": "2026-03-21T12:00:00Z",
      "state": {{
        "id": "state-done",
        "name": "Done",
        "type": "completed"
      }},
      "parent": {parent_json},
      "projectMilestone": {{
        "id": "milestone-m3",
        "name": "M3: Symphony orchestration core"
      }},
      "children": {{
        "nodes": [{children_json}]
      }},
      "labels": {{
        "nodes": [
          {{ "name": "runtime" }}
        ],
        "pageInfo": {{
          "hasNextPage": false,
          "endCursor": null
        }}
      }},
      "inverseRelations": {{
        "nodes": [],
        "pageInfo": {{
        "hasNextPage": false,
        "endCursor": null
        }}
      }}
    }}
  }}
}}"#
    )
}

fn linear_empty_comments(issue_id: &str) -> String {
    format!(
        r#"{{
  "data": {{
    "issue": {{
      "id": "{issue_id}",
      "comments": {{
        "nodes": [],
        "pageInfo": {{
          "hasNextPage": false,
          "endCursor": null
        }}
      }}
    }}
  }}
}}"#
    )
}

fn write_fake_gh_discovery(path: std::path::PathBuf, log_path: &std::path::Path) {
    write_executable(
        path,
        &format!(
            r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "{}"
if [ "${{1-}}" = "pr" ] && [ "${{2-}}" = "list" ]; then
  printf '%s\n' '[{{"number":456,"title":"COE-123 recover websocket reconnects","url":"https://github.com/example/repo/pull/456","headRefName":"coe-123-reconnect","mergedAt":"2026-03-22T10:00:00Z","body":"Fixes COE-123","mergeCommit":{{"oid":"abcdef1234567890"}}}}]'
  exit 0
fi
if [ "${{1-}}" = "pr" ] && [ "${{2-}}" = "view" ]; then
  printf '%s\n' '{{"files":[{{"path":"crates/opensymphony-openhands/src/client.rs","changeType":"MODIFIED"}}],"commits":[{{"oid":"abcdef1234567890","messageHeadline":"COE-123 recover websocket reconnects"}}],"reviews":[{{"author":{{"login":"reviewer"}},"state":"APPROVED","submittedAt":"2026-03-22T11:00:00Z","body":"Looks correct."}}],"statusCheckRollup":[{{"name":"cargo test","conclusion":"SUCCESS","completedAt":"2026-03-22T11:30:00Z"}}],"mergeCommit":{{"oid":"abcdef1234567890"}}}}'
  exit 0
fi
printf 'unexpected gh command: %s\n' "$*" >&2
exit 1
"#,
            log_path.display(),
        ),
    );
}

fn write_fake_gh_enrichment_failure(path: std::path::PathBuf) {
    write_executable(
        path,
        r#"#!/bin/sh
set -eu
if [ "${1-}" = "pr" ] && [ "${2-}" = "list" ]; then
  printf '%s\n' '[{"number":456,"title":"COE-123 recover websocket reconnects","url":"https://github.com/example/repo/pull/456","headRefName":"coe-123-reconnect","mergedAt":"2026-03-22T10:00:00Z","body":"Fixes COE-123","mergeCommit":{"oid":"abcdef1234567890"}}]'
  exit 0
fi
if [ "${1-}" = "pr" ] && [ "${2-}" = "view" ]; then
  printf '%s\n' 'simulated gh view failure' >&2
  exit 2
fi
printf 'unexpected gh command: %s\n' "$*" >&2
exit 1
"#,
    );
}

fn write_fake_gh_no_matches(path: std::path::PathBuf) {
    write_executable(
        path,
        r#"#!/bin/sh
set -eu
if [ "${1-}" = "pr" ] && [ "${2-}" = "list" ]; then
  printf '%s\n' '[]'
  exit 0
fi
printf 'unexpected gh command: %s\n' "$*" >&2
exit 1
"#,
    );
}

fn write_executable(path: std::path::PathBuf, contents: &str) {
    fs::write(&path, contents).expect("executable should write");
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

fn archive_status(repo: &std::path::Path, issue_key: &str) -> String {
    let db = lbug::Database::new(
        repo.join(".opensymphony/memory/memory.lbug"),
        lbug::SystemConfig::default()
            .buffer_pool_size(128 << 20)
            .read_only(true),
    )
    .expect("read archive flag");
    let c = lbug::Connection::new(&db).expect("read archive flag");
    let mut q = c
        .prepare("MATCH (v:Capture {workKey:$key}) WHERE v.active RETURN v.archived")
        .expect("read archive flag");
    let row = c
        .execute(&mut q, vec![("key", lbug::Value::String(issue_key.into()))])
        .expect("read archive flag")
        .next()
        .expect("read archive flag")
        .expect("read archive flag");
    if matches!(row[0], lbug::Value::Bool(true)) {
        "archived".into()
    } else {
        "not_archived".into()
    }
}

struct TinyGraphqlServer {
    base_url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl TinyGraphqlServer {
    fn start<const N: usize, S>(responses: [S; N]) -> Self
    where
        S: Into<String>,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("server should bind");
        let base_url = format!("http://{}", listener.local_addr().expect("local addr"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded_requests = Arc::clone(&requests);
        let responses = responses.map(Into::into);
        thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().expect("request should connect");
                let body = read_http_body(&mut stream);
                recorded_requests
                    .lock()
                    .expect("requests lock should be healthy")
                    .push(body);
                let http_response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    response.len(),
                    response
                );
                stream
                    .write_all(http_response.as_bytes())
                    .expect("response should write");
            }
        });

        Self { base_url, requests }
    }

    fn requests(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("requests lock should be healthy")
            .clone()
    }
}

fn read_http_body(stream: &mut std::net::TcpStream) -> String {
    let mut buffer = Vec::new();
    let mut chunk = [0; 1024];
    loop {
        let read = stream.read(&mut chunk).expect("request should read");
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    let headers_end = buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|position| position + 4)
        .expect("headers should end");
    let headers = String::from_utf8_lossy(&buffer[..headers_end]);
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().expect("content length"))
        })
        .unwrap_or(0);
    let already_read = buffer.len() - headers_end;
    let remaining = content_length.saturating_sub(already_read);
    if remaining > 0 {
        let mut body_tail = vec![0; remaining];
        stream
            .read_exact(&mut body_tail)
            .expect("request body should read");
        buffer.extend_from_slice(&body_tail);
    }
    String::from_utf8_lossy(&buffer[headers_end..]).to_string()
}

fn sample_source() -> &'static str {
    r#"
issues:
  - identifier: COE-123
    title: WebSocket reconnect recovery
    url: https://linear.app/example/issue/COE-123
    description: Recover OpenHands runtime streams after reconnect.
    state: Done
    milestone: M3
    labels:
      - runtime
    linked_prs:
      - 456
    comments:
      - body: "Decision: reconcile REST event backlog after readiness."
prs:
  - number: 456
    title: COE-123 recover websocket reconnects
    url: https://github.com/example/repo/pull/456
    branch: coe-123-reconnect
    merge_sha: abcdef1234567890
    changed_files:
      - path: crates/opensymphony-openhands/src/client.rs
        change_kind: modified
    checks:
      - name: cargo test
        conclusion: success
    reviews:
      - reviewer: reviewer
        state: APPROVED
        disposition: Reconnect ordering looked correct.
"#
}

fn noisy_file_source() -> &'static str {
    r#"
issues:
  - identifier: COE-123
    title: Repo metadata cleanup
    url: https://linear.app/example/issue/COE-123
    description: Update root repository metadata.
    state: Done
    labels:
      - general
    linked_prs:
      - 456
prs:
  - number: 456
    title: COE-123 update repository metadata
    url: https://github.com/example/repo/pull/456
    branch: coe-123-metadata
    merge_sha: abcdef1234567890
    changed_files:
      - path: README.md
        change_kind: modified
      - path: Cargo.toml
        change_kind: modified
      - path: Cargo.lock
        change_kind: modified
"#
}

fn candidate_only_source() -> &'static str {
    r#"
issues:
  - identifier: COE-123
    title: Repo metadata cleanup
    url: https://linear.app/example/issue/COE-123
    description: Update root repository metadata.
    state: Done
    linked_prs:
      - 456
prs:
  - number: 456
    title: COE-123 update repository metadata
    url: https://github.com/example/repo/pull/456
    branch: coe-123-metadata
    merge_sha: abcdef1234567890
    changed_files:
      - path: README.md
        change_kind: modified
"#
}

fn multi_repo_source() -> &'static str {
    r#"
issues:
  - identifier: COE-201
    title: Shared broker API work
    url: https://linear.app/example/issue/COE-201
    description: Shared broker update in the API service.
    state: Done
    labels:
      - runtime
    linked_prs:
      - 201
  - identifier: COE-202
    title: Shared broker web work
    url: https://linear.app/example/issue/COE-202
    description: Shared broker update in the web service.
    state: Done
    labels:
      - runtime
    linked_prs:
      - 202
prs:
  - number: 201
    title: COE-201 shared broker api
    url: https://github.com/example/repo/pull/201
    changed_files:
      - path: services/api/src/broker.rs
        change_kind: modified
  - number: 202
    title: COE-202 shared broker web
    url: https://github.com/example/repo/pull/202
    changed_files:
      - path: services/web/src/broker.ts
        change_kind: modified
"#
}

fn sample_two_issue_source() -> &'static str {
    r#"
issues:
  - identifier: COE-123
    title: First archive candidate
    url: https://linear.app/example/issue/COE-123
    description: First completed issue.
    state: Done
    completed_at: 2026-06-13T17:00:00Z
    labels:
      - runtime
    linked_prs:
      - 456
  - identifier: COE-124
    title: Second archive candidate
    url: https://linear.app/example/issue/COE-124
    description: Second completed issue.
    state: Done
    completed_at: 2026-06-14T17:00:00Z
    labels:
      - runtime
    linked_prs:
      - 457
prs:
  - number: 456
    title: COE-123 first archive candidate
    url: https://github.com/example/repo/pull/456
    changed_files:
      - path: crates/opensymphony-openhands/src/client.rs
        change_kind: modified
  - number: 457
    title: COE-124 second archive candidate
    url: https://github.com/example/repo/pull/457
    changed_files:
      - path: crates/opensymphony-openhands/src/client.rs
        change_kind: modified
"#
}

#[test]
fn pr_lint_is_local_and_never_echoes_private_inputs() {
    use std::process::Stdio;
    let repo = TempDir::new().expect("project");
    let lint = |body: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
            .current_dir(repo.path())
            .env("OPENSYMPHONY_MEMORY_ENDPOINT", "invalid-no-remote")
            .args(["memory", "lint", "--pr-body"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(body.as_bytes())
            .expect("draft");
        child.wait_with_output().expect("lint")
    };
    let body = "### Engineering handoff\n#### Parser\n- Applies when: parsing partial files\n- Finding: Preserve fallback diagnostics\n- Next check: run the parser suite\n- Evidence: tests/parser.rs";
    assert_success(
        &lint("## Summary\nRoutine password reset documentation."),
        "optional",
    );
    assert_success(&lint(body), "valid");
    assert_success(
        &lint(&format!("```md\n{body}\n```\n{body}")),
        "ignore fenced example",
    );
    for bad in [
        body.replace("Evidence:", "Proof:"),
        body.replace("### Engineering", "## Engineering"),
        format!("{body}\n{body}"),
        format!("{body}\n<!-- github_pat_do_not_echo -->"),
        format!("{body}\n## Notes\nAPI_KEY = do_not_echo"),
        format!("{body}\n## Notes\nlinear:comment:do_not_echo"),
        format!("{body}\n## Agent Harness Workpad\ndo_not_echo"),
        body.replace("tests/parser.rs", "/Users/do_not_echo/tmp"),
        body.replace(
            "tests/parser.rs",
            ".opensymphony/memory/issues/do_not_echo.md",
        ),
        body.replace("tests/parser.rs", "Bearer do_not_echo"),
        body.replace(
            "tests/parser.rs",
            "https://linear.app/team/issue/do_not_echo",
        ),
        body.replace("tests/parser.rs", &"x".repeat(561)),
    ] {
        let result = lint(&bad);
        assert_failure(&result, "invalid draft");
        for bytes in [&result.stdout, &result.stderr] {
            assert!(!String::from_utf8_lossy(bytes).contains("do_not_echo"));
        }
    }
    assert_eq!(fs::read_dir(repo.path()).expect("directory").count(), 0);
}

#[test]
fn memory_recapture_requires_a_current_explicit_review() -> Result<(), Box<dyn std::error::Error>> {
    let repo = TempDir::new()?;
    let root = repo.path();
    write_memory_config(root);
    fs::write(
        root.join("source.yaml"),
        sample_source().replace("    merge_sha: abcdef1234567890\n", ""),
    )?;
    for args in [
        vec!["init", "-q"],
        vec![
            "remote",
            "add",
            "origin",
            "https://github.com/example/repo.git",
        ],
    ] {
        assert!(
            Command::new("git")
                .current_dir(root)
                .args(args)
                .status()?
                .success()
        );
    }
    assert_success(
        &run(
            root,
            [
                "memory",
                "import",
                "COE-123",
                "--source-file",
                "source.yaml",
            ],
        ),
        "import",
    );
    let path = root.join(".opensymphony/memory/issues/COE-123.md");
    let preview = || -> serde_json::Value {
        let result = run(root, ["memory", "recapture", "--all", "--dry-run"]);
        assert_success(&result, "preview");
        serde_json::from_slice(&result.stdout).expect("recapture report")
    };
    let empty = serde_json::json!({});
    let first = preview();
    assert_eq!(first["review_candidates"], empty);
    assert!(!first["gaps"]["COE-123"].is_null());
    let note = format!(
        "{}\n## Historical evidence review\n\nPR #456 closed in favor of #460.\n",
        fs::read_to_string(&path)?
    );
    fs::write(&path, &note)?;
    let pending = preview();
    assert_eq!(pending["reviewed_exceptions"], empty);
    let token = pending["review_candidates"]["COE-123"]["https://github.com/example/repo/pull/456"]
        .as_str()
        .expect("pending review");
    let record = [
        "memory",
        "recapture",
        "--issue",
        "COE-123",
        "--record-review",
        token,
    ];
    let dry = run(
        root,
        [
            "memory",
            "recapture",
            "--issue",
            "COE-123",
            "--record-review",
            token,
            "--dry-run",
        ],
    );
    assert_success(&dry, "review preview");
    assert_eq!(fs::read_to_string(&path)?, note);
    assert_failure(
        &run(
            root,
            ["memory", "recapture", "--all", "--record-review", token],
        ),
        "blanket approval",
    );
    assert_failure(
        &run(
            root,
            [
                "memory",
                "recapture",
                "--issue",
                "COE-123",
                "--record-review",
                token,
                "--record-review",
                "stale",
            ],
        ),
        "partial approval",
    );
    assert_eq!(fs::read_to_string(&path)?, note);
    assert_success(&run(root, record), "record review");
    let reviewed = fs::read_to_string(&path)?;
    assert!(reviewed.contains(token));
    assert_success(&run(root, record), "replay review");
    assert_success(
        &run(root, ["memory", "regenerate-capsules", "--all"]),
        "regenerate",
    );
    assert_eq!(fs::read_to_string(&path)?, reviewed);
    let result = preview();
    assert_eq!(result["gaps"], empty);
    assert_eq!(result["reviewed_exceptions"], pending["gaps"]);
    assert_eq!(result["changes"], empty);
    assert_eq!(result["revisions"], serde_json::json!([]));
    fs::write(&path, reviewed.replace("#460", "#461"))?;
    assert_failure(&run(root, record), "stale review");
    assert_eq!(preview()["gaps"], pending["gaps"]);
    Ok(())
}

#[test]
fn worker_memory_rejects_stripped_or_incomplete_grants_even_in_subdirectories() {
    let repo = TempDir::new().expect("valid test fixture");
    let nested = repo.path().join("src/nested");
    fs::create_dir_all(&nested).expect("valid test fixture");
    fs::create_dir(repo.path().join(".opensymphony")).expect("valid test fixture");
    fs::write(repo.path().join(".opensymphony/run.json"), "{}").expect("valid test fixture");
    for (args, envs, expected) in [
        (vec!["context", "--issue", "TEST-29"], vec![], "scoped MCP"),
        (
            vec!["status"],
            vec![("OPENSYMPHONY_MEMORY_ENDPOINT", "  ")],
            "scoped MCP",
        ),
        (
            vec!["search", "shared"],
            vec![
                ("OPENSYMPHONY_MEMORY_ENDPOINT", "http://127.0.0.1:1/mcp"),
                ("OPENSYMPHONY_MEMORY_ADMIN_TOKEN", "never-use-admin"),
            ],
            "scoped MCP",
        ),
        (vec!["init"], vec![], "read-only"),
        (vec!["reindex"], vec![], "read-only"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_opensymphony"))
            .current_dir(&nested)
            .env_clear()
            .envs(envs)
            .arg("memory")
            .args(args)
            .output()
            .expect("valid test fixture");
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && message.contains(expected),
            "{message}"
        );
        assert!(!message.contains("never-use-admin"));
    }
    assert!(!nested.join(".opensymphony").exists());
}

#[test]
fn worker_memory_context_sends_canonical_repo_to_mcp_without_opening_local_config() {
    let repo = TempDir::new().expect("valid test fixture");
    fs::create_dir(repo.path().join(".opensymphony")).expect("valid test fixture");
    fs::write(repo.path().join(".opensymphony/run.json"), "{}").expect("valid test fixture");
    fs::write(repo.path().join("config.yaml"), "[invalid").expect("valid test fixture");
    let server = TinyGraphqlServer::start([
        r#"{"jsonrpc":"2.0","id":"opensymphony-cli","result":{"content":[{"type":"text","text":"scoped handoff"}]}}"#,
        r#"{"jsonrpc":"2.0","id":"opensymphony-cli","error":{"code":-32000,"message":"scope denied"}}"#,
    ]);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_opensymphony"));
    cmd.current_dir(repo.path())
        .env_clear()
        .env("OPENSYMPHONY_MEMORY_ENDPOINT", &server.base_url)
        .env("OPENSYMPHONY_MEMORY_TOKEN", "worker-grant")
        .args([
            "memory",
            "context",
            "--issue",
            "TEST-29",
            "--repo",
            "/owner/checkout",
            "--include",
            "TEST-28",
            "--paths",
            "src",
            "--include-code-intel",
        ]);
    let out = cmd.output().expect("valid test fixture");
    assert_success(&out, "worker context");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "scoped handoff"
    );
    let failure = cmd.output().expect("valid test fixture");
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("scope denied"));
    for body in server.requests() {
        let msg: serde_json::Value = serde_json::from_str(&body).expect("valid test fixture");
        assert_eq!(msg["params"]["name"], "memory.context");
        assert_eq!(msg["params"]["arguments"]["repo"], "/owner/checkout");
        assert_eq!(msg["params"]["arguments"]["includeCodeIntel"], true);
        assert!(!body.contains("worker-grant"));
    }
}
