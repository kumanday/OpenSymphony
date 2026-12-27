// Immutable code snapshots and scoped traversal over native LadybugDB entities.
#[derive(Clone, Serialize, Deserialize)]
struct FileFacts {
    metadata: CodeSnapshotFile,
    path: String,
    document: Option<CodeIntelDocumentInput>,
}
#[derive(Default)]
struct CodeView {
    repo: String,
    revision: String,
    branch: String,
    fingerprint: String,
    observed: String,
    dirty: bool,
    files: BTreeMap<String, FileFacts>,
    symbols: BTreeMap<String, CodeSymbolRecord>,
    edges: BTreeMap<String, CodeEdgeRecord>,
    diagnostics: BTreeMap<String, Vec<CodeDiagnostic>>,
}
impl CodeView {
    fn refresh(&mut self) {
        self.symbols.clear();
        self.edges.clear();
        self.diagnostics.clear();
        for (path, file) in &self.files {
            let Some(doc) = &file.document else { continue };
            let records = materialize_document(
                &self.repo,
                &self.revision,
                self.dirty,
                path,
                doc,
                &self.observed,
            );
            for symbol in records.symbols {
                self.symbols.insert(symbol.symbol_key.clone(), symbol);
            }
            for mut edge in records.edges {
                edge.edge_key = edge.edge_id.clone();
                self.edges.insert(edge.edge_id.clone(), edge);
            }
            self.diagnostics.insert(path.clone(), records.diagnostics);
        }
        let unmatched = self
            .edges
            .iter()
            .filter(|(_, edge)| edge.source_symbol_key.is_none())
            .map(|(k, e)| (k.clone(), e.clone()))
            .collect::<Vec<_>>();
        re_resolve_workspace_edges(&mut self.edges, &self.symbols);
        self.edges.extend(unmatched);
    }
    fn counts(&self) -> CodeIndexCounts {
        CodeIndexCounts {
            documents: self.files.values().filter(|f| f.metadata.analyzed).count(),
            symbols: self.symbols.len(),
            edges: self.edges.len(),
            diagnostics: self.diagnostics.values().map(Vec::len).sum(),
            stale_rows: 0,
        }
    }
    fn persist(&self, db: &Connection) -> Result<(), MemoryError> {
        self.persist_checked(db, None, false)
    }

