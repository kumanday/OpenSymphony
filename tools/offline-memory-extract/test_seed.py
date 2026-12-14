"""Hermetic v4 CLI test. Fixtures and model traffic stay on loopback."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from threading import Thread

from combine import combine
import unittest
from unittest.mock import patch
from extract import extract
from http.server import BaseHTTPRequestHandler, HTTPServer


class Model(BaseHTTPRequestHandler):
    calls = 0

    def log_message(self, *_args):
        pass

    def do_POST(self):
        Model.calls += 1
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert request["model"] == "fixture" and "tools" not in request
        assert self.headers["Authorization"] == "Bearer local-fixture"
        if Model.calls == 2:
            time.sleep(1.25)
            return
        lesson = dict(kind="warning", finding="Preserve diagnostics when the parser falls back",
                      applies_when="parsing unsupported syntax", why=None,
                      next_check="Run the fallback regression test", quote="Parser fallback keeps diagnostics")
        body = json.dumps(dict(choices=[dict(message=dict(content=json.dumps(lesson)))],
                               usage=dict(prompt_tokens=210, completion_tokens=51))).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def archive(folder, missing_pr=False):
    folder.mkdir()
    records = []
    for n in range(1, 4):
        key = f"APP-{n}"
        issue = dict(issue_key=key, concept_id="issues/" + key, concept_type="issue-capsule",
                     title=f"Handle parser failure {n}", labels=[], tags=[], areas=[],
                     area_source_ids={}, capsule_path=f"issues/{key}.md", visibility="private",
                     source_hash=f"fixture-{n}", warning_count=0, docs_sync_status="pending",
                     completion_time="2024-01-01T00:00:00Z", captured_at="2024-01-02T00:00:00Z",
                     changed_files=["src/lib.rs"], scope_refs=[], source_scope_refs={}, source_refs=[],
                     links=[], citations=[], freshness="current", warnings=[], body="# Parser")
        pr = dict(number=n, url=f"https://github.com/team/app/pull/{n}",
                  title="Parser fallback keeps diagnostics")
        records.append(dict(owner="source", repository="github:team/app", archived=True,
                            capture=dict(issue=issue, prs=[] if missing_pr and n==2 else [pr], blocked_by=[])))
    raw = json.dumps(records).encode()
    (folder / "records.json").write_bytes(raw)
    (folder / "manifest.json").write_text(json.dumps(
        dict(version=1, repository="github:team/app", issues=3,
             files={"records.json": hashlib.sha256(raw).hexdigest()})))


class SeedTest(unittest.TestCase):
    def test_owned_local_export_is_readable_by_repository(self):
        binary = Path(os.environ.get("OPENSYMPHONY_BIN", "target/debug/opensymphony")).resolve()
        repo = "github:repository:team/app"
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            database = root / "source" / "memory.duckdb"
            database.parent.mkdir()
            database.touch()
            tables = {
                "issues": [dict(issue_key="APP-1", title="Local capture",
                                body="## Outcome\\nRetain the check", visibility="private",
                                source_hash="hash", docs_sync_status="pending",
                                captured_at="2026-01-01T00:00:00Z", archive_status="archived",
                                source_ids_json='["__live_capture__"]', scope_refs_json="[]")],
                "source_scope_refs": [dict(concept_id="issues/APP-1", source_id="__live_capture__",
                                           scope_kind="work_item",scope_id="APP-1")],
            }
            def read(command):
                sql = command[-1]
                if "information_schema" in sql:
                    return json.dumps([{"table_name":name} for name in tables])
                return json.dumps(tables[sql.split('"')[1]])
            mask = os.umask(0o077)
            try:
                with patch("extract.subprocess.check_output", side_effect=read):
                    extract(database,root/"archive",repo,None)
            finally:
                os.umask(mask)
            issue = json.loads((root/"archive"/"records.json").read_text())[0]["capture"]["issue"]
            for scopes in [issue["scope_refs"],issue["source_scope_refs"]["__live_capture__"]]:
                self.assertIn(dict(kind="repository",id=repo),scopes)
            def run(*args):
                return subprocess.check_output([binary,"memory",*args],cwd=root,
                                               env={"PATH":os.environ["PATH"],"HOME":work})
            run("init")
            for action in ["import","verify","activate"]:
                run("migrate",action,"archive")
            self.assertIn(b"Local capture",run("brief","APP-1","--repo",repo))
            self.assertEqual(json.loads(run("seed","preview","--repository",repo))["captures"],1)

    def test_disjoint_owners_and_conflicting_repository(self):
        binary = Path(os.environ.get("OPENSYMPHONY_BIN", "target/debug/opensymphony")).resolve()
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            env = {"PATH": os.environ["PATH"], "HOME": work}
            def run(*args):
                return subprocess.check_output([binary, "memory", *args], cwd=root, env=env)
            run("init")
            first, second = root / "a", root / "b"
            archive(first)
            archive(second)
            def remap(owner):
                data = (first / "records.json").read_text().replace("team/app","other/app")
                data = data.replace('"owner": "source"', '"owner": "' + owner + '"')
                (second / "records.json").write_text(data)
                (second / "manifest.json").write_text(json.dumps(dict(version=1,repository="github:other/app",
                    issues=3, files={"records.json":hashlib.sha256(data.encode()).hexdigest()})))
            remap("source")
            with self.assertRaises(ValueError):
                combine([first,second],root/"bad")
            remap("other")
            self.assertEqual(combine([first,second],root/"joined")["owners"],2)
            for action in ("preflight","import","verify","activate"):
                self.assertEqual(json.loads(run("migrate",action,"joined"))["issues"],6)
            for repo in ["github:team/app","github:other/app"]:
                self.assertEqual(json.loads(run("seed","preview","--repository",repo))["captures"],3)

    @unittest.skipIf(os.name == "nt", "POSIX gh fixture")
    def test_github_recovers_archived_pr_and_bounds_discovery(self):
        binary = Path(os.environ.get("OPENSYMPHONY_BIN", "target/debug/opensymphony")).resolve()
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            env = {"PATH": work + os.pathsep + os.environ["PATH"], "HOME": work}
            def run(*args):
                return subprocess.check_output([binary, "memory", *args], cwd=root, env=env)
            run("init")
            archive(root / "archive", missing_pr=True)
            for action in ("import", "activate"):
                run("migrate", action, "archive")
            gh = root / "gh"
            gh.write_text('''#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
assert args[-2:] == ["--repo","github.com/team/app"]
if args[:2] == ["pr", "list"]:
    assert args[args.index("--limit")+1] == "8"
    if __import__("pathlib").Path("offline").exists():
        sys.exit(1)
    print(json.dumps([dict(number=2,title="APP-2 additional evidence"),dict(number=99,title="APP-29 other task")]))
else:
    assert args[:2] == ["pr","view"] and args[2] in ("1","2","3")
    fields = args[args.index("--json") + 1].split(",")
    assert {"state", "mergeCommit"}.issubset(fields)
    n = int(args[2])
    body = "Warning: Keep the author and reviewer evidence separate"
    if n == 2:
        body = "Summary " * 1200 + "\\n" + """### Engineering handoff
