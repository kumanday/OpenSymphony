// Offline input is a versioned private archive. The product has no SQL reader.
#[derive(Deserialize)]
struct MigrationManifest {
    version: u32,
    issues: usize,
    #[serde(default)]
    repository: String,
    #[serde(default)]
    repositories: BTreeSet<String>,
    #[serde(default)]
    owners: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
}
#[derive(Deserialize)]
struct ImportRecord {
    owner: String,
    repository: String,
    archived: bool,
    capture: StoredCapture,
}

#[derive(Deserialize)]
struct ImportedSnapshot {
    repository: String,
    revision: String,
    branch: String,
    fingerprint: String,
    observed: String,
    missing: usize,
    files: Vec<FileFacts>,
}
struct OfflineArchive {
    manifest: String,
    records: Vec<ImportRecord>,
    snapshots: Vec<ImportedSnapshot>,
}
// A terminal envelope can add a run-qualified repository scope alongside
// the canonical one. Its suffix is provenance, never another repository.
fn repository_scope_for(id: &str, repository: &str) -> bool {
    id == repository
        || id
            .strip_prefix(repository)
            .and_then(|s| s.strip_prefix('@'))
            .is_some_and(|run| {
                !run.is_empty() && !run.contains('@') && !run.contains(char::is_whitespace)
            })
}

// The owning source and the repositories verified by a parent run are
// independent. A foreign scope must be corroborated by an envelope for
// that exact repository, run and commit. It grants no ownership.
fn valid_capture_provenance(issue: &IndexedIssue, owner_repo: &str) -> bool {
    let mut verified = BTreeMap::new();
    for reference in &issue.source_refs {
        let Some(repo) = reference.repo_id.as_deref() else {
            continue;
        };
        if reference.kind != "parent_terminal_runtime_envelope" {
            if repo != owner_repo {
                return false;
            }
            continue;
        }
        let parts = reference.id.split(';').collect::<Vec<_>>();
        let [run, attempt, repository, commit] = parts.as_slice() else {
            return false;
        };
        let Some(run) = run.strip_prefix("run=") else {
            return false;
        };
        let Some(commit) = commit.strip_prefix("target_commit=") else {
            return false;
        };
        if repo.is_empty()
            || repo.contains(['@', ';'])
            || run.is_empty()
            || run.contains('@')
            || run.contains(char::is_whitespace)
            || attempt
                .strip_prefix("attempt=")
                .and_then(|s| s.parse::<u64>().ok())
                .is_none()
            || repository.strip_prefix("repo=") != Some(repo)
            || !matches!(commit.len(), 40 | 64)
            || !commit.bytes().all(|b| b.is_ascii_hexdigit())
            || verified.insert(repo, run).is_some()
        {
            return false;
        }
    }
    let has_scope = |id: &str| {
        issue
            .scope_refs
            .iter()
            .any(|s| s.kind == KnowledgeScopeKind::Repository && s.id == id)
    };
    if !verified
        .iter()
        .all(|(repo, run)| has_scope(repo) && has_scope(&format!("{repo}@{run}")))
    {
        return false;
    }
    issue
        .scope_refs
        .iter()
        .chain(issue.source_scope_refs.values().flatten())
        .all(|s| {
            if s.kind != KnowledgeScopeKind::Repository || repository_scope_for(&s.id, owner_repo) {
                return true;
            }
            if let Some((repo, run)) = s.id.rsplit_once('@') {
                verified.get(repo) == Some(&run)
            } else {
                verified.contains_key(s.id.as_str())
            }
        })
}

