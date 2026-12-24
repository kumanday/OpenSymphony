//! The contract by which a worker hands a wait back to the orchestrator, and
//! the evidence used to tell whether a run changed anything.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use chrono::{DateTime, Utc};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::git_program::git_program;
use crate::opensymphony_domain::{TimestampMs, WaitReason, WorkerDisposition};

/// Written by the worker, relative to its workspace.
pub const WORKER_DISPOSITION_PATH: &str = ".opensymphony/worker-disposition.json";
const MAX_DISPOSITION_BYTES: u64 = 16 * 1024;
const MAX_REASON_CHARS: usize = 500;
/// How far below the workspace root managed checkouts are looked for.
const CHECKOUT_SEARCH_DEPTH: usize = 2;
/// Untracked content read for one fingerprint. Files past it count by size.
const MAX_UNTRACKED_CONTENT_BYTES: u64 = 64 * 1024 * 1024;

const WAITING_CONTRACT: &str = r#"

## Waiting is owned by OpenSymphony

Never poll or sleep for human review, CI, code review, quota, access or a later time. This overrides any instruction above to wait or poll. When nothing is actionable, write `.opensymphony/worker-disposition.json` in the workspace root as your last step and end the turn:

{"schema_version": 1, "status": "waiting", "waiting_for": "human", "reason": "one sentence naming what has to change"}

`waiting_for` is one of `human`, `checks`, `review`, `external` (quota, credentials, access) or `until` (also set `wake_at` to an RFC 3339 time). OpenSymphony watches the issue and its pull request without model use and starts you again when something relevant changes. Do not write the file while you still have work to do.
"#;

/// Append the contract so customized workflows follow it without edits.
pub fn with_waiting_contract(mut prompt: String) -> String {
    prompt.push_str(WAITING_CONTRACT);
    prompt
}

