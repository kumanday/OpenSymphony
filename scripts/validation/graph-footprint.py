"""Compare local release builds without touching a user's project or memory."""
import argparse
import gzip
import json
import math
import os
from pathlib import Path
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.request


def measure(binary, samples):
    with tempfile.TemporaryDirectory() as root:
        env = {k:v for k,v in os.environ.items() if not k.startswith("OPENSYMPHONY_")}
        env["HOME"] = root
        def run(*args):
            start = time.perf_counter_ns()
            subprocess.run([binary, *args], cwd=root, env=env,
                           stdout=subprocess.DEVNULL, check=True)
            return round((time.perf_counter_ns() - start) / 1e6, 3)

        def sample(*args):
            first = run(*args)
            times = sorted(run(*args) for _ in range(samples))
            return {"first_ms": first, "median_ms": statistics.median(times),
                    "p95_ms": times[math.ceil(.95 * samples) - 1]}

        run_git = ["git","init","-q",root]
        subprocess.run(run_git, env=env, check=True)
        metrics = {"artifact":str(binary),
                   "bytes":binary.stat().st_size, "gzip_bytes":len(gzip.compress(binary.read_bytes(), compresslevel=6, mtime=0)),
                   "help":sample("--help"), "init_ms":run("memory","init")}
        metrics["status"] = sample("memory","status")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            addr = "127.0.0.1:" + str(sock.getsockname()[1])
        started = time.perf_counter()
        with subprocess.Popen([binary,"memory","serve","--addr",addr],cwd=root,env=env,
                              stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL) as server:
            try:
                opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
                while time.perf_counter() - started < 15 and server.poll() is None:
                    try:
                        with opener.open("http://"+addr+"/health",timeout=.5) as response:
                            if response.status == 200:
                                break
                    except OSError:
                        time.sleep(.01)
                else:
                    raise RuntimeError("health check failed")
                metrics["healthy_ms"] = round(1000 * (time.perf_counter() - started),2)
                time.sleep(1)
                metrics["idle_rss_kib"] = int(subprocess.check_output(["ps","-o","rss=","-p",str(server.pid)]))
            finally:
                server.terminate()
                deadline = time.monotonic() + 5
                while True:
                    pid, status, usage = os.wait4(server.pid, os.WNOHANG)
                    if pid:
                        server.returncode = os.waitstatus_to_exitcode(status)
                        metrics["peak_rss_kib"] = int(usage.ru_maxrss / (1024 if sys.platform == "darwin" else 1))
                        break
                    if time.monotonic() > deadline:
                        server.kill()
                        raise RuntimeError("memory server failed to stop")
                    time.sleep(.01)
        return metrics


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("binary", nargs="+", type=Path)
    args.add_argument("--samples", type=int, default=30)
    options = args.parse_args()
    for target in options.binary:
        print(json.dumps(measure(target.resolve(),options.samples)), flush=True)