fn migration_sources(root: &Path) -> Result<OfflineArchive, MemoryError> {
    let manifest = root.join("manifest.json");
    if root.is_symlink() || manifest.is_symlink() {
        return Err(graph_error("symlinked migration source"));
    }
    let data = read_to_string(&manifest)?;
    let info: MigrationManifest = serde_json::from_str(&data)?;
    let repositories = match info.version {
        1 if !info.repository.is_empty() => BTreeSet::from([info.repository.clone()]),
        2 if !info.repositories.is_empty()
            && (info.issues == 0 || !info.owners.is_empty())
            && info.files.contains_key("sources.json") =>
        {
            info.repositories.clone()
        }
        _ => return Err(graph_error("invalid source inventory")),
    };
    if !info.files.contains_key("records.json") {
        return Err(graph_error("unsupported or incomplete archive"));
    }
    let mut records = Vec::<ImportRecord>::new();
    let mut snapshots = Vec::<ImportedSnapshot>::new();
    for (file, digest) in info.files {
        if Path::new(&file).file_name() != Some(OsStr::new(&file)) || !file.ends_with(".json") {
            return Err(graph_error("invalid archive filename"));
        }
        let path = root.join(&file);
        if path.is_symlink() || !path.is_file() {
            return Err(graph_error("missing or symlinked migration input"));
        }
        let bytes = fs::read(&path).map_err(graph_error)?;
        if sha256_bytes_hex(&bytes) != digest {
            return Err(graph_error(format!("digest mismatch for {file}")));
        }
        if file == "records.json" {
            records = serde_json::from_slice(&bytes)?
        } else if file == "snapshots.json" {
            snapshots = serde_json::from_slice(&bytes)?
        }
    }
    if info.issues != records.len() || (records.is_empty() && snapshots.is_empty()) {
        return Err(graph_error("empty or incomplete record inventory"));
    }
    let mut seen = BTreeSet::new();
    let mut ownership = BTreeMap::new();
    let mut identities = BTreeSet::new();
    for record in &records {
        let issue = &record.capture.issue;
        if record.owner.is_empty()
            || !repositories.contains(&record.repository)
            || record.repository.is_empty()
            || ownership
                .insert(record.owner.clone(), record.repository.clone())
                .is_some_and(|previous| previous != record.repository)
            || issue.concept_id.is_empty()
            || issue.source_hash.is_empty()
            || !identities.insert((&record.owner, &issue.concept_id))
            || issue
                .source_scope_refs
                .keys()
                .any(|owner| owner != &record.owner)
            || !valid_capture_provenance(issue, &record.repository)
            || issue.issue_key.is_empty()
            || !seen.insert((&record.owner, &issue.issue_key))
            || !issue
                .capsule_path
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
            || !issue.capsule_path.starts_with("issues")
            || issue.capsule_path.extension() != Some(OsStr::new("md"))
        {
            return Err(graph_error("conflicting or invalid source identity"));
        }
    }
    if info.version == 2 && ownership != info.owners {
        return Err(graph_error("source inventory mismatch"));
    }
    // A local v3 store can have a live owner and no repository scopes.
    // Bind those records only after validating the manifest and all
    // existing provenance. Keep explicit parent and runtime scopes.
    for record in &mut records {
        let issue = &mut record.capture.issue;
        let bind = |scopes: &mut Vec<KnowledgeScope>| {
            if !scopes
                .iter()
                .any(|scope| scope.kind == KnowledgeScopeKind::Repository)
            {
                scopes.push(KnowledgeScope {
                    kind: KnowledgeScopeKind::Repository,
                    id: record.repository.clone(),
                    label: None,
                });
            }
        };
        bind(&mut issue.scope_refs);
        let owned = issue
            .source_scope_refs
            .entry(record.owner.clone())
            .or_insert_with(|| issue.scope_refs.clone());
        bind(owned);
    }
    let mut revisions = BTreeSet::new();
    for snap in &snapshots {
        if !repositories.contains(&snap.repository)
            || snap.revision.is_empty()
            || !revisions.insert((&snap.repository, &snap.revision))
            || snap.observed.parse::<DateTime<Utc>>().is_err()
        {
            return Err(graph_error("invalid snapshot identity"));
        }
        let mut paths = BTreeSet::new();
        for f in &snap.files {
            let meta = &f.metadata;
            if f.path.is_empty()
                || f.path.contains('\\')
                || !Path::new(&f.path)
                    .components()
                    .all(|p| matches!(p, std::path::Component::Normal(_)))
                || !paths.insert(&f.path)
                || (meta.analyzed != f.document.is_some())
                || f.document.as_ref().is_some_and(|d| {
                    d.path != Path::new(&f.path)
                        || d.content_sha256 != meta.content_sha256
                        || d.parser_version != meta.parser_version
                        || d.query_pack_version != meta.query_pack_version
                })
            {
                return Err(graph_error("invalid code snapshot membership"));
            }
        }
    }
    snapshots.sort_by_key(|s| s.observed.parse::<DateTime<Utc>>().ok());
    Ok(OfflineArchive {
        manifest: sha256_hex(&data),
        records,
        snapshots,
    })
}