#### Parser limits
- Applies when: processing partial input
- Finding: Preserve the diagnostic when the parser stops
- Why: An empty list hides the failure
- Next check: run the parser regression
- Evidence: tests/parser.rs
#### Unsafe
- Applies when: recovering a PR
- Finding: Never publish private fixture data
- Next check: inspect the fixture
- Evidence: github_pat_private
"""
    print(json.dumps(dict(number=n,url=f"https://github.com/team/app/pull/{n}",
        body=body, state="MERGED", mergeCommit=dict(oid="a"*40), title="PR summary")))
''')
            gh.chmod(0o700)
            (root/"offline").touch()
            incomplete = json.loads(run("seed", "run", "--github", "--linear", "--repository", "github:team/app"))
            self.assertEqual(incomplete["state"],"complete")
            self.assertIn("GitHub discovery unavailable",str(incomplete["receipts"]))
            before=json.loads(run("review","list"))
            self.assertEqual(len(before),2)
            run("review","accept",before[0]["revision"])
            (root/"offline").unlink()
            result=json.loads(run("seed","retry","--github","--linear","--job",incomplete["id"]))
            self.assertEqual(result["retry_attempt"],1)
            self.assertEqual(json.loads(run("review","list",before[0]["revision"]))[0]["state"],"accepted")
            self.assertEqual(result["state"], "complete")
            self.assertEqual(result["requests"], 0)
            self.assertIn("Linear archive lookup unavailable",str(result["receipts"]))
            self.assertEqual(len(json.loads(run("review", "list"))), 3)
            recovered, = json.loads(run("review", "list", "APP-2"))
            self.assertEqual(recovered["source"], "https://github.com/team/app/pull/2")
            self.assertEqual(recovered["state"], "pending")
            self.assertEqual(recovered["lesson"]["applies_when"], "processing partial input")
            self.assertEqual(recovered["lesson"]["why"], "An empty list hides the failure")
            self.assertEqual(recovered["lesson"]["next_check"], "run the parser regression")
            self.assertIn("tests/parser.rs", str(recovered["evidence"]))
            self.assertNotIn("github_pat_private", str(recovered))
            context = ("context", "--issue", "APP-4", "--include", "APP-2")
            finding = b"Preserve the diagnostic when the parser stops"
            self.assertNotIn(finding, run(*context))
            run("review", "accept", recovered["revision"])
            self.assertIn(finding, run(*context))

    def test_budget_resume_and_review(self):
        binary = Path(os.environ.get("OPENSYMPHONY_BIN", "target/debug/opensymphony")).resolve()
        with tempfile.TemporaryDirectory() as work, HTTPServer(("127.0.0.1", 0), Model) as server:
            root = Path(work)
            Model.calls = 0
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            self.addCleanup(server.shutdown)
            env = {"PATH": os.environ["PATH"], "HOME": work, "OPENSYMPHONY_SEED_TEST": "local-fixture"}
            def invoke(*args):
                return subprocess.check_output([binary, "memory", *args], cwd=root, env=env)
            def call(*args):
                return json.loads(invoke(*args))
            invoke("init")
            archive(root / "archive")
            for step in ("preflight", "import", "verify", "activate"):
                self.assertEqual(call("migrate", step, "archive")["archived"], 3)
            profile = dict(endpoint=f"http://127.0.0.1:{server.server_port}/v1/chat/completions",
                           key_env="OPENSYMPHONY_SEED_TEST", model="fixture", max_requests=5, timeout_seconds=1,
                           max_input_tokens=2000, max_output_tokens=500, budget_micros=5000,
                           input_micros_per_million=1000000, output_micros_per_million=1000000)
            (root / "profile.json").write_text(json.dumps(profile))
            flags = ["--profile", "profile.json"]
            args = ["--repository", "github:team/app", *flags]
            self.assertEqual(call("seed", "preview", *args)["max_requests"], 2)
            self.assertEqual(Model.calls, 0)
            job = call("seed", "run", "--batch", "1", *args)
            self.assertEqual(job["state"], "paused")
            self.assertEqual(job["reserved_micros"], 2500)
            revision = call("review", "list")[0]["revision"]
            self.assertNotIn(b"Reviewed guidance", invoke("brief", "APP-1"))
            call("review", "accept", revision)
            result = call("seed", "resume", "--job", job["id"], *flags)
            self.assertEqual(result["state"], "complete")
            self.assertEqual(result["reserved_micros"], 5000)
            self.assertEqual(result["accounted_micros"],261)
            self.assertEqual(len(result["usage"]),1)
            self.assertIn("reservation retained",str(result["receipts"]))
            self.assertEqual(Model.calls, 2)
            retry=call("seed","retry","--job",job["id"],*flags)
            self.assertEqual(retry["reserved_micros"],result["reserved_micros"])
            self.assertEqual(retry["usage"],result["usage"])
            self.assertEqual(Model.calls,2)
            self.assertIn(b"Reviewed guidance", invoke("brief", "APP-1"))
            before_review = call("history", "APP-1", "--as-of", "2024-02-01T00:00:00Z")
            self.assertEqual([event["kind"] for event in before_review],
                             ["capture", "pull_request", "file"])
            self.assertEqual(before_review[1]["payload"]["number"], 1)
            self.assertEqual(before_review[2]["payload"]["path"], "src/lib.rs")
            self.assertNotIn(revision, json.dumps(before_review))
            before=call("checkpoint","backup","safe")
            self.assertEqual(call("checkpoint","verify","safe"),before)
            restore=root/"recovery"
            restore.mkdir()
            def restored(*args):
                return subprocess.check_output([binary,"memory",*args],cwd=restore,env=env,stderr=subprocess.PIPE)
            restored("init")
            self.assertEqual(json.loads(restored("checkpoint","restore","../safe")),before)
            self.assertIn(b"Reviewed guidance",restored("brief","APP-1"))
            with self.assertRaises(subprocess.CalledProcessError):
                restored("checkpoint","restore","../safe")
            with (root/"safe"/"graph.lbug").open("ab") as f:
                f.write(b"damaged")
            with self.assertRaises(subprocess.CalledProcessError):
                restored("checkpoint","verify","../safe")
            call("review", "retire", revision)
            self.assertNotIn(b"Reviewed guidance", invoke("brief", "APP-1"))
            server.shutdown()


if __name__ == "__main__":
    unittest.main()
