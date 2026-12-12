"""Exercise init and v3 adoption against a local template checkout and v4 binary."""
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import tempfile
from threading import Thread
import unittest


ROOT = Path(__file__).resolve().parents[2]
BINARY = Path(os.environ.get("OPENSYMPHONY_BIN", ROOT / "target/debug/opensymphony")).resolve()
TEMPLATE = Path(os.environ.get("OPENSYMPHONY_TEMPLATE_DIR", ROOT.parent / "OpenSymphony-template"))
ENTRY = """#### Preserve diagnostics
- Applies when: parsing a partial file
- Finding: Preserve the parser diagnostic when using the fallback.
- Why: An empty symbol list hides the syntax error.
- Next check: Run the invalid input test.
- Evidence: tests/parser.rs
"""


def template_server():
    paths = ["WORKFLOW.md", "AGENTS.md", "config.yaml", ".github/CODEOWNERS",
             ".github/pull_request_template.md"]
    paths.extend(str(p.relative_to(TEMPLATE)) for p in (TEMPLATE / ".agents/skills").rglob("*")
                 if p.is_file() and not p.is_symlink() and "__pycache__" not in p.parts)
    assets = {"/" + path: (TEMPLATE / path).read_bytes() for path in paths}
    assets["/__tree.json"] = json.dumps({"tree": [dict(type="blob", path=p) for p in paths]}).encode()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def do_GET(self):
            if self.path not in assets:
                self.send_error(404)
                return
            self.send_response(200)
            self.end_headers()
            self.wfile.write(assets[self.path])

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    Thread(target=server.serve_forever, daemon=True).start()
    return server


