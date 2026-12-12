"""Run offline on a frozen source instance. The v4 binary never loads DuckDB."""
import argparse
import hashlib
import json
import os
import re
import subprocess
import tempfile
from collections import defaultdict
from pathlib import Path


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def write_json(path, data):
    path.write_text(json.dumps(data, sort_keys=True, ensure_ascii=False) + "\n")


def code_snapshots(table, repository, source_repo):
    """Reassemble immutable file facts using exact parser and content identities."""
    snapshots = [r for r in table("code_index_snapshots") if r.get("status") == "completed"]
    if not snapshots:
        return []
    owners = {r["repo_id"] for r in snapshots}
    if owners != {source_repo or repository}:
        raise ValueError("Confirm the single source repo_id with --code-repo-id before mapping snapshots")
    def identity(row):
        return tuple(row[k] for k in ("repo_id", "path", "content_sha256", "parser_version", "query_pack_version"))

    documents = {}
    for raw in table("code_document_revisions"):
        if raw["worktree_dirty"]:
            continue
        doc = dict(raw, byte_len=0, line_count=0, symbols=[], edges=[], diagnostics=[])
        documents[(identity(raw), raw["commit_sha"])] = doc
    for field, name in (("symbols", "code_symbols"), ("edges", "code_edge_revisions"),
                        ("diagnostics", "code_diagnostic_revisions")):
        for entry in table(name):
            parent = documents.get((identity(entry), entry.get("commit_sha")))
            if parent is None or entry.get("worktree_dirty"):
                continue
            if field == "symbols":
                entry["container_chain"] = [v for v in (entry["container_chain"] or "").split("\x1f") if v]
            parent[field].append(entry)
    members = defaultdict(list)
    for row in table("code_snapshot_membership"):
        members[(row["repo_id"], row["commit_sha"])].append(row)
    result = []
    prior = {}
    for snapshot in sorted(snapshots, key=lambda s: s["indexed_at"]):
        revision = snapshot["commit_sha"]
        files = []
        missing = 0
        for member in members[(snapshot["repo_id"], revision)]:
            content = identity(member)
            document = None
            if member["analyzed"]:
                document = documents.get((content, revision), prior.get(content))
                if document is None:
                    missing += 1
                    member.update(analyzed=False, skip_reason="Source facts unavailable in archive")
                else:
                    prior[content] = document
            files.append(dict(metadata=member, path=member["path"], document=document))
        if not files and snapshot["total_files"]:
            raise ValueError("Missing revision membership for completed snapshot")
        result.append(dict(repository=repository, revision=revision, branch=snapshot["target_branch"],
                           fingerprint=snapshot["config_fingerprint"], observed=snapshot["indexed_at"],
                           missing=missing, files=files))
    return result


