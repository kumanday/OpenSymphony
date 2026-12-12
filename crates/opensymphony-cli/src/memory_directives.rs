//! Offline upgrade of the prompt body. No skill refresh or database access.
use std::{fs, io::Write, path::Path};

use super::UpdateCommandError::{self, DirectiveConflict};
use crate::opensymphony_workflow::WorkflowDefinition;

const DIRECTIVES: &str = include_str!("memory_directives.md");
const WORKPAD: &str = "## Agent Harness Workpad";
const NOTES: &str = "### Notes";
const HEADING: &str = "### Engineering handoff";
const MARKER: &str = "opensymphony:memory:";
const LEGACY_PLAN: &str = "4.  Before planning implementation details, load pre-implementation memory context with `opensymphony memory context --issue {{ issue.identifier }}` when memory is configured, and treat the result as advisory context.";
const LEGACY_PATHS: &str = "10. After initial file discovery, re-run `opensymphony memory context --issue {{ issue.identifier }} --paths <path1>,<path2> --include-code-intel` for touched areas when memory is configured, record useful references in the workpad, and treat current source files and tests as authoritative over generated context.";

const LEGACY_INDEXED_PATHS: &str = "10. If the exact files are not known after initial memory context, use the read-only indexed `code.graph.context` MCP operation with bounded query/path/symbol, depth, and result selectors; when a run identity is available, use its workspace-overlay provenance. After discovery, re-run `opensymphony memory context --issue {{ issue.identifier }} --paths <path1>,<path2> --include-code-intel` for touched areas before edits and after every touched-file change, record useful references in the workpad, and treat current source files and tests as authoritative over generated context.";

struct Upgrade {
    contents: String,
    preview: Vec<String>,
}

fn plan(original: &str) -> Result<Upgrade, UpdateCommandError> {
    let (block, section) = DIRECTIVES
        .trim_end()
        .split_once("\n\n### Engineering handoff\n")
        .expect("bundled memory workpad section");
    let workpad = format!("{HEADING}\n{section}");
    let crlf = original.contains("\r\n");
    let normalized = original.replace("\r\n", "\n");
    if normalized.contains('\r')
        || (crlf && original.matches('\n').count() != original.matches("\r\n").count())
    {
        return Err(DirectiveConflict("mixed line endings"));
    }
    let parsed = WorkflowDefinition::parse(&normalized)
        .map_err(|_| DirectiveConflict("invalid workflow front matter"))?;
    let prompt = parsed.prompt_template.as_str();
    if prompt.trim().is_empty()
        || prompt.lines().next() == Some("---")
        || original.starts_with('\u{feff}')
    {
        return Err(DirectiveConflict("empty prompt or ambiguous front matter"));
    }
    let prefix = normalized
        .strip_suffix(prompt)
        .ok_or(DirectiveConflict("unexpected prompt boundary"))?;
    let count = |name: &str| {
        prompt
            .lines()
            .filter(|line| line.trim().eq_ignore_ascii_case(name))
            .count()
    };
    let pads = count(WORKPAD);
    let headings = count(HEADING);
    let markers = normalized.to_ascii_lowercase().matches(MARKER).count();
    if normalized
        .lines()
        .any(|l| l.starts_with("<<<<<<<") || l.starts_with(">>>>>>>"))
    {
        return Err(DirectiveConflict("unresolved merge markers"));
    }
    if pads > 1
        || (pads == 1
            && (count(NOTES) != 1 || !prompt.contains(WORKPAD) || !prompt.contains(NOTES)))
    {
        return Err(DirectiveConflict(
            "ambiguous workpad or missing Notes section",
        ));
    }
    let inside_pad = |fragment: &str| {
        prompt
            .split_once(WORKPAD)
            .and_then(|(_, pad)| pad.split_once(NOTES))
            .is_some_and(|(content, _)| content.contains(fragment))
    };
    if markers != 0 {
        if markers == 2
            && prompt.contains(block)
            && headings == pads
            && (pads == 0 || inside_pad(&workpad))
        {
            return Ok(Upgrade {
                contents: original.into(),
                preview: Vec::new(),
            });
        }
        return Err(DirectiveConflict(
            "modified, duplicated or incomplete managed memory instructions",
        ));
    }
    if headings != 0
        || prompt.lines().any(|l| {
            l.trim_start_matches(['#', ' '])
                .trim()
                .eq_ignore_ascii_case("Engineering handoff")
                || l.trim() == "## Project memory and engineering handoffs"
        })
    {
        return Err(DirectiveConflict("an unmanaged handoff already exists"));
    }

    let mut preview = vec![format!("Insert at the start of the prompt:\n{block}")];
    let mut body = format!("{prefix}{block}\n\n");
    let mut in_pad = false;
    for raw in prompt.split_inclusive('\n') {
        let line = raw.trim_end_matches('\n');
        if line.trim().eq_ignore_ascii_case(WORKPAD) {
            in_pad = true;
        }
        if in_pad && line.starts_with("## ") && line != WORKPAD {
            return Err(DirectiveConflict("Notes is outside the workpad"));
        }
        if in_pad && line.trim().eq_ignore_ascii_case(NOTES) {
            body.push_str(&format!("{workpad}\n\n"));
            preview.push(format!("Insert before workpad Notes:\n{workpad}"));
            in_pad = false;
        }
        // Replace only the two verbatim upstream reminders. Preserve edited
        // versions, including indentation, and every project-owned line.
        let replacement = match line {
            LEGACY_PLAN => "4.  Apply the project memory checks above before writing the plan.",
            LEGACY_PATHS | LEGACY_INDEXED_PATHS => {
                "10. Revalidate the affected paths as described under project memory."
            }
            _ => {
                body.push_str(raw);
                continue;
            }
        };
        preview.push(format!("- {line}\n+ {replacement}"));
        body.push_str(replacement);
        if raw.ends_with('\n') {
            body.push('\n');
        }
    }
    if in_pad {
        return Err(DirectiveConflict(
            "workpad Notes must follow the workpad heading",
        ));
    }
    Ok(Upgrade {
        contents: if crlf {
            body.replace('\n', "\r\n")
        } else {
            body
        },
        preview,
    })
}

