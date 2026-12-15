"""Deterministic snapshots. No network, credentials or GitHub mutations."""

from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

import review_gate as gate

REPO = "owner/project"
HEAD = "a" * 40
CHECKS = ["rust", "acp-windows", "typescript"]
WHEN = "2026-01-01T00:00:00Z"
AFTER = "2026-01-02T00:00:00Z"


def nodes(*items):
    return {"nodes": list(items), "pageInfo": {"hasNextPage": False}}


def summary(**changes):
    review = dict(commit_sha=HEAD, status="completed", has_any_findings=False, has_unresolved_findings=False)
    review.update(changes)
    state = json.dumps({"code_review": review})
    return gate.SUMMARY + "\n<!-- codex-review-state:v1 " + state + " -->\n"


class GateTest(unittest.TestCase):
    def setUp(self):
        self.comment = dict(
            id=1,
            user={"id": gate.CODEX_BOT, "type": "Bot"},
            performed_via_github_app={"id": gate.CODEX_APP},
            updated_at=WHEN,
            body=summary(),
        )
        self.comments = [self.comment]
        node = dict(
            fullDatabaseId="1",
            updatedAt=WHEN,
            isMinimized=False,
            lastEditedAt=WHEN,
            editor={"databaseId": gate.CODEX_BOT},
        )
        self.pr = dict(
            state="OPEN",
            baseRefName="develop",
            baseRefOid="b" * 40,
            headRefOid=HEAD,
            isCrossRepository=False,
            headRepository={"nameWithOwner": REPO},
            changedFiles=1,
            mergeStateStatus="CLEAN",
            isDraft=False,
            autoMergeRequest=None,
            labels=nodes(),
            latestReviews=nodes(),
            reviews=nodes(),
            reviewDecision=None,
            comments=nodes(node),
            reviewThreads=nodes(),
            timelineItems=nodes(),
        )
        self.files = [{"filename": "README.md"}]
        self.rules = [
            dict(type="pull_request", parameters={"required_review_thread_resolution": True}),
            dict(
                type="required_status_checks",
                parameters={
                    "strict_required_status_checks_policy": True,
                    "required_status_checks": [
                        dict(context=n, integration_id=gate.ACTIONS_APP) for n in CHECKS + [gate.CHECK]
                    ],
                },
            ),
        ]
        self.runs = [
            dict(
                name=n, head_sha=HEAD, status="completed", conclusion="success", app={"id": gate.ACTIONS_APP}
            )
            for n in CHECKS
        ]
        self.writes = []
        self.snapshots = 0
        self.check_reads = 0
        self.on_ci_refresh = lambda: None
        self.on_second = lambda: None
        self.default = {"name": "main", "target": {"oid": "c" * 40}}

    def api(self, path, method="GET", data=None, pages=False):
        if path == "graphql":
            self.snapshots += 1
            if self.snapshots == 2:
                self.on_second()
            return {
                "data": {"repository": {"defaultBranchRef": self.default, "pullRequest": deepcopy(self.pr)}}
            }
        if method != "GET":
            self.writes.append((method, path, data))
            if path.endswith("/merge"):
                return {"merged": True}
            if method == "POST":
                self.runs.append(dict(id=100, app={"id": gate.ACTIONS_APP}, **data))
            return {}
        if "/comments?" in path:
            return deepcopy(self.comments)
        if "/files?" in path:
            return self.files
        if "/rules/branches/" in path:
            return self.rules
        if "/check-runs?" in path:
            self.check_reads += 1
            if self.check_reads == 2:
                self.on_ci_refresh()
            return {"check_runs": deepcopy(self.runs), "total_count": len(self.runs)}
        self.fail(path)

    def run_gate(self, apply=True):
        with (
            patch.object(gate, "api", self.api),
            patch.dict(os.environ, GITHUB_REF="refs/heads/main", GITHUB_SHA="c" * 40),
        ):
            return gate.reconcile(REPO, 1, CHECKS, apply)

    def assert_held(self):
        self.assertNotEqual(self.run_gate(), "merged")
        self.assertFalse(any(call[0] == "PUT" for call in self.writes))

    def test_clean_current_head_publishes_once_and_squashes_exact_sha(self):
        self.assertEqual(self.run_gate(), "merged")
        self.assertEqual(len(self.writes), 2)
        self.assertEqual(self.writes[0][2]["head_sha"], HEAD)
        self.assertEqual(self.writes[0][2]["conclusion"], "success")
        self.assertEqual(
            self.writes[1],
            ("PUT", "repos/owner/project/pulls/1/merge", {"sha": HEAD, "merge_method": "squash"}),
        )

    def test_audit_never_writes(self):
        self.pr["state"] = "MERGED"
        self.assertEqual(self.run_gate(False)["review"], "clean")
        self.comment["body"] = summary(commit_sha="d" * 40)
        self.assertEqual(self.run_gate(False)["review"], "stale review")
        self.assertFalse(self.writes)

    def test_only_verified_unique_clean_summary_counts(self):
        for body in [
            "👍",
            "all good",
            gate.SUMMARY,
            summary(status="failed"),
            summary(status="pending"),
            summary(commit_sha=HEAD[:7]),
            summary(has_any_findings=0),
            summary(has_unresolved_findings=True),
            summary().replace('"status"', '"status":"failed","status"'),
            summary() * 2,
        ]:
            with self.subTest(body=body):
                self.comment["body"] = body
                self.assertIsNotNone(gate.review(self.pr, self.comments)[0])
        self.comment["body"] = summary()
        for changes in [
            dict(user={"id": 1, "type": "Bot"}),
            dict(performed_via_github_app=None),
            dict(updated_at=AFTER),
            dict(performed_via_github_app={"id": 1}),
        ]:
            self.assertIsNotNone(gate.review(self.pr, [self.comment | changes])[0])
        self.pr["comments"]["nodes"][0]["editor"] = {"databaseId": 7}
        self.assert_held()

    def test_pending_publishes_in_progress(self):
        self.comment["body"] = summary(status="in_progress")
        self.assert_held()
        self.assertEqual(self.writes[0][2]["status"], "in_progress")
        self.assertNotIn("conclusion", self.writes[0][2])

    def test_pending_request_and_ninth_scan(self):
        for i in range(2, 10):
            self.comments.append(
                dict(
                    id=i,
                    user={"id": 2, "type": "User"},
                    body="@codex review",
                    updated_at="2025-12-01T00:00:00Z",
                )
            )
            self.pr["comments"]["nodes"].append(
                dict(fullDatabaseId=str(i), updatedAt=self.comments[-1]["updated_at"])
            )
            self.assertEqual(gate.review(self.pr, self.comments)[0], None if i < 9 else "scan limit")
        self.comments.pop()
        self.pr["comments"]["nodes"].pop()
        self.comments[-1]["updated_at"] = self.pr["comments"]["nodes"][-1]["updatedAt"] = AFTER
        self.assertEqual(gate.review(self.pr, self.comments)[0], gate.PENDING)

    def test_changes_during_final_read(self):
        for changes in [
            dict(headRefOid="d" * 40),
            dict(baseRefOid="e" * 40),
            dict(baseRefName="main"),
            dict(baseRefName="release/v1"),
            dict(isDraft=True),
            dict(isCrossRepository=True),
            dict(headRepository=None),
            dict(autoMergeRequest={"enabledAt": WHEN}),
            dict(mergeStateStatus="BLOCKED"),
            dict(reviewDecision="CHANGES_REQUESTED"),
            dict(latestReviews=nodes({"state": "CHANGES_REQUESTED"})),
            dict(reviewThreads=nodes({"isResolved": False})),
            dict(comments=nodes()),
            dict(labels=nodes({"name": "Human-Review"})),
            dict(labels=nodes({"name": "do-not-merge"})),
            dict(labels=nodes({"name": "symphony"})),
        ]:
            with self.subTest(changes=changes):
                self.setUp()
                self.on_second = lambda: self.pr.update(changes)
                self.assert_held()

    def test_check_races_and_ambiguous_checks(self):
        for change in [
            dict(conclusion="failure"),
            dict(conclusion="skipped"),
            dict(status="queued"),
            dict(head_sha="d" * 40),
            dict(app={"id": 2}),
            dict(name="acp-windows"),
        ]:
            with self.subTest(change=change):
                self.setUp()
                self.on_ci_refresh = lambda: self.runs[0].update(change)
                self.assert_held()
                self.assertEqual(self.check_reads, 2)
        self.setUp()
        self.runs.pop()
        self.assert_held()

    def test_stale_workflow_revision_and_fork_never_write(self):
        self.default["target"]["oid"] = "f" * 40
        self.assert_held()
        self.default["target"]["oid"] = "c" * 40
        self.pr["isCrossRepository"] = True
        self.assert_held()
        self.assertFalse(self.writes)

    def test_failed_rereview_revokes_success(self):
        self.runs.append(
            dict(
                name=gate.CHECK,
                id=99,
                app={"id": gate.ACTIONS_APP},
                head_sha=HEAD,
                status="completed",
                conclusion="success",
                external_id="opensymphony:1",
            )
        )
        self.comment["body"] = summary(has_any_findings=True)
        self.assert_held()
        self.assertEqual(self.writes[0][:2], ("PATCH", "repos/owner/project/check-runs/99"))
        self.assertEqual(self.writes[0][2]["conclusion"], "failure")

    def test_incomplete_or_untrusted_protection(self):
        self.rules[-1]["parameters"]["required_status_checks"][-1]["integration_id"] = 2
        self.assert_held()
        self.rules.clear()
        self.assert_held()

    def test_managed_readiness_must_follow_review(self):
        self.pr["labels"] = nodes({"name": "symphony"}, {"name": "symphony-ready"})
        event = {"label": {"name": "symphony-ready"}, "createdAt": WHEN}
        self.pr["timelineItems"] = nodes(event)
        self.assert_held()
        event["createdAt"] = AFTER
        self.assertEqual(self.run_gate(), "merged")

    def test_manual_policy_never_queries_github(self):
        with (
            patch.object(gate, "api") as api,
            patch("sys.argv", ["gate", "--apply"]),
            patch.object(gate.Path, "read_text", return_value='{"mode":"manual","required_checks":[]}'),
        ):
            self.assertEqual(gate.main(), 0)
            api.assert_not_called()

    def test_new_human_comment(self):
        self.comments.append(dict(id=2, user={"id": 2, "type": "User"}, body="hold", updated_at=AFTER))
        self.pr["comments"]["nodes"].append(dict(fullDatabaseId="2", updatedAt=AFTER))
        self.assert_held()

    def test_new_human_review_summary_during_final_read(self):
        review = dict(
            author={"__typename": "User"},
            submittedAt=AFTER,
            updatedAt=AFTER,
            state="COMMENTED",
            body="Please hold for a migration fix.",
        )
        self.on_second = lambda: self.pr.update(reviews=nodes(review))
        self.assert_held()
        self.assertEqual(self.snapshots, 2)

    def test_edited_review_and_older_feedback(self):
        earlier = "2025-12-01T00:00:00Z"
        review = dict(
            author={"__typename": "User"},
            submittedAt=earlier,
            updatedAt=AFTER,
            state="COMMENTED",
            body="New blocker",
        )
        self.pr["reviews"] = nodes(review)
        self.assert_held()
        review["updatedAt"] = earlier
        self.assertEqual(self.run_gate(), "merged")
        self.writes.clear()
        self.pr["reviews"]["pageInfo"]["hasNextPage"] = True
        self.assert_held()

    def test_scoped_guidance_added_or_renamed(self):
        for path in ["examples/target-repo/AGENTS.md", "packages/ui-core/AGENTS.md"]:
            for field in ["filename", "previous_filename"]:
                with self.subTest(path=path, field=field):
                    self.setUp()
                    self.files[0][field] = path
                    self.assert_held()

    def test_manual_paths_and_incomplete_evidence(self):
        self.files[0]["previous_filename"] = ".github/workflows/ci.yml"
        self.assert_held()
        self.files = [{"filename": "WORKFLOW.md"}]
        self.assert_held()
        self.files.clear()
        self.assert_held()
        self.pr["reviewThreads"]["pageInfo"]["hasNextPage"] = True
        self.assertIsNotNone(gate.review(self.pr, self.comments)[0])


