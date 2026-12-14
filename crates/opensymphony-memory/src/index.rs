const UNDATED_LOG_DATE: &str = "1970-01-01";
const LIVE_CAPTURE_OWNER: &str = "__live_capture__";
const LIVE_CAPTURE_OWNER_PREFIX: &str = "__live_capture__:";

fn live_capture_owner(repository_id: Option<&str>) -> String {
    repository_id
        .map(|repository_id| format!("{LIVE_CAPTURE_OWNER_PREFIX}{repository_id}"))
        .unwrap_or_else(|| LIVE_CAPTURE_OWNER.to_string())
}

fn live_capture_payload_body(body: &str) -> String {
    body.lines()
        .filter(|line| !line.trim_start().starts_with("captured_at:"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn capture_scope_refs(config: &MemoryConfig, plan: &CaptureIssuePlan) -> Vec<KnowledgeScope> {
    let mut refs = vec![KnowledgeScope {
        kind: KnowledgeScopeKind::WorkItem,
        id: normalize_issue_key(&plan.issue.identifier),
        label: Some(issue_title(&plan.issue)),
    }];
    if let Some(milestone) = plan
        .issue
        .milestone_id
        .as_ref()
        .or(plan.issue.milestone.as_ref())
    {
        refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::Milestone,
            id: milestone.clone(),
            label: plan.issue.milestone.clone(),
        });
    }
    refs.extend(plan.areas.iter().map(|area| KnowledgeScope {
        kind: KnowledgeScopeKind::Area,
        id: area.clone(),
        label: None,
    }));
    if let Some(project_set_id) = config.default_project_set_id.as_deref() {
        refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::ProjectSet,
            id: project_set_id.to_string(),
            label: None,
        });
    }
    for project_id in [
        plan.issue.project_id.as_ref(),
        plan.issue.project_slug.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if !refs
            .iter()
            .any(|scope| scope.kind == KnowledgeScopeKind::Project && scope.id == *project_id)
        {
            refs.push(KnowledgeScope {
                kind: KnowledgeScopeKind::Project,
                id: project_id.clone(),
                label: None,
            });
        }
    }
    let issue_projects = [
        plan.issue.project_id.as_ref(),
        plan.issue.project_slug.as_ref(),
    ]
    .into_iter()
    .flatten()
    .collect::<BTreeSet<_>>();
    let routed_repository_id = if plan.issue.parent_integration {
        None
    } else {
        plan.issue
            .repository_id
            .clone()
            .or_else(|| {
                let candidates = config
                    .repository_sources
                    .values()
                    .filter(|source| {
                        !issue_projects.is_empty()
                            && source
                                .project_scope_ids
                                .iter()
                                .any(|project| issue_projects.contains(project))
                    })
                    .map(|source| source.repository_id.clone())
                    .collect::<BTreeSet<_>>();
                (candidates.len() == 1)
                    .then(|| candidates.into_iter().next())
                    .flatten()
                    .or_else(|| config.default_repository_id.clone())
            })
            .or_else(|| {
                (config.repository_sources.len() == 1)
                    .then(|| config.repository_sources.keys().next().cloned())
                    .flatten()
            })
    };
    if let Some(repository_id) = routed_repository_id.as_deref()
        && !refs
            .iter()
            .any(|scope| scope.kind == KnowledgeScopeKind::Repository)
    {
        refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::Repository,
            id: repository_id.to_string(),
            label: None,
        });
    }
    if let (Some(repository_id), Some(run_id)) = (
        plan.issue.repository_id.as_deref(),
        plan.issue.execution_run_id.as_deref(),
    ) {
        refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::Repository,
            id: format!("{repository_id}@{run_id}"),
            label: Some("immutable terminal runtime envelope".to_owned()),
        });
    }
    if let Some(run_id) = plan.issue.execution_run_id.as_deref() {
        for repository_id in plan.issue.verified_repository_commits.keys() {
            refs.push(KnowledgeScope {
                kind: KnowledgeScopeKind::Repository,
                id: repository_id.clone(),
                label: Some("verified parent integration repository".to_owned()),
            });
            refs.push(KnowledgeScope {
                kind: KnowledgeScopeKind::Repository,
                id: format!("{repository_id}@{run_id}"),
                label: Some("immutable parent terminal runtime envelope".to_owned()),
            });
        }
    }
    refs
}

struct PreparedCodeSymbol<'a> {
    symbol: &'a CodeIntelSymbolInput,
    symbol_id: String,
    symbol_key: String,
    container_symbol_id: Option<String>,
}

struct ResolvedCodeEdge {
    source_symbol_key: Option<String>,
    target_symbol_key: Option<String>,
    target_resolved: bool,
}

fn prepare_code_symbols<'a>(
    repo_id: &str,
    commit_sha: Option<&str>,
    worktree_dirty: bool,
    path: &str,
    document: &'a CodeIntelDocumentInput,
) -> Vec<PreparedCodeSymbol<'a>> {
    let mut base_key_counts = BTreeMap::<String, usize>::new();
    let mut prepared = document
        .symbols
        .iter()
        .map(|symbol| {
            let symbol_id = code_row_id(&[
                repo_id,
                commit_sha.unwrap_or(""),
                if worktree_dirty { "dirty" } else { "clean" },
                path,
                &document.content_sha256,
                &document.parser_version,
                &document.query_pack_version,
                &symbol.kind,
                &symbol.name,
                &symbol.start_line.to_string(),
                &symbol.start_col.to_string(),
                &symbol.end_line.to_string(),
                &symbol.end_col.to_string(),
            ]);
            let base_key = code_row_id(&[
                repo_id,
                path,
                &document.language,
                &symbol.kind,
                &symbol.container_chain.join("\u{1f}"),
                &symbol.name,
            ]);
            let ordinal = base_key_counts.entry(base_key.clone()).or_default();
            *ordinal += 1;
            let symbol_key = if *ordinal == 1 {
                base_key
            } else {
                format!("{base_key}#{ordinal}")
            };
            PreparedCodeSymbol {
                symbol,
                symbol_id,
                symbol_key,
                container_symbol_id: None,
            }
        })
        .collect::<Vec<_>>();

    for index in 0..prepared.len() {
        if let Some(parent_index) = container_symbol_index(&prepared, index) {
            prepared[index].container_symbol_id = Some(prepared[parent_index].symbol_id.clone());
        }
    }

    prepared
}

