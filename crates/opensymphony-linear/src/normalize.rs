use crate::opensymphony_domain::{
    TrackerIssue, TrackerIssueBlocker, TrackerIssueRef, TrackerIssueState, TrackerIssueStateKind,
    TrackerIssueStateSnapshot, TrackerIssueSummary, TrackerProjectMilestone,
};
use url::Url;

use super::error::LinearError;
use super::graphql::{
    LinearBlockerNode, LinearChildNode, LinearIssueNode, LinearIssueStateNode, LinearLabelNode,
    LinearParentNode, LinearProjectMilestoneNode, LinearRelationNode, LinearWorkflowState,
};

pub(super) fn normalize_issue(node: LinearIssueNode) -> Result<TrackerIssue, LinearError> {
    let state = normalize_state(node.state);
    let pr_urls = normalize_pr_urls(node.attachments.nodes);
    Ok(TrackerIssue {
        id: node.id,
        identifier: node.identifier,
        url: node.url,
        title: node.title,
        description: node.description,
        priority: normalize_priority(node.priority)?,
        state: state.name,
        state_kind: state.kind,
        branch_name: normalize_branch_name(node.branch_name),
        pr_url: pr_urls.first().cloned(),
        pr_urls,
        labels: normalize_labels(node.labels.nodes),
        project_id: node.project.as_ref().map(|project| project.id.clone()),
        project_slug: node.project.as_ref().map(|project| project.slug_id.clone()),
        project_name: node.project.as_ref().map(|project| project.name.clone()),
        parent_id: normalize_parent_id(node.parent.as_ref()),
        parent: normalize_parent(node.parent),
        project_milestone: normalize_project_milestone(node.project_milestone),
        blocked_by: normalize_blockers(node.inverse_relations.nodes),
        sub_issues: normalize_sub_issues(node.children.nodes),
        created_at: node.created_at,
        updated_at: node.updated_at,
    })
}

pub(super) fn normalize_issue_summary(
    node: LinearIssueNode,
) -> Result<TrackerIssueSummary, LinearError> {
    let state = normalize_state(node.state);
    Ok(TrackerIssueSummary {
        id: node.id,
        identifier: node.identifier,
        url: node.url,
        title: node.title,
        priority: normalize_priority(node.priority)?,
        state: state.name,
        state_kind: state.kind,
        blocked_by: normalize_blockers(node.inverse_relations.nodes),
        sub_issues: normalize_sub_issues(node.children.nodes),
        created_at: node.created_at,
        updated_at: node.updated_at,
    })
}

pub(super) fn normalize_issue_state(node: LinearIssueStateNode) -> TrackerIssueStateSnapshot {
    TrackerIssueStateSnapshot {
        id: node.id,
        identifier: node.identifier,
        state: normalize_state(node.state),
        project_id: node.project.as_ref().map(|project| project.id.clone()),
        project_slug: node.project.as_ref().map(|project| project.slug_id.clone()),
        project_identity_known: true,
        labels: normalize_labels(node.labels.nodes),
        is_parent: !node.children.nodes.is_empty(),
        updated_at: node.updated_at,
    }
}

fn normalize_state(state: LinearWorkflowState) -> TrackerIssueState {
    TrackerIssueState {
        id: state.id,
        name: state.name,
        tracker_type: state.kind.clone(),
        kind: TrackerIssueStateKind::from_tracker_type(state.kind),
    }
}

fn normalize_labels(labels: Vec<LinearLabelNode>) -> Vec<String> {
    let mut labels = labels
        .into_iter()
        .map(|label| label.name)
        .collect::<Vec<_>>();
    labels.sort_unstable();
    labels.dedup();
    labels
}

fn normalize_branch_name(branch_name: Option<String>) -> Option<String> {
    branch_name.and_then(|branch_name| {
        let branch_name = branch_name.trim();
        (!branch_name.is_empty()).then(|| branch_name.to_owned())
    })
}