class PushSkillTest(unittest.TestCase):
    def test_missing_label_fallback_is_manual_only(self):
        # Exercise the command that workers copy, with no token or real gh calls.
        skill = Path(__file__).resolve().parents[2] / ".agents/skills/push/SKILL.md"
        snippet = skill.read_text().split('if [ -z "$pr_state" ]; then', 1)[1].split("\nelse\n", 1)[0]
        mock = """
gh() {
    if [ "$1" = api ]; then
        echo "$labels_result"
        exit "$query_status"
    fi
    echo "$@"
    return "$create_status"
}
"""
        for mode, labels, query, creation, expected, success in [
            ("manual", "", 0, 0, "pr create --base", True),
            ("manual", "symphony", 0, 0, "pr create --label symphony", True),
            ("review-gated", "symphony", 0, 0, "pr create --label symphony", True),
            ("review-gated", "", 0, 0, "", False),
            ("", "", 0, 0, "", False),
            ("manual", "", 1, 0, "", False),
            ("manual", "symphony", 0, 1, "pr create --label symphony", False),
        ]:
            with self.subTest(mode=mode, labels=labels, query=query, creation=creation):
                result = subprocess.run(
                    ["sh", "-c", mock + snippet],
                    capture_output=True,
                    text=True,
                    env=dict(
                        PATH="/usr/bin:/bin",
                        merge_mode=mode,
                        labels_result=labels,
                        query_status=str(query),
                        create_status=str(creation),
                    ),
                )
                self.assertEqual(result.returncode == 0, success)
                self.assertEqual(result.stdout.count("pr create"), int(bool(expected)))
                self.assertTrue(result.stdout.startswith(expected))


if __name__ == "__main__":
    unittest.main()