    fn persist_checked(
        &self,
        db: &Connection,
        refresh: Option<&CodeRefresh>,
        ingestion: bool,
    ) -> Result<(), MemoryError> {
        let mut analyzed = vec![];
        let mut summary = CodeRepoAccumulator {
            repo_id: self.repo.clone(),
            head_revision: (!self.revision.is_empty()).then(|| self.revision.clone()),
            indexed_at: self.observed.parse().ok(),
            worktree_dirty: self.dirty,
            symbol_count: self.symbols.len(),
            edge_count: self.edges.len(),
            ..Default::default()
        };
        let mut files = vec![];
        let mut declarations = vec![];
        let mut calls = vec![];
        let mut hints = vec![];
        let mut ids = BTreeMap::new();
        for (path, file) in &self.files {
            let facts = serde_json::to_string(file)?;
            let fid = keyed_id(&[&self.repo, path, &sha256_hex(&facts)]);
            files.push(vec![
                fid.clone(),
                path.clone(),
                file.metadata.language.clone(),
                facts,
                keyed_id(&[&self.repo, path]),
            ]);
            if file.metadata.analyzed {
                analyzed.push(vec![fid.clone()]);
                summary.paths.insert(path.clone());
                summary.languages.insert(file.metadata.language.clone());
            }
            ids.insert(path, fid);
        }
        let contents = sha256_hex(&serde_json::to_string(&ids)?);
        let snap = keyed_id(&[
            &self.repo,
            &self.branch,
            &self.revision,
            &self.fingerprint,
            &self.dirty.to_string(),
            &contents,
        ]);
        let mut summary = summary.into_summary();
        summary.revision.indexed_branch = (!self.branch.is_empty()).then(|| self.branch.clone());
        summary.revision.skipped_files = self.files.len() - summary.document_count;
        summary.revision.coverage_limited = self.branch.is_empty()
            || self.files.values().any(|file| {
                file.metadata.skip_reason.as_deref().is_some_and(|reason| {
                    !matches!(
                        reason,
                        "unsupported language"
                            | "symlink not indexed"
                            | "gitlink not indexed"
                            | "skipped directory"
                    )
                })
            });
        let summary = serde_json::to_string(&summary)?;
        let mut versions = BTreeMap::new();
        for (key, s) in &self.symbols {
            let fid = &ids[&s.path];
            let id = keyed_id(&[fid, key]);
            versions.insert(key, id.clone());
            declarations.push(vec![
                fid.clone(),
                id,
                key.clone(),
                s.name.clone(),
                serde_json::to_string(s)?,
            ]);
        }
        for e in self.edges.values() {
            let Some(from) = e.source_symbol_key.as_ref().and_then(|k| versions.get(k)) else {
                continue;
            };
            if let Some(to) = e.target_symbol_key.as_ref().and_then(|k| versions.get(k)) {
                calls.push(vec![
                    from.clone(),
                    to.clone(),
                    e.edge_id.clone(),
                    e.confidence.clone(),
                    e.edge_kind.clone(),
                ]);
            } else {
                hints.push(vec![
                    from.clone(),
                    keyed_id(&[&self.repo, &e.edge_id]),
                    e.edge_id.clone(),
                    e.target_hint.clone().unwrap_or_default(),
                ]);
            }
        }
        db.write(|c|{
        // Ad hoc workspace ingestion may add evidence, but must never
        // replace a committed integration baseline.
        let promote = !ingestion || run_query(c,
            "MATCH (r:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot) WHERE r.head=s.id AND s.branch<>'' RETURN s.id LIMIT 1",
            vec![("repo",param(&self.repo))])?.is_empty();
        let publish = || -> Result<(), MemoryError> {
            if refresh.is_some_and(CodeRefresh::superseded) {
                return Err(graph_error("target refresh superseded during promotion"));
            }
            if promote {
                run_query(c,"MATCH (r:Repository {id:$repo}) SET r.head=$id",vec![("repo",param(&self.repo)),("id",param(&snap))])?;
            }
            Ok(())
        };
        // A branch reset can revisit a complete immutable snapshot.
        let existing=run_query(c,"MATCH (r:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot {id:$id})-[:HAS_SUMMARY]->(m:SnapshotSummary)
            RETURN m.id",vec![("repo",param(&self.repo)),("id",param(&snap))])?;
        if !existing.is_empty(){ return publish(); }
        run_query(c,"MERGE (r:Repository {id:$repo}) MERGE (s:Snapshot {id:$id}) ON CREATE SET s.repository=$repo,s.revision=$rev,s.fingerprint=$fp,s.observed=$observed,s.branch=$branch,s.dirty=$dirty MERGE (r)-[:HAS_SNAPSHOT]->(s)",
            vec![("repo",param(&self.repo)),("id",param(&snap)),("rev",param(&self.revision)),("fp",param(&self.fingerprint)),("observed",param(&self.observed)),("branch",param(&self.branch)),("dirty",Param::Bool(self.dirty))])?;
        for (rows,query) in [
           (files,"UNWIND $batch AS x MATCH (s:Snapshot {id:$snap}) MERGE (f:FileVersion {id:x[1]}) ON CREATE SET f.repository=$repo,f.path=x[2],f.language=x[3],f.payload=x[4] MERGE (s)-[:INCLUDES]->(f) MERGE (p:CodePath {id:x[5]}) ON CREATE SET p.repository=$repo,p.path=x[2] MERGE (f)-[:VERSION_OF]->(p)"),
           (analyzed,"UNWIND $batch AS x MATCH (s:Snapshot {id:$snap}), (f:FileVersion {id:x[1]}) MERGE (s)-[:ANALYZED]->(f)"),
           (declarations,"UNWIND $batch AS x MATCH (f:FileVersion {id:x[1]}) MERGE (v:SymbolVersion {id:x[2]}) ON CREATE SET v.repository=$repo,v.symbolKey=x[3],v.name=x[4],v.payload=x[5] MERGE (f)-[:DECLARES]->(v)"),
           (calls,"UNWIND $batch AS x MATCH (a:SymbolVersion {id:x[1]}),(b:SymbolVersion {id:x[2]}) MERGE (a)-[:CALLS {occurrence:x[3],snapshotId:$snap,confidence:x[4],predicate:x[5]}]->(b)"),
           (hints,"UNWIND $batch AS x MATCH (a:SymbolVersion {id:x[1]}) MERGE (h:ReferenceHint {id:x[2]}) ON CREATE SET h.repository=$repo,h.targetHint=x[4] MERGE (a)-[:HAS_HINT {occurrence:x[3],snapshotId:$snap}]->(h)")
        ] {
           for batch in rows.chunks(128){
             let rows=batch.iter().map(|row|Param::List(lbug::LogicalType::String,row.iter().map(param).collect())).collect();
             let mut args=vec![("batch",Param::List(lbug::LogicalType::List{child_type:Box::new(lbug::LogicalType::String)},rows))];
             if query.contains("$repo"){args.push(("repo",param(&self.repo)))}
             if query.contains("$snap"){args.push(("snap",param(&snap)))}
             run_query(c,query,args)?;
           }
        }
        run_query(c,"MATCH (s:Snapshot {id:$id}) MERGE (m:SnapshotSummary {id:$id}) SET m.repository=$repo,m.payload=$summary MERGE (s)-[:HAS_SUMMARY]->(m)",vec![("repo",param(&self.repo)),("id",param(&snap)),("summary",param(summary))])?;
        publish()
    })?;
        Ok(())
    }
}

type ViewCache = Mutex<lru::LruCache<(u64, String, String), Arc<CodeView>>>;
impl GraphHandle {
    fn repos(&self) -> Result<Vec<String>, MemoryError> {
        self.read(
            "MATCH (r:Repository) WHERE r.head IS NOT NULL RETURN r.id ORDER BY r.id",
            vec![],
        )?
        .iter()
        .map(|r| string_col(&r[0]).map(str::to_owned))
        .collect()
    }
    fn view(&self, repo: &str, rev: &str) -> Result<Arc<CodeView>, MemoryError> {
        let key = (
            self.0.epoch.load(Ordering::Acquire),
            repo.to_owned(),
            rev.to_owned(),
        );
        if let Some(v) = self.0.views.lock().map_err(graph_error)?.get(&key) {
            return Ok(v.clone());
        }
        let mut args = vec![("repo", param(repo))];
        let select = if rev.is_empty() {
            "s.id=r.head"
        } else {
            args.push(("rev", param(rev)));
            "s.revision=$rev AND s.dirty=false"
        };
        let snapshot=self.read(&format!("MATCH (r:Repository {{id:$repo}})-[:HAS_SNAPSHOT]->(s:Snapshot) WHERE {select} RETURN s.id,s.revision,s.branch,s.fingerprint,s.observed,s.dirty,CASE WHEN r.head=s.id THEN 1 ELSE 0 END AS isHead ORDER BY isHead DESC,s.observed DESC,s.id LIMIT 1"),args)?;
        let data = self.decode_snapshot(repo, &snapshot)?;
        self.0
            .views
            .lock()
            .map_err(graph_error)?
            .put(key, data.clone());
        Ok(data)
    }
    fn snapshot_by_id(&self, repo: &str, id: &str) -> Result<Arc<CodeView>, MemoryError> {
        let rows = self.read(
            "MATCH (:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot {id:$id})
            RETURN s.id,s.revision,s.branch,s.fingerprint,s.observed,s.dirty",
            vec![("repo", param(repo)), ("id", param(id))],
        )?;
        if rows.len() != 1 {
            return Err(graph_error("code snapshot unavailable during copy"));
        }
        self.decode_snapshot(repo, &rows)
    }

