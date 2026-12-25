//! Offline installation of the default-branch review gate. Never mutate repository settings.
use std::{collections::BTreeSet, fs, io::ErrorKind, path::Path};

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    UpdateCommandError::{self, GateConflict, ReadFile},
    comparable_text, write_file,
};
use crate::opensymphony_cli::init_repo::{
    CLAUDE_REVIEW_WORKFLOW, CLAUDE_REVIEW_WORKFLOW_PATH, ReviewProviderArg,
};

const POLICY: &str = ".github/opensymphony-auto-merge.json";

struct Asset {
    path: &'static str,
    contents: &'static str,
    /// SHA-256 of earlier bundled versions, which are safe to replace. Add the released
    /// hash here whenever the bundled file changes.
    earlier: &'static [&'static str],
}

const ASSETS: &[Asset] = &[
    Asset {
        path: ".github/workflows/review-gated-auto-merge.yml",
        contents: include_str!("../../../.github/workflows/review-gated-auto-merge.yml"),
        earlier: &["10f9eab1cdbd97c387d236ffd64772fdf73eb944836f789f5581b602b88fb225"],
    },
    Asset {
        path: ".github/scripts/review_gate.py",
        contents: include_str!("../../../.github/scripts/review_gate.py"),
        earlier: &["0ce2166b27be102cb8e846f0d0e6e5b6d89030d867ee22c4f7fb6aa85f9c2acd"],
    },
];
const CLAUDE_ASSET: Asset = Asset {
    path: CLAUDE_REVIEW_WORKFLOW_PATH,
    contents: CLAUDE_REVIEW_WORKFLOW,
    earlier: &["a1bb60d6b9ad1c303ae304b8a96b7eec09561b327c5abf484f12e251c5086552"],
};
/// The gate reads these from each Claude run, so a customized workflow must keep them.
const CLAUDE_EVIDENCE: &[&str] = &[
    "run-name: \"Claude Code review #${{ github.event.pull_request.number }} into ${{ github.event.pull_request.base.ref }}\"",
    "name: claude-review",
    "- name: Post the review summary",
    "- name: Confirm a clean review",
];
const GUIDANCE: &str = include_str!("auto_merge.md");

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Mode {
    Manual,
    ReviewGated,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    mode: Mode,
    required_checks: Vec<String>,
}

// Check every parent before following paths in an initialized checkout.
fn read(root: &Path, relative: &str) -> Result<Option<String>, UpdateCommandError> {
    let mut path = root.to_owned();
    for part in Path::new(relative) {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_symlink() => return Err(GateConflict("refusing symlink")),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(ReadFile { path, source }),
        }
    }
    fs::read_to_string(&path)
        .map(Some)
        .map_err(|source| ReadFile { path, source })
}

impl Asset {
    /// The contents to write, or `None` if the installed file is current.
    fn plan(&self, root: &Path) -> Result<Option<&'static str>, UpdateCommandError> {
        let Some(local) = read(root, self.path)? else {
            return Ok(Some(self.contents));
        };
        let local = comparable_text(&local);
        if local == comparable_text(self.contents) {
            return Ok(None);
        }
        let digest = format!("{:x}", Sha256::digest(local.as_bytes()));
        if self.earlier.contains(&digest.as_str()) {
            return Ok(Some(self.contents));
        }
        Err(GateConflict(
            "existing gate script or workflow differs from the bundled version. Review and move it aside before upgrading",
        ))
    }
}

/// Plan the review workflow that the gate reads for Claude. Keep a customized file only
/// if the gate can still read its results.
fn plan_claude_workflow(root: &Path) -> Result<Option<&'static str>, UpdateCommandError> {
    match CLAUDE_ASSET.plan(root) {
        Err(GateConflict(_)) => {
            let local = read(root, CLAUDE_ASSET.path)?.unwrap_or_default();
            if CLAUDE_EVIDENCE
                .iter()
                .all(|line| local.lines().any(|l| l.trim() == *line))
            {
                Ok(None)
            } else {
                Err(GateConflict(
                    "the customized .github/workflows/claude-code-review.yml lacks the run title or steps that the review gate reads. Review and move it aside, then retry",
                ))
            }
        }
        plan => plan,
    }
}

pub(super) enum GateSwitch {
    /// No active gate is installed.
    Inactive,
    /// The gate can verify the provider once these files are written.
    Ready(Vec<(&'static str, &'static str)>),
    /// The gate cannot verify this provider, so it would hold every PR.
    Unsupported,
}