fn container_symbol_index(symbols: &[PreparedCodeSymbol<'_>], child_index: usize) -> Option<usize> {
    let child = symbols[child_index].symbol;
    let parent_name = child.container_chain.last()?;
    let parent_chain = &child.container_chain[..child.container_chain.len().saturating_sub(1)];
    let matches = symbols
        .iter()
        .enumerate()
        .filter(|(candidate_index, candidate)| {
            *candidate_index != child_index
                && candidate.symbol.name == *parent_name
                && candidate.symbol.container_chain == parent_chain
        })
        .collect::<Vec<_>>();
    matches
        .iter()
        .copied()
        .filter(|(_, candidate)| {
            symbol_contains_span(candidate.symbol, child.start_byte, child.end_byte)
        })
        .min_by_key(|(_, candidate)| {
            (
                candidate
                    .symbol
                    .end_byte
                    .saturating_sub(candidate.symbol.start_byte),
                std::cmp::Reverse(candidate.symbol.start_byte),
            )
        })
        .map(|(candidate_index, _)| candidate_index)
        .or_else(|| (matches.len() == 1).then(|| matches[0].0))
        .or_else(|| trait_impl_owner_symbol_index(symbols, child_index))
}

fn trait_impl_owner_symbol_index(
    symbols: &[PreparedCodeSymbol<'_>],
    child_index: usize,
) -> Option<usize> {
    let child = symbols[child_index].symbol;
    if child.container_chain.len() < 2 {
        return None;
    }
    let owner_index = child.container_chain.len().saturating_sub(2);
    let owner_name = child.container_chain.get(owner_index)?;
    let owner_chain = &child.container_chain[..owner_index];
    let matches = symbols
        .iter()
        .enumerate()
        .filter(|(candidate_index, candidate)| {
            *candidate_index != child_index
                && candidate.symbol.name == *owner_name
                && candidate.symbol.container_chain == owner_chain
        })
        .collect::<Vec<_>>();
    (matches.len() == 1).then(|| matches[0].0)
}

fn resolve_code_edge(
    edge: &CodeIntelEdgeInput,
    symbols: &[PreparedCodeSymbol<'_>],
) -> ResolvedCodeEdge {
    let source = symbols
        .iter()
        .filter(|symbol| symbol_contains_span(symbol.symbol, edge.start_byte, edge.end_byte))
        .min_by_key(|symbol| {
            (
                symbol
                    .symbol
                    .end_byte
                    .saturating_sub(symbol.symbol.start_byte),
                std::cmp::Reverse(symbol.symbol.start_byte),
            )
        });
    let target = edge
        .target_hint
        .as_deref()
        .and_then(edge_target_name)
        .and_then(|name| single_symbol_named(symbols, name));

    ResolvedCodeEdge {
        source_symbol_key: source.map(|symbol| symbol.symbol_key.clone()),
        target_symbol_key: target.map(|symbol| symbol.symbol_key.clone()),
        target_resolved: target.is_some(),
    }
}

fn symbol_contains_span(symbol: &CodeIntelSymbolInput, start_byte: usize, end_byte: usize) -> bool {
    symbol.start_byte <= start_byte && symbol.end_byte >= end_byte
}

fn edge_target_name(target_hint: &str) -> Option<&str> {
    let before_call = target_hint
        .split_once('(')
        .map_or(target_hint, |(name, _)| name)
        .trim();
    if before_call.contains("::") || before_call.contains('.') {
        return None;
    }
    (!before_call.is_empty()).then_some(before_call)
}

fn single_symbol_named<'a>(
    symbols: &'a [PreparedCodeSymbol<'_>],
    name: &str,
) -> Option<&'a PreparedCodeSymbol<'a>> {
    let mut matches = symbols.iter().filter(|symbol| symbol.symbol.name == name);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn normalize_edge_confidence(input: &str, target_resolved: bool) -> &'static str {
    let normalized = input.trim().to_ascii_lowercase();
    if target_resolved && normalized.contains("exact") {
        "exact"
    } else if normalized.contains("heuristic") {
        "heuristic"
    } else {
        "syntactic"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeSymbolRecord {
    pub symbol_id: String,
    pub symbol_key: String,
    pub repo_id: String,
    pub commit_sha: Option<String>,
    pub path: String,
    pub language: String,
    pub kind: String,
    pub name: String,
    pub container_symbol_id: Option<String>,
    pub container_chain: Vec<String>,
    pub signature: Option<String>,
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub selection_start_line: usize,
    pub selection_end_line: usize,
    pub content_sha256: String,
    pub snippet_sha256: String,
    pub parser_version: String,
    pub query_pack_version: String,
    pub freshness: String,
    pub indexed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeEdgeRecord {
    pub edge_id: String,
    pub edge_key: String,
    pub edge_kind: String,
    pub source_symbol_key: Option<String>,
    pub target_symbol_key: Option<String>,
    pub target_hint: Option<String>,
    pub confidence: String,
    pub unresolved: bool,
    pub path: String,
    pub commit_sha: Option<String>,
    pub freshness: String,
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeNeighborhood {
    pub center: CodeSymbolRecord,
    pub symbols: Vec<CodeSymbolRecord>,
    pub edges: Vec<CodeEdgeRecord>,
    pub max_depth: usize,
    pub max_records: usize,
    pub truncated: bool,
    pub dropped_nodes: usize,
    pub dropped_edges: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeSymbolDiffStatus {
    Added,
    Removed,
    Modified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeSymbolDiff {
    pub symbol_key: String,
    pub status: CodeSymbolDiffStatus,
    pub base: Option<CodeSymbolRecord>,
    pub head: Option<CodeSymbolRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeSymbolComparison {
    pub base_revision: String,
    pub head_revision: String,
    pub diffs: Vec<CodeSymbolDiff>,
    pub max_records: usize,
    pub truncated: bool,
    pub dropped_records: usize,
}

pub fn code_symbol_detail(
    config: &MemoryConfig,
    symbol_key: &str,
) -> Result<Option<CodeSymbolRecord>, MemoryError> {
    let Some(connection) = open_existing_index_read_only(config)? else {
        return Ok(None);
    };
    query_code_symbol_by_key(&connection, symbol_key, true)
}

pub fn code_symbol_neighborhood(
    config: &MemoryConfig,
    symbol_key: &str,
    max_depth: usize,
    max_records: usize,
) -> Result<Option<CodeNeighborhood>, MemoryError> {
    code_symbol_neighborhood_with_stale(config, symbol_key, max_depth, max_records, false)
}

fn code_symbol_neighborhood_with_stale(
    config: &MemoryConfig,
    symbol_key: &str,
    max_depth: usize,
    max_records: usize,
    include_stale: bool,
) -> Result<Option<CodeNeighborhood>, MemoryError> {
    let Some(connection) = open_existing_index_read_only(config)? else {
        return Ok(None);
    };
    let Some(center) = query_code_symbol_by_key(&connection, symbol_key, !include_stale)? else {
        return Ok(None);
    };
    let snapshot = connection.symbol_view(&center)?;
    let mut symbols = BTreeMap::from([(center.symbol_key.clone(), center.clone())]);
    let mut edges = BTreeMap::<String, CodeEdgeRecord>::new();
    let mut frontier = BTreeSet::from([center.symbol_key.clone()]);
    let mut truncated = false;
    let mut dropped_nodes = 0;
    let mut dropped_edges = 0;

    for _ in 0..max_depth {
        let mut next_frontier = BTreeSet::new();
        for key in &frontier {
            for mut edge in snapshot
                .edges
                .values()
                .filter(|e| {
                    e.source_symbol_key.as_ref() == Some(key)
                        || e.target_symbol_key.as_ref() == Some(key)
                })
                .cloned()
            {
                edge.freshness.clone_from(&center.freshness);
                if edges.len() >= max_records {
                    truncated = true;
                    dropped_edges += 1;
                    continue;
                }
                for adjacent in [
                    edge.source_symbol_key.as_deref(),
                    edge.target_symbol_key.as_deref(),
                ]
                .into_iter()
                .flatten()
                {
                    if !symbols.contains_key(adjacent) {
                        if symbols.len() >= max_records {
                            truncated = true;
                            dropped_nodes += 1;
                            continue;
                        }
                        if let Some(mut symbol) = snapshot.symbols.get(adjacent).cloned() {
                            symbol.freshness.clone_from(&center.freshness);
                            next_frontier.insert(adjacent.to_string());
                            symbols.insert(adjacent.to_string(), symbol);
                        }
                    }
                }
                if !edge_endpoints_present(&edge, &symbols) {
                    truncated = true;
                    dropped_edges += 1;
                    continue;
                }
                edges.insert(edge.edge_id.clone(), edge);
            }
        }
        if next_frontier.is_empty() {
            break;
        }
        frontier = next_frontier;
    }

    Ok(Some(CodeNeighborhood {
        center,
        symbols: symbols.into_values().collect(),
        edges: edges.into_values().collect(),
        max_depth,
        max_records,
        truncated,
        dropped_nodes,
        dropped_edges,
    }))
}

fn edge_endpoints_present(
    edge: &CodeEdgeRecord,
    symbols: &BTreeMap<String, CodeSymbolRecord>,
) -> bool {
    let Some(source) = edge.source_symbol_key.as_deref() else {
        return false;
    };
    if !symbols.contains_key(source) {
        return false;
    }
    match edge.target_symbol_key.as_deref() {
        Some(target) => symbols.contains_key(target),
        None => edge.unresolved,
    }
}

pub fn compare_code_symbols(
    config: &MemoryConfig,
    repo_id: &str,
    base_revision: &str,
    head_revision: &str,
    max_records: usize,
) -> Result<CodeSymbolComparison, MemoryError> {
    let Some(connection) = open_existing_index_read_only(config)? else {
        return Ok(CodeSymbolComparison {
            base_revision: base_revision.to_string(),
            head_revision: head_revision.to_string(),
            diffs: Vec::new(),
            max_records,
            truncated: false,
            dropped_records: 0,
        });
    };
    let base = query_symbols_for_revision(config, &connection, repo_id, base_revision)?;
    let head = query_symbols_for_revision(config, &connection, repo_id, head_revision)?;
    let mut keys = base.keys().cloned().collect::<BTreeSet<_>>();
    keys.extend(head.keys().cloned());
    let mut diffs = Vec::new();
    let mut dropped_records = 0;

    for key in keys {
        let diff = match (base.get(&key), head.get(&key)) {
            (None, Some(head_symbol)) => Some(CodeSymbolDiff {
                symbol_key: key,
                status: CodeSymbolDiffStatus::Added,
                base: None,
                head: Some(head_symbol.clone()),
            }),
            (Some(base_symbol), None) => Some(CodeSymbolDiff {
                symbol_key: key,
                status: CodeSymbolDiffStatus::Removed,
                base: Some(base_symbol.clone()),
                head: None,
            }),
            (Some(base_symbol), Some(head_symbol))
                if base_symbol.snippet_sha256 != head_symbol.snippet_sha256 =>
            {
                Some(CodeSymbolDiff {
                    symbol_key: key,
                    status: CodeSymbolDiffStatus::Modified,
                    base: Some(base_symbol.clone()),
                    head: Some(head_symbol.clone()),
                })
            }
            _ => None,
        };
        if let Some(diff) = diff {
            if diffs.len() >= max_records {
                dropped_records += 1;
                continue;
            }
            diffs.push(diff);
        }
    }

    Ok(CodeSymbolComparison {
        base_revision: base_revision.to_string(),
        head_revision: head_revision.to_string(),
        diffs,
        max_records,
        truncated: dropped_records > 0,
        dropped_records,
    })
}

fn code_row_id(parts: &[&str]) -> String {
    sha256_hex(&parts.join("\u{1f}"))
}

fn write_markdown_indexes(config: &MemoryConfig) -> Result<Vec<PathBuf>, MemoryError> {
    create_dir_all(&config.memory_root.join("indexes"))?;
    let issues = load_indexed_issues(config)?;
    let index_path = config.memory_root.join("indexes/index.md");
    let log_path = config.memory_root.join("indexes/log.md");

    let mut index = String::new();
    index.push_str("# OpenSymphony Memory Index\n\n");
    for issue in &issues {
        index.push_str(&format!(
            "- [{}: {}]({}) ({})\n",
            issue.issue_key,
            issue.title,
            path_relative_to(&config.memory_root, &issue.capsule_path),
            issue.areas().join(", ")
        ));
    }
    write_file(&index_path, &index)?;

    let mut log = String::new();
    log.push_str("# OpenSymphony Memory Log\n\n");
    let mut log_entries = issues.iter().collect::<Vec<_>>();
    log_entries.sort_by(|left, right| {
        issue_log_date(right)
            .cmp(&issue_log_date(left))
            .then_with(|| right.issue_key.cmp(&left.issue_key))
    });
    let mut current_date = String::new();
    for issue in log_entries {
        let date = issue_log_date(issue);
        if date != current_date {
            if !current_date.is_empty() {
                log.push('\n');
            }
            log.push_str(&format!("## {date}\n\n"));
            current_date = date;
        }
        log.push_str(&format!(
            "- {}: {} [{}]\n",
            issue.issue_key, issue.title, issue.docs_sync_status
        ));
    }
    write_file(&log_path, &log)?;

    Ok(vec![index_path, log_path])
}

fn issue_log_date(issue: &IndexedIssue) -> String {
    issue
        .completion_time
        .as_deref()
        .and_then(iso_date_prefix)
        .or_else(|| iso_date_prefix(&issue.captured_at))
        .unwrap_or_else(|| UNDATED_LOG_DATE.to_string())
}

fn iso_date_prefix(value: &str) -> Option<String> {
    let candidate = value.get(..10)?;
    NaiveDate::parse_from_str(candidate, "%Y-%m-%d").ok()?;
    Some(candidate.to_string())
}

pub fn refresh_memory_index(config: &MemoryConfig) -> Result<MemoryReindexReport, MemoryError> {
    let _store = open_index(config)?;

    let issues = load_indexed_issues(config)?;
    let issue_count = issues.len();
    let warning_count = issues.iter().map(|issue| issue.warning_count).sum();
    let markdown_indexes = write_markdown_indexes(config)?;
    Ok(MemoryReindexReport {
        issue_count,
        index_path: config.index_path.clone(),
        markdown_indexes,
        warning_count,
    })
}

pub fn refresh_memory_index_from_okf(
    config: &MemoryConfig,
    bundle_root: &Path,
) -> Result<MemoryReindexReport, MemoryError> {
    refresh_memory_index_from_okf_inner(config, bundle_root, true, None, None)
}

pub fn merge_memory_index_from_okf(
    config: &MemoryConfig,
    bundle_root: &Path,
    repository_id: &str,
    source_id: &str,
) -> Result<MemoryReindexReport, MemoryError> {
    refresh_memory_index_from_okf_inner(
        config,
        bundle_root,
        false,
        Some(repository_id),
        Some(source_id),
    )
}

fn refresh_memory_index_from_okf_inner(
    config: &MemoryConfig,
    bundle_root: &Path,
    replace_existing: bool,
    repository_id: Option<&str>,
    source_id: Option<&str>,
) -> Result<MemoryReindexReport, MemoryError> {
    let bundle_root = canonicalize_existing_path(bundle_root)?;
    let is_central_catalog_bundle = canonicalize_existing_prefix(&config.memory_root)
        .is_ok_and(|memory_root| bundle_root == memory_root);
    let rebuilding_local = replace_existing && is_central_catalog_bundle && source_id.is_none();
    let repository_id = if rebuilding_local {
        config.default_repository_id.as_deref()
    } else {
        repository_id
    };
    let containment_root = if is_central_catalog_bundle {
        config
            .containment_root
            .as_deref()
            .unwrap_or(&config.repo_root)
    } else {
        &config.repo_root
    };
    ensure_repo_contained(containment_root, &bundle_root)?;
    let lint = lint_okf_bundle_with_codes(&bundle_root, false)?;
    let errors = lint
        .findings
        .iter()
        .filter(|finding| finding.severity == LintSeverity::Error)
        .filter(|finding| !is_private_export_leak(finding))
        .map(|finding| {
            let path = finding
                .path
                .as_ref()
                .map(|path| display_path(&config.repo_root, path))
                .unwrap_or_else(|| "bundle".to_string());
            format!("{path}: {}", finding.message)
        })
        .collect::<Vec<_>>();
    if !errors.is_empty() {
        return Err(MemoryError::InvalidInput(format!(
            "OKF bundle has error(s): {}",
            errors.join("; ")
        )));
    }
    let mut warnings_by_path = BTreeMap::<PathBuf, Vec<String>>::new();
    for finding in lint
        .findings
        .into_iter()
        .filter(|finding| finding.severity == LintSeverity::Warn)
    {
        if let Some(path) = finding.path
            && path.is_file()
        {
            warnings_by_path
                .entry(path)
                .or_default()
                .push(finding.message);
        }
    }

    let mut files = Vec::new();
    collect_okf_markdown_files(&bundle_root, &bundle_root, &mut files)?;
    let mut rows = Vec::new();
    for path in files {
        let relative = bundle_relative_path(&bundle_root, &path)?;
        let bundle_path = OkfBundlePath::new(&relative)?;
        if bundle_path.reserved_file().is_some() {
            continue;
        }
        let contents = read_to_string(&path)?;
        let concept = parse_okf_concept(&bundle_root, &path, &contents)?;
        let has_work_item_identity =
            okf_has_work_item_identity(&concept, &concept.frontmatter.opensymphony);
        let mut row = OkfIndexRow::from_concept(
            config,
            relative.clone(),
            concept,
            contents,
            warnings_by_path.remove(&path).unwrap_or_default(),
        )?;
        if let Some(source_id) = source_id
            && !has_work_item_identity
        {
            row.issue_key = format!("{source_id}:{}", row.issue_key);
            row.concept_id = format!("{source_id}:{}", row.concept_id);
        }
        if let Some(repository_id) = repository_id {
            let mut scope_refs = serde_json::from_str::<Vec<KnowledgeScope>>(&row.scope_refs_json)
                .unwrap_or_default();
            if !scope_refs.iter().any(|scope| {
                scope.kind == KnowledgeScopeKind::Repository && scope.id == repository_id
            }) {
                scope_refs.push(KnowledgeScope {
                    kind: KnowledgeScopeKind::Repository,
                    id: repository_id.to_string(),
                    label: None,
                });
                row.scope_refs_json = serde_json::to_string(&scope_refs)?;
            }
        }
        if let Some(source_id) = source_id {
            let mut source_refs =
                serde_json::from_str::<Vec<MemorySourceRef>>(&row.source_refs_json)
                    .unwrap_or_default();
            for source_ref in &mut source_refs {
                source_ref.registration_source_id = Some(source_id.to_string());
            }
            row.source_refs_json = serde_json::to_string(&source_refs)?;
        }
        let mut scope_refs =
            serde_json::from_str::<Vec<KnowledgeScope>>(&row.scope_refs_json).unwrap_or_default();
        if let Some(repository_id) = repository_id {
            let project_scope_ids = config
                .repository_sources
                .get(repository_id)
                .map(|source| &source.project_scope_ids);
            scope_refs.retain(|scope| match &scope.kind {
                KnowledgeScopeKind::Project => project_scope_ids
                    .is_some_and(|project_scope_ids| project_scope_ids.contains(&scope.id)),
                KnowledgeScopeKind::ProjectSet => config
                    .default_project_set_id
                    .as_deref()
                    .is_some_and(|project_set_id| project_set_id == scope.id),
                _ => true,
            });
        }
        if let Some(project_set_id) = config.default_project_set_id.as_deref()
            && !scope_refs
                .iter()
                .any(|scope| scope.kind == KnowledgeScopeKind::ProjectSet)
        {
            scope_refs.push(KnowledgeScope {
                kind: KnowledgeScopeKind::ProjectSet,
                id: project_set_id.to_string(),
                label: None,
            });
        }
        let project_scope_ids = repository_id
            .and_then(|repository_id| config.repository_sources.get(repository_id))
            .map(|source| &source.project_scope_ids)
            .unwrap_or(&config.project_scope_ids);
        if !scope_refs
            .iter()
            .any(|scope| scope.kind == KnowledgeScopeKind::Project)
        {
            for project_id in project_scope_ids {
                scope_refs.push(KnowledgeScope {
                    kind: KnowledgeScopeKind::Project,
                    id: project_id.clone(),
                    label: None,
                });
            }
        }
        row.scope_refs_json = serde_json::to_string(&scope_refs)?;
        if let Some(source_id) = source_id {
            row.source_ids_json = serde_json::to_string(&vec![source_id])?;
        }
        rows.push(row);
    }

    // Local reindex and capture share an owner. Imported bundles retain
    // their distinct owner so a live recapture cannot replace another source.
    let local_owner = live_capture_owner(repository_id);
    let owner = if rebuilding_local {
        local_owner.as_str()
    } else {
        source_id.unwrap_or("local:okf")
    };
    let db = open_index(config)?;
    let mut records = Vec::new();
    let mut seen = BTreeSet::new();
    for row in rows {
        if !seen.insert(row.issue_key.clone()) {
            return Err(graph_error(format!(
                "duplicate concept identity {}",
                row.issue_key
            )));
        }
        let scopes: Vec<KnowledgeScope> = serde_json::from_str(&row.scope_refs_json)?;
        let blocked_by = blocked_by_keys(&row.body);
        let issue = IndexedIssue {
            issue_key: row.issue_key,
            concept_id: row.concept_id,
            concept_type: row.concept_type,
            title: row.title,
            description: row.description,
            state: row.state,
            milestone: row.milestone,
            labels: serde_json::from_str(&row.labels_json)?,
            tags: serde_json::from_str(&row.tags_json)?,
            area_source_ids: area_origins(&row.areas, owner),
            areas: row.areas,
            capsule_path: row.capsule_path,
            visibility: row.visibility,
            source_hash: row.source_hash,
            warning_count: row.warning_count,
            docs_sync_status: row.docs_sync_status,
            completion_time: row.completion_time,
            captured_at: row.captured_at,
            changed_files: row
                .prs
                .iter()
                .flat_map(|pr| pr.changed_files.iter().map(|file| file.path.clone()))
                .collect(),
            source_scope_refs: BTreeMap::from([(owner.to_string(), scopes.clone())]),
            scope_refs: scopes,
            source_refs: serde_json::from_str(&row.source_refs_json)?,
            links: serde_json::from_str(&row.links_json)?,
            citations: serde_json::from_str(&row.citations_json)?,
            freshness: row.freshness,
            warnings: serde_json::from_str(&row.warnings_json)?,
            body: row.body,
        };
        records.push(StoredCapture {
            recovered: Vec::new(),
            issue,
            prs: row.prs,
            blocked_by,
        });
    }
    let sources = if replace_existing {
        registered_memory_sources(config)?
    } else {
        vec![]
    };
    db.write(|c| {
        // Local captures store the entire Markdown under a hash of the
        // source evidence. OKF instead keys on the Markdown digest. Carry
        // over an exact observation only for the same owner and bytes.
        let mut originals = BTreeMap::new();
        for row in run_query(
            c,
            "MATCH (v:Capture {owner:$owner}) WHERE v.active RETURN v.payload,v.observed",
            vec![("owner", param(owner))],
        )? {
            let prior: StoredCapture = serde_json::from_str(string_col(&row[0])?)?;
            originals.insert(
                prior.issue.issue_key.clone(),
                (prior, string_col(&row[1])?.to_owned()),
            );
        }
        for record in &mut records {
            let Some((prior, at)) = originals.remove(&record.issue.issue_key) else {
                continue;
            };
            if rebuilding_local && sha256_hex(&prior.issue.body) == record.issue.source_hash {
                // This is the original live Markdown, byte for byte. Keep
                // the source identity, claim edges and richer PR evidence.
                *record = prior;
                record.issue.captured_at = at;
            } else if prior.issue.source_hash == record.issue.source_hash {
                record.issue.captured_at = at;
            }
        }
        for mut src in sources {
            src.status = MemorySourceRegistrationStatus::Pending;
            run_query(
                c,
                "MATCH (s:Source {id:$id}) SET s.registration=$data",
                vec![
                    ("id", param(&src.source_id)),
                    ("data", param(serde_json::to_string(&src)?)),
                ],
            )?;
        }
        run_query(
            c,
            "MATCH (v:Capture {owner:$owner}) WHERE v.active SET v.active=false",
            vec![("owner", param(owner))],
        )?;
        for record in &records {
            record.insert(c, owner, repository_id.unwrap_or_default())?;
        }
        Ok(())
    })?;
    refresh_memory_index(config)
}
fn area_origins(areas: &[String], owner: &str) -> BTreeMap<String, BTreeSet<String>> {
    areas
        .iter()
        .map(|a| (a.clone(), BTreeSet::from([owner.to_owned()])))
        .collect()
}
fn blocked_by_keys(body: &str) -> Vec<String> {
    let Some((_, rest)) = body.split_once("- Blocked by:") else {
        return vec![];
    };
    rest.lines()
        .skip(1)
        .take_while(|l| l.starts_with("  - "))
        .filter_map(|l| {
            l.split_once("[[")?
                .1
                .split_once('|')
                .map(|(k, _)| k.to_owned())
        })
        .collect()
}
fn index_capture_plan(config: &MemoryConfig, plan: &CapturePlan) -> Result<(), MemoryError> {
    let live_owner = live_capture_owner(config.default_repository_id.as_deref());
    let mut batch = Vec::new();
    for issue_plan in &plan.selected {
        let issue_key = normalize_issue_key(&issue_plan.issue.identifier);
        let body = read_to_string(&issue_plan.capsule_path)?;
        let scopes = capture_scope_refs(config, issue_plan);

        let live_source_refs = issue_plan
            .prs
            .iter()
            .map(|pr| MemorySourceRef {
                kind: "github_pr".to_string(),
                id: pr.number.to_string(),
                url: pr.url.clone(),
                repo_id: config.default_repository_id.clone(),
                symbol_key: None,
                registration_source_id: None,
            })
            .collect::<Vec<_>>();
        let mut live_source_refs = live_source_refs;
        if let (Some(repository_id), Some(run_id)) = (
            issue_plan.issue.repository_id.as_deref(),
            issue_plan.issue.execution_run_id.as_deref(),
        ) {
            live_source_refs.push(MemorySourceRef {
                kind: "terminal_runtime_envelope".to_owned(),
                id: format!(
                    "run={run_id};attempt={};repo={repository_id};target_branch={};target_commit={};checkout_head={};instruction_hash={}",
                    issue_plan.issue.execution_attempt.unwrap_or_default(),
                    issue_plan.issue.target_branch.as_deref().unwrap_or(""),
                    issue_plan.issue.target_commit.as_deref().unwrap_or(""),
                    issue_plan.issue.checkout_head.as_deref().unwrap_or(""),
                    issue_plan.issue.instruction_hash.as_deref().unwrap_or(""),
                ),
                url: None,
                repo_id: Some(repository_id.to_owned()),
                symbol_key: None,
                registration_source_id: None,
            });
        }
        if issue_plan.issue.parent_integration
            && let Some(run_id) = issue_plan.issue.execution_run_id.as_deref()
        {
            if issue_plan.issue.verified_repository_commits.is_empty() {
                live_source_refs.push(MemorySourceRef {
                    kind: "parent_terminal_runtime_envelope".to_owned(),
                    id: format!(
                        "run={run_id};attempt={};repo=;target_commit=",
                        issue_plan.issue.execution_attempt.unwrap_or_default()
                    ),
                    url: None,
                    repo_id: None,
                    symbol_key: None,
                    registration_source_id: None,
                });
            } else {
                live_source_refs.extend(issue_plan.issue.verified_repository_commits.iter().map(
                    |(repository_id, commit)| MemorySourceRef {
                        kind: "parent_terminal_runtime_envelope".to_owned(),
                        id: format!(
                            "run={run_id};attempt={};repo={repository_id};target_commit={commit}",
                            issue_plan.issue.execution_attempt.unwrap_or_default()
                        ),
                        url: None,
                        repo_id: Some(repository_id.clone()),
                        symbol_key: None,
                        registration_source_id: None,
                    },
                ));
            }
        }

        let blocked_by: Vec<_> = issue_plan
            .issue
            .blocked_by
            .iter()
            .map(|b| b.identifier.clone())
            .collect();
        let links = blocked_by
            .iter()
            .map(|key| OkfLink {
                target: format!("/issues/{key}.md"),
                label: Some("depends_on".into()),
            })
            .collect();
        let citations = issue_plan
            .prs
            .iter()
            .filter_map(|p| {
                Some(OkfCitation {
                    id: format!("{}:pr:{}", issue_key, p.number),
                    target: p.url.clone()?,
                    label: Some(p.title.clone()),
                })
            })
            .collect();
        let issue = IndexedIssue {
            concept_id: format!("issues/{issue_key}"),
            concept_type: "issue-capsule".into(),
            issue_key,
            title: issue_title(&issue_plan.issue),
            description: issue_plan.issue.description.clone(),
            state: issue_plan.issue.state.clone(),
            milestone: issue_plan.issue.milestone.clone(),
            labels: issue_plan.issue.labels.clone(),
            tags: issue_plan.issue.labels.clone(),
            areas: issue_plan.areas.clone(),
            area_source_ids: area_origins(&issue_plan.areas, &live_owner),
            capsule_path: issue_plan.capsule_path.clone(),
            visibility: config.visibility,
            source_hash: issue_plan.source_hash.clone(),
            warning_count: archive_blocking_warning_count(&issue_plan.warnings),
            docs_sync_status: "pending".into(),
            completion_time: issue_plan
                .issue
                .completed_at
                .or(issue_plan.issue.updated_at)
                .map(|x| x.to_rfc3339()),
            captured_at: Utc::now().to_rfc3339(),
            changed_files: issue_plan
                .prs
                .iter()
                .flat_map(|pr| pr.changed_files.iter().map(|f| f.path.clone()))
                .collect(),
            source_scope_refs: BTreeMap::from([(live_owner.clone(), scopes.clone())]),
            scope_refs: scopes,
            source_refs: live_source_refs,
            links,
            citations,
            freshness: MemoryFreshness::Current,
            warnings: issue_plan.warnings.clone(),
            body,
        };
        batch.push(StoredCapture {
            recovered: Vec::new(),
            issue,
            prs: issue_plan.prs.clone(),
            blocked_by,
        });
    }
    open_index(config)?.write(|c| {
        for record in &batch {
            record.insert(
                c,
                &live_owner,
                config.default_repository_id.as_deref().unwrap_or_default(),
            )?;
        }
        Ok(())
    })
}
pub fn merge_legacy_memory_index(
    config: &MemoryConfig,
    source_config: &MemoryConfig,
    source_id: &str,
) -> Result<(), MemoryError> {
    if source_config.index_path == config.index_path {
        return Ok(());
    }
    let mut data = load_captures(source_config, None)?;
    let sources = registered_memory_sources(config)?;
    let repo = sources
        .iter()
        .find(|s| s.source_id == source_id)
        .map(|s| s.repository_id.as_str())
        .ok_or_else(|| graph_error("unregistered source"))?;
    let projects = config
        .repository_sources
        .get(repo)
        .map(|r| &r.project_scope_ids)
        .unwrap_or(&config.project_scope_ids);
    for record in &mut data {
        let issue = &mut record.issue;
        if let Some(alias) = source_config
            .default_repository_id
            .as_deref()
            .filter(|id| *id != repo)
        {
            rebind_repository_alias(issue, alias, repo);
        }
        bind_registered_scopes(
            issue,
            repo,
            source_id,
            projects,
            config.default_project_set_id.as_deref(),
        )?;
    }
    open_index(config)?.write(|c| {
        for record in &data {
            record.insert(c, source_id, repo)?;
        }
        Ok(())
    })
}

// Only the configured local identity is an alias. The other repositories
// in a parent envelope keep their own identities and commit evidence.
fn rebind_repository_alias(issue: &mut IndexedIssue, alias: &str, repo: &str) {
    for scope in issue
        .scope_refs
        .iter_mut()
        .chain(issue.source_scope_refs.values_mut().flatten())
    {
        if scope.kind == KnowledgeScopeKind::Repository && repository_scope_for(&scope.id, alias) {
            scope.id = format!("{repo}{}", &scope.id[alias.len()..]);
        }
    }
    for reference in &mut issue.source_refs {
        if reference.repo_id.as_deref() == Some(alias) {
            if matches!(
                reference.kind.as_str(),
                "terminal_runtime_envelope" | "parent_terminal_runtime_envelope"
            ) {
                reference.id =
                    reference
                        .id
                        .replacen(&format!(";repo={alias};"), &format!(";repo={repo};"), 1);
            }
            reference.repo_id = Some(repo.to_owned());
        }
    }
}

fn bind_registered_scopes(
    issue: &mut IndexedIssue,
    repository: &str,
    source: &str,
    projects: &BTreeSet<String>,
    project_set: Option<&str>,
) -> Result<(), MemoryError> {
    // Validate before rebuilding the owner map so a foreign scope cannot
    // disappear and weaken the worker's required repository grant.
    if !valid_capture_provenance(issue, repository) {
        return Err(graph_error(format!(
            "invalid repository provenance for {}",
            issue.issue_key
        )));
    }
    for reference in &mut issue.source_refs {
        reference.registration_source_id = Some(source.to_owned());
    }
    issue.scope_refs.retain(|s| match s.kind {
        KnowledgeScopeKind::Project => projects.contains(&s.id),
        KnowledgeScopeKind::ProjectSet => false,
        _ => true,
    });
    if !issue
        .scope_refs
        .iter()
        .any(|s| s.kind == KnowledgeScopeKind::Project)
    {
        issue
            .scope_refs
            .extend(projects.iter().map(|id| KnowledgeScope {
                kind: KnowledgeScopeKind::Project,
                id: id.clone(),
                label: None,
            }));
    }
    if let Some(id) = project_set {
        issue.scope_refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::ProjectSet,
            id: id.into(),
            label: None,
        });
    }
    if !issue
        .scope_refs
        .iter()
        .any(|scope| scope.kind == KnowledgeScopeKind::Repository && scope.id == repository)
    {
        issue.scope_refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::Repository,
            id: repository.into(),
            label: None,
        });
    }
    issue.source_scope_refs = BTreeMap::from([(source.into(), issue.scope_refs.clone())]);
    issue.area_source_ids = area_origins(&issue.areas, source);
    Ok(())
}

pub fn backfill_legacy_memory_source_scopes(
    config: &MemoryConfig,
    repository_id: &str,
    source_id: &str,
) -> Result<(), MemoryError> {
    let Some(repo) = config.repository_sources.get(repository_id) else {
        return Err(graph_error("unregistered repository"));
    };
    try_update_captures(config, |cap| {
        let i = &mut cap.issue;
        if !i.source_scope_refs.contains_key(source_id) {
            return Ok(false);
        }
        bind_registered_scopes(
            i,
            repository_id,
            source_id,
            &repo.project_scope_ids,
            config.default_project_set_id.as_deref(),
        )?;
        Ok(true)
    })
}

struct OkfIndexRow {
    issue_key: String,
    concept_id: String,
    concept_type: String,
    title: String,
    state: Option<String>,
    milestone: Option<String>,
    labels_json: String,
    completion_time: Option<String>,
    capsule_path: PathBuf,
    visibility: MemoryVisibility,
    source_hash: String,
    warning_count: usize,
    docs_sync_status: String,
    body: String,
    captured_at: String,
    description: Option<String>,
    tags_json: String,
    scope_refs_json: String,
    source_refs_json: String,
    source_ids_json: String,
    links_json: String,
    citations_json: String,
    freshness: MemoryFreshness,
    warnings_json: String,
    areas: Vec<String>,
    prs: Vec<PullRequestEvidence>,
}

impl OkfIndexRow {
    fn from_concept(
        config: &MemoryConfig,
        path: PathBuf,
        concept: OkfConcept,
        contents: String,
        warnings: Vec<String>,
    ) -> Result<Self, MemoryError> {
        let metadata = concept.frontmatter.opensymphony.clone();
        let scope_refs = metadata
            .as_ref()
            .map(|metadata| metadata.scope_refs.clone())
            .unwrap_or_default();
        let source_refs = metadata
            .as_ref()
            .map(|metadata| metadata.source_refs.clone())
            .unwrap_or_default();
        let links = okf_index_links(&concept, metadata.as_ref());
        let citations = metadata
            .as_ref()
            .map(|metadata| metadata.citations.clone())
            .unwrap_or_default();
        let tags = normalize_list(concept.frontmatter.tags.clone());
        let warning_count = archive_blocking_warning_count(&warnings);
        let warnings_json = serde_json::to_string(&warnings)?;

        Ok(Self {
            issue_key: okf_issue_key(&concept, &scope_refs, &source_refs),
            concept_id: concept.id.clone(),
            concept_type: okf_index_concept_type(&concept.frontmatter.concept_type),
            title: okf_index_title(&concept),
            state: string_extra(&concept.frontmatter, "state"),
            milestone: okf_index_milestone(&concept, &scope_refs),
            labels_json: serde_json::to_string(&tags)?,
            completion_time: concept.frontmatter.timestamp.clone(),
            capsule_path: path,
            visibility: metadata
                .as_ref()
                .and_then(|metadata| metadata.visibility)
                .unwrap_or(config.visibility),
            source_hash: sha256_hex(&contents),
            warning_count,
            docs_sync_status: metadata
                .as_ref()
                .and_then(|metadata| okf_docs_sync_status(metadata.docs_sync.as_ref()))
                .unwrap_or_else(|| "pending".to_string()),
            body: concept.body.clone(),
            // The OKF timestamp describes the source, never the first
            // time this graph learned about a newly imported concept.
            captured_at: Utc::now().to_rfc3339(),
            description: okf_index_description(&concept),
            tags_json: serde_json::to_string(&tags)?,
            scope_refs_json: serde_json::to_string(&scope_refs)?,
            source_refs_json: serde_json::to_string(&source_refs)?,
            source_ids_json: "[]".to_string(),
            links_json: serde_json::to_string(&links)?,
            citations_json: serde_json::to_string(&citations)?,
            freshness: okf_index_freshness(&concept),
            warnings_json,
            areas: okf_index_areas(&scope_refs),
            prs: okf_index_prs(&concept.frontmatter),
        })
    }
}

/// Pull-request evidence carried in an issue capsule's `prs` frontmatter
/// (number/url/merge_sha, per `render_issue_capsule`). OKF reindex rewrites
/// the `pull_requests` table from these so completed rows keep their PR
/// links after `refresh_memory_index_from_okf`, not just after a live
/// capture. Malformed entries are skipped rather than failing the reindex.
fn okf_index_prs(frontmatter: &OkfFrontmatter) -> Vec<PullRequestEvidence> {
    let Some(serde_yaml::Value::Sequence(entries)) = frontmatter.extra.get("prs") else {
        return Vec::new();
    };
    // Parse entries individually so one malformed or newer-format entry
    // (e.g. a renamed `number`) drops only itself, not every valid PR for
    // the issue — reindex must preserve the good rows.
    entries
        .iter()
        .filter_map(|entry| serde_yaml::from_value::<PullRequestEvidence>(entry.clone()).ok())
        .collect()
}

fn okf_issue_key(
    concept: &OkfConcept,
    scope_refs: &[KnowledgeScope],
    source_refs: &[MemorySourceRef],
) -> String {
    scope_refs
        .iter()
        .find(|scope| scope.kind == KnowledgeScopeKind::WorkItem)
        .map(|scope| normalize_issue_key(&scope.id))
        .or_else(|| {
            string_extra(&concept.frontmatter, "issue").map(|issue| normalize_issue_key(&issue))
        })
        .or_else(|| {
            source_refs
                .iter()
                .find(|source| source.kind == "linear_issue")
                .map(|source| normalize_issue_key(&source.id))
        })
        .unwrap_or_else(|| normalize_issue_key(&concept.id))
}

fn okf_has_work_item_identity(
    concept: &OkfConcept,
    metadata: &Option<OpenSymphonyOkfMetadata>,
) -> bool {
    metadata.as_ref().is_some_and(|metadata| {
        metadata
            .scope_refs
            .iter()
            .any(|scope| scope.kind == KnowledgeScopeKind::WorkItem)
            || metadata
                .source_refs
                .iter()
                .any(|source| source.kind == "linear_issue")
    }) || string_extra(&concept.frontmatter, "issue").is_some()
}

fn okf_index_concept_type(concept_type: &str) -> String {
    if known_okf_type(concept_type) {
        concept_type.to_string()
    } else {
        "generic-concept".to_string()
    }
}

fn okf_index_title(concept: &OkfConcept) -> String {
    concept
        .frontmatter
        .title
        .as_deref()
        .and_then(normalize_optional)
        .or_else(|| first_heading(&concept.body).map(str::to_string))
        .or_else(|| {
            concept
                .path
                .as_path()
                .file_stem()
                .and_then(OsStr::to_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| concept.id.clone())
}

fn okf_index_description(concept: &OkfConcept) -> Option<String> {
    concept
        .frontmatter
        .description
        .as_deref()
        .and_then(normalize_optional)
        .or_else(|| first_paragraph(&concept.body).map(str::to_string))
}

fn okf_index_milestone(concept: &OkfConcept, scope_refs: &[KnowledgeScope]) -> Option<String> {
    scope_refs
        .iter()
        .find(|scope| scope.kind == KnowledgeScopeKind::Milestone)
        .and_then(|scope| scope.label.clone().or_else(|| Some(scope.id.clone())))
        .or_else(|| string_extra(&concept.frontmatter, "milestone"))
}

fn okf_index_areas(scope_refs: &[KnowledgeScope]) -> Vec<String> {
    let mut areas = scope_refs
        .iter()
        .filter(|scope| scope.kind == KnowledgeScopeKind::Area)
        .filter_map(|scope| normalize_optional(&scope.id))
        .map(|area| slugify(&area))
        .collect::<Vec<_>>();
    areas.sort();
    areas.dedup();
    areas
}

fn okf_index_links(
    concept: &OkfConcept,
    metadata: Option<&OpenSymphonyOkfMetadata>,
) -> Vec<OkfLink> {
    let mut links = concept.links.clone();
    if let Some(metadata) = metadata {
        for link in &metadata.links {
            if !links.iter().any(|existing| existing.target == link.target) {
                links.push(link.clone());
            }
        }
    }
    links
}

fn okf_docs_sync_status(value: Option<&serde_yaml::Value>) -> Option<String> {
    let serde_yaml::Value::Mapping(mapping) = value? else {
        return None;
    };
    mapping
        .get(serde_yaml::Value::String("status".to_string()))
        .and_then(value_as_string)
}

fn okf_index_freshness(concept: &OkfConcept) -> MemoryFreshness {
    match string_extra(&concept.frontmatter, "freshness")
        .unwrap_or_default()
        .as_str()
    {
        "current" => MemoryFreshness::Current,
        "stale" => MemoryFreshness::Stale,
        _ => MemoryFreshness::Unknown,
    }
}

pub fn sha256_hex(contents: &str) -> String {
    sha256_bytes_hex(contents.as_bytes())
}

pub fn sha256_bytes_hex(contents: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(contents);
    let digest = hasher.finalize();
    digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

fn write_milestone_nodes(
    config: &MemoryConfig,
    plan: &CapturePlan,
) -> Result<Vec<PathBuf>, MemoryError> {
    let milestone_names = plan
        .selected
        .iter()
        .filter_map(|issue| issue.issue.milestone.as_deref())
        .filter_map(normalize_optional)
        .collect::<BTreeSet<_>>();
    if milestone_names.is_empty() {
        return Ok(Vec::new());
    }

    let issues = load_indexed_issues(config)?;
    let milestone_dir = config.memory_root.join("milestones");
    create_dir_all(&milestone_dir)?;
    let mut written = Vec::new();
    for milestone in milestone_names {
        let slug = slugify(&milestone);
        let path = milestone_dir.join(format!("{slug}.md"));
        let mut markdown = String::new();
        markdown.push_str("---\n");
        markdown.push_str("type: milestone-memory-node\n");
        markdown.push_str(&format!(
            "milestone: {}\n",
            serde_json::to_string(&milestone)?
        ));
        markdown.push_str(&format!("updated_at: {}\n", Utc::now().to_rfc3339()));
        markdown.push_str("---\n\n");
        markdown.push_str(&format!("# {milestone}\n\n"));
        markdown.push_str("## Issues\n\n");
        let milestone_issues = issues
            .iter()
            .filter(|issue| issue.milestone.as_deref() == Some(milestone.as_str()))
            .collect::<Vec<_>>();
        if milestone_issues.is_empty() {
            markdown.push_str("- No captured issues currently reference this milestone.\n");
        } else {
            for issue in milestone_issues {
                markdown.push_str(&format!(
                    "- [[{}|{}: {}]]\n",
                    issue.issue_key, issue.issue_key, issue.title
                ));
            }
        }
        write_file(&path, &markdown)?;
        written.push(path);
    }
    Ok(written)
}

fn select_indexed_issues_for_docs(
    config: &MemoryConfig,
    selection: &IssueSelection,
) -> Result<Vec<IndexedIssue>, MemoryError> {
    let mut issues = load_indexed_issues(config)?;
    let selected_identifiers = selection
        .identifiers
        .iter()
        .map(|identifier| normalize_issue_key(identifier))
        .collect::<BTreeSet<_>>();
    if !selected_identifiers.is_empty() {
        issues.retain(|issue| selected_identifiers.contains(&issue.issue_key));
    }
    if selection.since_last_sync {
        issues.retain(|issue| issue.docs_sync_status == "pending");
    }
    if let Some(area) = selection.area.as_ref().map(|area| slugify(area)) {
        issues.retain(|issue| issue.areas().contains(&area));
    }
    Ok(issues)
}

fn render_topic_doc(
    config: &MemoryConfig,
    area: &AreaConfig,
    issues: &[IndexedIssue],
    before: Option<&str>,
    with_diagrams: bool,
    reviewed: &BTreeMap<String, Vec<String>>,
    public_section: Option<&str>,
) -> String {
    let frontmatter = format!(
        "---\ntype: topic-doc\narea: {}\nvisibility: {}\nlast_memory_sync: {}\n---\n\n",
        area.slug,
        area.visibility,
        Utc::now().to_rfc3339()
    );
    let mut managed = String::new();
    managed.push_str(TOPIC_DOC_BEGIN);
    managed.push_str("\n\n");
    if let Some(section) = public_section {
        managed.push_str(section);
    } else if area.visibility == MemoryVisibility::Public && issues.len() > 1 &&
        issues.iter().all(|i| i.visibility == MemoryVisibility::Private) {
        let mut numbers=BTreeSet::new();
        for issue in issues {
            if let Some(line)=first_section_line(&issue.body, "## Outcome")
                && let Some(n)=line.strip_prefix("PR #").and_then(|n|n.parse::<u64>().ok()) {
                numbers.insert(n);
            }
        }
        managed.push_str("## Implementation history\n\n");
        let register = issues.iter().map(|i|i.issue_key.as_str()).collect::<Vec<_>>().join(", ");
        managed.push_str(&format!("Private work item references include {register}."));
        if !numbers.is_empty() {
            let refs=numbers.iter().rev().take(6).map(|n|format!("PR #{n}")).collect::<Vec<_>>().join(", ");
            managed.push_str(&format!(" Related changes include {refs}."));
        }
        managed.push_str("\n\n");
    } else {
        if !reviewed.is_empty() {
            managed.push_str("## Reviewed guidance\n\n");
            for (key, lines) in reviewed {
                for line in lines {
                    managed.push_str(&format!("{line} ({key})\n"));
                }
            }
            managed.push('\n');
        }
        managed.push_str("## Current model\n\n");
        managed.push_str(&current_model_from_issues(issues));
        managed.push_str("\n\n## Important invariants\n\n");
        managed.push_str(&invariants_from_issues(issues));
        managed.push_str("\n\n## Operational flow\n\n");
        if with_diagrams {
            managed.push_str(&format!(
                "```mermaid\nflowchart TD\n  memory[\"Captured issue memory\"] --> area[\"{}\"]\n  area --> docs[\"{}\"]\n```\n",
                area.title,
                display_path(&config.repo_root, &area.docs_target)
            ));
        } else {
            managed.push_str("- No generated diagram requested for this sync.\n");
        }
        managed.push_str("\n## Known gotchas\n\n");
        managed.push_str(&gotchas_from_issues(issues));
        managed.push_str("\n\n## Recent changes\n\n");
        for issue in issues {
            managed.push_str(&format!("- {}: {}\n", issue.issue_key, issue.title));
        }
        managed.push_str("\n## Source refs\n\n");
        for issue in issues {
            managed.push_str(&format!("- {}\n", issue.issue_key));
        }
        managed.push('\n');
    }
    if with_diagrams && !managed.contains("```mermaid") {
        managed.push_str(&format!("```mermaid\nflowchart LR\n  issue[Captured work] -->|{} records| topic[Topic documentation]\n```\n\n",issues.len()));
    }
    managed.push_str(TOPIC_DOC_END);
    managed.push('\n');

    let title = format!("# {}\n\n", area.title);
    match before {
        Some(existing)
            if existing.contains(TOPIC_DOC_BEGIN) && existing.contains(TOPIC_DOC_END) =>
        {
            let updated = replace_managed_block(existing, TOPIC_DOC_BEGIN, TOPIC_DOC_END, &managed);
            if updated != existing
                && let Some((header, _)) = updated.strip_prefix("---\n").and_then(|v|v.split_once("\n---\n"))
                && header.lines().any(|line|line=="type: topic-doc")
                && let Some(old) = header.lines().find(|line|line.starts_with("last_memory_sync: "))
            {
                return updated.replacen(old,&format!("last_memory_sync: {}",Utc::now().to_rfc3339()),1);
            }
            updated
        }
        Some(existing) => {
            let mut output = existing.trim_end().to_string();
            output.push_str("\n\n");
            output.push_str(&managed);
            output
        }
        None => {
            let mut output = frontmatter;
            output.push_str(&title);
            output.push_str(&managed);
            output
        }
    }
}

fn current_model_from_issues(issues: &[IndexedIssue]) -> String {
    let mut lines = Vec::new();
    for issue in issues.iter().take(6) {
        lines.push(format!(
            "- {} contributed: {}",
            issue.issue_key,
            first_section_line(&issue.body, "## Outcome").unwrap_or_else(|| issue.title.clone())
        ));
    }
    if lines.is_empty() {
        "- No captured issue memory selected.".to_string()
    } else {
        lines.join("\n")
    }
}

fn invariants_from_issues(issues: &[IndexedIssue]) -> String {
    let mut lines = Vec::new();
    for issue in issues {
        if issue.body.to_ascii_lowercase().contains("invariant") {
            lines.push(format!(
                "- Recheck invariant notes in {} before changing this area.",
                issue.issue_key
            ));
        }
    }
    if lines.is_empty() {
        "- Preserve the behavior described in the recent captured changes unless current code and tests show it has changed.\n- Use capsule source refs to inspect the original PR or Linear issue when context is ambiguous.".to_string()
    } else {
        lines.join("\n")
    }
}

fn gotchas_from_issues(issues: &[IndexedIssue]) -> String {
    let mut lines = Vec::new();
    for issue in issues {
        if issue.warning_count > 0 {
            lines.push(format!(
                "- {} had capture warnings; verify source evidence before relying on it.",
                issue.issue_key
            ));
        }
    }
    if lines.is_empty() {
        "- No area-specific gotchas were inferred from the selected memory.".to_string()
    } else {
        lines.join("\n")
    }
}

fn render_diff_stat(before: &str, after: &str, path: &Path) -> String {
    if before == after {
        return format!("{} | no changes\n", path.display());
    }
    let operations = line_diff(before, after);
    let added = operations
        .iter()
        .filter(|operation| matches!(operation, DiffOperation::Added(_)))
        .count();
    let removed = operations
        .iter()
        .filter(|operation| matches!(operation, DiffOperation::Removed(_)))
        .count();
    format!(
        "{} | {} -> {} lines, +{} -{}\n",
        path.display(),
        before.lines().count(),
        after.lines().count(),
        added,
        removed
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffOperation<'a> {
    Unchanged(&'a str),
    Removed(&'a str),
    Added(&'a str),
}

fn line_diff<'a>(before: &'a str, after: &'a str) -> Vec<DiffOperation<'a>> {
    let before_lines = before.lines().collect::<Vec<_>>();
    let after_lines = after.lines().collect::<Vec<_>>();
    let mut lengths = vec![vec![0usize; after_lines.len() + 1]; before_lines.len() + 1];

    for before_index in (0..before_lines.len()).rev() {
        for after_index in (0..after_lines.len()).rev() {
            lengths[before_index][after_index] = if before_lines[before_index]
                == after_lines[after_index]
            {
                lengths[before_index + 1][after_index + 1] + 1
            } else {
                lengths[before_index + 1][after_index].max(lengths[before_index][after_index + 1])
            };
        }
    }

    let mut operations = Vec::new();
    let mut before_index = 0;
    let mut after_index = 0;
    while before_index < before_lines.len() && after_index < after_lines.len() {
        if before_lines[before_index] == after_lines[after_index] {
            operations.push(DiffOperation::Unchanged(before_lines[before_index]));
            before_index += 1;
            after_index += 1;
        } else if lengths[before_index + 1][after_index] >= lengths[before_index][after_index + 1] {
            operations.push(DiffOperation::Removed(before_lines[before_index]));
            before_index += 1;
        } else {
            operations.push(DiffOperation::Added(after_lines[after_index]));
            after_index += 1;
        }
    }
    operations.extend(
        before_lines[before_index..]
            .iter()
            .map(|line| DiffOperation::Removed(line)),
    );
    operations.extend(
        after_lines[after_index..]
            .iter()
            .map(|line| DiffOperation::Added(line)),
    );
    operations
}

fn all_known_areas(config: &MemoryConfig, issues: &[IndexedIssue]) -> Vec<AreaConfig> {
    let mut slugs = config.areas.keys().cloned().collect::<BTreeSet<_>>();
    for issue in issues {
        for area in issue.areas() {
            slugs.insert(area);
        }
    }
    slugs
        .into_iter()
        .map(|slug| config.area_or_default(&slug))
        .collect()
}