pub fn migrate_graph(
    config: &MemoryConfig,
    root: &Path,
    action: &str,
) -> Result<serde_json::Value, MemoryError> {
    let OfflineArchive {
        manifest,
        records,
        snapshots,
    } = migration_sources(root)?;
    let total = records.len();
    if !config.repository_sources.is_empty()
        && records
            .iter()
            .flat_map(|r| {
                std::iter::once(&r.repository).chain(
                    r.capture
                        .issue
                        .source_refs
                        .iter()
                        .filter_map(|s| s.repo_id.as_ref()),
                )
            })
            .chain(snapshots.iter().map(|s| &s.repository))
            .any(|r| !config.repository_sources.contains_key(r))
    {
        return Err(graph_error("archive includes an unregistered repository"));
    }
    let archived = records.iter().filter(|r| r.archived).count();
    let pr_rows = records.iter().map(|r| r.capture.prs.len()).sum::<usize>();
    let summary = serde_json::json!({"action":action,"manifest":manifest,"issues":total,"archived":archived,"prRows":pr_rows,"codeSnapshots":snapshots.len(),"fileMemberships":snapshots.iter().map(|s|s.files.len()).sum::<usize>(),"unavailableFiles":snapshots.iter().map(|s|s.missing).sum::<usize>()});
    if action == "preflight" {
        return Ok(summary);
    }
    let mut stage = config.clone();
    let final_path = &config.index_path;
    if final_path
        .with_extension("lbug.wal")
        .try_exists()
        .map_err(graph_error)?
        || final_path.extension() != Some(OsStr::new("lbug"))
        || final_path.exists()
        || final_path.is_symlink()
    {
        return Err(graph_error(
            "activation requires a new .lbug destination. Preserve the original store",
        ));
    }
    ensure_repo_contained(
        config
            .containment_root
            .as_deref()
            .unwrap_or(&config.repo_root),
        final_path,
    )?;
    stage.index_path = final_path.with_extension(format!("{manifest}.staged"));
    if stage.index_path.is_symlink() {
        return Err(graph_error("refuse staged symlink"));
    }
    if action == "import" {
        let db = open_index(&stage)?;
        for batch in records.chunks(32) {
            db.write(|c|{
                for record in batch{
                    let issue=&record.capture.issue;
                    record.capture.insert(c,&record.owner,&record.repository)?;
                    run_query(c,"MATCH (v:Capture {owner:$owner,workKey:$key}) WHERE v.active SET v.archived=$archived",vec![("owner",param(&record.owner)),("key",param(&issue.issue_key)),("archived",Param::Bool(record.archived))])?;
                }
                Ok(())
            })?;
        }
        for snap in &snapshots {
            let mut data = CodeView {
                repo: snap.repository.clone(),
                revision: snap.revision.clone(),
                branch: snap.branch.clone(),
                fingerprint: snap.fingerprint.clone(),
                observed: snap.observed.clone(),
                files: snap
                    .files
                    .iter()
                    .cloned()
                    .map(|f| (f.path.clone(), f))
                    .collect(),
                ..Default::default()
            };
            data.refresh();
            data.persist(&db)?;
        }
        statement(&db.session()?, "CHECKPOINT")?;
    }
    if stage
        .index_path
        .with_extension("staged.wal")
        .metadata()
        .is_ok_and(|m| m.len() > 0)
    {
        return Err(graph_error(
            "staged log needs replay. Repeat import before activation",
        ));
    }
    let db = open_existing_index_read_only(&stage)?
        .ok_or_else(|| graph_error("run import for this manifest first"))?;
    let actual=db.read("MATCH (s:Source)-[:OWNS]->(c:Capture)<-[:HAS_CAPTURE]-(w:WorkItem) WHERE c.active RETURN s.id,w.id,c.payload,c.archived,s.repository",vec![])?;
    if actual.len() != total {
        return Err(graph_error("capture count differs from inventory"));
    }
    let mut expected = records
        .iter()
        .map(|r| ((r.owner.as_str(), r.capture.issue.issue_key.as_str()), r))
        .collect::<BTreeMap<_, _>>();
    for row in &actual {
        let r = expected
            .remove(&(string_col(&row[0])?, string_col(&row[1])?))
            .ok_or_else(|| graph_error("unexpected owner or issue"))?;
        if string_col(&row[2])? != serde_json::to_string(&r.capture)?
            || row[3] != Param::Bool(r.archived)
            || string_col(&row[4])? != r.repository
        {
            return Err(graph_error("capture failed verification"));
        }
    }
    let edges=db.read("MATCH (a:WorkItem)-[d:DEPENDS_ON]->(b:WorkItem), (a)-[:HAS_CAPTURE]->(v:Capture) WHERE v.active AND v.id=d.origin RETURN a.id,b.id,v.owner",vec![])?;
    let actual = edges
        .iter()
        .map(|r| {
            Ok((
                string_col(&r[0])?.to_owned(),
                string_col(&r[1])?.to_owned(),
                string_col(&r[2])?.to_owned(),
            ))
        })
        .collect::<Result<BTreeSet<_>, MemoryError>>()?;
    let expected = records
        .iter()
        .flat_map(|r| {
            r.capture.blocked_by.iter().map(|b| {
                (
                    r.capture.issue.issue_key.clone(),
                    normalize_issue_key(b),
                    r.owner.clone(),
                )
            })
        })
        .collect::<BTreeSet<_>>();
    if expected != actual {
        return Err(graph_error("dependency verification failed"));
    }
    let pr_rows=db.read("MATCH (v:Capture)-[:CITES]->(p:Evidence) WHERE v.active RETURN v.owner,v.workKey,p.repository,p.payload",vec![])?;
    let actual = pr_rows
        .iter()
        .map(|row| {
            Ok((
                string_col(&row[0])?.to_owned(),
                string_col(&row[1])?.to_owned(),
                string_col(&row[2])?.to_owned(),
                string_col(&row[3])?.to_owned(),
            ))
        })
        .collect::<Result<BTreeSet<_>, MemoryError>>()?;
    let mut wanted = BTreeSet::new();
    for record in &records {
        for pr in &record.capture.prs {
            wanted.insert((
                record.owner.clone(),
                record.capture.issue.issue_key.clone(),
                record.repository.clone(),
                serde_json::to_string(pr)?,
            ));
        }
    }
    if wanted != actual || actual.len() != pr_rows.len() {
        return Err(graph_error("PR ownership or evidence verification failed"));
    }
    for snap in &snapshots {
        let read = db.view(&snap.repository, &snap.revision)?;
        if read.observed != snap.observed
            || read.files.len() != snap.files.len()
            || read.branch != snap.branch
            || read.fingerprint != snap.fingerprint
        {
            return Err(graph_error("code snapshot identity mismatch"));
        }
        for f in &snap.files {
            let Some(restored) = read.files.get(&f.path) else {
                return Err(graph_error("missing code file"));
            };
            if serde_json::to_vec(f)? != serde_json::to_vec(restored)? {
                return Err(graph_error("file version verification failed"));
            }
        }
    }
    drop(db);
    match action {
        "import" | "verify" => {}
        "activate" => {
            // A link atomically installs the checkpoint without replacing a concurrent winner.
            fs::File::open(&stage.index_path)
                .and_then(|f| f.sync_all())
                .map_err(graph_error)?;
            fs::hard_link(&stage.index_path, final_path).map_err(graph_error)?;
            fs::remove_file(&stage.index_path).map_err(graph_error)?;
        }
        _ => return Err(graph_error("invalid migration action")),
    }
    Ok(summary)
}

