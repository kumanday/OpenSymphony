fn materialize_document(
    repo_id: &str,
    revision: &str,
    dirty: bool,
    path: &str,
    document: &CodeIntelDocumentInput,
    observed: &str,
) -> WorkspaceDocumentRecords {
    let commit = (!revision.is_empty()).then(|| revision.to_string());
    let prepared = prepare_code_symbols(repo_id, commit.as_deref(), dirty, path, document);
    let indexed_at = observed.to_string();
    let symbols = prepared
        .iter()
        .map(|prepared| {
            let symbol = prepared.symbol;
            CodeSymbolRecord {
                symbol_id: prepared.symbol_id.clone(),
                symbol_key: prepared.symbol_key.clone(),
                repo_id: repo_id.to_string(),
                commit_sha: commit.clone(),
                path: path.to_string(),
                language: document.language.clone(),
                kind: symbol.kind.clone(),
                name: symbol.name.clone(),
                container_symbol_id: prepared.container_symbol_id.clone(),
                container_chain: symbol.container_chain.clone(),
                signature: symbol.signature.clone(),
                start_line: symbol.start_line,
                start_col: symbol.start_col,
                end_line: symbol.end_line,
                end_col: symbol.end_col,
                start_byte: symbol.start_byte,
                end_byte: symbol.end_byte,
                selection_start_line: symbol.selection_start_line,
                selection_end_line: symbol.selection_end_line,
                content_sha256: document.content_sha256.clone(),
                snippet_sha256: symbol.snippet_sha256.clone(),
                parser_version: document.parser_version.clone(),
                query_pack_version: document.query_pack_version.clone(),
                freshness: "current".to_string(),
                indexed_at: indexed_at.clone(),
            }
        })
        .collect::<Vec<_>>();
    let edges = document
        .edges
        .iter()
        .enumerate()
        .map(|(index, edge)| {
            let resolved = resolve_code_edge(edge, &prepared);
            CodeEdgeRecord {
                edge_id: code_row_id(&[
                    repo_id,
                    path,
                    &document.content_sha256,
                    &document.parser_version.clone(),
                    &document.query_pack_version.clone(),
                    &edge.edge_kind,
                    edge.target_hint.as_deref().unwrap_or(""),
                    &edge.start_line.to_string(),
                    &edge.start_col.to_string(),
                    &edge.end_line.to_string(),
                    &edge.end_col.to_string(),
                    &edge.start_byte.to_string(),
                    &edge.end_byte.to_string(),
                    &index.to_string(),
                ]),
                edge_key: String::new(),
                edge_kind: edge.edge_kind.clone(),
                source_symbol_key: resolved.source_symbol_key,
                target_symbol_key: resolved.target_symbol_key,
                target_hint: edge.target_hint.clone(),
                confidence: normalize_edge_confidence(&edge.confidence, resolved.target_resolved)
                    .to_string(),
                unresolved: !resolved.target_resolved,
                path: path.to_string(),
                commit_sha: commit.clone(),
                freshness: "current".to_string(),
                start_line: edge.start_line,
                start_col: edge.start_col,
                end_line: edge.end_line,
                end_col: edge.end_col,
            }
        })
        .collect::<Vec<_>>();
    let diagnostics = document
        .diagnostics
        .iter()
        .map(|diagnostic| CodeDiagnostic {
            kind: diagnostic.kind.clone(),
            severity: diagnostic.severity.clone(),
            message: diagnostic.message.clone(),
            span: CodeSpan {
                start_line: diagnostic.start_line,
                start_col: diagnostic.start_col,
                end_line: diagnostic.end_line,
                end_col: diagnostic.end_col,
            },
        })
        .collect();
    WorkspaceDocumentRecords {
        symbols,
        edges,
        diagnostics,
        parser_version: document.parser_version.clone(),
        query_pack_version: document.query_pack_version.clone(),
    }
}
fn query_context_diagnostics_for_path(
    _config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
    path: &str,
    limit: usize,
) -> Result<(Vec<ContextDiagnostic>, bool), MemoryError> {
    let v = connection.view(repo_id, revision)?;
    let prefix = format!("{path}/");
    let mut selected = Vec::new();
    for (file, rows) in &v.diagnostics {
        if file != path && !file.starts_with(&prefix) {
            continue;
        }
        let Some(facts) = v.files.get(file) else {
            continue;
        };
        for diagnostic in rows {
            if selected.len() == limit {
                return Ok((selected, true));
            }
            selected.push(ContextDiagnostic {
                path: file.clone(),
                diagnostic: diagnostic.clone(),
                parser_version: facts.metadata.parser_version.clone(),
                query_pack_version: facts.metadata.query_pack_version.clone(),
                freshness: "current".into(),
            });
        }
    }
    Ok((selected, false))
}
fn query_context_symbols_for_revision(
    _config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
    selectors: CodeGraphContextSelectors<'_>,
    limit: usize,
) -> Result<(BTreeMap<String, CodeSymbolRecord>, usize), MemoryError> {
    let v = connection.view(repo_id, revision)?;
    let mut items = v
        .symbols
        .values()
        .filter(|s| {
            selectors
                .path
                .is_none_or(|p| s.path == p || s.path.starts_with(&format!("{p}/")))
                && selectors.query.is_none_or(|q| {
                    format!("{} {} {}", s.name, s.path, s.container_chain.join(" "))
                        .to_lowercase()
                        .contains(&q.to_lowercase())
                })
                && selectors.symbol.is_none_or(|q| {
                    s.symbol_key.eq_ignore_ascii_case(q)
                        || s.name.to_lowercase().contains(&q.to_lowercase())
                })
        })
        .collect::<Vec<_>>();
    items.sort_by_key(|s| {
        (
            selectors
                .symbol
                .is_some_and(|q| q != s.symbol_key && q != s.name),
            &s.path,
            s.start_line,
        )
    });
    let count = items.len();
    Ok((
        items
            .into_iter()
            .take(limit)
            .map(|s| (s.symbol_key.clone(), s.clone()))
            .collect(),
        count.saturating_sub(limit),
    ))
}
fn query_context_edges_for_key(
    config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
    symbol_key: &str,
    limit: usize,
) -> Result<(Vec<CodeEdgeRecord>, bool), MemoryError> {
    let mut e = query_revision_edges_for_symbol(config, connection, repo_id, revision, symbol_key)?;
    let dropped = e.len() > limit;
    e.truncate(limit);
    Ok((e, dropped))
}
fn query_code_edges_for_revision(
    connection: &Connection,
    _config: &MemoryConfig,
    repo_id: &str,
    revision: &str,
) -> Result<Vec<CodeEdgeRecord>, MemoryError> {
    Ok(connection
        .view(repo_id, revision)?
        .edges
        .values()
        .cloned()
        .collect())
}
pub fn code_repository_has_rows(
    config: &MemoryConfig,
    repository_id: &str,
) -> Result<bool, MemoryError> {
    let Some(db) = open_existing_index_read_only(config)? else {
        return Ok(false);
    };
    Ok(db.repos()?.iter().any(|r| r == repository_id))
}
pub fn code_repository_has_commit(
    config: &MemoryConfig,
    repository_id: &str,
    commit_sha: &str,
) -> Result<bool, MemoryError> {
    let Some(db) = open_existing_index_read_only(config)? else {
        return Ok(false);
    };
    code_revision_indexed(&db, config, repository_id, commit_sha)
}
pub fn migrate_code_repository_identity(
    config: &MemoryConfig,
    legacy_repo_id: &str,
    canonical_repo_id: &str,
) -> Result<(), MemoryError> {
    if legacy_repo_id != canonical_repo_id && code_repository_has_rows(config, legacy_repo_id)? {
        merge_legacy_code_index(config, config, legacy_repo_id, canonical_repo_id)?;
        withdraw_code_repository(config, legacy_repo_id)?;
    }
    Ok(())
}
pub fn withdraw_code_repository(
    config: &MemoryConfig,
    repository_id: &str,
) -> Result<(), MemoryError> {
    open_index(config)?.write(|c| {
        for name in [
            "ReferenceHint",
            "SymbolVersion",
            "FileVersion",
            "SnapshotSummary",
            "Snapshot",
        ] {
            run_query(
                c,
                &format!("MATCH (v:{name} {{repository:$repo}}) DETACH DELETE v"),
                vec![("repo", param(repository_id))],
            )?;
        }
        run_query(
            c,
            "MATCH (r:Repository {id:$repo}) DETACH DELETE r",
            vec![("repo", param(repository_id))],
        )?;
        Ok(())
    })
}
pub fn merge_legacy_code_index(
    config: &MemoryConfig,
    source_config: &MemoryConfig,
    legacy_repo_id: &str,
    canonical_repo_id: &str,
) -> Result<(), MemoryError> {
    if source_config.index_path == config.index_path && legacy_repo_id == canonical_repo_id {
        return Ok(());
    }
    let db = open_index(config)?;
    let Some(src) = open_existing_index_read_only(source_config)? else {
        return Ok(());
    };
    // Copy every immutable configuration and dirty view, then restore
    // the actual head even if a branch reset selected an older snapshot.
    let mut snapshots=src.read(
        "MATCH (r:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot) RETURN s.id,r.head,s.observed ORDER BY s.observed,s.id",
        vec![("repo", param(legacy_repo_id))],
    )?;
    snapshots.sort_by_key(|row| row[0] == row[1]);
    for row in snapshots {
        let view = src.snapshot_by_id(legacy_repo_id, string_col(&row[0])?)?;
        let mut data = CodeView {
            repo: canonical_repo_id.into(),
            files: view.files.clone(),
            revision: view.revision.clone(),
            fingerprint: view.fingerprint.clone(),
            branch: view.branch.clone(),
            observed: view.observed.clone(),
            dirty: view.dirty,
            ..Default::default()
        };
        data.refresh();
        data.persist(&db)?;
    }
    Ok(())
}
fn query_file_symbols(
    connection: &Connection,
    _config: &MemoryConfig,
    repo_id: &str,
    path: &str,
    _include_stale: bool,
) -> Result<Vec<CodeSymbolRecord>, MemoryError> {
    let mut selected = BTreeMap::new();
    for (stale, view) in connection.versions(repo_id, _include_stale)? {
        for symbol in view.symbols.values().filter(|s| s.path == path) {
            selected
                .entry(symbol.symbol_key.clone())
                .or_insert_with(|| {
                    let mut s = symbol.clone();
                    if stale {
                        s.freshness = "stale".into();
                    }
                    s
                });
        }
    }
    Ok(selected.into_values().collect())
}
fn query_revision_file_symbols(
    _config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
    path: &str,
) -> Result<Vec<CodeSymbolRecord>, MemoryError> {
    Ok(connection
        .view(repo_id, revision)?
        .symbols
        .values()
        .filter(|s| s.path == path)
        .cloned()
        .collect())
}
fn query_revision_symbol_by_key(
    _config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
    symbol_key: &str,
) -> Result<Option<CodeSymbolRecord>, MemoryError> {
    Ok(connection
        .view(repo_id, revision)?
        .symbols
        .get(symbol_key)
        .cloned())
}
fn query_revision_symbol_by_name(
    _config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
    name: &str,
) -> Result<Option<CodeSymbolRecord>, MemoryError> {
    let v = connection.view(repo_id, revision)?;
    let mut found = v.symbols.values().filter(|s| s.name == name);
    Ok(found.next().cloned().filter(|_| found.next().is_none()))
}
fn query_revision_file_edges(
    _config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
    path: &str,
) -> Result<Vec<CodeEdgeRecord>, MemoryError> {
    Ok(connection
        .view(repo_id, revision)?
        .edges
        .values()
        .filter(|s| s.path == path)
        .cloned()
        .collect())
}
fn query_revision_edges_for_symbol(
    _config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
    symbol_key: &str,
) -> Result<Vec<CodeEdgeRecord>, MemoryError> {
    Ok(connection
        .view(repo_id, revision)?
        .edges
        .values()
        .filter(|e| {
            e.source_symbol_key.as_deref() == Some(symbol_key)
                || e.target_symbol_key.as_deref() == Some(symbol_key)
        })
        .cloned()
        .collect())
}
fn query_revision_file_exists(
    connection: &Connection,
    _config: &MemoryConfig,
    repo_id: &str,
    revision: &str,
    path: &str,
) -> Result<bool, MemoryError> {
    Ok(connection.view(repo_id, revision)?.files.contains_key(path))
}
fn query_code_document(
    connection: &Connection,
    _config: &MemoryConfig,
    repo_id: &str,
    path: &str,
    _include_stale: bool,
) -> Result<Option<(String, String)>, MemoryError> {
    for (stale, v) in connection.versions(repo_id, _include_stale)? {
        if let Some(file) = v.files.get(path).filter(|f| f.metadata.analyzed) {
            return Ok(Some((
                file.metadata.language.clone(),
                if stale { "stale" } else { "current" }.into(),
            )));
        }
    }
    Ok(None)
}
fn query_file_edges(
    connection: &Connection,
    config: &MemoryConfig,
    repo_id: &str,
    path: &str,
    _include_stale: bool,
) -> Result<Vec<CodeEdgeRecord>, MemoryError> {
    if !_include_stale {
        return query_revision_file_edges(config, connection, repo_id, "", path);
    }
    let mut rows = vec![];
    for (stale, v) in connection.versions(repo_id, true)? {
        for e in v.edges.values().filter(|e| e.path == path) {
            let mut edge = e.clone();
            if stale {
                edge.freshness = "stale".into()
            }
            rows.push(edge);
        }
    }
    Ok(rows)
}
fn query_symbol_diagnostics(
    connection: &Connection,
    _config: &MemoryConfig,
    symbol: &CodeSymbolRecord,
    _include_stale: bool,
) -> Result<Vec<CodeDiagnostic>, MemoryError> {
    Ok(diagnostics_in_span(
        &connection.symbol_view(symbol)?.diagnostics,
        symbol,
    ))
}
fn diagnostics_in_span(
    diagnostics: &BTreeMap<String, Vec<CodeDiagnostic>>,
    symbol: &CodeSymbolRecord,
) -> Vec<CodeDiagnostic> {
    diagnostics
        .get(&symbol.path)
        .into_iter()
        .flatten()
        .filter(|d| {
            (d.span.start_line, d.span.start_col) < (symbol.end_line, symbol.end_col)
                && (d.span.end_line, d.span.end_col) >= (symbol.start_line, symbol.start_col)
        })
        .cloned()
        .collect()
}
fn code_revision_indexed(
    connection: &Connection,
    _config: &MemoryConfig,
    repo_id: &str,
    revision: &str,
) -> Result<bool, MemoryError> {
    Ok(!connection.view(repo_id, revision)?.observed.is_empty())
}
fn code_index_counts_on(
    connection: &Connection,
    _config: &MemoryConfig,
    repo_id: &str,
) -> Result<CodeIndexCounts, MemoryError> {
    let current = connection.view(repo_id, "")?;
    let mut counts = current.counts();
    let stale=connection.read("MATCH (r:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot)-[:INCLUDES]->(f:FileVersion) WHERE s.id<>r.head RETURN DISTINCT f.id",vec![("repo",param(repo_id))])?;
    let active=connection.read("MATCH (r:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot)-[:INCLUDES]->(f:FileVersion) WHERE s.id=r.head RETURN f.id",vec![("repo",param(repo_id))])?;
    let active = active
        .iter()
        .map(|r| string_col(&r[0]))
        .collect::<Result<BTreeSet<_>, _>>()?;
    for row in stale {
        if !active.contains(string_col(&row[0])?) {
            counts.stale_rows += 1;
        }
    }
    Ok(counts)
}
fn query_revision_documents(
    connection: &Connection,
    _config: &MemoryConfig,
    repo_id: &str,
    revision: &str,
) -> Result<BTreeMap<String, RevisionDocumentKey>, MemoryError> {
    Ok(connection
        .view(repo_id, revision)?
        .files
        .iter()
        .map(|(p, f)| {
            (
                p.clone(),
                RevisionDocumentKey {
                    content_sha256: f.metadata.content_sha256.clone(),
                    parser_version: f.metadata.parser_version.clone(),
                    query_pack_version: f.metadata.query_pack_version.clone(),
                    analyzed: f.metadata.analyzed,
                },
            )
        })
        .collect())
}
fn revision_path_has_symbols(
    connection: &Connection,
    _config: &MemoryConfig,
    repo_id: &str,
    revision: &str,
    path: &str,
    _document: &RevisionDocumentKey,
) -> Result<bool, MemoryError> {
    Ok(connection
        .view(repo_id, revision)?
        .symbols
        .values()
        .any(|s| s.path == path))
}
fn query_code_symbol_by_key(
    connection: &Connection,
    symbol_key: &str,
    _current_only: bool,
) -> Result<Option<CodeSymbolRecord>, MemoryError> {
    for repo in connection.repos()? {
        for (stale, view) in connection.versions(&repo, !_current_only)? {
            if let Some(sym) = view.symbols.get(symbol_key) {
                let mut symbol = sym.clone();
                if stale {
                    symbol.freshness = "stale".into()
                }
                return Ok(Some(symbol));
            }
        }
    }
    Ok(None)
}
fn query_symbols_for_revision(
    _config: &MemoryConfig,
    connection: &Connection,
    repo_id: &str,
    revision: &str,
) -> Result<BTreeMap<String, CodeSymbolRecord>, MemoryError> {
    Ok(connection.view(repo_id, revision)?.symbols.clone())
}
fn query_edges_for_symbol_key_with_stale(
    connection: &Connection,
    symbol_key: &str,
    _include_stale: bool,
) -> Result<Vec<CodeEdgeRecord>, MemoryError> {
    let Some(symbol) = query_code_symbol_by_key(connection, symbol_key, !_include_stale)? else {
        return Ok(vec![]);
    };
    let view = connection.symbol_view(&symbol)?;
    Ok(view
        .edges
        .values()
        .filter(|e| {
            e.source_symbol_key.as_deref() == Some(symbol_key)
                || e.target_symbol_key.as_deref() == Some(symbol_key)
        })
        .cloned()
        .collect())
}
impl GraphHandle {
    fn symbol_view(&self, symbol: &CodeSymbolRecord) -> Result<Arc<CodeView>, MemoryError> {
        // Freshness describes the selected context, not the repository
        // head. A worker on an earlier base still has current symbols.
        let repo = &symbol.repo_id;
        let revision = symbol.commit_sha.as_deref().unwrap_or("");
        let matches = |view: &CodeView| {
            view.observed == symbol.indexed_at
                && view
                    .symbols
                    .get(&symbol.symbol_key)
                    .is_some_and(|candidate| candidate.symbol_id == symbol.symbol_id)
        };
        let head = self.view(repo, "")?;
        if matches(&head) {
            return Ok(head);
        }
        if !revision.is_empty() {
            let base = self.view(repo, revision)?;
            if matches(&base) {
                return Ok(base);
            }
        }
        // A second configuration of the same commit can have different
        // diagnostics. Recover the exact file by immutable symbol identity.
        let rows=self.read("MATCH (:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot)-[:INCLUDES]->(f:FileVersion)
            WHERE s.revision=$rev AND s.observed=$at AND f.path=$path RETURN DISTINCT s.id",
            vec![("repo",param(repo)),("rev",param(revision)),("at",param(&symbol.indexed_at)),("path",param(&symbol.path))])?;
        for row in rows {
            let view = self.snapshot_by_id(repo, string_col(&row[0])?)?;
            if matches(&view) {
                return Ok(view);
            }
        }
        Err(graph_error("selected symbol snapshot unavailable"))
    }
    fn versions(
        &self,
        repo: &str,
        history: bool,
    ) -> Result<Vec<(bool, Arc<CodeView>)>, MemoryError> {
        let mut out = vec![(false, self.view(repo, "")?)];
        if history {
            let mut seen = BTreeSet::new();
            if !out[0].1.dirty {
                seen.insert(out[0].1.revision.clone());
            }
            for row in self.read("MATCH (:Repository {id:$repo})-[:HAS_SNAPSHOT]->(s:Snapshot) WHERE s.dirty=false RETURN s.revision ORDER BY s.observed DESC",vec![("repo",param(repo))])?{
            let rev=string_col(&row[0])?;
            if !rev.is_empty() && seen.insert(rev.to_owned()) {out.push((true,self.view(repo,rev)?));}
        }
        }
        Ok(out)
    }
}
pub fn code_symbols_containing_span(
    config: &MemoryConfig,
    repo_id: &str,
    path: &str,
    line: usize,
    column: usize,
    limit: usize,
) -> Result<Vec<CodeSymbolRecord>, MemoryError> {
    let Some(db) = open_existing_index_read_only(config)? else {
        return Ok(vec![]);
    };
    let mut symbols = query_file_symbols(&db, config, repo_id, path, false)?;
    symbols.retain(|s| {
        (s.start_line, s.start_col) <= (line, column) && (line, column) < (s.end_line, s.end_col)
    });
    symbols.sort_by_key(|s| {
        (
            s.start_line,
            s.start_col,
            std::cmp::Reverse((s.end_line, s.end_col)),
        )
    });
    symbols.truncate(limit);
    Ok(symbols)
}