/// Plan what an installed review gate needs to verify `provider`. The gate reads the
/// provider from WORKFLOW.md, so only outdated files change. Writes nothing.
pub(super) fn plan_switch(
    root: &Path,
    provider: ReviewProviderArg,
) -> Result<GateSwitch, UpdateCommandError> {
    let Some(text) = read(root, POLICY)? else {
        return Ok(GateSwitch::Inactive);
    };
    let policy: Policy = serde_json::from_str(&text)
        .map_err(|_| GateConflict("invalid .github/opensymphony-auto-merge.json"))?;
    if policy.mode == Mode::Manual {
        return Ok(GateSwitch::Inactive);
    }
    if !matches!(
        provider,
        ReviewProviderArg::Codex | ReviewProviderArg::Claude
    ) {
        return Ok(GateSwitch::Unsupported);
    }
    let mut changes = Vec::new();
    for asset in ASSETS {
        match asset.plan(root) {
            Ok(Some(contents)) => changes.push((asset.path, contents)),
            Ok(None) => {}
            // Every gate version verifies Codex, so a customized one can stay.
            Err(GateConflict(_)) if provider == ReviewProviderArg::Codex => {}
            Err(error) => return Err(error),
        }
    }
    // `init` and `update` create a missing Claude workflow themselves.
    if provider == ReviewProviderArg::Claude
        && read(root, CLAUDE_ASSET.path)?.is_some()
        && let Some(contents) = plan_claude_workflow(root)?
    {
        changes.push((CLAUDE_ASSET.path, contents));
    }
    Ok(GateSwitch::Ready(changes))
}

/// Gate instructions written for Codex alone, reworded for either provider.
pub(super) fn provider_neutral_guidance(workflow: String) -> String {
    workflow
        .replace(
            "`develop` with Codex review. Keep",
            "`develop` with a review from the active provider. Keep",
        )
        .replace(
            "and use Codex review. If the policy",
            "and use the active review provider. If the policy",
        )
}

pub(super) fn configure(
    root: &Path,
    mode: Mode,
    checks: &[String],
    dry_run: bool,
) -> Result<(), UpdateCommandError> {
    let existing = read(root, POLICY)?;
    let mut policy: Policy = match &existing {
        Some(text) => serde_json::from_str(text)
            .map_err(|_| GateConflict("invalid .github/opensymphony-auto-merge.json"))?,
        None => Policy {
            mode: Mode::Manual,
            required_checks: Vec::new(),
        },
    };
    let mut changes = Vec::new();
    if mode == Mode::Manual {
        if !checks.is_empty() {
            return Err(GateConflict(
                "--required-check needs --auto-merge review-gated",
            ));
        }
        if policy.mode == Mode::Manual {
            println!("Manual approval already applies.");
            return Ok(());
        }
    } else {
        if !checks.is_empty() {
            policy.required_checks = checks.to_vec();
        }
        let names = &policy.required_checks;
        if names.is_empty()
            || names.iter().collect::<BTreeSet<_>>().len() != names.len()
            || names.iter().any(|s| {
                s.is_empty()
                    || s.trim() != s
                    || s.chars().any(char::is_control)
                    || s == "code-review-clean"
            })
        {
            return Err(GateConflict(
                "supply unique CI names with --required-check, excluding code-review-clean",
            ));
        }
        let mut workflow = read(root, "WORKFLOW.md")?.ok_or(GateConflict("missing WORKFLOW.md"))?;
        let markers = |key: &str| {
            workflow
                .lines()
                .filter_map(|l| l.trim().strip_prefix(key))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let provider = markers("Active review provider:");
        let claude = provider == [" `claude`"];
        if markers("Target branch:") != [" `develop`"] || !(claude || provider == [" `codex`"]) {
            return Err(GateConflict(
                "WORKFLOW.md needs a single develop target and codex or claude review provider",
            ));
        }
        if !workflow
            .lines()
            .any(|line| line.trim() == "## Review-gated auto-merge")
        {
            let block = format!("\n\n{GUIDANCE}");
            if workflow.contains("\r\n") {
                workflow.push_str(&block.replace('\n', "\r\n"));
            } else {
                workflow.push_str(&block);
            }
            changes.push(("WORKFLOW.md", workflow));
        }
        for asset in ASSETS {
            if let Some(contents) = asset.plan(root)? {
                changes.push((asset.path, contents.to_owned()));
            }
        }
        if claude && let Some(contents) = plan_claude_workflow(root)? {
            changes.push((CLAUDE_ASSET.path, contents.to_owned()));
        }
    }
    policy.mode = mode;
    let json = serde_json::to_string_pretty(&policy).expect("plain string policy") + "\n";
    if existing.as_deref() != Some(&json) {
        changes.push((POLICY, json));
    }

    // Validate the entire plan first and write the policy last.
    if changes.is_empty() {
        println!("Auto-merge configuration unchanged.");
    }
    for (relative, contents) in changes {
        if dry_run {
            println!("Would update {relative}");
        } else {
            write_file(&root.join(relative), &contents)?;
            println!("Updated {relative}");
        }
    }
    println!(
        "GitHub settings unchanged. Review the develop ruleset and OPENSYMPHONY_AUTO_MERGE before activation."
    );
    Ok(())
}
