//! Offline installation of the default-branch review gate. Never mutate repository settings.
use std::{collections::BTreeSet, fs, io::ErrorKind, path::Path};

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use super::{
    UpdateCommandError::{self, GateConflict, ReadFile},
    comparable_text, write_file,
};

const POLICY: &str = ".github/opensymphony-auto-merge.json";
const ASSETS: &[(&str, &str)] = &[
    (
        ".github/workflows/review-gated-auto-merge.yml",
        include_str!("../../../.github/workflows/review-gated-auto-merge.yml"),
    ),
    (
        ".github/scripts/review_gate.py",
        include_str!("../../../.github/scripts/review_gate.py"),
    ),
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
        for (key, value) in [
            ("Target branch:", "`develop`"),
            ("Active review provider:", "`codex`"),
        ] {
            let markers = workflow
                .lines()
                .filter_map(|l| l.trim().strip_prefix(key))
                .collect::<Vec<_>>();
            if markers != [format!(" {value}")] {
                return Err(GateConflict(
                    "WORKFLOW.md needs a single develop target and codex review provider",
                ));
            }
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
        for &(path, contents) in ASSETS {
            match read(root, path)? {
                None => changes.push((path, contents.to_owned())),
                Some(local) if comparable_text(&local) == comparable_text(contents) => {}
                Some(_) => {
                    return Err(GateConflict(
                        "existing gate script or workflow differs from the bundled version. Review and move it aside before upgrading",
                    ));
                }
            }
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