def extract(db, output, repository, source_repo):
    if db.is_symlink() or not db.is_file() or db.with_suffix(db.suffix + ".wal").exists():
        raise ValueError("Stop the writer and supply a checkpointed catalog file")
    if output.exists() or output.is_symlink() or db.parent.resolve() in output.resolve().parents:
        raise ValueError("Choose a new output directory outside the source vault")
    fingerprint = digest(db)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        work = Path(tmp)

        def query(sql):
            result = subprocess.check_output(
                ["duckdb", "-readonly", "-init", os.devnull, str(db), "-json", sql]
            )
            return json.loads(result or b"[]")

        # Keep all original data for reconciliation even if this extractor has
        # never encountered a particular snapshot or diagnostic field.
        files = {}
        counts = {}
        for row in query("SELECT table_name FROM information_schema.tables WHERE table_schema='main' ORDER BY 1"):
            name = row["table_name"]
            if not re.fullmatch("[a-z_][a-z_0-9]*", name):
                raise ValueError("unexpected relation name")
            target = work / (name + ".json")
            rows = query(f'SELECT * FROM "{name}"')
            counts[name] = len(rows)
            write_json(target, rows)
            files[target.name] = digest(target)

        def table(name):
            return json.loads((work / (name + ".json")).read_text()) if name in counts else []

        def by_issue(name):
            index = defaultdict(list)
            for row in table(name):
                index[row["issue_key"]].append(row)
            return index

        snapshots = code_snapshots(table, repository, source_repo)
        write_json(work / "snapshots.json", snapshots)
        files["snapshots.json"] = digest(work / "snapshots.json")
        areas = by_issue("issue_areas")
        prs = by_issue("pull_requests")
        details = {k: by_issue(k) for k in ("checks", "reviews", "changed_files")}
        scope_index = defaultdict(lambda: defaultdict(list))
        for row in table("source_scope_refs"):
            scope_index[row["concept_id"]][row["source_id"]].append(
                dict(kind=row["scope_kind"], id=row["scope_id"], label=row.get("label")))
        records = []
        missing = []
        for row in table("issues"):
            key = row["issue_key"]
            concept = row.get("concept_id") or "issues/" + key
            owners = json.loads(row.get("source_ids_json") or "[]")
            owner = owners[0] if len(owners) == 1 else "archive:" + repository
            scopes = json.loads(row.get("scope_refs_json") or "[]")
            if not any(s["kind"] == "work_item" for s in scopes):
                scopes.append(dict(kind="work_item", id=key))
            # Preserve immutable run envelopes when mapping an explicit alias.
            source_scopes = scope_index.get(concept, {owner: scopes})
            if source_repo and source_repo != repository:
                for refs in [scopes, *source_scopes.values()]:
                    for scope in refs:
                        if scope["kind"] != "repository":
                            continue
                        name = scope["id"]
                        if name == source_repo or name.startswith(source_repo + "@"):
                            scope["id"] = repository + name[len(source_repo):]
            # A live owner identifies a writer, not a repository. A local
            # catalog may lack a repository in either provenance map.
            for refs in [scopes, *source_scopes.values()]:
                if not any(scope["kind"] == "repository" for scope in refs):
                    refs.append(dict(kind="repository", id=repository))
            if len(owners) > 1 and set(owners) != set(source_scopes):
                raise ValueError(f"Unverified source ownership on {key}")
            if len(owners) > 1:
                raise ValueError(f"Supply an owner-specific export for shared payload {key}")
            origin = defaultdict(list)
            for entry in areas[key]:
                origin[entry["area"]].append(entry.get("source_id") or owner)
            changes = sorted({r["file_path"] for r in details["changed_files"][key]})
            pulls = []
            for pr in prs[key]:
                item = dict(pr)
                item["number"] = int(item["number"])
                for field, mapping in details.items():
                    items = [dict(r) for r in mapping[key] if int(r["pr_number"]) == item["number"]]
                    if field == "changed_files":
                        for f in items:
                            f["path"] = f.pop("file_path")
                    item[field] = items
                pulls.append(item)
            if not pulls:
                missing.append(key)
            body = row["body"]
            # Never follow an absolute file location from a database record.
            slug = key if re.fullmatch(r"[A-Za-z0-9_-]+", key) else hashlib.sha256(key.encode()).hexdigest()
            rel = Path("issues") / (slug + ".md")
            path = db.parent / rel
            if path.is_file() and not path.is_symlink() and path.resolve().is_relative_to(db.parent.resolve()):
                body = path.read_text()
            part = body.partition("\n## Relationships\n")[2].split("\n## ", 1)[0]
            block = part.partition("- Blocked by:")[2].split("\n- ", 1)[0]
            deps = sorted(set(re.findall(r"\[\[([A-Z]+-\d+)(?:\||\]\])", block)))
            issue = {f: row.get(f) for f in ("title", "state", "milestone", "description",
                "docs_sync_status", "completion_time", "captured_at", "visibility", "source_hash")}
            issue.update(issue_key=key, concept_id=concept, body=body,
                         concept_type=row.get("concept_type") or "issue-capsule",
                         freshness=row.get("freshness") or "unknown",
                         warning_count=int(row.get("warning_count") or 0), capsule_path=str(rel),
                         area_source_ids=origin, areas=sorted(origin), scope_refs=scopes,
                         source_scope_refs=source_scopes, changed_files=changes)
            for field in ("labels", "tags", "links", "citations", "source_refs", "warnings"):
                issue[field] = json.loads(row.get(field + "_json") or "[]")
            for ref in issue["source_refs"]:
                if source_repo and ref.get("repo_id")==source_repo:
                    ref["repo_id"]=repository
                    if ref.get("kind") in {"terminal_runtime_envelope", "parent_terminal_runtime_envelope"}:
                        ref["id"] = ref["id"].replace(f";repo={source_repo};", f";repo={repository};", 1)
            for blocker in deps:
                issue["links"].append(dict(target=f"/issues/{blocker}.md", label="depends_on"))
            for pr in pulls:
                if pr.get("url"):
                    issue["citations"].append(dict(id=f"{repository}/{key}/{pr['number']}",
                                                  target=pr["url"], label=pr.get("title")))
            records.append(dict(owner=owner, repository=repository, archived=row["archive_status"] == "archived",
                                capture=dict(issue=issue, prs=pulls, blocked_by=deps)))
        write_json(work / "records.json", records)
        files["records.json"] = digest(work / "records.json")
        if digest(db) != fingerprint:
            raise ValueError("Source changed during export")
        manifest = dict(version=1, source_sha256=fingerprint, files=files, counts=counts,
                        issues=len(records), missing_pr=missing, repository=repository)
        write_json(work / "manifest.json", manifest)
        if output.exists():
            raise FileExistsError(output)
        work.rename(output)
        print(json.dumps(dict(issues=len(records), pr_rows=counts.get("pull_requests", 0),
                              missing_pr=len(missing), files=len(files), manifest=digest(output / "manifest.json"))))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("catalog", type=Path)
    cli.add_argument("destination", type=Path)
    cli.add_argument("--repository", required=True)
    cli.add_argument("--code-repo-id", help="Exact stored repository ID when it differs from --repository")
    args = cli.parse_args()
    extract(args.catalog, args.destination, args.repository, args.code_repo_id)