#[derive(Debug, Error)]
pub enum WorkerDispositionError {
    #[error("failed to read the worker disposition: {0}")]
    Io(#[from] io::Error),
    #[error("worker disposition is not a regular file of at most {MAX_DISPOSITION_BYTES} bytes")]
    NotAFile,
    #[error("invalid worker disposition: {0}")]
    Decode(#[from] serde_json::Error),
    #[error("unsupported worker disposition schema version {0}")]
    SchemaVersion(u32),
}

#[derive(Debug, Deserialize)]
struct DispositionFile {
    schema_version: u32,
    #[serde(rename = "status")]
    _status: DispositionStatus,
    waiting_for: WaitingFor,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    wake_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DispositionStatus {
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WaitingFor {
    Human,
    Checks,
    Review,
    External,
    Until,
}

/// Read and remove the report so it applies to one run only.
pub fn take_worker_disposition(
    path: &Path,
    now: DateTime<Utc>,
) -> Result<Option<WorkerDisposition>, WorkerDispositionError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    // The workspace is agent-controlled: do not follow links out of it.
    if !metadata.is_file() || metadata.len() > MAX_DISPOSITION_BYTES {
        if !metadata.is_dir() {
            fs::remove_file(path)?;
        }
        return Err(WorkerDispositionError::NotAFile);
    }
    let raw = fs::read(path)?;
    fs::remove_file(path)?;
    let file: DispositionFile = serde_json::from_slice(&raw)?;
    if file.schema_version != 1 {
        return Err(WorkerDispositionError::SchemaVersion(file.schema_version));
    }
    let wake_at = file
        .wake_at
        .filter(|wake_at| file.waiting_for == WaitingFor::Until && *wake_at > now)
        .and_then(|wake_at| u64::try_from(wake_at.timestamp_millis()).ok())
        .map(TimestampMs::new);
    Ok(Some(WorkerDisposition {
        waiting_for: match file.waiting_for {
            WaitingFor::Human => WaitReason::Human,
            WaitingFor::Checks => WaitReason::Checks,
            WaitingFor::Review => WaitReason::Review,
            WaitingFor::Until if wake_at.is_some() => WaitReason::ScheduledTime,
            // Without a usable time only an outside change can end the wait.
            WaitingFor::External | WaitingFor::Until => WaitReason::ExternalDependency,
        },
        detail: file.reason.trim().chars().take(MAX_REASON_CHARS).collect(),
        wake_at,
    }))
}

/// Hash the committed tree, uncommitted changes and untracked files of every
/// checkout in the workspace. OpenSymphony's own metadata does not count, and
/// neither does rewriting a commit without changing its content.
pub fn workspace_progress_fingerprint(workspace: &Path) -> Option<String> {
    let mut checkouts = Vec::new();
    find_checkouts(workspace, CHECKOUT_SEARCH_DEPTH, &mut checkouts);
    if checkouts.is_empty() {
        return None;
    }
    checkouts.sort();
    let mut hasher = Sha256::new();
    let mut content_budget = MAX_UNTRACKED_CONTENT_BYTES;
    for checkout in checkouts {
        hasher.update(checkout.as_os_str().as_encoded_bytes());
        // A repository without commits has no tree yet.
        hasher.update(git(&checkout, &["rev-parse", "HEAD^{tree}"]).unwrap_or_default());
        hasher.update(
            git(
                &checkout,
                &[
                    "diff",
                    "HEAD",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--full-index",
                    "--ignore-submodules=dirty",
                    "--",
                    ".",
                    ":(exclude).opensymphony",
                ],
            )
            .unwrap_or_default(),
        );
        let untracked = git(
            &checkout,
            &[
                "ls-files",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
                ".",
                ":(exclude).opensymphony",
            ],
        )?;
        for name in untracked
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
        {
            hasher.update(name);
            if let Ok(name) = std::str::from_utf8(name) {
                hash_untracked_file(&checkout.join(name), &mut hasher, &mut content_budget);
            }
        }
    }
    Some(format!("{:x}", hasher.finalize()))
}

/// Hash the size, and the content while the budget lasts. Links are not
/// followed.
fn hash_untracked_file(path: &Path, hasher: &mut Sha256, content_budget: &mut u64) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    let size = metadata.len();
    hasher.update(size.to_le_bytes());
    if metadata.is_symlink() {
        if let Ok(target) = fs::read_link(path) {
            hasher.update(target.as_os_str().as_encoded_bytes());
        }
    } else if metadata.is_file() && size <= *content_budget {
        *content_budget -= size;
        if let Ok(file) = fs::File::open(path) {
            // An unreadable file still counts by name and size.
            let _ = io::copy(&mut file.take(size), hasher);
        }
    }
}

fn find_checkouts(directory: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if directory.join(".git").exists() {
        found.push(directory.to_path_buf());
        return;
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) && entry.file_name() != ".opensymphony"
        {
            find_checkouts(&entry.path(), depth - 1, found);
        }
    }
}

fn git(checkout: &Path, arguments: &[&str]) -> Option<Vec<u8>> {
    run_git(checkout, &filter_settings(checkout)?, arguments)
}

/// Every filter setting in effect for the checkout. Its configuration is
/// agent-controlled, and Git would run its clean filters to compare files.
fn filter_settings(checkout: &Path) -> Option<Vec<String>> {
    let names = run_git(checkout, &[], &["config", "--name-only", "-z", "--list"])?;
    Some(
        names
            .split(|byte| *byte == 0)
            .filter_map(|name| std::str::from_utf8(name).ok())
            .filter(|name| name.starts_with("filter."))
            .map(str::to_owned)
            .collect(),
    )
}

fn run_git(checkout: &Path, disabled: &[String], arguments: &[&str]) -> Option<Vec<u8>> {
    let mut command = Command::new(git_program());
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG_PARAMETERS",
    ] {
        command.env_remove(variable);
    }
    // Passed through the environment because `-c` misreads names with `=`.
    command.env("GIT_CONFIG_COUNT", disabled.len().to_string());
    for (index, name) in disabled.iter().enumerate() {
        let value = if name.ends_with(".required") {
            "false"
        } else {
            ""
        };
        command
            .env(format!("GIT_CONFIG_KEY_{index}"), name)
            .env(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    let output = command
        .args(["-c", "core.fsmonitor=", "-c", "core.hooksPath=/dev/null"])
        .arg("-C")
        .arg(checkout)
        .args(arguments)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(content: &str) -> Result<Option<WorkerDisposition>, WorkerDispositionError> {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("disposition.json");
        fs::write(&path, content).expect("write");
        let taken = take_worker_disposition(&path, "2026-01-01T00:00:00Z".parse().expect("time"));
        assert!(!path.exists(), "a report applies to one run");
        taken
    }

    #[test]
    fn reads_each_waiting_reason() {
        for (value, reason) in [
            ("human", WaitReason::Human),
            ("checks", WaitReason::Checks),
            ("review", WaitReason::Review),
            ("external", WaitReason::ExternalDependency),
            ("until", WaitReason::ExternalDependency),
        ] {
            let disposition = take(&format!(
                r#"{{"schema_version":1,"status":"waiting","waiting_for":"{value}","reason":" quota "}}"#
            ))
            .expect("valid")
            .expect("present");
            assert_eq!(disposition.waiting_for, reason);
            assert_eq!(disposition.detail, "quota");
            assert_eq!(disposition.wake_at, None);
        }
    }

    #[test]
    fn schedules_only_future_times() {
        let at = |time: &str| {
            take(&format!(
                r#"{{"schema_version":1,"status":"waiting","waiting_for":"until","wake_at":"{time}"}}"#
            ))
            .expect("valid")
            .expect("present")
        };
        assert_eq!(
            at("2026-01-02T00:00:00Z").waiting_for,
            WaitReason::ScheduledTime
        );
        assert_eq!(
            at("2025-01-02T00:00:00Z").waiting_for,
            WaitReason::ExternalDependency
        );
    }

    #[test]
    fn rejects_malformed_reports_and_accepts_absence() {
        assert!(take("not json").is_err());
        assert!(take(r#"{"schema_version":1,"status":"done","waiting_for":"human"}"#).is_err());
        assert!(take(r#"{"schema_version":2,"status":"waiting","waiting_for":"human"}"#).is_err());
        assert!(matches!(
            take_worker_disposition(Path::new("/nonexistent/disposition.json"), Utc::now()),
            Ok(None)
        ));
    }

    #[test]
    fn fingerprint_follows_content_and_ignores_metadata() {
        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path();
        assert_eq!(workspace_progress_fingerprint(root), None);
        let run = |arguments: &[&str]| {
            let identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
            assert!(git(root, &[&identity[..], arguments].concat()).is_some());
        };
        run(&["init", "-q"]);
        fs::write(root.join("a"), "1").expect("write");
        run(&["add", "a"]);
        run(&["commit", "-qm", "one"]);
        let first = workspace_progress_fingerprint(root);
        assert!(first.is_some());

        fs::create_dir(root.join(".opensymphony")).expect("mkdir");
        fs::write(root.join(".opensymphony/run.json"), "{}").expect("write");
        run(&["commit", "-q", "--amend", "-m", "reworded"]);
        assert_eq!(workspace_progress_fingerprint(root), first);

        fs::write(root.join("a"), "2").expect("write");
        let edited = workspace_progress_fingerprint(root);
        assert_ne!(edited, first);
        fs::write(root.join("b"), "new").expect("write");
        let untracked = workspace_progress_fingerprint(root);
        assert_ne!(untracked, edited);
        fs::write(root.join("b"), "old").expect("write");
        assert_ne!(workspace_progress_fingerprint(root), untracked, "same size");

        // Filters configured by the agent must not run on the host.
        let marker = root.join("filter-ran");
        let filter = format!("touch '{}'; cat", marker.display());
        for driver in ["x", "a=b"] {
            run(&["config", &format!("filter.{driver}.clean"), &filter]);
            run(&["config", &format!("filter.{driver}.required"), "true"]);
            let attributes = format!("a filter={driver}\n");
            fs::write(root.join(".git/info/attributes"), attributes).expect("write");
            fs::write(root.join("a"), "3").expect("write");
            assert!(workspace_progress_fingerprint(root).is_some());
            assert!(!marker.exists());
        }
    }
}
