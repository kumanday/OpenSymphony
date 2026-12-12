"""Combine checkpoint exports from independent, owner-specific source stores."""
import argparse
import json
import os
from pathlib import Path
import tempfile

from extract import digest, write_json


def combine(inputs, output):
    if output.exists() or output.is_symlink() or len(inputs) < 2:
        raise ValueError("Provide two or more source archives and a new output path")
    records, snapshots, owners, sources = [], [], {}, []
    repos = set()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir=output.parent) as temporary:
        work = Path(temporary)
        files = {}
        for position, folder in enumerate(inputs):
            manifest = folder / "manifest.json"
            if folder.is_symlink() or manifest.is_symlink():
                raise ValueError("Source must be a real directory")
            raw = manifest.read_bytes()
            spec = json.loads(raw)
            if spec["version"] != 1 or "records.json" not in spec["files"]:
                raise ValueError("Supply an individual v1 export")
            repo = spec["repository"]
            repos.add(repo)
            provenance = {"repository": repo, "source": spec.get("source_sha256"),
                          "manifest": digest(manifest), "captures": spec["issues"]}
            sources.append(provenance)
            for name, checksum in spec["files"].items():
                path = folder / name
                if (Path(name).name != name or not name.endswith(".json") or
                        path.is_symlink() or digest(path) != checksum):
                    raise ValueError("Unverified input in source archive")
                target = work / f"source-{position}-{name}"
                target.write_bytes(path.read_bytes())
                if digest(target) != checksum:
                    raise ValueError("Source changed during composition")
                files[target.name] = checksum
                if name == "records.json":
                    rows = json.loads(target.read_bytes())
                    if len(rows) != spec["issues"]:
                        raise ValueError("Capture count differs from inventory")
                    for r in rows:
                        if r["repository"] != repo or owners.setdefault(r["owner"], repo) != repo:
                            raise ValueError("Ambiguous source ownership")
                        records.append(r)
                if name == "snapshots.json":
                    for snap in json.loads(target.read_bytes()):
                        if snap["repository"] != repo:
                            raise ValueError("Unexpected code repository")
                        snapshots.append(snap)
        for name, data in [("records", records), ("snapshots", snapshots), ("sources", sources)]:
            target = work / f"{name}.json"
            write_json(target, data)
            files[target.name] = digest(target)
        write_json(work / "manifest.json", dict(version=2, files=files, issues=len(records),
                                                repositories=sorted(repos), owners=owners))
        if output.exists() or output.is_symlink():
            raise FileExistsError(output)
        work.rename(output)
    return {"sources": len(inputs), "owners": len(owners), "issues": len(records)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("archives", nargs="+", type=Path)
    args = parser.parse_args()
    print(json.dumps(combine(args.archives, args.destination)))