    fn decode_snapshot(
        &self,
        repo: &str,
        snapshot: &[Vec<Param>],
    ) -> Result<Arc<CodeView>, MemoryError> {
        let mut data = CodeView {
            repo: repo.into(),
            ..Default::default()
        };
        if let Some(row) = snapshot.first() {
            data.revision = string_col(&row[1])?.into();
            data.branch = string_col(&row[2])?.into();
            data.fingerprint = string_col(&row[3])?.into();
            data.observed = string_col(&row[4])?.into();
            data.dirty = matches!(row[5], Param::Bool(true));
            let files: Vec<FileFacts> = decode_rows(self.read(
                "MATCH (:Snapshot {id:$id})-[:INCLUDES]->(f:FileVersion) RETURN f.payload",
                vec![("id", row[0].clone())],
            )?)?;
            data.files = files.into_iter().map(|f| (f.path.clone(), f)).collect();
            data.refresh();
        }
        Ok(Arc::new(data))
    }
}

fn apply_files(
    db: &Connection,
    batch: CodeIntelPersistBatch,
    skipped: &[CodeIntelSkippedFileInput],
    membership: Option<&[CodeSnapshotMembershipInput]>,
    branch: &str,
    fingerprint: &str,
    refresh: Option<&CodeRefresh>,
) -> Result<CodeIntelPersistReport, MemoryError> {
    let prev = if membership.is_none()
        && !batch.worktree_dirty
        && (!batch.documents.is_empty() || !skipped.is_empty())
    {
        db.view(&batch.repo_id, batch.commit_sha.as_deref().unwrap_or(""))?
    } else {
        db.view(&batch.repo_id, "")?
    };
    let mut files = prev.files.clone();
    let mut stale_rows = 0;
    if let Some(members) = membership {
        let keep = members
            .iter()
            .map(|x| (x.path.to_string_lossy().to_string(), x))
            .collect::<BTreeMap<_, _>>();
        files.retain(|k, f| {
            keep.get(k).is_some_and(|member| {
                member.content_sha256 == f.metadata.content_sha256
                    && (!member.analyzed || member.language == f.metadata.language)
            })
        });
        stale_rows = prev.files.len() - files.len();
    }
    let mut report = CodeIntelPersistReport {
        parsed_files: batch.documents.len(),
        persisted_documents: batch.documents.len(),
        persisted_symbols: 0,
        persisted_edges: 0,
        persisted_diagnostics: 0,
        stale_rows,
        skipped_files: vec![],
        diagnostics: vec![],
    };
    for doc in batch.documents {
        let path = doc.path.to_string_lossy().to_string();
        let metadata = CodeSnapshotFile {
            language: doc.language.clone(),
            content_sha256: doc.content_sha256.clone(),
            parser_version: doc.parser_version.clone(),
            query_pack_version: doc.query_pack_version.clone(),
            analyzed: true,
            skip_reason: None,
        };
        report.persisted_symbols += doc.symbols.len();
        report.persisted_edges += doc.edges.len();
        report.persisted_diagnostics += doc.diagnostics.len();
        let changed = files.get(&path).is_some_and(|old| {
            old.metadata.content_sha256 != metadata.content_sha256
                || old.metadata.parser_version != metadata.parser_version
                || old.metadata.query_pack_version != metadata.query_pack_version
        });
        let value = FileFacts {
            path: path.clone(),
            metadata,
            document: Some(doc),
        };
        if let Some(old) = files.insert(path, value)
            && changed
        {
            report.stale_rows += 1 + old
                .document
                .map_or(0, |d| d.symbols.len() + d.edges.len() + d.diagnostics.len());
        }
    }
    for f in skipped {
        let path = f.path.to_string_lossy().to_string();
        let metadata = CodeSnapshotFile {
            language: String::new(),
            content_sha256: f.content_sha256.clone(),
            parser_version: String::new(),
            query_pack_version: String::new(),
            analyzed: false,
            skip_reason: Some(f.reason.clone()),
        };
        if files
            .insert(
                path.clone(),
                FileFacts {
                    metadata,
                    path,
                    document: None,
                },
            )
            .is_some()
        {
            report.stale_rows += 1
        }
    }
    if let Some(members) = membership {
        for member in members.iter().filter(|member| member.analyzed) {
            let file = files
                .get_mut(member.path.to_string_lossy().as_ref())
                .ok_or_else(|| graph_error("missing analyzed file during snapshot promotion"))?;
            file.metadata.skip_reason.clone_from(&member.skip_reason);
        }
    }
    let mut data = CodeView {
        repo: batch.repo_id,
        revision: batch.commit_sha.unwrap_or_default(),
        dirty: batch.worktree_dirty,
        branch: branch.into(),
        fingerprint: fingerprint.into(),
        observed: Utc::now().to_rfc3339(),
        files,
        ..Default::default()
    };
    data.refresh();
    data.persist_checked(db, refresh, membership.is_none())?;
    if membership.is_some() {
        let counts = data.counts();
        report.persisted_documents = counts.documents;
        report.persisted_symbols = counts.symbols;
        report.persisted_edges = counts.edges;
        report.persisted_diagnostics = counts.diagnostics;
    }
    Ok(report)
}
pub fn persist_code_intel_documents(
    config: &MemoryConfig,
    batch: CodeIntelPersistBatch,
) -> Result<CodeIntelPersistReport, MemoryError> {
    if !config.repository_sources.is_empty()
        && !config.repository_sources.contains_key(&batch.repo_id)
    {
        return Err(graph_error("unregistered code repository"));
    }
    apply_files(&open_index(config)?, batch, &[], None, "", "", None)
}
pub fn persist_code_intel_skipped_files(
    config: &MemoryConfig,
    repo_id: &str,
    commit_sha: Option<&str>,
    worktree_dirty: bool,
    files: &[CodeIntelSkippedFileInput],
) -> Result<usize, MemoryError> {
    if !config.repository_sources.is_empty() && !config.repository_sources.contains_key(repo_id) {
        return Err(graph_error("unregistered code repository"));
    }
    Ok(apply_files(
        &open_index(config)?,
        CodeIntelPersistBatch {
            repo_id: repo_id.into(),
            commit_sha: commit_sha.map(str::to_owned),
            worktree_dirty,
            documents: vec![],
        },
        files,
        None,
        "",
        "",
        None,
    )?
    .stale_rows)
}