pub(super) fn normalize_pr_urls(
    attachments: Vec<super::graphql::LinearAttachmentNode>,
) -> Vec<String> {
    attachment_urls(attachments, &["github", "api"])
}

pub(super) fn historical_pr_urls(
    attachments: Vec<super::graphql::LinearAttachmentNode>,
) -> Vec<String> {
    attachment_urls(attachments, &["github", "api", "oauthClient"])
}

fn attachment_urls(
    attachments: Vec<super::graphql::LinearAttachmentNode>,
    sources: &[&str],
) -> Vec<String> {
    attachments
        .into_iter()
        .filter(|attachment| {
            attachment
                .source_type
                .as_deref()
                .is_some_and(|kind| sources.iter().any(|s| kind.eq_ignore_ascii_case(s)))
        })
        .map(|attachment| attachment.url)
        .filter(|url| is_canonical_github_pr_url(url))
        .collect()
}

fn is_canonical_github_pr_url(url: &str) -> bool {
    let Ok(url) = Url::parse(url.trim()) else {
        return false;
    };
    if url.scheme() != "https" || url.host_str().is_none() {
        return false;
    }
    let mut parts = url.path_segments().into_iter().flatten();
    let (Some(owner), Some(repo), Some("pull"), Some(number), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    !owner.is_empty()
        && !repo.is_empty()
        && !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
}

fn normalize_blockers(relations: Vec<LinearRelationNode>) -> Vec<TrackerIssueBlocker> {
    let mut blockers = relations
        .into_iter()
        .filter(|relation| relation.relation_type == "blocks")
        .map(|relation| normalize_blocker(relation.issue))
        .collect::<Vec<_>>();
    blockers.sort_by(|left, right| left.identifier.cmp(&right.identifier));
    blockers.dedup_by(|left, right| left.id == right.id);
    blockers
}

fn normalize_blocker(blocker: LinearBlockerNode) -> TrackerIssueBlocker {
    TrackerIssueBlocker {
        id: blocker.id,
        identifier: blocker.identifier,
        title: blocker.title,
        state: normalize_state(blocker.state),
    }
}

fn normalize_parent_id(parent: Option<&LinearParentNode>) -> Option<String> {
    parent.map(|parent| parent.id.clone())
}

fn normalize_parent(parent: Option<LinearParentNode>) -> Option<TrackerIssueRef> {
    let parent = parent?;
    let identifier = parent.identifier?;
    let state = parent.state.map(|state| {
        (
            state.name,
            TrackerIssueStateKind::from_tracker_type(state.kind),
        )
    });
    Some(TrackerIssueRef {
        id: parent.id,
        identifier,
        title: parent.title,
        url: parent.url,
        state: state
            .as_ref()
            .map(|state| state.0.clone())
            .unwrap_or_else(|| "unknown".to_string()),
        state_kind: state
            .map(|state| state.1)
            .unwrap_or_else(|| TrackerIssueStateKind::Unknown("unknown".to_owned())),
    })
}

fn normalize_project_milestone(
    milestone: Option<LinearProjectMilestoneNode>,
) -> Option<TrackerProjectMilestone> {
    milestone.map(|milestone| TrackerProjectMilestone {
        id: milestone.id,
        name: milestone.name,
    })
}

fn normalize_sub_issues(children: Vec<LinearChildNode>) -> Vec<TrackerIssueRef> {
    let mut sub_issues = children
        .into_iter()
        .map(|child| {
            let state = child.state;
            TrackerIssueRef {
                id: child.id,
                identifier: child.identifier,
                title: child.title,
                url: child.url,
                state: state.name,
                state_kind: TrackerIssueStateKind::from_tracker_type(state.kind),
            }
        })
        .collect::<Vec<_>>();
    sub_issues.sort_by(|left, right| left.identifier.cmp(&right.identifier));
    sub_issues.dedup_by(|left, right| left.id == right.id);
    sub_issues
}

const LINEAR_MAX_PRIORITY: u64 = 4;

fn normalize_priority(priority: f64) -> Result<Option<u8>, LinearError> {
    if !priority.is_finite() || priority < 0.0 {
        return Err(LinearError::InvalidResponse(format!(
            "Linear priority must be a finite non-negative number, got {priority}"
        )));
    }

    let rounded = priority.trunc();
    if (priority - rounded).abs() > f64::EPSILON {
        return Err(LinearError::InvalidResponse(format!(
            "Linear priority must be an integer value, got {priority}"
        )));
    }

    match rounded as u64 {
        0 => Ok(None),
        value if value <= LINEAR_MAX_PRIORITY => Ok(Some(value as u8)),
        value => Err(LinearError::InvalidResponse(format!(
            "Linear priority must be between 0 and {LINEAR_MAX_PRIORITY}, got {value}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::super::graphql::LinearAttachmentNode;
    use super::{is_canonical_github_pr_url, normalize_pr_urls, normalize_priority};

    #[test]
    fn priority_zero_becomes_none() {
        assert_eq!(
            normalize_priority(0.0).expect("priority should normalize"),
            None
        );
    }

    #[test]
    fn fractional_priority_is_rejected() {
        assert!(normalize_priority(1.5).is_err());
    }

    #[test]
    fn linear_priority_is_preserved_for_prompt_consumers() {
        assert_eq!(
            normalize_priority(1.0).expect("priority should normalize"),
            Some(1)
        );
        assert_eq!(
            normalize_priority(4.0).expect("priority should normalize"),
            Some(4)
        );
    }

    #[test]
    fn undocumented_linear_priority_values_are_rejected() {
        assert!(normalize_priority(5.0).is_err());
    }

    #[test]
    fn github_pr_url_matching_supports_configured_enterprise_authorities() {
        assert!(is_canonical_github_pr_url(
            "https://github.com/kumanday/OpenSymphony/pull/155"
        ));
        assert!(is_canonical_github_pr_url(
            "https://github.enterprise.example/kumanday/OpenSymphony/pull/155"
        ));
        assert!(!is_canonical_github_pr_url(
            "https://github.com/kumanday/OpenSymphony/wiki/pull/155"
        ));
        assert!(!is_canonical_github_pr_url(
            "https://github.com/kumanday/OpenSymphony/pull/not-a-number"
        ));
        assert!(!is_canonical_github_pr_url(
            "http://github.enterprise.example/kumanday/OpenSymphony/pull/155"
        ));
    }

    #[test]
    fn canonical_pull_request_normalization_retains_all_attachments() {
        let urls = normalize_pr_urls(vec![
            LinearAttachmentNode {
                title: None,
                url: "https://github.com/kumanday/OpenSymphony/pull/12".to_owned(),
                source_type: Some("github".to_owned()),
            },
            LinearAttachmentNode {
                title: None,
                url: "https://github.com/kumanday/OpenSymphony/pull/34".to_owned(),
                source_type: Some("github".to_owned()),
            },
            LinearAttachmentNode {
                title: None,
                url: "https://github.com/kumanday/OpenSymphony/pull/233".to_owned(),
                source_type: Some("api".to_owned()),
            },
            LinearAttachmentNode {
                title: None,
                url: "https://github.com/kumanday/OpenSymphony/pull/235".to_owned(),
                source_type: Some("oauthClient".to_owned()),
            },
            LinearAttachmentNode {
                title: None,
                url: "https://github.com/kumanday/OpenSymphony/issues/234".to_owned(),
                source_type: Some("api".to_owned()),
            },
        ]);
        assert_eq!(urls.len(), 3);
        assert_eq!(urls[0], "https://github.com/kumanday/OpenSymphony/pull/12");
        assert_eq!(urls[1], "https://github.com/kumanday/OpenSymphony/pull/34");
        assert_eq!(urls[2], "https://github.com/kumanday/OpenSymphony/pull/233");
    }
}