class Adoption(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.repo = self.temp / "checkout"
        self.repo.mkdir()
        self.workflow = self.repo / "WORKFLOW.md"
        self.env = {"PATH": os.environ["PATH"], "HOME": temp.name, "GIT_CONFIG_NOSYSTEM": "1"}
        self.command("git", "init", "-q", "-b", "main")
        self.command("git", "remote", "add", "origin", "https://github.com/team/app.git")

    def command(self, *args):
        proc = subprocess.run(args, cwd=self.repo, env=self.env, text=True,
                              capture_output=True, timeout=60, check=False)
        self.assertEqual(proc.returncode, 0, (args, proc.stdout, proc.stderr))
        return proc.stdout

    def cli(self, *args):
        return self.command(BINARY, *args)

    def test_init_capture_and_context(self):
        server = template_server()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.env["OPENSYMPHONY_TEMPLATE_BASE_URL"] = f"http://127.0.0.1:{server.server_port}/"
        self.cli("init", "--non-interactive", "--linear-project-slug", "team-example",
                 "--target-branch", "release/test", "--review-provider", "none")
        prompt = self.workflow.read_text()
        for expected in ("team-example", "team/app.git", "Target branch: `release/test`",
                         "Active review provider: `none`", "code.graph.context"):
            self.assertIn(expected, prompt)
        self.assertNotIn("YOUR-", prompt)
        self.cli("update", "--memory-directives")
        self.assertEqual(self.workflow.read_text(), prompt)
        skill = ".agents/skills/opensymphony-memory/SKILL.md"
        self.assertEqual((self.repo / skill).read_bytes(), (ROOT / skill).read_bytes())
        root = ".opensymphony/memory/"
        for path in ("memory.lbug", "memory.lbug.wal", "issues/APP-1.md", "sources.json"):
            self.command("git", "check-ignore", root + path)
        self.assertIn("memory.yaml", self.command("git", "ls-files", "--others", "--exclude-standard"))
        template = (self.repo / ".github/pull_request_template.md").read_text()
        heading = "### Engineering handoff"
        public = template.split(heading)[0] + heading + "\n" + ENTRY
        private = ENTRY.replace("Preserve the parser diagnostic", "Check private trace metadata")
        workpad = prompt.split("````md\n", 1)[1].split(heading)[0] + heading + "\n" + private
        workpad += "\n### Notes\nPrivate runtime logs"
        for draft, accepted in [(public, True), (workpad, False),
                                (public.replace("tests/parser.rs", "github_pat_sensitive"), False)]:
            lint = subprocess.run([BINARY, "memory", "lint", "--pr-body"], input=draft,
                                  text=True, capture_output=True, env=self.env,
                                  cwd=self.repo, timeout=10, check=False)
            self.assertEqual(lint.returncode == 0, accepted)
            self.assertNotIn("github_pat_sensitive", lint.stdout + lint.stderr)
        data = dict(issues=[dict(identifier="APP-1", title="Parser", state="Done", labels=["area:parser"], linked_prs=[7],
                                 comments=[dict(source="linear:workpad", body=workpad)])],
                    prs=[dict(number=7, title="APP-1 Parser", body=public,
                              url="https://github.com/team/app/pull/7", merge_sha="b"*40)])
        data["issues"].append(dict(identifier="APP-2", title="Downstream", state="Done",
                                   blocked_by=[dict(identifier="APP-1")]))
        (self.repo / "fixture.json").write_text(json.dumps(data))
        self.cli("memory", "import", "--issues", "APP-1,APP-2", "--source-file", "fixture.json")
        context = self.cli("memory", "context", "--issue", "APP-2")
        self.assertIn("APP-1", context)
        self.assertIn("Check private trace metadata", context)
        self.assertIn("Preserve the parser diagnostic", context)
        self.assertNotIn("Private runtime logs", context)
        self.assertNotIn("state the result or label", context)
        self.cli("memory", "sync-docs")
        docs = "\n".join(p.read_text() for p in (self.repo / "docs").rglob("*.md"))
        self.assertIn("APP-1", docs)
        self.assertNotIn("private trace metadata", docs)
        self.assertNotIn("Preserve the parser diagnostic", docs)

    def test_existing_upgrade_and_archived_recovery(self):
        prior = """---
tracker:
  project_slug: my-project
---
Use our release checklist.
Target branch: `main`
Active review provider: `none`
## Agent Harness Workpad
### Validation
- [ ] Check our schema
### Notes
Retain these examples.
"""
        self.workflow.write_text(prior)
        (self.repo / "config.yaml").write_text("memory: {auto_capture: true}\n")
        vault = self.repo / ".opensymphony/memory"
        vault.mkdir(parents=True)
        config = vault / "memory.yaml"
        settings = "visibility: private\nindex_path: .opensymphony/memory/memory.duckdb\n"
        config.write_text(settings)
        old = vault / "memory.duckdb"
        self.command("duckdb", "-init", os.devnull, old, "-c", """
        CREATE TABLE issues AS SELECT 'APP-7' issue_key, 'Parser' title,
        '## Outcome' body, 'private' visibility, 'pending' docs_sync_status,
        '2025-01-02T00:00:00Z' captured_at, 'current' freshness,
        'hash' source_hash, 'archived' archive_status;
        CREATE TABLE pull_requests AS SELECT 'APP-7' issue_key, 7 as number,
        'https://github.com/team/app/pull/7' url, 'Parser' title;
        CHECKPOINT;
        """)
        checksum = hashlib.sha256(old.read_bytes()).digest()
        self.command("python3", Path(__file__).with_name("extract.py"), old, self.temp / "export",
                     "--repository", "github:team/app")
        upgrade = ("update", "--memory-directives")
        self.assertIn("Preview only", self.cli(*upgrade, "--dry-run"))
        self.assertEqual(prior, self.workflow.read_text())
        self.cli(*upgrade)
        updated = self.workflow.read_text()
        for line in prior.splitlines():
            self.assertIn(line, updated)
        self.cli(*upgrade)
        self.assertEqual(updated, self.workflow.read_text())
        self.assertEqual(config.read_text(), settings)
        config.write_text(settings.replace("memory.duckdb", "memory.lbug"))
        for action in ("preflight", "import", "verify", "activate"):
            self.cli("memory", "migrate", action, self.temp / "export")
        self.assertEqual(checksum, hashlib.sha256(old.read_bytes()).digest())
        job = json.loads(self.cli("memory", "seed", "preview", "--repository", "github:team/app"))
        self.assertEqual(job["captures"], 1)
        self.assertIn("Parser", self.cli("memory", "brief", "APP-7"))


if __name__ == "__main__":
    unittest.main()