/// A checkpoint is a private, single-file LadybugDB graph plus an external
/// digest. Callers must hold the same instance lock as capture and indexing.
#[derive(Serialize, Deserialize)]
struct GraphCheckpoint {
    schema: u32,
    generation: u64,
    sha256: String,
    bytes: u64,
}
fn checkpoint_hash(path: &Path) -> Result<(String, u64), MemoryError> {
    if path.is_symlink() || !path.is_file() {
        return Err(graph_error("checkpoint must be a regular file"));
    }
    let mut file = fs::File::open(path).map_err(graph_error)?;
    let mut hash = Sha256::new();
    let bytes = io::copy(&mut file, &mut hash).map_err(graph_error)?;
    Ok((format!("{:x}", hash.finalize()), bytes))
}
fn verify_checkpoint(config: &MemoryConfig, root: &Path) -> Result<GraphCheckpoint, MemoryError> {
    let manifest = root.join("checkpoint.json");
    if root.is_symlink() || manifest.is_symlink() {
        return Err(graph_error("symlinked checkpoint refused"));
    }
    let receipt: GraphCheckpoint = serde_json::from_str(&read_to_string(&manifest)?)?;
    let mut probe = config.clone();
    probe.index_path = root.join("graph.lbug");
    if receipt.schema != 1
        || root
            .join("graph.lbug.wal")
            .try_exists()
            .map_err(graph_error)?
        || checkpoint_hash(&probe.index_path)? != (receipt.sha256.clone(), receipt.bytes)
        || memory_generation(&probe)? != receipt.generation
    {
        return Err(graph_error("checkpoint digest or generation mismatch"));
    }
    Ok(receipt)
}
pub fn graph_checkpoint(
    config: &MemoryConfig,
    action: &str,
    root: &Path,
) -> Result<serde_json::Value, MemoryError> {
    let target = &config.index_path;
    if target.extension() != Some(OsStr::new("lbug")) {
        return Err(graph_error("checkpoint needs a .lbug instance"));
    }
    let safe_root = config
        .containment_root
        .as_deref()
        .unwrap_or(&config.repo_root);
    ensure_repo_contained(safe_root, target)?;
    let receipt = match action {
        "backup" => {
            if !target.is_file() || target.is_symlink() || root.exists() || root.is_symlink() {
                return Err(graph_error(
                    "backup requires an existing graph and new destination",
                ));
            }
            let parent = root
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let temp = tempfile::Builder::new()
                .prefix(".graph-checkpoint-")
                .tempdir_in(parent)
                .map_err(graph_error)?;
            let graph = temp.path().join("graph.lbug");
            let db = open_index(config)?;
            let guard = db.0.writer.lock().map_err(graph_error)?;
            statement(&db.session()?, "CHECKPOINT")?;
            let generation = memory_generation(config)?;
            let (sha256, bytes) = checkpoint_hash(target)?;
            fs::copy(target, &graph).map_err(graph_error)?;
            fs::File::open(&graph)
                .and_then(|f| f.sync_all())
                .map_err(graph_error)?;
            drop(guard);
            let manifest = temp.path().join("checkpoint.json");
            fs::write(
                &manifest,
                serde_json::to_vec(&GraphCheckpoint {
                    schema: 1,
                    generation,
                    sha256,
                    bytes,
                })?,
            )
            .map_err(graph_error)?;
            fs::File::open(&manifest)
                .and_then(|f| f.sync_all())
                .map_err(graph_error)?;
            let result = verify_checkpoint(config, temp.path())?;
            if root.exists() || root.is_symlink() {
                return Err(graph_error("checkpoint destination exists"));
            }
            fs::rename(temp.path(), root).map_err(graph_error)?;
            result
        }
        "verify" => verify_checkpoint(config, root)?,
        "restore" => {
            let receipt = verify_checkpoint(config, root)?;
            if target.exists()
                || target.is_symlink()
                || target
                    .with_extension("lbug.wal")
                    .try_exists()
                    .map_err(graph_error)?
            {
                return Err(graph_error(
                    "restore refused to overwrite graph or recovery log",
                ));
            }
            let parent = target
                .parent()
                .ok_or_else(|| graph_error("missing graph parent"))?;
            create_dir_all(parent)?;
            let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(graph_error)?;
            let mut source = fs::File::open(root.join("graph.lbug")).map_err(graph_error)?;
            io::copy(&mut source, temp.as_file_mut()).map_err(graph_error)?;
            temp.as_file().sync_all().map_err(graph_error)?;
            if checkpoint_hash(temp.path())? != (receipt.sha256.clone(), receipt.bytes) {
                return Err(graph_error("restore verification failed"));
            }
            temp.persist_noclobber(target).map_err(graph_error)?;
            receipt
        }
        _ => return Err(graph_error("unknown checkpoint action")),
    };
    Ok(serde_json::to_value(receipt)?)
}
