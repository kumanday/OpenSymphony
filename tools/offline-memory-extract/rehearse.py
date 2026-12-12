"""Crash a disposable import twice, verify recovery, and count offline proposals."""
import argparse
import collections
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def rehearse(binary, archive, repository, objects):
    env = {**os.environ, "GIT_ALTERNATE_OBJECT_DIRECTORIES": str(objects)}
    with tempfile.TemporaryDirectory(prefix="graph-rehearsal-") as root:
        def cmd(*args):
            return subprocess.check_output(args, cwd=root, env=env)

        def run(*args):
            return json.loads(cmd(binary, "memory", *args))

        cmd("git", "init", "-q")
        cmd("git", "remote", "add", "origin", "https://github.com/" + repository + ".git")
        cmd(binary, "memory", "init")
        source = run("migrate", "preflight", archive)
        for delay in (0.15, 0.6):
            with subprocess.Popen([binary, "memory", "migrate", "import", archive],
                                  cwd=root, env=env, stdout=subprocess.DEVNULL) as proc:
                try:
                    deadline = time.monotonic() + 90
                    while not any(Path(root).rglob("*.staged")):
                        if time.monotonic() > deadline or proc.poll() is not None:
                            raise RuntimeError("No staged import")
                        time.sleep(.02)
                    time.sleep(delay)
                    if proc.poll() is not None:
                        raise RuntimeError("Choose a larger archive for interruption tests")
                    proc.kill()
                    proc.wait()
                finally:
                    if proc.poll() is None:
                        proc.kill()
                assert not any(Path(root).rglob("*.lbug")), "interrupted import activated"
                print("Interrupted import", delay, flush=True)
        for action in ("import", "verify", "activate"):
            report = run("migrate", action, archive)
            assert {**source, "action": action} == report
            print({k:v for k,v in report.items() if k != "manifest"}, flush=True)
        job = run("seed", "run", "--repository", "github:" + repository, "--batch", "100")
        while job["state"] == "paused":
            previous = job["position"]
            job = run("seed", "resume", "--job", job["id"], "--batch", "100")
            assert job["position"] > previous
        assert job["state"] == "complete" and job["requests"] == job["reserved_micros"] == 0
        items = run("review", "list")
        assert all(i["state"] == "pending" for i in items)
        print({"issues":len({i["issue"] for i in items}), "pending":len(items),
               "unique":len({i["lesson"]["finding"] for i in items}),
               "gaps":sum(":gaps" in key for key in job["receipts"]),
               "kinds":dict(collections.Counter(i["lesson"]["kind"] for i in items))})
        before = run("checkpoint", "backup", "safe")
        assert run("checkpoint", "verify", "safe") == before
        print("Checkpoint verified")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("archive", type=Path)
    parser.add_argument("repository", help="GitHub owner/project matching the current checkout")
    args = parser.parse_args()
    common = subprocess.check_output(["git","rev-parse","--path-format=absolute","--git-common-dir"], text=True)
    rehearse(args.binary.resolve(),args.archive.resolve(),args.repository,Path(common.strip()) / "objects")