pub(super) fn upgrade(path: &Path, dry_run: bool) -> Result<(), UpdateCommandError> {
    let read_error = |source| UpdateCommandError::ReadFile {
        path: path.to_owned(),
        source,
    };
    let write_error = |source| UpdateCommandError::WriteFile {
        path: path.to_owned(),
        source,
    };
    let metadata = fs::symlink_metadata(path).map_err(read_error)?;
    if !metadata.is_file() {
        return Err(DirectiveConflict("expected a regular file, not a symlink"));
    }
    let original = fs::read_to_string(path).map_err(read_error)?;
    let upgrade = plan(&original)?;
    if upgrade.contents == original {
        println!("WORKFLOW.md already contains the v4 memory directives.");
        return Ok(());
    }
    if dry_run {
        println!(
            "Preview only. WORKFLOW.md will change as follows.\n{}",
            upgrade.preview.join("\n\n")
        );
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().expect("workflow directory"))
        .map_err(write_error)?;
    temp.write_all(upgrade.contents.as_bytes())
        .map_err(write_error)?;
    temp.as_file()
        .set_permissions(metadata.permissions())
        .map_err(write_error)?;
    temp.as_file().sync_all().map_err(write_error)?;
    if !fs::symlink_metadata(path).map_err(read_error)?.is_file()
        || fs::read_to_string(path).map_err(read_error)? != original
    {
        return Err(DirectiveConflict("file changed during upgrade"));
    }
    temp.persist(path).map_err(|err| write_error(err.error))?;
    println!("Installed v4 memory directives in WORKFLOW.md. Review the diff before committing.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_workflow_matches_offline_package_and_renders() {
        let workflow = include_str!("../../../WORKFLOW.md");
        assert_eq!(plan(workflow).expect("current").contents, workflow);
        let definition = WorkflowDefinition::parse(workflow).expect("parse");
        let rendered = definition
            .render_prompt(
                &serde_json::json!({
                    "identifier":"APP-42","title":"Render", "state":"Todo", "labels":[],
                    "url":"example", "description":"Test"
                }),
                None,
            )
            .expect("render");
        assert!(rendered.contains("memory context --issue APP-42"));
        assert!(!rendered.contains("{{ issue.identifier }}"));
    }

    #[test]
    fn stock_steps_are_replaced_once_and_custom_lines_stay_intact() {
        let legacy =
            format!("{LEGACY_PLAN}\n{LEGACY_PATHS}\n{LEGACY_PLAN} Use the extra checks.\n");
        let updated = plan(&legacy).expect("patch").contents;
        assert!(updated.ends_with("Use the extra checks.\n"));
        assert_eq!(updated.matches(LEGACY_PLAN).count(), 1);
        assert!(!updated.contains(LEGACY_PATHS));
        let indexed = legacy.replace(LEGACY_PATHS, LEGACY_INDEXED_PATHS);
        assert_eq!(plan(&indexed).expect("indexed variant").contents, updated);
        assert_eq!(plan(&updated).expect("repeat").contents, updated);
    }
}
