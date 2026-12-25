"""Inspect PRs read-only. Only the trusted default-branch workflow passes --apply."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

CHECK = "code-review-clean"
ACTIONS_APP = 15368
CODEX_APP = 1144995
CODEX_BOT = 199175422
CLAUDE_WORKFLOW = "claude-code-review.yml"
CLAUDE_JOB = "claude-review"
# Step results come from the run itself. Any workflow can post a comment as github-actions[bot].
CLAUDE_POSTED = "Post the review summary"
CLAUDE_CLEAN = "Confirm a clean review"
PROVIDERS = {"codex": "Codex", "claude": "Claude"}
PENDING = "awaiting review"
SUMMARY = "<!-- codex-pull-request-review-summary -->"
STATE = re.compile(r"<!-- codex-review-state:v1 (.+) -->")
PROTECTED = (
    ".github/",
    ".agents/skills/",
    "crates/opensymphony-cli/src/auto_merge.",
    "crates/opensymphony-cli/src/claude_",
    "crates/opensymphony-cli/src/update_repo.rs",
    "WORKFLOW.md",
    "config.yaml",
    ".mcp.json",
)
# Agents and the Claude reviewer load these from the base branch, at any depth.
PROTECTED_NAMES = {"agents.md", "claude.md", "claude.local.md", ".claude", ".claude.json"}
QUERY = """
query($owner:String!, $repo:String!, $number:Int!) {
  repository(owner:$owner,name:$repo) {
    defaultBranchRef { name target { oid } }
    pullRequest(number:$number) {
      state isDraft isCrossRepository baseRefName baseRefOid headRefOid changedFiles
      headRepository { nameWithOwner }
      mergeStateStatus reviewDecision autoMergeRequest { enabledAt }
      labels(first:100) { pageInfo { hasNextPage } nodes { name } }
      reviews(first:100) {
        pageInfo { hasNextPage }
        nodes { state author { __typename } submittedAt updatedAt body }
      }
      latestReviews(first:100) { pageInfo { hasNextPage } nodes { state } }
      reviewThreads(first:100) { pageInfo { hasNextPage } nodes { isResolved } }
      comments(first:100) {
        pageInfo { hasNextPage }
        nodes { fullDatabaseId updatedAt isMinimized lastEditedAt editor { ... on Bot { databaseId } } }
      }
      timelineItems(last:100,itemTypes:[LABELED_EVENT]) {
        nodes { ... on LabeledEvent { createdAt label { name } } }
      }
    }
  }
}
"""


def api(endpoint, method="GET", data=None, pages=False):
    cmd = ["gh", "api", endpoint, "-X", method]
    if pages:
        cmd.extend(["--paginate", "--slurp"])
    if data is not None:
        cmd.extend(["--input", "-"])
    response = subprocess.run(
        cmd, input=json.dumps(data), capture_output=True, text=True, timeout=45, check=True
    )
    result = json.loads(response.stdout)
    if endpoint == "graphql" and result.get("errors"):
        raise ValueError("incomplete GraphQL result")
    if pages:
        return [item for page in result for item in page]
    return result


def unique_fields(items):
    result = dict(items)
    if len(items) != len(result):
        raise ValueError("duplicate field")
    return result


def claude_review(base, number, pr):
    """Read the latest Claude scan of this head from its workflow run."""
    head = pr["headRefOid"]
    # A pull_request run uses the workflow file as merged with the PR, so the PR must not change it.
    files = api(f"{base}/pulls/{number}/files?per_page=100", pages=True)
    if len(files) != pr["changedFiles"]:
        return "incomplete diff", None
    path = f".github/workflows/{CLAUDE_WORKFLOW}"
    if any(path in (f["filename"], f.get("previous_filename")) for f in files):
        return "PR changes the review workflow", None
    requests = [
        e["createdAt"] for e in pr["timelineItems"]["nodes"] if e["label"]["name"].lower() == "review-this"
    ]
    if len(requests) > 7:
        return "scan limit", None

    query = f"head_sha={head}&event=pull_request&per_page=100"
    found = api(f"{base}/actions/workflows/{CLAUDE_WORKFLOW}/runs?{query}")
    if found["total_count"] != len(found["workflow_runs"]):
        return "incomplete evidence", None
    # The title names the PR and target. Runs for drafts and other labels are skipped.
    title = f"Claude Code review #{number} into {pr['baseRefName']}"
    scans = [
        r
        for r in found["workflow_runs"]
        if r["display_title"] == title and r["head_sha"] == head and r["conclusion"] != "skipped"
    ]
    if not scans:
        return PENDING, None
    # Another PR with this head could run a different workflow file that prints the same title.
    # GitHub lists a run's open PRs, so the list is empty only after a PR closes.
    for r in scans:
        owners = {(p["number"], p["base"]["ref"]) for p in r["pull_requests"]}
        if owners != {(number, pr["baseRefName"])} and (owners or pr["state"] == "OPEN"):
            return "ambiguous review run", None
    scan = max(scans, key=lambda r: (r["run_started_at"], r["id"]))
    if scan["status"] != "completed":
        return PENDING, None
    jobs = [
        j
        for j in api(f"{base}/actions/runs/{scan['id']}/jobs?per_page=100")["jobs"]
        if j["name"] == CLAUDE_JOB
    ]
    if len(jobs) != 1 or jobs[0]["head_sha"] != head:
        return "review failed or unknown", None
    started = jobs[0]["started_at"]
    if any(requested > started for requested in requests):
        return PENDING, None
    results = {
        name: [s["conclusion"] for s in jobs[0]["steps"] if s["name"] == name]
        for name in (CLAUDE_POSTED, CLAUDE_CLEAN)
    }
    if (
        scan["conclusion"] != "success"
        or jobs[0]["conclusion"] != "success"
        or results[CLAUDE_POSTED] != ["success"]
    ):
        return "review failed or unknown", None
    if results[CLAUDE_CLEAN] != ["success"]:
        return "review findings", None
    # The scan reads its input at the start, so later feedback is unreviewed.
    return None, (started, jobs[0]["completed_at"])


def codex_review(pr, comments):
    """Read the structured summary that the Codex App maintains."""
    summaries = [c for c in comments if c["user"]["id"] == CODEX_BOT and c["body"].startswith(SUMMARY)]
    if not summaries:
        return PENDING, None
    if len(summaries) != 1:
        return "ambiguous Codex summary", None
    comment = summaries[0]
    # REST identifies the originating App. GraphQL also identifies the last editor.
    node = next((n for n in pr["comments"]["nodes"] if n["fullDatabaseId"] == str(comment["id"])), None)
    if (
        comment["user"]["type"] != "Bot"
        or (comment.get("performed_via_github_app") or {}).get("id") != CODEX_APP
        or not node
        or node["isMinimized"] is not False
        or node["updatedAt"] != comment["updated_at"]
        or (node["lastEditedAt"] and (node["editor"] or {}).get("databaseId") != CODEX_BOT)
    ):
        return "untrusted or changing summary", None
    requests = [c for c in comments if c["body"].strip() == "@codex review"]
    if len(requests) > 7:
        return "scan limit", None
    if any(c["updated_at"] >= node["updatedAt"] for c in requests):
        return PENDING, None
    body = comment["body"].splitlines()
    try:
        if body[0] != SUMMARY or comment["body"].count("<!-- codex-review-state:") != 1:
            raise ValueError
        state = json.loads(STATE.fullmatch(body[1]).group(1), object_pairs_hook=unique_fields)
        code = state["code_review"]
        if code["status"] in ("pending", "in_progress", "queued", "running"):
            return PENDING, None
        if code["status"] != "completed":
            return "review failed or unknown", None
        if code["commit_sha"] != pr["headRefOid"]:
            return "stale review", None
        if code["has_any_findings"] is not False or code["has_unresolved_findings"] is not False:
            return "review findings", None
    except (ValueError, AttributeError, IndexError, KeyError, TypeError):
        return "malformed review", None

    return None, (node["updatedAt"], node["updatedAt"])


def review(provider, base, number, pr, comments):
    """Return a reason to withhold success, or when a verified review took its input and finished."""
    if any(
        pr[key]["pageInfo"]["hasNextPage"] is not False
        for key in ("comments", "reviews", "latestReviews", "reviewThreads", "labels")
    ):
        return "incomplete evidence", None
    if any(t["isResolved"] is not True for t in pr["reviewThreads"]["nodes"]):
        return "unresolved thread", None
    if pr["reviewDecision"] == "CHANGES_REQUESTED" or any(
        r["state"] == "CHANGES_REQUESTED" for r in pr["latestReviews"]["nodes"]
    ):
        return "changes requested", None

    if {(str(c["id"]), c["updated_at"]) for c in comments} != {
        (c["fullDatabaseId"], c["updatedAt"]) for c in pr["comments"]["nodes"]
    }:
        return "comments changed while checking", None

    if provider == "claude":
        return claude_review(base, number, pr)
    return codex_review(pr, comments)


def protected(rules, required):
    """Require active, app-bound ruleset checks and resolved conversations."""
    checks = set()
    conversations = False
    for rule in rules:
        params = rule.get("parameters", {})
        if rule["type"] == "pull_request" and params.get("required_review_thread_resolution") is True:
            conversations = True
        if (
            rule["type"] == "required_status_checks"
            and params["strict_required_status_checks_policy"] is True
        ):
            checks.update(
                c["context"]
                for c in params["required_status_checks"]
                if c.get("integration_id") == ACTIONS_APP
            )
    return conversations and (set(required) | {CHECK}) <= checks


def status(pr, number, runs, required):
    head = pr["headRefOid"]
    for name in required:
        matches = [r for r in runs if r["name"] == name]
        if len(matches) != 1:
            return "missing or ambiguous check"
        run = matches[0]
        if (
            run["head_sha"] != head
            or run["app"]["id"] != ACTIONS_APP
            or run["status"] != "completed"
            or run["conclusion"] != "success"
            or (name == CHECK and run["external_id"] != f"opensymphony:{number}")
        ):
            return "checks not green"
    return None


def eligibility(pr, comments, files, when):
    started, finished = when
    labels = {item["name"].lower() for item in pr["labels"]["nodes"]}
    if pr["isDraft"] is not False or labels & {"human-review", "do-not-merge"}:
        return "draft or human hold"
    if pr["autoMergeRequest"] or pr["mergeStateStatus"] != "CLEAN":
        return "GitHub merge requirements pending or already enrolled"
    if pr["reviewDecision"] not in (None, "APPROVED"):
        return "review decision pending"
    if len(files) != pr["changedFiles"] or any(
        path.startswith(PROTECTED) or PROTECTED_NAMES & set(path.casefold().split("/"))
        for f in files
        for path in (f["filename"], f.get("previous_filename", ""))
    ):
        return "enforcement changes or incomplete diff"
    if any(c["user"]["type"] == "User" and c["updated_at"] >= started for c in comments):
        return "new feedback"
    # Review summaries can contain feedback without any inline thread or issue comment.
    if any(
        (r["author"] or {}).get("__typename") != "Bot"
        and r["state"] != "DISMISSED"
        and r["body"].strip()
        and max(r["submittedAt"] or "", r["updatedAt"]) >= started
        for r in pr["reviews"]["nodes"]
    ):
        return "new review feedback"
    if "symphony" in labels:
        ready = any(
            e["label"]["name"].lower() == "symphony-ready" and e["createdAt"] > finished
            for e in pr["timelineItems"]["nodes"]
        )
        if "symphony-ready" not in labels or not ready:
            return "awaiting worker sweep"
    return None


def publish(base, number, head, runs, reason, provider):
    key = f"opensymphony:{number}"
    existing = next(
        (
            r
            for r in runs
            if r["name"] == CHECK
            and r["app"]["id"] == ACTIONS_APP
            and r["head_sha"] == head
            and r["external_id"] == key
        ),
        None,
    )
    verdict = "failure" if reason else "success"
    title = reason or f"Clean {PROVIDERS[provider]} review on the current commit"
    payload = {"status": "completed", "conclusion": verdict, "output": {"title": title, "summary": title}}
    if reason == PENDING:
        if existing and existing["status"] == "in_progress":
            return
        # A new request supersedes a completed check. Never carry a success forward.
        existing = None
        payload = {"status": "in_progress", "output": payload["output"]}
    elif existing and existing["conclusion"] == verdict:
        return
    if existing:
        api(f"{base}/check-runs/{existing['id']}", "PATCH", payload)
    else:
        api(f"{base}/check-runs", "POST", dict(payload, name=CHECK, head_sha=head, external_id=key))


def reconcile(repo, number, required, apply, provider="codex"):
    owner, name = repo.split("/")
    base = f"repos/{repo}"

    def snapshot():
        variables = {"owner": owner, "repo": name, "number": number}
        result = api("graphql", "POST", {"query": QUERY, "variables": variables})["data"]["repository"]
        pr = result["pullRequest"]
        default = result["defaultBranchRef"]
        if apply and (
            default["target"]["oid"] != os.environ["GITHUB_SHA"]
            or f"refs/heads/{default['name']}" != os.environ["GITHUB_REF"]
            or pr["state"] != "OPEN"
            or pr["baseRefName"] != "develop"
            or pr["isCrossRepository"] is not False
            or not pr["headRepository"]
            or pr["headRepository"]["nameWithOwner"] != repo
        ):
            return None
        return pr

    pr = snapshot()
    if not pr:
        return "ineligible PR or stale workflow revision"
    head = pr["headRefOid"]
    comments_url = f"{base}/issues/{number}/comments?per_page=100"
    checks_url = f"{base}/commits/{head}/check-runs?per_page=100&filter=latest"
    comments = api(comments_url, pages=True)
    reason, when = review(provider, base, number, pr, comments)
    runs = api(checks_url)
    if not apply:
        return {
            "head": head,
            "state": pr["state"],
            "review": reason or "clean",
            "checks": [r["name"] for r in runs["check_runs"] if r["conclusion"] == "success"],
        }
    if runs["total_count"] != len(runs["check_runs"]):
        return "incomplete checks"
    publish(base, number, head, runs["check_runs"], reason, provider)
    if reason:
        return reason
    blocked = status(pr, number, runs["check_runs"], required)
    if blocked:
        return blocked
    if not protected(api(f"{base}/rules/branches/develop?per_page=100", pages=True), required):
        return "required protection missing"
    files = api(f"{base}/pulls/{number}/files?per_page=100", pages=True)
    blocked = eligibility(pr, comments, files, when)
    if blocked:
        return blocked

    # Require a second consistent read, including our own check on this head.
    runs = api(checks_url)
    if runs["total_count"] != len(runs["check_runs"]):
        return "incomplete checks"
    blocked = status(pr, number, runs["check_runs"], [*required, CHECK])
    if blocked:
        return blocked
    comments = api(comments_url, pages=True)
    current = snapshot()
    if not current or current["headRefOid"] != head or current["baseRefOid"] != pr["baseRefOid"]:
        return "changed revision"
    reason, when = review(provider, base, number, current, comments)
    if reason:
        publish(base, number, head, runs["check_runs"], reason, provider)
        return reason
    blocked = eligibility(current, comments, files, when)
    if blocked:
        return blocked

    # No persistent enrollment. GitHub rejects any later push and enforces its rules atomically.
    merged = api(f"{base}/pulls/{number}/merge", "PUT", {"sha": head, "merge_method": "squash"})
    if merged["merged"] is not True:
        raise ValueError("merge rejected")
    return "merged"


def marker(prompt, key):
    values = [line.strip() for line in prompt if line.strip().startswith(key)]
    if len(values) != 1 or not (found := re.fullmatch(re.escape(key) + r" `([^`]+)`", values[0])):
        raise ValueError(f"WORKFLOW.md needs exactly one '{key}' marker")
    return found.group(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pr", type=int, help="inspect a single PR, including a closed example")
    parser.add_argument("--apply", action="store_true", help="trusted workflow only")
    args = parser.parse_args()
    policy = json.loads(
        Path(".github/opensymphony-auto-merge.json").read_text(), object_pairs_hook=unique_fields
    )
    required = policy["required_checks"]
    if args.apply:
        if policy["mode"] == "manual":
            return 0
        if (
            policy["mode"] != "review-gated"
            or set(policy) != {"mode", "required_checks"}
            or not isinstance(required, list)
            or not required
            or len(set(required)) != len(required)
            or any(not isinstance(c, str) or not c or c != c.strip() or c == CHECK for c in required)
            or os.environ.get("GITHUB_ACTIONS") != "true"
            or args.pr is not None
        ):
            raise ValueError("invalid policy or execution environment")
    prompt = Path("WORKFLOW.md").read_text().splitlines()
    if args.apply and marker(prompt, "Target branch:") != "develop":
        raise ValueError("the gate only merges into develop")
    provider = marker(prompt, "Active review provider:")
    if provider not in PROVIDERS:
        raise ValueError(f"the gate cannot verify reviews from '{provider}'")
    repo = os.environ["GITHUB_REPOSITORY"]
    numbers = (
        [args.pr]
        if args.pr
        else [
            p["number"] for p in api(f"repos/{repo}/pulls?base=develop&state=open&per_page=100", pages=True)
        ]
    )
    failed = False
    for number in numbers:
        try:
            print(number, json.dumps(reconcile(repo, number, required, args.apply, provider)))
        except (subprocess.SubprocessError, ValueError, KeyError, TypeError, AttributeError):
            print(number, "could not verify gate evidence", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
